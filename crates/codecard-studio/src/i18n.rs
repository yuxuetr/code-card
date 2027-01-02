//! Compile-time pure-Rust bilingual UI localization (`UiLocale::{En, Zh}`) for CodeCard Studio.
//!
//! Zero external translation files, zero runtime lookup overhead, and strict isolation
//! from IR YAML/JSON keywords (which always remain canonical English).

use codecard_core::config::UserConfig;
use codecard_core::ir::{
  AnnotationPlacement, Backdrop, BackdropPreset, CanvasPreset, ChromeStyle, DiffMarkKind,
  FocusMode, ShadowStyle, Tone, TransitionKind, VisualPlacement, WrapMode,
};

use crate::export::StudioExportFormat;
use crate::state::{BuiltInSample, NewCardKind, VisualWidgetKind};

/// Active Studio UI language.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum UiLocale {
  #[default]
  En,
  Zh,
}

impl UiLocale {
  /// Canonical short identifier stored in `~/.config/codecard/config.yaml`.
  #[must_use]
  pub const fn id(self) -> &'static str {
    match self {
      Self::En => "en",
      Self::Zh => "zh",
    }
  }

  /// Parses common locale codes (`zh`, `zh-CN`, `zh_Hans`, `en`, `en-US`, ...).
  #[must_use]
  pub fn parse(raw: &str) -> Option<Self> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
      return None;
    }
    if lower == "zh"
      || lower == "cn"
      || lower.starts_with("zh-")
      || lower.starts_with("zh_")
      || lower == "chinese"
    {
      Some(Self::Zh)
    } else if lower == "en"
      || lower.starts_with("en-")
      || lower.starts_with("en_")
      || lower == "english"
    {
      Some(Self::En)
    } else {
      None
    }
  }

  /// Flips between English and Simplified Chinese.
  #[must_use]
  pub const fn toggle(self) -> Self {
    match self {
      Self::En => Self::Zh,
      Self::Zh => Self::En,
    }
  }

  /// Detects system locale cleanly across env vars and macOS `NSLocale.preferredLanguages`.
  #[must_use]
  pub fn detect_system() -> Self {
    for var in ["CODECARD_LOCALE", "LC_ALL", "LC_MESSAGES", "LANG"] {
      if let Ok(val) = std::env::var(var)
        && let Some(parsed) = Self::parse(&val)
      {
        return parsed;
      }
    }
    detect_macos_preferred_locale().unwrap_or(Self::En)
  }

  /// Resolves the startup locale: explicit launch override -> persisted `UserConfig.locale`
  /// -> automatic system locale detection (defaults to `En` under `cfg!(test)` for determinism).
  #[must_use]
  pub fn resolve_initial(explicit: Option<Self>) -> Self {
    if let Some(loc) = explicit {
      return loc;
    }
    if cfg!(test) {
      return Self::En;
    }
    if let Ok(cfg) = UserConfig::load_default()
      && let Some(saved) = cfg.locale.as_deref().and_then(Self::parse)
    {
      return saved;
    }
    Self::detect_system()
  }

  /// Zero-cost inline bilingual string selector.
  #[must_use]
  pub const fn t(self, en: &'static str, zh: &'static str) -> &'static str {
    match self {
      Self::En => en,
      Self::Zh => zh,
    }
  }

  /// Formats the read-only line range badge next to code editors (e.g. `L18–L26 · 9 行`).
  #[must_use]
  pub fn line_range_badge(self, start: u32, end: u32, count: usize) -> String {
    match self {
      Self::En => {
        if count == 1 {
          format!("L{start} · 1 line")
        } else {
          format!("L{start}–L{end} · {count} lines")
        }
      }
      Self::Zh => {
        if count <= 1 {
          format!("L{start} · {count} 行")
        } else {
          format!("L{start}–L{end} · {count} 行")
        }
      }
    }
  }

  #[must_use]
  pub const fn new_card_label(self, kind: NewCardKind) -> &'static str {
    match (self, kind) {
      (Self::En, NewCardKind::Single) => "New Single Card",
      (Self::En, NewCardKind::Split) => "New Split Comparison",
      (Self::En, NewCardKind::Diff) => "New Diff Card",
      (Self::En, NewCardKind::Sequence) => "New Sequence Animation",
      (Self::Zh, NewCardKind::Single) => "新建单代码卡",
      (Self::Zh, NewCardKind::Split) => "新建双栏对比卡",
      (Self::Zh, NewCardKind::Diff) => "新建差异对比卡",
      (Self::Zh, NewCardKind::Sequence) => "新建多步分镜动画",
    }
  }

  #[must_use]
  pub const fn sample_label(self, sample: BuiltInSample) -> &'static str {
    match (self, sample) {
      (Self::En, BuiltInSample::PptSingle) => "PPT 16:9 · Single Spotlight",
      (Self::En, BuiltInSample::PdfSplit) => "PDF Print · Split Comparison",
      (Self::En, BuiltInSample::DiffAuth) => "Diff · Constant-Time Auth",
      (Self::En, BuiltInSample::VideoSequence) => "Video 1080p · 3-Step Sequence",
      (Self::En, BuiltInSample::SocialCarousel) => "Social 3:4 · Cover + Carousel",
      (Self::En, BuiltInSample::AlgorithmTrace) => "Algorithm · Sliding Window",
      (Self::En, BuiltInSample::AlgorithmBinarySearch) => "Algorithm · Binary Search",
      (Self::En, BuiltInSample::AlgorithmDpKnapsack) => "Algorithm · 2D DP Knapsack",
      (Self::En, BuiltInSample::AlgorithmBinaryHeap) => "Algorithm · Binary Heap (Tree)",
      (Self::En, BuiltInSample::AlgorithmDijkstra) => "Algorithm · Dijkstra (Graph)",
      (Self::En, BuiltInSample::MultiTabFlow) => "IDE Tabs · Multi-File Fullstack",
      (Self::Zh, BuiltInSample::PptSingle) => "PPT 16:9 · 单卡聚光灯",
      (Self::Zh, BuiltInSample::PdfSplit) => "PDF 印刷 · 双栏对比",
      (Self::Zh, BuiltInSample::DiffAuth) => "Diff · 常量时间鉴权",
      (Self::Zh, BuiltInSample::VideoSequence) => "视频 1080p · 3 步分镜",
      (Self::Zh, BuiltInSample::SocialCarousel) => "社媒 3:4 · 封面与连载组图",
      (Self::Zh, BuiltInSample::AlgorithmTrace) => "算法讲解 · 滑动窗口数组",
      (Self::Zh, BuiltInSample::AlgorithmBinarySearch) => "算法讲解 · 二分查找指针",
      (Self::Zh, BuiltInSample::AlgorithmDpKnapsack) => "算法讲解 · 0/1 背包二维 DP",
      (Self::Zh, BuiltInSample::AlgorithmBinaryHeap) => "算法讲解 · 二叉堆树结构",
      (Self::Zh, BuiltInSample::AlgorithmDijkstra) => "算法讲解 · Dijkstra 最短路图",
      (Self::Zh, BuiltInSample::MultiTabFlow) => "IDE 标签页 · 多文件全栈演进",
    }
  }

  #[must_use]
  pub const fn card_kind_label(self, kind: &str) -> &'static str {
    match (self, kind.as_bytes()) {
      (Self::Zh, b"single") => "单卡",
      (Self::Zh, b"split") => "双栏",
      (Self::Zh, b"diff") => "差异",
      (Self::Zh, b"sequence") => "分镜",
      (_, b"single") => "single",
      (_, b"split") => "split",
      (_, b"diff") => "diff",
      (_, b"sequence") => "sequence",
      _ => "card",
    }
  }

  #[must_use]
  pub const fn chrome_style_label(self, style: ChromeStyle) -> &'static str {
    match (self, style) {
      (Self::En, ChromeStyle::Macos) => "macOS Dots",
      (Self::En, ChromeStyle::Tabs) => "IDE File Tabs",
      (Self::En, ChromeStyle::Minimal) => "Minimal Bar",
      (Self::En, ChromeStyle::Terminal) => "Terminal >_",
      (Self::En, ChromeStyle::None) => "Frameless",
      (Self::Zh, ChromeStyle::Macos) => "macOS 红黄绿点",
      (Self::Zh, ChromeStyle::Tabs) => "IDE 多文件标签页",
      (Self::Zh, ChromeStyle::Minimal) => "极简顶栏",
      (Self::Zh, ChromeStyle::Terminal) => "终端风格 >_",
      (Self::Zh, ChromeStyle::None) => "无边框",
    }
  }

  #[must_use]
  pub const fn shadow_style_label(self, shadow: ShadowStyle) -> &'static str {
    match (self, shadow) {
      (Self::En, ShadowStyle::Layered) => "Layered (PDF-Safe)",
      (Self::En, ShadowStyle::Blur) => "Blur (Raster)",
      (Self::En, ShadowStyle::None) => "None",
      (Self::Zh, ShadowStyle::Layered) => "多层矢量（PDF 无损）",
      (Self::Zh, ShadowStyle::Blur) => "高斯模糊（光栅）",
      (Self::Zh, ShadowStyle::None) => "无阴影",
    }
  }

  #[must_use]
  pub const fn canvas_preset_label(self, preset: CanvasPreset) -> &'static str {
    match (self, preset) {
      (Self::En, CanvasPreset::Auto) => "Auto Fit",
      (Self::En, CanvasPreset::Ppt16x9) => "PPT 16:9 (1280×720)",
      (Self::En, CanvasPreset::PptHalf) => "PPT Half (640×720)",
      (Self::En, CanvasPreset::Video16x9) => "Video 16:9 (1920×1080)",
      (Self::En, CanvasPreset::Video9x16) => "Video 9:16 (1080×1920)",
      (Self::En, CanvasPreset::Social3x4) => "Social 3:4 (1080×1440)",
      (Self::En, CanvasPreset::Square) => "Square (1080×1080)",
      (Self::En, CanvasPreset::A4Print) => "A4 Print (794w)",
      (Self::Zh, CanvasPreset::Auto) => "自适应尺寸",
      (Self::Zh, CanvasPreset::Ppt16x9) => "PPT 16:9 (1280×720)",
      (Self::Zh, CanvasPreset::PptHalf) => "PPT 半屏 (640×720)",
      (Self::Zh, CanvasPreset::Video16x9) => "横屏视频 (1920×1080)",
      (Self::Zh, CanvasPreset::Video9x16) => "竖屏短视频 (1080×1920)",
      (Self::Zh, CanvasPreset::Social3x4) => "社媒 3:4 竖图 (1080×1440)",
      (Self::Zh, CanvasPreset::Square) => "方图 (1080×1080)",
      (Self::Zh, CanvasPreset::A4Print) => "A4 印刷 (794px 宽)",
    }
  }

  #[must_use]
  pub const fn wrap_mode_label(self, wrap: WrapMode) -> &'static str {
    match (self, wrap) {
      (Self::En, WrapMode::Auto) => "Auto Wrap",
      (Self::En, WrapMode::Hard) => "Hard Wrap",
      (Self::En, WrapMode::None) => "No Wrap",
      (Self::Zh, WrapMode::Auto) => "智能折行",
      (Self::Zh, WrapMode::Hard) => "强制折行",
      (Self::Zh, WrapMode::None) => "不折行",
    }
  }

  #[must_use]
  pub const fn backdrop_preset_label(self, preset: BackdropPreset) -> &'static str {
    match (self, preset) {
      (Self::En, _) => preset.label(),
      (Self::Zh, BackdropPreset::Sunset) => "日落",
      (Self::Zh, BackdropPreset::Ocean) => "深海",
      (Self::Zh, BackdropPreset::Aurora) => "极光",
      (Self::Zh, BackdropPreset::Midnight) => "午夜",
      (Self::Zh, BackdropPreset::Peach) => "蜜桃",
      (Self::Zh, BackdropPreset::Slate) => "石板灰",
      (Self::Zh, BackdropPreset::Mint) => "薄荷",
      (Self::Zh, BackdropPreset::Lavender) => "薰衣草",
      (Self::Zh, BackdropPreset::Hyper) => "霓虹",
      (Self::Zh, BackdropPreset::Ember) => "余烬",
    }
  }

  #[must_use]
  pub const fn active_backdrop_label(self, backdrop: Option<&Backdrop>) -> &'static str {
    match backdrop {
      Some(Backdrop::Preset(p)) => self.backdrop_preset_label(*p),
      Some(Backdrop::Linear(_)) => self.t("Custom", "自定义"),
      None => self.t("None", "无"),
    }
  }

  #[must_use]
  pub const fn focus_mode_label(self, mode: FocusMode) -> &'static str {
    match (self, mode) {
      (Self::En, FocusMode::Spotlight) => "Spotlight (Dim Others)",
      (Self::En, FocusMode::Band) => "Band (Highlight Only)",
      (Self::En, FocusMode::Box) => "Box (Vector Outline)",
      (Self::En, FocusMode::Popout) => "Popout (Elevated Zoom)",
      (Self::Zh, FocusMode::Spotlight) => "聚光灯（暗化其余）",
      (Self::Zh, FocusMode::Band) => "色带高亮",
      (Self::Zh, FocusMode::Box) => "矢量线框",
      (Self::Zh, FocusMode::Popout) => "浮出放大",
    }
  }

  #[must_use]
  pub const fn tone_label(self, tone: Tone) -> &'static str {
    match (self, tone) {
      (Self::En, Tone::Accent) => "Accent",
      (Self::En, Tone::Info) => "Info",
      (Self::En, Tone::Success) => "Success",
      (Self::En, Tone::Warning) => "Warning",
      (Self::En, Tone::Danger) => "Danger",
      (Self::Zh, Tone::Accent) => "强调色",
      (Self::Zh, Tone::Info) => "信息蓝",
      (Self::Zh, Tone::Success) => "成功绿",
      (Self::Zh, Tone::Warning) => "警示黄",
      (Self::Zh, Tone::Danger) => "危险红",
    }
  }

  #[must_use]
  pub const fn placement_label(self, placement: AnnotationPlacement) -> &'static str {
    match (self, placement) {
      (Self::En, AnnotationPlacement::Auto) => "Auto",
      (Self::En, AnnotationPlacement::Below) => "Below Line",
      (Self::En, AnnotationPlacement::Right) => "Right Margin",
      (Self::Zh, AnnotationPlacement::Auto) => "自动避碰",
      (Self::Zh, AnnotationPlacement::Below) => "代码行下方",
      (Self::Zh, AnnotationPlacement::Right) => "右侧留白",
    }
  }

  #[must_use]
  pub const fn diff_mark_label(self, kind: DiffMarkKind) -> &'static str {
    match (self, kind) {
      (Self::En, DiffMarkKind::Added) => "+ Added Line",
      (Self::En, DiffMarkKind::Removed) => "− Removed Line",
      (Self::En, DiffMarkKind::Modified) => "~ Modified Line",
      (Self::Zh, DiffMarkKind::Added) => "+ 新增行",
      (Self::Zh, DiffMarkKind::Removed) => "− 删除行",
      (Self::Zh, DiffMarkKind::Modified) => "~ 修改行",
    }
  }

  #[must_use]
  pub const fn transition_label(self, tr: TransitionKind) -> &'static str {
    match (self, tr) {
      (Self::En, TransitionKind::MagicMove) => "Magic Move",
      (Self::En, TransitionKind::Fade) => "Crossfade",
      (Self::En, TransitionKind::Typewriter) => "Typewriter",
      (Self::En, TransitionKind::Cut) => "Hard Cut",
      (Self::Zh, TransitionKind::MagicMove) => "神奇移动 (Magic Move)",
      (Self::Zh, TransitionKind::Fade) => "交叉淡入淡出",
      (Self::Zh, TransitionKind::Typewriter) => "打字机逐字揭示",
      (Self::Zh, TransitionKind::Cut) => "直接硬切",
    }
  }

  #[must_use]
  pub const fn export_format_label(self, fmt: StudioExportFormat) -> &'static str {
    match (self, fmt) {
      (Self::En, _) => fmt.label(),
      (Self::Zh, StudioExportFormat::Svg) => "纯矢量 SVG",
      (Self::Zh, StudioExportFormat::Png2x) => "2× 高清透明 PNG",
      (Self::Zh, StudioExportFormat::Png3x) => "3× 300 DPI 透明 PNG",
      (Self::Zh, StudioExportFormat::VectorPdf) => "纯矢量 PDF（0 光栅）",
      (Self::Zh, StudioExportFormat::Pptx) => "PowerPoint 幻灯片 (.pptx)",
      (Self::Zh, StudioExportFormat::HtmlPlayer) => "离线交互 HTML 课件 (.html)",
      (Self::Zh, StudioExportFormat::HtmlPlayerEmbed) => "博客嵌入精简 HTML (.html)",
      (Self::Zh, StudioExportFormat::AnimatedSvg) => "纯矢量动画 SVG（零依赖）",
      (Self::Zh, StudioExportFormat::VideoApng) => "透明动图 APNG（零依赖）",
      (Self::Zh, StudioExportFormat::VideoPngSeq) => "导出透明 PNG 序列帧（零依赖）",
      (Self::Zh, StudioExportFormat::VideoWebmAlpha) => "导出 WebM VP9 Alpha (.webm)",
      (Self::Zh, StudioExportFormat::VideoProresAlpha) => "导出 ProRes 4444 Alpha (.mov)",
      (Self::Zh, StudioExportFormat::SubtitlesSrt) => "导出 SubRip 字幕 (.srt)",
      (Self::Zh, StudioExportFormat::TtsManifestJson) => "导出 TTS 配音清单 (.json)",
    }
  }

  #[must_use]
  pub const fn visual_placement_label(self, placement: VisualPlacement) -> &'static str {
    match (self, placement) {
      (Self::En, VisualPlacement::Auto) => "Auto (Right / Bottom)",
      (Self::En, VisualPlacement::Right) => "Right Dock",
      (Self::En, VisualPlacement::Bottom) => "Bottom Dock",
      (Self::Zh, VisualPlacement::Auto) => "自适应（宽屏右 / 竖屏底）",
      (Self::Zh, VisualPlacement::Right) => "右侧停靠",
      (Self::Zh, VisualPlacement::Bottom) => "底部停靠",
    }
  }

  #[must_use]
  pub const fn visual_widget_label(self, kind: VisualWidgetKind) -> &'static str {
    match (self, kind) {
      (Self::En, VisualWidgetKind::Array) => "Array",
      (Self::En, VisualWidgetKind::Matrix) => "Matrix (DP)",
      (Self::En, VisualWidgetKind::Stack) => "Stack",
      (Self::En, VisualWidgetKind::Queue) => "Queue",
      (Self::En, VisualWidgetKind::Map) => "Hash Map",
      (Self::En, VisualWidgetKind::List) => "Linked List",
      (Self::En, VisualWidgetKind::Tree) => "Tree / Heap",
      (Self::En, VisualWidgetKind::Graph) => "Graph",
      (Self::Zh, VisualWidgetKind::Array) => "数组 (Array)",
      (Self::Zh, VisualWidgetKind::Matrix) => "二维矩阵 (DP)",
      (Self::Zh, VisualWidgetKind::Stack) => "栈 (Stack)",
      (Self::Zh, VisualWidgetKind::Queue) => "队列 (Queue)",
      (Self::Zh, VisualWidgetKind::Map) => "哈希表 (Map)",
      (Self::Zh, VisualWidgetKind::List) => "链表 (List)",
      (Self::Zh, VisualWidgetKind::Tree) => "树 / 堆 (Tree)",
      (Self::Zh, VisualWidgetKind::Graph) => "小型图 (Graph)",
    }
  }
}

#[cfg(target_os = "macos")]
fn detect_macos_preferred_locale() -> Option<UiLocale> {
  use objc2_foundation::NSLocale;

  let langs = NSLocale::preferredLanguages();
  let first = langs.firstObject()?;
  UiLocale::parse(&first.to_string())
}

#[cfg(not(target_os = "macos"))]
fn detect_macos_preferred_locale() -> Option<UiLocale> {
  None
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_common_chinese_and_english_locale_codes() {
    for zh in ["zh", "zh-CN", "zh_CN.UTF-8", "zh-Hans", "zh-Hant", "cn"] {
      assert_eq!(UiLocale::parse(zh), Some(UiLocale::Zh), "input={zh}");
    }
    for en in ["en", "en-US", "en_US.UTF-8", "en-GB"] {
      assert_eq!(UiLocale::parse(en), Some(UiLocale::En), "input={en}");
    }
    assert_eq!(UiLocale::parse(""), None);
    assert_eq!(UiLocale::parse("ja-JP"), None);
    assert_eq!(UiLocale::En.toggle(), UiLocale::Zh);
    assert_eq!(UiLocale::Zh.toggle(), UiLocale::En);
  }

  #[test]
  fn bilingual_helpers_return_non_empty_distinct_copy() {
    assert_eq!(
      UiLocale::En.line_range_badge(18, 26, 9),
      "L18–L26 · 9 lines"
    );
    assert_eq!(UiLocale::Zh.line_range_badge(18, 26, 9), "L18–L26 · 9 行");
    assert_ne!(
      UiLocale::En.focus_mode_label(FocusMode::Spotlight),
      UiLocale::Zh.focus_mode_label(FocusMode::Spotlight)
    );
    assert_ne!(
      UiLocale::En.export_format_label(StudioExportFormat::VectorPdf),
      UiLocale::Zh.export_format_label(StudioExportFormat::VectorPdf)
    );
    assert_ne!(
      UiLocale::En.export_format_label(StudioExportFormat::SubtitlesSrt),
      UiLocale::Zh.export_format_label(StudioExportFormat::SubtitlesSrt)
    );
    assert_ne!(
      UiLocale::En.export_format_label(StudioExportFormat::TtsManifestJson),
      UiLocale::Zh.export_format_label(StudioExportFormat::TtsManifestJson)
    );
  }
}
