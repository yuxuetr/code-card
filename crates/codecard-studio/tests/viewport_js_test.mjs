// Node.js behavioral & zero-per-frame-IPC verification test for `assets/viewport.js`.
// Run with: `node crates/codecard-studio/tests/viewport_js_test.mjs`

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const viewportPath = join(here, "../assets/viewport.js");
const source = readFileSync(viewportPath, "utf8");

// 1. Static safety & architecture checks.
assert.ok(source.includes("setPointerCapture"), "must use setPointerCapture");
assert.ok(source.includes("lostpointercapture"), "must handle lostpointercapture");
assert.ok(source.includes("requestAnimationFrame"), "must use requestAnimationFrame");
assert.ok(!source.includes("eval("), "must never call eval()");
assert.ok(!source.includes("new Function"), "must never use new Function");

const { run } = await import(viewportPath);

// Lightweight DOM & window mock implementing Pointer Capture, rAF, closest(), and querySelector().
class MockElement {
  constructor(tag, attrs = {}) {
    this.tag = tag;
    this.attrs = new Map(Object.entries(attrs));
    this.style = {};
    this.children = [];
    this.parent = null;
    this.listeners = new Map();
    this.capturedPointers = new Set();
  }
  appendChild(child) {
    child.parent = this;
    this.children.push(child);
    return child;
  }
  setAttribute(k, v) {
    this.attrs.set(k, String(v));
  }
  getAttribute(k) {
    return this.attrs.has(k) ? this.attrs.get(k) : null;
  }
  removeAttribute(k) {
    this.attrs.delete(k);
  }
  hasAttribute(k) {
    return this.attrs.has(k);
  }
  matches(selector) {
    if (selector.includes(",")) {
      return selector
        .split(",")
        .map((part) => part.trim())
        .some((part) => this.matches(part));
    }
    if (selector.startsWith("[data-studio-stage=")) {
      const want = selector.slice(selector.indexOf('"') + 1, selector.lastIndexOf('"'));
      return this.getAttribute("data-studio-stage") === want;
    }
    if (selector === "[data-studio-transform]") {
      return this.hasAttribute("data-studio-transform");
    }
    if (selector === "[data-studio-viewport-ignore]") {
      return this.hasAttribute("data-studio-viewport-ignore");
    }
    if (selector === '[data-testid="studio-viewport-toolbar"]') {
      return this.getAttribute("data-testid") === "studio-viewport-toolbar";
    }
    if (selector === ".studio-stage-toolbar") {
      return (this.getAttribute("class") || "").split(/\s+/).includes("studio-stage-toolbar");
    }
    if (["svg", "button", "input", "select", "textarea", "a"].includes(selector)) {
      return this.tag === selector;
    }
    if (selector === ".codecard-callout") {
      return (this.getAttribute("class") || "").split(/\s+/).includes("codecard-callout");
    }
    if (selector === ".codecard-callout[data-entity-kind][data-entity-id]") {
      return (
        (this.getAttribute("class") || "").split(/\s+/).includes("codecard-callout") &&
        this.hasAttribute("data-entity-kind") &&
        this.hasAttribute("data-entity-id")
      );
    }
    return false;
  }
  closest(selector) {
    let cur = this;
    while (cur) {
      if (cur.matches(selector)) return cur;
      cur = cur.parent;
    }
    return null;
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null;
  }
  querySelectorAll(selector) {
    const out = [];
    const walk = (node) => {
      for (const child of node.children) {
        if (child.matches(selector)) out.push(child);
        walk(child);
      }
    };
    walk(this);
    return out;
  }
  getBoundingClientRect() {
    return { left: 100, top: 50, width: 960, height: 640, right: 1060, bottom: 690 };
  }
  setPointerCapture(id) {
    this.capturedPointers.add(id);
  }
  hasPointerCapture(id) {
    return this.capturedPointers.has(id);
  }
  releasePointerCapture(id) {
    this.capturedPointers.delete(id);
  }
  addEventListener(type, fn) {
    if (!this.listeners.has(type)) this.listeners.set(type, new Set());
    this.listeners.get(type).add(fn);
  }
  removeEventListener(type, fn) {
    this.listeners.get(type)?.delete(fn);
  }
  dispatch(type, event = {}) {
    const ev = {
      target: this,
      preventDefault() {},
      stopPropagation() {},
      ...event,
    };
    for (const fn of this.listeners.get(type) || []) {
      fn(ev);
    }
  }
}

const rafQueue = [];
let nextRafId = 1;
const windowListeners = new Map();

globalThis.window = {
  requestAnimationFrame(cb) {
    const id = nextRafId++;
    rafQueue.push({ id, cb });
    return id;
  },
  cancelAnimationFrame(id) {
    const idx = rafQueue.findIndex((item) => item.id === id);
    if (idx >= 0) rafQueue.splice(idx, 1);
  },
  addEventListener(type, fn) {
    if (!windowListeners.has(type)) windowListeners.set(type, new Set());
    windowListeners.get(type).add(fn);
  },
  removeEventListener(type, fn) {
    windowListeners.get(type)?.delete(fn);
  },
  dispatch(type, ev) {
    for (const fn of windowListeners.get(type) || []) {
      fn(ev);
    }
  },
};

function flushRaf() {
  while (rafQueue.length > 0) {
    const item = rafQueue.shift();
    item.cb(16);
  }
}

// Build DOM tree: stage -> transform -> svg -> callout group -> rect.
const stage = new MockElement("div", { "data-studio-stage": "codecard-stage-main" });
const transformEl = new MockElement("div", { "data-studio-transform": "true" });
const svg = new MockElement("svg");
const callout = new MockElement("g", {
  class: "codecard-callout",
  "data-entity-kind": "annotation",
  "data-entity-id": "snapshot_copy",
  "data-base-x": "120",
  "data-base-y": "240",
});
const calloutRect = new MockElement("rect");
callout.appendChild(calloutRect);
svg.appendChild(callout);
transformEl.appendChild(svg);
stage.appendChild(transformEl);

globalThis.document = {
  querySelector(selector) {
    if (stage.matches(selector)) return stage;
    return stage.querySelector(selector);
  },
};

// Mock bidirectional dioxus IPC channel.
const incomingQueue = [];
let pendingRecv = null;
const sent = [];

const dioxus = {
  recv() {
    if (incomingQueue.length > 0) {
      return Promise.resolve(incomingQueue.shift());
    }
    return new Promise((resolve) => {
      pendingRecv = resolve;
    });
  },
  send(msg) {
    sent.push(msg);
  },
};

function pushCmd(cmd) {
  if (pendingRecv) {
    const r = pendingRecv;
    pendingRecv = null;
    r(cmd);
  } else {
    incomingQueue.push(cmd);
  }
}

// Launch controller and wait for initial mount tick.
const runPromise = run(dioxus);
pushCmd({
  type: "init",
  stage_id: "codecard-stage-main",
  camera: { zoom: 1.0, pan_x: 20, pan_y: 10 },
  grid_step: 1,
});
await new Promise((r) => setTimeout(r, 10));

// Initial transform & stage_resize emitted once.
assert.equal(transformEl.style.transform, "matrix(1.0000, 0, 0, 1.0000, 20.00, 10.00)");
assert.equal(sent.length, 1);
assert.deepEqual(sent[0], { type: "stage_resize", width: 960, height: 640 });
sent.length = 0;

// 2. Pan test: 10 pointermove frames must produce ZERO per-frame Rust IPC, then 1 commit on pointerup.
stage.dispatch("pointerdown", { button: 0, pointerId: 1, clientX: 200, clientY: 200, target: stage });
assert.ok(stage.hasPointerCapture(1), "stage must capture pointer during pan");
for (let i = 1; i <= 10; i++) {
  stage.dispatch("pointermove", { pointerId: 1, clientX: 200 + i * 5, clientY: 200 + i * 3 });
  flushRaf();
}
assert.equal(sent.length, 0, "pan pointermove frames must send 0 Rust IPC messages");
assert.equal(transformEl.style.transform, "matrix(1.0000, 0, 0, 1.0000, 70.00, 40.00)");

stage.dispatch("pointerup", { pointerId: 1, clientX: 250, clientY: 230 });
assert.equal(sent.length, 1, "pointerup must emit exactly one camera_commit");
assert.deepEqual(sent[0], { type: "camera_commit", zoom: 1, pan_x: 70, pan_y: 40 });
sent.length = 0;

// 3. Callout drag test: 15 pointermove frames -> 0 IPC during drag, Shift snaps to 8px grid, 1 commit on pointerup.
stage.dispatch("pointerdown", {
  button: 0,
  pointerId: 2,
  clientX: 300,
  clientY: 300,
  target: calloutRect,
});
assert.ok(stage.hasPointerCapture(2), "stage must capture pointer during callout drag");
for (let i = 1; i <= 15; i++) {
  stage.dispatch("pointermove", {
    pointerId: 2,
    clientX: 300 + i * 2,
    clientY: 300 - i,
    shiftKey: true,
  });
  flushRaf();
}
assert.equal(sent.length, 0, "callout drag frames must send 0 Rust IPC messages");
assert.equal(callout.getAttribute("transform"), "translate(32.0, -16.0)");

stage.dispatch("pointerup", { pointerId: 2, clientX: 330, clientY: 285, shiftKey: true });
assert.equal(sent.length, 1, "pointerup must emit exactly one callout_move commit");
assert.deepEqual(sent[0], {
  type: "callout_move",
  entity_kind: "annotation",
  entity_id: "snapshot_copy",
  dx: 32,
  dy: -16,
});
sent.length = 0;

// 4. Escape / lostpointercapture cancels drag cleanly with 0 IPC and restores transform.
stage.dispatch("pointerdown", {
  button: 0,
  pointerId: 3,
  clientX: 300,
  clientY: 300,
  target: calloutRect,
});
stage.dispatch("pointermove", { pointerId: 3, clientX: 340, clientY: 320 });
flushRaf();
assert.equal(callout.getAttribute("transform"), "translate(40.0, 20.0)");
stage.dispatch("lostpointercapture", { pointerId: 3 });
assert.equal(callout.getAttribute("transform"), null, "lostpointercapture must clear transient transform");
assert.equal(sent.length, 0, "cancelled drag must emit 0 IPC messages");

// 5. Context menu emits viewport coordinates + hit entity outside Transform container.
stage.dispatch("contextmenu", { clientX: 412, clientY: 298, target: calloutRect });
assert.equal(sent.length, 1);
assert.deepEqual(sent[0], {
  type: "context_menu",
  client_x: 412,
  client_y: 298,
  entity_kind: "annotation",
  entity_id: "snapshot_copy",
});
sent.length = 0;

// 6. Wheel zoom settles with debounced single camera_commit.
stage.dispatch("wheel", { clientX: 500, clientY: 300, deltaX: 0, deltaY: -120, ctrlKey: true });
stage.dispatch("wheel", { clientX: 500, clientY: 300, deltaX: 0, deltaY: -120, ctrlKey: true });
flushRaf();
assert.equal(sent.length, 0, "wheel events must not send synchronous per-event IPC");
await new Promise((r) => setTimeout(r, 230));
assert.equal(sent.length, 1, "wheel burst must coalesce into one camera_commit");
assert.equal(sent[0].type, "camera_commit");
assert.ok(sent[0].zoom > 1.0, "negative deltaY must zoom in");
sent.length = 0;

// 7. Rust downlink set_camera updates transform immediately AND cancels any pending wheel commit.
stage.dispatch("wheel", { clientX: 500, clientY: 300, deltaX: 0, deltaY: -120, ctrlKey: true });
pushCmd({ type: "set_camera", zoom: 0.75, pan_x: 12, pan_y: 34 });
await new Promise((r) => setTimeout(r, 230));
assert.equal(transformEl.style.transform, "matrix(0.7500, 0, 0, 0.7500, 12.00, 34.00)");
assert.equal(sent.length, 0, "set_camera must cancel stale pending wheel commit");

// 8. Interactive controls / toolbar buttons must NEVER be hijacked by stage pointer capture.
const toolbar = new MockElement("div", {
  class: "studio-stage-toolbar",
  "data-testid": "studio-viewport-toolbar",
  "data-studio-viewport-ignore": "true",
});
const zoomInBtn = new MockElement("button");
toolbar.appendChild(zoomInBtn);
stage.appendChild(toolbar);

let prevented = false;
stage.dispatch("pointerdown", {
  button: 0,
  pointerId: 99,
  clientX: 480,
  clientY: 600,
  target: zoomInBtn,
  preventDefault() {
    prevented = true;
  },
});
assert.equal(stage.hasPointerCapture(99), false, "stage must NOT capture pointer on toolbar buttons");
assert.equal(prevented, false, "stage must NOT preventDefault on toolbar buttons");
stage.dispatch("wheel", {
  clientX: 480,
  clientY: 600,
  deltaX: 0,
  deltaY: -120,
  target: zoomInBtn,
  preventDefault() {
    prevented = true;
  },
});
assert.equal(prevented, false, "stage wheel handler must ignore interactive controls");
stage.dispatch("contextmenu", {
  clientX: 480,
  clientY: 600,
  target: zoomInBtn,
  preventDefault() {
    prevented = true;
  },
});
assert.equal(prevented, false, "stage contextmenu handler must ignore interactive controls");
assert.equal(sent.length, 0, "toolbar button interactions must emit 0 stage IPC");

pushCmd({ type: "destroy" });
await runPromise;
assert.equal(stage.__codecardViewportCleanup, undefined, "destroy must unregister cleanup hook");

console.log("viewport_js_test.mjs: ALL 8 SUITES PASSED (0 per-frame IPC verified)");
