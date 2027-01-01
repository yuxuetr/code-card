#!/usr/bin/env bash
set -euo pipefail

# Assembles the complete zero-CDN, CSP-safe static GitHub Pages bundle:
#   <out_dir>/index.html              -> Interactive WASM Playground (< 3.0 MiB)
#   <out_dir>/pkg/codecard_core.wasm  -> Pure-Rust WASM binary
#   <out_dir>/showcase/index.html     -> Interactive Algorithm Courseware Gallery
#   <out_dir>/showcase/*.html         -> 6 standalone offline interactive HTML players

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${1:-$ROOT_DIR/_site}"
CLI_BIN="${CODECARD_BIN:-}"

if [ -z "$CLI_BIN" ]; then
  TARGET_DIR="${CARGO_TARGET_DIR:-$(cargo metadata --manifest-path "$ROOT_DIR/Cargo.toml" --no-deps --format-version 1 | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])')}"
  if [ -x "$TARGET_DIR/release/codecard" ]; then
    CLI_BIN="$TARGET_DIR/release/codecard"
  elif [ -x "$TARGET_DIR/debug/codecard" ]; then
    CLI_BIN="$TARGET_DIR/debug/codecard"
  else
    echo "==> Building codecard-cli (release)..."
    cargo build --manifest-path "$ROOT_DIR/Cargo.toml" --release -p codecard-cli
    CLI_BIN="$TARGET_DIR/release/codecard"
  fi
fi

WASM_FILE="$ROOT_DIR/examples/wasm-playground/pkg/codecard_core.wasm"
if [ ! -f "$WASM_FILE" ]; then
  echo "==> Building < 3 MiB WASM Playground binary..."
  bash "$ROOT_DIR/examples/wasm-playground/build.sh"
fi

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/pkg" "$OUT_DIR/showcase"

sed 's/<html lang="en">/<html lang="en" data-has-showcase="true">/' \
  "$ROOT_DIR/examples/wasm-playground/index.html" > "$OUT_DIR/index.html"
cp "$ROOT_DIR/examples/wasm-playground/styles.css" "$OUT_DIR/styles.css"
cp "$ROOT_DIR/examples/wasm-playground/app.js" "$OUT_DIR/app.js"
cp "$ROOT_DIR/examples/wasm-playground/codecard-wasm.js" "$OUT_DIR/codecard-wasm.js"
cp "$WASM_FILE" "$OUT_DIR/pkg/codecard_core.wasm"
touch "$OUT_DIR/.nojekyll"

echo "==> Exporting 6 interactive offline HTML algorithm players..."
for slug in \
  algorithm-binary-heap \
  algorithm-dijkstra \
  algorithm-binary-search \
  algorithm-dp-knapsack \
  algorithm-sliding-window \
  algorithm-monotonic-stack
do
  "$CLI_BIN" render "$ROOT_DIR/fixtures/${slug}.codecard.yaml" \
    --format html-player \
    -o "$OUT_DIR/showcase/${slug}.html" \
    --strict
done

cat <<'EOF' > "$OUT_DIR/showcase/index.html"
<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <meta
      http-equiv="Content-Security-Policy"
      content="default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:;"
    />
    <title>CodeCard Interactive Algorithm Courseware Gallery</title>
    <link rel="icon" href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' rx='8' fill='%231a1b26'/%3E%3Ctext x='16' y='21' text-anchor='middle' font-family='monospace' font-size='14' font-weight='700' fill='%237aa2f7'%3E%26lt;/%26gt;%3C/text%3E%3C/svg%3E" />
    <style>
      * { box-sizing: border-box; }
      body {
        margin: 0;
        min-height: 100vh;
        background: #0f1422;
        color: #e2e8f0;
        font-family: system-ui, -apple-system, sans-serif;
        padding: 36px 24px 64px;
      }
      .wrap { max-width: 1040px; margin: 0 auto; }
      header {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        justify-content: space-between;
        gap: 16px;
        margin-bottom: 28px;
        padding-bottom: 18px;
        border-bottom: 1px solid #27324d;
      }
      h1 { margin: 0; font-size: 26px; letter-spacing: -0.02em; }
      p.lead { margin: 6px 0 0; color: #94a3b8; font-size: 14px; }
      .cta {
        display: inline-flex;
        align-items: center;
        gap: 8px;
        padding: 9px 14px;
        border-radius: 8px;
        background: #3b82f6;
        color: #ffffff;
        text-decoration: none;
        font-weight: 600;
        font-size: 13px;
      }
      .grid {
        display: grid;
        grid-template-columns: repeat(auto-fill, minmax(290px, 1fr));
        gap: 18px;
      }
      .card {
        display: flex;
        flex-direction: column;
        gap: 10px;
        padding: 20px;
        border-radius: 12px;
        background: #161d2f;
        border: 1px solid #27324d;
        text-decoration: none;
        color: inherit;
        transition: border-color 0.15s ease, transform 0.15s ease;
      }
      .card:hover { border-color: #7aa2f7; transform: translateY(-2px); }
      .tag {
        align-self: flex-start;
        padding: 3px 8px;
        border-radius: 999px;
        background: #1e293b;
        color: #7aa2f7;
        font-family: ui-monospace, monospace;
        font-size: 11px;
        font-weight: 600;
      }
      .card h2 { margin: 0; font-size: 17px; }
      .card p { margin: 0; color: #94a3b8; font-size: 13px; line-height: 1.5; }
      .card span.open { margin-top: auto; color: #7aa2f7; font-size: 13px; font-weight: 600; }
    </style>
  </head>
  <body>
    <div class="wrap">
      <header>
        <div>
          <h1>CodeCard · Interactive Algorithm Walkthroughs</h1>
          <p class="lead">Zero-CDN, pure-vector offline HTML players generated directly from CodeCard IR (Pure Rust).</p>
        </div>
        <a class="cta" href="../index.html">← Open WASM Playground</a>
      </header>
      <main class="grid">
        <a class="card" href="./algorithm-binary-heap.html">
          <span class="tag">VisualTree · Heap</span>
          <h2>Binary Min-Heap Sift-Up</h2>
          <p>Level-order binary heap with 0-based indices, active parent-child edges, and value swap animation.</p>
          <span class="open">Launch Interactive Player →</span>
        </a>
        <a class="card" href="./algorithm-dijkstra.html">
          <span class="tag">VisualGraph · Weighted</span>
          <h2>Dijkstra Shortest Path</h2>
          <p>Directed weighted graph with bidirectional curved edges, distance badges, and greedy edge relaxation.</p>
          <span class="open">Launch Interactive Player →</span>
        </a>
        <a class="card" href="./algorithm-binary-search.html">
          <span class="tag">VisualArray · Stacked Pointers</span>
          <h2>Binary Search Invariant</h2>
          <p>Closed-interval binary search with stacked lo/mid/hi pointers and eliminated half-range dimming.</p>
          <span class="open">Launch Interactive Player →</span>
        </a>
        <a class="card" href="./algorithm-dp-knapsack.html">
          <span class="tag">VisualMatrix · 2D DP</span>
          <h2>0/1 Knapsack 2D DP</h2>
          <p>2D dynamic programming table with predecessor dependency arrows and active target cell pulse.</p>
          <span class="open">Launch Interactive Player →</span>
        </a>
        <a class="card" href="./algorithm-sliding-window.html">
          <span class="tag">VisualArray · Live Value Lens</span>
          <h2>Sliding Window Minimum Subarray</h2>
          <p>Two-pointer L/R window expansion and contraction synchronized with inline runtime value lenses.</p>
          <span class="open">Launch Interactive Player →</span>
        </a>
        <a class="card" href="./algorithm-monotonic-stack.html">
          <span class="tag">VisualArray + VisualStack</span>
          <h2>Monotonic Stack · Daily Temperatures</h2>
          <p>Dual-widget visualization combining an indexed array with an open-right LIFO stack and TOP pulse.</p>
          <span class="open">Launch Interactive Player →</span>
        </a>
      </main>
    </div>
  </body>
</html>
EOF

echo "==> Assembled static Pages site at $OUT_DIR:"
ls -lh "$OUT_DIR" "$OUT_DIR/pkg" "$OUT_DIR/showcase"
