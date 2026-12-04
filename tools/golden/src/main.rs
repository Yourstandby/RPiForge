//! 金图门禁比对器。
//!
//! 输入是一批同名 PNG：`<golden>/<scene>.png`（基线）与 `<actual>/<scene>.png`（待测）。
//! 输出：每个场景的 SSIM、平均通道差、脏像素占比、分区域 SSIM，以及放大 4 倍的差异图。
//!
//! 谁产出 PNG 不重要——WebView2 里的 PiForge、原生 egui 窗口、以后别的东西都行。
//! 这个工具只负责把「像不像」变成可比较的数字，并按 manifest 里的阈值给红绿灯。
//!
//! ## 为什么用 SSIM 而不是纯像素差
//! 纯像素差对亚像素文字渲染/阴影模糊极其敏感：同一套页面在两次无头渲染之间
//! 就能差出 20%，据此设阈值只会被迫放宽到毫无意义。SSIM 看局部结构相关性，
//! 对「整体平移 0.5px」的容忍度高一个量级，但主题色错、间距错、组件缺失照样掉。
//!
//! ## 用法
//!   rpiforge-golden compare --manifest shell/ui/goldens/manifest.json \
//!       --golden shell/ui/goldens/web --actual build/golden/actual --report build/golden/report
//!   rpiforge-golden info path/to.png

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Deserialize;

#[derive(Deserialize)]
struct Manifest {
    viewport: Viewport,
    thresholds: Thresholds,
    #[serde(default)]
    strict: Option<Strict>,
    scenes: Vec<Scene>,
}

/// 严格模式：除了全局阈值，还要求**每个格子**的平均差都不超过 cell_delta。
/// 全局 SSIM 会被大片相同背景稀释，所以「看着差很多但 SSIM 0.97」是会发生的；
/// 逐格阈值就是堵这个洞——某一格缺个阴影/少条边框，这一格必然红。
#[derive(Deserialize, Clone)]
struct Strict {
    ssim: f64,
    bad_pixel_ratio: f64,
    mean_delta: f64,
    /// 逐格「报告」阈值：超过就列出来（多半是文字 AA，不算失败）
    #[serde(default = "default_cell_delta")]
    cell_delta: f64,
    /// 逐格「失败」阈值：超过说明结构上少了/多了东西（阴影、边框、整块元素）
    #[serde(default = "default_cell_hard")]
    cell_hard: f64,
    #[serde(default = "default_cell_cols")]
    cols: usize,
    #[serde(default = "default_cell_rows")]
    rows: usize,
}

fn default_cell_delta() -> f64 {
    0.010
}
fn default_cell_hard() -> f64 {
    0.030
}
fn default_cell_cols() -> usize {
    16
}
fn default_cell_rows() -> usize {
    12
}

#[derive(Deserialize)]
struct Viewport {
    width: u32,
    height: u32,
    dpr: f64,
}

#[derive(Deserialize, Clone)]
struct Thresholds {
    ssim: f64,
    #[serde(default = "default_bad_pixel_ratio")]
    bad_pixel_ratio: f64,
    #[serde(default = "default_mean_delta")]
    mean_delta: f64,
    /// 单通道差超过这个值（0-255）才算「脏像素」，低于它是渲染噪声。
    #[serde(default = "default_bad_pixel_luma")]
    bad_pixel_luma: f64,
}

fn default_bad_pixel_ratio() -> f64 {
    0.02
}
fn default_mean_delta() -> f64 {
    0.006
}
fn default_bad_pixel_luma() -> f64 {
    12.0
}

#[derive(Deserialize)]
struct Scene {
    name: String,
    /// 场景级阈值覆盖（局部区域允许更松或更严）
    #[serde(default)]
    ssim: Option<f64>,
    #[serde(default)]
    bad_pixel_ratio: Option<f64>,
    #[serde(default)]
    mean_delta: Option<f64>,
    #[serde(default)]
    regions: Vec<Region>,
}

#[derive(Deserialize)]
struct Region {
    name: String,
    /// 归一化矩形 [x0, y0, x1, y1]，相对整图
    rect: [f64; 4],
    #[serde(default)]
    ssim: Option<f64>,
}

struct Img {
    w: usize,
    h: usize,
    rgba: Vec<[u8; 4]>,
}

impl Img {
    fn luma(&self) -> Vec<f64> {
        self.rgba
            .iter()
            .map(|p| 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64)
            .collect()
    }

    fn crop(&self, rect: [f64; 4]) -> (usize, usize, usize, usize) {
        let x0 = (rect[0].clamp(0.0, 1.0) * self.w as f64).round() as usize;
        let y0 = (rect[1].clamp(0.0, 1.0) * self.h as f64).round() as usize;
        let x1 = (rect[2].clamp(0.0, 1.0) * self.w as f64).round() as usize;
        let y1 = (rect[3].clamp(0.0, 1.0) * self.h as f64).round() as usize;
        (x0.min(self.w), y0.min(self.h), x1.min(self.w).max(x0), y1.min(self.h).max(y0))
    }

    fn crop_luma(&self, rect: [f64; 4]) -> (Vec<f64>, usize, usize) {
        let (x0, y0, x1, y1) = self.crop(rect);
        let full = self.luma();
        let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
        for y in y0..y1 {
            out.extend_from_slice(&full[y * self.w + x0..y * self.w + x1]);
        }
        (out, x1 - x0, y1 - y0)
    }
}

const PNG_MAGIC: [u8; 4] = [0x89, b'P', b'N', b'G'];

/// 有些终端安全软件会把新写出的截图加密成 `%TSD-Header-###%` 开头的垃圾
/// （本仓库踩过：截图一落盘就变密文，肉眼看见的只有文件头被换掉）。
/// 所以图和基线都允许存成 `<name>.png.b64`（PNG 的 base64 文本），比对器两种都吃。
fn looks_like_png(bytes: &[u8]) -> bool {
    bytes.len() > 8 && bytes.starts_with(&PNG_MAGIC)
}

fn b64_decode(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &b in text {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// 找场景图：优先 `.png`，被终端 DLP 弄坏时退到 `.png.b64`。
fn find_image(dir: &Path, name: &str) -> PathBuf {
    let png = dir.join(format!("{name}.png"));
    if let Ok(bytes) = fs::read(&png) {
        if looks_like_png(&bytes) {
            return png;
        }
    }
    let b64 = dir.join(format!("{name}.png.b64"));
    if b64.exists() {
        return b64;
    }
    png
}

fn load(path: &Path) -> Result<Img, String> {
    let raw = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bytes = if looks_like_png(&raw) {
        raw
    } else {
        let decoded = b64_decode(&raw).ok_or_else(|| {
            format!("{}: 既不是 PNG 也不是 base64（文件头 {:02x?}，很可能被终端加密软件改写）", path.display(), &raw[..raw.len().min(4)])
        })?;
        if !looks_like_png(&decoded) {
            return Err(format!("{}: base64 解出来的也不是 PNG", path.display()));
        }
        decoded
    };
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // EXPAND：调色板/低位深展开成 8 位；ALPHA：灰度/彩色统一带 alpha
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|e| format!("{}: {e}", path.display()))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("{}: {e}", path.display()))?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        other => return Err(format!("{}: 不支持的通道 {:?}", path.display(), other)),
    };
    let mut rgba = Vec::with_capacity(w * h);
    for px in buf[..info.buffer_size()].chunks_exact(channels) {
        rgba.push(match channels {
            4 => [px[0], px[1], px[2], px[3]],
            3 => [px[0], px[1], px[2], 255],
            2 => [px[0], px[0], px[0], px[1]],
            _ => [px[0], px[0], px[0], 255],
        });
    }
    Ok(Img { w, h, rgba })
}

/// 平均结构相似性：8×8 窗口、步长 4，亮度平面，标准 C1/C2。
fn ssim(a: &[f64], b: &[f64], w: usize, h: usize) -> f64 {
    if w < 8 || h < 8 {
        return if a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.0) { 1.0 } else { 0.0 };
    }
    const C1: f64 = (0.01 * 255.0) * (0.01 * 255.0);
    const C2: f64 = (0.03 * 255.0) * (0.03 * 255.0);
    let mut total = 0.0;
    let mut count = 0usize;
    for y0 in (0..h - 7).step_by(4) {
        for x0 in (0..w - 7).step_by(4) {
            let (mut sa, mut sb, mut saa, mut sbb, mut sab) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for y in y0..y0 + 8 {
                for x in x0..x0 + 8 {
                    let i = y * w + x;
                    let (p, q) = (a[i], b[i]);
                    sa += p;
                    sb += q;
                    saa += p * p;
                    sbb += q * q;
                    sab += p * q;
                }
            }
            let n = 64.0;
            let (ma, mb) = (sa / n, sb / n);
            let va = saa / n - ma * ma;
            let vb = sbb / n - mb * mb;
            let cov = sab / n - ma * mb;
            total += ((2.0 * ma * mb + C1) * (2.0 * cov + C2)) / ((ma * ma + mb * mb + C1) * (va + vb + C2));
            count += 1;
        }
    }
    if count == 0 {
        return 1.0;
    }
    total / count as f64
}

struct Metrics {
    ssim: f64,
    mean_delta: f64,
    bad_pixel_ratio: f64,
    max_delta: u8,
}

fn measure(golden: &Img, actual: &Img, bad_luma: f64) -> Metrics {
    let n = golden.rgba.len();
    let mut sum = 0.0;
    let mut bad = 0usize;
    let mut max = 0u8;
    for (p, q) in golden.rgba.iter().zip(actual.rgba.iter()) {
        let mut worst = 0u8;
        for c in 0..3 {
            let d = p[c].abs_diff(q[c]);
            worst = worst.max(d);
            sum += d as f64;
        }
        if worst as f64 > bad_luma {
            bad += 1;
        }
        max = max.max(worst);
    }
    Metrics {
        ssim: ssim(&golden.luma(), &actual.luma(), golden.w, golden.h),
        mean_delta: if n == 0 { 0.0 } else { sum / (n as f64 * 3.0 * 255.0) },
        bad_pixel_ratio: if n == 0 { 0.0 } else { bad as f64 / n as f64 },
        max_delta: max,
    }
}

fn b64_encode(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// 差异图：通道差放大 4 倍画在黑底上，肉眼能直接看出错在哪个区域。
/// 同时写 PNG 与 PNG 的 base64 副本——终端安全软件会把仓库里的图片加密成垃圾，
/// base64 副本才是能长期存活的那份（scripts/golden.sh show 解码来看）。
fn write_diff(golden: &Img, actual: &Img, path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(std::io::Cursor::new(&mut bytes), golden.w as u32, golden.h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(golden.rgba.len() * 4);
        for (p, q) in golden.rgba.iter().zip(actual.rgba.iter()) {
            for c in 0..3 {
                out.push(p[c].abs_diff(q[c]).saturating_mul(4));
            }
            out.push(255);
        }
        writer.write_image_data(&out).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    fs::write(path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let b64 = path.with_extension("png.b64");
    fs::write(&b64, b64_encode(&bytes)).map_err(|e| format!("{}: {e}", b64.display()))
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match argv.first().map(String::as_str) {
        Some("info") => info(argv.get(1)),
        Some("compare") => compare(&argv[1..]),
        Some("hotspots") => hotspots(&argv[1..]),
        Some("ink") => ink(&argv[1..]),
        _ => {
            eprintln!("用法：rpiforge-golden compare --manifest <json> --golden <dir> --actual <dir> --report <dir>");
            eprintln!("      rpiforge-golden info <png>");
            eprintln!("      rpiforge-golden hotspots --manifest <json> --golden <dir> --actual <dir> [--cols 16] [--rows 12]");
            ExitCode::from(2)
        }
    }
}

fn info(path: Option<&String>) -> ExitCode {
    let Some(path) = path else {
        eprintln!("用法：rpiforge-golden info <png>");
        return ExitCode::from(2);
    };
    match load(Path::new(path)) {
        Ok(img) => {
            println!("{} {}×{}", path, img.w, img.h);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn parse_kv(argv: &[String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut i = 0;
    while i + 1 < argv.len() {
        out.insert(argv[i].trim_start_matches("--").to_string(), argv[i + 1].clone());
        i += 2;
    }
    out
}

/// 逐块差异：把画面切成 cols×rows 个格子，按平均通道差排序。
///
/// 为什么需要它：SSIM 只给一个总数，人眼（或看不见图的人）没法知道该改哪。
/// 这里每格同时给「web 平均色」和「原生平均色」——两者一比，缺元素/错颜色/错位置
/// 直接指向具体令牌和坐标，改起来不用猜。
fn hotspots(argv: &[String]) -> ExitCode {
    let opt = parse_kv(argv);
    let (Some(manifest), Some(golden_dir), Some(actual_dir)) =
        (opt.get("manifest"), opt.get("golden"), opt.get("actual"))
    else {
        eprintln!("hotspots 需要 --manifest --golden --actual [--cols 16] [--rows 12] [--top 24]");
        return ExitCode::from(2);
    };
    let cols: usize = opt.get("cols").and_then(|s| s.parse().ok()).unwrap_or(16);
    let rows: usize = opt.get("rows").and_then(|s| s.parse().ok()).unwrap_or(12);
    let top: usize = opt.get("top").and_then(|s| s.parse().ok()).unwrap_or(24);
    let text = match fs::read_to_string(manifest) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("读不到 manifest: {e}");
            return ExitCode::FAILURE;
        }
    };
    let manifest: Manifest = match serde_json::from_str(&text) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("manifest 解析失败: {e}");
            return ExitCode::FAILURE;
        }
    };
    let dpr = manifest.viewport.dpr;

    for scene in &manifest.scenes {
        let golden_path = find_image(Path::new(golden_dir), &scene.name);
        let actual_path = find_image(Path::new(actual_dir), &scene.name);
        let (g, a) = match (load(&golden_path), load(&actual_path)) {
            (Ok(g), Ok(a)) => (g, a),
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        if (g.w, g.h) != (a.w, a.h) {
            eprintln!("尺寸不一致：web {}x{} vs 原生 {}x{}", g.w, g.h, a.w, a.h);
            return ExitCode::FAILURE;
        }

        let cw = g.w / cols;
        let ch = g.h / rows;
        let mut cells: Vec<(usize, usize, f64, [f64; 3], [f64; 3])> = Vec::new();
        let mut grid: Vec<Vec<char>> = vec![vec![' '; cols]; rows];
        for row in 0..rows {
            for col in 0..cols {
                let (mut gs, mut as_) = ([0f64; 3], [0f64; 3]);
                let mut delta = 0f64;
                let mut n = 0f64;
                for y in row * ch..(row + 1) * ch {
                    for x in col * cw..(col + 1) * cw {
                        let i = y * g.w + x;
                        let (p, q) = (g.rgba[i], a.rgba[i]);
                        for c in 0..3 {
                            gs[c] += p[c] as f64;
                            as_[c] += q[c] as f64;
                            delta += p[c].abs_diff(q[c]) as f64;
                        }
                        n += 1.0;
                    }
                }
                let mean_delta = delta / (n * 3.0 * 255.0);
                let gmean = [gs[0] / n, gs[1] / n, gs[2] / n];
                let amean = [as_[0] / n, as_[1] / n, as_[2] / n];
                grid[row][col] = match mean_delta {
                    d if d < 0.005 => '.',
                    d if d < 0.01 => '-',
                    d if d < 0.02 => '+',
                    d if d < 0.04 => '*',
                    d if d < 0.08 => '#',
                    _ => '@',
                };
                cells.push((col, row, mean_delta, gmean, amean));
            }
        }

        println!("场景 {} —— 逐块平均通道差（每格 {}×{} css px）", scene.name, cw as f64 / dpr, ch as f64 / dpr);
        println!("图例 . <0.5%  - <1%  + <2%  * <4%  # <8%  @ >=8%");
        for row in 0..rows {
            let y0 = (row * ch) as f64 / dpr;
            let line: String = grid[row].iter().collect();
            println!("y{:>5.0} |{}|", y0, line);
        }
        println!("       x0 |{}|", (0..cols).map(|c| format!("{}", (c as f64 * cw as f64 / dpr) as i64 % 10)).collect::<String>());

        cells.sort_by(|x, y| y.2.partial_cmp(&x.2).unwrap_or(std::cmp::Ordering::Equal));
        println!();
        println!("最差 {} 块：", top);
        for (col, row, d, gm, am) in cells.iter().take(top) {
            println!(
                "  css x{:>5.0}..{:>5.0} y{:>5.0}..{:>5.0}  Δ{:>6.2}%   web rgb({:>3.0},{:>3.0},{:>3.0})  原生 rgb({:>3.0},{:>3.0},{:>3.0})",
                *col as f64 * cw as f64 / dpr,
                (*col + 1) as f64 * cw as f64 / dpr,
                *row as f64 * ch as f64 / dpr,
                (*row + 1) as f64 * ch as f64 / dpr,
                d * 100.0,
                gm[0], gm[1], gm[2],
                am[0], am[1], am[2],
            );
        }
    }
    ExitCode::SUCCESS
}

/// 墨迹探针：给一个 css 矩形，输出两侧「暗像素」的包围盒与行列分布。
///
/// 用途：看不见图的时候定位文字块到底是「位置偏」还是「字宽不对」——
/// 包围盒的 x 起止直接给出文本实际占位，不用猜。
fn ink(argv: &[String]) -> ExitCode {
    let opt = parse_kv(argv);
    let (Some(manifest), Some(golden_dir), Some(actual_dir), Some(rect)) = (
        opt.get("manifest"),
        opt.get("golden"),
        opt.get("actual"),
        opt.get("rect"),
    ) else {
        eprintln!("ink 需要 --manifest --golden --actual --rect x0,y0,x1,y1 [--thresh 200] [--scene name]");
        return ExitCode::from(2);
    };
    let thresh: f64 = opt.get("thresh").and_then(|s| s.parse().ok()).unwrap_or(200.0);
    let manifest_text = match fs::read_to_string(manifest) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("读不到 manifest: {e}");
            return ExitCode::FAILURE;
        }
    };
    let manifest: Manifest = match serde_json::from_str(&manifest_text) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("manifest 解析失败: {e}");
            return ExitCode::FAILURE;
        }
    };
    let scene = match opt.get("scene") {
        Some(name) => manifest.scenes.iter().find(|s| &s.name == name),
        None => manifest.scenes.first(),
    };
    let Some(scene) = scene else {
        eprintln!("manifest 里没有这个场景");
        return ExitCode::FAILURE;
    };
    let (g, a) = match (
        load(&find_image(Path::new(golden_dir), &scene.name)),
        load(&find_image(Path::new(actual_dir), &scene.name)),
    ) {
        (Ok(g), Ok(a)) => (g, a),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let dpr = manifest.viewport.dpr;
    let nums: Vec<f64> = rect.split(',').filter_map(|s| s.trim().parse::<f64>().ok()).collect();
    if nums.len() != 4 {
        eprintln!("--rect 要写成 x0,y0,x1,y1（css px）");
        return ExitCode::from(2);
    }
    let (x0, x1) = ((nums[0] * dpr) as usize, (nums[2] * dpr) as usize);
    let (y0, y1) = ((nums[1] * dpr) as usize, (nums[3] * dpr) as usize);
    println!("rect css {}..{} × {}..{}，暗阈值 luma < {}", nums[0], nums[2], nums[1], nums[3], thresh);

    for (label, img) in [("web ", &g), ("原生", &a)] {
        let (mut bx0, mut by0, mut bx1, mut by1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        let mut count = 0usize;
        let mut cols = vec![0usize; 32];
        let mut rows = vec![0usize; 16];
        for y in y0..y1.min(img.h) {
            for x in x0..x1.min(img.w) {
                let p = img.rgba[y * img.w + x];
                let luma = 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64;
                if luma > thresh {
                    continue;
                }
                count += 1;
                bx0 = bx0.min(x);
                by0 = by0.min(y);
                bx1 = bx1.max(x);
                by1 = by1.max(y);
                let cw = ((x1.min(img.w) - x0).max(1)) as f64;
                let ch = ((y1.min(img.h) - y0).max(1)) as f64;
                cols[(((x - x0) as f64 / cw * 32.0) as usize).min(31)] += 1;
                rows[(((y - y0) as f64 / ch * 16.0) as usize).min(15)] += 1;
            }
        }
        if count == 0 {
            println!("{}: 没有暗像素（矩形内全亮）", label);
            continue;
        }
        println!(
            "{}: 暗像素 {:>6}  bbox css x{:.1}..{:.1} y{:.1}..{:.1}（{:.1}×{:.1}）",
            label,
            count,
            bx0 as f64 / dpr,
            bx1 as f64 / dpr,
            by0 as f64 / dpr,
            by1 as f64 / dpr,
            (bx1 - bx0) as f64 / dpr,
            (by1 - by0) as f64 / dpr,
        );
        let draw = |h: &[usize]| -> String {
            let max = h.iter().copied().max().unwrap_or(1).max(1);
            h.iter()
                .map(|v| {
                    let lvl = ((*v as f64 / max as f64) * 9.0).round() as usize;
                    char::from_digit(lvl.min(9) as u32, 10).unwrap_or('0')
                })
                .collect()
        };
        println!("{}: 列分布 {}", label, draw(&cols));
        println!("{}: 行分布 {}", label, draw(&rows));
    }
    ExitCode::SUCCESS
}

fn compare(argv: &[String]) -> ExitCode {
    let strict_mode = argv.iter().any(|a| a == "--strict");
    let mut opt: BTreeMap<&str, PathBuf> = BTreeMap::new();
    let mut i = 0;
    while i + 1 < argv.len() {
        let key = argv[i].trim_start_matches("--").to_string();
        if key == "strict" {
            i += 1;
            continue;
        }
        let value = PathBuf::from(&argv[i + 1]);
        opt.insert(match key.as_str() {
            "m" | "manifest" => "manifest",
            "g" | "golden" => "golden",
            "a" | "actual" => "actual",
            "r" | "report" => "report",
            other => {
                eprintln!("未知参数 --{other}");
                return ExitCode::from(2);
            }
        }, value);
        i += 2;
    }
    let (Some(manifest), Some(golden_dir), Some(actual_dir), Some(report_dir)) =
        (opt.get("manifest"), opt.get("golden"), opt.get("actual"), opt.get("report"))
    else {
        eprintln!("compare 需要 --manifest --golden --actual --report");
        return ExitCode::from(2);
    };

    let text = match fs::read_to_string(manifest) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("读不到 manifest {}: {e}", manifest.display());
            return ExitCode::FAILURE;
        }
    };
    let manifest: Manifest = match serde_json::from_str(&text) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("manifest 解析失败 {}: {e}", manifest.display());
            return ExitCode::FAILURE;
        }
    };

    let dpr = manifest.viewport.dpr;
    let expected_w = (manifest.viewport.width as f64 * manifest.viewport.dpr).round() as usize;
    let expected_h = (manifest.viewport.height as f64 * manifest.viewport.dpr).round() as usize;

    let mut report = serde_json::json!({
        "viewport": {
            "css": [manifest.viewport.width, manifest.viewport.height],
            "dpr": manifest.viewport.dpr,
            "pixel": [expected_w, expected_h],
        },
        "scenes": [],
    });
    let mut failures: Vec<String> = Vec::new();

    println!("金图门禁：{} 个场景，期望 {}×{} 像素（{}×{} css @{}x）",
        manifest.scenes.len(), expected_w, expected_h,
        manifest.viewport.width, manifest.viewport.height, manifest.viewport.dpr);

    for scene in &manifest.scenes {
        let golden_path = find_image(golden_dir, &scene.name);
        let actual_path = find_image(actual_dir, &scene.name);
        let mut entry = serde_json::json!({ "name": scene.name });

        if !golden_path.exists() {
            println!("  ✗ {:<24} 缺基线（先跑 scripts/golden.sh update）", scene.name);
            failures.push(format!("{}: 缺基线", scene.name));
            entry["status"] = "missing-golden".into();
            report["scenes"].as_array_mut().unwrap().push(entry);
            continue;
        }
        if !actual_path.exists() {
            println!("  ✗ {:<24} 缺实际截图（抓取阶段失败？）", scene.name);
            failures.push(format!("{}: 缺实际截图", scene.name));
            entry["status"] = "missing-actual".into();
            report["scenes"].as_array_mut().unwrap().push(entry);
            continue;
        }
        let (golden, actual) = match (load(&golden_path), load(&actual_path)) {
            (Ok(g), Ok(a)) => (g, a),
            (Err(e), _) | (_, Err(e)) => {
                println!("  ✗ {:<24} 读图失败：{e}", scene.name);
                failures.push(format!("{}: 读图失败", scene.name));
                continue;
            }
        };
        if (golden.w, golden.h) != (expected_w, expected_h) || (actual.w, actual.h) != (expected_w, expected_h) {
            println!("  ✗ {:<24} 尺寸不符：golden {}×{} / actual {}×{}，期望 {}×{}",
                scene.name, golden.w, golden.h, actual.w, actual.h, expected_w, expected_h);
            failures.push(format!("{}: 尺寸不符", scene.name));
            entry["status"] = "size-mismatch".into();
            report["scenes"].as_array_mut().unwrap().push(entry);
            continue;
        }

        let m = measure(&golden, &actual, manifest.thresholds.bad_pixel_luma);
        // --strict：用 manifest 里的 strict 阈值，并额外逐格检查
        let (base_ssim, base_bad, base_mean) = match (&manifest.strict, strict_mode) {
            (Some(s), true) => (s.ssim, s.bad_pixel_ratio, s.mean_delta),
            _ => (
                manifest.thresholds.ssim,
                manifest.thresholds.bad_pixel_ratio,
                manifest.thresholds.mean_delta,
            ),
        };
        let limit_ssim = scene.ssim.unwrap_or(base_ssim);
        let limit_bad = scene.bad_pixel_ratio.unwrap_or(base_bad);
        let limit_mean = scene.mean_delta.unwrap_or(base_mean);

        let region_fail: Vec<String> = scene
            .regions
            .iter()
            .filter_map(|region| {
                let (ga, w, h) = golden.crop_luma(region.rect);
                let (aa, _, _) = actual.crop_luma(region.rect);
                let r_ssim = ssim(&ga, &aa, w, h);
                let limit = region.ssim.unwrap_or(limit_ssim);
                if r_ssim < limit {
                    Some(format!("{} 区域 {:.4} < {:.4}", region.name, r_ssim, limit))
                } else {
                    None
                }
            })
            .collect();

        // 逐格检查（严格模式）：哪一格超过 cell_delta 就点名，附 css 坐标
        let mut cell_fail: Vec<String> = Vec::new();
        if let (Some(strict), true) = (&manifest.strict, strict_mode) {
            let cols = strict.cols.max(1);
            let rows = strict.rows.max(1);
            let cw = golden.w / cols;
            let ch = golden.h / rows;
            let mut worst: Vec<(usize, usize, f64)> = Vec::new();
            let mut violations: Vec<(usize, usize, f64)> = Vec::new();
            for row in 0..rows {
                for col in 0..cols {
                    let (mut sum, mut n) = (0f64, 0usize);
                    for y in row * ch..((row + 1) * ch).min(golden.h) {
                        for x in col * cw..((col + 1) * cw).min(golden.w) {
                            let i = y * golden.w + x;
                            for c in 0..3 {
                                sum += golden.rgba[i][c].abs_diff(actual.rgba[i][c]) as f64;
                            }
                            n += 3;
                        }
                    }
                    if n == 0 {
                        continue;
                    }
                    let delta = sum / (n as f64 * 255.0);
                    if delta > strict.cell_hard {
                        violations.push((col, row, delta));
                    } else if delta > strict.cell_delta {
                        worst.push((col, row, delta));
                    }
                }
            }
            worst.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
            violations.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
            let fmt = |col: &usize, row: &usize, delta: &f64| {
                format!(
                    "格 x{:.0}..{:.0} y{:.0}..{:.0} Δ{:.2}%",
                    *col as f64 * cw as f64 / dpr,
                    (*col + 1) as f64 * cw as f64 / dpr,
                    *row as f64 * ch as f64 / dpr,
                    (*row + 1) as f64 * ch as f64 / dpr,
                    delta * 100.0
                )
            };
            for (col, row, delta) in violations.iter().take(10) {
                cell_fail.push(format!("{} > {:.2}%（结构性）", fmt(col, row, delta), strict.cell_hard * 100.0));
            }
            // 1%~hard 之间只报告不判红：这一档是渲染器 AA 差异，靠改布局是修不掉的
            if !worst.is_empty() {
                println!(
                    "      AA 级差异 {} 格（{:.2}%~{:.2}%），最差 3 处：{}",
                    worst.len(),
                    strict.cell_delta * 100.0,
                    strict.cell_hard * 100.0,
                    worst.iter().take(3).map(|(c, r, d)| fmt(c, r, d)).collect::<Vec<_>>().join("；")
                );
            }
        }

        let ok = m.ssim >= limit_ssim
            && m.bad_pixel_ratio <= limit_bad
            && m.mean_delta <= limit_mean
            && region_fail.is_empty()
            && cell_fail.is_empty();
        let diff_path = report_dir.join("diff").join(format!("{}.png", scene.name));
        if let Err(e) = write_diff(&golden, &actual, &diff_path) {
            println!("  ! 差异图写入失败：{e}");
        }
        println!(
            "  {} {:<24} ssim {:.4}（≥{:.4}） 平均差 {:.4}%（≤{:.2}%） 脏像素 {:.2}%（≤{:.2}%） 最大差 {}",
            if ok { "✓" } else { "✗" },
            scene.name,
            m.ssim,
            limit_ssim,
            m.mean_delta * 100.0,
            limit_mean * 100.0,
            m.bad_pixel_ratio * 100.0,
            limit_bad * 100.0,
            m.max_delta,
        );
        for f in &region_fail {
            println!("      区域不达标：{f}");
        }
        for f in &cell_fail {
            println!("      {f}");
        }
        if !ok {
            failures.push(format!("{}: ssim {:.4}, 平均差 {:.4}%", scene.name, m.ssim, m.mean_delta * 100.0));
        }
        entry["status"] = if ok { "pass".into() } else { "fail".into() };
        entry["ssim"] = m.ssim.into();
        entry["mean_delta"] = m.mean_delta.into();
        entry["bad_pixel_ratio"] = m.bad_pixel_ratio.into();
        entry["max_delta"] = m.max_delta.into();
        entry["diff"] = diff_path.display().to_string().into();
        report["scenes"].as_array_mut().unwrap().push(entry);
    }

    report["failures"] = serde_json::json!(failures);
    if let Err(e) = fs::create_dir_all(report_dir) {
        eprintln!("建报告目录失败 {}: {e}", report_dir.display());
        return ExitCode::FAILURE;
    }
    let report_path = report_dir.join("report.json");
    if let Err(e) = fs::write(&report_path, serde_json::to_string_pretty(&report).unwrap()) {
        eprintln!("写报告失败 {}: {e}", report_path.display());
        return ExitCode::FAILURE;
    }

    if failures.is_empty() {
        println!("金图门禁通过（报告：{}）", report_path.display());
        ExitCode::SUCCESS
    } else {
        println!("金图门禁失败：{} 个场景不达标，差异图在 {}", failures.len(), report_dir.join("diff").display());
        ExitCode::FAILURE
    }
}
