//! The DomainShare agent API. All requests are HTTPS, bounded and scoped to
//! the authenticated account chosen by the caller.
use super::pdf;
use crate::{Error, Network, Result, endpoint, files, routes::Routes, text, vpn};
use openidconnect::url::Url;
use serde_json::{Value, json};
use std::{
    io::SeekFrom,
    path::{Path, PathBuf},
    process::ExitStatus,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    process::Child,
};
use zeroize::Zeroizing;

const PREFIX: &str = "/api/agent/v1";
const METADATA: usize = 2 * 1024 * 1024;
// DomainShare keeps up to 2 Mi Unicode characters of indexed text. JSON
// control-character escapes and accompanying metadata need extra space.
const DOCUMENT: usize = 7 * METADATA;
pub const TEXT_FILE_LIMIT: usize = 16 * 1024 * 1024;
const DOWNLOAD_LIMIT: usize = 256 * 1024 * 1024;
pub const EXCERPT: usize = 8192;
const INDEXED: &str = "@document";
const UNAVAILABLE: &str = "DomainShare konnte die Anfrage nicht beantworten.";
const TLS: &str = "Zentrale konnte das DomainShare-Zertifikat nicht prüfen.";
const INVALID: &str = "Ungültiger relativer Dateipfad.";
const TOO_LARGE: &str = "Die DomainShare-Antwort überschreitet das Größenlimit.";
const NO_TEXT: &str =
    "Das PDF enthält keine auslesbare Textschicht. Das Original kann als Anhang geladen werden.";

pub struct Client {
    address: Url,
    token: Zeroizing<String>,
    username: String,
    ca: Option<PathBuf>,
}

impl Client {
    pub fn new(address: Url, token: Zeroizing<String>, username: String) -> Self {
        Self {
            address,
            token,
            username,
            ca: std::env::var_os("ZENTRALE_DOMAINSHARE_CA_FILE").map(PathBuf::from),
        }
    }

    pub fn matches(&self, current: &Self) -> bool {
        self.address == current.address
            && self.username == current.username
            && self.token == current.token
    }

    async fn request(
        &self,
        routes: &Routes,
        network: Network,
        route: &str,
        query: &[(&str, &str)],
        limit: usize,
        max_time: &str,
    ) -> Result<(Child, Option<vpn::Tunnel>)> {
        if self.username.trim() != self.username || crate::config::username(&self.username).is_err()
        {
            return Err("Für DomainShare ist ein gültiger AD-Kontoname erforderlich.".into());
        }
        let mut url = self.address.clone();
        let base = url.path().trim_end_matches('/');
        let prefix = if base.ends_with(PREFIX) { "" } else { PREFIX };
        url.set_path(&format!("{base}{prefix}{route}"));
        url.query_pairs_mut()
            .extend_pairs(query.iter().copied())
            .append_pair("username", &self.username);
        let header = Zeroizing::new(format!("Bearer {}", self.token.as_str()));
        let mut command =
            endpoint::curl(Some(("Authorization", &header))).map_err(|_| UNAVAILABLE)?;
        command.args([
            "--proto",
            "=https",
            "--no-fail",
            "--max-time",
            max_time,
            "--speed-limit",
            "1",
            "--speed-time",
            "90",
            "--write-out",
            "\n%{http_code}",
            "--max-filesize",
            &limit.to_string(),
            "--url",
            url.as_str(),
        ]);
        if let Some(ca) = &self.ca {
            if !ca.is_absolute() {
                return Err("ZENTRALE_DOMAINSHARE_CA_FILE muss ein absoluter Pfad sein.".into());
            }
            command.arg("--cacert").arg(ca);
        }
        let tunnel = routes
            .bind(network, &mut command)
            .await
            .map_err(|_| "Für DomainShare ist die gewählte Verbindung nicht verfügbar.")?;
        Ok((command.spawn().map_err(|_| UNAVAILABLE)?, tunnel))
    }

    async fn get(
        &self,
        routes: &Routes,
        network: Network,
        route: &str,
        query: &[(&str, &str)],
        limit: usize,
    ) -> Result<Vec<u8>> {
        let (mut child, _tunnel) = self
            .request(routes, network, route, query, limit, "30")
            .await?;
        let mut output = Vec::new();
        child
            .stdout
            .take()
            .ok_or(Error::Internal)?
            .take((limit + 5) as u64)
            .read_to_end(&mut output)
            .await
            .map_err(|_| UNAVAILABLE)?;
        if output.len() > limit + 4 {
            return Err(TOO_LARGE.into());
        }
        let end = output.len().checked_sub(4).ok_or(UNAVAILABLE)?;
        response(
            child.wait().await.map_err(|_| UNAVAILABLE)?,
            &output[end..],
            TOO_LARGE,
        )?;
        output.truncate(end);
        Ok(output)
    }

    async fn json(
        &self,
        routes: &Routes,
        network: Network,
        route: &str,
        query: &[(&str, &str)],
    ) -> Result<Value> {
        let bytes = self.get(routes, network, route, query, METADATA).await?;
        serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE.into())
    }

    pub async fn list(
        &self,
        routes: &Routes,
        network: Network,
        path: &str,
        cursor: &str,
    ) -> Result<Value> {
        if path.is_empty() {
            if !cursor.is_empty() {
                return Err(INVALID.into());
            }
            let result = self.json(routes, network, "/list", &[]).await?;
            let sources = result["sources"].as_array().ok_or(UNAVAILABLE)?;
            let entries: Vec<_> =
                sources
                    .iter()
                    .filter_map(|row| {
                        let id = text(row, "id");
                        (segment(id) && id != INDEXED).then(|| json!({
                    "name":id,"path":id,"label":short(text(row,"label"),240),"isDir":true,
                }))
                    })
                    .take(200)
                    .collect();
            return Ok(json!({"entries":entries,"incomplete":sources.len()>200}));
        }
        let (source, relative) = split(path, false)?;
        let mut query = vec![("source", source), ("path", relative), ("limit", "40")];
        if !cursor.is_empty() {
            query.push(("after", cursor));
        }
        let result = self.json(routes, network, "/list", &query).await?;
        let items = result["items"]
            .as_array()
            .filter(|items| items.len() <= 40)
            .ok_or(UNAVAILABLE)?;
        let next = text(&result, "nextAfter");
        if !next.is_empty() && (next <= cursor || next.len() > 1024 || items.is_empty()) {
            return Err(UNAVAILABLE.into());
        }
        let entries: Vec<_> = items.iter().filter_map(|row| {
            let name = text(row, "name");
            let kind = text(row, "type");
            (segment(name) && matches!(kind, "file" | "directory")).then(|| json!({
                "name":name,"path":format!("{path}/{name}"),"isDir":kind=="directory","size":row["size"].as_u64(),
            }))
        }).collect();
        Ok(json!({"entries":entries,"nextCursor":(!next.is_empty()).then_some(next)}))
    }

    pub async fn search(
        &self,
        routes: &Routes,
        network: Network,
        query: &str,
        cursor: &str,
    ) -> Result<Value> {
        let mut params = vec![("q", query), ("limit", "12")];
        if !cursor.is_empty() {
            params.push(("cursor", cursor));
        }
        let result = self.json(routes, network, "/search", &params).await?;
        search_page(&result, cursor)
    }

    async fn file(&self, routes: &Routes, network: Network, path: &str) -> Result<Vec<u8>> {
        let (source, relative) = split(path, true)?;
        self.get(
            routes,
            network,
            "/file",
            &[("source", source), ("path", relative)],
            TEXT_FILE_LIMIT,
        )
        .await
    }

    pub async fn download(
        &self,
        routes: &Routes,
        network: Network,
        path: &str,
        directory: &Path,
    ) -> Result<files::Staged> {
        const LIMIT_ERROR: &str = "DomainShare-Dateien dürfen höchstens 256 MiB groß sein.";
        const DISK_ERROR: &str = "Die DomainShare-Datei konnte nicht zwischengespeichert werden.";
        let (source, relative) = split(path, true)?;
        let directory = directory.to_owned();
        let mut file = tokio::fs::File::from_std(
            crate::blocking(move || {
                tempfile::tempfile_in(directory).map_err(|_| DISK_ERROR.into())
            })
            .await?,
        );
        let (mut child, _tunnel) = self
            .request(
                routes,
                network,
                "/file",
                &[("source", source), ("path", relative)],
                DOWNLOAD_LIMIT,
                "1800",
            )
            .await?;
        let mut body = child
            .stdout
            .take()
            .ok_or(Error::Internal)?
            .take((DOWNLOAD_LIMIT + 5) as u64);
        let received = tokio::io::copy(&mut body, &mut file)
            .await
            .map_err(|_| DISK_ERROR)?;
        if received > (DOWNLOAD_LIMIT + 4) as u64 {
            return Err(LIMIT_ERROR.into());
        }
        let exit = child.wait().await.map_err(|_| UNAVAILABLE)?;
        let size = received.checked_sub(4).ok_or(UNAVAILABLE)?;
        file.seek(SeekFrom::Start(size))
            .await
            .map_err(|_| DISK_ERROR)?;
        let mut status = [0; 4];
        file.read_exact(&mut status).await.map_err(|_| DISK_ERROR)?;
        response(exit, &status, LIMIT_ERROR)?;
        Ok(files::Staged {
            file: file.into_std().await,
            size: size as usize,
        })
    }

    pub async fn read(
        &self,
        routes: &Routes,
        network: Network,
        path: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Value> {
        if let Some(id) = path.strip_prefix("@document/") {
            if !document_id(id) {
                return Err(INVALID.into());
            }
            let bytes = self
                .get(routes, network, &format!("/documents/{id}"), &[], DOCUMENT)
                .await?;
            let response: Value = serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE)?;
            let contents = text(&response, "text");
            let state = text(&response, "state");
            if !contents.trim().is_empty() {
                let mut result = excerpt(contents, offset, limit)?;
                indicate_partial_index(&mut result, state);
                return Ok(result);
            }
            let name = text(&response, "name");
            if response["extension"] != "pdf" && !name.to_ascii_lowercase().ends_with(".pdf") {
                return Err(
                    "Kein indexierter Text verfügbar. Das Original kann als Anhang geladen werden."
                        .into(),
                );
            }
            let original = self
                .get(
                    routes,
                    network,
                    &format!("/documents/{id}/content"),
                    &[],
                    TEXT_FILE_LIMIT,
                )
                .await?;
            let mut result = pdf_excerpt(&original, offset, limit, state).await?;
            // Continue with the same original even if OCR finishes between excerpts.
            if let Some(path) = original_path(&response) {
                result["path"] = path.into();
            }
            return Ok(result);
        }
        let original = self.file(routes, network, path).await?;
        if files::mime(path, &original) == "application/pdf" {
            return pdf_excerpt(&original, offset, limit, "").await;
        }
        let contents =
            std::str::from_utf8(&original).map_err(|_| "Das Dateiformat kann hier nicht als Text gelesen werden. Nutze den indexierten Text, falls verfügbar, oder lade das Original als Anhang.")?;
        excerpt(contents, offset, limit)
    }
}

fn indicate_partial_index(result: &mut Value, state: &str) {
    if matches!(state, "pending" | "ocr" | "ocr-failed" | "failed") {
        result["indexState"] = state.into();
    }
}

async fn pdf_excerpt(
    bytes: &[u8],
    offset: usize,
    limit: usize,
    index_state: &str,
) -> Result<Value> {
    let contents = Zeroizing::new(pdf::extract(bytes, TEXT_FILE_LIMIT).await?);
    if contents.trim().is_empty() {
        return Err(match index_state {
            "pending" | "ocr" => "Das PDF hat keine auslesbare Textschicht. Die Texterkennung in DomainShare steht noch aus.",
            "ocr-failed" => "Das PDF hat keine auslesbare Textschicht. Die Texterkennung in DomainShare ist fehlgeschlagen.",
            _ => NO_TEXT,
        }.into());
    }
    let mut result = excerpt(&contents, offset, limit)?;
    result["textSource"] = "pdf-text-layer".into();
    indicate_partial_index(&mut result, index_state);
    Ok(result)
}

fn response(exit: ExitStatus, status: &[u8], limit_error: &'static str) -> Result<()> {
    if exit.code() == Some(63) {
        return Err(limit_error.into());
    }
    if matches!(exit.code(), Some(60 | 77)) {
        return Err(TLS.into());
    }
    if !exit.success() {
        return Err(UNAVAILABLE.into());
    }
    match status {
        b"\n200" => Ok(()),
        b"\n401" | b"\n403" => Err("DomainShare verweigert den Zugriff für dieses Konto.".into()),
        b"\n404" => Err("Diese Datei oder Quelle ist für das Konto nicht sichtbar.".into()),
        _ => Err(UNAVAILABLE.into()),
    }
}

fn segment(piece: &str) -> bool {
    !matches!(piece, "" | "." | "..")
        && piece.len() <= 255
        && !piece.contains(['/', '\\'])
        && !piece.chars().any(char::is_control)
}

fn split(path: &str, file: bool) -> Result<(&str, &str)> {
    let (source, relative) = path.split_once('/').unwrap_or((path, ""));
    if path.len() > 4096
        || source == INDEXED
        || !segment(source)
        || (relative.is_empty() && (file || path.ends_with('/')))
        || (!relative.is_empty() && !relative.split('/').all(segment))
    {
        return Err(INVALID.into());
    }
    Ok((source, relative))
}

fn document_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn short(value: &str, cap: usize) -> &str {
    &value[..value.floor_char_boundary(cap.min(value.len()))]
}

fn original_path(row: &Value) -> Option<String> {
    let path = format!("{}/{}", text(row, "sourceId"), text(row, "path"));
    split(&path, true).is_ok().then_some(path)
}

fn search_page(response: &Value, cursor: &str) -> Result<Value> {
    let rows = response["items"]
        .as_array()
        .filter(|rows| rows.len() <= 12)
        .ok_or(UNAVAILABLE)?;
    let next = text(response, "nextCursor");
    if next.len() > 8192 || (!next.is_empty() && next == cursor) {
        return Err(UNAVAILABLE.into());
    }
    let items: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            let id = text(row, "id");
            if !document_id(id) {
                return None;
            }
            let name = text(row, "name");
            let mut item = json!({"name":short(name,255),"source":short(text(row,"source"),240),
            "snippet":short(text(row,"snippet"),640)});
            if let Some(path) = original_path(row) {
                item["path"] = json!(path);
            }
            if matches!(
                name.rsplit_once('.')
                    .map(|(_, ext)| ext.to_ascii_lowercase())
                    .as_deref(),
                Some("docx" | "odp" | "odt" | "pdf" | "pptx")
            ) {
                item["textPath"] = json!(format!("{INDEXED}/{id}"));
            }
            Some(item)
        })
        .collect();
    Ok(
        json!({"items":items, "nextCursor":(!next.is_empty()).then_some(next),
        "incomplete":response["searchIncomplete"]==true}),
    )
}

fn excerpt(contents: &str, offset: usize, limit: usize) -> Result<Value> {
    let remaining = contents.get(offset..).ok_or("Ungültiger Textoffset.")?;
    let end = remaining.floor_char_boundary(remaining.len().min(limit));
    // A one-byte request must still be able to advance past a Unicode character.
    let end = if end == 0 {
        remaining.chars().next().map_or(0, char::len_utf8)
    } else {
        end
    };
    Ok(
        json!({"text": &remaining[..end], "nextOffset": (end < remaining.len()).then_some(offset+end)}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_only_safe_relative_originals_and_indexed_paths() {
        let result = search_page(&json!({"nextCursor":"p2","searchIncomplete":true,"items":[
            {"id":"a".repeat(32),"name":"Manual.PDF","sourceId":"private:alice","path":"A/Manual.PDF","snippet":"ä".repeat(400)},
            {"id":"b".repeat(32),"name":"Data.xlsx","sourceId":"private:alice","path":"../Data.xlsx"},
            {"id":"invalid","name":"ignored.pdf"}
        ]}), "").unwrap();
        assert_eq!(result["items"][0]["path"], "private:alice/A/Manual.PDF");
        assert_eq!(
            result["items"][0]["textPath"],
            format!("@document/{}", "a".repeat(32))
        );
        assert_eq!(text(&result["items"][0], "snippet").len(), 640);
        assert!(result["items"][1]["textPath"].is_null() && result["items"][1]["path"].is_null());
        assert_eq!(result["items"].as_array().unwrap().len(), 2);
        assert!(search_page(&json!({"items":[],"nextCursor":"p2"}), "p2").is_err());
        assert!(split("source/../../file", true).is_err());
        assert!(split("@document/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", true).is_err());
        assert_eq!(
            split("private:alice/A/R&D.txt", true).unwrap(),
            ("private:alice", "A/R&D.txt")
        );
        assert_eq!(
            excerpt("äx", 0, 1).unwrap(),
            json!({"text":"ä","nextOffset":2})
        );
        assert!(excerpt("äx", 1, 1).is_err());
    }

    #[tokio::test]
    async fn tls_fixture_enforces_identity_and_serves_originals() {
        use std::{path::PathBuf, process::Stdio};
        use tokio::{
            io::{AsyncBufReadExt, BufReader},
            process::Command,
            time::{Duration, timeout},
        };
        struct Directory(PathBuf);
        impl Drop for Directory {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let directory = Directory(
            std::env::temp_dir().join(format!("zentrale-domainshare-{}", crate::id().unwrap())),
        );
        std::fs::create_dir(&directory.0).unwrap();
        let cert = directory.0.join("cert.pem");
        let key = directory.0.join("key.pem");
        assert!(
            Command::new("openssl")
                .args([
                    "req",
                    "-new",
                    "-x509",
                    "-nodes",
                    "-newkey",
                    "rsa:2048",
                    "-days",
                    "1",
                    "-subj",
                    "/CN=127.0.0.1",
                    "-addext",
                    "subjectAltName=IP:127.0.0.1",
                    "-keyout",
                ])
                .arg(&key)
                .arg("-out")
                .arg(&cert)
                .stderr(Stdio::null())
                .status()
                .await
                .unwrap()
                .success()
        );
        let scripted = r#"
import json, ssl, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

def pdf(commands):
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources "
        b"<< /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        b"<< /Length %d >>\nstream\n%s\nendstream" % (len(commands), commands),
    ]
    result = bytearray(b"%PDF-1.4\n")
    offsets = []
    for index, obj in enumerate(objects, 1):
        offsets.append(len(result))
        result.extend(b"%d 0 obj\n%s\nendobj\n" % (index, obj))
    start = len(result)
    result.extend(b"xref\n0 6\n0000000000 65535 f \n")
    for offset in offsets:
        result.extend(b"%010d 00000 n \n" % offset)
    result.extend(b"trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % start)
    return bytes(result)

pdf_with_text = pdf(b"BT /F1 12 Tf 72 720 Td (Example document) Tj ET")
pdf_without_text = pdf(b"0 0 10 10 re f")

class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass
    def handle(self):
        try:
            super().handle()
        except ConnectionResetError:
            pass
    def do_GET(self):
        url = urlsplit(self.path)
        params = parse_qs(url.query, keep_blank_values=True)
        user = params.get("username")
        status, content = 200, None
        if self.headers.get("Authorization") != "Bearer fixture-token" or user not in (["alice"], ["bob"]):
            status = 403
        elif url.path == "/prefix/api/agent/v1/list":
            content = {"sources": [{"id": "private:alice", "label": "Personal"}] if user == ["alice"] else []}
            if params.get("source") == ["private:alice"] and user == ["alice"]:
                content = {"items": [{"name": "Notes & Plans.txt", "type": "file", "size": 6}], "nextAfter": None}
        elif url.path == "/prefix/api/agent/v1/search" and user == ["alice"] and params.get("q") == ["notes & plans"]:
            content = {"items": [{"id": "a" * 32, "name": "Notes.pdf", "sourceId": "private:alice", "path": "Notes & Plans.txt"}]}
        elif url.path == "/prefix/api/agent/v1/documents/" + "a" * 32 and user == ["alice"]:
            content = {"text": "Indexed content"}
        elif url.path == "/prefix/api/agent/v1/documents/" + "b" * 32 and user == ["alice"]:
            content = {"text": "", "state": "ocr", "name": "Example.pdf", "extension": "pdf",
                       "sourceId": "private:alice", "path": "Example.pdf"}
        elif url.path == "/prefix/api/agent/v1/documents/" + "c" * 32 and user == ["alice"]:
            content = {"text": "", "state": "ocr-failed", "name": "Image only.pdf", "extension": "pdf"}
        elif url.path == "/prefix/api/agent/v1/documents/" + "b" * 32 + "/content" and user == ["alice"]:
            content = pdf_with_text
        elif url.path == "/prefix/api/agent/v1/documents/" + "c" * 32 + "/content" and user == ["alice"]:
            content = pdf_without_text
        elif url.path == "/prefix/api/agent/v1/file" and user == ["alice"] and params.get("source") == ["private:alice"]:
            if params.get("path") == ["redirect"]:
                self.send_response(302)
                self.send_header("Location", "/prefix/api/agent/v1/list")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            requested = params.get("path")
            if requested in (["large.bin"], ["oversize.bin"], ["truncated.bin"]):
                sizes = {"large.bin": 32 * 1024 * 1024 + 3, "oversize.bin": int(sys.argv[3]) + 1, "truncated.bin": 10}
                self.send_response(200)
                self.send_header("Content-Length", str(sizes[requested[0]]))
                self.end_headers()
                if requested == ["large.bin"]:
                    for _ in range(32):
                        self.wfile.write(bytes(1024 * 1024))
                    self.wfile.write(b"end")
                elif requested == ["truncated.bin"]:
                    self.wfile.write(b"part")
                return
            if params.get("path") == ["Notes & Plans.txt"]:
                content = b"plan!\n"
            elif params.get("path") == ["Example.pdf"]:
                content = pdf_with_text
            else:
                status = 404
        else:
            status = 404
        body = content if isinstance(content, bytes) else json.dumps(content).encode() if content is not None else b""
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

server = ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(sys.argv[1], sys.argv[2])
server.socket = context.wrap_socket(server.socket, server_side=True)
print(server.server_address[1], flush=True)
server.serve_forever()
"#;
        let mut server = Command::new("python3")
            .args(["-u", "-c", scripted])
            .arg(&cert)
            .arg(&key)
            .arg(DOWNLOAD_LIMIT.to_string())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
        let port = timeout(Duration::from_secs(5), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let direct = Network::Direct;
        let routes = Routes::new(crate::vpn::Controller::unmanaged(None));
        let address = Url::parse(&format!("https://127.0.0.1:{port}/prefix/")).unwrap();
        let mut alice = Client::new(
            address.clone(),
            Zeroizing::new("fixture-token".into()),
            "alice".into(),
        );
        alice.ca = None;
        assert_eq!(
            alice
                .list(&routes, direct, "", "")
                .await
                .unwrap_err()
                .message(),
            TLS
        );
        alice.ca = Some(cert.clone());
        assert!(alice.list(&routes, Network::Vpn, "", "").await.is_err());
        assert_eq!(
            alice.list(&routes, direct, "", "").await.unwrap()["entries"][0]["path"],
            "private:alice"
        );
        let path = "private:alice/Notes & Plans.txt";
        assert_eq!(
            alice
                .list(&routes, direct, "private:alice", "")
                .await
                .unwrap()["entries"][0]["path"],
            path
        );
        let found = alice
            .search(&routes, direct, "notes & plans", "")
            .await
            .unwrap();
        assert_eq!(found["items"][0]["path"], path);
        assert_eq!(
            alice
                .read(&routes, direct, text(&found["items"][0], "textPath"), 0, 7)
                .await
                .unwrap(),
            json!({"text":"Indexed","nextOffset":7})
        );
        assert_eq!(
            alice.read(&routes, direct, path, 0, 4).await.unwrap()["text"],
            "plan"
        );
        assert_eq!(alice.file(&routes, direct, path).await.unwrap(), b"plan!\n");
        // Developer machines may run without Poppler. The CI and runtime
        // container both install the real extractor.
        if Command::new("pdftotext")
            .arg("-v")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .is_ok_and(|status| status.success())
        {
            let indexed = format!("@document/{}", "b".repeat(32));
            let first = alice.read(&routes, direct, &indexed, 0, 7).await.unwrap();
            assert_eq!(
                first,
                json!({"text":"Example","nextOffset":7,"path":"private:alice/Example.pdf",
                    "textSource":"pdf-text-layer","indexState":"ocr"})
            );
            let rest = alice
                .read(&routes, direct, text(&first, "path"), 7, EXCERPT)
                .await
                .unwrap();
            assert_eq!(text(&rest, "text").trim(), "document");
            assert!(rest["nextOffset"].is_null());
            let blank = format!("@document/{}", "c".repeat(32));
            let failed = alice
                .read(&routes, direct, &blank, 0, EXCERPT)
                .await
                .unwrap_err();
            assert!(
                failed
                    .message()
                    .contains("Texterkennung in DomainShare ist fehlgeschlagen")
            );
        }
        let large = alice
            .download(&routes, direct, "private:alice/large.bin", &directory.0)
            .await
            .unwrap();
        let size = 32 * 1024 * 1024 + 3;
        assert_eq!(large.size, size);
        let mut db = crate::database::prepare(&directory.0.join("attachments.sqlite")).unwrap();
        let tx = db.transaction().unwrap();
        let meta = large.store(&tx, "agent", "file", "large.bin").unwrap();
        assert_eq!(meta["size"], size);
        tx.commit().unwrap();
        let row: i64 = db
            .query_row("SELECT rowid FROM attachments", [], |r| r.get(0))
            .unwrap();
        let blob = db
            .blob_open(rusqlite::MAIN_DB, "attachments", "bytes", row, true)
            .unwrap();
        assert_eq!(blob.len(), size);
        let mut tail = [0; 4];
        blob.read_at_exact(&mut tail, size - 4).unwrap();
        assert_eq!(&tail, b"\0end");
        assert_eq!(
            alice
                .download(&routes, direct, "private:alice/oversize.bin", &directory.0)
                .await
                .err()
                .unwrap()
                .message(),
            "DomainShare-Dateien dürfen höchstens 256 MiB groß sein."
        );
        assert!(
            alice
                .download(&routes, direct, "private:alice/truncated.bin", &directory.0)
                .await
                .is_err()
        );
        assert!(
            alice
                .file(&routes, direct, "private:alice/redirect")
                .await
                .is_err()
        );
        let mut bob = Client::new(
            address,
            Zeroizing::new("fixture-token".into()),
            "bob".into(),
        );
        bob.ca = Some(cert);
        assert_eq!(
            bob.list(&routes, direct, "", "").await.unwrap()["entries"],
            json!([])
        );
        assert!(bob.file(&routes, direct, path).await.is_err());
        assert!(
            bob.download(&routes, direct, path, &directory.0)
                .await
                .is_err()
        );
        server.kill().await.unwrap();
    }
}
