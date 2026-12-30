// Zero-backend, CSP-safe browser Playground for `codecard_core.wasm`.
// Pure ES module using standard WebAssembly linear-memory ABI (zero dynamic evaluation).

import { loadCodeCardWasm } from "./codecard-wasm.js";

const SAMPLES = {
  ppt: `version: "0.1"
meta:
  slug: "tokio-mutex-guard"
  title: "Avoid Holding std::sync::Mutex Across .await"
  watermark: "@codecard · Pure Rust"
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
  social: `version: "0.1"
meta:
  slug: "social-gradient-dracula"
  title: "Zero-Copy Async Pipeline in Pure Rust"
  subtitle: "20 WCAG-AA themes + pure-vector linearGradient backdrops"
  watermark: "@codecard · github.com/yuxuetr/code-card"
canvas:
  preset: "ppt-16x9"
  padding: 40
  transparent: true
  backdrop: "sunset"
  min_font_size: 16
theme:
  preset: "dracula"
  chrome: "macos"
card:
  kind: "single"
  filename: "src/pipeline.rs"
  language: "rust"
  line_start: 1
  code: |
    pub async fn stream_frames(rx: &mut Receiver<Frame>, out: &mut impl Write) -> Result<usize> {
      let mut total = 0usize;
      while let Some(frame) = rx.recv().await {
        let rgba = frame.into_straight_rgba();
        out.write_all(&rgba)?;
        total += 1;
      }
      Ok(total)
    }
  focus:
    mode: "spotlight"
    items:
      - target: { range: { start_match: "let rgba =", end_match: "out.write_all" } }
        tone: "accent"
        badge: "1"
        label: "Zero temp files — stream RGBA straight into FFmpeg stdin"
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
const themeSelect = document.getElementById("theme-select");
const backdropSelect = document.getElementById("backdrop-select");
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

function patchIrField(source, section, key, valueOrNull) {
  const trimmed = source.trimStart();
  if (trimmed.startsWith("{")) {
    try {
      const parsed = JSON.parse(source);
      if (!parsed[section] || typeof parsed[section] !== "object") {
        parsed[section] = {};
      }
      if (valueOrNull === null) {
        delete parsed[section][key];
      } else {
        parsed[section][key] = valueOrNull;
      }
      return JSON.stringify(parsed, null, 2);
    } catch {
      return source;
    }
  }

  const lines = source.split("\n");
  const secHeader = `${section}:`;
  let secIdx = lines.findIndex((l) => l.trim() === secHeader && !l.startsWith(" "));
  if (secIdx === -1) {
    if (valueOrNull === null) return source;
    return `${source.trimEnd()}\n${secHeader}\n  ${key}: "${valueOrNull}"\n`;
  }
  let endIdx = lines.length;
  for (let i = secIdx + 1; i < lines.length; i += 1) {
    if (lines[i].length > 0 && !lines[i].startsWith(" ") && !lines[i].startsWith("#")) {
      endIdx = i;
      break;
    }
  }
  const keyPrefix = `  ${key}:`;
  const existingIdx = lines.findIndex(
    (l, idx) => idx > secIdx && idx < endIdx && l.startsWith(keyPrefix),
  );
  if (valueOrNull === null) {
    if (existingIdx !== -1) lines.splice(existingIdx, 1);
  } else if (existingIdx !== -1) {
    lines[existingIdx] = `  ${key}: "${valueOrNull}"`;
  } else {
    lines.splice(secIdx + 1, 0, `  ${key}: "${valueOrNull}"`);
  }
  return lines.join("\n");
}

async function main() {
  const engine = await loadCodeCardWasm("./pkg/codecard_core.wasm");
  const info = engine.engineInfo();
  const themeCount = Array.isArray(info.themes) ? info.themes.length : 20;
  const backdropCount = Array.isArray(info.backdrops) ? info.backdrops.length : 10;
  engineMeta.textContent = `v${info.version} · ${themeCount} themes · ${backdropCount} backdrops · ${info.syntax_count} langs`;

  if (themeSelect && Array.isArray(info.themes)) {
    const darkGroup = document.createElement("optgroup");
    darkGroup.label = "Dark Themes";
    const lightGroup = document.createElement("optgroup");
    lightGroup.label = "Light Themes";
    for (const t of info.themes) {
      const opt = document.createElement("option");
      opt.value = t.id;
      opt.textContent = t.label;
      (t.category === "light" ? lightGroup : darkGroup).appendChild(opt);
    }
    themeSelect.appendChild(darkGroup);
    themeSelect.appendChild(lightGroup);
    themeSelect.value = "tokyo-night";
  }

  if (backdropSelect && Array.isArray(info.backdrops)) {
    const noneOpt = document.createElement("option");
    noneOpt.value = "";
    noneOpt.textContent = "Backdrop: None";
    backdropSelect.appendChild(noneOpt);
    for (const b of info.backdrops) {
      const opt = document.createElement("option");
      opt.value = b.id;
      opt.textContent = `Backdrop: ${b.label}`;
      backdropSelect.appendChild(opt);
    }
  }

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
      if (themeSelect) {
        themeSelect.value = sampleSelect.value === "social" ? "dracula" : "tokyo-night";
      }
      if (backdropSelect) {
        backdropSelect.value = sampleSelect.value === "social" ? "sunset" : "";
      }
      renderCurrent();
    }
  });

  if (themeSelect) {
    themeSelect.addEventListener("change", () => {
      irInput.value = patchIrField(irInput.value, "theme", "preset", themeSelect.value);
      renderCurrent();
    });
  }

  if (backdropSelect) {
    backdropSelect.addEventListener("change", () => {
      const next = backdropSelect.value === "" ? null : backdropSelect.value;
      irInput.value = patchIrField(irInput.value, "canvas", "backdrop", next);
      renderCurrent();
    });
  }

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
