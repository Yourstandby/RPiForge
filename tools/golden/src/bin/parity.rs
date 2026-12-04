//! 逐元素一致性审计：把 Web 的 DOM 快照当清单，逐个矩形比对两边的「对比像素」。
//!
//! 为什么不用 SSIM：SSIM 只给一个总数，说不出「哪个元素没画」。这里对 DOM 里的每个
//! 有内容的节点（文字 / 按钮 / 输入框 / 图片）各自量一次墨迹占比：
//!   web 有、原生几乎没有  → 缺元素（或位置错得离谱）
//!   原生有、web 几乎没有   → 多画的装饰
//!   两边都有但差得多        → 位置/字号/颜色偏差
//!
//! 用法：
//!   cargo run -p rpiforge-golden --bin parity -- \
//!     --dom build/golden/actual/dom-shell-light.json \
//!     --web build/golden/actual/shell-light.png \
//!     --native build/golden/native/shell-light.png.b64 \
//!     --out docs/dev/ui-parity.md
//!
//! 两张图允许不同分辨率：分别按「图像宽 / DOM 视口宽」算出各自的缩放。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

struct Image {
    w: usize,
    h: usize,
    /// RGB，每像素 3 字节
    data: Vec<u8>,
}

fn load_png(path: &Path) -> Result<Image, String> {
    let raw = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bytes = if path.to_string_lossy().ends_with(".b64") {
        decode_b64(&String::from_utf8_lossy(&raw))?
    } else {
        raw
    };
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let w = info.width as usize;
    let h = info.height as usize;
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => return Err(format!("不支持的色型 {other:?}")),
    };
    let mut data = Vec::with_capacity(w * h * 3);
    for pixel in buf[..w * h * channels].chunks_exact(channels) {
        data.extend_from_slice(&pixel[..3]);
    }
    Ok(Image { w, h, data })
}

fn decode_b64(text: &str) -> Result<Vec<u8>, String> {
    let table: Vec<i16> = {
        let mut t = vec![-1i16; 256];
        for (i, byte) in b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().enumerate() {
            t[*byte as usize] = i as i16;
        }
        t
    };
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        if byte == b'=' || byte.is_ascii_whitespace() {
            continue;
        }
        let value = *table.get(byte as usize).unwrap_or(&-1);
        if value < 0 {
            return Err(format!("base64 里有非法字符 {byte}"));
        }
        acc = (acc << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// 一个矩形里的「对比像素」：与整块中位亮度相差超过 50 的像素占比。
/// 与主题无关（浅色下暗字算墨，深色下亮字也算墨），所以两个场景共用一套判定。
fn contrast_ratio(img: &Image, x0: f32, y0: f32, x1: f32, y1: f32, scale: f32) -> f32 {
    let px0 = (x0 * scale).round().max(0.0) as usize;
    let py0 = (y0 * scale).round().max(0.0) as usize;
    let px1 = ((x1 * scale).round() as usize).min(img.w);
    let py1 = ((y1 * scale).round() as usize).min(img.h);
    if px1 <= px0 || py1 <= py0 {
        return 0.0;
    }
    let mut lums: Vec<f32> = Vec::with_capacity((px1 - px0) * (py1 - py0));
    for y in py0..py1 {
        for x in px0..px1 {
            let i = (y * img.w + x) * 3;
            let (r, g, b) = (img.data[i] as f32, img.data[i + 1] as f32, img.data[i + 2] as f32);
            lums.push(0.2126 * r + 0.7152 * g + 0.0722 * b);
        }
    }
    let mut sorted = lums.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = sorted[sorted.len() / 2];
    // 18 而不是 50：Web 的 disabled 图标是 opacity-50 的淡灰，对比度只有 50 上下，
    // 阈值取大会把「有但没有满墨」误判成「没画」（踩过一次：整行工具按钮被标成多画）。
    let hits = lums.iter().filter(|l| (*l - median).abs() > 18.0).count();
    hits as f32 / lums.len() as f32
}

struct Row {
    label: String,
    rect: String,
    web: f32,
    native: f32,
}

fn main() -> std::process::ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut opt: BTreeMap<String, String> = BTreeMap::new();
    let mut i = 0;
    while i + 1 < argv.len() {
        opt.insert(argv[i].trim_start_matches("--").to_string(), argv[i + 1].clone());
        i += 2;
    }
    let (Some(dom), Some(web_path), Some(native_path)) = (opt.get("dom"), opt.get("web"), opt.get("native")) else {
        eprintln!("用法：parity --dom <dom.json> --web <png> --native <png|png.b64> [--out report.md] [--viewport 1320]");
        return std::process::ExitCode::from(2);
    };
    let viewport: f32 = opt.get("viewport").and_then(|v| v.parse().ok()).unwrap_or(1320.0);
    let scene = opt.get("scene").cloned().unwrap_or_else(|| "shell".to_string());

    let dom_text = match std::fs::read_to_string(dom) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("读不到 DOM 快照：{e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let nodes: Vec<Value> = match serde_json::from_str(&dom_text) {
        Ok(nodes) => nodes,
        Err(e) => {
            eprintln!("DOM 快照解析失败：{e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let (web, native) = match (load_png(Path::new(web_path)), load_png(Path::new(native_path))) {
        (Ok(web), Ok(native)) => (web, native),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let web_scale = web.w as f32 / viewport;
    let native_scale = native.w as f32 / viewport;

    // 容器节点先算掉：DOM 是扁平的，节点的子节点紧跟其后且深度更大。
    // 不比容器，否则「按钮没墨迹、图标子节点有墨迹」会被误判成「原生多画」。
    let mut has_child = vec![false; nodes.len()];
    for index in 0..nodes.len() {
        let depth = nodes[index].get("d").and_then(|v| v.as_u64()).unwrap_or(0);
        if let Some(next) = nodes.get(index + 1) {
            if next.get("d").and_then(|v| v.as_u64()).unwrap_or(0) > depth {
                has_child[index] = true;
            }
        }
    }

    let mut rows: Vec<Row> = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        if has_child[index] {
            continue;
        }
        let tag = node.get("tag").and_then(|v| v.as_str()).unwrap_or("");
        let text = node.get("dt").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let placeholder = node.get("ph").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let src = node.get("src").and_then(|v| v.as_str()).unwrap_or("");
        let cls = node.get("cls").and_then(|v| v.as_str()).unwrap_or("");
        let interactive = matches!(tag, "button" | "input" | "textarea" | "a" | "img")
            || cls.contains("cursor-pointer")
            || cls.contains("rounded");
        // 只审「有内容」的节点：纯布局 div（无文字、无图标、无交互）不构成一致性要求
        if text.is_empty() && placeholder.is_empty() && src.is_empty() && !interactive {
            continue;
        }
        let num = |key: &str| node.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let (x, y, w, h) = (num("x"), num("y"), num("w"), num("h"));
        if w < 1.0 || h < 1.0 {
            continue;
        }
        let web_ratio = contrast_ratio(&web, x, y, x + w, y + h, web_scale);
        let native_ratio = contrast_ratio(&native, x, y, x + w, y + h, native_scale);
        let label = if !text.is_empty() {
            format!("{tag}: {}", truncate(&text, 28))
        } else if !placeholder.is_empty() {
            format!("{tag}: 占位「{}」", truncate(&placeholder, 20))
        } else if !src.is_empty() {
            format!("{tag}: <图片>")
        } else {
            format!("{tag}: {}", truncate(cls, 34))
        };
        rows.push(Row {
            label,
            rect: format!("{x:.0},{y:.0} {w:.0}x{h:.0}"),
            web: web_ratio,
            native: native_ratio,
        });
    }

    let missing: Vec<&Row> = rows.iter().filter(|r| r.web >= 0.02 && r.native < 0.005).collect();
    let extra: Vec<&Row> = rows.iter().filter(|r| r.native >= 0.02 && r.web < 0.005).collect();

    let mut drift: Vec<&Row> = rows
        .iter()
        .filter(|r| r.web >= 0.02 && r.native >= 0.02 && (r.web - r.native).abs() > 0.03)
        .collect();
    drift.sort_by(|a, b| (b.web - b.native).abs().partial_cmp(&(a.web - a.native).abs()).unwrap());

    let mut report = String::new();
    let _ = writeln!(report, "# 界面逐元素一致性审计（{scene} 场景）\n");
    let _ = writeln!(
        report,
        "由 cargo run -p rpiforge-golden --bin parity 生成：拿 Web 的 DOM 快照当清单，\
         对每个有内容的节点在两张截图里各量一次「对比像素占比」。\n\n\
         - 缺元素：Web 有墨迹、原生几乎没有\n- 多画：原生有、Web 没有\n- 偏差：两边都有但占比差 > 3 个百分点\n"
    );
    let _ = writeln!(
        report,
        "合计：审计节点 {} 个 · 缺元素 {} · 多画 {} · 偏差 {}\n",
        rows.len(),
        missing.len(),
        extra.len(),
        drift.len()
    );
    let _ = writeln!(report, "## 缺元素（Web 有，原生没画）\n\n| 元素 | 矩形 (css) | web | 原生 |\n| --- | --- | --- | --- |");
    for row in &missing {
        let _ = writeln!(report, "| {} | {} | {:.1}% | {:.1}% |", row.label, row.rect, row.web * 100.0, row.native * 100.0);
    }
    let _ = writeln!(report, "\n## 多画（原生有，Web 没有）\n\n| 元素 | 矩形 (css) | web | 原生 |\n| --- | --- | --- | --- |");
    for row in &extra {
        let _ = writeln!(report, "| {} | {} | {:.1}% | {:.1}% |", row.label, row.rect, row.web * 100.0, row.native * 100.0);
    }
    let _ = writeln!(report, "\n## 偏差 > 3 个百分点\n\n| 元素 | 矩形 (css) | web | 原生 |\n| --- | --- | --- | --- |");
    for row in drift.iter().take(40) {
        let _ = writeln!(report, "| {} | {} | {:.1}% | {:.1}% |", row.label, row.rect, row.web * 100.0, row.native * 100.0);
    }

    println!(
        "审计 {} 个节点：缺元素 {} · 多画 {} · 偏差 {}",
        rows.len(),
        missing.len(),
        extra.len(),
        drift.len()
    );
    for row in missing.iter().take(15) {
        println!("缺  {:<40} {}  web {:.1}% / 原生 {:.1}%", truncate(&row.label, 40), row.rect, row.web * 100.0, row.native * 100.0);
    }
    for row in extra.iter().take(10) {
        println!("多  {:<40} {}  web {:.1}% / 原生 {:.1}%", truncate(&row.label, 40), row.rect, row.web * 100.0, row.native * 100.0);
    }
    // --fail-missing：门禁用。缺元素 > 0 就红（多画不红：它可能是有意的原生增强）
    if opt.contains_key("fail-missing") && !missing.is_empty() {
        eprintln!("parity: {} 个元素 Web 有、原生没画", missing.len());
        return std::process::ExitCode::FAILURE;
    }
    if let Some(out) = opt.get("out") {
        if let Err(e) = std::fs::write(out, &report) {
            eprintln!("报告写不出去：{e}");
            return std::process::ExitCode::FAILURE;
        }
        println!("报告 → {out}");
    }
    std::process::ExitCode::SUCCESS
}

fn truncate(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().filter(|c| *c != '\n').collect();
    if chars.len() <= max {
        chars.into_iter().collect()
    } else {
        let head: String = chars[..max].iter().collect();
        format!("{head}…")
    }
}
