// Signed Stable release pin:
// https://github.com/Dstack-TEE/private-ai-gateway/releases/tag/gateway-stable-2026-12-24
const acceptedComposeHashes = [
  "9eb88e1681f6e177beb1fb61835f5d1bc4511970f5450798902df42082e057c6",
];

export async function redPill(apiKey, body, preview) {
  const { connectAci } = await import("@phala/aci-verifier/node");
  const { reportTranscript, E2EE_V2_1_X25519 } =
    await import("@phala/aci-verifier");
  let nonce;
  const aci = await connectAci({
    baseURL: "https://api.redpill.ai/v1",
    policy: { acceptedComposeHashes },
    serving: { requireVerified: true, requireReceipt: true },
    bootstrapFetch(url, options) {
      nonce = new URL(url).searchParams.get("nonce");
      return fetch(url, { ...options, redirect: "error" });
    },
  });
  try {
    if (!nonce) throw new Error("Missing challenge");
    // Bind both the pinned TLS connection and the field-encryption key to
    // this same fresh report. Only verified Phala inference may serve it.
    const transcript = await reportTranscript(aci.identity.report, nonce, {
      online: true,
      acceptedComposeHashes,
      channel: { e2ee: E2EE_V2_1_X25519 },
    });
    return await redPillExchange(aci, transcript, apiKey, body, preview);
  } finally {
    await aci.close();
  }
}

export async function redPillExchange(aci, transcript, apiKey, body, preview) {
  const { createE2eeFetch } = await import("@phala/aci-verifier");
  const send = createE2eeFetch({ transcript, fetch: aci.fetch });
  const payload = {
    ...body,
    ...(body.stream ? { stream_options: { include_usage: true } } : {}),
    provider: {
      aci_verified: true,
      zdr: true,
      allow_fallbacks: false,
      only: ["phala"],
    },
  };
  const response = await send(aci.baseURL + "/chat/completions", {
    method: "POST",
    redirect: "error",
    headers: {
      authorization: "Bearer " + apiKey,
      "content-type": "application/json",
    },
    body: JSON.stringify(payload),
  });
  if (!response.ok)
    throw Object.assign(new Error(), { status: response.status });
  const result = body.stream
    ? await readChatStream(response.body, preview)
    : await response.json();
  await verifyRedPillReceipt(await aci.verifyReceipt(), payload);
  return result;
}

// Read SSE only after the SDK authenticates it. Only assistant text is
// eligible for preview. Keep tool calls and usage until the stream ends.
export async function readChatStream(stream, preview) {
  const message = { role: "assistant", content: "" };
  const calls = [];
  let pending = "",
    bytes = 0,
    done = false,
    finish,
    usage,
    id;
  for await (const chunk of stream.pipeThrough(new TextDecoderStream())) {
    bytes += Buffer.byteLength(chunk);
    if (bytes > 64 * 1024 * 1024) throw new Error("Oversized stream");
    pending += chunk;
    let end;
    while ((end = pending.indexOf("\n\n")) !== -1) {
      const event = pending.slice(0, end);
      pending = pending.slice(end + 2);
      if (done || !event.startsWith("data: ")) throw new Error("Invalid SSE");
      if (event === "data: [DONE]") {
        done = true;
        continue;
      }
      const part = JSON.parse(event.slice(6));
      id ??= part.id;
      if (
        typeof id !== "string" ||
        !id ||
        part.id !== id ||
        part.error ||
        !Array.isArray(part.choices) ||
        part.choices.length > 1
      )
        throw new Error("Invalid completion chunk");
      if (part.usage != null) usage = part.usage;
      if (!part.choices.length && part.usage) continue;
      const choice = part.choices[0];
      if (finish || choice.index !== 0 || choice.error)
        throw new Error("Unexpected completion choice");
      const delta = choice.delta ?? {};
      if (
        (delta.role != null && delta.role !== "assistant") ||
        delta.function_call != null
      )
        throw new Error("Unexpected message type");
      if (delta.content != null) {
        if (typeof delta.content !== "string")
          throw new Error("Invalid content");
        message.content += delta.content;
        if (delta.content) await preview(delta.content);
      }
      if (delta.refusal != null) {
        if (typeof delta.refusal !== "string")
          throw new Error("Invalid refusal");
        message.refusal = (message.refusal ?? "") + delta.refusal;
      }
      if (delta.tool_calls != null && !Array.isArray(delta.tool_calls))
        throw new Error("Invalid tool calls");
      for (const fragment of delta.tool_calls ?? []) {
        const index = fragment.index;
        if (
          !Number.isSafeInteger(index) ||
          index < 0 ||
          index > calls.length ||
          (fragment.type != null && fragment.type !== "function")
        )
          throw new Error("Invalid tool index or type");
        const call = (calls[index] ??= {
          type: "function",
          function: { name: "", arguments: "" },
        });
        if (fragment.id != null) {
          if (
            typeof fragment.id !== "string" ||
            (call.id && call.id !== fragment.id)
          )
            throw new Error("Invalid tool ID");
          call.id = fragment.id;
        }
        for (const key of ["name", "arguments"]) {
          const value = fragment.function?.[key];
          if (value == null) continue;
          if (typeof value !== "string")
            throw new Error("Invalid tool fragment");
          call.function[key] += value;
        }
      }
      if (choice.finish_reason != null) finish = choice.finish_reason;
    }
  }
  if (
    !done ||
    pending ||
    !["stop", "tool_calls", "length", "content_filter", "error"].includes(
      finish,
    )
  )
    throw new Error("Incomplete completion stream");
  if (calls.length) message.tool_calls = calls;
  return { id, choices: [{ message, finish_reason: finish }], usage };
}

export async function verifyRedPillReceipt(
  { receipt, transcript, exchange },
  payload,
) {
  const { checkRequestBodyHash } = await import("@phala/aci-verifier");
  const required = [
    "receipt-1",
    "receipt-2",
    "receipt-4",
    "upstream-1",
    "upstream-2",
  ];
  if (
    !exchange.responseComplete ||
    receipt.model !== payload.model ||
    required.some(
      (id) =>
        !transcript.lines.some(
          (line) => line.id === id && line.status === "pass",
        ),
    ) ||
    transcript.lines.some(
      (line) => line.status === "fail" && line.id !== "receipt-3",
    )
  ) {
    throw new Error("Unverified serving receipt");
  }
  // E2EE 2.1 §8: receipt-3 binds restored compact JSON, while connectAci
  // recorded ciphertext. Check the original contents in both JSON key orders.
  const sorted = JSON.stringify(payload, (_, value) =>
    value && typeof value === "object" && !Array.isArray(value)
      ? Object.fromEntries(
          Object.keys(value)
            .sort()
            .map((key) => [key, value[key]]),
        )
      : value,
  );
  if (
    !(await checkRequestBodyHash(receipt, JSON.stringify(payload))) &&
    !(await checkRequestBodyHash(receipt, sorted))
  ) {
    throw new Error("Request receipt mismatch");
  }
}

export async function nearAI(apiKey, body, Client) {
  const sdk = await import("@nearai/inference-sdk/node");
  Client ??= sdk.InferenceClient;
  let signingAlgo = "ml-dsa-65";
  const connect = () =>
    new Client({
      apiKey,
      e2ee: true,
      e2eeVersion: 4,
      signingAlgo,
      maxRetries: 0,
      gatewayVerification: { includeSpkiFingerprint: true },
      modelVerification: { policy: { gpuEvidence: "required" } },
    });
  let client = connect();
  let proof;
  try {
    proof = await client.verify(body.model);
  } catch (error) {
    const failure = sdk.getSdkError(error)?.failure;
    if (
      failure?.code !== "policy.model_attestation_required" &&
      !(
        failure?.code === "api.http_status" &&
        failure.details.resource === "model_attestation" &&
        failure.details.status === 404
      )
    )
      throw error;
    // The pinned service had no compatible report. Retry only the preflight
    // with an attested classical key. Inference and verification run once.
    signingAlgo = "ed25519";
    client = connect();
    proof = await client.verify(body.model);
  }
  if (!proof.models.length) throw new Error("No model attestation");
  const result = await client.chat.completions.create(body);
  const verified = await client.verifyResponse(result.id);
  if (
    verified.signatureKind !== "provider_tee" ||
    verified.signature.signer.signingAlgo !== signingAlgo ||
    !verified.attestations.length
  )
    throw new Error("Missing model signature");
  return result;
}

export async function privatemode(apiKey, body, Client) {
  Client ??= (await import("privatemode-ai")).PrivatemodeAI;
  const client = new Client({ apiKey, openAIOptions: { maxRetries: 0 } });
  try {
    // The SDK establishes the hybrid X25519MLKEM768 secret using its
    // attested secret service. The proxyless endpoint is never used.
    await client.verify();
    await client.refreshSecret();
    if (!client.privatemode.readyForInference)
      throw new Error("No verified secret");
    return await client.chat.completions.create(body);
  } finally {
    client.close();
  }
}

export async function tinfoil(apiKey, body, preview, Router) {
  Router ??= (await import("tinfoil")).RouterHTTPClient;
  const router = await Router.create({ transport: { kind: "tls" } });
  try {
    const response = await router.fetch(
      new URL("/v1/chat/completions", router.baseURL),
      {
        method: "POST",
        redirect: "error",
        headers: {
          authorization: "Bearer " + apiKey,
          "content-type": "application/json",
        },
        body: JSON.stringify(body),
      },
    );
    if (!response.ok)
      throw Object.assign(new Error("Tinfoil request failed"), {
        status: response.status,
      });
    return body.stream
      ? await readChatStream(response.body, preview)
      : await response.json();
  } finally {
    await router.close();
  }
}
