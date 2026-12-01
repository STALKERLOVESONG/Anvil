//! Post-processing for the enhanced 3D preview and Anvil's playtest.
//!
//! Each effect runs where it's cheapest:
//! - exposure, highlight roll-off and color grading (contrast, saturation,
//!   warmth) while a pixel is shaded, before colors are cut off at full
//!   brightness ([`Grade`]);
//! - edge smoothing (FXAA-style anti-aliasing) on the software renderer's
//!   finished frame ([`process`]);
//! - bloom: the bright parts are found and blurred at quarter size on the
//!   CPU, then added over the view by the graphics card, like the vignette
//!   ([`paint_overlays`]). [`composite`] does the same on the CPU for saved
//!   pictures.

use eframe::egui;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PostFx {
    /// Brightness multiplier (1 = unchanged).
    pub exposure: f32,
    /// Roll bright highlights off smoothly instead of cutting them off.
    pub tonemap: bool,
    /// 1 = unchanged.
    pub contrast: f32,
    /// 1 = unchanged, 0 = grey.
    pub saturation: f32,
    /// -1 cool .. 1 warm.
    pub warmth: f32,
    /// Glow around bright areas (0 = off).
    pub bloom: f32,
    /// Darker corners (0 = off).
    pub vignette: f32,
    /// Smooth jagged edges.
    pub aa: bool,
}

impl Default for PostFx {
    fn default() -> Self {
        PostFx { exposure: 1.0, tonemap: true, contrast: 1.06, saturation: 1.08, warmth: 0.1, bloom: 0.25, vignette: 0.2, aa: true }
    }
}

impl PostFx {
    /// Settings that change nothing (for tests and comparisons).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn neutral() -> PostFx {
        PostFx { exposure: 1.0, tonemap: false, contrast: 1.0, saturation: 1.0, warmth: 0.0, bloom: 0.0, vignette: 0.0, aa: false }
    }

    /// Clamped to sensible ranges (settings files can hold anything).
    pub fn sane(mut self) -> PostFx {
        let fix = |v: f32, lo: f32, hi: f32, def: f32| if v.is_finite() { v.clamp(lo, hi) } else { def };
        self.exposure = fix(self.exposure, 0.1, 4.0, 1.0);
        self.contrast = fix(self.contrast, 0.5, 1.5, 1.0);
        self.saturation = fix(self.saturation, 0.0, 2.0, 1.0);
        self.warmth = fix(self.warmth, -1.0, 1.0, 0.0);
        self.bloom = fix(self.bloom, 0.0, 2.0, 0.0);
        self.vignette = fix(self.vignette, 0.0, 1.0, 0.0);
        self
    }
}

/// Where highlights start rolling off (0..1 of full brightness).
const KNEE: f32 = 0.62;

/// Exposure and highlight roll-off for a shaded color (0..255 scale, may be
/// brighter than 255). Below the knee colors are unchanged, so normally lit
/// surfaces look as they do without it; brighter ones approach white smoothly.
#[inline]
pub fn tone(c: [f32; 3], exposure: f32, roll_off: bool) -> [f32; 3] {
    let mut o = [0.0; 3];
    for i in 0..3 {
        let x = c[i] / 255.0 * exposure;
        let y = if !roll_off || x <= KNEE { x } else { KNEE + (1.0 - KNEE) * (1.0 - (-(x - KNEE) / (1.0 - KNEE)).exp()) };
        o[i] = y * 255.0;
    }
    o
}

/// Exposure, roll-off and color grading, applied to each pixel as it's shaded.
#[derive(Clone, Copy, Debug)]
pub struct Grade {
    exposure: f32,
    roll_off: bool,
    saturation: f32,
    contrast: f32,
    warm: [f32; 3],
}

impl Grade {
    pub fn new(fx: &PostFx) -> Grade {
        let fx = fx.sane();
        Grade { exposure: fx.exposure, roll_off: fx.tonemap, saturation: fx.saturation, contrast: fx.contrast, warm: [1.0 + 0.07 * fx.warmth, 1.0 + 0.01 * fx.warmth, 1.0 - 0.08 * fx.warmth] }
    }

    /// A shaded color (0..255 scale), graded.
    #[inline]
    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let c = tone(c, self.exposure, self.roll_off);
        let l = c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114;
        let mut o = [0.0; 3];
        for i in 0..3 {
            let v = l + (c[i] - l) * self.saturation;
            o[i] = ((v - 127.5) * self.contrast + 127.5) * self.warm[i];
        }
        o
    }
}

/// Buffers kept between frames (no allocations per frame).
#[derive(Default)]
pub struct Scratch {
    luma: Vec<f32>,
    bloom_a: Vec<[f32; 3]>,
    bloom_b: Vec<[f32; 3]>,
    /// Size of the glow in `bloom_a` (quarter of the frame), 0 = none.
    glow: (usize, usize),
}

impl Scratch {
    /// The last frame's glow (quarter size, already scaled by the bloom
    /// strength) as a picture to add over the view.
    pub fn glow_image(&self) -> Option<egui::ColorImage> {
        let (qw, qh) = self.glow;
        if qw == 0 || qh == 0 {
            return None;
        }
        let pixels = self.bloom_a[..qw * qh].iter().map(|g| egui::Color32::from_rgb(q8(g[0]), q8(g[1]), q8(g[2]))).collect();
        Some(egui::ColorImage { size: [qw, qh], pixels })
    }
}

#[inline]
fn q8(v: f32) -> u8 {
    (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// Brightness of a pixel, 0..255 (integer weights for speed).
#[inline]
fn luma8(p: &[u8]) -> u32 {
    (p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8
}

/// The CPU part of post-processing on a finished RGBA frame: edge smoothing,
/// and the bloom glow (kept in `s` for [`paint_overlays`] / [`composite`]).
/// With the frame's `depth` (larger = nearer, 0 = nothing), only the edges of
/// shapes and strong color edges are smoothed, not texture detail.
pub fn process(color: &mut [u8], depth: Option<&[f32]>, w: usize, h: usize, fx: &PostFx, s: &mut Scratch) {
    s.glow = (0, 0);
    if w < 3 || h < 3 || color.len() < w * h * 4 {
        return;
    }
    let fx = fx.sane();
    if fx.aa {
        // small bands: edges bunch up in parts of the frame
        fxaa(color, depth.filter(|d| d.len() >= w * h), w, h, 2, s);
    }
    if fx.bloom > 0.001 {
        bloom_pass(color, w, h, fx.bloom, s);
    }
}

/// Darkening by the vignette at (x, y) of a w x h frame (0 = none, 1 = black).
#[inline]
fn vignette_at(v: f32, x: f32, y: f32, w: f32, h: f32) -> f32 {
    let (cx, cy) = (w * 0.5, h * 0.5);
    let d2 = ((x - cx).powi(2) + (y - cy).powi(2)) / (cx * cx + cy * cy).max(1e-6);
    (v * 0.8 * d2 * d2.sqrt()).clamp(0.0, 1.0)
}

/// Adds the glow and the vignette on the CPU, as [`paint_overlays`] draws
/// them on screen (for pictures that are saved, and tests).
pub fn composite(color: &mut [u8], w: usize, h: usize, fx: &PostFx, s: &Scratch) {
    let fx = fx.sane();
    let (qw, qh) = s.glow;
    let glow = qw > 0 && qh > 0;
    if !glow && fx.vignette <= 0.0 {
        return;
    }
    color.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        let gy = ((y as f32 + 0.5) / 4.0 - 0.5).clamp(0.0, (qh.max(1) - 1) as f32);
        let (gy0, fy) = (gy as usize, gy - gy.floor());
        let gy1 = (gy0 + 1).min(qh.max(1) - 1);
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let mut c = [p[0] as f32, p[1] as f32, p[2] as f32];
            if glow {
                let gx = ((x as f32 + 0.5) / 4.0 - 0.5).clamp(0.0, (qw - 1) as f32);
                let (gx0, fxx) = (gx as usize, gx - gx.floor());
                let gx1 = (gx0 + 1).min(qw - 1);
                let b = &s.bloom_a;
                let (a, bb, cc, d) = (b[gy0 * qw + gx0], b[gy0 * qw + gx1], b[gy1 * qw + gx0], b[gy1 * qw + gx1]);
                for i in 0..3 {
                    let g = (a[i] + (bb[i] - a[i]) * fxx) * (1.0 - fy) + (cc[i] + (d[i] - cc[i]) * fxx) * fy;
                    c[i] += g.min(1.0) * 255.0;
                }
            }
            let k = 1.0 - vignette_at(fx.vignette, x as f32 + 0.5, y as f32 + 0.5, w as f32, h as f32);
            for i in 0..3 {
                p[i] = (c[i] * k + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    });
}

/// Draws the glow (added on top) and the vignette over the 3D view on the
/// graphics card.
pub fn paint_overlays(painter: &egui::Painter, rect: egui::Rect, fx: &PostFx, glow: Option<egui::TextureId>) {
    let fx = fx.sane();
    if let Some(tex) = glow {
        let mut m = egui::Mesh::with_texture(tex);
        // premultiplied color with zero alpha: the glow is added, not blended
        m.add_rect_with_uv(rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::from_rgba_premultiplied(255, 255, 255, 0));
        painter.add(egui::Shape::mesh(m));
    }
    if fx.vignette > 0.0 {
        const N: u32 = 16;
        let mut m = egui::Mesh::default();
        for j in 0..=N {
            for i in 0..=N {
                let (u, v) = (i as f32 / N as f32, j as f32 / N as f32);
                let a = vignette_at(fx.vignette, u, v, 1.0, 1.0);
                m.vertices.push(egui::epaint::Vertex {
                    pos: egui::pos2(rect.min.x + rect.width() * u, rect.min.y + rect.height() * v),
                    uv: egui::epaint::WHITE_UV,
                    color: egui::Color32::from_black_alpha((a * 255.0).round() as u8),
                });
            }
        }
        for j in 0..N {
            for i in 0..N {
                let k = j * (N + 1) + i;
                m.add_triangle(k, k + 1, k + N + 1);
                m.add_triangle(k + 1, k + N + 2, k + N + 1);
            }
        }
        painter.add(egui::Shape::mesh(m));
    }
}

/// The bright parts of the frame at quarter size, blurred and scaled by the
/// bloom strength (into `bloom_a`).
fn bloom_pass(color: &[u8], w: usize, h: usize, strength: f32, s: &mut Scratch) {
    let (qw, qh) = (w.div_ceil(4), h.div_ceil(4));
    s.bloom_a.resize(qw * qh, [0.0; 3]);
    s.bloom_b.resize(qw * qh, [0.0; 3]);
    // soft threshold: only what's brighter than about 70% glows
    let mut k = [0.0f32; 256];
    for (l, v) in k.iter_mut().enumerate() {
        let t = ((l as f32 / 255.0 - 0.7) / 0.3).clamp(0.0, 1.0);
        *v = t * t / 255.0 * strength;
    }
    s.bloom_b.par_chunks_mut(qw).enumerate().for_each(|(qy, row)| {
        for (qx, out) in row.iter_mut().enumerate() {
            let mut sum = [0.0f32; 3];
            let mut n = 0.0;
            for y in qy * 4..(qy * 4 + 4).min(h) {
                let line = &color[(y * w + qx * 4) * 4..(y * w + (qx * 4 + 4).min(w)) * 4];
                for p in line.chunks_exact(4) {
                    let kk = k[luma8(p) as usize];
                    if kk > 0.0 {
                        for i in 0..3 {
                            sum[i] += p[i] as f32 * kk;
                        }
                    }
                    n += 1.0;
                }
            }
            *out = [sum[0] / n, sum[1] / n, sum[2] / n];
        }
    });
    // separable blur, about 3 quarter-pixels wide (12 full pixels)
    blur(&s.bloom_b, &mut s.bloom_a, qw, qh, true);
    blur(&s.bloom_a, &mut s.bloom_b, qw, qh, false);
    std::mem::swap(&mut s.bloom_a, &mut s.bloom_b);
    s.glow = (qw, qh);
}

/// One direction of a Gaussian blur over a `qw` x `qh` buffer.
fn blur(src: &[[f32; 3]], dst: &mut [[f32; 3]], qw: usize, qh: usize, across: bool) {
    const W: [f32; 7] = [0.1964, 0.1748, 0.1232, 0.0688, 0.0304, 0.0107, 0.0030];
    let norm = W[0] + 2.0 * W[1..].iter().sum::<f32>();
    dst.par_chunks_mut(qw).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let at = |d: i64| {
                if across {
                    src[y * qw + (x as i64 + d).clamp(0, qw as i64 - 1) as usize]
                } else {
                    src[(y as i64 + d).clamp(0, qh as i64 - 1) as usize * qw + x]
                }
            };
            let mut c = at(0).map(|v| v * W[0]);
            for (k, wk) in W.iter().enumerate().skip(1) {
                let (a, b) = (at(-(k as i64)), at(k as i64));
                for i in 0..3 {
                    c[i] += (a[i] + b[i]) * wk;
                }
            }
            *out = c.map(|v| v / norm);
        }
    });
}

/// Edge smoothing: finds where brightness jumps between neighbors, follows
/// the edge to see how long it is, and blends each pixel with the one across
/// the edge by how far it is from the edge's ends (FXAA's idea).
fn fxaa(color: &mut [u8], depth: Option<&[f32]>, w: usize, h: usize, rows: usize, s: &mut Scratch) {
    s.luma.resize(w * h, 0.0);
    s.luma.par_chunks_mut(w).zip(color.par_chunks(w * 4)).for_each(|(l, c)| {
        for (v, p) in l.iter_mut().zip(c.chunks_exact(4)) {
            *v = luma8(p) as f32 * (1.0 / 255.0);
        }
    });
    let lu = &s.luma;
    let src: &[u8] = color;
    let l = |x: i64, y: i64| lu[(y.clamp(0, h as i64 - 1) as usize) * w + x.clamp(0, w as i64 - 1) as usize];
    // contrast needed to count as an edge (fine texture detail is left alone),
    // and how far to follow an edge
    const EDGE_MIN: f32 = 0.0625;
    const EDGE_REL: f32 = 0.166;
    const STEPS: [i64; 6] = [1, 2, 2, 2, 4, 8];
    const STRONG: f32 = 0.3;
    // each band of rows lists the pixels it changes (few: only along edges),
    // so the frame is read while it's worked on and written after
    let changes: Vec<Vec<(u32, [u8; 3])>> = (0..h.div_ceil(rows))
        .into_par_iter()
        .map(|bi| {
            let mut out = Vec::new();
            let y0 = bi * rows;
            for yu in y0..(y0 + rows).min(h) {
                // the frame's outer pixels are left as they are
                if yu == 0 || yu + 1 >= h {
                    continue;
                }
                let y = yu as i64;
                let (up, mid, down) = (&lu[(yu - 1) * w..yu * w], &lu[yu * w..(yu + 1) * w], &lu[(yu + 1) * w..(yu + 2) * w]);
                for xu in 1..w - 1 {
                    let m = mid[xu];
                    let (n, so, e, we) = (up[xu], down[xu], mid[xu + 1], mid[xu - 1]);
                    let hi = m.max(n).max(so).max(e).max(we);
                    let lo = m.min(n).min(so).min(e).min(we);
                    let range = hi - lo;
                    if range < EDGE_MIN.max(hi * EDGE_REL) {
                        continue;
                    }
                    // inside a surface (no jump in depth), only strong edges count
                    if let (Some(d), true) = (depth, range < STRONG) {
                        let i = yu * w + xu;
                        let dm = d[i];
                        let jump = |o: f32| (o - dm).abs() > 0.04 * o.max(dm);
                        if !(jump(d[i - 1]) || jump(d[i + 1]) || jump(d[i - w]) || jump(d[i + w])) {
                            continue;
                        }
                    }
                    let x = xu as i64;
                    let (nw, ne, sw, se) = (up[xu - 1], up[xu + 1], down[xu - 1], down[xu + 1]);
                    // a lone bright or dark pixel gets blended more
                    let avg = (2.0 * (n + so + e + we) + nw + ne + sw + se) / 12.0;
                    let sub = ((avg - m).abs() / range).clamp(0.0, 1.0);
                    let sub = (-2.0 * sub + 3.0) * sub * sub;
                    let sub = sub * sub * 0.75;
                    // horizontal edge (rows differ) or vertical edge (columns differ)
                    let horz = (n + so - 2.0 * m).abs() * 2.0 + (nw + sw - 2.0 * we).abs() + (ne + se - 2.0 * e).abs();
                    let vert = (we + e - 2.0 * m).abs() * 2.0 + (nw + ne - 2.0 * n).abs() + (sw + se - 2.0 * so).abs();
                    let is_h = horz >= vert;
                    let (l1, l2) = if is_h { (n, so) } else { (we, e) };
                    let (g1, g2) = ((l1 - m).abs(), (l2 - m).abs());
                    let neg = g1 >= g2;
                    let side = if neg { l1 } else { l2 };
                    let grad = 0.25 * g1.max(g2);
                    let local = 0.5 * (side + m);
                    // walk along the edge both ways, on the line between this pixel and the other side
                    let (dx, dy) = if is_h { (1i64, 0i64) } else { (0, 1) };
                    let (ox, oy) = if is_h { (0, if neg { -1 } else { 1 }) } else { (if neg { -1 } else { 1 }, 0) };
                    let along = |k: i64| -> f32 {
                        let (px, py) = (x + dx * k, y + dy * k);
                        0.5 * (l(px, py) + l(px + ox, py + oy)) - local
                    };
                    let (mut d1, mut d2) = (0i64, 0i64);
                    let (mut e1, mut e2) = (0.0f32, 0.0f32);
                    let (mut done1, mut done2) = (false, false);
                    for st in STEPS {
                        if !done1 {
                            d1 += st;
                            e1 = along(-d1);
                            done1 = e1.abs() >= grad;
                        }
                        if !done2 {
                            d2 += st;
                            e2 = along(d2);
                            done2 = e2.abs() >= grad;
                        }
                        if done1 && done2 {
                            break;
                        }
                    }
                    let (closer, end) = if d1 < d2 { (d1, e1) } else { (d2, e2) };
                    let thick = (d1 + d2) as f32;
                    let offset = if (end < 0.0) != (m < local) { 0.5 - closer as f32 / thick } else { 0.0 };
                    let f = offset.max(sub).clamp(0.0, 0.5 + f32::EPSILON);
                    if f <= 0.0 {
                        continue;
                    }
                    let (sx, sy) = ((x + ox) as usize, (y + oy) as usize);
                    let si = (sy * w + sx) * 4;
                    let mi = (yu * w + xu) * 4;
                    let mut c = [0u8; 3];
                    for ch in 0..3 {
                        let a = src[mi + ch] as f32;
                        let b = src[si + ch] as f32;
                        c[ch] = (a + (b - a) * f + 0.5) as u8;
                    }
                    out.push(((yu * w + xu) as u32, c));
                }
            }
            out
        })
        .collect();
    for (i, c) in changes.into_iter().flatten() {
        let o = i as usize * 4;
        color[o..o + 3].copy_from_slice(&c);
    }
}
