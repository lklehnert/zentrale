import { EnclaveHTTPClient } from "tinfoil";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const endpoint = new URL("https://websearch.tinfoil.sh/mcp");

export async function tinfoilWeb(
  apiKey,
  { name, arguments: args },
  Enclave = EnclaveHTTPClient,
) {
  if (!apiKey || !["search", "fetch"].includes(name)) throw new Error();
  // Node's pinned TLS transport requires TLS 1.3 and hybrid ML-KEM.
  // Never negotiate a different transport if attestation or TLS fails.
  const secure = await Enclave.create(
    endpoint.host,
    { kind: "repoPin", repo: "tinfoilsh/confidential-websearch" },
    { transport: { kind: "tls" } },
  );
  const client = new Client({ name: "zentrale", version: "1" });
  try {
    const transport = new StreamableHTTPClientTransport(endpoint, {
      fetch: async (url, init) => {
        if (String(url) !== endpoint.href) throw new Error();
        const headers = new Headers(init.headers);
        headers.set("Authorization", "Bearer " + apiKey);
        headers.set("X-Tinfoil-Tool-PII-Check", "true");
        headers.set("X-Tinfoil-Tool-Injection-Check", "true");
        const response = await secure.fetch(url, {
          ...init,
          headers,
          redirect: "error",
        });
        if (response.status >= 300 && response.status < 400) throw new Error();
        return response;
      },
    });
    await client.connect(transport);
    const result = await client.callTool({ name, arguments: args });
    const data = result.structuredContent;
    if (
      result.isError ||
      !data ||
      data.ignored_arguments?.length ||
      (name === "search" && data.pii_checked !== true) ||
      !["passed", "blocked"].includes(data.prompt_injection?.status) ||
      !Array.isArray(data.results) ||
      data.results.some(
        (item) =>
          item.injection_check !== "passed" ||
          (name === "fetch" && item.status !== "completed"),
      )
    ) {
      throw new Error("Missing or unchecked search result");
    }
    // Never return the query, classifier metadata or raw MCP errors.
    return {
      results: data.results.map(({ url, title, content, truncated }) => ({
        url,
        title,
        content,
        truncated,
      })),
    };
  } finally {
    try {
      await client.close();
    } finally {
      await secure.close();
    }
  }
}
