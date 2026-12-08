//! Baked lighting for the enhanced 3D preview and Anvil's playtest.
//!
//! Instead of a sun shadow map around the camera and screen-space ambient
//! occlusion every frame, the light that doesn't move is worked out once by
//! tracing rays against the whole map:
//! - sun shadows everywhere (not just near the camera),
//! - point lights with shadows (the live view's point lights shine through walls),
//! - ambient occlusion in corners and under things,
//! - one bounce of light (a sunlit floor brightens the room around it).
//!
//! Every triangle gets a small grid of light samples (about one per `texel`
//! studs), read back per pixel by the renderer. Baking runs on a background
//! thread; the result is kept until the scene or the light changes
//! ([`Baker`]).

use crate::lighting::PointLight;
use crate::mesh::WorldMesh;
use glam::Vec3;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};

/// Rays start this far off the surface (studs), so they don't hit it.
const EPS: f32 = 0.03;
/// Corners closer than this darken each other (studs).
const AO_RADIUS: f32 = 6.0;
/// Light bounces off surfaces at most this far away (studs).
const BOUNCE_RADIUS: f32 = 32.0;
/// Shadow-casting triangles longer than this are cut up for faster rays (studs).
pub(crate) const SPLIT_LEN: f32 = 8.0;
/// ...as long as there are fewer pieces than this.
const SPLIT_MAX: usize = 1_500_000;
/// Extra light is stored as 0..4 in steps of 1/64.
const EXTRA_SCALE: f32 = 64.0;

/// What a bake needs.
#[derive(Clone)]
pub struct BakeInput {
    pub scene: Vec<Arc<WorldMesh>>,
    /// Direction toward the sun.
    pub sun: Vec3,
    pub sun_strength: f32,
    /// Every light in the map (not just the 64 nearest the camera).
    pub lights: Vec<PointLight>,
    pub quality: BakeQuality,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakeQuality {
    /// Aimed-for sample spacing (studs); grows on big maps to fit `max_samples`.
    pub texel: f32,
    pub max_samples: usize,
    /// Rays per sample for ambient occlusion and bounce light.
    pub rays: u32,
    /// Rays per sample toward the sun (more = softer shadow edges).
    pub sun_rays: u32,
    /// How much bounce light to add (0 = none).
    pub bounce: f32,
}

impl BakeQuality {
    /// 0 = fast, 1 = normal, 2 = high.
    pub fn preset(level: u8) -> BakeQuality {
        match level {
            0 => BakeQuality { texel: 2.0, max_samples: 600_000, rays: 8, sun_rays: 1, bounce: 0.8 },
            1 => BakeQuality { texel: 1.0, max_samples: 1_500_000, rays: 12, sun_rays: 2, bounce: 0.8 },
            _ => BakeQuality { texel: 0.5, max_samples: 3_000_000, rays: 20, sun_rays: 4, bounce: 0.8 },
        }
    }
}

pub const QUALITY_NAMES: [&str; 3] = ["Fast", "Normal", "High"];

impl BakeInput {
    /// Changes when anything the bake depends on changes (not the camera).
    pub fn key(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| h = (h ^ v).wrapping_mul(0x100_0000_01b3);
        for w in &self.scene {
            mix(Arc::as_ptr(w) as usize as u64);
        }
        mix(self.scene.len() as u64);
        for f in [self.sun.x, self.sun.y, self.sun.z, self.sun_strength, self.quality.texel, self.quality.bounce] {
            mix(f.to_bits() as u64);
        }
        mix(self.quality.sun_rays as u64);
        mix(self.quality.max_samples as u64);
        mix(self.quality.rays as u64);
        for l in &self.lights {
            for f in [l.pos.x, l.pos.y, l.pos.z, l.range, l.brightness, l.color[0], l.color[1], l.color[2]] {
                mix(f.to_bits() as u64);
            }
        }
        mix(self.lights.len() as u64);
        h
    }
}

/// Baked light of one object: a triangular grid of samples per triangle.
pub struct MeshBake {
    /// Per triangle: first sample, and grid size N ((N+1)(N+2)/2 samples).
    tris: Vec<(u32, u16)>,
    /// [sun visibility, sky visibility, extra red, green, blue].
    samples: Vec<[u8; 5]>,
}

/// One sample, unpacked: sun and sky visibility (0..1) and extra light per
/// channel (point lights and bounce, ~1 = normal brightness).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub sun: f32,
    pub sky: f32,
    pub extra: [f32; 3],
}

#[inline]
fn grid_index(n: usize, i: usize, j: usize) -> usize {
    i * (n + 1) - i * i.saturating_sub(1) / 2 + j
}

#[inline]
fn grid_len(n: usize) -> usize {
    (n + 1) * (n + 2) / 2
}

/// The three grid points (and their weights) around barycentric (b1, b2) in
/// a triangle's grid of size `n`.
#[inline]
fn grid_weights(n: usize, b1: f32, b2: f32) -> [(usize, f32); 3] {
    let nf = n as f32;
    let (mut u, mut v) = ((b1 * nf).clamp(0.0, nf), (b2 * nf).clamp(0.0, nf));
    if u + v > nf {
        let k = nf / (u + v);
        u *= k;
        v *= k;
    }
    let i = (u.floor() as usize).min(n - 1);
    let j = (v.floor() as usize).min(n - 1 - i);
    let (fu, fv) = ((u - i as f32).clamp(0.0, 1.0), (v - j as f32).clamp(0.0, 1.0));
    let (p, q, r, wp, wq, wr) = if fu + fv <= 1.0 || i + j + 2 > n {
        (grid_index(n, i, j), grid_index(n, i + 1, j), grid_index(n, i, j + 1), 1.0 - fu - fv, fu, fv)
    } else {
        (grid_index(n, i + 1, j + 1), grid_index(n, i + 1, j), grid_index(n, i, j + 1), fu + fv - 1.0, 1.0 - fv, 1.0 - fu)
    };
    let (wp, wq, wr) = (wp.max(0.0), wq.max(0.0), wr.max(0.0));
    let sum = (wp + wq + wr).max(1e-6);
    [(p, wp / sum), (q, wq / sum), (r, wr / sum)]
}

/// Reads a triangle's sample grid `s` (size `n`) at barycentric (b1, b2).
#[inline]
fn read_grid(n: usize, s: &[[u8; 5]], b1: f32, b2: f32) -> Sample {
    let w = grid_weights(n, b1, b2);
    let mix = |c: usize| w.iter().map(|&(i, k)| s[i][c] as f32 * k).sum::<f32>();
    Sample { sun: mix(0) / 255.0, sky: mix(1) / 255.0, extra: [mix(2) / EXTRA_SCALE, mix(3) / EXTRA_SCALE, mix(4) / EXTRA_SCALE] }
}

impl MeshBake {
    /// The light at barycentric (b1, b2) of triangle `ti` (b1 weighs its
    /// second corner, b2 its third).
    #[inline]
    pub fn at(&self, ti: usize, b1: f32, b2: f32) -> Option<Sample> {
        let &(off, n) = self.tris.get(ti)?;
        let n = n as usize;
        Some(read_grid(n, self.samples.get(off as usize..off as usize + grid_len(n))?, b1, b2))
    }
}

/// A finished bake.
pub struct Bake {
    pub key: u64,
    /// By the object's mesh: holding the Arc keeps its address from being reused.
    meshes: HashMap<usize, (Arc<WorldMesh>, MeshBake)>,
    pub samples: usize,
    /// Sample spacing actually used (studs).
    pub texel: f32,
    pub millis: u64,
}

impl std::fmt::Debug for Bake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bake({:016x}, {} objects, {} samples)", self.key, self.meshes.len(), self.samples)
    }
}

impl Bake {
    /// The baked light of this object, if it was in the scene that was baked.
    #[inline]
    pub fn get(&self, wm: &Arc<WorldMesh>) -> Option<&MeshBake> {
        self.meshes.get(&(Arc::as_ptr(wm) as usize)).filter(|(m, b)| Arc::ptr_eq(m, wm) && b.tris.len() == wm.mesh.tris.len()).map(|(_, b)| b)
    }

    pub fn len(&self) -> usize {
        self.meshes.len()
    }
}

// ---------------------------------------------------------------------------
// Ray tracing: a bounding volume hierarchy over every shadow-casting triangle
// ---------------------------------------------------------------------------

pub(crate) struct Tri {
    pub(crate) a: Vec3,
    pub(crate) e1: Vec3,
    pub(crate) e2: Vec3,
    /// (mesh, triangle) it came from.
    pub(crate) src: (u32, u32),
    /// Where its corners are in that triangle (barycentric b1, b2): a big
    /// triangle is cut into pieces.
    ob: [glam::Vec2; 3],
}

impl Tri {
    /// Barycentric (b1, b2) in the original triangle of a hit at (u, v) on this piece.
    #[inline]
    pub(crate) fn original(&self, u: f32, v: f32) -> (f32, f32) {
        let b = self.ob[0] * (1.0 - u - v) + self.ob[1] * u + self.ob[2] * v;
        (b.x, b.y)
    }
}

/// Adds a shadow caster, cut into quarters while it's long (a few huge
/// triangles make every ray test them all).
pub(crate) fn push_caster(out: &mut Vec<Tri>, p: [Vec3; 3], ob: [glam::Vec2; 3], src: (u32, u32), depth: u32) {
    let longest = (p[1] - p[0]).length().max((p[2] - p[1]).length()).max((p[0] - p[2]).length());
    if longest <= SPLIT_LEN || depth >= 8 || out.len() >= SPLIT_MAX {
        out.push(Tri { a: p[0], e1: p[1] - p[0], e2: p[2] - p[0], src, ob });
        return;
    }
    let m = |i: usize, j: usize| ((p[i] + p[j]) * 0.5, (ob[i] + ob[j]) * 0.5);
    let (m01, m12, m20) = (m(0, 1), m(1, 2), m(2, 0));
    push_caster(out, [p[0], m01.0, m20.0], [ob[0], m01.1, m20.1], src, depth + 1);
    push_caster(out, [m01.0, p[1], m12.0], [m01.1, ob[1], m12.1], src, depth + 1);
    push_caster(out, [m20.0, m12.0, p[2]], [m20.1, m12.1, ob[2]], src, depth + 1);
    push_caster(out, [m01.0, m12.0, m20.0], [m01.1, m12.1, m20.1], src, depth + 1);
}

struct Node {
    min: Vec3,
    max: Vec3,
    /// Leaf: first triangle; inner: left child (right = left + 1).
    first: u32,
    /// Triangles in a leaf; 0 = inner node.
    count: u32,
}

pub(crate) struct Bvh {
    nodes: Vec<Node>,
    pub(crate) tris: Vec<Tri>,
}

pub(crate) struct Hit {
    pub(crate) t: f32,
    pub(crate) u: f32,
    pub(crate) v: f32,
    pub(crate) tri: u32,
}

impl Bvh {
    pub(crate) fn build(mut tris: Vec<Tri>) -> Bvh {
        let mut nodes = Vec::with_capacity(tris.len() / 2 + 1);
        if tris.is_empty() {
            return Bvh { nodes, tris };
        }
        let cent: Vec<Vec3> = tris.iter().map(|t| t.a + (t.e1 + t.e2) / 3.0).collect();
        let mut idx: Vec<u32> = (0..tris.len() as u32).collect();
        nodes.push(Node { min: Vec3::ZERO, max: Vec3::ZERO, first: 0, count: 0 });
        // (node, start, end) to split
        let mut todo = vec![(0usize, 0usize, tris.len())];
        while let Some((ni, s, e)) = todo.pop() {
            let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            let (mut cmn, mut cmx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for &i in &idx[s..e] {
                let t = &tris[i as usize];
                for p in [t.a, t.a + t.e1, t.a + t.e2] {
                    mn = mn.min(p);
                    mx = mx.max(p);
                }
                cmn = cmn.min(cent[i as usize]);
                cmx = cmx.max(cent[i as usize]);
            }
            nodes[ni].min = mn;
            nodes[ni].max = mx;
            let n = e - s;
            let ext = cmx - cmn;
            let axis = if ext.x >= ext.y && ext.x >= ext.z {
                0
            } else if ext.y >= ext.z {
                1
            } else {
                2
            };
            if n <= 4 || ext[axis] < 1e-6 {
                nodes[ni].first = s as u32;
                nodes[ni].count = n as u32;
                continue;
            }
            // binned surface-area split along the longest axis
            const BINS: usize = 12;
            let mut bmin = [Vec3::splat(f32::MAX); BINS];
            let mut bmax = [Vec3::splat(f32::MIN); BINS];
            let mut bcnt = [0usize; BINS];
            let bin_of = |c: Vec3| (((c[axis] - cmn[axis]) / ext[axis] * BINS as f32) as usize).min(BINS - 1);
            for &i in &idx[s..e] {
                let b = bin_of(cent[i as usize]);
                let t = &tris[i as usize];
                for p in [t.a, t.a + t.e1, t.a + t.e2] {
                    bmin[b] = bmin[b].min(p);
                    bmax[b] = bmax[b].max(p);
                }
                bcnt[b] += 1;
            }
            let area = |a: Vec3, b: Vec3| {
                let d = (b - a).max(Vec3::ZERO);
                d.x * d.y + d.y * d.z + d.z * d.x
            };
            let mut best = (f32::MAX, BINS / 2);
            for split in 1..BINS {
                let (mut lmn, mut lmx, mut lc) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN), 0);
                for b in 0..split {
                    lmn = lmn.min(bmin[b]);
                    lmx = lmx.max(bmax[b]);
                    lc += bcnt[b];
                }
                let (mut rmn, mut rmx, mut rc) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN), 0);
                for b in split..BINS {
                    rmn = rmn.min(bmin[b]);
                    rmx = rmx.max(bmax[b]);
                    rc += bcnt[b];
                }
                if lc == 0 || rc == 0 {
                    continue;
                }
                let cost = area(lmn, lmx) * lc as f32 + area(rmn, rmx) * rc as f32;
                if cost < best.0 {
                    best = (cost, split);
                }
            }
            let mid = if best.0 == f32::MAX {
                // every centroid in one bin: split in the middle by count
                idx[s..e].select_nth_unstable_by(n / 2, |a, b| cent[*a as usize][axis].total_cmp(&cent[*b as usize][axis]));
                s + n / 2
            } else {
                let (mut l, mut r) = (s, e);
                while l < r {
                    if bin_of(cent[idx[l] as usize]) < best.1 {
                        l += 1;
                    } else {
                        r -= 1;
                        idx.swap(l, r);
                    }
                }
                l
            };
            if mid == s || mid == e {
                nodes[ni].first = s as u32;
                nodes[ni].count = n as u32;
                continue;
            }
            let left = nodes.len();
            nodes.push(Node { min: Vec3::ZERO, max: Vec3::ZERO, first: 0, count: 0 });
            nodes.push(Node { min: Vec3::ZERO, max: Vec3::ZERO, first: 0, count: 0 });
            nodes[ni].first = left as u32;
            todo.push((left, s, mid));
            todo.push((left + 1, mid, e));
        }
        // put the triangles in leaf order
        let mut slots: Vec<Option<Tri>> = tris.drain(..).map(Some).collect();
        let tris = idx.iter().map(|&i| slots[i as usize].take().expect("each triangle once")).collect();
        Bvh { nodes, tris }
    }

    #[inline]
    fn slab(n: &Node, o: Vec3, inv: Vec3, tmax: f32) -> Option<f32> {
        let t0 = (n.min - o) * inv;
        let t1 = (n.max - o) * inv;
        let tn = t0.min(t1).max_element().max(0.0);
        let tf = t0.max(t1).min_element().min(tmax);
        (tn <= tf).then_some(tn)
    }

    /// Möller–Trumbore, both sides.
    #[inline]
    fn tri_hit(t: &Tri, o: Vec3, d: Vec3, tmax: f32) -> Option<(f32, f32, f32)> {
        let p = d.cross(t.e2);
        let det = t.e1.dot(p);
        if det.abs() < 1e-10 {
            return None;
        }
        let inv = 1.0 / det;
        let s = o - t.a;
        let u = s.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            return None;
        }
        let q = s.cross(t.e1);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            return None;
        }
        let tt = t.e2.dot(q) * inv;
        (tt > 1e-4 && tt < tmax).then_some((tt, u, v))
    }

    /// Is anything in the way within `tmax`?
    pub(crate) fn occluded(&self, o: Vec3, d: Vec3, tmax: f32) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let inv = Vec3::ONE / d;
        let mut stack = [0u32; 64];
        let mut sp = 1;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if Self::slab(n, o, inv, tmax).is_none() {
                continue;
            }
            if n.count > 0 {
                let f = n.first as usize;
                if self.tris[f..f + n.count as usize].iter().any(|t| Self::tri_hit(t, o, d, tmax).is_some()) {
                    return true;
                }
            } else if sp + 2 <= stack.len() {
                stack[sp] = n.first;
                stack[sp + 1] = n.first + 1;
                sp += 2;
            }
        }
        false
    }

    /// The nearest triangle hit within `tmax`.
    pub(crate) fn closest(&self, o: Vec3, d: Vec3, mut tmax: f32) -> Option<Hit> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = Vec3::ONE / d;
        let mut stack = [0u32; 64];
        let mut sp = 1;
        let mut best = None;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if Self::slab(n, o, inv, tmax).is_none() {
                continue;
            }
            if n.count > 0 {
                let f = n.first as usize;
                for (k, t) in self.tris[f..f + n.count as usize].iter().enumerate() {
                    if let Some((tt, u, v)) = Self::tri_hit(t, o, d, tmax) {
                        tmax = tt;
                        best = Some(Hit { t: tt, u, v, tri: (f + k) as u32 });
                    }
                }
            } else if sp + 2 <= stack.len() {
                // nearer child last, so it's looked at first
                let (l, r) = (&self.nodes[n.first as usize], &self.nodes[n.first as usize + 1]);
                let (dl, dr) = (Self::slab(l, o, inv, tmax).unwrap_or(f32::MAX), Self::slab(r, o, inv, tmax).unwrap_or(f32::MAX));
                let (near, far) = if dl <= dr { (n.first, n.first + 1) } else { (n.first + 1, n.first) };
                stack[sp] = far;
                stack[sp + 1] = near;
                sp += 2;
            }
        }
        best
    }
}

// ---------------------------------------------------------------------------
// Baking
// ---------------------------------------------------------------------------

/// `n` directions spread evenly over a hemisphere, more of them near the
/// top (cosine-weighted, on a golden-angle spiral), in a frame where z is up.
/// Every sample uses the same set: neighbors (and neighboring triangles) then
/// agree, so there's no blotchy noise and no seams between triangles.
fn hemisphere(n: usize) -> Vec<Vec3> {
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    (0..n)
        .map(|k| {
            let u = (k as f32 + 0.5) / n as f32;
            let (r, phi) = (u.sqrt(), k as f32 * golden);
            Vec3::new(r * phi.cos(), r * phi.sin(), (1.0 - u).max(0.0).sqrt())
        })
        .collect()
}

/// Directions toward a sun about a degree wide: the middle, then points round it.
fn sun_disk(sun: Vec3, n: u32) -> Vec<Vec3> {
    let (t, b) = basis(sun);
    if n <= 1 {
        return vec![sun];
    }
    (0..n)
        .map(|k| {
            let a = k as f32 / n as f32 * std::f32::consts::TAU + 0.4;
            (sun + (t * a.cos() + b * a.sin()) * 0.006).normalize()
        })
        .collect()
}

pub(crate) fn basis(n: Vec3) -> (Vec3, Vec3) {
    let t = if n.y.abs() < 0.9 { Vec3::Y.cross(n).normalize() } else { Vec3::X.cross(n).normalize() };
    (t, n.cross(t))
}

/// One triangle to bake.
struct Job {
    mesh: u32,
    tri: u32,
    n: u16,
}

/// Bakes the scene. `progress` counts up to 1000; returns None if cancelled.
pub fn bake(input: &BakeInput, progress: &AtomicU32, cancel: &AtomicBool) -> Option<Bake> {
    let started = std::time::Instant::now();
    let scene = &input.scene;
    // what throws shadows (the same things as the live view's shadow map)
    let mut tris = Vec::new();
    for (mi, wm) in scene.iter().enumerate() {
        if !wm.cast_shadow || wm.alpha < 0.5 {
            continue;
        }
        for (ti, t) in wm.mesh.tris.iter().enumerate() {
            let (a, b, c) = (wm.pos[t[0] as usize], wm.pos[t[1] as usize], wm.pos[t[2] as usize]);
            if (b - a).cross(c - a).length_squared() > 1e-12 {
                use glam::Vec2;
                push_caster(&mut tris, [a, b, c], [Vec2::ZERO, Vec2::X, Vec2::Y], (mi as u32, ti as u32), 0);
            }
        }
    }
    let prof = std::env::var_os("ANVIL_PROFILE").is_some();
    let ntris = tris.len();
    let bvh = Bvh::build(tris);
    if prof {
        eprintln!("BAKE bvh {} tris, {} nodes in {:?}", ntris, bvh.nodes.len(), started.elapsed());
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    progress.store(50, Ordering::Relaxed);

    // sample grids: about one sample per texel, within the sample budget
    let longest = |wm: &WorldMesh, t: &[u32; 3]| {
        let (a, b, c) = (wm.pos[t[0] as usize], wm.pos[t[1] as usize], wm.pos[t[2] as usize]);
        (b - a).length().max((c - b).length()).max((a - c).length())
    };
    let mut texel = input.quality.texel.max(0.05);
    let grid_n = |len: f32, texel: f32| ((len / texel).ceil() as usize).clamp(1, 512);
    for _ in 0..40 {
        let total: usize = scene.iter().map(|wm| wm.mesh.tris.iter().map(|t| grid_len(grid_n(longest(wm, t), texel))).sum::<usize>()).sum();
        if total <= input.quality.max_samples.max(1) {
            break;
        }
        texel *= ((total as f32 / input.quality.max_samples as f32).sqrt() * 1.02).max(1.05);
    }
    let mut jobs = Vec::new();
    let mut total = 0usize;
    let mut mesh_tris: Vec<Vec<(u32, u16)>> = Vec::with_capacity(scene.len());
    for (mi, wm) in scene.iter().enumerate() {
        let mut list = Vec::with_capacity(wm.mesh.tris.len());
        for (ti, t) in wm.mesh.tris.iter().enumerate() {
            let n = grid_n(longest(wm, t), texel);
            list.push((total as u32, n as u16));
            jobs.push(Job { mesh: mi as u32, tri: ti as u32, n: n as u16 });
            total += grid_len(n);
        }
        mesh_tris.push(list);
    }

    // every point light, with what it can reach
    let lights = &input.lights;
    let sun = input.sun.normalize_or_zero();
    let sun_dirs = sun_disk(sun, input.quality.sun_rays);
    let done = AtomicU32::new(0);
    let report = |k: usize, base: u32, span: u32| {
        let d = done.fetch_add(k as u32, Ordering::Relaxed) + k as u32;
        progress.store(base + (d as u64 * span as u64 / jobs.len().max(1) as u64) as u32, Ordering::Relaxed);
    };

    // the sample points of one triangle: position and normal, pulled in a
    // little from the edges (so a corner isn't inside the next wall)
    let points = |job: &Job, nn: usize, out: &mut Vec<Vec3>| -> Option<Vec3> {
        let wm = &scene[job.mesh as usize];
        let t = wm.mesh.tris[job.tri as usize];
        let (a, b, c) = (wm.pos[t[0] as usize], wm.pos[t[1] as usize], wm.pos[t[2] as usize]);
        let n = (b - a).cross(c - a);
        let len = n.length();
        out.clear();
        let shrink = 0.3 / nn as f32;
        for i in 0..=nn {
            for j in 0..=nn - i {
                let (b1, b2) = (i as f32 / nn as f32, j as f32 / nn as f32);
                let (b1, b2) = (b1 + (1.0 / 3.0 - b1) * shrink, b2 + (1.0 / 3.0 - b2) * shrink);
                out.push(a + (b - a) * b1 + (c - a) * b2);
            }
        }
        (len > 1e-12).then(|| n / len)
    };

    // pass 1: sun and point lights (direct light), per sample
    let mut samples = vec![[0u8; 5]; total];
    {
        let mut slots = split_by_jobs(&mut samples, &jobs);
        let r = jobs.par_chunks(256).zip(slots.par_chunks_mut(256)).try_for_each(|(chunk, outs)| {
            if cancel.load(Ordering::Relaxed) {
                return Err(());
            }
            let mut pts = Vec::new();
            let mut near: Vec<usize> = Vec::new();
            for (job, dst) in chunk.iter().zip(outs.iter_mut()) {
                let Some(n) = points(job, job.n as usize, &mut pts) else { continue };
                let tc = pts.iter().copied().sum::<Vec3>() / pts.len() as f32;
                let tr = pts.iter().map(|p| (*p - tc).length()).fold(0.0, f32::max);
                near.clear();
                near.extend(lights.iter().enumerate().filter(|(_, l)| (l.pos - tc).length() < l.range + tr && n.dot(l.pos - tc) > -tr).map(|(i, _)| i));
                for (k, p) in pts.iter().enumerate() {
                    let o = *p + n * EPS;
                    let ndl = n.dot(sun);
                    let vis = if ndl <= 0.0 { 0.0 } else { sun_dirs.iter().filter(|d| !bvh.occluded(o, **d, 1.0e5)).count() as f32 / sun_dirs.len() as f32 };
                    let mut extra = [0.0f32; 3];
                    for &li in &near {
                        let l = &lights[li];
                        let d = l.pos - *p;
                        let dist = d.length();
                        if dist >= l.range || dist < 1e-4 {
                            continue;
                        }
                        let dir = d / dist;
                        let f = 1.0 - dist / l.range;
                        let a = f * f * l.brightness * (n.dot(dir) * 0.85 + 0.15).max(0.0);
                        if a <= 0.002 || bvh.occluded(o, dir, (dist - EPS * 2.0).max(0.0)) {
                            continue;
                        }
                        for ch in 0..3 {
                            extra[ch] += a * l.color[ch];
                        }
                    }
                    let q = |v: f32, s: f32| (v * s).round().clamp(0.0, 255.0) as u8;
                    dst[k] = [q(vis, 255.0), 255, q(extra[0], EXTRA_SCALE), q(extra[1], EXTRA_SCALE), q(extra[2], EXTRA_SCALE)];
                }
            }
            report(chunk.len(), 50, 350);
            Ok(())
        });
        r.ok()?;
    }
    // the direct light, readable by triangle (for bounce light)
    let direct_at = |mesh: usize, tri: usize, b1: f32, b2: f32| -> Option<Sample> {
        let &(off, n) = mesh_tris.get(mesh)?.get(tri)?;
        Some(read_grid(n as usize, samples.get(off as usize..off as usize + grid_len(n as usize))?, b1, b2))
    };
    // surface color of each object, for bounce light
    let albedo: Vec<[f32; 3]> = scene
        .iter()
        .map(|wm| {
            if wm.texs.is_empty() {
                [wm.color[0] as f32 / 255.0, wm.color[1] as f32 / 255.0, wm.color[2] as f32 / 255.0]
            } else {
                let n = wm.texs.len() as f32;
                let s = wm.texs.iter().fold([0.0; 3], |a, t| [a[0] + t.tint[0] as f32, a[1] + t.tint[1] as f32, a[2] + t.tint[2] as f32]);
                // textures are mostly mid-tones: about half their tint
                [s[0] / n / 255.0 * 0.5, s[1] / n / 255.0 * 0.5, s[2] / n / 255.0 * 0.5]
            }
        })
        .collect();

    if prof {
        eprintln!("BAKE pass 1 ({total} samples) done at {:?}", started.elapsed());
    }
    // pass 2: ambient occlusion and bounce light from rays over the hemisphere
    done.store(0, Ordering::Relaxed);
    let rays = input.quality.rays.max(1) as usize;
    let dirs = hemisphere(rays);
    let mut out = samples.clone();
    {
        let mut slots = split_by_jobs(&mut out, &jobs);
        let r = jobs.par_chunks(128).zip(slots.par_chunks_mut(128)).try_for_each(|(chunk, outs)| {
            if cancel.load(Ordering::Relaxed) {
                return Err(());
            }
            let mut pts = Vec::new();
            let mut coarse: Vec<[f32; 4]> = Vec::new();
            for (job, dst) in chunk.iter().zip(outs.iter_mut()) {
                // occlusion and bounce change slowly: worked out on a grid half as
                // fine, then spread over the full grid
                let nn = job.n as usize;
                let nc = nn.div_ceil(2);
                let Some(n) = points(job, nc, &mut pts) else { continue };
                let (t, b) = basis(n);
                let world: Vec<Vec3> = dirs.iter().map(|l| (t * l.x + b * l.y + n * l.z).normalize()).collect();
                coarse.clear();
                for p in pts.iter() {
                    let o = *p + n * EPS;
                    let (mut occ, mut bounce) = (0.0f32, [0.0f32; 3]);
                    for &d in &world {
                        let Some(h) = bvh.closest(o, d, BOUNCE_RADIUS) else { continue };
                        if h.t < AO_RADIUS {
                            occ += 1.0 - h.t / AO_RADIUS;
                        }
                        let tri = &bvh.tris[h.tri as usize];
                        let hn = tri.e1.cross(tri.e2).normalize_or_zero();
                        if hn.dot(d) >= 0.0 {
                            continue; // the back of something: no light comes from there
                        }
                        let (mi, ti) = (tri.src.0 as usize, tri.src.1 as usize);
                        let (b1, b2) = tri.original(h.u, h.v);
                        let Some(s) = direct_at(mi, ti, b1, b2) else { continue };
                        let lit = input.sun_strength * hn.dot(sun).max(0.0) * s.sun;
                        let al = albedo[mi];
                        for ch in 0..3 {
                            bounce[ch] += (lit + s.extra[ch]) * al[ch];
                        }
                    }
                    let sky = (1.0 - occ / rays as f32 * 1.6).clamp(0.2, 1.0);
                    let kb = input.quality.bounce / rays as f32;
                    coarse.push([sky, bounce[0] * kb, bounce[1] * kb, bounce[2] * kb]);
                }
                for i in 0..=nn {
                    for j in 0..=nn - i {
                        let w = grid_weights(nc, i as f32 / nn as f32, j as f32 / nn as f32);
                        let v = |c: usize| w.iter().map(|&(g, k)| coarse[g][c] * k).sum::<f32>();
                        let s = &mut dst[grid_index(nn, i, j)];
                        s[1] = (v(0) * 255.0).round().clamp(0.0, 255.0) as u8;
                        for ch in 0..3 {
                            let e = s[2 + ch] as f32 / EXTRA_SCALE + v(1 + ch);
                            s[2 + ch] = (e * EXTRA_SCALE).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
            report(chunk.len(), 400, 600);
            Ok(())
        });
        r.ok()?;
    }
    drop(samples);
    if prof {
        eprintln!("BAKE pass 2 done at {:?}", started.elapsed());
    }

    let mut meshes = HashMap::with_capacity(scene.len());
    for (mi, wm) in scene.iter().enumerate() {
        let tl = &mesh_tris[mi];
        let (start, end) = match (tl.first(), tl.last()) {
            (Some(f), Some(l)) => (f.0 as usize, l.0 as usize + grid_len(l.1 as usize)),
            _ => (0, 0),
        };
        let tris = tl.iter().map(|&(off, n)| (off - start as u32, n)).collect();
        meshes.insert(Arc::as_ptr(wm) as usize, (wm.clone(), MeshBake { tris, samples: out[start..end].to_vec() }));
    }
    progress.store(1000, Ordering::Relaxed);
    Some(Bake { key: input.key(), meshes, samples: total, texel, millis: started.elapsed().as_millis() as u64 })
}

/// Each job's own slice of the sample array (jobs are in sample order).
fn split_by_jobs<'a>(mut rest: &'a mut [[u8; 5]], jobs: &[Job]) -> Vec<&'a mut [[u8; 5]]> {
    let mut out = Vec::with_capacity(jobs.len());
    for j in jobs {
        let (mine, tail) = std::mem::take(&mut rest).split_at_mut(grid_len(j.n as usize));
        out.push(mine);
        rest = tail;
    }
    out
}

// ---------------------------------------------------------------------------
// Background baking with a cache
// ---------------------------------------------------------------------------

struct Running {
    key: u64,
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Option<Bake>>,
}

/// Where the bake stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BakeState {
    /// The bake matches the scene.
    Ready,
    /// The scene just changed: waiting for edits to settle.
    Waiting,
    /// Baking (0..1).
    Baking(f32),
}

/// Keeps the last bake, and rebakes in the background when the scene or the
/// light changes (after edits settle, so dragging an object doesn't start a
/// bake every frame).
#[derive(Default)]
pub struct Baker {
    current: Option<Arc<Bake>>,
    running: Option<Running>,
    /// The scene key that changed, and when.
    changed: Option<(u64, f64)>,
}

/// Edits must stop for this long before a rebake starts (seconds).
const SETTLE: f64 = 0.6;

impl Baker {
    /// The latest finished bake (it may be for an older version of the scene:
    /// objects that changed since aren't in it).
    pub fn current(&self) -> Option<Arc<Bake>> {
        self.current.clone()
    }

    /// Call each frame the bake is wanted. `now` is in seconds.
    pub fn update(&mut self, input: BakeInput, now: f64) -> BakeState {
        let key = input.key();
        if let Some(r) = &self.running {
            match r.rx.try_recv() {
                Ok(Some(b)) => {
                    self.current = Some(Arc::new(b));
                    self.running = None;
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => self.running = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.current.as_ref().is_some_and(|b| b.key == key) {
            self.changed = None;
            if let Some(r) = self.running.take() {
                r.cancel.store(true, Ordering::Relaxed);
            }
            return BakeState::Ready;
        }
        if let Some(r) = &self.running {
            if r.key == key {
                return BakeState::Baking(r.progress.load(Ordering::Relaxed) as f32 / 1000.0);
            }
            r.cancel.store(true, Ordering::Relaxed);
            self.running = None;
        }
        let since = match self.changed {
            Some((k, t)) if k == key => now - t,
            _ => {
                self.changed = Some((key, now));
                0.0
            }
        };
        // the first bake starts right away; later ones wait for edits to settle
        if self.current.is_some() && since < SETTLE {
            return BakeState::Waiting;
        }
        self.start(input, key);
        BakeState::Baking(0.0)
    }

    fn start(&mut self, input: BakeInput, key: u64) {
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (p, c) = (progress.clone(), cancel.clone());
        let spawned = std::thread::Builder::new().name("anvil-bake".into()).spawn(move || {
            // leave a core for the editor itself
            let threads = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2) * 3 / 4).max(1);
            let result = match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
                Ok(pool) => pool.install(|| bake(&input, &p, &c)),
                Err(_) => bake(&input, &p, &c),
            };
            let _ = tx.send(result);
        });
        if spawned.is_ok() {
            self.running = Some(Running { key, progress, cancel, rx });
        }
    }

    /// Stop any bake in progress.
    pub fn cancel(&mut self) {
        if let Some(r) = self.running.take() {
            r.cancel.store(true, Ordering::Relaxed);
        }
        self.changed = None;
    }
}

impl Drop for Baker {
    fn drop(&mut self) {
        self.cancel();
    }
}
