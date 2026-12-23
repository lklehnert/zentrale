// Reviewed gateway-stable-2026-12-19. Never obtain a replacement pin from
// the same server as the attestation at runtime.
const acceptedComposeHashes = [
  "13af36ec0cfa0862bed46d765e7a0a9e2a77e18e91f084922677b250cb146641",
];

export async function redPill(apiKey, body) {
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
    return await redPillExchange(aci, transcript, apiKey, body);
  } finally {
    await aci.close();
  }
}

export async function redPillExchange(aci, transcript, apiKey, body) {
  const { createE2eeFetch } = await import("@phala/aci-verifier");
  const send = createE2eeFetch({ transcript, fetch: aci.fetch });
  const payload = {
    ...body,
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
  const result = await response.json();
  await verifyRedPillReceipt(await aci.verifyReceipt(), payload);
  return result;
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
  Client ??= (await import("@nearai/inference-sdk/node")).InferenceClient;
  const client = new Client({
    apiKey,
    e2ee: true,
    e2eeVersion: 4,
    maxRetries: 0,
    gatewayVerification: { includeSpkiFingerprint: true },
  });
  const proof = await client.verify(body.model);
  if (!proof.models.length) throw new Error("No model attestation");
  const result = await client.chat.completions.create(body);
  const verified = await client.verifyResponse(result.id);
  if (
    verified.signatureKind !== "provider_tee" ||
    !verified.attestations.length
  ) {
    throw new Error("Missing model signature");
  }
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
