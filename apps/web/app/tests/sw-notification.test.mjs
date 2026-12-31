import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SW_PATH = path.resolve(__dirname, "../public/sw.js");
const FIXTURES_DIR = path.resolve(__dirname, "../../../../crates/protocol/tests/fixtures");

function loadFixture(name) {
  return JSON.parse(fs.readFileSync(path.join(FIXTURES_DIR, name), "utf8"));
}

function createSwHarness({ clients = [] } = {}) {
  const listeners = new Map();
  const shown = [];
  const opened = [];

  let skipWaitingCalls = 0;
  const selfObj = {
    location: { origin: "https://todo.example.com" },
    addEventListener(type, fn) {
      listeners.set(type, fn);
    },
    skipWaiting: async () => {
      skipWaitingCalls += 1;
    },
    registration: {
      showNotification: async (title, options) => {
        shown.push({ title, options });
      },
    },
    clients: {
      claim: async () => {},
      matchAll: async () => clients,
      openWindow: async (url) => {
        opened.push(url);
        return { url };
      },
    },
  };

  const context = vm.createContext({
    self: selfObj,
    URL,
    caches: {
      open: async () => ({ addAll: async () => {}, put: async () => {} }),
      keys: async () => [],
      delete: async () => true,
      match: async () => undefined,
    },
    fetch: async () => {
      throw new Error("unexpected network fetch in unit test");
    },
  });

  const code = fs.readFileSync(SW_PATH, "utf8");
  vm.runInContext(code, context, { filename: SW_PATH });

  async function dispatchPush(payload) {
    let promise;
    listeners.get("push")({
      data:
        payload === null
          ? null
          : {
              json: () => payload,
              text: () => JSON.stringify(payload),
            },
      waitUntil: (p) => {
        promise = p;
      },
    });
    await promise;
  }

  async function dispatchClick(notificationData) {
    let closed = false;
    let promise;
    listeners.get("notificationclick")({
      notification: {
        data: notificationData,
        close: () => {
          closed = true;
        },
      },
      waitUntil: (p) => {
        promise = p;
      },
    });
    await promise;
    return { closed };
  }

  function dispatchMessage(data) {
    const fn = listeners.get("message");
    if (fn) fn({ data });
  }

  return {
    shown,
    opened,
    dispatchPush,
    dispatchClick,
    dispatchMessage,
    getSkipWaitingCalls: () => skipWaitingCalls,
  };
}

test("consumes item, test, legacy, and unknown-action protocol fixtures", async () => {
  const harness = createSwHarness();
  const itemFix = loadFixture("notification_item_web_push.json");
  const testFix = loadFixture("notification_test_web_push.json");
  const legacyFix = loadFixture("notification_legacy_web_push.json");
  const unknownFix = loadFixture("notification_unknown_actions_sse.json");

  await harness.dispatchPush(itemFix);
  await harness.dispatchPush(testFix);
  await harness.dispatchPush(legacyFix);
  await harness.dispatchPush(unknownFix);

  assert.equal(harness.shown.length, 4);
  assert.equal(harness.shown[0].options.data.url, "/item/01940000-0000-7000-8000-000000000101");
  assert.equal(harness.shown[0].options.tag, "odot-01940000-0000-7000-8000-000000000001");
  assert.equal(harness.shown[1].options.data.url, "/");
  assert.equal(harness.shown[1].options.data.is_test, true);
  assert.equal(harness.shown[2].options.data.url, "/item/01940000-0000-7000-8000-000000000101");
  assert.equal(harness.shown[3].options.data.url, "/item/01940000-0000-7000-8000-000000000101");
});

test("rejects cross-origin and unsupported paths, falling back to home", async () => {
  const harness = createSwHarness();
  await harness.dispatchPush({
    title: "Evil",
    url: "https://evil.example/item/01940000-0000-7000-8000-000000000101",
  });
  await harness.dispatchPush({
    title: "ProtoRel",
    url: "//evil.example/steal",
  });
  await harness.dispatchPush({
    title: "BadRoute",
    url: "/admin/secret",
  });
  assert.equal(harness.shown[0].options.data.url, "/");
  assert.equal(harness.shown[1].options.data.url, "/");
  assert.equal(harness.shown[2].options.data.url, "/");
});

test("notificationclick falls back across failing windows to openWindow", async () => {
  const focused = [];
  const failingClient = {
    url: "https://todo.example.com/",
    navigate: async () => {
      throw new Error("navigate rejected");
    },
    focus: async () => {
      focused.push("failing");
    },
  };
  const harness = createSwHarness({ clients: [failingClient] });
  const target = "/item/01940000-0000-7000-8000-000000000101";
  const { closed } = await harness.dispatchClick({ url: target });
  assert.equal(closed, true);
  assert.deepEqual(focused, []);
  assert.deepEqual(harness.opened, [`https://todo.example.com${target}`]);
});

test("notificationclick uses second healthy window if first fails navigation", async () => {
  const calls = [];
  const badClient = {
    url: "https://todo.example.com/",
    navigate: async () => {
      calls.push("bad.navigate");
      throw new Error("detached");
    },
    focus: async () => {
      calls.push("bad.focus");
    },
  };
  const goodClient = {
    url: "https://todo.example.com/all",
    navigate: async (url) => {
      calls.push(`good.navigate:${url}`);
      return goodClient;
    },
    focus: async () => {
      calls.push("good.focus");
    },
  };
  const harness = createSwHarness({ clients: [badClient, goodClient] });
  const target = "/item/01940000-0000-7000-8000-000000000101";
  await harness.dispatchClick({ url: target });
  assert.deepEqual(calls, [
    "bad.navigate",
    `good.navigate:https://todo.example.com${target}`,
    "good.focus",
  ]);
  assert.deepEqual(harness.opened, []);
});

test("message SKIP_WAITING triggers skipWaiting while unrelated messages are ignored", async () => {
  const harness = createSwHarness();
  harness.dispatchMessage(null);
  harness.dispatchMessage({ type: "PING" });
  assert.equal(harness.getSkipWaitingCalls(), 0);

  harness.dispatchMessage({ type: "SKIP_WAITING" });
  assert.equal(harness.getSkipWaitingCalls(), 1);
});

test("fetch uses network-first for HTML navigation and falls back to cache offline", async () => {
  const listeners = new Map();
  const cachedResp = { ok: true, body: "stale-shell", clone() { return this; } };
  const freshResp = { ok: true, body: "fresh-shell", clone() { return this; } };
  const puts = [];
  let online = true;

  const context = vm.createContext({
    self: {
      location: { origin: "https://todo.example.com" },
      addEventListener(type, fn) {
        listeners.set(type, fn);
      },
      skipWaiting: async () => {},
      registration: { showNotification: async () => {} },
      clients: { claim: async () => {}, matchAll: async () => [], openWindow: async () => {} },
    },
    URL,
    caches: {
      open: async () => ({
        addAll: async () => {},
        put: async (req, resp) => puts.push({ url: req.url, body: resp.body }),
      }),
      keys: async () => [],
      delete: async () => true,
      match: async () => cachedResp,
    },
    fetch: async () => {
      if (!online) throw new Error("offline");
      return freshResp;
    },
  });

  vm.runInContext(fs.readFileSync(SW_PATH, "utf8"), context, { filename: SW_PATH });

  let respPromise;
  listeners.get("fetch")({
    request: { url: "https://todo.example.com/", method: "GET", mode: "navigate" },
    respondWith: (p) => {
      respPromise = p;
    },
  });
  const onlineResult = await respPromise;
  assert.equal(onlineResult.body, "fresh-shell");
  assert.equal(puts.length, 1);

  online = false;
  listeners.get("fetch")({
    request: { url: "https://todo.example.com/settings", method: "GET", mode: "navigate" },
    respondWith: (p) => {
      respPromise = p;
    },
  });
  const offlineResult = await respPromise;
  assert.equal(offlineResult.body, "stale-shell");
});
