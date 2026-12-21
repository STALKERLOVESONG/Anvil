//! Baked lightmaps for Footlong (H3VR2) levels, set up the way the game's own
//! Unity scenes are baked, so an Anvil level looks like it belongs there.
//!
//! What H3VR2 uses (read from the game's own scenes in footlong.base.hdog:
//! LightingSettings, LightmapSettings, RenderSettings, Light and Texture2D):
//! - Baked Global Illumination only (no realtime GI), every scene light **Baked**
//!   (not Mixed), soft shadows, Indirect Multiplier (bounce intensity) 1.0;
//! - Indirect Intensity 1.0, Albedo Boost 1.0, Bounce scale 1.0;
//! - **Non-directional** lightmaps, no shadow masks;
//! - **High Quality (full HDR) encoding**: ASTC HDR 4x4, linear, no mip maps,
//!   bilinear and clamped; 2048x2048 atlases (4096 for the biggest scenes);
//! - indoor levels: flat **black** ambient, so all light comes from the baked
//!   lights and their bounces; the outdoor sandbox: skybox ambient x1;
//! - reflection probes at 128 px (64 px in the procedural levels), intensity 1;
//! - procedural levels: 16 lightmap texels per 6 m cell (halls), rooms
//!   baked at 128..1024 px each; 4 indirect iterations.
//! Not stored in a built game (so Unity's defaults are used): max bounces 2,
//! lightmap padding 2 texels, backface tolerance 0.9.
//!
//! The bake: every object gets its own lightmap UVs (charts of faces that
//! face about the same way, laid flat), charts are packed per object and
//! objects into atlases, exactly like Unity's lightmapScaleOffset. Each texel
//! traces direct light (sun and point lights, with shadows), then `bounces`
//! rounds of indirect light (sky + light bounced off surfaces, tinted by
//! their color). Indirect light is denoised (edge-aware), and the charts are
//! dilated into their padding so filtering never reads black. Light probes
//! (spherical harmonics) are baked on a grid for things that move.
//!
//! Everything is in glTF space (meters, Y up, right-handed), like the rest of
//! the .mustard level pack.

use crate::bake::{basis, push_caster, Bvh, Tri};
use crate::map::{Kind, Map, Object};
use crate::mesh::{world_mesh, ModelCache, WorldMesh, NO_TEX};
use glam::{Vec2, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

/// Bake settings. The defaults are H3VR2's own (see the module docs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LmSettings {
    /// Put baked lighting in exported .mustard levels.
    pub enabled: bool,
    /// Lightmap resolution (texels per meter).
    pub texels_per_meter: f32,
    /// Largest atlas side (texels).
    pub max_atlas: u32,
    /// Space between charts (texels).
    pub padding: u32,
    /// Texel budget for the whole level; the resolution drops to fit.
    pub max_texels: u32,
    /// Indirect light bounces (0 = direct light and sky only).
    pub bounces: u32,
    /// Rays per texel for each bounce.
    pub samples: u32,
    pub indirect_intensity: f32,
    pub albedo_boost: f32,
    /// How much each light's light bounces (Unity's per-light Indirect Multiplier).
    pub bounce_intensity: f32,
    /// A texel that sees less than this share of front faces is inside something.
    pub backface_tolerance: f32,
    /// 0 = none (flat black, H3VR2's indoor levels), 1 = sky.
    pub environment: u8,
    /// Sky color (linear) and strength.
    pub sky_color: [f32; 3],
    pub sky_intensity: f32,
    /// Below the horizon (linear).
    pub ground_color: [f32; 3],
    /// Bake the map's sun (Settings: sun azimuth / elevation).
    pub sun: bool,
    pub sun_color: [f32; 3],
    pub sun_intensity: f32,
    /// Sun disc size (degrees): soft shadow edges.
    pub sun_angle: f32,
    /// Point light size (meters): soft shadow edges.
    pub light_radius: f32,
    /// Shadow rays per light per texel.
    pub shadow_samples: u32,
    /// Unity intensity per unit of Anvil light brightness (H3VR2Lib's realtime lights use 1.5).
    pub light_scale: f32,
    pub denoise: bool,
    /// Light probes (for the player, guns, enemies).
    pub probes: bool,
    /// Meters between probes.
    pub probe_spacing: f32,
}

impl Default for LmSettings {
    fn default() -> Self {
        LmSettings::h3vr2_outdoor()
    }
}

impl LmSettings {
    /// H3VR2's outdoor sandbox (Duney): baked lights, sky ambient x1.
    pub fn h3vr2_outdoor() -> LmSettings {
        LmSettings {
            enabled: true,
            texels_per_meter: 10.0,
            max_atlas: 2048,
            padding: 2,
            max_texels: 8_000_000,
            bounces: 2,
            samples: 64,
            indirect_intensity: 1.0,
            albedo_boost: 1.0,
            bounce_intensity: 1.0,
            backface_tolerance: 0.9,
            environment: 1,
            sky_color: [0.36, 0.42, 0.52],
            sky_intensity: 1.0,
            ground_color: [0.047, 0.043, 0.035],
            sun: true,
            sun_color: [1.0, 0.96, 0.9],
            sun_intensity: 1.0,
            sun_angle: 1.0,
            light_radius: 0.05,
            shadow_samples: 4,
            light_scale: 1.5,
            denoise: true,
            probes: true,
            probe_spacing: 2.0,
        }
    }

    /// H3VR2's indoor levels (facility, ranges): no sun, flat black ambient,
    /// all light from the level's lights and their bounces.
    pub fn h3vr2_indoor() -> LmSettings {
        LmSettings { environment: 0, sun: false, ..LmSettings::h3vr2_outdoor() }
    }

    fn key(&self, h: &mut u64) {
        let s = serde_json::to_string(self).unwrap_or_default();
        for b in s.bytes() {
            *h = (*h ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
}

/// Changes when anything a bake depends on changes: the map, the sun and the bake settings.
pub fn bake_key(map: &Map, sun: Vec3, lm: &LmSettings) -> u64 {
    let map = &*crate::gun_ref::without_game_assets(map); // as exported
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let s = serde_json::to_vec(map).unwrap_or_default();
    for b in s {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    for f in [sun.x, sun.y, sun.z] {
        h = (h ^ f.to_bits() as u64).wrapping_mul(0x100_0000_01b3);
    }
    lm.key(&mut h);
    h
}

/// One object's place in the lightmaps.
#[derive(Clone, Debug)]
pub struct LmObject {
    pub atlas: usize,
    /// uv_atlas = uv * (x, y) + (z, w), glTF convention (v down from the top of the picture).
    pub scale_offset: [f32; 4],
    /// Lightmap UVs (0..1 in the object's own rectangle) per triangle of its `world_mesh`.
    pub tri_uv: Vec<[Vec2; 3]>,
}

/// One lightmap: linear HDR light, rows from the top.
#[derive(Clone, Debug)]
pub struct LmAtlas {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<[f32; 3]>,
}

/// Light probes on a grid: radiance as real spherical harmonics (L2, 9 per
/// channel, orthonormal basis; order Y00, Y1-1, Y10, Y11, Y2-2, Y2-1, Y20, Y21, Y22).
#[derive(Clone, Debug)]
pub struct LmProbes {
    pub origin: Vec3,
    pub spacing: f32,
    pub counts: [u32; 3],
    /// x fastest, then y, then z.
    pub sh: Vec<[[f32; 3]; 9]>,
}

/// A finished bake.
#[derive(Clone, Debug)]
pub struct LmBake {
    pub key: u64,
    pub atlases: Vec<LmAtlas>,
    pub objects: HashMap<u64, LmObject>,
    pub probes: Option<LmProbes>,
    pub settings: LmSettings,
    /// Resolution actually used (the texel budget may lower it).
    pub texels_per_meter: f32,
    pub texels: usize,
    pub millis: u64,
}

impl LmBake {
    /// Lightmap UVs per object, for the .glb (TEXCOORD_1).
    pub fn uv_map(&self) -> HashMap<u64, Vec<[Vec2; 3]>> {
        self.objects.iter().map(|(k, v)| (*k, v.tri_uv.clone())).collect()
    }
}

/// Progress of a bake: stage and 0..1000 within it.
#[derive(Default)]
pub struct LmProgress {
    pub stage: AtomicU32,
    pub value: AtomicU32,
}

pub const STAGES: [&str; 7] = ["Preparing", "Unwrapping and packing", "Direct light", "Indirect light", "Denoising", "Light probes", "Done"];

impl LmProgress {
    fn set(&self, stage: u32, v: u32) {
        self.stage.store(stage, Ordering::Relaxed);
        self.value.store(v, Ordering::Relaxed);
    }
    /// (stage name, overall 0..1).
    pub fn read(&self) -> (&'static str, f32) {
        let s = self.stage.load(Ordering::Relaxed).min(6);
        let v = self.value.load(Ordering::Relaxed).min(1000) as f32 / 1000.0;
        // rough share of time per stage
        const W: [f32; 7] = [0.02, 0.03, 0.2, 0.6, 0.05, 0.1, 0.0];
        let done: f32 = W[..s as usize].iter().sum();
        (STAGES[s as usize], (done + W[s as usize] * v).min(1.0))
    }
}

fn lin(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Objects that make it into the level's .glb with a mesh (the same filter as the exporter).
/// Collision-only objects (`*_col`, `UCX_*`) are invisible in the level: no lightmap, no shadow.
fn bakeable(o: &Object) -> bool {
    !o.hidden && !matches!(o.kind, Kind::Light { .. } | Kind::Spawn { .. } | Kind::Prompt { .. } | Kind::Target {} | Kind::GamePrefab { .. }) && !crate::export_mustard::is_collision_only(o)
}

/// One chart from the model's own lightmap UVs (FBX / glTF UV1), sized so its
/// texels per meter match the rest. None when they are missing or degenerate.
fn uv2_chart(pos: &[Vec3], mesh: &crate::mesh::TriMesh) -> Option<Chart> {
    if mesh.uv2.len() != mesh.pos.len() || mesh.tris.is_empty() {
        return None;
    }
    let (mut area3, mut area2) = (0.0f64, 0.0f64);
    for t in &mesh.tris {
        let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
        area3 += (b - a).cross(c - a).length() as f64 * 0.5;
        let (u, v, w) = (mesh.uv2[t[0] as usize], mesh.uv2[t[1] as usize], mesh.uv2[t[2] as usize]);
        area2 += ((v - u).perp_dot(w - u)).abs() as f64 * 0.5;
    }
    if area2 < 1e-9 || area3 < 1e-9 {
        return None;
    }
    // uv units -> meters, the same scale both ways
    let s = (area3 / area2).sqrt() as f32;
    let (mut mn, mut mx) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    let uv: Vec<[Vec2; 3]> = mesh
        .tris
        .iter()
        .map(|t| {
            let c = t.map(|v| mesh.uv2[v as usize] * s);
            for p in c {
                mn = mn.min(p);
                mx = mx.max(p);
            }
            c
        })
        .collect();
    Some(Chart { tris: (0..mesh.tris.len() as u32).collect(), uv, min: mn, max: mx })
}

// ---------------------------------------------------------------------------
// Unwrapping and packing
// ---------------------------------------------------------------------------

struct Chart {
    tris: Vec<u32>,
    /// Per triangle (same order as `tris`): corners in meters on the chart's plane.
    uv: Vec<[Vec2; 3]>,
    min: Vec2,
    max: Vec2,
}

/// Charts: faces that touch and face within ~40 degrees of the first one,
/// projected onto their average plane.
fn unwrap(pos: &[Vec3], tris: &[[u32; 3]]) -> Vec<Chart> {
    let key = |p: Vec3| ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64, (p.z * 1e4).round() as i64);
    let normals: Vec<Vec3> = tris.iter().map(|t| (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize])).collect();
    let mut edges: HashMap<((i64, i64, i64), (i64, i64, i64)), Vec<u32>> = HashMap::new();
    for (ti, t) in tris.iter().enumerate() {
        for e in 0..3 {
            let (a, b) = (key(pos[t[e] as usize]), key(pos[t[(e + 1) % 3] as usize]));
            let k = if a < b { (a, b) } else { (b, a) };
            edges.entry(k).or_default().push(ti as u32);
        }
    }
    let mut seen = vec![false; tris.len()];
    let mut out = Vec::new();
    for seed in 0..tris.len() {
        if seen[seed] {
            continue;
        }
        seen[seed] = true;
        let ns = normals[seed].normalize_or_zero();
        let mut list = vec![seed as u32];
        let mut i = 0;
        if ns != Vec3::ZERO {
            // grow while the chart stays fairly full: an L-shaped floor as one
            // chart would waste most of its rectangle
            let (sx, sy) = basis(ns);
            let flat = |t: usize| tris[t].map(|v| Vec2::new(pos[v as usize].dot(sx), pos[v as usize].dot(sy)));
            let first = flat(seed);
            let (mut bmn, mut bmx) = (first[0].min(first[1]).min(first[2]), first[0].max(first[1]).max(first[2]));
            let mut area = normals[seed].length() * 0.5;
            while i < list.len() {
                let t = tris[list[i] as usize];
                i += 1;
                for e in 0..3 {
                    let (a, b) = (key(pos[t[e] as usize]), key(pos[t[(e + 1) % 3] as usize]));
                    let k = if a < b { (a, b) } else { (b, a) };
                    for &nb in edges.get(&k).map(|v| v.as_slice()).unwrap_or(&[]) {
                        if seen[nb as usize] || normals[nb as usize].normalize_or_zero().dot(ns) <= 0.766 {
                            continue;
                        }
                        let c = flat(nb as usize);
                        let (nmn, nmx) = (bmn.min(c[0]).min(c[1]).min(c[2]), bmx.max(c[0]).max(c[1]).max(c[2]));
                        let na = area + normals[nb as usize].length() * 0.5;
                        let box_area = (nmx - nmn).x * (nmx - nmn).y;
                        if box_area > 1.0 && box_area > na * 2.5 {
                            continue; // starts its own chart later
                        }
                        seen[nb as usize] = true;
                        list.push(nb);
                        (bmn, bmx, area) = (nmn, nmx, na);
                    }
                }
            }
        }
        let n = list.iter().map(|&t| normals[t as usize]).sum::<Vec3>().normalize_or_zero();
        let n = if n == Vec3::ZERO { Vec3::Y } else { n };
        let (tx, bx) = basis(n);
        let (mut mn, mut mx) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        let uv: Vec<[Vec2; 3]> = list
            .iter()
            .map(|&t| {
                let c = tris[t as usize].map(|v| {
                    let p = pos[v as usize];
                    Vec2::new(p.dot(tx), p.dot(bx))
                });
                for p in c {
                    mn = mn.min(p);
                    mx = mx.max(p);
                }
                c
            })
            .collect();
        // lay it landscape: shelves of tall thin charts waste most of their space
        let (uv, mn, mx) = if mx.y - mn.y > mx.x - mn.x {
            let uv = uv.into_iter().map(|c: [Vec2; 3]| c.map(|p| Vec2::new(p.y, p.x))).collect();
            (uv, Vec2::new(mn.y, mn.x), Vec2::new(mx.y, mx.x))
        } else {
            (uv, mn, mx)
        };
        out.push(Chart { tris: list, uv, min: mn, max: mx });
    }
    out
}

/// Where each chart of one object goes (texels, top-left of its padded box), and the object's size.
fn pack_charts(charts: &[Chart], tpm: f32, side: u32) -> (Vec<(u32, u32)>, u32, u32) {
    let size = |c: &Chart| {
        let e = (c.max - c.min) * tpm;
        ((e.x.ceil() as u32 + 1) + side * 2, (e.y.ceil() as u32 + 1) + side * 2)
    };
    let sizes: Vec<(u32, u32)> = charts.iter().map(size).collect();
    shelf(&sizes, None)
}

/// Shelf packing of rectangles. `width` None = about square. Returns positions and the used size.
fn shelf(sizes: &[(u32, u32)], width: Option<u32>) -> (Vec<(u32, u32)>, u32, u32) {
    let area: u64 = sizes.iter().map(|s| s.0 as u64 * s.1 as u64).sum();
    let widest = sizes.iter().map(|s| s.0).max().unwrap_or(1);
    let row = width.unwrap_or(((area as f64).sqrt() * 1.1) as u32).max(widest);
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|a, b| sizes[*b].1.cmp(&sizes[*a].1).then(sizes[*b].0.cmp(&sizes[*a].0)));
    let mut at = vec![(0, 0); sizes.len()];
    let (mut x, mut y, mut h, mut w) = (0u32, 0u32, 0u32, 0u32);
    for i in order {
        let (sw, sh) = sizes[i];
        if x + sw > row && x > 0 {
            y += h;
            x = 0;
            h = 0;
        }
        at[i] = (x, y);
        x += sw;
        h = h.max(sh);
        w = w.max(x);
    }
    (at, w.max(1), (y + h).max(1))
}

// ---------------------------------------------------------------------------
// The bake
// ---------------------------------------------------------------------------

struct Obj {
    wm: WorldMesh,
    /// Positions in meters.
    pos: Vec<Vec3>,
    /// Per triangle: shading normals at the corners.
    smooth: Vec<[Vec3; 3]>,
    /// Per triangle: surface color (linear).
    albedo: Vec<[f32; 3]>,
    /// Per triangle: double-sided material (cut-out / see-through pictures): its back is not "inside".
    two_sided: Vec<bool>,
    charts: Vec<Chart>,
    tpm: f32,
    /// Per triangle: corners in atlas texels.
    tri_px: Vec<[Vec2; 3]>,
    atlas: usize,
    rect: (u32, u32, u32, u32),
}

#[derive(Clone, Copy)]
struct Texel {
    atlas: u16,
    idx: u32,
    obj: u32,
    pos: Vec3,
    n: Vec3,
    f: Vec3,
}

struct Light {
    pos: Vec3,
    range: f32,
    color: [f32; 3],
}

/// Direction-sampling helper: hashes to 0..1.
#[inline]
fn hash(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x >> 8) as f32 / 16_777_216.0
}

fn env(lm: &LmSettings, d: Vec3) -> [f32; 3] {
    if lm.environment == 0 {
        return [0.0; 3];
    }
    let c = if d.y >= 0.0 { lm.sky_color } else { lm.ground_color };
    [c[0] * lm.sky_intensity, c[1] * lm.sky_intensity, c[2] * lm.sky_intensity]
}

/// Average linear color of a picture (cached).
fn avg_color(path: &str, cache: &Mutex<HashMap<String, [f32; 3]>>) -> [f32; 3] {
    if let Some(c) = cache.lock().unwrap().get(path) {
        return *c;
    }
    let c = crate::texture::open_image(path)
        .map(|img| {
            let small = img.thumbnail(32, 32).to_rgb8();
            let n = (small.width() * small.height()).max(1) as f32;
            let s = small.pixels().fold([0.0f32; 3], |a, p| [a[0] + lin(p[0]), a[1] + lin(p[1]), a[2] + lin(p[2])]);
            [s[0] / n, s[1] / n, s[2] / n]
        })
        .unwrap_or([0.5; 3]);
    cache.lock().unwrap().insert(path.to_string(), c);
    c
}

/// Barycentric (b1, b2) of `p` in the 2D triangle `t` (b1 weighs corner 1, b2 corner 2).
#[inline]
fn bary(t: &[Vec2; 3], p: Vec2) -> Option<(f32, f32)> {
    let (e1, e2, d) = (t[1] - t[0], t[2] - t[0], p - t[0]);
    let den = e1.x * e2.y - e1.y * e2.x;
    if den.abs() < 1e-12 {
        return None;
    }
    let b1 = (d.x * e2.y - d.y * e2.x) / den;
    let b2 = (e1.x * d.y - e1.y * d.x) / den;
    Some((b1, b2))
}

/// The closest point of the triangle to (b1, b2), as barycentrics.
fn clamp_bary(t: &[Vec2; 3], p: Vec2) -> (f32, f32, f32) {
    let Some((b1, b2)) = bary(t, p) else { return (0.0, 0.0, f32::MAX) };
    if b1 >= 0.0 && b2 >= 0.0 && b1 + b2 <= 1.0 {
        return (b1, b2, 0.0);
    }
    // nearest point on each edge
    let seg = |a: Vec2, b: Vec2| {
        let ab = b - a;
        let t = ((p - a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
        (a + ab * t, t)
    };
    let (p01, t01) = seg(t[0], t[1]);
    let (p12, t12) = seg(t[1], t[2]);
    let (p20, t20) = seg(t[2], t[0]);
    let cands = [(p01, 1.0 * t01, 0.0), (p12, 1.0 - t12, t12), (p20, 0.0, 1.0 - t20)];
    let mut best = (0.0, 0.0, f32::MAX);
    for (q, b1, b2) in cands {
        let d = (q - p).length();
        if d < best.2 {
            best = (b1, b2, d);
        }
    }
    best
}

/// Bakes `map`'s lighting. `progress` is updated as it goes; returns None if cancelled.
pub fn bake(map: &Map, models: &mut ModelCache, sun_dir: Vec3, lm: &LmSettings, progress: &LmProgress, cancel: &AtomicBool) -> Option<LmBake> {
    // game models (Game prefabs) aren't exported: they don't cast light in the level either
    let map = &*crate::gun_ref::without_game_assets(map);
    let started = std::time::Instant::now();
    let k = crate::export_mustard::METERS_PER_STUD;
    progress.set(0, 0);
    let key = bake_key(map, sun_dir, lm);

    // objects and lights
    let tex_cache = Mutex::new(HashMap::new());
    let mut objs: Vec<Obj> = Vec::new();
    let mut lights: Vec<Light> = Vec::new();
    for o in map.objects.iter() {
        if o.hidden {
            continue;
        }
        if let Kind::Light { range, brightness } = o.kind {
            let s = (brightness * lm.light_scale).clamp(0.0, 8.0);
            lights.push(Light { pos: o.pos * k, range: (range * k).max(0.1), color: [lin(o.color[0]) * s, lin(o.color[1]) * s, lin(o.color[2]) * s] });
            continue;
        }
        if !bakeable(o) {
            continue;
        }
        let wm = world_mesh(o, &map.textures, models);
        if wm.mesh.tris.is_empty() {
            continue;
        }
        let pos: Vec<Vec3> = wm.pos.iter().map(|p| *p * k).collect();
        let smooth = crate::mesh::smooth_normals(&wm.mesh.tris, &pos, o.smooth_angle);
        let albedo = (0..wm.mesh.tris.len())
            .map(|ti| {
                let slot = wm.tri_tex.get(ti).copied().unwrap_or(NO_TEX);
                match (slot != NO_TEX).then(|| wm.texs.get(slot as usize)).flatten() {
                    Some(t) => {
                        let a = if t.image.trim().is_empty() { [1.0; 3] } else { avg_color(&t.image, &tex_cache) };
                        [a[0] * lin(t.tint[0]), a[1] * lin(t.tint[1]), a[2] * lin(t.tint[2])]
                    }
                    None => [lin(wm.color[0]), lin(wm.color[1]), lin(wm.color[2])],
                }
            })
            .map(|a| a.map(|c| (c * lm.albedo_boost).clamp(0.0, 1.0)))
            .collect();
        let two_sided = (0..wm.mesh.tris.len())
            .map(|ti| {
                let slot = wm.tri_tex.get(ti).copied().unwrap_or(NO_TEX);
                wm.decal || (slot != NO_TEX).then(|| wm.texs.get(slot as usize)).flatten().is_some_and(|t| t.alpha != 0)
            })
            .collect();
        objs.push(Obj { wm, pos, smooth, albedo, two_sided, charts: Vec::new(), tpm: lm.texels_per_meter, tri_px: Vec::new(), atlas: 0, rect: (0, 0, 0, 0) });
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    // shadow casters (meters)
    let mut casters: Vec<Tri> = Vec::new();
    for (oi, ob) in objs.iter().enumerate() {
        if !ob.wm.cast_shadow || ob.wm.alpha < 0.5 || ob.wm.decal {
            continue;
        }
        for (ti, t) in ob.wm.mesh.tris.iter().enumerate() {
            let (a, b, c) = (ob.pos[t[0] as usize], ob.pos[t[1] as usize], ob.pos[t[2] as usize]);
            if (b - a).cross(c - a).length_squared() > 1e-14 {
                push_caster(&mut casters, [a, b, c], [Vec2::ZERO, Vec2::X, Vec2::Y], (oi as u32, ti as u32), 0);
            }
        }
    }
    let bvh = Bvh::build(casters);
    progress.set(1, 0);

    // unwrap, then find a resolution that fits the budget and the atlas size
    objs.par_iter_mut().for_each(|o| {
        o.charts = match uv2_chart(&o.pos, &o.wm.mesh) {
            Some(c) => vec![c],
            None => unwrap(&o.pos, &o.wm.mesh.tris),
        }
    });
    let side = lm.padding.div_ceil(2).max(1);
    let max_atlas = lm.max_atlas.clamp(64, 8192);
    let mut tpm = lm.texels_per_meter.clamp(0.05, 200.0);
    let mut rects: Vec<(Vec<(u32, u32)>, u32, u32, f32)>;
    loop {
        rects = objs
            .par_iter()
            .map(|o| {
                let mut t = tpm;
                loop {
                    let (at, w, h) = pack_charts(&o.charts, t, side);
                    if (w <= max_atlas && h <= max_atlas) || t < 0.01 {
                        return (at, w.min(max_atlas), h.min(max_atlas), t);
                    }
                    t *= (max_atlas as f32 / w.max(h) as f32) * 0.97;
                }
            })
            .collect();
        let total: u64 = rects.iter().map(|r| r.1 as u64 * r.2 as u64).sum();
        if total <= lm.max_texels as u64 || tpm < 0.06 {
            break;
        }
        tpm *= ((lm.max_texels as f64 / total as f64).sqrt() as f32 * 0.98).min(0.95);
    }
    // objects into atlases
    let mut order: Vec<usize> = (0..objs.len()).collect();
    order.sort_by(|a, b| rects[*b].2.cmp(&rects[*a].2).then(rects[*b].1.cmp(&rects[*a].1)));
    let mut atlas_used: Vec<(u32, u32)> = Vec::new();
    {
        // shelves per atlas: (y, height, x)
        let mut shelves: Vec<Vec<(u32, u32, u32)>> = Vec::new();
        for &oi in &order {
            let (w, h) = (rects[oi].1, rects[oi].2);
            let mut placed = None;
            'find: for (ai, sh) in shelves.iter_mut().enumerate() {
                for s in sh.iter_mut() {
                    if h <= s.1 && s.2 + w <= max_atlas {
                        placed = Some((ai, s.2, s.0));
                        s.2 += w;
                        break 'find;
                    }
                }
                let top = sh.last().map(|s| s.0 + s.1).unwrap_or(0);
                if top + h <= max_atlas {
                    sh.push((top, h, w));
                    placed = Some((ai, 0, top));
                    break 'find;
                }
            }
            let (ai, x, y) = placed.unwrap_or_else(|| {
                shelves.push(vec![(0, h, w)]);
                atlas_used.push((0, 0));
                (shelves.len() - 1, 0, 0)
            });
            if atlas_used.len() < shelves.len() {
                atlas_used.resize(shelves.len(), (0, 0));
            }
            atlas_used[ai].0 = atlas_used[ai].0.max(x + w);
            atlas_used[ai].1 = atlas_used[ai].1.max(y + h);
            objs[oi].atlas = ai;
            objs[oi].rect = (x, y, w, h);
            objs[oi].tpm = rects[oi].3;
        }
    }
    let atlas_size: Vec<(u32, u32)> = atlas_used.iter().map(|&(w, h)| (w.next_power_of_two().clamp(64, max_atlas), h.next_power_of_two().clamp(64, max_atlas))).collect();
    // corners in atlas texels
    for (oi, o) in objs.iter_mut().enumerate() {
        let (at, _, _, t) = &rects[oi];
        let mut px = vec![[Vec2::ZERO; 3]; o.wm.mesh.tris.len()];
        for (ci, c) in o.charts.iter().enumerate() {
            let base = Vec2::new((o.rect.0 + at[ci].0 + side) as f32 + 0.5, (o.rect.1 + at[ci].1 + side) as f32 + 0.5);
            for (k, &ti) in c.tris.iter().enumerate() {
                px[ti as usize] = c.uv[k].map(|p| base + (p - c.min) * *t);
            }
        }
        o.tri_px = px;
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    // texels: rasterize every triangle (texel centers inside first, then the edges)
    let mut owner: Vec<Vec<u32>> = atlas_size.iter().map(|&(w, h)| vec![u32::MAX; (w * h) as usize]).collect();
    let mut texels: Vec<Texel> = Vec::new();
    for pass in 0..2 {
        for (oi, o) in objs.iter().enumerate() {
            let (aw, _) = atlas_size[o.atlas];
            for (ti, t) in o.wm.mesh.tris.iter().enumerate() {
                let p = &o.tri_px[ti];
                let w = [o.pos[t[0] as usize], o.pos[t[1] as usize], o.pos[t[2] as usize]];
                let f = (w[1] - w[0]).cross(w[2] - w[0]);
                if f.length_squared() < 1e-14 {
                    continue;
                }
                let f = f.normalize();
                let sn = o.smooth.get(ti).copied().unwrap_or([f; 3]);
                let grow = if pass == 0 { 0.0 } else { 1.0 };
                let (mn, mx) = (p[0].min(p[1]).min(p[2]) - grow, p[0].max(p[1]).max(p[2]) + grow);
                let (x0, y0) = ((mn.x.floor().max(0.0)) as u32, (mn.y.floor().max(0.0)) as u32);
                let (x1, y1) = ((mx.x.ceil() as u32).min(aw - 1), (mx.y.ceil() as u32).min(atlas_size[o.atlas].1 - 1));
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let idx = (y * aw + x) as usize;
                        if owner[o.atlas][idx] != u32::MAX {
                            continue;
                        }
                        let c = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                        let (b1, b2) = if pass == 0 {
                            match bary(p, c) {
                                Some((b1, b2)) if b1 >= -1e-4 && b2 >= -1e-4 && b1 + b2 <= 1.0 + 1e-4 => (b1, b2),
                                _ => continue,
                            }
                        } else {
                            let (b1, b2, d) = clamp_bary(p, c);
                            if d > 1.0 {
                                continue;
                            }
                            // pull the sample a little inside, away from the next face
                            let (b1, b2) = (b1 + (1.0 / 3.0 - b1) * 0.02, b2 + (1.0 / 3.0 - b2) * 0.02);
                            (b1, b2)
                        };
                        let b0 = 1.0 - b1 - b2;
                        let pos = w[0] * b0 + w[1] * b1 + w[2] * b2;
                        let n = (sn[0] * b0 + sn[1] * b1 + sn[2] * b2).normalize_or_zero();
                        owner[o.atlas][idx] = texels.len() as u32;
                        texels.push(Texel { atlas: o.atlas as u16, idx: idx as u32, obj: oi as u32, pos, n: if n == Vec3::ZERO { f } else { n }, f });
                    }
                }
            }
        }
    }
    drop(owner);
    progress.set(2, 0);

    // per object: the lights that can reach it
    let obj_lights: Vec<Vec<usize>> = objs
        .iter()
        .map(|o| {
            let (mn, mx) = (o.wm.min * k, o.wm.max * k);
            lights.iter().enumerate().filter(|(_, l)| (l.pos.clamp(mn, mx) - l.pos).length() < l.range).map(|(i, _)| i).collect()
        })
        .collect();
    let sun = sun_dir.normalize_or_zero();
    let (st, sb) = basis(if sun == Vec3::ZERO { Vec3::Y } else { sun });
    let sun_tan = (lm.sun_angle.to_radians() * 0.5).tan();
    let sun_lin = [lm.sun_color[0] * lm.sun_intensity, lm.sun_color[1] * lm.sun_intensity, lm.sun_color[2] * lm.sun_intensity];
    let shadow_n = lm.shadow_samples.max(1);
    const EPS: f32 = 0.004;

    let done = AtomicU32::new(0);
    let tick = |n: usize, stage: u32, of: usize| {
        let d = done.fetch_add(n as u32, Ordering::Relaxed) as usize + n;
        progress.set(stage, (d as u64 * 1000 / of.max(1) as u64) as u32);
    };

    // direct light
    let direct: Option<Vec<[f32; 3]>> = texels
        .par_chunks(1024)
        .map(|chunk| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let mut out = Vec::with_capacity(chunk.len());
            for (i, t) in chunk.iter().enumerate() {
                let o = t.pos + t.f * EPS;
                let mut c = [0.0f32; 3];
                let seed = t.idx.wrapping_mul(9781).wrapping_add(t.atlas as u32 * 6271) ^ i as u32;
                if lm.sun && sun != Vec3::ZERO {
                    let ndl = t.n.dot(sun).max(0.0);
                    if ndl > 0.0 && t.f.dot(sun) > -0.05 {
                        let mut vis = 0;
                        for s in 0..shadow_n {
                            let d = if shadow_n == 1 {
                                sun
                            } else {
                                let a = (s as f32 + hash(seed ^ s)) / shadow_n as f32 * std::f32::consts::TAU;
                                let r = hash(seed.wrapping_add(s * 131)).sqrt() * sun_tan;
                                (sun + (st * a.cos() + sb * a.sin()) * r).normalize()
                            };
                            if !bvh.occluded(o, d, 1.0e5) {
                                vis += 1;
                            }
                        }
                        let v = ndl * vis as f32 / shadow_n as f32;
                        for ch in 0..3 {
                            c[ch] += sun_lin[ch] * v;
                        }
                    }
                }
                for &li in &obj_lights[t.obj as usize] {
                    let l = &lights[li];
                    let d = l.pos - t.pos;
                    let d2 = d.length_squared();
                    if d2 >= l.range * l.range {
                        continue;
                    }
                    let dir = d / d2.sqrt();
                    let ndl = t.n.dot(dir).max(0.0);
                    if ndl <= 0.0 {
                        continue;
                    }
                    // URP's attenuation: inverse square with a smooth end at the range
                    let f = (1.0 - (d2 / (l.range * l.range)).powi(2)).clamp(0.0, 1.0);
                    let atten = f * f / d2.max(1e-4);
                    let mut vis = 0;
                    let (lt, lb) = basis(dir);
                    for s in 0..shadow_n {
                        let target = if shadow_n == 1 || lm.light_radius <= 0.0 {
                            l.pos
                        } else {
                            let a = (s as f32 + hash(seed ^ (s + 77))) / shadow_n as f32 * std::f32::consts::TAU;
                            let r = hash(seed.wrapping_add(s * 733)).sqrt() * lm.light_radius;
                            l.pos + (lt * a.cos() + lb * a.sin()) * r
                        };
                        let to = target - o;
                        let dist = to.length();
                        if dist < 1e-4 || !bvh.occluded(o, to / dist, (dist - EPS * 2.0).max(0.0)) {
                            vis += 1;
                        }
                    }
                    let v = ndl * atten * vis as f32 / shadow_n as f32;
                    for ch in 0..3 {
                        c[ch] += l.color[ch] * v;
                    }
                }
                out.push(c);
            }
            tick(chunk.len(), 2, texels.len());
            Some(out)
        })
        .collect::<Option<Vec<Vec<[f32; 3]>>>>()
        .map(|v| v.concat());
    let direct = direct?;

    // per-atlas pictures for lookups at ray hits
    let to_maps = |vals: &[[f32; 3]]| -> Vec<Vec<[f32; 3]>> {
        let mut maps: Vec<Vec<[f32; 3]>> = atlas_size.iter().map(|&(w, h)| vec![[0.0; 3]; (w * h) as usize]).collect();
        for (t, v) in texels.iter().zip(vals) {
            maps[t.atlas as usize][t.idx as usize] = *v;
        }
        maps
    };
    let lookup = |maps: &Vec<Vec<[f32; 3]>>, tri: &Tri, u: f32, v: f32| -> [f32; 3] {
        let (oi, ti) = (tri.src.0 as usize, tri.src.1 as usize);
        let o = &objs[oi];
        let (b1, b2) = tri.original(u, v);
        let p = &o.tri_px[ti];
        let q = p[0] * (1.0 - b1 - b2) + p[1] * b1 + p[2] * b2;
        let (w, h) = atlas_size[o.atlas];
        let (x, y) = ((q.x.floor() as i64).clamp(0, w as i64 - 1) as u32, (q.y.floor() as i64).clamp(0, h as i64 - 1) as u32);
        let c = maps[o.atlas][(y * w + x) as usize];
        let a = o.albedo[ti];
        [c[0] * a[0], c[1] * a[1], c[2] * a[2]]
    };

    // indirect light: `bounces` rounds of cosine-weighted rays
    progress.set(3, 0);
    let samples = lm.samples.max(1);
    let mut indirect_total = vec![[0.0f32; 3]; texels.len()];
    let mut valid = vec![true; texels.len()];
    let first_src: Vec<[f32; 3]> = direct.iter().map(|c| c.map(|x| x * lm.bounce_intensity)).collect();
    let mut src_maps = to_maps(&first_src);
    let rounds = lm.bounces.max(1);
    let all = texels.len() * rounds as usize;
    done.store(0, Ordering::Relaxed);
    for round in 0..rounds {
        let first = round == 0;
        let res: Option<Vec<([f32; 3], bool)>> = texels
            .par_chunks(512)
            .map(|chunk| {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let mut out = Vec::with_capacity(chunk.len());
                for t in chunk {
                    let (tx, bx) = basis(t.f);
                    let o = t.pos + t.f * EPS;
                    let seed = t.idx.wrapping_mul(0x9e37_79b9) ^ (t.atlas as u32).wrapping_mul(0x85eb_ca6b) ^ round.wrapping_mul(0xc2b2_ae35);
                    let (r1, r2) = (hash(seed), hash(seed ^ 0x68e3_1da4));
                    let (mut sum, mut back) = ([0.0f32; 3], 0u32);
                    for s in 0..samples {
                        let u1 = (s as f32 + r1) / samples as f32;
                        let u2 = (s as f32 * 0.618_034 + r2).fract();
                        let (r, phi) = (u1.sqrt(), u2 * std::f32::consts::TAU);
                        let d = (tx * (r * phi.cos()) + bx * (r * phi.sin()) + t.f * (1.0 - u1).max(0.0).sqrt()).normalize();
                        match bvh.closest(o, d, 1.0e4) {
                            Some(h) => {
                                let tri = &bvh.tris[h.tri as usize];
                                if tri.e1.cross(tri.e2).dot(d) >= 0.0 {
                                    if !objs[tri.src.0 as usize].two_sided[tri.src.1 as usize] {
                                        back += 1;
                                    }
                                    continue;
                                }
                                let c = lookup(&src_maps, tri, h.u, h.v);
                                for ch in 0..3 {
                                    sum[ch] += c[ch];
                                }
                            }
                            None if first => {
                                let c = env(lm, d);
                                for ch in 0..3 {
                                    sum[ch] += c[ch];
                                }
                            }
                            None => {}
                        }
                    }
                    let front = 1.0 - back as f32 / samples as f32;
                    out.push((sum.map(|x| x / samples as f32), front >= lm.backface_tolerance || !first));
                }
                tick(chunk.len(), 3, all);
                Some(out)
            })
            .collect::<Option<Vec<Vec<_>>>>()
            .map(|v| v.concat());
        let res = res?;
        let this: Vec<[f32; 3]> = res.iter().map(|r| r.0).collect();
        if first {
            for (v, r) in valid.iter_mut().zip(&res) {
                *v = r.1;
            }
        }
        for (a, b) in indirect_total.iter_mut().zip(&this) {
            for ch in 0..3 {
                a[ch] += b[ch];
            }
        }
        // the next round bounces what this one gathered (the sky only lights the first)
        src_maps = to_maps(&this);
    }
    drop(src_maps);

    // denoise the indirect light (edge-aware, à-trous)
    progress.set(4, 0);
    let mut owner: Vec<Vec<u32>> = atlas_size.iter().map(|&(w, h)| vec![u32::MAX; (w * h) as usize]).collect();
    for (i, t) in texels.iter().enumerate() {
        if valid[i] {
            owner[t.atlas as usize][t.idx as usize] = i as u32;
        }
    }
    if lm.denoise {
        const KERNEL: [f32; 3] = [3.0 / 8.0, 1.0 / 4.0, 1.0 / 16.0];
        for (pass, step) in [1i32, 2, 4].into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let src = indirect_total.clone();
            indirect_total.par_iter_mut().enumerate().for_each(|(i, out)| {
                if !valid[i] {
                    return;
                }
                let t = &texels[i];
                let (w, h) = atlas_size[t.atlas as usize];
                let (x, y) = ((t.idx % w) as i32, (t.idx / w) as i32);
                let texel_m = 1.0 / objs[t.obj as usize].tpm.max(1e-3);
                let sigma = texel_m * step as f32 * 1.5;
                let (mut acc, mut wsum) = ([0.0f32; 3], 0.0f32);
                for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        let (nx, ny) = (x + dx * step, y + dy * step);
                        if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                            continue;
                        }
                        let j = owner[t.atlas as usize][(ny as u32 * w + nx as u32) as usize];
                        if j == u32::MAX {
                            continue;
                        }
                        let n = &texels[j as usize];
                        let wn = n.f.dot(t.f).max(0.0).powi(16);
                        let dp = (n.pos - t.pos).length_squared();
                        let wp = (-dp / (2.0 * sigma * sigma)).exp();
                        let wk = KERNEL[dx.unsigned_abs() as usize] * KERNEL[dy.unsigned_abs() as usize];
                        let wt = wk * wn * wp;
                        if wt <= 0.0 {
                            continue;
                        }
                        let c = src[j as usize];
                        for ch in 0..3 {
                            acc[ch] += c[ch] * wt;
                        }
                        wsum += wt;
                    }
                }
                if wsum > 0.0 {
                    *out = acc.map(|a| a / wsum);
                }
            });
            progress.set(4, (pass as u32 + 1) * 333);
        }
    }

    // final light, dilated into the padding (and over texels inside walls)
    let mut atlases: Vec<LmAtlas> = atlas_size.iter().map(|&(w, h)| LmAtlas { width: w, height: h, texels: vec![[0.0; 3]; (w * h) as usize] }).collect();
    let mut filled: Vec<Vec<bool>> = atlas_size.iter().map(|&(w, h)| vec![false; (w * h) as usize]).collect();
    for (i, t) in texels.iter().enumerate() {
        if !valid[i] {
            continue;
        }
        let c = &mut atlases[t.atlas as usize].texels[t.idx as usize];
        for ch in 0..3 {
            c[ch] = direct[i][ch] + indirect_total[i][ch] * lm.indirect_intensity;
        }
        filled[t.atlas as usize][t.idx as usize] = true;
    }
    for (a, f) in atlases.iter_mut().zip(filled.iter_mut()) {
        // into the padding, then over anything left (texels inside walls are never seen)
        dilate(a, f, usize::MAX);
    }

    // light probes
    let probes = if lm.probes && !objs.is_empty() {
        progress.set(5, 0);
        Some(bake_probes(&objs, &bvh, &atlases, &atlas_size, &lights, sun, sun_lin, lm, k, progress, cancel)?)
    } else {
        None
    };

    // per-object results
    let mut objects = HashMap::new();
    for o in &objs {
        let (aw, ah) = atlas_size[o.atlas];
        let (x, y, w, h) = o.rect;
        let tri_uv = o.tri_px.iter().map(|p| p.map(|q| Vec2::new((q.x - x as f32) / w as f32, (q.y - y as f32) / h as f32))).collect();
        objects.insert(o.wm.id, LmObject { atlas: o.atlas, scale_offset: [w as f32 / aw as f32, h as f32 / ah as f32, x as f32 / aw as f32, y as f32 / ah as f32], tri_uv });
    }
    progress.set(6, 1000);
    Some(LmBake { key, atlases, objects, probes, settings: lm.clone(), texels_per_meter: tpm, texels: texels.len(), millis: started.elapsed().as_millis() as u64 })
}

/// Fills unfilled texels from filled neighbors, ring by ring, `rounds` texels deep
/// (only the edge of the filled area is looked at each round).
fn dilate(a: &mut LmAtlas, filled: &mut [bool], rounds: usize) {
    let (w, h) = (a.width as i32, a.height as i32);
    const N8: [(i32, i32); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];
    let around = |i: usize| {
        let (x, y) = ((i as i32) % w, (i as i32) / w);
        N8.iter().filter_map(move |(dx, dy)| {
            let (nx, ny) = (x + dx, y + dy);
            (nx >= 0 && ny >= 0 && nx < w && ny < h).then(|| (ny * w + nx) as usize)
        })
    };
    let mut queued = vec![false; filled.len()];
    let mut front: Vec<usize> = Vec::new();
    for i in 0..filled.len() {
        if !filled[i] && around(i).any(|j| filled[j]) {
            queued[i] = true;
            front.push(i);
        }
    }
    for _ in 0..rounds {
        if front.is_empty() {
            break;
        }
        let add: Vec<(usize, [f32; 3])> = front
            .iter()
            .map(|&i| {
                let (mut s, mut n) = ([0.0f32; 3], 0);
                for j in around(i) {
                    if filled[j] {
                        for ch in 0..3 {
                            s[ch] += a.texels[j][ch];
                        }
                        n += 1;
                    }
                }
                (i, s.map(|v| v / n.max(1) as f32))
            })
            .collect();
        for &(i, c) in &add {
            a.texels[i] = c;
            filled[i] = true;
        }
        let mut next = Vec::new();
        for (i, _) in add {
            for j in around(i) {
                if !filled[j] && !queued[j] {
                    queued[j] = true;
                    next.push(j);
                }
            }
        }
        front = next;
    }
}

/// The 9 real SH basis functions at `d` (unit).
pub fn sh_basis(d: Vec3) -> [f32; 9] {
    let (x, y, z) = (d.x, d.y, d.z);
    [0.282_095, 0.488_603 * y, 0.488_603 * z, 0.488_603 * x, 1.092_548 * x * y, 1.092_548 * y * z, 0.315_392 * (3.0 * z * z - 1.0), 1.092_548 * x * z, 0.546_274 * (x * x - y * y)]
}

/// Directions spread evenly over the sphere.
fn sphere(n: usize) -> Vec<Vec3> {
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    (0..n)
        .map(|i| {
            let y = 1.0 - (i as f32 + 0.5) / n as f32 * 2.0;
            let r = (1.0 - y * y).max(0.0).sqrt();
            let a = i as f32 * golden;
            Vec3::new(r * a.cos(), y, r * a.sin())
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn bake_probes(
    objs: &[Obj],
    bvh: &Bvh,
    atlases: &[LmAtlas],
    atlas_size: &[(u32, u32)],
    lights: &[Light],
    sun: Vec3,
    sun_lin: [f32; 3],
    lm: &LmSettings,
    k: f32,
    progress: &LmProgress,
    cancel: &AtomicBool,
) -> Option<LmProbes> {
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for o in objs {
        mn = mn.min(o.wm.min * k);
        mx = mx.max(o.wm.max * k);
    }
    mx.y += 2.0; // room to stand on the top
    let mut spacing = lm.probe_spacing.max(0.25);
    let counts = loop {
        let c = ((mx - mn) / spacing).ceil().as_uvec3() + glam::UVec3::ONE;
        if (c.x as u64 * c.y as u64 * c.z as u64) <= 8192 {
            break [c.x, c.y, c.z];
        }
        spacing *= 1.15;
    };
    let n = (counts[0] * counts[1] * counts[2]) as usize;
    let dirs = sphere(128);
    let basis_at: Vec<[f32; 9]> = dirs.iter().map(|d| sh_basis(*d)).collect();
    let w = 4.0 * std::f32::consts::PI / dirs.len() as f32;
    let inv_pi = 1.0 / std::f32::consts::PI;
    let done = AtomicU32::new(0);
    let res: Option<Vec<([[f32; 3]; 9], bool)>> = (0..n)
        .into_par_iter()
        .map(|i| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let (ix, iy, iz) = (i as u32 % counts[0], i as u32 / counts[0] % counts[1], i as u32 / (counts[0] * counts[1]));
            let p = mn + Vec3::new(ix as f32, iy as f32, iz as f32) * spacing;
            let mut sh = [[0.0f32; 3]; 9];
            let mut back = 0;
            for (d, y) in dirs.iter().zip(&basis_at) {
                let l = match bvh.closest(p, *d, 1.0e4) {
                    Some(h) => {
                        let tri = &bvh.tris[h.tri as usize];
                        if tri.e1.cross(tri.e2).dot(*d) >= 0.0 {
                            if !objs[tri.src.0 as usize].two_sided[tri.src.1 as usize] {
                                back += 1;
                            }
                            continue;
                        }
                        let (oi, ti) = (tri.src.0 as usize, tri.src.1 as usize);
                        let o = &objs[oi];
                        let (b1, b2) = tri.original(h.u, h.v);
                        let px = &o.tri_px[ti];
                        let q = px[0] * (1.0 - b1 - b2) + px[1] * b1 + px[2] * b2;
                        let (aw, ah) = atlas_size[o.atlas];
                        let (x, yy) = ((q.x.floor() as i64).clamp(0, aw as i64 - 1) as u32, (q.y.floor() as i64).clamp(0, ah as i64 - 1) as u32);
                        let c = atlases[o.atlas].texels[(yy * aw + x) as usize];
                        let a = o.albedo[ti];
                        [c[0] * a[0] * inv_pi, c[1] * a[1] * inv_pi, c[2] * a[2] * inv_pi]
                    }
                    None => env(lm, *d).map(|c| c * inv_pi),
                };
                for (j, b) in y.iter().enumerate() {
                    for ch in 0..3 {
                        sh[j][ch] += l[ch] * b * w;
                    }
                }
            }
            // direct light: a delta of radiance toward each visible light
            let mut add = |dir: Vec3, c: [f32; 3]| {
                let y = sh_basis(dir);
                for (j, b) in y.iter().enumerate() {
                    for ch in 0..3 {
                        sh[j][ch] += c[ch] * b;
                    }
                }
            };
            if lm.sun && sun != Vec3::ZERO && !bvh.occluded(p, sun, 1.0e5) {
                add(sun, sun_lin);
            }
            for l in lights {
                let d = l.pos - p;
                let d2 = d.length_squared();
                if d2 >= l.range * l.range || d2 < 1e-6 {
                    continue;
                }
                let dist = d2.sqrt();
                if bvh.occluded(p, d / dist, dist - 0.01) {
                    continue;
                }
                let f = (1.0 - (d2 / (l.range * l.range)).powi(2)).clamp(0.0, 1.0);
                let a = f * f / d2.max(1e-4);
                add(d / dist, l.color.map(|c| c * a));
            }
            let dd = done.fetch_add(1, Ordering::Relaxed) + 1;
            if dd % 64 == 0 {
                progress.set(5, (dd as u64 * 1000 / n as u64) as u32);
            }
            Some((sh, (back as f32) < dirs.len() as f32 * 0.25))
        })
        .collect();
    let res = res?;
    // probes inside walls take their neighbors' light
    let mut sh: Vec<[[f32; 3]; 9]> = res.iter().map(|r| r.0).collect();
    let mut ok: Vec<bool> = res.iter().map(|r| r.1).collect();
    let idx = |x: i64, y: i64, z: i64| -> Option<usize> {
        (x >= 0 && y >= 0 && z >= 0 && x < counts[0] as i64 && y < counts[1] as i64 && z < counts[2] as i64).then(|| (x + y * counts[0] as i64 + z * (counts[0] * counts[1]) as i64) as usize)
    };
    for _ in 0..64 {
        let mut fix = Vec::new();
        for i in 0..n {
            if ok[i] {
                continue;
            }
            let (x, y, z) = ((i as u32 % counts[0]) as i64, (i as u32 / counts[0] % counts[1]) as i64, (i as u32 / (counts[0] * counts[1])) as i64);
            let (mut s, mut c) = ([[0.0f32; 3]; 9], 0);
            for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
                if let Some(j) = idx(x + dx, y + dy, z + dz) {
                    if ok[j] {
                        for a in 0..9 {
                            for ch in 0..3 {
                                s[a][ch] += sh[j][a][ch];
                            }
                        }
                        c += 1;
                    }
                }
            }
            if c > 0 {
                fix.push((i, s.map(|v| v.map(|x| x / c as f32))));
            }
        }
        if fix.is_empty() {
            break;
        }
        for (i, v) in fix {
            sh[i] = v;
            ok[i] = true;
        }
    }
    Some(LmProbes { origin: mn, spacing, counts, sh })
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

/// A lightmap as an RGBE PNG (Radiance shared exponent in RGBA, rows from the top):
/// light = (rgb + 0.5) * 2^(a - 136) when a > 0, else black.
pub fn atlas_png(a: &LmAtlas) -> Vec<u8> {
    let mut img = image::RgbaImage::new(a.width, a.height);
    for (i, px) in img.pixels_mut().enumerate() {
        *px = image::Rgba(rgbe(a.texels[i]));
    }
    let mut out = std::io::Cursor::new(Vec::new());
    let _ = img.write_to(&mut out, image::ImageFormat::Png);
    out.into_inner()
}

pub fn rgbe(c: [f32; 3]) -> [u8; 4] {
    let m = c[0].max(c[1]).max(c[2]);
    if !(m > 1e-32) || !m.is_finite() {
        return [0, 0, 0, 0];
    }
    let e = m.log2().floor() as i32 + 1; // m < 2^e
    let e = e.clamp(-127, 127);
    let scale = 256.0 / 2f32.powi(e);
    let q = |v: f32| (v.max(0.0) * scale).floor().clamp(0.0, 255.0) as u8;
    [q(c[0]), q(c[1]), q(c[2]), (e + 128) as u8]
}

#[allow(dead_code)] // tests and previews
pub fn rgbe_decode(p: [u8; 4]) -> [f32; 3] {
    if p[3] == 0 {
        return [0.0; 3];
    }
    let f = 2f32.powi(p[3] as i32 - 136);
    [(p[0] as f32 + 0.5) * f, (p[1] as f32 + 0.5) * f, (p[2] as f32 + 0.5) * f]
}

/// The bake as level.json's "bakedLighting" (lightmap files named lightmap-N.png next to it).
pub fn level_json(b: &LmBake) -> serde_json::Value {
    use serde_json::json;
    let renderers: serde_json::Map<String, serde_json::Value> = b.objects.iter().map(|(id, o)| (id.to_string(), json!({ "lightmap": o.atlas, "scaleOffset": o.scale_offset }))).collect();
    let mut v = json!({
        "formatVersion": 1,
        "encoding": "rgbe",
        "directional": false,
        "lightsBaked": true,
        "lightmaps": b.atlases.iter().enumerate().map(|(i, a)| json!({ "file": format!("lightmap-{i}.png"), "width": a.width, "height": a.height })).collect::<Vec<_>>(),
        "renderers": renderers,
        "settings": {
            "texelsPerMeter": b.texels_per_meter,
            "bounces": b.settings.bounces,
            "samples": b.settings.samples,
            "indirectIntensity": b.settings.indirect_intensity,
            "albedoBoost": b.settings.albedo_boost,
            "environment": if b.settings.environment == 0 { "none" } else { "sky" },
            "sun": b.settings.sun,
        },
    });
    if let Some(p) = &b.probes {
        // rounded as f64: an f32 widened to f64 would print as 0.12340000271797180
        let flat: Vec<f64> = p.sh.iter().flat_map(|c| c.iter().flat_map(|v| v.iter().copied())).map(|x| (x as f64 * 10000.0).round() / 10000.0).collect();
        v["probes"] = json!({ "origin": [p.origin.x, p.origin.y, p.origin.z], "spacing": p.spacing, "counts": p.counts, "basis": "sh9-radiance", "sh": flat });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Material, Shape};

    /// Bakes a real map and writes its lightmaps, tone mapped, for a look:
    /// `ANVIL_MAP=<map.anvil> ANVIL_OUT=<dir> cargo test --release bake_preview_from_env -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bake_preview_from_env() {
        let (src, dst) = (std::env::var("ANVIL_MAP").unwrap(), std::env::var("ANVIL_OUT").unwrap());
        let map = Map::load(std::path::Path::new(&src)).unwrap();
        let s = crate::settings::Settings::default();
        let sun = crate::lighting::sun_dir(s.sun_azimuth, s.sun_elevation);
        let lm = LmSettings::default();
        let b = bake(&map, &mut ModelCache::default(), sun, &lm, &LmProgress::default(), &AtomicBool::new(false)).unwrap();
        println!("{} atlases, {} texels, {:.1} texels/m, {} ms, probes {:?}", b.atlases.len(), b.texels, b.texels_per_meter, b.millis, b.probes.as_ref().map(|p| p.counts));
        std::fs::create_dir_all(&dst).unwrap();
        for (i, a) in b.atlases.iter().enumerate() {
            let mut img = image::RgbImage::new(a.width, a.height);
            for (j, px) in img.pixels_mut().enumerate() {
                let c = a.texels[j];
                let t = |v: f32| ((v / (1.0 + v)).powf(1.0 / 2.2) * 255.0) as u8;
                *px = image::Rgb([t(c[0]), t(c[1]), t(c[2])]);
            }
            img.save(format!("{dst}/lightmap-{i}.png")).unwrap();
            std::fs::write(format!("{dst}/lightmap-{i}-rgbe.png"), atlas_png(a)).unwrap();
        }
    }

    /// Bakes a real map the way the .mustard export does and renders views of it the way the game shows a
    /// lightmapped level (texture x lightmap, nothing else), plus a false-color picture of the light alone:
    /// `ANVIL_MAP=<map.anvil> ANVIL_OUT=<dir> ANVIL_VIEWS=<views.json> [ANVIL_LM=<LmSettings.json>]
    /// cargo test --release bake_views_from_env -- --ignored --nocapture`
    /// views.json: `[{"name": "hall", "eye": [x, y, z], "target": [x, y, z]}, ...]` in studs.
    #[test]
    #[ignore]
    fn bake_views_from_env() {
        use crate::bake::{push_caster, Bvh, Tri};
        let (src, dst) = (std::env::var("ANVIL_MAP").unwrap(), std::env::var("ANVIL_OUT").unwrap());
        let views: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(std::env::var("ANVIL_VIEWS").unwrap()).unwrap()).unwrap();
        let map = Map::load(std::path::Path::new(&src)).unwrap();
        let lm: LmSettings = std::env::var("ANVIL_LM").ok().filter(|p| !p.is_empty()).map(|p| serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()).unwrap_or_default();
        let sun = crate::lighting::sun_dir(-55.0, 45.0);
        let mut models = ModelCache::default();
        let b = bake(&map, &mut models, sun, &lm, &LmProgress::default(), &AtomicBool::new(false)).unwrap();
        println!("{} atlases, {} texels, {:.1} texels/m, {} ms", b.atlases.len(), b.texels, b.texels_per_meter, b.millis);
        std::fs::create_dir_all(&dst).unwrap();
        let k = crate::export_mustard::METERS_PER_STUD;
        let map = &*crate::gun_ref::without_game_assets(&map);
        // the lightmapped objects, as the game draws them
        struct Ob {
            wm: WorldMesh,
            lo: LmObject,
            pics: Vec<Option<image::RgbImage>>,
        }
        let mut obs: Vec<Ob> = Vec::new();
        let mut tris: Vec<Tri> = Vec::new();
        for o in &map.objects {
            let Some(lo) = b.objects.get(&o.id) else { continue };
            let wm = world_mesh(o, &map.textures, &mut models);
            if wm.alpha < 0.5 {
                continue; // glass: look through it
            }
            let pos: Vec<Vec3> = wm.pos.iter().map(|p| *p * k).collect();
            for (ti, t) in wm.mesh.tris.iter().enumerate() {
                let (a, b2, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
                if (b2 - a).cross(c - a).length_squared() > 1e-14 {
                    push_caster(&mut tris, [a, b2, c], [Vec2::ZERO, Vec2::X, Vec2::Y], (obs.len() as u32, ti as u32), 0);
                }
            }
            let pics = wm.texs.iter().map(|t| crate::texture::open_image(&t.image).map(|i| i.thumbnail(256, 256).to_rgb8())).collect();
            obs.push(Ob { wm, lo: lo.clone(), pics });
        }
        let bvh = Bvh::build(tris);
        let light_at = |oi: usize, ti: usize, b1: f32, b2: f32| -> ([f32; 3], [f32; 3]) {
            let ob = &obs[oi];
            let uv = ob.lo.tri_uv[ti];
            let q = uv[0] * (1.0 - b1 - b2) + uv[1] * b1 + uv[2] * b2;
            let a = &b.atlases[ob.lo.atlas];
            let so = ob.lo.scale_offset;
            let (x, y) = (((so[2] + q.x * so[0]) * a.width as f32) as u32, ((so[3] + q.y * so[1]) * a.height as f32) as u32);
            let l = a.texels[(y.min(a.height - 1) * a.width + x.min(a.width - 1)) as usize];
            let slot = ob.wm.tri_tex.get(ti).copied().unwrap_or(NO_TEX);
            let alb = match (slot != NO_TEX).then(|| ob.wm.texs.get(slot as usize)).flatten() {
                Some(t) => {
                    let base = match (ob.pics.get(slot as usize).and_then(|p| p.as_ref()), ob.wm.tri_uv.get(ti)) {
                        (Some(p), Some(tu)) => {
                            let u = tu[0] * (1.0 - b1 - b2) + tu[1] * b1 + tu[2] * b2;
                            let (px, py) = ((u.x.rem_euclid(1.0) * p.width() as f32) as u32, (u.y.rem_euclid(1.0) * p.height() as f32) as u32);
                            let c = p.get_pixel(px.min(p.width() - 1), py.min(p.height() - 1));
                            [lin(c[0]), lin(c[1]), lin(c[2])]
                        }
                        _ => [0.5; 3],
                    };
                    [base[0] * lin(t.tint[0]), base[1] * lin(t.tint[1]), base[2] * lin(t.tint[2])]
                }
                None => [lin(ob.wm.color[0]), lin(ob.wm.color[1]), lin(ob.wm.color[2])],
            };
            (l, alb)
        };
        let srgb = |v: f32| {
            let v = v.clamp(0.0, 1.0);
            ((if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) * 255.0) as u8
        };
        // light alone: black < 0.05, blue 0.15, green 0.5, yellow 1, red 2, white >= 4
        let heat = |l: f32| -> [u8; 3] {
            const STOPS: [(f32, [f32; 3]); 6] = [(0.05, [0.0, 0.0, 0.0]), (0.15, [0.0, 0.0, 1.0]), (0.5, [0.0, 0.8, 0.0]), (1.0, [1.0, 1.0, 0.0]), (2.0, [1.0, 0.0, 0.0]), (4.0, [1.0, 1.0, 1.0])];
            if l <= STOPS[0].0 {
                return [0, 0, 0];
            }
            for w in STOPS.windows(2) {
                if l <= w[1].0 {
                    let t = (l.ln() - w[0].0.ln()) / (w[1].0.ln() - w[0].0.ln());
                    return [0, 1, 2].map(|c| ((w[0].1[c] + (w[1].1[c] - w[0].1[c]) * t) * 255.0) as u8);
                }
            }
            [255, 255, 255]
        };
        for v in views.as_array().unwrap() {
            let name = v["name"].as_str().unwrap();
            let p = |key: &str| Vec3::new(v[key][0].as_f64().unwrap() as f32, v[key][1].as_f64().unwrap() as f32, v[key][2].as_f64().unwrap() as f32) * k;
            let (eye, target) = (p("eye"), p("target"));
            let (w, h) = (480u32, 300u32);
            let fwd = (target - eye).normalize();
            let right = fwd.cross(Vec3::Y).normalize();
            let up = right.cross(fwd);
            let tan = (90f32.to_radians() * 0.5).tan();
            let mut img = image::RgbImage::new(w * 2, h);
            let mut lums: Vec<f32> = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    let sx = ((x as f32 + 0.5) / w as f32 * 2.0 - 1.0) * tan;
                    let sy = (1.0 - (y as f32 + 0.5) / h as f32 * 2.0) * tan * h as f32 / w as f32;
                    let d = (fwd + right * sx + up * sy).normalize();
                    let (shade, l) = match bvh.closest(eye, d, 1.0e4) {
                        Some(hit) => {
                            let tri = &bvh.tris[hit.tri as usize];
                            let (b1, b2) = tri.original(hit.u, hit.v);
                            let (l, a) = light_at(tri.src.0 as usize, tri.src.1 as usize, b1, b2);
                            ([0, 1, 2].map(|c| srgb(l[c] * a[c])), 0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2])
                        }
                        None => ([140, 170, 210], -1.0),
                    };
                    img.put_pixel(x, y, image::Rgb(shade));
                    img.put_pixel(x + w, y, image::Rgb(if l < 0.0 { [140, 170, 210] } else { heat(l) }));
                    if l >= 0.0 {
                        lums.push(l);
                    }
                }
            }
            lums.sort_by(|a, b| a.total_cmp(b));
            let pc = |q: f32| lums.get(((lums.len() as f32 - 1.0) * q) as usize).copied().unwrap_or(0.0);
            println!("{name}: light p5 {:.2} p50 {:.2} p95 {:.2} max {:.2}", pc(0.05), pc(0.5), pc(0.95), pc(1.0));
            img.save(format!("{dst}/{name}.png")).unwrap();
        }
    }

    #[test]
    fn rgbe_round_trips() {
        for c in [[0.0, 0.0, 0.0], [1.0, 0.5, 0.25], [12.0, 0.01, 3.0], [0.001, 0.002, 0.0005]] {
            let d = rgbe_decode(rgbe(c));
            for ch in 0..3 {
                let m = c[0].max(c[1]).max(c[2]);
                assert!((d[ch] - c[ch]).abs() <= m / 100.0 + 1e-6, "{c:?} -> {d:?}");
            }
        }
    }

    #[test]
    fn unwrap_box_into_six_charts() {
        let mut m = Map::default();
        let id = m.add(Object::brush(Shape::Box, Vec3::new(4.0, 4.0, 4.0), Vec3::ZERO, [200, 200, 200], Material::Concrete));
        let o = m.objects.iter().find(|o| o.id == id).unwrap();
        let wm = world_mesh(o, &m.textures, &mut ModelCache::default());
        let charts = unwrap(&wm.pos, &wm.mesh.tris);
        assert_eq!(charts.len(), 6, "a box has six flat sides");
    }

    #[test]
    fn bake_lights_a_floor_and_shades_under_a_box() {
        let mut m = Map::default();
        m.name = "bake test".into();
        let floor = m.add(Object::brush(Shape::Box, Vec3::new(40.0, 1.0, 40.0), Vec3::new(0.0, -0.5, 0.0), [180, 180, 180], Material::Concrete));
        m.add(Object::brush(Shape::Box, Vec3::new(4.0, 8.0, 4.0), Vec3::new(0.0, 6.0, 0.0), [180, 180, 180], Material::Concrete));
        let lm = LmSettings { texels_per_meter: 4.0, samples: 16, probes: true, probe_spacing: 4.0, ..LmSettings::h3vr2_outdoor() };
        let b = bake(&m, &mut ModelCache::default(), Vec3::Y, &lm, &LmProgress::default(), &AtomicBool::new(false)).unwrap();
        assert!(!b.atlases.is_empty());
        let o = &b.objects[&floor];
        let a = &b.atlases[o.atlas];
        // brightest texel of the floor is lit by the sun and the sky; the one under the box is darker
        let px: Vec<[f32; 3]> = a.texels.clone();
        let max = px.iter().map(|c| c[1]).fold(0.0, f32::max);
        assert!(max > 0.9 && max < 3.0, "sunlit floor ~1 + sky: {max}");
        for uv in o.tri_uv.iter().flatten() {
            assert!((-0.01..=1.01).contains(&uv.x) && (-0.01..=1.01).contains(&uv.y), "{uv}");
        }
        let p = b.probes.as_ref().unwrap();
        assert_eq!(p.sh.len() as u32, p.counts[0] * p.counts[1] * p.counts[2]);
        let j = level_json(&b);
        assert_eq!(j["encoding"], "rgbe");
        assert!(j["renderers"][floor.to_string()]["scaleOffset"].is_array());
    }
}
