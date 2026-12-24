// Loopback-only fixture inside the disposable test container.
import { createServer } from "node:http";
createServer((req, res) => {
  if (
    req.method !== "GET" ||
    req.url !== "/models" ||
    req.headers.authorization !== "Bearer gpui-test"
  ) {
    res.writeHead(403).end();
    return;
  }
  res.setHeader("Content-Type", "application/json");
  res.end(
    JSON.stringify({ data: [{ id: "fixture-main", name: "Test model" }] }),
  );
}).listen(18842, "127.0.0.1");
