import { test } from "node:test";
import assert from "node:assert/strict";
import { E2EE_V2_1_X25519, E2eeError, hashBody } from "@phala/aci-verifier";
import {
  ApiError,
  InferenceClient,
  VerificationError,
} from "@nearai/inference-sdk/node";
import { PrivatemodeAI } from "privatemode-ai";
import {
  nearAI,
  privatemode,
  readChatStream,
  redPillExchange,
  tinfoil,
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
  const frames = [];
  aci.fetch = async (_, options) => {
    const request = JSON.parse(options.body);
    assert.equal(request.stream, true);
    assert.deepEqual(request.stream_options, { include_usage: true });
    assert.doesNotMatch(options.body, /private/);
    return new Response(
      'data: {"id":"fake","choices":[{"index":0,"delta":{"content":"plaintext"}}]}\n\ndata: [DONE]\n\n',
      { headers: { "content-type": "text/event-stream" } },
    );
  };
  await assert.rejects(
    redPillExchange(
      aci,
      transcript,
      "fixture",
      { ...body, stream: true },
      (text, kind) => frames.push([kind, text]),
    ),
    (error) => error.failure === "stream" && error.cause instanceof E2eeError,
  );
  assert.deepEqual(frames, [
    ["progress", "request"],
    ["progress", "stream"],
  ]);
  transcript.verdict.verified = false;
  await assert.rejects(
    redPillExchange(aci, transcript, "fixture", body),
    E2eeError,
  );
  assert.equal(requests, 1);
});

function deltaEvent(delta, finish_reason = null, id = "turn") {
  return (
    "data: " +
    JSON.stringify({
      id,
      choices: [{ index: 0, delta, finish_reason }],
    }) +
    "\n\n"
  );
}

test("authenticated SSE separates live thinking, answer text and tool data", async () => {
  const frames = [];
  const encoder = new TextEncoder();
  let controller, seen;
  const stream = new ReadableStream({
    start(c) {
      controller = c;
    },
  });
  const first = new Promise((resolve) => {
    seen = resolve;
  });
  let finished = false;
  const result = readChatStream(stream, (text, kind = "answer") => {
    frames.push([kind, text]);
    if (kind === "answer") seen();
  }).then((result) => {
    finished = true;
    return result;
  });
  const initial = encoder.encode(
    deltaEvent({
      role: "assistant",
      reasoning_content: "Überlegung",
      reasoning_details: [{ type: "reasoning.text", text: "unverified" }],
    }) + deltaEvent({ content: "Grüße 🙂" }),
  );
  for (const byte of initial) controller.enqueue(Uint8Array.of(byte));
  await first;
  assert.deepEqual(frames, [
    ["thinking", "Überlegung"],
    ["answer", "Grüße 🙂"],
  ]);
  assert.equal(finished, false);
  const usage = { prompt_tokens: 9, completion_tokens: 13 };
  controller.enqueue(
    encoder.encode(
      deltaEvent({ content: "!", reasoning: "hidden" }) +
        deltaEvent({
          tool_calls: [
            {
              index: 0,
              id: "c1",
              type: "function",
              function: { name: "read", arguments: '{"file":' },
            },
            {
              index: 1,
              id: "c2",
              type: "function",
              function: { name: "list", arguments: "{" },
            },
          ],
        }) +
        deltaEvent(
          {
            tool_calls: [
              { index: 1, function: { arguments: "}" } },
              { index: 0, function: { arguments: '"private"}' } },
            ],
          },
          "tool_calls",
        ) +
        "data: " +
        JSON.stringify({ id: "turn", choices: [], usage }) +
        "\n\ndata: [DONE]\n\n",
    ),
  );
  controller.close();
  const reply = await result;
  assert.deepEqual(frames, [
    ["thinking", "Überlegung"],
    ["answer", "Grüße 🙂"],
    ["answer", "!"],
  ]);
  assert.deepEqual(reply.usage, usage);
  assert.equal(reply.choices[0].finish_reason, "tool_calls");
  assert.deepEqual(reply.choices[0].message, {
    role: "assistant",
    content: "Grüße 🙂!",
    tool_calls: [
      {
        id: "c1",
        type: "function",
        function: { name: "read", arguments: '{"file":"private"}' },
      },
      {
        id: "c2",
        type: "function",
        function: { name: "list", arguments: "{}" },
      },
    ],
  });
});

test("truncated, mixed and malformed streams cannot produce a result", async () => {
  const begin = deltaEvent({ content: "a" }),
    stop = deltaEvent({}, "stop"),
    done = "data: [DONE]\n\n";
  for (const input of [
    begin + stop,
    begin + done,
    begin + stop + done + done,
    begin + deltaEvent({}, "stop", "other") + done,
    begin + deltaEvent({ tool_calls: [{ index: 10 }] }, "tool_calls") + done,
    begin + stop + begin + done,
  ]) {
    await assert.rejects(readChatStream(new Response(input).body, () => {}));
  }
});

test("tool-only chunks report progress with no preview", async (t) => {
  let now = 0;
  t.mock.method(performance, "now", () => (now += 1100));
  const frames = [];
  const tool_calls = [
    { index: 0, id: "c1", function: { name: "test", arguments: "{}" } },
  ];
  const stream = new Response(
    deltaEvent({ tool_calls }, "tool_calls") + "data: [DONE]\n\n",
  ).body;
  const reply = await readChatStream(stream, (data, kind) =>
    frames.push([kind, data]),
  );
  assert.equal(reply.choices[0].message.tool_calls[0].id, "c1");
  assert.deepEqual(frames, [["progress", "stream"]]);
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

test("NEAR prefers post-quantum E2EE and requires a verified model response", async () => {
  let sends = 0;
  let models = [];
  let signatureKind = "gateway";
  let signer;
  let unavailable;
  const algorithms = [];
  const Fixture = class {
    constructor(options) {
      this.signingAlgo = options.signingAlgo;
      algorithms.push(this.signingAlgo);
      assert.equal(options.e2ee, true);
      assert.equal(options.e2eeVersion, 4);
      assert.equal(options.gatewayVerification.includeSpkiFingerprint, true);
      assert.equal(options.modelVerification.policy.gpuEvidence, "required");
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
    verify = async () => {
      if (this.signingAlgo === "ml-dsa-65" && unavailable) throw unavailable;
      return { models };
    };
    verifyResponse = async (id) => {
      assert.equal(id, "test-result");
      return {
        signatureKind,
        signature: { signer: { signingAlgo: signer ?? this.signingAlgo } },
        attestations: models,
      };
    };
  };
  await assert.rejects(
    nearAI("fixture", body, Fixture),
    /No model attestation/,
  );
  assert.equal(sends, 0);
  models = [{}];
  await assert.rejects(
    nearAI("fixture", body, Fixture),
    /Missing model signature/,
  );
  signatureKind = "provider_tee";
  signer = "ed25519";
  await assert.rejects(
    nearAI("fixture", body, Fixture),
    /Missing model signature/,
  );
  signer = undefined;
  assert.equal((await nearAI("fixture", body, Fixture)).id, "test-result");
  assert.deepEqual(algorithms.splice(0), Array(4).fill("ml-dsa-65"));
  assert.equal(sends, 3);

  unavailable = new ApiError({
    code: "api.http_status",
    details: { resource: "model_attestation", status: 404 },
    retryable: false,
  });
  assert.equal((await nearAI("fixture", body, Fixture)).id, "test-result");
  assert.deepEqual(algorithms.splice(0), ["ml-dsa-65", "ed25519"]);
  assert.equal(sends, 4);

  unavailable = new VerificationError({
    code: "quote.collateral_unavailable",
    retryable: true,
  });
  assert.equal((await nearAI("fixture", body, Fixture)).id, "test-result");
  assert.deepEqual(algorithms.splice(0), ["ml-dsa-65", "ed25519"]);
  assert.equal(sends, 5);

  unavailable = new VerificationError({ code: "signature.signer_mismatch" });
  await assert.rejects(
    nearAI("fixture", body, Fixture),
    (error) => error === unavailable,
  );
  assert.deepEqual(algorithms, ["ml-dsa-65"]);
  assert.equal(sends, 5);
});

test("NEAR sends live thinking and waits for the model receipt before returning", async () => {
  const { ApiError } = await import("@nearai/inference-sdk/node");
  const events = [];
  let validReceipt = false;
  let receiptPending = false;
  const Client = class {
    verify = async () => ({ models: [{}] });
    chat = {
      completions: {
        async *create(request) {
          assert.equal(request.stream, true);
          for (const [delta, finish] of [
            [{ reasoning_content: "Überlegung" }, null],
            [{ content: "Antwort" }, "stop"],
          ]) {
            yield JSON.parse(deltaEvent(delta, finish).slice(6));
          }
          events.push("EOF");
        },
      },
    };
    verifyResponse = async (id) => {
      assert.equal(id, "turn");
      events.push("receipt");
      if (receiptPending) {
        receiptPending = false;
        throw new ApiError({
          code: "api.completion_signature_unavailable",
          details: {
            providerErrorCode: "receipt_unavailable",
            providerMessage: "Model receipt unavailable",
          },
        });
      }
      return {
        signatureKind: validReceipt ? "provider_tee" : "gateway",
        signature: { signer: { signingAlgo: "ml-dsa-65" } },
        attestations: [{}],
      };
    };
  };
  const send = () =>
    nearAI(
      "fixture",
      { ...body, stream: true },
      Client,
      (text, kind = "answer") => events.push([kind, text]),
    );
  await assert.rejects(send(), /Missing model signature/);
  assert.deepEqual(events.splice(0), [
    ["progress", "request"],
    ["progress", "stream"],
    ["thinking", "Überlegung"],
    ["answer", "Antwort"],
    "EOF",
    ["progress", "verification"],
    "receipt",
  ]);
  validReceipt = true;
  receiptPending = true;
  const completed = await send();
  assert.equal(events.filter((event) => event === "EOF").length, 1);
  assert.equal(events.filter((event) => event === "receipt").length, 2);
  assert.deepEqual(completed.choices[0].message, {
    role: "assistant",
    content: "Antwort",
  });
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

test("Tinfoil streams only through an attested router and fails if creation rejects", async () => {
  const previews = [];
  let closed = false;
  let sent = 0;
  const request = { ...body, stream: true };
  const Router = {
    async create(options) {
      assert.deepEqual(options, { transport: { kind: "tls" } });
      return {
        baseURL: "https://attested-router.example/",
        async fetch(url, init) {
          sent++;
          assert.equal(
            url.href,
            "https://attested-router.example/v1/chat/completions",
          );
          assert.equal(init.redirect, "error");
          assert.deepEqual(JSON.parse(init.body), request);
          return new Response(
            deltaEvent({ content: "answer" }) +
              deltaEvent({}, "stop") +
              "data: [DONE]\n\n",
          );
        },
        async close() {
          closed = true;
        },
      };
    },
  };
  const reply = await tinfoil(
    "fixture",
    request,
    (text, kind = "answer") => previews.push([kind, text]),
    Router,
  );
  assert.equal(reply.choices[0].message.content, "answer");
  assert.deepEqual(previews, [
    ["progress", "request"],
    ["progress", "stream"],
    ["answer", "answer"],
  ]);
  assert.equal(closed, true);
  await assert.rejects(
    tinfoil("fixture", request, () => {}, {
      async create() {
        throw new Error("Unverified router");
      },
    }),
    /Unverified router/,
  );
  assert.equal(sent, 1);
});
