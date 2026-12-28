// Isolated issuer with an ephemeral signing key and no external network.
import { expect, request } from "@playwright/test";
import { createHash, generateKeyPairSync, randomUUID, sign } from "node:crypto";
import { createServer } from "node:https";
import { spawn, spawnSync } from "node:child_process";
import { DatabaseSync } from "node:sqlite";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { once } from "node:events";

const [binary, assets] = process.argv.slice(2);
const work = mkdtempSync(join(tmpdir(), "zentrale-sso-"));
const addr = "127.0.0.1:19835";
const baseURL = "http://" + addr;
const callback = baseURL + "/auth/oidc/callback";
const args = [
  "-addr",
  addr,
  "-db",
  join(work, "users.sqlite"),
  "-frontend",
  assets,
];
const { privateKey, publicKey } = generateKeyPairSync("rsa", {
  modulusLength: 2048,
});
const issuerKey = join(work, "issuer.key");
const issuerCert = join(work, "issuer.pem");
const certificate = spawnSync("openssl", [
  "req",
  "-x509",
  "-newkey",
  "rsa:2048",
  "-nodes",
  "-days",
  "1",
  "-subj",
  "/CN=authentik.test",
  "-addext",
  "subjectAltName=DNS:authentik.test",
  "-keyout",
  issuerKey,
  "-out",
  issuerCert,
]);
expect(certificate.status).toBe(0);
const hash = (s) => createHash("sha256").update(s).digest();
const encode = (v) => Buffer.from(JSON.stringify(v)).toString("base64url");
const pending = new Map();
let grants = 0;
const provider = createServer(
  {
    key: readFileSync(issuerKey),
    cert: readFileSync(issuerCert),
  },
  async (req, res) => {
    res.setHeader("Content-Type", "application/json");
    const reply = (value) => res.end(JSON.stringify(value));
    if (req.url === "/.well-known/openid-configuration") {
      return reply({
        issuer,
        authorization_endpoint: issuer + "/authorize",
        token_endpoint: issuer + "/token",
        jwks_uri: issuer + "/keys",
        response_types_supported: ["code"],
        subject_types_supported: ["public"],
        id_token_signing_alg_values_supported: ["RS256"],
        token_endpoint_auth_methods_supported: ["client_secret_basic"],
      });
    }
    if (req.url === "/keys") {
      return reply({
        keys: [
          {
            ...publicKey.export({ format: "jwk" }),
            kid: "fixture",
            alg: "RS256",
            use: "sig",
          },
        ],
      });
    }
    if (
      req.url !== "/token" ||
      req.method !== "POST" ||
      req.headers.authorization !==
        "Basic " + Buffer.from("zentrale:test-secret").toString("base64")
    ) {
      res.writeHead(403).end();
      return;
    }
    let raw = "";
    for await (const part of req) raw += part;
    const body = new URLSearchParams(raw);
    const grant = pending.get(body.get("code"));
    if (
      !grant ||
      body.get("redirect_uri") !== callback ||
      body.get("grant_type") !== "authorization_code" ||
      hash(body.get("code_verifier") || "").toString("base64url") !==
        grant.challenge
    ) {
      res.writeHead(400).end();
      return;
    }
    grants++;
    const now = Math.floor(Date.now() / 1000);
    const claims = {
      iss: issuer,
      sub: "person",
      aud: "zentrale",
      preferred_username: "tester",
      name: "Test Account",
      exp: now + 60,
      iat: now,
      nonce: grant.nonce,
      at_hash: hash("access").subarray(0, 16).toString("base64url"),
      ...grant.claims,
    };
    const data =
      encode({ alg: "RS256", kid: "fixture", typ: "JWT" }) +
      "." +
      encode(claims);
    const signature = sign("RSA-SHA256", Buffer.from(data), privateKey);
    if (grant.corrupt) signature[0] ^= 1;
    reply({
      access_token: "access",
      token_type: "Bearer",
      id_token: data + "." + signature.toString("base64url"),
    });
  },
);
provider.listen(0, "127.0.0.1");
await once(provider, "listening");
const issuer = "https://authentik.test:" + provider.address().port;
const env = {
  PATH: process.env.PATH,
  ZENTRALE_OIDC_ISSUER: issuer,
  ZENTRALE_OIDC_CLIENT_ID: "zentrale",
  ZENTRALE_OIDC_CLIENT_SECRET: "test-secret",
  ZENTRALE_OIDC_REDIRECT_URL: callback,
  ZENTRALE_OIDC_ADDRESS: "127.0.0.1",
  ZENTRALE_OIDC_CA_FILE: issuerCert,
};
let processUnderTest;
async function start() {
  processUnderTest = spawn(binary, args, {
    env,
    stdio: ["ignore", "inherit", "inherit"],
  });
  await expect
    .poll(async () => {
      try {
        return (await fetch(baseURL + "/healthz")).status;
      } catch {
        return 0;
      }
    })
    .toBe(204);
}
async function stop() {
  if (
    processUnderTest?.exitCode === null &&
    processUnderTest.signalCode === null
  ) {
    processUnderTest.kill();
    await once(processUnderTest, "exit");
  }
}
const tab = await request.newContext({ baseURL });
const other = await request.newContext({ baseURL });
const call = (query, variables = {}, client = tab) =>
  client.post("/api", {
    headers: { Origin: baseURL },
    data: { query, variables },
  });
const status = async (client) =>
  (await (await call("status", {}, client)).json()).status;
async function begin(client = tab, claims = {}, corrupt = false) {
  const res = await client.get("/auth/oidc/start", { maxRedirects: 0 });
  expect(res.status()).toBe(303);
  expect(res.headers()["referrer-policy"]).toBe("no-referrer");
  const next = new URL(res.headers().location);
  expect(next.origin).toBe(issuer);
  const q = next.searchParams;
  expect(q.get("client_id")).toBe("zentrale");
  expect(q.get("response_type")).toBe("code");
  expect(q.get("redirect_uri")).toBe(callback);
  expect(q.get("code_challenge_method")).toBe("S256");
  expect(q.get("nonce")).toBeTruthy();
  const code = randomUUID();
  pending.set(code, {
    nonce: q.get("nonce"),
    challenge: q.get("code_challenge"),
    claims,
    corrupt,
  });
  return (
    callback +
    "?" +
    new URLSearchParams({ code, state: q.get("state"), iss: issuer })
  );
}
const finish = async (url, client = tab) =>
  (await client.get(url, { maxRedirects: 0 })).status();
try {
  await start();
  const entry = await tab.get("/", { maxRedirects: 0 });
  expect(entry.status()).toBe(303);
  expect(entry.headers().location).toBe("/auth/oidc/start");
  expect(entry.headers()["cache-control"]).toBe("no-store");
  expect(await status()).toMatchObject({
    oidc: true,
    needsSetup: false,
    authenticated: false,
  });
  for (const name of ["setup", "login"]) {
    expect(
      (
        await call(name, {
          username: "admin",
          password: "valid-long-password",
          identity: { name: "Test", email: "test@example.org" },
        })
      ).ok(),
    ).toBe(false);
  }
  const cross = await begin();
  expect(await finish(cross, other)).toBe(401);
  expect(await finish(cross + "&state=duplicate")).toBe(401);
  expect(grants).toBe(0);
  for (const claims of [
    { iss: "https://other.invalid" },
    { nonce: "other" },
    { aud: "other" },
    { azp: "wrong" },
    { exp: 1 },
    { at_hash: "invalid" },
  ]) {
    expect(await finish(await begin(tab, claims))).toBe(401);
  }
  expect(await finish(await begin(tab, {}, true))).toBe(401);
  expect((await status()).authenticated).toBe(false);
  const ok = await begin();
  expect(await finish(ok)).toBe(303);
  expect(await finish(ok)).toBe(401);
  expect((await status()).user).toMatchObject({
    id: "initial-admin",
    role: "admin",
    username: "tester",
  });
  expect((await tab.get("/", { maxRedirects: 0 })).status()).toBe(200);
  expect(await finish(await begin(other, { sub: "second" }), other)).toBe(303);
  const second = (await status(other)).user;
  expect(second.role).toBe("user");
  expect(second.username).not.toBe("tester");
  expect((await call("vpnSettings")).status()).toBe(200);
  expect((await call("vpnSettings", {}, other)).status()).toBe(400);
  expect(
    (await call("configureVpn", { action: "disable" }, other)).status(),
  ).toBe(400);
  expect(
    (await call("saveUser", { input: { ...second, disabled: true } })).ok(),
  ).toBe(true);
  expect((await status(other)).authenticated).toBe(false);
  expect(await finish(await begin(other, { sub: "second" }), other)).toBe(401);
  const stale = await begin();
  await stop();
  for (const config of [
    { PATH: env.PATH },
    { ...env, LOGIN_ARGON2ID: "legacy-password" },
    { ...env, ZENTRALE_OIDC_CLIENT_SECRET: "" },
    { ...env, ZENTRALE_OIDC_ISSUER: issuer + "/other" },
    {
      ...env,
      ZENTRALE_OIDC_DIRECT: "true",
      ZENTRALE_OIDC_ISSUER: issuer.replace("https:", "http:"),
    },
    { ...env, ZENTRALE_OIDC_ADDRESS: "not-an-address" },
    { ...env, ZENTRALE_OIDC_CA_FILE: join(work, "missing-ca.pem") },
  ]) {
    const rejected = spawnSync(binary, args, { env: config, timeout: 5000 });
    expect(rejected.status).toBeGreaterThan(0);
  }
  await start();
  expect(await finish(stale)).toBe(401);
  expect((await status()).user.id).toBe("initial-admin");
  await call("logout");
  expect((await status()).authenticated).toBe(false);
  await stop();
  const old = join(mkdtempSync(join(work, "v1-")), "old.sqlite");
  const source = new DatabaseSync(old);
  source.exec(readFileSync("crates/server/tests/v1.sql", "utf8"));
  source
    .prepare(
      "INSERT INTO users(id,username,name,role,oidc_issuer,oidc_subject) VALUES('initial-admin','original','Administrator','admin',?,'person')",
    )
    .run(issuer);
  source
    .prepare(
      "INSERT INTO resources(kind,id,parent_id,data) VALUES('agent','retained','',?)",
    )
    .run(
      JSON.stringify({
        id: "retained",
        role: "main",
        name: "Vor der Migration",
        chatOwnerId: "initial-admin",
      }),
    );
  source.close();
  const imported = join(mkdtempSync(join(work, "import-")), "migrated.sqlite");
  const migration = spawnSync(binary, ["-migrate-from", old, "-db", imported], {
    env,
  });
  expect(migration.status, migration.stderr.toString()).toBe(0);
  args[args.indexOf("-db") + 1] = imported;
  await start();
  expect(await finish(await begin(tab, { preferred_username: "new" }))).toBe(
    303,
  );
  expect((await status()).user.username).toBe("original");
  const read = await call("conversation", { id: "retained" });
  expect((await read.json()).conversation.agent.name).toBe("Vor der Migration");
  console.log(
    "native OIDC login, claims, account binding, migration, restart and logout passed",
  );
} finally {
  await stop();
  await tab.dispose();
  await other.dispose();
  provider.closeAllConnections();
  provider.close();
  rmSync(work, { recursive: true, force: true });
}
