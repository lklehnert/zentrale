import { redPill, nearAI, privatemode } from "./clients.mjs";

// stdout is exclusively the result pipe. SDK errors can include request data.
async function main() {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  const { kind, apiKey, body } = JSON.parse(Buffer.concat(chunks).toString());
  if (kind === "tinfoil-web") {
    const { tinfoilWeb } = await import("./tinfoil-web.mjs");
    return { status: 200, result: await tinfoilWeb(apiKey, body) };
  }
  if (!apiKey || body.stream !== false || !body.model || !body.messages?.length)
    throw new Error();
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
