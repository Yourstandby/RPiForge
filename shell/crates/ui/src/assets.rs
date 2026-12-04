//! 位图资产：logo。
//!
//! 品牌图标来自仓库根的 RPiForge.ico/RPiForge.ico（实际是 1376×1696 的 PNG）。
//! scripts/export-icon.mjs 负责裁到内容、补成正方形、缩到 256，并同时生成
//! Web 侧用的 shell/ui/public/logo.svg —— 两边是同一张图，金图差异只剩采样方式。
//! 280×280 直接当纹理画到 22/64 css px 会有锯齿（bilinear 降采样太猛），
//! 所以先在 CPU 上做一次盒式缩放。

pub struct Assets {
    pub logo: Option<egui::TextureHandle>,
}

/// RPiForge 品牌图标（scripts/export-icon.mjs 从 RPiForge.ico 裁切+补正方形到 256×256）。
const ICON_PNG_B64: &str = include_str!("../assets/icon.png.b64");

/// sRGB ↔ 线性光。**降采样必须在线性光里做**：直接在 sRGB 数值上平均会让图像偏暗、
/// 边缘发灰——这正是之前 logo 那一格 Δ6% 的主因（Chrome 的高质量缩放走线性光）。
fn srgb_to_linear(c: u8) -> f32 {
    let s = c as f32 / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f32) -> u8 {
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// 线性光盒式降采样：每个目标像素取源矩形平均（颜色先转线性，alpha 权重预乘）。
fn box_downscale_linear(src: &[[u8; 4]], sw: usize, sh: usize, tw: usize, th: usize) -> Vec<[u8; 4]> {
    let mut out = vec![[0u8; 4]; tw * th];
    for ty in 0..th {
        for tx in 0..tw {
            let x0 = tx * sw / tw;
            let x1 = (((tx + 1) * sw) / tw).max(x0 + 1).min(sw);
            let y0 = ty * sh / th;
            let y1 = (((ty + 1) * sh) / th).max(y0 + 1).min(sh);
            let mut acc = [0f32; 3];
            let mut alpha = 0f32;
            let mut n = 0f32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = src[y * sw + x];
                    let a = p[3] as f32 / 255.0;
                    for c in 0..3 {
                        acc[c] += srgb_to_linear(p[c]) * a;
                    }
                    alpha += a;
                    n += 1.0;
                }
            }
            if n <= 0.0 {
                continue;
            }
            let a = alpha / n;
            let out_a = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            if a <= 0.000_1 {
                out[ty * tw + tx] = [0, 0, 0, 0];
                continue;
            }
            out[ty * tw + tx] = [
                linear_to_srgb(acc[0] / n / a),
                linear_to_srgb(acc[1] / n / a),
                linear_to_srgb(acc[2] / n / a),
                out_a,
            ];
        }
    }
    out
}

/// 盒式降采样（sRGB 空间，只给窗口图标用——图标由系统再缩，精度无关紧要）。
fn box_downscale(src: &[[u8; 4]], sw: usize, sh: usize, tw: usize, th: usize) -> Vec<[u8; 4]> {
    let mut out = vec![[0u8; 4]; tw * th];
    for ty in 0..th {
        for tx in 0..tw {
            let x0 = tx * sw / tw;
            let x1 = (((tx + 1) * sw) / tw).max(x0 + 1).min(sw);
            let y0 = ty * sh / th;
            let y1 = (((ty + 1) * sh) / th).max(y0 + 1).min(sh);
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = src[y * sw + x];
                    for c in 0..4 {
                        acc[c] += p[c] as u32;
                    }
                    n += 1;
                }
            }
            if n > 0 {
                out[ty * tw + tx] = [
                    (acc[0] / n) as u8,
                    (acc[1] / n) as u8,
                    (acc[2] / n) as u8,
                    (acc[3] / n) as u8,
                ];
            }
        }
    }
    out
}

fn decode_png(bytes: &[u8]) -> Option<(usize, usize, Vec<[u8; 4]>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        _ => return None,
    };
    let mut px = Vec::with_capacity(w * h);
    for p in buf[..info.buffer_size()].chunks_exact(channels) {
        px.push(match channels {
            4 => [p[0], p[1], p[2], p[3]],
            3 => [p[0], p[1], p[2], 255],
            2 => [p[0], p[0], p[0], p[1]],
            _ => [p[0], p[0], p[0], 255],
        });
    }
    Some((w, h, px))
}

/// eframe 的窗口图标：同一张图，保持 256×256 不降采样（系统按需自己缩）。
pub fn icon_data() -> Option<egui::IconData> {
    let bytes = crate::shot::b64_decode(ICON_PNG_B64)?;
    let (w, h, px) = decode_png(&bytes)?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for p in px {
        rgba.extend_from_slice(&p);
    }
    Some(egui::IconData { rgba, width: w as u32, height: h as u32 })
}

impl Assets {
    pub fn load(ctx: &egui::Context) -> Self {
        let logo = (|| {
            let bytes = crate::shot::b64_decode(ICON_PNG_B64)?;
            let (w, h, px) = decode_png(&bytes)?;
            // 纹理预降到 128×128，但**在线性光里降**（与 Chrome 的高质量缩放同路径）。
            // 目标 64css=128px 时正好 1:1，不需要再重采样；22css=44px 由渲染器缩。
            let (tw, th) = (128usize, 128usize);
            let small = box_downscale_linear(&px, w, h, tw, th);
            let mut raw = Vec::with_capacity(tw * th * 4);
            for p in &small {
                raw.extend_from_slice(p);
            }
            let image = egui::ColorImage::from_rgba_unmultiplied([tw, th], &raw);
            Some(ctx.load_texture("logo", image, egui::TextureOptions::LINEAR))
        })();
        Self { logo }
    }
}
