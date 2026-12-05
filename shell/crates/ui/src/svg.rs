//! SVG 图标渲染：把 Web 侧 <svg> 的 path 折线化，按 rect 缩放后描边。
//!
//! 为什么不用位图：图标是 stroke 几何，浏览器里能直接读到 path 数据。折线化后按 rect
//! 等比缩放描边，换颜色/尺寸都不失真，也不需要 SVG 光栅化器。
//!
//! 覆盖 lucide 实际用到的子集：M m L l H h V v C c S s Q q T t A a Z z，
//! 外加 probe-icons.js 产生的 CIRCLE / RECT / LINE 三个哨兵。所有 viewBox 都是 0 0 24 24。

use std::sync::OnceLock;

use eframe::egui::{self, pos2, Color32, Pos2, Stroke};

use crate::icons::{Icon, ICONS};
use crate::theme::{self, Theme};

/// 折线化结果只算一次：39 个图标的 path 解析 + 贝塞尔/弧采样是纯几何计算，
/// 每帧重算是纯浪费（原先每帧 ~2400 字符的解析 + 上千次采样）。
static GEO: OnceLock<Vec<Vec<Vec<(f32, f32)>>>> = OnceLock::new();

fn geo() -> &'static Vec<Vec<Vec<(f32, f32)>>> {
    GEO.get_or_init(|| {
        ICONS
            .iter()
            .map(|icon| icon.shapes.iter().flat_map(|shape| flatten(shape)).collect())
            .collect()
    })
}

pub fn draw_all(painter: &egui::Painter, t: &Theme) {
    draw_all_except(painter, t, &[]);
}

/// 右侧图标栏（x≈845..890）跟着面板左边缘平移；其余图标位置不变
pub fn draw_all_with_rail(painter: &egui::Painter, t: &Theme, rail_shift: f32) {
    if rail_shift.abs() < 0.01 {
        draw_all(painter, t);
        return;
    }
    let cache = geo();
    for (idx, icon) in ICONS.iter().enumerate() {
        let color = if icon.tok.is_empty() {
            Color32::from_rgb(icon.rgb[0], icon.rgb[1], icon.rgb[2])
        } else {
            let fallback = rpiforge_theme::Rgba::opaque(icon.rgb[0], icon.rgb[1], icon.rgb[2]);
            theme::color(t.palette.get(icon.tok).unwrap_or(fallback))
        };
        let dx = if icon.x >= 845.0 && icon.x <= 890.0 { rail_shift } else { 0.0 };
        draw_icon_shifted(painter, &cache[idx], icon, color, dx, icon_dy(icon));
    }
}

/// 跳过中心落在 skip 矩形里的图标。
///
/// 用于**条件图标**：图标表是从一次完整抓取导出的，里面有些按钮只在该出现的时候出现
/// （Web 的「滚动到底」箭头、输入卡里跟附件/多模态相关的两个按钮）。无条件画出来
/// 就是空态里飘一个 ↓、卡片里两个看不懂的字形。
pub fn draw_all_except(painter: &egui::Painter, t: &Theme, skip: &[egui::Rect]) {
    let cache = geo();
    for (idx, icon) in ICONS.iter().enumerate() {
        if !skip.is_empty() {
            let center = pos2(icon.x + icon.w * 0.5, icon.y + icon.h * 0.5);
            if skip.iter().any(|rect| rect.contains(center)) {
                continue;
            }
        }
        let color = if icon.tok.is_empty() {
            Color32::from_rgb(icon.rgb[0], icon.rgb[1], icon.rgb[2])
        } else {
            let fallback = rpiforge_theme::Rgba::opaque(icon.rgb[0], icon.rgb[1], icon.rgb[2]);
            theme::color(t.palette.get(icon.tok).unwrap_or(fallback))
        };
        draw_icon(painter, &cache[idx], icon, color, icon_dy(icon));
    }
}

/// 图标的竖直偏移：工具栏 / 输入卡 / 侧栏底部那一排要跟着窗口下边缘走，
/// 右栏图标栏（x≥845）是竖直排布的，不跟着动。
fn icon_dy(icon: &Icon) -> f32 {
    if icon.x >= 845.0 {
        0.0
    } else if icon.y >= 430.0 {
        crate::shell::dy()
    } else {
        0.0
    }
}

fn draw_icon(painter: &egui::Painter, polys: &[Vec<(f32, f32)>], icon: &Icon, color: Color32, dy: f32) {
    draw_icon_shifted(painter, polys, icon, color, 0.0, dy);
}

fn draw_icon_shifted(
    painter: &egui::Painter,
    polys: &[Vec<(f32, f32)>],
    icon: &Icon,
    color: Color32,
    dx: f32,
    dy: f32,
) {
    let sx = icon.w / 24.0;
    let sy = icon.h / 24.0;
    let scale = sx.min(sy);
    let stroke = Stroke::new((icon.stroke * scale).max(0.6), color);
    let map = |x: f32, y: f32| pos2(icon.x + dx + x * sx, icon.y + dy + y * sy);
    for poly in polys {
        let pts: Vec<Pos2> = poly.iter().map(|(x, y)| map(*x, *y)).collect();
        match pts.len() {
            0 => {}
            1 => {
                painter.circle_filled(pts[0], stroke.width * 0.5, color);
            }
            _ => {
                painter.add(egui::Shape::line(pts, stroke));
            }
        }
    }
}

/// 字节流读取器：数字与弧标志位分开读（弧的两个标志位是单字符 0/1）。
struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn new(s: &'a str) -> Self {
        Self { b: s.as_bytes(), i: 0 }
    }

    fn skip_sep(&mut self) {
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if c == b' ' || c == b',' || c == b'\t' || c == b'\r' || c == b'\n' {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_sep();
        self.b.get(self.i).map(|c| *c as char)
    }

    fn peek_is_command(&mut self) -> Option<char> {
        let c = self.peek()?;
        if c.is_ascii_alphabetic() && c != 'e' && c != 'E' {
            Some(c)
        } else {
            None
        }
    }

    fn num(&mut self) -> Option<f32> {
        self.skip_sep();
        let start = self.i;
        let mut dot = false;
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if c.is_ascii_digit() {
                self.i += 1;
                continue;
            }
            if c == b'.' {
                // 第二个小数点是**下一个数字的开头**：SVG 允许 "1.68.474" / "-1.68.474" 这种连写，
                // 一并吞掉会让 parse 失败、整条 path 从这里截断（拼图图标就只画出一半）。
                if dot {
                    break;
                }
                dot = true;
                self.i += 1;
                continue;
            }
            if c == b'-' || c == b'+' {
                // 指数里的正负号不能当成新数字的开头
                if self.i > start {
                    let prev = self.b[self.i - 1];
                    if prev != b'e' && prev != b'E' {
                        break;
                    }
                }
                self.i += 1;
                continue;
            }
            if c == b'e' || c == b'E' {
                self.i += 1;
                continue;
            }
            break;
        }
        if start == self.i {
            return None;
        }
        std::str::from_utf8(&self.b[start..self.i]).ok()?.parse().ok()
    }

    fn flag(&mut self) -> Option<f32> {
        self.skip_sep();
        let c = *self.b.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(0.0),
            b'1' => Some(1.0),
            _ => None,
        }
    }
}

/// 一条 token 返回若干条折线（M 开新子路径，Z 闭合）。
fn flatten(shape: &str) -> Vec<Vec<(f32, f32)>> {
    if let Some(rest) = shape.strip_prefix("CIRCLE ") {
        let v: Vec<f32> = rest.split_whitespace().filter_map(|s| s.parse().ok()).collect();
        if v.len() < 3 {
            return vec![];
        }
        let (cx, cy, r) = (v[0], v[1], v[2]);
        let mut pts: Vec<(f32, f32)> = (0..33)
            .map(|k| {
                let a = k as f32 / 32.0 * std::f32::consts::TAU;
                (cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        pts.pop();
        return vec![pts];
    }
    if let Some(rest) = shape.strip_prefix("RECT ") {
        let v: Vec<f32> = rest.split_whitespace().filter_map(|s| s.parse().ok()).collect();
        if v.len() < 4 {
            return vec![];
        }
        let (x, y, w, h) = (v[0], v[1], v[2], v[3]);
        return vec![vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]];
    }
    if let Some(rest) = shape.strip_prefix("LINE ") {
        let v: Vec<f32> = rest.split_whitespace().filter_map(|s| s.parse().ok()).collect();
        if v.len() < 4 {
            return vec![];
        }
        return vec![vec![(v[0], v[1]), (v[2], v[3])]];
    }

    let mut polys: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut cur = (0.0f32, 0.0f32);
    let mut start = cur;
    let mut ctrl: Option<(f32, f32)> = None; // 上一个控制点（S/T 用）
    let mut r = Reader::new(shape);
    let mut cmd: Option<char> = None;

    while let Some(c) = r.peek_is_command().or(cmd) {
        let rel = c.is_ascii_lowercase();
        let up = c.to_ascii_uppercase();
        if r.peek_is_command().is_some() {
            r.i += 1;
        }
        cmd = Some(c);
        match up {
            'M' => {
                let (Some(x), Some(y)) = (r.num(), r.num()) else { break };
                cur = if rel { (cur.0 + x, cur.1 + y) } else { (x, y) };
                start = cur;
                polys.push(vec![cur]);
                cmd = Some(if rel { 'l' } else { 'L' });
            }
            'L' => {
                let (Some(x), Some(y)) = (r.num(), r.num()) else { break };
                cur = if rel { (cur.0 + x, cur.1 + y) } else { (x, y) };
                push(&mut polys, cur);
            }
            'H' => {
                let Some(x) = r.num() else { break };
                cur.0 = if rel { cur.0 + x } else { x };
                push(&mut polys, cur);
            }
            'V' => {
                let Some(y) = r.num() else { break };
                cur.1 = if rel { cur.1 + y } else { y };
                push(&mut polys, cur);
            }
            'C' | 'S' | 'Q' | 'T' => {
                let pair = |r: &mut Reader| -> Option<(f32, f32)> {
                    let (a, b) = (r.num()?, r.num()?);
                    Some(if rel { (cur.0 + a, cur.1 + b) } else { (a, b) })
                };
                let (mut c1, c2, end) = match up {
                    'C' => {
                        let (Some(a), Some(b), Some(d)) = (pair(&mut r), pair(&mut r), pair(&mut r)) else { break };
                        (a, b, d)
                    }
                    'S' => {
                        let c1 = match ctrl {
                            Some((px, py)) => (2.0 * cur.0 - px, 2.0 * cur.1 - py),
                            None => cur,
                        };
                        let (Some(b), Some(d)) = (pair(&mut r), pair(&mut r)) else { break };
                        (c1, b, d)
                    }
                    'Q' => {
                        let (Some(b), Some(d)) = (pair(&mut r), pair(&mut r)) else { break };
                        // 二次转三次
                        let c1 = (
                            cur.0 + 2.0 / 3.0 * (b.0 - cur.0),
                            cur.1 + 2.0 / 3.0 * (b.1 - cur.1),
                        );
                        let c2 = (d.0 + 2.0 / 3.0 * (b.0 - d.0), d.1 + 2.0 / 3.0 * (b.1 - d.1));
                        (c1, c2, d)
                    }
                    _ => {
                        let b = match ctrl {
                            Some((px, py)) => (2.0 * cur.0 - px, 2.0 * cur.1 - py),
                            None => cur,
                        };
                        let Some(d) = pair(&mut r) else { break };
                        let c1 = (cur.0 + 2.0 / 3.0 * (b.0 - cur.0), cur.1 + 2.0 / 3.0 * (b.1 - cur.1));
                        let c2 = (d.0 + 2.0 / 3.0 * (b.0 - d.0), d.1 + 2.0 / 3.0 * (b.1 - d.1));
                        (c1, c2, d)
                    }
                };
                if matches!(up, 'Q' | 'T') {
                    // 上面的转换已经把二次点变成等效三次控制点对
                    let _ = &mut c1;
                }
                let n = 12;
                for k in 1..=n {
                    let t = k as f32 / n as f32;
                    let mt = 1.0 - t;
                    let x = mt * mt * mt * cur.0 + 3.0 * mt * mt * t * c1.0 + 3.0 * mt * t * t * c2.0 + t * t * t * end.0;
                    let y = mt * mt * mt * cur.1 + 3.0 * mt * mt * t * c1.1 + 3.0 * mt * t * t * c2.1 + t * t * t * end.1;
                    push(&mut polys, (x, y));
                }
                ctrl = Some(c2);
                cur = end;
            }
            'A' => {
                let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(x), Some(y)) = (
                    r.num(),
                    r.num(),
                    r.num(),
                    r.flag(),
                    r.flag(),
                    r.num(),
                    r.num(),
                ) else {
                    break;
                };
                let end = if rel { (cur.0 + x, cur.1 + y) } else { (x, y) };
                for p in arc_points(cur, end, rx, ry, rot, large > 0.5, sweep > 0.5) {
                    push(&mut polys, p);
                }
                cur = end;
            }
            'Z' => {
                if let Some(last) = polys.last_mut() {
                    last.push(start);
                }
                cur = start;
            }
            _ => break,
        }
        if r.peek_is_command().is_none() && r.peek().is_none() {
            break;
        }
    }
    polys
}

fn push(polys: &mut Vec<Vec<(f32, f32)>>, p: (f32, f32)) {
    match polys.last_mut() {
        Some(last) => last.push(p),
        None => polys.push(vec![p]),
    }
}

/// SVG 椭圆弧：端点参数化 → 中心参数化 → 采样。符号约定照 SVG 1.1 附录 F.6。
fn arc_points(
    from: (f32, f32),
    to: (f32, f32),
    rx: f32,
    ry: f32,
    rot_deg: f32,
    large: bool,
    sweep: bool,
) -> Vec<(f32, f32)> {
    let (x1, y1) = (from.0 as f64, from.1 as f64);
    let (x2, y2) = (to.0 as f64, to.1 as f64);
    let (mut rx, mut ry) = (rx.abs() as f64, ry.abs() as f64);
    if rx < 1e-6 || ry < 1e-6 {
        return vec![to];
    }
    let phi = (rot_deg as f64).to_radians();
    let (sin_p, cos_p) = (phi.sin(), phi.cos());
    let dx2 = (x1 - x2) / 2.0;
    let dy2 = (y1 - y2) / 2.0;
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = (num.max(0.0) / den.max(1e-12)).sqrt();
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;
    let cx = cos_p * cxp - sin_p * cyp + (x1 + x2) / 2.0;
    let cy = sin_p * cxp + cos_p * cyp + (y1 + y2) / 2.0;
    let angle = |ux: f64, uy: f64, vx: f64, vy: f64| ((ux * vx + uy * vy) / ((ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt()).max(1e-12)).clamp(-1.0, 1.0).acos();
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let mut theta = angle(1.0, 0.0, ux, uy);
    if uy < 0.0 {
        theta = -theta;
    }
    let mut delta = angle(ux, uy, vx, vy);
    if ux * vy - uy * vx < 0.0 {
        delta = -delta;
    }
    if sweep && delta < 0.0 {
        delta += std::f64::consts::TAU;
    } else if !sweep && delta > 0.0 {
        delta -= std::f64::consts::TAU;
    }
    let steps = ((delta.abs() / (std::f64::consts::PI / 8.0)).ceil() as usize).max(2);
    (1..=steps)
        .map(|k| {
            let a = theta + delta * k as f64 / steps as f64;
            let (sa, ca) = (a.sin(), a.cos());
            let x = cx + rx * ca * cos_p - ry * sa * sin_p;
            let y = cy + rx * ca * sin_p + ry * sa * cos_p;
            (x as f32, y as f32)
        })
        .collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    fn bbox(polys: &[Vec<(f32, f32)>]) -> ((f32, f32), (f32, f32), usize) {
        let mut min = (f32::MAX, f32::MAX);
        let mut max = (f32::MIN, f32::MIN);
        let mut n = 0usize;
        for p in polys.iter().flatten() {
            min = (min.0.min(p.0), min.1.min(p.1));
            max = (max.0.max(p.0), max.1.max(p.1));
            n += 1;
        }
        (min, max, n)
    }

    #[test]
    fn 连写小数点要当成两个数字() {
        // 拼图图标的 path 里有 "a1 1 0 0 0-1.68.474"：吞掉第二个小数点会让 parse 失败，
        // 整条 path 从这里截断，现象就是图标只画出一半。
        let polys = flatten("M10 10L1.68.474");
        let last = *polys.last().unwrap().last().unwrap();
        assert!((last.0 - 1.68).abs() < 1e-3, "x={}", last.0);
        assert!((last.1 - 0.474).abs() < 1e-3, "y={}", last.1);
    }

    #[test]
    fn 拼图图标要画全() {
        // 就是侧栏底部最左边那颗（DOM x=36.6, y=848）；这个 bug 的现场就是它只剩右半边。
        let icon = ICONS
            .iter()
            .find(|i| (i.x - 36.6).abs() < 0.1 && (i.y - 848.0).abs() < 0.1)
            .expect("找不到拼图图标");
        let polys: Vec<Vec<(f32, f32)>> = icon.shapes.iter().flat_map(|s| flatten(s)).collect();
        let (min, max, n) = bbox(&polys);
        assert!(n > 120, "折线点太少（{n}），path 被截断了");
        assert!(min.0 < 3.0, "左半边没了：{:?}", min);
        assert!(max.0 > 21.0 && max.1 > 21.0, "右下被截断：{:?}", max);
    }

    #[test]
    fn 所有图标的折线都不越界也不为空() {
        for (index, icon) in ICONS.iter().enumerate() {
            let polys: Vec<Vec<(f32, f32)>> = icon.shapes.iter().flat_map(|s| flatten(s)).collect();
            let (min, max, n) = bbox(&polys);
            assert!(n > 0, "#{index} @({},{}) 一个点都没解出来", icon.x, icon.y);
            // viewBox 是 0 0 24 24；越界说明解析把数字接错了
            assert!(min.0 > -1.0 && min.1 > -1.0 && max.0 < 25.0 && max.1 < 25.0, "#{index} 越界：{:?}..{:?}", min, max);
        }
    }
}
