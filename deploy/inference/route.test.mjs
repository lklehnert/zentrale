import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import fs from "node:fs/promises";
import https from "node:https";
import net from "node:net";
import test from "node:test";
import { protect } from "./route.mjs";

test("the proxy transports normal TLS and retains the SDK's peer checks", async (t) => {
  if (spawnSync("openssl", ["version"], { stdio: "ignore" }).error)
    return t.skip("requires OpenSSL for disposable test certificates");
  const dir = "/dev/shm/zentrale-vpn-" + randomBytes(16).toString("hex");
  await fs.mkdir(dir, { mode: 0o700 });
  const clean = new Set();
  t.after(async () => {
    for (const socket of clean) socket.destroy();
    await fs.rm(dir, { recursive: true, force: true });
  });
  const key = dir + "/test-key.pem";
  const cert = dir + "/test-cert.pem";
  assert.equal(
    spawnSync(
      "openssl",
      [
        "req",
        "-x509",
        "-nodes",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
        "-days",
        "1",
        "-subj",
        "/CN=fixture.invalid",
        "-addext",
        "subjectAltName=DNS:fixture.invalid",
        "-out",
        cert,
        "-keyout",
        key,
      ],
      { stdio: "ignore" },
    ).status,
    0,
  );
  const certificate = await fs.readFile(cert);
  const server = https.createServer(
    { key: await fs.readFile(key), cert: certificate },
    (_, response) => response.end("TLS fixture"),
  );
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  const path = dir + "/socks";
  const targets = [];
  const proxy = net.createServer((socket) => {
    clean.add(socket);
    socket.once("data", (greet) => {
      assert.deepEqual([...greet], [5, 1, 0]);
      socket.write(Buffer.from([5, 0]));
      socket.once("data", (destination) => {
        assert.deepEqual([...destination.subarray(0, 4)], [5, 1, 0, 3]);
        targets.push(destination.subarray(5, 5 + destination[4]).toString());
        assert.equal(destination.readUInt16BE(destination.length - 2), 443);
        const target = net.connect(server.address().port, "127.0.0.1");
        clean.add(target);
        target.on("error", () => socket.destroy());
        socket.on("error", () => target.destroy());
        target.once("connect", () => {
          socket.write(Buffer.from([5, 0, 0, 1, 0, 0, 0, 0, 0, 0]));
          socket.pipe(target).pipe(socket);
        });
      });
    });
  });
  proxy.listen(path);
  await once(proxy, "listening");
  t.after(() => proxy.close());
  protect({ socket: path, username: "" });
  const fetch = (check) =>
    new Promise((resolve, reject) => {
      const req = https.get(
        "https://fixture.invalid/",
        {
          agent: new https.Agent({
            ca: certificate,
            ...(check ? { checkServerIdentity: check } : {}),
          }),
        },
        async (response) => {
          let body = "";
          for await (const chunk of response) body += chunk;
          resolve(body);
        },
      );
      req.on("error", reject);
      req.setTimeout(3000, () => req.destroy(new Error("Timed out")));
    });
  assert.equal(await fetch(undefined), "TLS fixture");
  await assert.rejects(
    fetch(() => new Error("SDK rejected the peer")),
    /SDK rejected the peer/,
  );
  assert.deepEqual(targets, ["fixture.invalid", "fixture.invalid"]);
});
