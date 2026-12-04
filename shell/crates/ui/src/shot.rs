//! 截图落盘：PNG 的 base64 文本。
//!
//! 为什么不是裸 PNG：本机终端安全软件会在几十秒内把仓库里的图片改写成
//! %TSD-Header-###% 密文，PNG 存不住。金图门禁读的就是 .png.b64
//! （见 docs/dev/golden.md）。

use std::path::Path;

const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64(bytes: &[u8]) -> String {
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

/// base64 → 字节（字体资产走这条路径，见 fonts.rs）。
pub fn b64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in text.bytes() {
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

/// 把 ColorImage 写成 <path>.b64（PNG 的 base64）。返回 (宽, 高, 字节数)。
pub fn write_png_b64(path: &Path, image: &egui::ColorImage) -> Result<(usize, usize, usize), String> {
    let size = image.size();
    let (w, h) = (size[0], size[1]);
    let mut raw = Vec::with_capacity(w * h * 3);
    for px in image.pixels() {
        raw.extend_from_slice(&[px.r(), px.g(), px.b()]);
    }
    let mut png = Vec::new();
    {
        let mut enc = png::Encoder::new(std::io::Cursor::new(&mut png), w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&raw).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    let out = path.with_extension("png.b64");
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&out, b64(&png)).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok((w, h, png.len()))
}
