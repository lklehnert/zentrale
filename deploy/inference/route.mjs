// Give the SDK its normal TLS socket over the chat's Unix-only route.
// Certificate validation, key pinning and negotiated groups stay with the SDK.
import net from "node:net";
import tls from "node:tls";
import { once } from "node:events";
import { syncBuiltinESMExports } from "node:module";
import { Duplex } from "node:stream";

async function read(socket, length) {
  while (!socket.destroyed) {
    const bytes = socket.read(length);
    if (bytes?.length === length) return bytes;
    if (socket.readableEnded) break;
    await once(socket, "readable");
  }
  throw new Error("Incomplete SOCKS response");
}

async function negotiate(socket, host, port, username) {
  await once(socket, "connect");
  socket.write(Buffer.from([5, 1, username ? 2 : 0]));
  const [version, method] = await read(socket, 2);
  if (version !== 5 || method !== (username ? 2 : 0))
    throw new Error("SOCKS authentication unavailable");
  if (username) {
    socket.write(
      Buffer.from(
        "\x01" + String.fromCharCode(username.length) + username + "\x03tor",
      ),
    );
    const auth = await read(socket, 2);
    if (auth[0] !== 1 || auth[1] !== 0)
      throw new Error("SOCKS authentication failed");
  }
  const dest = Buffer.from(host);
  socket.write(
    Buffer.concat([
      Buffer.from([5, 1, 0, 3, dest.length]),
      dest,
      Buffer.from([port >> 8, port & 255]),
    ]),
  );
  const [ok, code, reserved, type] = await read(socket, 4);
  if (ok !== 5 || code !== 0 || reserved !== 0 || ![1, 3, 4].includes(type))
    throw new Error("SOCKS connection failed");
  const size = type === 3 ? (await read(socket, 1))[0] : type === 1 ? 4 : 16;
  await read(socket, size + 2);
}

export function protect({ socket: path, username }) {
  if (
    typeof path !== "string" ||
    !/^\/dev\/shm\/zentrale-(?:tor|vpn)-[0-9a-f]{32}\/socks$/.test(path) ||
    !/^(?:[0-9a-f]{32})?$/.test(username)
  )
    throw new Error("Invalid TLS route");

  const connect = tls.connect;
  tls.connect = function (options, callback) {
    if (options.socket) return connect.call(this, options, callback);
    const host = options.hostname || options.host || options.servername;
    const port = Number(options.port ?? 443);
    if (
      !/^[a-zA-Z0-9.-]{1,253}$/.test(host) ||
      !Number.isInteger(port) ||
      port < 1 ||
      port > 65535
    )
      throw new Error("Invalid TLS destination");
    const raw = net.createConnection({ path });
    raw.setTimeout(30000, () =>
      raw.destroy(new Error("SOCKS route timed out")),
    );
    // TLS may write while the proxy handshake is in flight. All encrypted
    // writes stay queued until the relay has acknowledged the destination.
    const ready = negotiate(raw, host, port, username);
    const stream = new Duplex({
      read() {
        ready.then(
          () => raw.resume(),
          () => {},
        );
      },
      write(chunk, encoding, done) {
        ready.then(() => raw.write(chunk, encoding, done), done);
      },
      final(done) {
        ready.then(() => raw.end(done), done);
      },
      destroy(error, done) {
        raw.destroy();
        done(error);
      },
    });
    raw.on("error", (error) => stream.destroy(error));
    raw.on("end", () => stream.push(null));
    raw.on("close", () => {
      if (!raw.readableEnded) stream.destroy();
    });
    ready.then(
      () => {
        raw.setTimeout(0);
        raw.pause();
        raw.on("data", (chunk) => {
          if (!stream.push(chunk)) raw.pause();
        });
        // Readable events were only used while parsing the SOCKS handshake.
        raw.resume();
      },
      (error) => stream.destroy(error),
    );
    try {
      return connect.call(this, { ...options, host, socket: stream }, callback);
    } catch (error) {
      stream.destroy();
      throw error;
    }
  };
  syncBuiltinESMExports();
}
