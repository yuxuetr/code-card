// End-to-end Node.js smoke test for `codecard_core.wasm` + CSP zero-eval audit.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { loadCodeCardWasm } from "./codecard-wasm.js";

const here = dirname(fileURLToPath(import.meta.url));
const wasmPath = join(here, "pkg/codecard_core.wasm");
const html = readFileSync(join(here, "index.html"), "utf8");
const loaderJs = readFileSync(join(here, "codecard-wasm.js"), "utf8");
const appJs = readFileSync(join(here, "app.js"), "utf8");

// 1. Strict CSP & zero dynamic evaluation audit.
assert.ok(!html.includes("'unsafe-eval'"), "index.html CSP must forbid 'unsafe-eval'");
for (const [name, src] of [
  ["codecard-wasm.js", loaderJs],
  ["app.js", appJs],
]) {
  assert.ok(!src.includes("eval("), `${name} must never call eval()`);
  assert.ok(!src.includes("new Function"), `${name} must never use new Function`);
}

// 2. Verify WASM size < 4 MiB.
const wasmBytes = readFileSync(wasmPath);
const mib = wasmBytes.byteLength / (1024 * 1024);
assert.ok(
  wasmBytes.byteLength < 4 * 1024 * 1024,
  `WASM binary must be < 4 MiB, got ${mib.toFixed(2)} MiB`,
);

// 3. Instantiate real WASM binary and execute engineInfo, validateIr, renderSvg, renderSequenceFrame.
const engine = await loadCodeCardWasm(wasmBytes);
const info = engine.engineInfo();
assert.equal(info.ir_version, "0.1");
assert.equal(info.pure_rust_regex, true);
assert.ok(info.syntax_count >= 150);
assert.equal(info.themes.length, 20, "WASM engineInfo must expose all 20 built-in themes");
assert.equal(info.backdrops.length, 10, "WASM engineInfo must expose all 10 built-in backdrops");

const pptYaml = readFileSync(join(here, "../../fixtures/ppt-tokio-mutex.codecard.yaml"), "utf8");
const rep = engine.validateIr(pptYaml);
assert.equal(rep.ok, true);
assert.equal(rep.error_count, 0);

const rendered = engine.renderSvg(pptYaml, 0);
assert.equal(rendered.ok, true);
assert.ok(rendered.svg.startsWith("<svg "));
assert.ok(!rendered.svg.includes("foreignObject"));
assert.ok(rendered.width > 500 && rendered.height > 300);

const socialYaml = readFileSync(
  join(here, "../../fixtures/social-gradient-dracula.codecard.yaml"),
  "utf8",
);
const socialRendered = engine.renderSvg(socialYaml, 0);
assert.equal(socialRendered.ok, true);
assert.ok(socialRendered.svg.includes("canvas-backdrop-grad"));
assert.ok(socialRendered.svg.includes('id="watermark"'));

const seqJson = readFileSync(join(here, "../../fixtures/video-auth-refactor.codecard.json"), "utf8");
const frame = engine.renderSequenceFrame(seqJson, 3800);
assert.equal(frame.ok, true);
assert.equal(frame.step_count, 3);
assert.ok(frame.svg.startsWith("<svg ") && !frame.svg.includes("foreignObject"));

console.log(
  `wasm_smoke_test.mjs: PASS (${mib.toFixed(2)} MiB, ${info.themes.length} themes, ${info.backdrops.length} backdrops, ${info.syntax_count} syntaxes, 0 'unsafe-eval', SVG + Gradient + Watermark + Magic Move verified)`,
);
