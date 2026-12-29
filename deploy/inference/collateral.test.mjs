import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import { collateralFetch } from "./collateral.mjs";

const INTEL =
  "https://api.trustedservices.intel.com/tdx/certification/v4/tcb?fmspc=abcdef012345";
const ISSUER = "tcb-info-issuer-chain";

test("another SDK process serves a current certificate hit while the refresh is unavailable", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "zentrale-collateral-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const path = join(dir, "cache.sqlite");
  let time = Date.UTC(2026, 10, 4);
  let calls = 0;
  const body = JSON.stringify({
    tcbInfo: { nextUpdate: new Date(time + 15 * 60_000).toISOString() },
    signature: "test",
  });
  const opts = { now: () => time };
  const first = collateralFetch(path, {
    ...opts,
    transport: async () => {
      calls++;
      return new Response(body, { headers: { [ISSUER]: "fixture-chain" } });
    },
  });
  assert.equal(await (await first(INTEL)).text(), body);
  assert.equal(calls, 1);

  time += 6 * 60_000;
  let failRefresh;
  const blocked = new Promise((_, reject) => {
    failRefresh = reject;
  });
  const next = collateralFetch(path, {
    ...opts,
    transport: async () => {
      calls++;
      return blocked;
    },
  });
  // The download remains pending after both reads have completed.
  const hit = await next(INTEL);
  assert.equal(await hit.text(), body);
  assert.equal(hit.headers.get(ISSUER), "fixture-chain");
  assert.equal(await (await next(INTEL)).text(), body);
  assert.equal(calls, 2);
  failRefresh(new Error("vendor unavailable"));

  const readOnly = collateralFetch(path, {
    ...opts,
    readOnly: true,
    transport: async () => {
      calls++;
      throw new Error("vendor unavailable");
    },
  });
  assert.equal(await (await readOnly(INTEL)).text(), body);
  assert.equal(calls, 2);
  time += 10 * 60_000;
  await assert.rejects(readOnly(INTEL), /vendor unavailable/);
  assert.equal(calls, 3);
});

test("private verification reads cache hits and never records a miss", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "zentrale-collateral-private-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const path = join(dir, "cache.sqlite");
  const time = Date.UTC(2026, 10, 4);
  const body = JSON.stringify({
    tcbInfo: { nextUpdate: new Date(time + 5_000).toISOString() },
  });
  const init = collateralFetch(path, {
    now: () => time,
    transport: async () => new Response(body),
  });
  const db = new DatabaseSync(path, { readOnly: true });
  t.after(() => db.close());
  const privateFetch = collateralFetch(path, {
    now: () => time,
    readOnly: true,
    transport: async () => new Response(body),
    fallback: async () => new Response("ordinary request"),
  });
  assert.equal(await (await privateFetch(INTEL)).text(), body);
  assert.equal(db.prepare("SELECT count(*) AS n FROM collateral").get().n, 0);
  assert.equal(
    await (
      await privateFetch(INTEL, { headers: { Authorization: "fixture" } })
    ).text(),
    "ordinary request",
  );
  assert.equal(await (await init(INTEL)).text(), body);
  assert.equal(db.prepare("SELECT count(*) AS n FROM collateral").get().n, 1);
});
