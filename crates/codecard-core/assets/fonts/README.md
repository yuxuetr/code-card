# Bundled Open-Source Fonts (SIL OFL 1.1)

All font files in this directory are licensed under the **SIL Open Font License 1.1 (OFL-1.1)** and embedded only when the `bundled-fonts` Cargo feature is enabled (default on native targets; disabled under `--no-default-features --features wasm` where callers supply font bytes via `FontBundle`).

| File | Upstream Project | Version / Source | License | Role |
| :--- | :--- | :--- | :--- | :--- |
| `JetBrainsMono-Regular.ttf` | JetBrains/JetBrainsMono | v2.304 static TTF | SIL OFL 1.1 | Primary monospace code (400) |
| `JetBrainsMono-Bold.ttf` | JetBrains/JetBrainsMono | v2.304 static TTF | SIL OFL 1.1 | Bold keywords & code emphasis (700) |
| `JetBrainsMono-Italic.ttf` | JetBrains/JetBrainsMono | v2.304 static TTF | SIL OFL 1.1 | Italic comments & doc annotations (400 Italic) |
| `Inter-Regular.ttf` | rsms/inter | v4.1 static TTF | SIL OFL 1.1 | Card titles, badges & annotations (400) |
| `Inter-Bold.ttf` | rsms/inter | v4.1 static TTF | SIL OFL 1.1 | Card headings & pane labels (700) |
| `NotoSansSC-Regular.otf` | notofonts/noto-cjk | SubsetOTF/SC (`hb-subset` GB2312 + technical symbols, 8,342 codepoints) | SIL OFL 1.1 | Simplified Chinese fallback for code comments & UI (400) |
| `NotoSansSC-Bold.otf` | notofonts/noto-cjk | SubsetOTF/SC (`hb-subset` GB2312 + technical symbols, 8,342 codepoints) | SIL OFL 1.1 | Simplified Chinese headings & emphasis (700) |
