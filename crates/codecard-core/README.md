# `codecard-core`

Pure-Rust AI-native declarative code card, algorithm walkthrough, and code animation core engine — zero GUI, zero C toolchain (`syntect` `regex-fancy` only), and 100% `wasm32-unknown-unknown` compatible.

## Capabilities

- **Declarative IR v1.0** (100% backward compatible with `0.1`): lossless YAML & JSON codecs for `single`, `split`, `diff`, and `sequence` cards with semantic `match`/`range` anchors and isolated `overrides`.
- **24 Deterministic Quality Gates**: pre-parse duplicate-key & syntax-hygiene scanner, ambiguity detection (`AMBIGUOUS_ANCHOR`), LLM placeholder detection (`PLACEHOLDER_CONTENT`), contrast/readability/glyph/collision checks, pure-vector SVG invariant auditing, and lossless auto-remediation (`fix_source_hygiene` + `fix_document`).
- **Pure-Vector Rendering & Multi-Target Export**: zero-`<foreignObject>` SVG, 20 WCAG-AA built-in themes + 10 pure-vector gradient backdrops, `resvg` transparent PNG, 0-raster vector PDF (`svg2pdf` + `lopdf`), 16:9 PPTX generation & placeholder injection, zero-CDN offline interactive HTML player, animated SVG, transparent APNG, and Token Magic Move storyboards.
- **Algorithm Walkthroughs**: 8 pure-vector data-structure widgets (`array`, `matrix`, `stack`, `queue`, `map`, `list`, `tree`, `graph`) and a deterministic `trace.jsonl` compiler.

## Quick Example

```rust
use codecard_core::ir::Document;
use codecard_core::lint::validate_document;
use codecard_core::render::{SvgTarget, render_document_step_svg};
use codecard_core::text::TextEngine;

let yaml = r#"version: "1.0"
meta:
  slug: "hello"
  title: "Hello CodeCard"
card:
  kind: "single"
  language: "rust"
  code: |
    fn main() {
      println!("Hello, CodeCard!");
    }
"#;

let doc = Document::from_yaml(yaml)?;
let mut engine = TextEngine::with_default_fonts();
let report = validate_document(&doc, &mut engine);
assert!(report.is_strict_ok());
let svg = render_document_step_svg(&doc, 0, &mut engine, SvgTarget::Web)?;
assert!(svg.starts_with("<svg "));
```

## Links

- Repository: <https://github.com/codecard-rs/codecard>
- Interactive WASM Playground: <https://codecard-rs.github.io/codecard/>
- License: MIT
