import { once } from "node:events";

// Only RedPill may emit newline-delimited preview frames. The final SDK
// reply always extends to EOF. Never copy errors or raw SSE into the pipe.
async function preview(text) {
  if (!process.stdout.write(JSON.stringify({ preview: text }) + "\n"))
    await once(process.stdout, "drain");
}

async function main() {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  const { kind, apiKey, body, network } = JSON.parse(
    Buffer.concat(chunks).toString(),
  );
  if (network) (await import("./route.mjs")).protect(network);
  const { redPill, nearAI, privatemode } = await import("./clients.mjs");
  if (kind === "tinfoil-web") {
    const { tinfoilWeb } = await import("./tinfoil-web.mjs");
    return { status: 200, result: await tinfoilWeb(apiKey, body) };
  }
  if (!apiKey || !body.model || !body.messages?.length) throw new Error();
  if (kind === "redpill" && body.stream === true)
    return { status: 200, result: await redPill(apiKey, body, preview) };
  if (body.stream !== false) throw new Error();
  const run = new Map([
    ["redpill", redPill],
    ["nearai", nearAI],
    ["privatemode", privatemode],
  ]).get(kind);
  return { status: 200, result: await run(apiKey, body) };
}

const reply = await main().catch((error) => ({
  status: Number.isInteger(error?.status) ? error.status : 0,
}));
process.stdout.write(JSON.stringify(reply), () => process.exit(0));
