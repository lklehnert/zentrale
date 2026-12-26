import { test } from "node:test";
import assert from "node:assert/strict";
import { prepareE2eeV4Request } from "@nearai/inference-sdk/node";
import { venice } from "./venice.mjs";

const model = "e2ee-fixture";
const upstream = "upstream/fixture";
const body = {
  model,
  stream: false,
  messages: [{ role: "user", content: "private question" }],
  tools: [{ type: "function", function: { name: "private_tool" } }],
};

test("Venice seals the full request with the installed SDK and refuses plaintext", async () => {
  const keys = await crypto.subtle.generateKey("Ed25519", true, [
    "sign",
    "verify",
  ]);
  const publicKey = Buffer.from(
    await crypto.subtle.exportKey("raw", keys.publicKey),
  ).toString("hex");
  let sent = false;
  const sdk = {
    prepareE2eeV4Request,
    verifyGatewayAttestation: async ({ clientBinding, attestation }) => {
      assert.equal(attestation.nonce, clientBinding.nonce);
    },
    verifyModelAttestation: async ({ attestation, policy, clientBinding }) => {
      assert.equal(policy.gpuEvidence, "required");
      assert.equal(attestation.nonce, clientBinding.nonce);
      return { signingPublicKey: publicKey };
    },
  };
  await assert.rejects(
    venice("fixture", body, sdk, async (url, init) => {
      const { pathname, searchParams, origin } = new URL(url);
      assert.equal(origin, "https://api.venice.ai");
      assert.equal(init.redirect, "error");
      if (pathname.endsWith("/attestation/near/4"))
        return attestation(searchParams.get("nonce"));
      assert.equal(pathname, "/api/v1/chat/completions");
      assert.equal(init.headers["x-venice-model-id"], model);
      assert.equal(init.headers["x-venice-tee-e2ee-version"], "near-v4");
      const text = Buffer.from(init.body).toString();
      assert.doesNotMatch(text, /private/);
      const sealed = JSON.parse(text);
      assert.deepEqual(Object.keys(sealed).sort(), [
        "encrypted_request",
        "model",
        "stream",
      ]);
      assert.equal(sealed.model, upstream);
      sent = true;
      return Response.json({ choices: [] });
    }),
    /Missing encrypted response/,
  );
  assert.equal(sent, true);
});

function attestation(nonce) {
  const worker = {
    model_name: upstream,
    request_nonce: nonce,
    signing_algo: "ed25519",
    info: { tcb_info: { app_compose: "{}" } },
  };
  return Response.json({
    verified: true,
    protocol: "near-v4",
    model,
    nonce,
    upstream_model: upstream,
    gateway_attestation: worker,
    model_attestations: [worker],
  });
}

test("Venice uses the pre-send model attestation and requires a byte-bound model receipt", async () => {
  const expected = {
    id: "request-1",
    choices: [{ message: { content: "answer" } }],
  };
  const expectedWire = JSON.stringify({
    encrypted_response: "sealed-response",
  });
  const expectedRequest = "sealed-request";
  const verified = { signingPublicKey: "attested-key" };
  let verificationError = false;
  const sdk = {
    async verifyGatewayAttestation() {},
    async verifyModelAttestation() {
      if (verificationError) throw new Error("Untrusted model");
      return verified;
    },
    async prepareE2eeV4Request({ modelKey, request }) {
      assert.equal(modelKey.publicKey, verified.signingPublicKey);
      assert.deepEqual(await request.json(), { ...body, model: upstream });
      const headers = {
        "x-signing-algo": "ed25519",
        "x-client-pub-key": "client",
        "x-model-pub-key": "model",
      };
      return {
        request: new Response(expectedRequest, { headers }),
        decryptResponse: async (response) => {
          assert.equal(await response.text(), expectedWire);
          return Response.json(expected);
        },
      };
    },
    verifyModelResponse(proof) {
      assert.equal(proof.attestation, verified);
      assert.equal(Buffer.from(proof.requestBody).toString(), expectedRequest);
      assert.equal(Buffer.from(proof.responseBody).toString(), expectedWire);
      assert.equal(proof.signature.kind, "provider_tee");
    },
  };
  let signature_kind = "provider_tee";
  let posts = 0;
  const fetch = async (url) => {
    const { pathname, searchParams } = new URL(url);
    if (pathname.endsWith("/attestation/near/4"))
      return attestation(searchParams.get("nonce"));
    if (pathname.endsWith("/chat/completions")) {
      posts++;
      return new Response(expectedWire);
    }
    assert.equal(pathname, "/api/v1/tee/signature");
    assert.equal(searchParams.get("request_id"), expected.id);
    return Response.json({ signature_kind, signing_algo: "ed25519" });
  };
  assert.deepEqual(await venice("fixture", body, sdk, fetch), expected);
  signature_kind = "gateway";
  await assert.rejects(
    venice("fixture", body, sdk, fetch),
    /Missing model receipt/,
  );
  verificationError = true;
  await assert.rejects(venice("fixture", body, sdk, fetch), /Untrusted model/);
  assert.equal(posts, 2);
});
