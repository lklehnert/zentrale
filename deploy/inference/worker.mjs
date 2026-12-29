import { once } from "node:events";

// Only authenticated streams may emit newline-delimited preview frames. The final SDK
// reply always extends to EOF. Never copy errors or raw SSE into the pipe.
async function preview(text, kind = "preview") {
  if (!process.stdout.write(JSON.stringify({ [kind]: text }) + "\n"))
    await once(process.stdout, "drain");
}

async function main() {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  const { kind, apiKey, body, network, collateral } = JSON.parse(
    Buffer.concat(chunks).toString(),
  );
  if (network) (await import("./route.mjs")).protect(network);
  if (kind === "nearai") {
    const { collateralFetch } = await import("./collateral.mjs");
    globalThis.fetch = collateralFetch(collateral?.path, {
      readOnly: collateral?.readOnly,
    });
  }
  const { redPill, nearAI, privatemode, tinfoil } =
    await import("./clients.mjs");
  if (kind === "tinfoil-web") {
    const { tinfoilWeb } = await import("./tinfoil-web.mjs");
    return { status: 200, result: await tinfoilWeb(apiKey, body) };
  }
  if (!apiKey || !body.model || !body.messages?.length) throw new Error();
  const streaming = {
    redpill: redPill,
    nearai: (key, request, update) => nearAI(key, request, undefined, update),
    tinfoil,
  }[kind];
  if (streaming && body.stream === true)
    return { status: 200, result: await streaming(apiKey, body, preview) };
  if (body.stream !== false) throw new Error();
  if (kind === "venice") {
    const { venice } = await import("./venice.mjs");
    return { status: 200, result: await venice(apiKey, body) };
  }
  const run = new Map([
    ["redpill", redPill],
    ["nearai", nearAI],
    ["privatemode", privatemode],
    ["tinfoil", tinfoil],
  ]).get(kind);
  return { status: 200, result: await run(apiKey, body) };
}

const reply = await main().catch((error) => ({
  status: Number.isInteger(error?.status) ? error.status : 0,
  failure: [
    "gateway-proof",
    "serving-proof",
    "evidence-unavailable",
    "stream",
  ].includes(error?.failure)
    ? error.failure
    : undefined,
}));
process.stdout.write(JSON.stringify(reply), () => process.exit(0));
