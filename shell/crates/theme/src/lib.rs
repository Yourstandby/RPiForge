//! 设计令牌 crate：把 PiForge 的 CSS 设计系统变成 Rust 常量。
//!
//! 三层结构：
//! 1. [`tokens`]（生成文件）—— 字面量与 `Palette` / `METRICS` / `RAW`
//! 2. 本文件 —— 颜色类型、主题模式、查询辅助
//! 3. 测试 —— 两套主题字段完整、颜色解析与 CSS 语义一致
//!
//! 原生 UI 只从这里取颜色与尺度。任何 `Color32::from_rgb(0x3b, 0x82, 0xf6)`
//! 这种手抄都算 bug：它会悄悄偏离 Web UI，而且没有任何门禁能发现。
//!
//! 生成：`node scripts/export-theme-tokens.mjs`（改了 globals.css 之后）

pub mod tokens;

pub use tokens::{Palette, DARK, FONT_MONO, FONT_SANS, LIGHT, METRICS, RAW};

/// 8 位 sRGB + alpha。刻意不带渲染后端类型：egui 的 `Color32`、Slint 的 `Color`
/// 都能在这里一行转过去，crate 本身零依赖。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn opaque(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// 0xRRGGBBAA，便于跨进程/写进快照对比。
    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 24) | ((self.g as u32) << 16) | ((self.b as u32) << 8) | (self.a as u32)
    }

    pub const fn from_u32(v: u32) -> Self {
        Self {
            r: (v >> 24) as u8,
            g: (v >> 16) as u8,
            b: (v >> 8) as u8,
            a: v as u8,
        }
    }

    pub const fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// #rrggbb（忽略 alpha），报错信息与截图工具里读着方便。
    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// Rec.601 亮度（0..255）。金图门禁算 SSIM 用同一套亮度权重。
    pub fn luma(self) -> f64 {
        0.299 * self.r as f64 + 0.587 * self.g as f64 + 0.114 * self.b as f64
    }
}

/// 主题模式。原生 UI 必须两套都能跑：Web 侧靠 [data-theme] 切，原生靠它切。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Light,
    Dark,
}

impl Mode {
    pub const fn palette(self) -> &'static tokens::Palette {
        match self {
            Mode::Light => &LIGHT,
            Mode::Dark => &DARK,
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Mode::Light => Mode::Dark,
            Mode::Dark => Mode::Light,
        }
    }

    /// Web 侧的 `data-theme` 字面量，共享 localStorage 时用得上。
    pub const fn as_str(self) -> &'static str {
        match self {
            Mode::Light => "light",
            Mode::Dark => "dark",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "light" => Some(Mode::Light),
            "dark" => Some(Mode::Dark),
            _ => None,
        }
    }
}

/// 尺度令牌（px）。圆角/控件高度必须从这里取，否则主题切换会出现 1px 抖动。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub radius_control: f32,
    pub radius_panel: f32,
    pub radius_overlay: f32,
    pub control_height: f32,
}

/// 按令牌名取色：`color("accent-strong", Mode::Dark)`（连字符与下划线都接受）。
pub fn color(name: &str, mode: Mode) -> Option<Rgba> {
    let normalized = name.trim_start_matches("--").replace('-', "_");
    mode.palette().get(&normalized)
}

/// 全部颜色令牌名（与 CSS 去掉 `--color-` 后一致）。
pub fn color_names() -> &'static [&'static str] {
    tokens::Palette::NAMES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 两套主题的每个令牌都能按名字查到() {
        let names = color_names();
        // 39 是 globals.css 现状（@theme 的颜色组 + 材质/遮罩）。掉到 35 以下
        // 说明解析规则或源文件结构变了，别直接下调这个下限。
        assert!(names.len() >= 35, "颜色令牌过少：{}", names.len());
        for name in names {
            let light = LIGHT.get(name).expect("浅色缺令牌");
            let dark = DARK.get(name).expect("深色缺令牌");
            assert!(
                color(name, Mode::Light) == Some(light),
                "color() 与结构体字段不一致：{name}"
            );
            assert!(color(&name.replace('_', "-"), Mode::Dark) == Some(dark), "连字符形式失败：{name}");
        }
        assert!(LIGHT.get("不存在的令牌").is_none());
    }

    #[test]
    fn 深色主题确实更暗() {
        // 不是审美判断，是防呆：两套配色若被生成器写反，这条会立刻红。
        let light = LIGHT.bg.luma();
        let dark = DARK.bg.luma();
        assert!(dark < light, "深色 bg 比浅色还亮：{dark} vs {light}");
        assert!(DARK.text.luma() > DARK.bg.luma(), "深色正文比背景还暗");
        assert!(LIGHT.text.luma() < LIGHT.bg.luma(), "浅色正文比背景还亮");
    }

    #[test]
    fn 颜色类型往返一致() {
        for name in color_names() {
            for mode in [Mode::Light, Mode::Dark] {
                let c = color(name, mode).unwrap();
                assert_eq!(Rgba::from_u32(c.to_u32()), c);
                assert_eq!(c.to_hex().len(), 7);
                assert!((0.0..=255.0).contains(&c.luma()));
            }
        }
    }

    #[test]
    fn 尺度与字体来自同一份源() {
        assert!(METRICS.radius_control > 0.0 && METRICS.radius_control < METRICS.radius_panel);
        assert!(METRICS.radius_panel < METRICS.radius_overlay, "圆角必须递增");
        assert!(METRICS.control_height >= 20.0, "控件高度不合理");
        assert!(FONT_SANS.contains("Inter"), "字体栈应以内置 Inter 打头");
        assert!(FONT_MONO.contains("monospace"));
        // 阴影/渐变这类不能机械映射的值必须原样留下，不能被静默丢弃
        assert!(RAW.iter().any(|(name, _, _)| *name == "shadow-popover"));
        assert!(RAW.iter().any(|(name, _, _)| *name == "empty-canvas"));
    }

    #[test]
    fn 主题模式与_web_侧字面量对齐() {
        assert_eq!(Mode::Light.as_str(), "light");
        assert_eq!(Mode::Dark.as_str(), "dark");
        assert_eq!(Mode::from_str_opt("dark"), Some(Mode::Dark));
        assert_eq!(Mode::Light.toggle(), Mode::Dark);
        assert_eq!(Mode::Light.toggle().palette().bg, DARK.bg);
        assert_eq!(Mode::Dark.toggle().palette().bg, LIGHT.bg);
    }
}
