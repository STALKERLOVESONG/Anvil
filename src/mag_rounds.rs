//! Where the rounds sit in a pack's own magazine.
//!
//! The game draws a magazine's rounds itself (Footlong.Magazine.CalcRoundPoses) from numbers on the base magazine:
//! the first round's place, the column's direction and curve, the round's diameter and the double stack's angle. A pack
//! magazine is the base's behaviour with another shell, so without numbers of its own its rounds are drawn for the
//! base's shell and stick out of this one. [`fit`] works them out from the shell; the item file carries them as
//! "settings.roundLayout" (magazine space, glTF, metres) and H3VR2Lib writes them on the magazine.
//!
//! The game's rule, from its code: round i is `first + axis * d` with `d` growing by `diameter * cos(angle)` a round,
//! bent by `curve` (1/m, negative = toward the muzzle) after `straight` metres, and `± diameter / 2 * sin(angle)` to
//! the side. Cartridge sizes and the lip heights of the game's magazines are in assets/mag_rounds.json.

use glam::{Mat4, Quat, Vec3};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::OnceLock;

/// Room kept between a round and the shell's outside (its wall), metres.
const WALL: f32 = 0.0006;
/// Rounds may reach this far into the wall before they count as sticking out.
const SLACK: f32 = 0.0003;
/// A lip height further than this from the base magazine's keeps the base's (the gun loads and ejects there).
const MAX_LIFT: f32 = 0.008;
const CELL: f32 = 0.001;
const BIN: f32 = 0.0005;

#[derive(Clone, Copy, Debug)]
pub struct Cartridge {
    pub bullet: f32,
    pub case: f32,
    pub length: f32,
    pub head: f32,
}

fn data() -> &'static Value {
    static D: OnceLock<Value> = OnceLock::new();
    D.get_or_init(|| serde_json::from_str(include_str!("../assets/mag_rounds.json")).expect("mag_rounds.json"))
}

/// A round type ("extref://footlong.base/RoundType_9x19mmParabellum") -> its size, metres.
pub fn cartridge(round_type: &str) -> Option<Cartridge> {
    let v = data()["rounds"].get(round_type.rsplit("RoundType_").next()?)?;
    let k = |i: usize| v[i].as_f64().unwrap_or(0.0) as f32 / 1000.0;
    let head = if k(3) > 0.0 { k(3) } else { k(0) * 1.1 };
    (k(2) > 0.0).then_some(Cartridge { bullet: k(0), case: k(1), length: k(2), head })
}

/// The base magazine's first round height, metres; None for one the fit doesn't know (tubes, drums).
fn base_lip(base: &str) -> Option<f32> {
    data()["magazines"].get(base.rsplit('/').next()?)?.as_f64().map(|v| v as f32)
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub first: Vec3,
    pub first_rot: Quat,
    pub axis: Vec3,
    pub curve_axis: Vec3,
    pub curve: f32,
    /// Metres of column before the bend starts.
    pub straight: f32,
    pub diameter: f32,
    /// Degrees; 0 = one column.
    pub angle: f32,
    pub visible: usize,
    /// How far the worst drawn round reaches past the shell, metres (0 = none).
    pub over: f32,
}

impl Layout {
    pub fn json(&self) -> Value {
        let r = |v: f32| (v as f64 * 1e5).round() / 1e5;
        let q = self.first_rot;
        json!({
            "first": { "pos": [r(self.first.x), r(self.first.y), r(self.first.z)], "rot": [r(q.x), r(q.y), r(q.z), r(q.w)] },
            "axis": [r(self.axis.x), r(self.axis.y), r(self.axis.z)],
            "curveAxis": [r(self.curve_axis.x), r(self.curve_axis.y), r(self.curve_axis.z)],
            "curve": r(self.curve), "straight": r(self.straight), "diameter": r(self.diameter), "angle": r(self.angle), "visible": self.visible,
        })
    }
}

/// The shell from the side: back, front and half width at each height.
struct Shell {
    low: f32,
    top: f32,
    rows: Vec<(f32, f32, f32)>,
    /// Highest row that is the body (the lips above it are open to the front).
    body: usize,
    /// The model's middle, left to right.
    mid: f32,
    /// How far the walls reach left and right of the middle, in 1 mm squares of the side view (0 = no wall there).
    back: f32,
    wide: usize,
    walls: Vec<[f32; 2]>,
}

impl Shell {
    fn new(tris: &[[Vec3; 3]]) -> Option<Shell> {
        let ys = tris.iter().flatten().map(|p| p.y);
        let (low, top) = (ys.clone().fold(f32::MAX, f32::min), ys.fold(f32::MIN, f32::max));
        if !(top - low > 0.02 && top - low < 1.0) {
            return None;
        }
        let n = ((top - low) / BIN) as usize;
        let mut rows = vec![(f32::MAX, f32::MIN, 0.0f32); n];
        for t in tris {
            let (a, b) = (t[0].y.min(t[1].y).min(t[2].y), t[0].y.max(t[1].y).max(t[2].y));
            let from = (((a - low) / BIN) as usize).min(n);
            let to = ((((b - low) / BIN) as usize) + 1).min(n);
            for (i, row) in rows.iter_mut().enumerate().take(to).skip(from) {
                let y = low + (i as f32 + 0.5) * BIN;
                for (p, q) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    if (p.y - y) * (q.y - y) < 0.0 {
                        let c = p + (q - p) * ((y - p.y) / (q.y - p.y));
                        *row = (row.0.min(c.z), row.1.max(c.z), row.2.max(c.x.abs()));
                    }
                }
            }
        }
        // rows a coarse mesh leaves empty take the one below
        for i in 1..n {
            if rows[i].1 < rows[i].0 {
                rows[i] = rows[i - 1];
            }
        }
        let mut depth: Vec<f32> = rows.iter().map(|r| r.1 - r.0).filter(|d| *d > 0.0).collect();
        if depth.is_empty() {
            return None;
        }
        depth.sort_by(f32::total_cmp);
        let median = depth[depth.len() / 2];
        let body = rows.iter().rposition(|r| r.1 - r.0 > median * 0.9)?;
        let mut mids: Vec<f32> = Vec::new();
        for y in 0..12 {
            let y = low + (body as f32 * BIN) * (y as f32 + 0.5) / 12.0;
            let (mut a, mut b) = (f32::MAX, f32::MIN);
            for t in tris {
                for (p, q) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    if (p.y - y) * (q.y - y) < 0.0 {
                        let x = p.x + (q.x - p.x) * ((y - p.y) / (q.y - p.y));
                        (a, b) = (a.min(x), b.max(x));
                    }
                }
            }
            if a < b {
                mids.push((a + b) / 2.0);
            }
        }
        mids.sort_by(f32::total_cmp);
        let mid = mids.get(mids.len() / 2).copied().unwrap_or(0.0);
        let back = tris.iter().flatten().map(|p| p.z).fold(f32::MAX, f32::min);
        let front = tris.iter().flatten().map(|p| p.z).fold(f32::MIN, f32::max);
        let (wide, high) = ((((front - back) / CELL) as usize + 1).min(1000), ((top - low) / CELL) as usize + 1);
        let mut walls = vec![[0.0f32; 2]; wide * high];
        for t in tris {
            // points across the triangle, closer together than the squares
            let long = (t[1] - t[0]).length().max((t[2] - t[0]).length()).max((t[2] - t[1]).length());
            let n = ((long / (CELL * 0.6)) as usize + 1).min(400);
            for i in 0..=n {
                for j in 0..=n - i {
                    let p = t[0] + (t[1] - t[0]) * (i as f32 / n as f32) + (t[2] - t[0]) * (j as f32 / n as f32);
                    let (a, b) = (((p.z - back) / CELL) as usize, ((p.y - low) / CELL) as usize);
                    if let Some(w) = walls.get_mut(b * wide + a).filter(|_| a < wide) {
                        let x = p.x - mid;
                        let w = &mut w[(x > 0.0) as usize];
                        *w = w.max(x.abs());
                    }
                }
            }
        }
        Some(Shell { low, top, rows, body, mid, back, wide, walls })
    }

    /// How far a point (x from the middle) is past the side wall beside it, or past the rounded corner in front of or
    /// behind that wall; a hole in the wall doesn't count.
    fn beside(&self, x: f32, y: f32, z: f32) -> f32 {
        if y < self.low {
            return 0.0;
        }
        let (a, b) = (((z - self.back) / CELL).floor() as i32, ((y - self.low) / CELL) as usize);
        let Some(row) = self.walls.get(b * self.wide..(b + 1) * self.wide) else { return 0.0 };
        let k = (x > 0.0) as usize;
        if let Some(w) = usize::try_from(a).ok().and_then(|a| row.get(a)).filter(|w| w[k] > 0.0) {
            return x.abs() - w[k] + 0.0002;
        }
        let reaches = |w: &[f32; 2]| w[k] > x.abs();
        match (row.iter().position(reaches), row.iter().rposition(reaches)) {
            (Some(f), Some(l)) => (f as i32 - a).max(a - l as i32).max(0) as f32 * CELL,
            _ => 0.0,
        }
    }

    fn row(&self, y: f32) -> (f32, f32, f32) {
        self.rows[(((y - self.low) / BIN).max(0.0) as usize).min(self.body)]
    }

    /// The body's inside half width: a quarter of its rows may be narrower.
    fn half_width(&self) -> f32 {
        let mut w: Vec<f32> = self.rows[..=self.body].iter().map(|r| r.2).filter(|w| *w > 0.0).collect();
        w.sort_by(f32::total_cmp);
        w.get(w.len() / 4).copied().unwrap_or(0.0)
    }
}

/// The side view of a cartridge: (along it, half height).
fn profile(c: &Cartridge) -> [(f32, f32); 6] {
    let (r, b) = (c.head / 2.0, c.bullet / 2.0);
    let bottleneck = c.case > c.bullet * 3.0;
    let nose = c.length - c.case;
    [
        (0.0, r),
        (c.case * 0.7, r * if bottleneck { 0.95 } else { 1.0 }),
        (c.case, if bottleneck { b * 1.12 } else { r }),
        (c.case + nose * 0.4, b * 0.94),
        (c.case + nose * 0.85, b * 0.54),
        (c.length, 0.0),
    ]
}

/// One set of numbers tried by the fit, in the side view (y up, z forward).
#[derive(Clone, Copy)]
struct Try {
    z: f32,
    /// The column's lean toward the muzzle going down, radians.
    lean: f32,
    /// Its bend toward the muzzle, 1/m, after `straight` metres.
    bend: f32,
    straight: f32,
}

/// The rounds of a column: (height, z, nose-up turn) of each case head.
fn column(t: Try, y: f32, pitch: f32, step: f32, n: usize) -> impl Iterator<Item = (f32, f32, f32)> {
    let (ax, cu) = ((-t.lean.cos(), t.lean.sin()), (t.lean.sin(), t.lean.cos()));
    (0..n).map(move |i| {
        let all = step * i as f32;
        let d = (all - t.straight).max(0.0);
        let a = d * t.bend;
        let (u, v) = if t.bend.abs() < 1e-3 { (d, d * a / 2.0) } else { (a.sin() / t.bend, (1.0 - a.cos()) / t.bend) };
        let u = u + all.min(t.straight);
        (y + ax.0 * u + cu.0 * v, t.z + ax.1 * u + cu.1 * v, pitch + a)
    })
}

/// How far one round reaches past the shell's back or front.
fn reach(s: &Shell, pr: &[(f32, f32)], (y, z, turn): (f32, f32, f32), wall: f32) -> f32 {
    let (sn, cs) = turn.sin_cos();
    let mut worst = 0.0f32;
    for &(l, r) in pr {
        for h in [r, -r] {
            let (py, pz) = (y + sn * l + cs * h, z + cs * l - sn * h);
            let row = s.row(py);
            worst = worst.max(row.0 + wall - pz).max(pz - row.1 + wall).max(s.low - py);
        }
    }
    worst
}

/// How far one round, `x` off the middle, reaches past the side walls.
fn aside(s: &Shell, pr: &[(f32, f32)], (y, z, turn): (f32, f32, f32), x: f32) -> f32 {
    let (sn, cs) = turn.sin_cos();
    let mut worst = 0.0f32;
    for &(l, r) in pr {
        for k in 0..12 {
            let (c, h) = (std::f32::consts::TAU * k as f32 / 12.0).sin_cos();
            worst = worst.max(s.beside(x + r * c, y + sn * l + cs * h * r, z + cs * l - sn * h * r));
        }
    }
    worst
}

/// The round layout for a shell in magazine space (origin where it seats, +Y up, +Z to the muzzle). `seat_pitch`: the
/// magazine's lean in the gun (mag_seated's turn about X, radians); the rounds lie level in the gun. `lip`: the base's.
pub fn fit(tris: &[[Vec3; 3]], c: Cartridge, seat_pitch: f32, lip: Option<f32>, capacity: usize) -> Option<Layout> {
    let s = Shell::new(tris)?;
    let pr = profile(&c);
    let pitch = seat_pitch.clamp(-0.6, 0.6);
    // the top round as the game's own magazines hold it: flush with the lips, its nose a little over them when it leans
    let tip = pr.iter().map(|&(l, r)| pitch.sin() * l + pitch.cos() * r).fold(0.0, f32::max);
    let mut y = s.top - 0.0007 + 0.0034 * (pitch.to_degrees() / 18.0).clamp(0.0, 1.0) - tip;
    if let Some(l) = lip {
        if (y - l).abs() > MAX_LIFT {
            y = l;
        }
    }
    let side = ((s.half_width() - WALL - c.head / 2.0) / (c.head / 2.0)).clamp(0.0, 60f32.to_radians().sin());
    let most = if side < 0.15 { 0.0 } else { side.asin().to_degrees() };
    // the widest zigzag that keeps the most rounds inside: a shell's rounded front corners can call for a tighter one
    let mut best: Option<Layout> = None;
    for k in 0..6 {
        let angle = most - 6.0 * k as f32;
        if k > 0 && angle < 9.0 {
            break;
        }
        let l = fit_at(&s, &pr, c, pitch, y, angle.to_radians(), capacity);
        if best.as_ref().is_none_or(|b| l.0.visible > b.visible) {
            best = Some(l.0);
        }
        if l.1 {
            break;
        }
    }
    best
}

/// The column for one zigzag angle (radians), and whether nothing but the shell's depth limits the rounds drawn.
fn fit_at(s: &Shell, pr: &[(f32, f32)], c: Cartridge, pitch: f32, y: f32, angle: f32, capacity: usize) -> (Layout, bool) {
    let step = c.head * angle.cos();
    let floor = s.low + 0.002;
    let deep = |t: Try, n: usize| column(t, y, pitch, step, n).take_while(|r| r.0 - c.head / 2.0 > floor).count();
    let score = |t: Try| {
        let mut sum = 0.0f32;
        for r in column(t, y, pitch, step, deep(t, capacity.max(2))) {
            let over = reach(s, pr, r, WALL);
            let mid = (r.0 + r.2.sin() * c.length / 2.0, r.1 + r.2.cos() * c.length / 2.0);
            let row = s.row(mid.0);
            let off = mid.1 - (row.0 + row.1) / 2.0;
            // each round counts for so much and no more: one below a slanted floor can't bend the whole column
            let over = over.min(0.002);
            sum += over * over * 400.0 + (off * off).min(1e-4);
        }
        sum
    };
    // a grid around the best so far, closing in
    let row = s.row(y);
    let mut best = Try { z: (row.0 + row.1 - c.length) / 2.0, lean: 0.0, bend: 0.0, straight: 0.0 };
    let middle = best.z;
    let mut low = f32::MAX;
    // straight for a while, then bent (a STANAG), or bent from the top (an AK's)
    for straight in [0.0, 0.03, 0.05, 0.07] {
        let mut here = Try { z: middle, lean: 0.0, bend: 0.0, straight };
        let mut mine = score(here);
        let (mut z, mut lean, mut bend) = (0.015, 0.35, 8.0);
        for _ in 0..9 {
            let at = here;
            for i in -5..=5 {
                for j in -5..=5 {
                    for k in -5..=5 {
                        let f = |v: i32| v as f32 / 5.0;
                        let t = Try { z: at.z + z * f(i), lean: at.lean + lean * f(j), bend: at.bend + bend * f(k), straight };
                        let v = score(t);
                        if v < mine {
                            (mine, here) = (v, t);
                        }
                    }
                }
            }
            (z, lean, bend) = (z * 0.55, lean * 0.55, bend * 0.55);
        }
        if mine < low * 0.98 {
            (low, best) = (mine, here);
        }
    }
    // draw the rounds that are inside, down to the first that isn't (a closed shell hides them anyway)
    let mut visible = 0;
    let mut over = 0.0f32;
    for (i, r) in column(best, y, pitch, step, deep(best, capacity.max(1)).max(1)).enumerate() {
        // either side can come first (the game starts each magazine on its own one)
        let x = c.head / 2.0 * angle.sin();
        let o = reach(s, pr, r, 0.0).max(if i >= 2 { aside(s, pr, r, x).max(aside(s, pr, r, -x)) } else { 0.0 });
        if i >= 2 && o > SLACK {
            break;
        }
        over = over.max(o);
        visible = i + 1;
    }
    let (sn, cs) = best.lean.sin_cos();
    let all = visible >= deep(best, capacity.max(1)).max(1);
    let l = Layout {
        first: Vec3::new(s.mid, y, best.z),
        first_rot: Quat::from_rotation_x(-pitch),
        axis: Vec3::new(0.0, -cs, sn),
        curve_axis: Vec3::new(0.0, sn, cs),
        curve: -best.bend,
        straight: best.straight,
        diameter: c.head,
        angle: angle.to_degrees(),
        visible,
        over,
    };
    (l, all)
}

/// A .glb's triangles with its nodes applied, in the file's own units.
pub fn glb_triangles(b: &[u8]) -> Option<Vec<[Vec3; 3]>> {
    let u32_at = |o: usize| b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize);
    if b.get(0..4)? != b"glTF" {
        return None;
    }
    let jl = u32_at(12)?;
    let j: Value = serde_json::from_slice(b.get(20..20 + jl)?).ok()?;
    let bin = b.get(28 + jl..)?;
    let num = |v: &Value| v.as_u64().unwrap_or(0) as usize;
    // (offset, stride if the view gives one, count, component type)
    let acc = |i: &Value| {
        let a = &j["accessors"][num(i)];
        let v = &j["bufferViews"][num(&a["bufferView"])];
        (num(&a["byteOffset"]) + num(&v["byteOffset"]), num(&v["byteStride"]), num(&a["count"]), num(&a["componentType"]))
    };
    let nodes = j["nodes"].as_array()?;
    let mut out = Vec::new();
    let roots: Vec<usize> = j["scenes"][num(&j["scene"])]["nodes"].as_array().map(|a| a.iter().map(num).collect()).unwrap_or_else(|| (0..nodes.len()).collect());
    let mut stack: Vec<(usize, Mat4, u32)> = roots.into_iter().map(|n| (n, Mat4::IDENTITY, 0)).collect();
    while let Some((n, parent, depth)) = stack.pop() {
        let Some(node) = nodes.get(n).filter(|_| depth < 64) else { continue };
        let f = |k: &str| node[k].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect::<Vec<_>>());
        let local = match f("matrix").filter(|m| m.len() == 16) {
            Some(m) => Mat4::from_cols_slice(&m),
            None => {
                let t = f("translation").filter(|v| v.len() == 3).map_or(Vec3::ZERO, |v| Vec3::from_slice(&v));
                let r = f("rotation").filter(|v| v.len() == 4).map_or(Quat::IDENTITY, |v| Quat::from_slice(&v));
                let s = f("scale").filter(|v| v.len() == 3).map_or(Vec3::ONE, |v| Vec3::from_slice(&v));
                Mat4::from_scale_rotation_translation(s, r, t)
            }
        };
        let m = parent * local;
        for c in node["children"].as_array().into_iter().flatten() {
            stack.push((num(c), m, depth + 1));
        }
        if node["mesh"].is_null() {
            continue;
        }
        for p in j["meshes"][num(&node["mesh"])]["primitives"].as_array().into_iter().flatten() {
            let (po, ps, pc, pt) = acc(&p["attributes"]["POSITION"]);
            if pt != 5126 {
                return None;
            }
            let ps = if ps == 0 { 12 } else { ps };
            let fl = |o: usize| bin.get(o..o + 4).map(|s| f32::from_le_bytes([s[0], s[1], s[2], s[3]]));
            let pos: Option<Vec<Vec3>> = (0..pc).map(|i| Some(m.transform_point3(Vec3::new(fl(po + i * ps)?, fl(po + i * ps + 4)?, fl(po + i * ps + 8)?)))).collect();
            let pos = pos?;
            let idx: Vec<usize> = if p["indices"].is_null() {
                (0..pc).collect()
            } else {
                let (o, _, n, t) = acc(&p["indices"]);
                (0..n)
                    .map(|i| match t {
                        5121 => bin.get(o + i).map(|v| *v as usize),
                        5123 => bin.get(o + i * 2..o + i * 2 + 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as usize),
                        _ => bin.get(o + i * 4..o + i * 4 + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize),
                    })
                    .collect::<Option<_>>()?
            };
            for t in idx.chunks_exact(3) {
                out.push([*pos.get(t[0])?, *pos.get(t[1])?, *pos.get(t[2])?]);
            }
        }
    }
    Some(out)
}

/// Fits the magazine an item file describes: a gun with its own magazine model, or a magazine item. `gun` gives the
/// magazine's lean (its mag_seated point). Writes "settings.roundLayout" and returns a line about it; None = nothing to fit.
pub fn fit_item(item: &mut Value, gun: Option<&Value>, model: impl Fn(&str) -> Option<Vec<u8>>) -> Option<String> {
    let own = item["kind"] == "magazine";
    let (base, path) = if own { (item["base"].as_str()?, item["parts"][0]["model"].as_str()?) } else { (item["magazine"]["base"].as_str()?, item["magazine"]["model"].as_str()?) };
    let lip = base_lip(base)?;
    let round = item["settings"]["rounds"][0].as_str().map(str::to_string).or_else(|| default_round(base))?;
    let c = cartridge(&round)?;
    let seat = gun.unwrap_or(item)["points"]["mag_seated"]["rot"].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect::<Vec<_>>());
    let pitch = seat.filter(|r| r.len() == 4).map_or(0.0, |r| 2.0 * r[0].atan2(r[3]));
    let pitch = (pitch + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    let capacity = item["settings"]["capacity"].as_u64().unwrap_or(30) as usize;
    let l = fit(&glb_triangles(&model(path)?)?, c, pitch, Some(lip), capacity)?;
    let id = item["id"].as_str().unwrap_or("magazine").to_string();
    let name = round.rsplit("RoundType_").next().unwrap_or("").to_string();
    let mut msg = format!("{id}: {} of {capacity} {name} rounds drawn inside the magazine", l.visible);
    if l.over > SLACK {
        msg += &format!("; the magazine is {:.1} mm too shallow for them", l.over * 1000.0);
    }
    if !item["settings"].is_object() {
        item["settings"] = json!({});
    }
    item["settings"]["roundLayout"] = l.json();
    Some(msg)
}

/// What a game magazine takes when the item doesn't say.
fn default_round(base: &str) -> Option<String> {
    let b = base.rsplit('/').next()?;
    Some(
        match () {
            _ if b.starts_with("GPistol_9mm") || b.starts_with("Vz68") || b.starts_with("Sterling") => "RoundType_9x19mmParabellum",
            _ if b.starts_with("Magazine_PM") || b.starts_with("Magazine_USGI") => "RoundType_556x45mm",
            _ if b.starts_with("AKMagazine_762x39") => "RoundType_762x39mm",
            _ if b.starts_with("SCARH_") => "RoundType_762x51mm",
            _ => return None,
        }
        .into(),
    )
}

/// Every magazine of a finished pack fitted: the new pack and a line for each. Everything else is kept as it is.
pub fn fit_pack(bytes: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut files: Vec<(String, Vec<u8>, zip::CompressionMethod)> = Vec::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        let mut b = Vec::new();
        f.read_to_end(&mut b).map_err(|e| e.to_string())?;
        files.push((f.name().to_string(), b, f.compression()));
    }
    let items: Vec<usize> = (0..files.len()).filter(|&i| files[i].0.starts_with("items/") && files[i].0.ends_with(".json")).collect();
    let parsed: Vec<Value> = items.iter().map(|&i| serde_json::from_slice(&files[i].1).map_err(|e| format!("{}: {e}", files[i].0))).collect::<Result<_, _>>()?;
    let gun = parsed.iter().find(|v| v["kind"] == "gun").cloned();
    let mut lines = Vec::new();
    for (&i, mut item) in items.iter().zip(parsed) {
        let line = fit_item(&mut item, gun.as_ref(), |p| files.iter().find(|f| f.0 == p).map(|f| f.1.clone()));
        if let Some(l) = line {
            lines.push(l);
            files[i].1 = serde_json::to_vec_pretty(&item).map_err(|e| e.to_string())?;
        }
    }
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, b, m) in files {
        let o = zip::write::SimpleFileOptions::default().compression_method(m).last_modified_time(zip::DateTime::default());
        zw.start_file(name, o).map_err(|e| e.to_string())?;
        zw.write_all(&b).map_err(|e| e.to_string())?;
    }
    Ok((zw.finish().map_err(|e| e.to_string())?.into_inner(), lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed box magazine, leaning back or bent forward going down.
    fn shell(depth: f32, half: f32, top: f32, low: f32, z: impl Fn(f32) -> f32) -> Vec<[Vec3; 3]> {
        let mut t = Vec::new();
        let n = 40;
        let ring = |i: usize| {
            let y = low + (top - low) * i as f32 / n as f32;
            let c = z(top - y);
            [Vec3::new(-half, y, c - depth / 2.0), Vec3::new(half, y, c - depth / 2.0), Vec3::new(half, y, c + depth / 2.0), Vec3::new(-half, y, c + depth / 2.0)]
        };
        for i in 0..n {
            let (a, b) = (ring(i), ring(i + 1));
            for k in 0..4 {
                let m = (k + 1) % 4;
                t.push([a[k], a[m], b[m]]);
                t.push([a[k], b[m], b[k]]);
            }
        }
        t
    }

    #[test]
    fn rounds_stay_inside() {
        let nine = cartridge("extref://footlong.base/RoundType_9x19mmParabellum").unwrap();
        // a straight double stack: all of them, two columns
        let l = fit(&shell(0.034, 0.0104, 0.03, -0.15, |_| 0.002), nine, 0.0, Some(0.0285), 32).unwrap();
        assert!(l.over < SLACK && l.visible == 32 && l.angle > 50.0, "{l:?}");
        assert!((l.first.z + nine.length / 2.0 - 0.002).abs() < 0.001, "centred: {l:?}");
        // one column when it is only a round wide
        let l = fit(&shell(0.034, 0.0062, 0.03, -0.15, |_| 0.0), nine, 0.0, Some(0.0285), 12).unwrap();
        assert!(l.angle == 0.0 && l.visible == 12, "{l:?}");
        // bent forward like an AK's
        let ak = cartridge("RoundType_762x39mm").unwrap();
        let l = fit(&shell(0.068, 0.0135, 0.016, -0.14, |d| d * d * 2.2), ak, 0.0, Some(0.0073), 30).unwrap();
        assert!(l.curve < -1.0 && l.over < SLACK && l.visible > 20, "{l:?}");
        // too shallow: says so
        let l = fit(&shell(0.027, 0.0104, 0.03, -0.15, |_| 0.0), nine, 0.0, Some(0.0285), 15).unwrap();
        assert!(l.over > 0.001, "{l:?}");
    }

    #[test]
    fn lean_and_lips() {
        let nine = cartridge("RoundType_9x19mmParabellum").unwrap();
        // a pistol's magazine leans 18 degrees in the grip: its rounds lie level in the gun, nose up in the magazine
        let l = fit(&shell(0.034, 0.0104, 0.033, -0.09, |_| 0.0), nine, 18f32.to_radians(), Some(0.024), 15).unwrap();
        let level = Quat::from_rotation_x(18f32.to_radians()) * l.first_rot * Vec3::Z;
        assert!((level - Vec3::Z).length() < 1e-3 && (l.first_rot * Vec3::Z).y > 0.3, "{l:?}");
        // a model whose top is nowhere near the base's lips keeps the base's height
        let l = fit(&shell(0.034, 0.0104, 0.09, -0.09, |_| 0.0), nine, 0.0, Some(0.024), 15).unwrap();
        assert_eq!(l.first.y, 0.024);
    }
}
