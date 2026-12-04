//! 字体装载：尽量贴近 Web 侧的字体栈。
//!
//! Web 的栈是 Inter, ui-sans-serif, system-ui, Segoe UI, ..., Microsoft YaHei, sans-serif。
//! 原生侧的现实约束：
//! - @fontsource 提供的是 woff2，egui/ab_glyph 只吃 ttf/otf，所以拉丁字形用系统 UI 字体顶上
//! - 中文没有 Inter 字形，会落到 Microsoft YaHei（.ttc 集合，ab_glyph 不认单集合），
//!   所以退到同族的 DengXian（Deng.ttf，单文件 ttf）
//!
//! 这条差异会在金图上留痕：拉丁字形不同、CJK 字形不同。要消掉得先把 Inter 转成 ttf，
//! 属于「已知偏差」，记在这里而不是假装不存在。

pub const SANS_CANDIDATES: &[&str] = &[
    "C:/Windows/Fonts/segoeui.ttf",
    "C:/Windows/Fonts/SegUIVar.ttf",
];

/// CJK 备选：Windows 的 YaHei 是 ttc 集合，ab_glyph 只吃单字体文件。
pub const CJK_CANDIDATES: &[&str] = &[
    "C:/Windows/Fonts/Deng.ttf",
    "C:/Windows/Fonts/msyh.ttc",
    "C:/Windows/Fonts/simsun.ttc",
];

pub const MONO_CANDIDATES: &[&str] = &[
    "C:/Windows/Fonts/consola.ttf",
    "C:/Windows/Fonts/Consolas.ttf",
];

fn load_first(candidates: &[&str]) -> Option<(String, Vec<u8>)> {
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let name = std::path::Path::new(path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_else(|| "font".into());
            return Some((name, bytes));
        }
    }
    None
}

/// 装载顺序决定字形回退顺序：先 UI 字体，再 CJK。
pub fn install(ctx: &egui::Context) -> Vec<String> {
    let mut fonts = egui::FontDefinitions::default();
    let mut loaded = Vec::new();

    let mut proportional: Vec<String> = Vec::new();
    if let Some((name, bytes)) = load_first(SANS_CANDIDATES) {
        fonts.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        proportional.push(name.clone());
        loaded.push(format!("sans={name}"));
    }
    if let Some((name, bytes)) = load_first(CJK_CANDIDATES) {
        fonts.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        proportional.push(name.clone());
        loaded.push(format!("cjk={name}"));
    }
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        // 倒序插到队首：proportional[0] 最终排第一（优先生效）
        for name in proportional.iter().rev() {
            family.insert(0, name.clone());
        }
    }

    let mut mono: Vec<String> = Vec::new();
    if let Some((name, bytes)) = load_first(MONO_CANDIDATES) {
        fonts.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        mono.push(name.clone());
        loaded.push(format!("mono={name}"));
    }
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        for name in mono.iter().rev() {
            family.insert(0, name.clone());
        }
    }

    ctx.set_fonts(fonts);
    loaded
}
