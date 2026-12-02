// Community mode (JASMINE_FREE=1): free for everyone, trial limits, no payments.
// Run: node --test test/community.test.mjs   (no dependencies needed)

import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { fakeDaemon } from "./fake-daemon.mjs";

const HOST_KEY = "host-secret";
const DPORT = 19171 + Math.floor(Math.random() * 500);
const GPORT = DPORT + 1000;
const G = `http://127.0.0.1:${GPORT}`;
const daemon = fakeDaemon({ apiKey: HOST_KEY });
const KEY = "jsm_zed_community_000000000000"; // $0 balance, never topped up
let gw;
const logs = [];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function req(method, path, body) {
  const r = await fetch(G + path, {
    method,
    headers: { authorization: `Bearer ${KEY}`, ...(body ? { "content-type": "application/json" } : {}) },
    body: body ? JSON.stringify(body) : undefined,
  });
  const text = await r.text();
  return { status: r.status, body: text ? JSON.parse(text) : undefined };
}

before(async () => {
  await new Promise((r) => daemon.listen(DPORT, "127.0.0.1", r));
  gw = spawn(process.execPath, ["src/server.mjs"], {
    cwd: new URL("..", import.meta.url).pathname,
    env: {
      ...process.env,
      PORT: String(GPORT),
      JASMINE_HOSTS: `h1=http://127.0.0.1:${DPORT}`,
      JASMINE_HOST_KEY: HOST_KEY,
      JASMINE_STORE: "memory",
      JASMINE_DEV_KEYS: `${KEY}:zed:0`,
      JASMINE_FREE: "1",
      RATE_VCPU_HOUR: "36",
      METER_INTERVAL_MS: "200",
      FLUSH_INTERVAL_MS: "400",
      STRIPE_SECRET_KEY: "sk_test_ignored_in_community_mode",
      STRIPE_WEBHOOK_SECRET: "whsec_test",
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  gw.stdout.on("data", (d) => logs.push(String(d)));
  gw.stderr.on("data", (d) => logs.push(String(d)));
  for (let i = 0; i < 100; i++) {
    try {
      if ((await fetch(`${G}/healthz`)).ok) return;
    } catch {}
    await sleep(50);
  }
  throw new Error(`gateway did not start:\n${logs.join("")}`);
});

after(() => {
  gw?.kill();
  daemon.close();
});

test("community mode: free compute with trial limits and short timeouts", async () => {
  const me = (await req("GET", "/v1/me")).body;
  assert.equal(me.plan, "community");
  assert.equal(me.balance_usd, null);
  assert.equal(me.limits.running, 2);

  const a = await req("POST", "/v1/sandboxes", {});
  assert.equal(a.status, 201, "a $0 account can still start sandboxes");
  const b = await req("POST", "/v1/sandboxes", {});
  assert.equal(b.status, 201);
  assert.equal((await req("POST", "/v1/sandboxes", {})).status, 429, "trial limit: 2 running");

  await sleep(800); // meter runs and charges usage; nothing should get paused
  assert.equal(daemon.sandboxes.get(a.body.id).state, "running", "never paused for credit");

  await req("DELETE", `/v1/sandboxes/${b.body.id}`);
  const c = await req("POST", "/v1/sandboxes", { timeout: 7200 });
  assert.equal(c.status, 201);
  assert.ok(c.body.timeout_at <= Math.floor(Date.now() / 1000) + 3600 + 2, "timeouts are capped at 1 hour");
  for (const s of [a, c]) await req("DELETE", `/v1/sandboxes/${s.body.id}`);
});

test("community mode: usage is recorded but never taken off a stored balance", async () => {
  // Same config the gateway runs with; each test file is its own process.
  Object.assign(process.env, { JASMINE_STORE: "memory", JASMINE_FREE: "1", JASMINE_DEV_KEYS: "jsm_paid_before_beta_0000000000:pat:5:paid" });
  const { openStore } = await import("../src/store.mjs");
  const store = await openStore();
  await store.addUsage("pat", "2026-12", "2026-12-01", { cpuS: 3600, gibS: 0, storageGibS: 0, usd: 1.25 });
  assert.equal((await store.accountByUid("pat")).balanceUsd, 5, "prepaid credit is left alone");
  assert.equal((await store.monthUsage("pat", "2026-12")).cpuS, 3600, "usage still counted");
});

test("community mode: payments are off even if Stripe keys are set", async () => {
  const r = await fetch(`${G}/billing/webhook`, { method: "POST", headers: { "stripe-signature": "t=1,v1=00" }, body: "{}" });
  assert.equal(r.status, 404);
  assert.match(logs.join(""), /payments=false, community mode/);
});
