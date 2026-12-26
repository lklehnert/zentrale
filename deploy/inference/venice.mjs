import { randomBytes } from "node:crypto";

const base = "https://api.venice.ai/api/v1";
const protocol = "near-v4";
const signingAlgo = "ed25519";
const path = "/v1/chat/completions";

function evidence(report) {
  const tcb = report.info.tcb_info;
  return {
    appCompose: (typeof tcb === "string" ? JSON.parse(tcb) : tcb).app_compose,
    eventLog: report.event_log,
    intelQuote: report.intel_quote,
    nonce: report.request_nonce,
    reportedQuoteData: report.report_data,
    signer: {
      signingAddress: report.signing_address,
      signingAlgo: report.signing_algo,
    },
  };
}

async function attestedModel(model, sdk, send) {
  const nonce = randomBytes(32).toString("hex");
  const report = await (
    await send("/tee/attestation/near/4", {
      model,
      nonce,
      signing_algo: signingAlgo,
    })
  ).json();
  if (
    report.verified !== true ||
    report.protocol !== protocol ||
    report.nonce !== nonce ||
    report.model !== model ||
    typeof report.upstream_model !== "string" ||
    !report.upstream_model
  )
    throw new Error("Unverified Venice attestation");
  const gateway = report.gateway_attestation;
  const worker = report.model_attestations?.[0];
  if (worker?.signing_algo !== signingAlgo)
    throw new Error("Missing model key");
  const policy = { acceptedTcbStatuses: ["UpToDate"] };
  await sdk.verifyGatewayAttestation({
    attestation: {
      ...evidence(gateway),
      spkiFingerprint: gateway.tls_cert_fingerprint,
    },
    clientBinding: { nonce },
    policy,
  });
  const verified = await sdk.verifyModelAttestation({
    attestation: {
      ...evidence(worker),
      signingPublicKey: worker.signing_public_key,
      nvidiaPayload: worker.nvidia_payload,
    },
    clientBinding: { nonce },
    policy: { ...policy, gpuEvidence: "required" },
  });
  if (!verified.signingPublicKey) throw new Error("Missing attested model key");
  return { upstream: report.upstream_model, verified };
}

export async function venice(apiKey, body, sdk, fetch = globalThis.fetch) {
  sdk ??= await import("@nearai/inference-sdk/node");
  async function send(path, query, init) {
    const suffix = query ? "?" + new URLSearchParams(query) : "";
    const response = await fetch(base + path + suffix, {
      ...init,
      redirect: "error",
    });
    if (!response.ok)
      throw Object.assign(new Error("Venice request failed"), {
        status: response.status,
      });
    return response;
  }

  const model = body.model;
  const { upstream, verified } = await attestedModel(model, sdk, send);
  const sealed = await sdk.prepareE2eeV4Request({
    endpointPath: path,
    modelKey: { publicKey: verified.signingPublicKey, signingAlgo },
    request: new Request(base + "/chat/completions", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ ...body, model: upstream }),
    }),
  });
  const headers = {
    authorization: "Bearer " + apiKey,
    "content-type": "application/json",
    "x-venice-model-id": model,
    "x-venice-tee-e2ee-version": protocol,
  };
  for (const header of ["signing-algo", "client-pub-key", "model-pub-key"]) {
    const value = sealed.request.headers.get("x-" + header);
    if (!value) throw new Error("Missing sealed request header");
    headers["x-venice-tee-" + header] = value;
  }
  const request = new Uint8Array(await sealed.request.arrayBuffer());
  const response = await send("/chat/completions", null, {
    method: "POST",
    headers,
    body: request,
  });
  const wire = new Uint8Array(await response.arrayBuffer());
  const envelope = JSON.parse(new TextDecoder().decode(wire));
  if (
    typeof envelope.encrypted_response !== "string" ||
    !envelope.encrypted_response
  )
    throw new Error("Missing encrypted response");
  const result = await (
    await sealed.decryptResponse(
      new Response(wire, { headers: response.headers }),
    )
  ).json();
  if (typeof result.id !== "string" || !result.id)
    throw new Error("Missing receipt ID");
  const receipt = await (
    await send(
      "/tee/signature",
      { model, request_id: result.id, signing_algo: signingAlgo },
      { headers: { "x-venice-tee-e2ee-version": protocol } },
    )
  ).json();
  if (
    receipt.signature_kind !== "provider_tee" ||
    receipt.signing_algo !== signingAlgo
  )
    throw new Error("Missing model receipt");
  sdk.verifyModelResponse({
    attestation: verified,
    requestBody: request,
    responseBody: wire,
    signature: {
      kind: receipt.signature_kind,
      signature: receipt.signature,
      signedText: receipt.text,
      signer: { signingAddress: receipt.signing_address, signingAlgo },
    },
  });
  return result;
}
