import { execFileSync } from "node:child_process";
import { createHash, X509Certificate } from "node:crypto";
import { Agent, get } from "node:https";
import { DatabaseSync } from "node:sqlite";
import { Readable } from "node:stream";

const MAX_AGE = 60 * 60_000;
const REFRESH_AFTER = 5 * 60_000;
const RETRY_AFTER = 60_000;
const MAX_BODY = 128 * 1024;
const AMD = "https://kdsintf.amd.com";
const INTEL = "https://api.trustedservices.intel.com";
const INTEL_ROOT =
  "https://certificates.trustedservices.intel.com/IntelSGXRootCA.der";
const HEADERS = [
  "content-type",
  "sgx-pck-crl-issuer-chain",
  "sgx-tcb-info-issuer-chain",
  "tcb-info-issuer-chain",
  "sgx-enclave-identity-issuer-chain",
];

function artifact(url) {
  if (url.username || url.password || url.hash) return;
  if (url.origin === AMD) {
    const resource =
      /^\/v(?:cek|lek)\/v1\/[A-Za-z0-9]+\/(crl|cert_chain|[a-fA-F0-9]{128})$/.exec(
        url.pathname,
      )?.[1];
    if (resource === "crl" && !url.search) return "crl";
    if (resource === "cert_chain" && !url.search) return "certificate";
    if (
      resource?.length === 128 &&
      /^(?:\?(?:[a-zA-Z]+SPL=\d{1,3}&?){4,6})$/.test(url.search)
    )
      return "certificate";
  }
  if (url.href === INTEL_ROOT) return "crl";
  if (url.origin !== INTEL) return;
  const resource =
    /^\/(?:sgx|tdx)\/certification\/v4\/(pckcrl|tcb|qe\/identity)$/.exec(
      url.pathname,
    )?.[1];
  if (
    resource === "pckcrl" &&
    /^\?ca=(?:platform|processor)&encoding=der$/.test(url.search)
  )
    return "crl";
  if (resource === "tcb" && /^\?fmspc=[a-fA-F0-9]{12}$/.test(url.search))
    return "tcbInfo";
  if (resource === "qe/identity" && url.search === "?update=standard")
    return "enclaveIdentity";
}

function expires(kind, bytes) {
  if (kind === "certificate") {
    const bundle = bytes
      .toString()
      .match(/-----BEGIN CERTIFICATE-----[\s\S]+?-----END CERTIFICATE-----/g);
    return Math.min(
      ...(bundle ?? [bytes]).map((value) =>
        Date.parse(new X509Certificate(value).validTo),
      ),
    );
  }
  if (kind === "crl") {
    const format =
      bytes.subarray(0, 10).toString() === "-----BEGIN" ? "PEM" : "DER";
    const value = execFileSync(
      "/usr/bin/openssl",
      ["crl", "-inform", format, "-noout", "-nextupdate"],
      {
        input: bytes,
        encoding: "utf8",
        timeout: 500,
        stdio: ["pipe", "pipe", "ignore"],
      },
    );
    return Date.parse(value.trim().replace(/^nextUpdate=/, ""));
  }
  return Date.parse(JSON.parse(bytes)[kind]?.nextUpdate);
}

function openCache(path, readOnly) {
  if (!path) return;
  try {
    const db = new DatabaseSync(path, { readOnly });
    if (!readOnly)
      db.exec(`CREATE TABLE IF NOT EXISTS collateral (
      slot INTEGER PRIMARY KEY, key TEXT NOT NULL, received INTEGER NOT NULL,
      expires INTEGER NOT NULL, refresh INTEGER NOT NULL, headers TEXT NOT NULL, body BLOB NOT NULL
    ) STRICT`);
    return db;
  } catch {
    // The verifier can still use the vendor through the chat's route.
  }
}

function tlsTransport() {
  const agent = new Agent({ keepAlive: true, maxSockets: 2 });
  return (url, signal) =>
    new Promise((resolve, reject) => {
      get(url, { agent, signal }, (response) => {
        const { statusCode: status, headers } = response;
        if (status < 200 || status > 599 || (status >= 300 && status < 400)) {
          response.resume();
          reject(new Error("Unexpected certificate service response"));
          return;
        }
        const body = [204, 205, 304].includes(status)
          ? null
          : Readable.toWeb(response);
        resolve(new Response(body, { status, headers }));
      }).once("error", reject);
    });
}

async function boundedBody(response) {
  const body = response.body?.getReader();
  const pieces = [];
  let size = 0;
  while (body) {
    const next = await body.read();
    if (next.done) break;
    size += next.value.length;
    if (size > MAX_BODY) {
      await body.cancel();
      throw new Error("Certificate service response is too large");
    }
    pieces.push(next.value);
  }
  return Buffer.concat(pieces, size);
}

// Store only public collateral, with the original issuer-chain headers. The
// vendor SDK verifies signatures, revocation, report binding and policy on use.
export function collateralFetch(
  path,
  {
    readOnly = false,
    now = Date.now,
    transport = tlsTransport(),
    fallback = globalThis.fetch,
  } = {},
) {
  const db = openCache(path, readOnly);
  const refreshes = new Map();
  const fromCache = (slot, key, time) => {
    try {
      return db
        ?.prepare(
          "SELECT * FROM collateral WHERE slot=? AND key=? AND received<=? AND expires>?",
        )
        .get(slot, key, time, time);
    } catch {
      return undefined;
    }
  };
  async function download(url, kind, slot, key, signal) {
    const response = await transport(url, signal);
    if (!db || readOnly || response.status !== 200) return response;
    const body = await boundedBody(response);
    const headers = HEADERS.flatMap((name) =>
      response.headers.has(name) ? [[name, response.headers.get(name)]] : [],
    );
    try {
      const time = now();
      const expiry = Math.min(time + MAX_AGE, expires(kind, body));
      if (expiry > time) {
        db.prepare(
          `INSERT INTO collateral VALUES (?,?,?,?,?,?,?)
          ON CONFLICT(slot) DO UPDATE SET key=excluded.key, received=excluded.received,
          expires=excluded.expires, refresh=excluded.refresh, headers=excluded.headers, body=excluded.body`,
        ).run(
          slot,
          key,
          time,
          expiry,
          Math.min(
            time + REFRESH_AFTER,
            Math.max(time + RETRY_AFTER, expiry - RETRY_AFTER),
          ),
          JSON.stringify(headers),
          body,
        );
      }
    } catch {
      // A malformed or already expired artifact never replaces a cached one.
    }
    return new Response(body, { status: 200, headers });
  }
  function refresh(url, kind, slot, key, time, entry) {
    if (readOnly || entry.refresh > time || refreshes.has(key)) return;
    try {
      // Claim one refresh across SDK processes. Hits never wait on it.
      if (
        !db
          .prepare(
            "UPDATE collateral SET refresh=? WHERE slot=? AND key=? AND refresh<=?",
          )
          .run(time + RETRY_AFTER, slot, key, time).changes
      )
        return;
    } catch {
      return;
    }
    const task = download(url, kind, slot, key, AbortSignal.timeout(10_000))
      .then((response) => response.body?.cancel())
      .catch(() => {})
      .finally(() => refreshes.delete(key));
    refreshes.set(key, task);
  }

  return async (input, init) => {
    const url = new URL(input instanceof Request ? input.url : input);
    const kind = artifact(url);
    if (!kind && url.origin !== AMD) return fallback(input, init);
    const request = new Request(input, init);
    if (request.method !== "GET" || [...request.headers].length)
      return fallback(input, init);
    request.signal.throwIfAborted();
    if (!kind) {
      // Preserve the routed transport for new AMD resources before admitting
      // their format to the cache.
      return !url.username &&
        !url.password &&
        request.redirect === "error" &&
        request.credentials === "omit"
        ? transport(url, request.signal)
        : fallback(input, init);
    }
    const key = createHash("sha256").update(url.href).digest("hex");
    // A fixed number of slots bounds storage even across many chip rotations.
    const slot = Number.parseInt(key.slice(0, 2), 16);
    const time = now();
    const entry = fromCache(slot, key, time);
    if (!entry) return download(url, kind, slot, key, request.signal);
    refresh(url, kind, slot, key, time, entry);
    return new Response(entry.body, { headers: JSON.parse(entry.headers) });
  };
}
