//! 字体装载：把 Web 的字体栈在原生侧尽量复刻出来。
//!
//! 三个约束决定了现在这套做法：
//! 1. @fontsource 只发 woff/woff2，ab_glyph 只吃 ttf/otf → scripts/export-fonts.mjs
//!    把 Inter 的 woff 解包成 ttf，以 base64 提交（Inter 是 OFL，允许随仓库分发）
//! 2. 中文没有 Inter 字形，Web 落到 Microsoft YaHei；系统里只有 msyh.ttc（字体集合，
//!    ab_glyph 不认单集合）→ 运行时把 ttc 的第 0 个字体抽成独立 sfnt。微软字体不能
//!    随仓库分发，所以只在运行时从系统读，不落盘。
//! 3. egui 不做合成粗体 → fw>=600 的文本单独建 "bold" 族（Inter-600 + YaHei Bold）。
//!
//! 这套顺序与 globals.css 的字体栈一致：Inter → 系统 UI 字体 → 中文回退。

use std::sync::Arc;

/// 粗体字体族的名字（FontFamily::Name 只认 Arc<str>）。
pub const BOLD_FAMILY: &str = "bold";

/// 嵌入的 Inter（由 scripts/export-fonts.mjs 生成）。
const INTER_400: &str = include_str!("../assets/inter-400.ttf.b64");
const INTER_600: &str = include_str!("../assets/inter-600.ttf.b64");

/// 中文：YaHei 常规 / YaHei Bold（ttc，运行时抽第 0 个字体）。
const CJK_REGULAR: &[&str] = &["C:/Windows/Fonts/msyh.ttc", "C:/Windows/Fonts/Deng.ttf"];
/// 中文粗体：YaHei Bold（= Web 侧 fw600 实际落到的字体）。
///
/// 试过等线 Bold 与「常规 YaHei 顶粗体」两个替代：三者全局差别都在 ±0.0002（噪声级），
/// 而 YaHei Bold 是语义上正确的那一个，所以保留它，不为指标去换字体。
const CJK_BOLD: &[&str] = &["C:/Windows/Fonts/msyhbd.ttc", "C:/Windows/Fonts/Dengb.ttf"];
/// 最后的兜底：系统 UI 字体。
const SANS_FALLBACK: &[&str] = &["C:/Windows/Fonts/segoeui.ttf"];
const MONO: &[&str] = &["C:/Windows/Fonts/consola.ttf", "C:/Windows/Fonts/Consolas.ttf"];

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(o)?, *b.get(o + 1)?]))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*b.get(o)?, *b.get(o + 1)?, *b.get(o + 2)?, *b.get(o + 3)?]))
}

/// ttc（TrueType Collection）→ 单字体 sfnt：把第 0 个字体的表目录与表数据重新拼一份。
///
/// ttc 头：tag(4) version(4) numFonts(4) offsets[numFonts](4 each)；
/// 每个 offset 指向一份普通的 sfnt 表目录，表数据共享在文件里。
/// 抽出来时要把 offset 重算成新文件内的偏移，否则 ab_glyph 会读到错位置。
fn sfnt_from_ttc(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.get(..4)? != b"ttcf" {
        return Some(bytes.to_vec()); // 已经是普通 sfnt
    }
    if u32_at(bytes, 8)? == 0 {
        return None;
    }
    let base = u32_at(bytes, 12)? as usize;
    let num_tables = u16_at(bytes, base + 4)? as usize;
    let mut out = Vec::new();
    out.extend_from_slice(bytes.get(base..base + 12)?);
    let mut body: Vec<u8> = Vec::new();
    let tables_start = 12 + num_tables * 16;
    for i in 0..num_tables {
        let rec = base + 12 + i * 16;
        let tag = bytes.get(rec..rec + 4)?;
        let checksum = u32_at(bytes, rec + 4)?;
        let off = u32_at(bytes, rec + 8)? as usize;
        let len = u32_at(bytes, rec + 12)? as usize;
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum.to_be_bytes());
        out.extend_from_slice(&((tables_start + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(&(len as u32).to_be_bytes());
        body.extend_from_slice(bytes.get(off..off + len)?);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    out.extend_from_slice(&body);
    Some(out)
}

fn load_system(candidates: &[&str]) -> Option<(String, Vec<u8>)> {
    for path in candidates {
        if let Ok(raw) = std::fs::read(path) {
            if let Some(sfnt) = sfnt_from_ttc(&raw) {
                let name = std::path::Path::new(path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_else(|| "font".into());
                return Some((name, sfnt));
            }
        }
    }
    None
}

fn add(fonts: &mut egui::FontDefinitions, loaded: &mut Vec<String>, name: &str, bytes: Vec<u8>) {
    fonts
        .font_data
        .insert(name.to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
    loaded.push(name.to_owned());
}

/// 装载顺序决定字形回退顺序，必须与 Web 的字体栈一致：
/// Inter（拉丁）→ YaHei（中文）→ 系统 UI 字体。
pub fn install(ctx: &egui::Context) -> Vec<String> {
    let mut fonts = egui::FontDefinitions::default();
    let mut loaded = Vec::new();
    let mut proportional: Vec<String> = Vec::new();
    let mut bold: Vec<String> = Vec::new();

    if let Some(bytes) = crate::shot::b64_decode(INTER_400) {
        add(&mut fonts, &mut loaded, "inter-400", bytes);
        proportional.push("inter-400".into());
    }
    if let Some(bytes) = crate::shot::b64_decode(INTER_600) {
        add(&mut fonts, &mut loaded, "inter-600", bytes);
        bold.push("inter-600".into());
    }
    if let Some((name, bytes)) = load_system(CJK_REGULAR) {
        add(&mut fonts, &mut loaded, "cjk", bytes);
        proportional.push("cjk".into());
        bold.push("cjk".into()); // 没有 YaHei Bold 时用常规顶上
        loaded.push(format!("cjk-src={name}"));
    }
    if let Some((name, bytes)) = load_system(CJK_BOLD) {
        add(&mut fonts, &mut loaded, "cjk-bold", bytes);
        let at = bold.iter().position(|n| n == "cjk").unwrap_or(bold.len());
        bold.insert(at, "cjk-bold".into());
        loaded.push(format!("cjk-bold-src={name}"));
    }
    if let Some((name, bytes)) = load_system(SANS_FALLBACK) {
        add(&mut fonts, &mut loaded, "sans", bytes);
        proportional.push("sans".into());
        loaded.push(format!("sans-src={name}"));
    }

    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        // 倒序插到队首：proportional[0] 最终排第一
        for name in proportional.iter().rev() {
            family.insert(0, name.clone());
        }
    }
    fonts
        .families
        .insert(egui::FontFamily::Name(Arc::from(BOLD_FAMILY)), bold);

    if let Some((src, bytes)) = load_system(MONO) {
        // 注册名固定为 "mono"：family 里必须用注册名，不能用文件 stem（
        // 曾经插入 "consola" 而注册成 "mono"，渲染代码块时直接 panic）
        add(&mut fonts, &mut loaded, "mono", bytes);
        loaded.push(format!("mono-src={src}"));
        if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            family.insert(0, "mono".to_string());
        }
    }

    ctx.set_fonts(fonts);
    loaded
}
