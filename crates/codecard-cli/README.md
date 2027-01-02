# `codecard-cli` (`codecard`)

Single-binary pure-Rust CLI and stdio MCP server for **CodeCard** — the AI-native declarative code card, algorithm walkthrough, and transparent code animation engine.

## Install

```bash
# Homebrew (macOS / Linux)
brew install codecard-rs/tap/codecard
brew install --cask codecard-rs/tap/codecard

# Cargo / cargo-binstall
cargo binstall codecard-cli
cargo install codecard-cli
```

## Highlights

- **Strict 24-Gate IR Validator**: `codecard validate <path-or-dir> --recursive --strict --verify-render --source-root . --fix`
- **Multi-Format Export (Zero External Dependencies)**: SVG, 2×/3× transparent PNG, 0-raster vector PDF (including Form XObject overlay onto existing PDFs), 16:9 PPTX decks & in-place `{{code:<slug>}}` template injection, offline interactive HTML courseware player, animated SVG, transparent APNG, and PNG frame sequences (plus optional `ffmpeg` ProRes 4444 / WebM VP9 Alpha / MP4 + SFX + subtitles).
- **Zero-Instrumentation Multi-Language Execution Tracing**: `codecard trace record` for Python (`sys.settrace`), Node.js JS/TS (zero-port V8 `inspector`), and Go/Rust/C++ via standard stdio DAP (`--dap-cmd`).
- **Source & Git Extraction**: `codecard from-file` for line slices, Git diffs, commit sequences, and multi-file PR storyboards.
- **Built-in Stdio MCP Server**: `codecard mcp` exposes 11 structured tools for AI coding agents.

## Links

- Repository: <https://github.com/codecard-rs/codecard>
- Interactive WASM Playground: <https://codecard-rs.github.io/codecard/>
- License: MIT
