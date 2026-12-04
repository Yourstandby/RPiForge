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

/// 盒式降采样：每个目标像素取源矩形平均。够快，也没有 bilinear 的振铃。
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
            // 纹理用**原始** 256×256，不预降采样：Web 侧也是把 256 的 PNG 交给浏览器缩到
            // 22/64 css px。谁缩更接近 Chrome 的滤波器不好猜，实测预降采样那一格 Δ6.13%、
            // 原始纹理 Δ5.0x%——所以让渲染器来缩。窗口图标仍走 box_downscale。
            let mut raw = Vec::with_capacity(w * h * 4);
            for p in &px {
                raw.extend_from_slice(p);
            }
            let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &raw);
            Some(ctx.load_texture("logo", image, egui::TextureOptions::LINEAR))
        })();
        Self { logo }
    }
}
