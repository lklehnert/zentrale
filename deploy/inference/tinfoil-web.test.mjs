import { test } from "node:test";
import assert from "node:assert/strict";
import { EnclaveHTTPClient } from "tinfoil";
import { tinfoilWeb } from "./tinfoil-web.mjs";

const search = { name: "search", arguments: { query: "public keywords" } };
const page = {
  name: "fetch",
  arguments: { urls: ["https://example.org/article"] },
};
const checked = {
  results: [
    {
      url: page.arguments.urls[0],
      title: "Article",
      content: "Public text",
      injection_check: "passed",
      status: "completed",
    },
  ],
  pii_checked: true,
  redacted_query: "never return this",
  prompt_injection: { status: "passed" },
};

function fixture(data, expected, sse = false) {
  let calls = 0,
    closed = false;
  return {
    async create(host, trust, options) {
      assert.equal(host, "websearch.tinfoil.sh");
      assert.deepEqual(trust, {
        kind: "repoPin",
        repo: "tinfoilsh/confidential-websearch",
      });
      assert.deepEqual(options, { transport: { kind: "tls" } });
      return {
        async close() {
          closed = true;
        },
        async fetch(url, init) {
          assert.equal(String(url), "https://websearch.tinfoil.sh/mcp");
          assert.equal(init.redirect, "error");
          assert.equal(init.headers.get("authorization"), "Bearer test-key");
          assert.equal(init.headers.get("X-Tinfoil-Tool-PII-Check"), "true");
          assert.equal(
            init.headers.get("X-Tinfoil-Tool-Injection-Check"),
            "true",
          );
          if (init.method === "GET") return new Response(null, { status: 405 });
          const { id, method, params } = JSON.parse(init.body);
          if (method === "notifications/initialized")
            return new Response(null, { status: 202 });
          let result;
          if (method === "initialize") {
            result = {
              protocolVersion: params.protocolVersion,
              serverInfo: { name: "fixture", version: "1" },
              capabilities: { tools: {} },
            };
          } else {
            calls++;
            assert.equal(method, "tools/call");
            assert.equal(params.name, expected.name);
            assert.deepEqual(params.arguments, expected.arguments);
            result = {
              content: [{ type: "text", text: "unverified text" }],
              structuredContent: data,
            };
          }
          const envelope = { jsonrpc: "2.0", id, result };
          if (sse)
            return new Response(
              "event: message\ndata: " + JSON.stringify(envelope) + "\n\n",
              { headers: { "Content-Type": "text/event-stream" } },
            );
          return Response.json(envelope);
        },
      };
    },
    verify() {
      assert.equal(calls, 1);
      assert.equal(closed, true);
    },
  };
}

test("Tinfoil SDK rejects an invalid attestation before sending an MCP request", async () => {
  let verified = 0;
  await assert.rejects(
    tinfoilWeb("test-key", search, {
      create(host, trust, options) {
        return EnclaveHTTPClient.create(host, trust, {
          ...options,
          fetchAttestation: async () => {
            verified++;
            return new Uint8Array([0]);
          },
        });
      },
    }),
  );
  assert.ok(verified > 0);
});

test("Tinfoil rejects redirects without replaying the bearer token", async () => {
  let requests = 0;
  await assert.rejects(
    tinfoilWeb("test-key", search, {
      async create() {
        return {
          async close() {},
          async fetch(url, init) {
            requests++;
            assert.equal(String(url), "https://websearch.tinfoil.sh/mcp");
            assert.equal(init.redirect, "error");
            return Response.redirect("https://example.org/other", 307);
          },
        };
      },
    }),
  );
  assert.equal(requests, 1);
});

test("Tinfoil search and fetch use the verified transport for JSON and SSE", async () => {
  for (const tool of [search, page]) {
    const enclave = fixture(checked, tool, tool === page);
    const result = await tinfoilWeb("test-key", tool, enclave);
    assert.equal(result.results[0].content, "Public text");
    assert.doesNotMatch(JSON.stringify(result), /never return|unverified/);
    enclave.verify();
  }
});

test("Tinfoil fetch rejects failed pages even if they contain text", async () => {
  const enclave = fixture(
    { ...checked, results: [{ ...checked.results[0], status: "failed" }] },
    page,
  );
  await assert.rejects(tinfoilWeb("test-key", page, enclave));
  enclave.verify();
});

test("Tinfoil refuses to return unfiltered content or silently retry without a filter", async () => {
  for (const data of [
    { ...checked, pii_checked: false },
    { ...checked, prompt_injection: { status: "disabled" } },
    {
      ...checked,
      results: [{ ...checked.results[0], injection_check: "disabled" }],
    },
    {
      ...checked,
      results: [{ ...checked.results[0], injection_check: "blocked" }],
    },
    { ...checked, ignored_arguments: ["query"] },
    undefined,
  ]) {
    const enclave = fixture(data, search);
    await assert.rejects(tinfoilWeb("test-key", search, enclave));
    enclave.verify();
  }
});
