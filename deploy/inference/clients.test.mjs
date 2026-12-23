import { test } from "node:test";
import assert from "node:assert/strict";
import { E2EE_V2_1_X25519, E2eeError, hashBody } from "@phala/aci-verifier";
import { InferenceClient } from "@nearai/inference-sdk/node";
import { PrivatemodeAI } from "privatemode-ai";
import {
  nearAI,
  privatemode,
  redPillExchange,
  verifyRedPillReceipt,
} from "./clients.mjs";

const body = {
  model: "test",
  messages: [
    { role: "user", content: "private question" },
    {
      role: "assistant",
      content: null,
      reasoning_content: "private reasoning",
      tool_calls: [
        {
          id: "id",
          type: "function",
          function: { name: "read", arguments: '{"path":"private filename"}' },
        },
      ],
    },
    { role: "tool", tool_call_id: "id", content: "private result" },
  ],
  stream: false,
};

test("real RedPill SDK seals content and tool arguments and refuses a plaintext answer", async () => {
  const keys = await crypto.subtle.generateKey("X25519", true, ["deriveBits"]);
  const key = Buffer.from(
    await crypto.subtle.exportKey("raw", keys.publicKey),
  ).toString("hex");
  const transcript = {
    lines: ["id-2", "id-4", "id-6"].map((id) => ({ id, status: "pass" })),
    channel: { e2ee: E2EE_V2_1_X25519 },
    verdict: { verified: true },
    verification: {
      keyset: {
        e2ee_public_keys: [{ algo: E2EE_V2_1_X25519, public_key: key }],
      },
    },
  };
  let requests = 0;
  const aci = {
    baseURL: "https://api.redpill.ai/v1",
    fetch: async (url, options) => {
      requests++;
      assert.equal(url, "https://api.redpill.ai/v1/chat/completions");
      assert.equal(options.headers.get("x-e2ee-version"), "2.1");
      assert.ok(options.headers.get("x-e2ee-request-key"));
      assert.equal(options.redirect, "error");
      assert.doesNotMatch(options.body, /private/);
      assert.deepEqual(JSON.parse(options.body).provider, {
        aci_verified: true,
        zdr: true,
        allow_fallbacks: false,
        only: ["phala"],
      });
      return Response.json({
        choices: [{ message: { content: "plaintext" } }],
      });
    },
  };
  await assert.rejects(
    redPillExchange(aci, transcript, "fixture", {
      ...body,
      provider: { zdr: false },
    }),
    E2eeError,
  );
  transcript.verdict.verified = false;
  await assert.rejects(
    redPillExchange(aci, transcript, "fixture", body),
    E2eeError,
  );
  assert.equal(requests, 1);
});

test("receipt binds both directions and verified routing", async () => {
  const audit = {
    receipt: {
      model: body.model,
      event_log: [
        {
          type: "request.received",
          body_hash: await hashBody(JSON.stringify(body)),
        },
      ],
    },
    exchange: { responseComplete: true },
    transcript: {
      lines: [
        "receipt-1",
        "receipt-2",
        "receipt-3",
        "receipt-4",
        "upstream-1",
        "upstream-2",
      ].map((id) => ({ id, status: id === "receipt-3" ? "fail" : "pass" })),
    },
  };
  await verifyRedPillReceipt(audit, body);
  await assert.rejects(verifyRedPillReceipt(audit, { ...body, messages: [] }));
  for (const line of audit.transcript.lines.filter(
    (line) => line.id !== "receipt-3",
  )) {
    line.status = "skip";
    await assert.rejects(verifyRedPillReceipt(audit, body));
    line.status = "pass";
  }
});

test("NEAR requires a verified model before sending and its signature before returning", async () => {
  let sends = 0,
    models = [],
    signatureKind = "gateway";
  class Fixture {
    constructor(options) {
      assert.equal(options.e2ee, true);
      assert.equal(options.e2eeVersion, 4);
      assert.equal(options.gatewayVerification.includeSpkiFingerprint, true);
      assert.equal(options.maxRetries, 0);
      assert.ok(new InferenceClient(options));
    }
    chat = {
      completions: {
        create: async () => {
          sends++;
          return { id: "test-result" };
        },
      },
    };
    verify = async () => ({ models });
    verifyResponse = async (id) => {
      assert.equal(id, "test-result");
      return { signatureKind, attestations: models };
    };
  }
  await assert.rejects(nearAI("fixture", body, Fixture));
  assert.equal(sends, 0);
  models = [{}];
  await assert.rejects(nearAI("fixture", body, Fixture));
  signatureKind = "provider_tee";
  assert.equal((await nearAI("fixture", body, Fixture)).id, "test-result");
  assert.equal(sends, 2);
});

test("Privatemode requires attestation and a ready SDK secret, always closes", async () => {
  const events = [];
  let ready = false;
  class Fixture {
    constructor(options) {
      assert.equal(options.openAIOptions.maxRetries, 0);
      const client = new PrivatemodeAI(options);
      assert.equal(client.privatemode.readyForInference, false);
      client.close();
    }
    privatemode = { readyForInference: ready };
    verify = async () => events.push("verify");
    refreshSecret = async () => events.push("secret");
    chat = { completions: { create: async () => events.push("send") } };
    close = () => events.push("close");
  }
  await assert.rejects(privatemode("fixture", body, Fixture));
  ready = true;
  await privatemode("fixture", body, Fixture);
  assert.deepEqual(events, [
    "verify",
    "secret",
    "close",
    "verify",
    "secret",
    "send",
    "close",
  ]);
});
