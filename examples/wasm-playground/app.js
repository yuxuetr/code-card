// Zero-backend, CSP-safe browser Playground for `codecard_core.wasm`.
// Pure ES module using standard WebAssembly linear-memory ABI (zero dynamic evaluation).

import { loadCodeCardWasm } from "./codecard-wasm.js";

const SAMPLES = {
  ppt: `version: "0.1"
meta:
  slug: "tokio-mutex-guard"
  title: "Avoid Holding std::sync::Mutex Across .await"
canvas:
  preset: "ppt-16x9"
  transparent: true
  min_font_size: 16
theme:
  preset: "tokyo-night"
  chrome: "macos"
card:
  kind: "single"
  filename: "src/worker.rs"
  language: "rust"
  line_start: 18
  code: |
    pub async fn send_metric(state: &AppState, value: u64) -> Result<()> {
      let payload = {
        let mut guard = state.counter.lock()?;
        *guard += value;
        guard.snapshot()
      }; // Drop guard before .await
      state.tx.send(payload).await?;
      Ok(())
    }
  focus:
    mode: "spotlight"
    items:
      - target: { range: { start_match: "let payload = {", end_match: "};" } }
        tone: "accent"
        badge: "1"
        label: "MutexGuard dropped cleanly inside inner scope"
`,
  diff: `version: "0.1"
meta:
  slug: "auth-constant-time"
  title: "Constant-Time Signature Verification"
canvas:
  preset: "ppt-16x9"
  transparent: true
theme:
  preset: "catppuccin-mocha"
card:
  kind: "diff"
  filename: "src/auth.rs"
  language: "rust"
  before: |
    pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
      sig == expected
    }
  after: |
    use subtle::ConstantTimeEq;

    pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
      bool::from(sig.ct_eq(expected))
    }
`,
  sequence: `version: "0.1"
meta:
  slug: "magic-move-demo"
  title: "Magic Move Code Evolution"
canvas:
  preset: "video-16x9"
  transparent: true
theme:
  preset: "tokyo-night"
card:
  kind: "sequence"
  filename: "src/auth.rs"
  language: "rust"
  fps: 30
  steps:
    - id: "before"
      duration_ms: 2500
      title: "Vulnerable equality"
      code: |
        pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
          sig == expected
        }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "sig == expected" }
            tone: "danger"
    - id: "after"
      duration_ms: 2500
      transition: "magic-move"
      transition_ms: 700
      title: "Constant-time comparison"
      code: |
        use subtle::ConstantTimeEq;

        pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
          bool::from(sig.ct_eq(expected))
        }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "ct_eq" }
            tone: "success"
`,
};

const irInput = document.getElementById("ir-input");
const sampleSelect = document.getElementById("sample-select");
const svgStage = document.getElementById("svg-stage");
const lintBar = document.getElementById("lint-bar");
const engineMeta = document.getElementById("engine-meta");
const timelineBar = document.getElementById("timeline-bar");
const timelineSlider = document.getElementById("timeline-slider");
const timelineReadout = document.getElementById("timeline-readout");
const downloadBtn = document.getElementById("download-svg");

let latestSvg = "";

function formatMs(ms) {
  return `${(ms / 1000).toFixed(2)}s`;
}

async function main() {
  const engine = await loadCodeCardWasm("./pkg/codecard_core.wasm");
  const info = engine.engineInfo();
  engineMeta.textContent = `v${info.version} · IR v${info.ir_version} · ${info.syntax_count} langs`;

  function renderCurrent() {
    const res = engine.renderSvg(irInput.value, 0);
    if (!res.ok) {
      lintBar.textContent = `Error: ${res.error}`;
      lintBar.classList.add("is-error");
      return;
    }
    latestSvg = res.svg;
    svgStage.innerHTML = res.svg;
    const rep = res.report;
    lintBar.textContent = `${rep.summary} · ${Math.round(res.width)}×${Math.round(res.height)}px`;
    lintBar.classList.toggle("is-error", rep.error_count > 0);

    if (res.step_count > 1 && res.total_duration_ms > 0) {
      timelineBar.hidden = false;
      timelineSlider.max = String(res.total_duration_ms);
      timelineSlider.value = "0";
      timelineReadout.textContent = `0.00s / ${formatMs(res.total_duration_ms)}`;
    } else {
      timelineBar.hidden = true;
    }
  }

  irInput.value = SAMPLES.ppt;
  renderCurrent();

  irInput.addEventListener("input", renderCurrent);
  sampleSelect.addEventListener("change", () => {
    if (SAMPLES[sampleSelect.value]) {
      irInput.value = SAMPLES[sampleSelect.value];
      renderCurrent();
    }
  });

  timelineSlider.addEventListener("input", () => {
    const t = Number(timelineSlider.value) || 0;
    const frame = engine.renderSequenceFrame(irInput.value, t);
    if (frame.ok) {
      latestSvg = frame.svg;
      svgStage.innerHTML = frame.svg;
      timelineReadout.textContent = `${formatMs(t)} / ${formatMs(frame.total_duration_ms)}`;
    }
  });

  downloadBtn.addEventListener("click", () => {
    if (!latestSvg) return;
    const blob = new Blob([latestSvg], { type: "image/svg+xml;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "codecard.svg";
    a.click();
    URL.revokeObjectURL(url);
  });
}

main();
