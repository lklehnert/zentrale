#!/usr/bin/env python3
"""Pair a local Sign in with ChatGPT session with Zentrale."""
import argparse
import base64
import getpass
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import ssl
import sys
import time
from urllib.error import HTTPError, URLError
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import HTTPRedirectHandler, HTTPSHandler, Request, build_opener
import uuid
import webbrowser

AUTH = "https://auth.openai.com/api/accounts"
RESOURCE = "https://api.openai.com/v1"
SCOPES = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct"
CALLBACK = "/auth/callback"
PAIR = "/auth/chatgpt/pair"


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def post(url, data, content_type, bearer=None, *, tls=None):
    headers = {"Content-Type": content_type, "Accept": "application/json"}
    if bearer:
        headers["Authorization"] = f"Bearer {bearer}"
    try:
        opener = build_opener(NoRedirect(), HTTPSHandler(context=tls))
        with opener.open(Request(url, data=data, headers=headers), timeout=30) as reply:
            body = reply.read(65_537)
    except HTTPError as error:
        detail = ""
        if bearer and error.headers.get_content_type() == "application/json":
            try:
                body = json.loads(error.read(4096))
                message = body.get("message") if isinstance(body, dict) else None
                if isinstance(message, str) and len(message) <= 256 and message.isprintable():
                    detail = f" {message}"
            except (OSError, ValueError):
                pass
        error.close()
        raise ValueError(
            f"{urlsplit(url).hostname} hat die Anfrage abgelehnt (HTTP {error.code}).{detail}"
        ) from None
    except (URLError, TimeoutError, OSError):
        raise ValueError(f"{urlsplit(url).hostname} ist nicht erreichbar oder das TLS-Zertifikat ist ungültig.") from None
    if len(body) > 65_536:
        raise ValueError("Die Serverantwort war zu groß.")
    try:
        result = json.loads(body)
    except (ValueError, UnicodeError):
        raise ValueError("Der Server hat keine gültige Antwort gesendet.") from None
    if not isinstance(result, dict):
        raise ValueError("Der Server hat keine gültige Antwort gesendet.")
    return result


def origin(value):
    p = urlsplit(value.strip())
    local = p.hostname in ("127.0.0.1", "localhost", "::1")
    if (
        not (p.scheme == "https" or p.scheme == "http" and local)
        or not p.hostname
        or p.username is not None
        or p.password is not None
        or p.path not in ("", "/")
        or p.query
        or p.fragment
        or any(c.isspace() or c in "\\%" for c in p.netloc)
    ):
        raise ValueError("Gib die Zentrale-Adresse mit HTTPS an, zum Beispiel https://zentrale.web.internal.")
    return f"{p.scheme}://{p.netloc}"


def host_id():
    config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "zentrale"
    config.mkdir(mode=0o700, parents=True, exist_ok=True)
    file = config / "chatgpt-host-id"
    try:
        fd = os.open(file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    except FileExistsError:
        pass
    else:
        with os.fdopen(fd, "w", encoding="ascii") as output:
            output.write(uuid.uuid4().urn + "\n")
    value = file.read_text(encoding="ascii").strip()
    if not re.fullmatch(r"urn:uuid:[0-9a-f-]{36}", value):
        raise ValueError("Die lokale ChatGPT-Host-ID ist ungültig.")
    return value


def authorize(nonce, previous_client, ttl):
    state = secrets.token_urlsafe(32)
    verifier = secrets.token_urlsafe(48)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode("ascii")).digest()).decode().rstrip("=")
    result = {}

    class Callback(BaseHTTPRequestHandler):
        def log_message(self, *_):
            # The request target contains a short-lived authorization code.
            pass

        def do_GET(self):
            path = urlsplit(self.path)
            try:
                params = parse_qs(path.query, max_num_fields=32)
            except ValueError:
                self.send_error(400)
                return
            if (
                self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}"
                or path.path != CALLBACK
                or params.get("state") != [state]
            ):
                self.send_error(404)
                return
            result.update(params)
            message = (
                "ChatGPT-Anmeldung abgebrochen. Kehre zum Terminal zurück."
                if "error" in result
                else "ChatGPT-Anmeldung empfangen. Kehre zum Terminal zurück."
            ).encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Referrer-Policy", "no-referrer")
            self.send_header("Content-Length", str(len(message)))
            self.end_headers()
            self.wfile.write(message)

    with ThreadingHTTPServer(("127.0.0.1", 0), Callback) as server:
        server.timeout = 0.5
        redirect = f"http://127.0.0.1:{server.server_port}{CALLBACK}"
        query = {
            "client_id": previous_client or "dynamic_agent_client",
            "ext_agent_host_id": host_id(),
            "redirect_uri": redirect,
            "response_type": "code",
            "scope": SCOPES,
            "resource": RESOURCE,
            "state": state,
            "nonce": nonce,
            "code_challenge": challenge,
            "code_challenge_method": "S256",
        }
        if not previous_client:
            query["agent_name_hint"] = "Zentrale"
        url = f"{AUTH}/authorize?{urlencode(query)}"
        print(f"ChatGPT-Anmeldung im Browser öffnen:\n{url}", flush=True)
        webbrowser.open(url)
        until = time.monotonic() + min(ttl, 600)
        while not result and time.monotonic() < until:
            server.handle_request()
    if "error" in result:
        raise ValueError("Die ChatGPT-Anmeldung wurde abgebrochen oder der Zugriff wurde verweigert.")
    codes = result.get("code", [])
    clients = result.get("client_id", [previous_client] if previous_client else [])
    if (
        len(codes) != 1
        or len(clients) != 1
        or not re.fullmatch(r"oaiapp_[A-Za-z0-9_-]{1,249}", clients[0])
        or previous_client and clients[0] != previous_client
    ):
        raise ValueError("Die ChatGPT-Anmeldung ist unvollständig oder abgelaufen.")
    client = clients[0]
    tokens = post(
        f"{AUTH}/oauth/token",
        urlencode({
            "grant_type": "authorization_code",
            "client_id": client,
            "code": codes[0],
            "code_verifier": verifier,
            "redirect_uri": redirect,
            "resource": RESOURCE,
        }).encode("ascii"),
        "application/x-www-form-urlencoded",
    )
    fields = ("access_token", "refresh_token", "id_token", "expires_in", "token_type", "scope")
    return {"client_id": client, "tokens": {k: tokens[k] for k in fields if k in tokens}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("url", nargs="?", help="URL der Zentrale-Instanz")
    parser.add_argument("--ca-file", type=Path, help="PEM-Datei der CA für die Zentrale-Instanz")
    args = parser.parse_args()
    base = origin(args.url or input("Zentrale-URL: "))
    tls = ssl.create_default_context(cafile=args.ca_file) if args.ca_file else None
    otp = re.sub(r"[ -]", "", getpass.getpass("Einmalcode aus Zentrale: ")).lower()
    if not re.fullmatch(r"[a-f0-9]{32}", otp):
        raise ValueError("Der Zentrale-Einmalcode besteht aus 32 Hex-Zeichen.")
    pairing = post(base + PAIR, b'{"action":"prepare"}', "application/json", otp, tls=tls)
    nonce = pairing.get("nonce")
    ttl = pairing.get("expiresIn")
    if not isinstance(nonce, str) or not isinstance(ttl, int) or ttl < 1:
        raise ValueError("Die Zentrale-Anmeldung ist abgelaufen.")
    bundle = authorize(nonce, pairing.get("clientId"), ttl)
    reply = post(base + PAIR, json.dumps({"action": "import", "credentials": bundle}).encode(), "application/json", otp, tls=tls)
    if reply.get("connected") is not True:
        raise ValueError("Zentrale konnte die Verbindung nicht speichern.")
    print("ChatGPT verbunden. Öffne in Zentrale die Anbietereinstellungen.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, EOFError) as error:
        sys.exit(str(error))
    except KeyboardInterrupt:
        sys.exit("Anmeldung abgebrochen.")
