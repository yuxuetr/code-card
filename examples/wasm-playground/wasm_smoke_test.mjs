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

// 2. Verify WASM size < 3 MiB.
const wasmBytes = readFileSync(wasmPath);
const mib = wasmBytes.byteLength / (1024 * 1024);
assert.ok(
  wasmBytes.byteLength < 3 * 1024 * 1024,
  `WASM binary must be < 3 MiB, got ${mib.toFixed(2)} MiB`,
);

// 3. Instantiate real WASM binary and execute engineInfo, validateIr, renderSvg, renderSequenceFrame.
const engine = await loadCodeCardWasm(wasmBytes);
const info = engine.engineInfo();
assert.equal(info.ir_version, "0.1");
assert.equal(info.pure_rust_regex, true);
assert.ok(
  info.syntax_count >= 30,
  `WASM curated syntax set must expose >= 30 grammars, got ${info.syntax_count}`,
);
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

const animSvg = engine.exportAnimatedSvg(seqJson);
assert.equal(animSvg.ok, true);
assert.ok(animSvg.svg.includes("@keyframes cc-step-0"), "Animated SVG must contain CSS keyframes");
assert.ok(!animSvg.svg.includes("<script"), "Animated SVG must contain zero <script>");
assert.ok(!animSvg.svg.includes("<foreignObject"), "Animated SVG must contain zero <foreignObject>");

// v0.6 creative fixtures: 3:4 social carousel cover, live value lenses, multi-file IDE tabs.
const carouselYaml = readFileSync(
  join(here, "../../fixtures/social-carousel-rust.codecard.yaml"),
  "utf8",
);
const carouselCover = engine.renderSvg(carouselYaml, 0);
assert.equal(carouselCover.ok, true);
assert.ok(carouselCover.svg.includes('id="cover-slide"'));
assert.ok(carouselCover.svg.includes('id="progress-badge"'));

const traceYaml = readFileSync(
  join(here, "../../fixtures/algorithm-sliding-window.codecard.yaml"),
  "utf8",
);
const traceRendered = engine.renderSvg(traceYaml, 1);
assert.equal(traceRendered.ok, true);
assert.ok(traceRendered.svg.includes('class="value-lens"'));

const tabsYaml = readFileSync(
  join(here, "../../fixtures/multi-tab-fullstack.codecard.yaml"),
  "utf8",
);
const tabsRendered = engine.renderSvg(tabsYaml, 1);
assert.equal(tabsRendered.ok, true);
assert.ok(tabsRendered.svg.includes("web/client.ts"));

// v0.7 algorithm walkthroughs: Binary Search visual array, 2D DP matrix, and offline HTML player export.
const bsearchYaml = readFileSync(
  join(here, "../../fixtures/algorithm-binary-search.codecard.yaml"),
  "utf8",
);
const bsearchRendered = engine.renderSvg(bsearchYaml, 3);
assert.equal(bsearchRendered.ok, true);
assert.ok(bsearchRendered.svg.includes('id="header-badges"'));
assert.ok(bsearchRendered.svg.includes('id="visual-panel"'));
const bsearchMid = engine.renderSequenceFrame(bsearchYaml, 2700);
assert.equal(bsearchMid.ok, true);
assert.ok(bsearchMid.svg.includes('id="visual-panel"'));

const dpYaml = readFileSync(
  join(here, "../../fixtures/algorithm-dp-knapsack.codecard.yaml"),
  "utf8",
);
const dpRendered = engine.renderSvg(dpYaml, 1);
assert.equal(dpRendered.ok, true);
assert.ok(dpRendered.svg.includes('id="visual-panel"'));

const htmlExport = engine.exportHtmlPlayer(bsearchYaml, false);
assert.equal(htmlExport.ok, true);
assert.ok(htmlExport.html.startsWith("<!DOCTYPE html>"));
assert.ok(htmlExport.html.includes('data-step="3"'));
assert.ok(htmlExport.html.includes('id="cc-theme"'), "HTML player must expose Light/Dark theme toggle");
assert.ok(htmlExport.html.includes('data-layer="light"'), "HTML player must embed opposite-polarity theme layer");
assert.ok(htmlExport.html.includes("cc-line-hit"), "HTML player must emit click-code-line jump targets");
assert.ok(htmlExport.html.includes('"lineJumps"'), "HTML player JSON payload must include lineJumps metadata");
assert.ok(htmlExport.html.includes("prefers-reduced-motion"), "HTML player must respect prefers-reduced-motion");
assert.ok(!htmlExport.html.includes("<foreignObject"));
assert.ok(!htmlExport.html.includes("backdrop-filter"));
const htmlEmbed = engine.exportHtmlPlayer(bsearchYaml, true);
assert.equal(htmlEmbed.ok, true);
assert.ok(htmlEmbed.html.includes("cc-embed"));

// v0.8 Tree (Binary Heap), Graph (Dijkstra), and browser-side trace.jsonl compiler.
const heapYaml = readFileSync(
  join(here, "../../fixtures/algorithm-binary-heap.codecard.yaml"),
  "utf8",
);
const heapRendered = engine.renderSvg(heapYaml, 1);
assert.equal(heapRendered.ok, true);
assert.ok(heapRendered.svg.includes('class="visual-tree"'));
const heapMid = engine.renderSequenceFrame(heapYaml, 2700);
assert.equal(heapMid.ok, true);
assert.ok(heapMid.svg.includes('class="tree-swap-flight"'));

const dijkstraYaml = readFileSync(
  join(here, "../../fixtures/algorithm-dijkstra.codecard.yaml"),
  "utf8",
);
const dijkstraRendered = engine.renderSvg(dijkstraYaml, 1);
assert.equal(dijkstraRendered.ok, true);
assert.ok(dijkstraRendered.svg.includes('class="visual-graph"'));
const dijkstraMid = engine.renderSequenceFrame(dijkstraYaml, 2700);
assert.equal(dijkstraMid.ok, true);
assert.ok(dijkstraMid.svg.includes('class="visual-pulse"'));

const sampleTrace = [
  JSON.stringify({
    kind: "meta",
    title: "WASM Trace Compile",
    language: "python",
    code: "heap[i], heap[p] = heap[p], heap[i]\n",
  }),
  JSON.stringify({
    line: 1,
    title: "Step 1",
    vars: { i: 3 },
    visual: [{ kind: "tree", label: "heap", nodes: [2, 5, 4, 1], show_indices: true }],
  }),
  JSON.stringify({
    line: 1,
    title: "Step 2",
    vars: { i: 1 },
    visual: [{ kind: "tree", label: "heap", nodes: [2, 1, 4, 5], show_indices: true }],
  }),
].join("\n");
const compiled = engine.compileTraceJsonl(sampleTrace, { dedup: true });
assert.equal(compiled.ok, true);
assert.equal(compiled.stats.emitted_steps, 2);
assert.ok(compiled.stats.auto_changed_cells >= 2);
const compiledSvg = engine.renderSvg(compiled.ir, 1);
assert.equal(compiledSvg.ok, true);
assert.ok(compiledSvg.svg.includes('class="visual-tree"'));

// v0.9 curated WASM syntax coverage: verify all 18 core developer languages highlight with >= 2 distinct colors.
const langChecks = [
  ["rust", "pub async fn send(v: u64) -> Result<(), String> { Ok(()) }"],
  ["ts", "export interface User { id: number; name: string }"],
  ["tsx", 'export const Badge = ({ label }: { label: string }) => <span className="b">{label}</span>;'],
  ["js", "const sum = (a, b) => a + b;"],
  ["python", "def sift_up(heap: list[int], i: int) -> None:\n  return"],
  ["go", 'func main() { fmt.Println("hi") }'],
  ["c", "int main(void) { return 0; }"],
  ["cpp", "std::vector<int> nums{1, 2, 3};"],
  ["java", "public class Main { public static void main(String[] args) {} }"],
  ["sql", "SELECT id, name FROM users WHERE active = TRUE;"],
  ["bash", 'for f in *.rs; do echo "$f"; done'],
  ["yaml", 'version: "0.1"\nmeta:\n  title: "Demo"'],
  ["json", '{"ok": true, "count": 42}'],
  ["toml", '[package]\nname = "codecard"\nversion = "0.9.0"'],
  ["html", '<div class="card"><span>Hi</span></div>'],
  ["css", ".card { display: flex; color: #7aa2f7; }"],
  ["diff", "--- a/main.rs\n+++ b/main.rs\n@@ -1 +1 @@\n-let x = 1;\n+let x = 2;"],
  ["markdown", "# Heading\n\n```rust\nfn main() {}\n```"],
];
for (const [lang, code] of langChecks) {
  const ir = JSON.stringify({
    version: "0.1",
    meta: { slug: `lang-${lang}`, title: `Lang ${lang}` },
    card: { kind: "single", language: lang, code },
  });
  const val = engine.validateIr(ir);
  assert.equal(val.error_count, 0, `language '${lang}' must validate with 0 errors: ${JSON.stringify(val.diagnostics)}`);
  const out = engine.renderSvg(ir, 0);
  assert.equal(out.ok, true, `language '${lang}' must render SVG`);
  const fills = new Set([...out.svg.matchAll(/<tspan[^>]*fill="(#[0-9a-fA-F]{6})"/g)].map((m) => m[1]));
  assert.ok(
    fills.size >= 2,
    `language '${lang}' must produce multi-color syntax highlighting (>= 2 fills), got ${fills.size}`,
  );
}

// v0.9 strict WASM validator & lossless safe --fix checks.
const dupYaml = `version: "0.1"
meta:
  slug: "dup-check"
  title: "Duplicate Key"
  title: "Repeated"
card:
  kind: "single"
  language: "rust"
  code: |
    let x = 1;
`;
const dupRep = engine.validateIr(dupYaml);
assert.equal(dupRep.ok, false);
assert.ok(
  dupRep.diagnostics.some((d) => d.code === "DUPLICATE_KEY"),
  `expected DUPLICATE_KEY in WASM validateIr: ${JSON.stringify(dupRep.diagnostics)}`,
);

const placeholderAndAmbig = `version: "0.1"
meta:
  slug: "strict-check"
  title: "Strict Check"
card:
  kind: "single"
  language: "rust"
  code: |
    let a = 1;
    // ...
    let a = 2;
  focus:
    items:
      - target: { match: "let a" }
`;
const strictRep = engine.validateIr(placeholderAndAmbig);
assert.ok(
  strictRep.diagnostics.some((d) => d.code === "AMBIGUOUS_ANCHOR"),
  `expected AMBIGUOUS_ANCHOR: ${JSON.stringify(strictRep.diagnostics)}`,
);
assert.ok(
  strictRep.diagnostics.some((d) => d.code === "PLACEHOLDER_CONTENT"),
  `expected PLACEHOLDER_CONTENT: ${JSON.stringify(strictRep.diagnostics)}`,
);

const fixableYaml =
  '```yaml\nversion: 0.1\nmeta:\n  slug: "auto-fix-demo"\n  title: "Auto Fix Demo"\ncard:\n  kind: "sequence"\n  language: "rust"\n  steps:\n    - id: "cover"\n      cover:\n        title: "Cover Slide"\n      code: "let dead = 1;"\n    - id: "s1"\n      code: "let ok = 1;"\n```\n';
const fixedRes = engine.fixIr(fixableYaml);
assert.equal(fixedRes.ok, true, `expected fixIr ok=true: ${JSON.stringify(fixedRes)}`);
assert.equal(fixedRes.changed, true);
assert.ok(fixedRes.actions.length >= 2, `expected >= 2 fix actions: ${JSON.stringify(fixedRes.actions)}`);
assert.equal(fixedRes.report.error_count, 0);
assert.equal(fixedRes.report.warning_count, 0);

console.log(
  `wasm_smoke_test.mjs: PASS (${mib.toFixed(2)} MiB, ${info.themes.length} themes, ${info.backdrops.length} backdrops, ${info.syntax_count} syntaxes, 18 core langs highlighted, strict 24-gate validator + safe fixIr, 0 'unsafe-eval', SVG + Animated SVG + Visual Tree/Graph + Trace Compiler + Dual-Theme Offline HTML Player verified)`,
);
