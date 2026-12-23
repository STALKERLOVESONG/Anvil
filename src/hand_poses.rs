//! Your own hand poses: a grip's pose copied from the game's, its fingers bent on
//! the gun itself, kept in the map and in a library of saved poses for any gun.
//!
//! A hand is 26 bones, parent-local, meters, glTF axes: 1 = wrist (relative to the
//! grab point), 0 = palm, then thumb 2-5, index 6-10, middle 11-15, ring 16-20,
//! little 21-25 with the fingertips last. A bone's +Z runs to the next one and a
//! positive turn about its X closes the finger (checked on the game's own poses).
//! Packs carry them as `grips[].pose.right` / `left` (H3VR2Lib's PackV2).

use crate::gun_maker::HandPose;
use crate::gun_ref::{self, PoseData};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const BONES: usize = 26;
/// The joint a finger bends from (thumb, index, middle, ring, little): two more bend after it, then the tip.
pub const ROOTS: [usize; 5] = [2, 7, 12, 17, 22];
pub const FINGERS: [&str; 5] = ["Thumb", "Index", "Middle", "Ring", "Little"];

/// How far each joint bends (degrees: open, closed), from the range the game's own poses use.
const BEND: [[(f32, f32); 3]; 5] = [
    [(-60.0, 60.0), (-25.0, 60.0), (-30.0, 80.0)],
    [(-20.0, 95.0), (-5.0, 112.0), (-20.0, 92.0)],
    [(-20.0, 100.0), (-5.0, 112.0), (-20.0, 92.0)],
    [(-20.0, 100.0), (-5.0, 112.0), (-20.0, 92.0)],
    [(-20.0, 100.0), (-5.0, 112.0), (-20.0, 95.0)],
];
/// How far a finger spreads sideways.
const SPREAD: [(f32, f32); 5] = [(-180.0, 180.0), (-30.0, 25.0), (-35.0, 20.0), (-35.0, 25.0), (-40.0, 35.0)];

/// One hand's bones, as a pack has them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hand {
    pub pos: Vec<[f32; 3]>,
    pub rot: Vec<[f32; 4]>,
}

/// A grip's own pose.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomPose {
    pub name: String,
    pub right: Hand,
    /// None = the right hand mirrored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<Hand>,
}

fn mirror_rot(q: Quat) -> Quat {
    Quat::from_xyzw(q.x, -q.y, -q.z, q.w)
}

/// The angle of `q` about its own X axis, degrees.
fn twist_x(q: Quat) -> f32 {
    let q = if q.w < 0.0 { -q } else { q };
    (2.0 * q.x.atan2(q.w)).to_degrees()
}

fn turn_x(deg: f32) -> Quat {
    Quat::from_rotation_x(deg.to_radians())
}

fn turn_y(deg: f32) -> Quat {
    Quat::from_rotation_y(deg.to_radians())
}

impl Hand {
    pub fn valid(&self) -> bool {
        self.pos.len() == BONES
            && self.rot.len() == BONES
            && self.pos.iter().flatten().chain(self.rot.iter().flatten()).all(|x| x.is_finite())
            && self.rot.iter().all(|r| Quat::from_array(*r).length_squared() > 1e-6)
    }

    fn q(&self, i: usize) -> Quat {
        Quat::from_array(self.rot[i]).normalize()
    }

    fn set_q(&mut self, i: usize, q: Quat) {
        self.rot[i] = q.normalize().to_array();
    }

    /// Every bone from the grab point (meters).
    pub fn world(&self) -> Vec<(Vec3, Quat)> {
        let mut w = vec![(Vec3::ZERO, Quat::IDENTITY); BONES];
        for i in std::iter::once(1).chain(std::iter::once(0)).chain(2..BONES) {
            let (pp, pq) = gun_ref::bone_parent(i).map(|j| w[j]).unwrap_or((Vec3::ZERO, Quat::IDENTITY));
            w[i] = (pp + pq * Vec3::from(self.pos[i]), pq * self.q(i));
        }
        w
    }

    pub fn from_world(w: &[(Vec3, Quat)]) -> Hand {
        let mut h = Hand { pos: vec![[0.0; 3]; BONES], rot: vec![[0.0, 0.0, 0.0, 1.0]; BONES] };
        for i in 0..BONES {
            let (pp, pq) = gun_ref::bone_parent(i).map(|j| w[j]).unwrap_or((Vec3::ZERO, Quat::IDENTITY));
            let inv = pq.inverse();
            h.pos[i] = (inv * (w[i].0 - pp)).to_array();
            h.set_q(i, inv * w[i].1);
        }
        h
    }

    /// The other hand: flipped across X, as the game's own left and right poses are.
    pub fn mirrored(&self) -> Hand {
        Hand { pos: self.pos.iter().map(|p| [-p[0], p[1], p[2]]).collect(), rot: self.rot.iter().map(|r| mirror_rot(Quat::from_array(*r)).to_array()).collect() }
    }

    /// The whole hand moved: the wrist `p`, `q` becomes `rot * p`, `rot * q`.
    fn turned(&self, rot: Quat) -> Hand {
        let mut h = self.clone();
        h.pos[1] = (rot * Vec3::from(h.pos[1])).to_array();
        h.set_q(1, rot * self.q(1));
        h
    }

    /// How far a finger's joint (0 = knuckle, 1, 2) is bent, degrees.
    pub fn bend(&self, finger: usize, joint: usize) -> f32 {
        twist_x(self.q(ROOTS[finger] + joint))
    }

    pub fn spread(&self, finger: usize) -> f32 {
        let q = self.q(ROOTS[finger]);
        let q = q * turn_x(-twist_x(q));
        let q = if q.w < 0.0 { -q } else { q };
        (2.0 * q.y.atan2(q.w)).to_degrees()
    }

    pub fn set_bend(&mut self, finger: usize, joint: usize, deg: f32) {
        let i = ROOTS[finger] + joint;
        let (lo, hi) = BEND[finger][joint];
        let q = self.q(i);
        self.set_q(i, q * turn_x(deg.clamp(lo, hi) - twist_x(q)));
    }

    pub fn set_spread(&mut self, finger: usize, deg: f32) {
        let (lo, hi) = SPREAD[finger];
        let d = deg.clamp(lo, hi) - self.spread(finger);
        let i = ROOTS[finger];
        self.set_q(i, turn_y(d) * self.q(i));
    }

    /// `d` = degrees more spread, and bend at each of the three joints, kept within what a finger can do.
    fn bent(&self, finger: usize, d: [f32; 4]) -> Hand {
        let mut h = self.clone();
        if d[0] != 0.0 {
            // a pose already past a limit may stay there, not go further
            let (lo, hi) = SPREAD[finger];
            let s = self.spread(finger);
            let i = ROOTS[finger];
            h.set_q(i, turn_y((s + d[0]).clamp(lo.min(s), hi.max(s)) - s) * self.q(i));
        }
        for j in 0..3 {
            if d[j + 1] != 0.0 {
                let i = ROOTS[finger] + j;
                let (lo, hi) = BEND[finger][j];
                let b = self.bend(finger, j);
                let q = h.q(i);
                h.set_q(i, q * turn_x((b + d[j + 1]).clamp(lo.min(b), hi.max(b)) - b));
            }
        }
        h
    }

    /// Where bone `i` of a finger is, given its knuckle's parent (which finger bends never move).
    fn reach(&self, finger: usize, i: usize, parent: (Vec3, Quat)) -> Vec3 {
        let (mut p, mut q) = parent;
        for k in ROOTS[finger]..=i {
            p += q * Vec3::from(self.pos[k]);
            q *= self.q(k);
        }
        p
    }

    /// Bends the finger so its bone `i` comes as near as it can to the line `o` + t`d` (the mouse, in the hand's space).
    pub fn drag(&self, i: usize, o: Vec3, d: Vec3) -> Hand {
        let Some(f) = finger_of(i).filter(|f| i > ROOTS[*f]) else { return self.clone() };
        let n = i - ROOTS[f]; // joints that move it
        let w = self.world();
        let parent = w[gun_ref::bone_parent(ROOTS[f]).unwrap_or(1)];
        let d = d.normalize_or_zero();
        // centimeters off the line, plus a little for every degree: the finger does the least that gets there
        let cost = |x: &[f32; 4]| {
            let p = self.bent(f, *x).reach(f, i, parent) - o;
            let off = (p - d * p.dot(d)).length() * 100.0;
            let reg: f32 = x[0] * x[0] * 2.0 + x[1] * x[1] + x[2] * x[2] + (x[3] - 0.5 * x[2]).powi(2) * 0.6;
            off * off + reg * 2.5e-5
        };
        let mut best = ([0.0; 4], cost(&[0.0; 4]));
        // coordinate descent from the pose as it is and from closed and open: no getting stuck behind a limit
        for start in [[0.0; 4], [0.0, 25.0, 25.0, 12.0], [0.0, -25.0, -25.0, -12.0]] {
            let mut x = start;
            x.iter_mut().skip(n + 1).for_each(|v| *v = 0.0);
            let mut c = cost(&x);
            let mut step = 16.0f32;
            while step > 0.05 {
                let mut better = false;
                for k in 0..=n {
                    for s in [step, -step] {
                        let mut y = x;
                        y[k] += s;
                        // the tip follows the middle joint, as fingers do
                        let cy = cost(&y);
                        if cy < c {
                            (x, c, better) = (y, cy, true);
                        }
                    }
                }
                if !better {
                    step *= 0.5;
                }
            }
            if c < best.1 {
                best = (x, c);
            }
        }
        self.bent(f, best.0)
    }

    fn json(&self) -> Value {
        let r = |x: f32| (x as f64 * 1e5).round() / 1e5;
        json!({
            "pos": self.pos.iter().map(|p| p.map(r).to_vec()).collect::<Vec<_>>(),
            "rot": self.rot.iter().map(|q| Quat::from_array(*q).normalize().to_array().map(r).to_vec()).collect::<Vec<_>>(),
        })
    }
}

/// The finger a bone belongs to.
pub fn finger_of(i: usize) -> Option<usize> {
    match i {
        2..=5 => Some(0),
        6..=10 => Some(1),
        11..=15 => Some(2),
        16..=20 => Some(3),
        21..=25 => Some(4),
        _ => None,
    }
}

impl CustomPose {
    pub fn valid(&self) -> bool {
        self.right.valid() && self.left.as_ref().is_none_or(|l| l.valid())
    }

    /// A pose as the hand shows now, to edit: `left` = the hand that shows is the left one (the other mirrors it).
    pub fn from_shown(data: &PoseData, curl: [f32; 5], left: bool) -> CustomPose {
        let (bones, mirror) = gun_ref::hand_bones(data, curl, left);
        let h = Hand::from_world(&bones);
        // a left hand of its own: the right one is its mirror image
        CustomPose { name: String::new(), right: if left && !mirror { h.mirrored() } else { h }, left: None }
    }

    /// The bones a hand is drawn from, and whether they are drawn mirrored.
    pub fn side(&self, left: bool) -> (&Hand, bool) {
        match &self.left {
            Some(l) if left => (l, false),
            _ => (&self.right, left),
        }
    }

    pub fn side_mut(&mut self, left: bool) -> &mut Hand {
        match &mut self.left {
            Some(l) if left => l,
            _ => &mut self.right,
        }
    }

    pub fn data(&self) -> PoseData {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for hand in std::iter::once(&self.right).chain(&self.left) {
            hand.pos.iter().flatten().chain(hand.rot.iter().flatten()).for_each(|x| x.to_bits().hash(&mut h));
        }
        PoseData {
            // the hand's drawn mesh is kept by this name
            name: format!("custom {:016x}", h.finish()),
            pos: self.right.pos.clone(),
            rot: self.right.rot.clone(),
            left_pos: self.left.as_ref().map(|l| l.pos.clone()),
            left_rot: self.left.as_ref().map(|l| l.rot.clone()),
        }
    }

    /// The whole pose turned about the grab point.
    fn turned(&self, q: Quat) -> CustomPose {
        CustomPose { name: self.name.clone(), right: self.right.turned(q), left: self.left.as_ref().map(|l| l.turned(q)) }
    }

    /// As it is kept in the library and on the clipboard: turned as the gun has it, not as this grab does, so the
    /// hand sits the same way on a gun whose grab points another way. `grab` = how the grab is turned; None when
    /// the hand turns with the point's arrow (then it stays with the arrow).
    pub fn lifted(&self, grab: Option<Quat>) -> CustomPose {
        self.turned(grab.unwrap_or(Quat::IDENTITY))
    }

    /// A kept pose on a grab turned as `grab`.
    pub fn placed(&self, grab: Option<Quat>) -> CustomPose {
        self.turned(grab.unwrap_or(Quat::IDENTITY).inverse())
    }
}

/// A grip's `pose` in a pack. Your own pose goes as both hands' bones; the game's by name, with the curls.
pub fn pose_json(p: &HandPose) -> Value {
    let mut v = json!({ "base": p.base, "curl": p.curl, "triggerFinger": p.trigger_finger });
    if let Some(c) = p.custom.as_ref().filter(|c| c.valid()) {
        v["curl"] = json!([0.0, 0.0, 0.0, 0.0, 0.0]);
        v["right"] = c.right.json();
        v["left"] = c.left.clone().unwrap_or_else(|| c.right.mirrored()).json();
    }
    v
}

// ---------------------------------------------------------------- where the hand is

/// A hand at a grip: from its bones' space (meters) to the map (cm) and back.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub at: Vec3,
    pub rot: Quat,
    pub mirror: bool,
}

impl Frame {
    fn m(&self, v: Vec3) -> Vec3 {
        if self.mirror {
            Vec3::new(-v.x, v.y, v.z)
        } else {
            v
        }
    }

    pub fn to_map(&self, p: Vec3) -> Vec3 {
        self.at + self.rot * (self.m(p) * 100.0)
    }

    pub fn from_map(&self, p: Vec3) -> Vec3 {
        self.m(self.rot.inverse() * (p - self.at)) / 100.0
    }

    pub fn dir_from_map(&self, d: Vec3) -> Vec3 {
        self.m(self.rot.inverse() * d)
    }

    /// `h` moved in the map: turned by `q` about `pivot`, then shifted by `by`.
    pub fn moved(&self, h: &Hand, q: Quat, pivot: Vec3, by: Vec3) -> Hand {
        let mut out = h.clone();
        let p = self.to_map(Vec3::from(h.pos[1]));
        out.pos[1] = self.from_map(pivot + q * (p - pivot) + by).to_array();
        let local = self.rot.inverse() * q * self.rot;
        out.set_q(1, if self.mirror { mirror_rot(local) } else { local } * h.q(1));
        out
    }

    /// `h`, drawn at `from`, as the bones that look the same drawn here.
    pub fn rebased(&self, h: &Hand, from: &Frame) -> Hand {
        let mut out = h.clone();
        out.pos[1] = self.from_map(from.to_map(Vec3::from(h.pos[1]))).to_array();
        let local = self.rot.inverse() * from.rot;
        out.set_q(1, if self.mirror { mirror_rot(local) } else { local } * h.q(1));
        out
    }

    /// The middle of the palm, in the map.
    pub fn palm(&self, h: &Hand) -> Vec3 {
        let w = h.world();
        self.to_map((w[1].0 + w[7].0 + w[12].0 + w[17].0 + w[22].0) / 5.0)
    }
}

// ---------------------------------------------------------------- closing the fingers on a model

/// Triangles (map space, cm) in cells, to ask how near a point is to them.
pub struct Touch {
    tris: Vec<[Vec3; 3]>,
    cells: HashMap<[i32; 3], Vec<u32>>,
}

const CELL: f32 = 1.0;
/// Farther than any finger is thick.
const REACH: f32 = 1.2;

impl Touch {
    /// The triangles within `far` of `near`.
    pub fn new(tris: impl Iterator<Item = [Vec3; 3]>, near: Vec3, far: f32) -> Touch {
        let mut t = Touch { tris: Vec::new(), cells: HashMap::new() };
        let cell = |v: Vec3| (v / CELL).floor().as_ivec3();
        for tri in tris {
            let (mn, mx) = (tri[0].min(tri[1]).min(tri[2]), tri[0].max(tri[1]).max(tri[2]));
            if (mn - near).max(near - mx).max(Vec3::ZERO).length() > far {
                continue;
            }
            let i = t.tris.len() as u32;
            t.tris.push(tri);
            // only the cells near the hand: one huge triangle must not fill the world
            let (a, b) = (cell(mn.max(near - Vec3::splat(far)) - REACH), cell(mx.min(near + Vec3::splat(far)) + REACH));
            let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize_or_zero();
            for x in a.x..=b.x {
                for y in a.y..=b.y {
                    for z in a.z..=b.z {
                        let c = (Vec3::new(x as f32, y as f32, z as f32) + 0.5) * CELL;
                        if (c - tri[0]).dot(n).abs() <= REACH + CELL {
                            t.cells.entry([x, y, z]).or_default().push(i);
                        }
                    }
                }
            }
        }
        t
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// Is anything within `r` (up to `REACH`) of `p`?
    pub fn hits(&self, p: Vec3, r: f32) -> bool {
        let c = (p / CELL).floor().as_ivec3();
        self.cells.get(&[c.x, c.y, c.z]).is_some_and(|l| l.iter().any(|i| near_tri(p, &self.tris[*i as usize]) < r * r))
    }
}

/// Squared distance from `p` to a triangle.
fn near_tri(p: Vec3, t: &[Vec3; 3]) -> f32 {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let n = ab.cross(ac);
    let edge = |s: Vec3, e: Vec3| {
        let d = e - s;
        (p - s - d * ((p - s).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0)).length_squared()
    };
    let inside = n.length_squared() > 1e-12 && ab.cross(ap).dot(n) >= 0.0 && (c - b).cross(p - b).dot(n) >= 0.0 && (a - c).cross(p - c).dot(n) >= 0.0;
    if inside {
        return ap.dot(n).powi(2) / n.length_squared();
    }
    edge(a, b).min(edge(b, c)).min(edge(c, a))
}

/// Half a finger's thickness, cm, at its first, middle and last piece.
const THICK: [[f32; 3]; 5] = [[1.05, 0.95, 0.8], [0.9, 0.8, 0.7], [0.9, 0.82, 0.72], [0.85, 0.78, 0.68], [0.78, 0.68, 0.6]];

/// Which of a finger's three pieces touch the model.
fn touching(h: &Hand, f: usize, parent: (Vec3, Quat), fr: &Frame, t: &Touch, slack: f32) -> [bool; 3] {
    let mut out = [false; 3];
    let (mut p, mut q) = parent;
    p += q * Vec3::from(h.pos[ROOTS[f]]);
    q *= h.q(ROOTS[f]);
    for (k, hit) in out.iter_mut().enumerate() {
        let i = ROOTS[f] + k + 1;
        let e = p + q * Vec3::from(h.pos[i]);
        *hit = [0.3, 0.5, 0.7, 0.9, 1.0].iter().any(|s| t.hits(fr.to_map(p.lerp(e, *s)), THICK[f][k] + slack));
        p = e;
        q *= h.q(i);
    }
    out
}

/// What "Wrap fingers" did with each finger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wrapped {
    /// It touches the model.
    Touches,
    /// Nothing to close on: left as it was.
    Air,
    /// It starts inside the model: left as it was.
    Inside,
    /// Not asked for.
    Skipped,
}

/// Closes each finger (`which`) until it touches the model, joint by joint; one that's in the model opens first.
pub fn wrap(h: &Hand, fr: &Frame, t: &Touch, which: [bool; 5]) -> (Hand, [Wrapped; 5]) {
    let w = h.world();
    let mut out = h.clone();
    let mut done = [Wrapped::Skipped; 5];
    for f in 0..5 {
        if !which[f] {
            continue;
        }
        let parent = w[gun_ref::bone_parent(ROOTS[f]).unwrap_or(1)];
        let touch = |h: &Hand, slack: f32| touching(h, f, parent, fr, t, slack);
        // the thumb's first joint aims it: that stays as it is
        let first = if f == 0 { 1 } else { 0 };
        let now: [f32; 3] = std::array::from_fn(|j| h.bend(f, j));
        let reach = |open: [f32; 3], shut: [f32; 3]| -> ([f32; 3], [f32; 3]) { (std::array::from_fn(|j| now[j].min(open[j])), std::array::from_fn(|j| now[j].max(shut[j]))) };
        let (mut open, mut shut) = reach([-5.0, 0.0, 0.0], [if f == 0 { 0.0 } else { 88.0 }, if f == 0 { 55.0 } else { 105.0 }, 75.0]);
        if f == 0 {
            (open[0], shut[0]) = (now[0], now[0]);
        }
        // from the pose as it is, opened only until it's clear of the model: a finger opened all the way
        // could close on something else (the magazine in front of a pistol grip)
        let clear = (0..=40).find_map(|k| {
            let mut a = h.clone();
            if k > 0 {
                (first..3).for_each(|j| a.set_bend(f, j, now[j] + (open[j] - now[j]) * k as f32 / 40.0));
            }
            (!touch(&a, 0.0).iter().skip(first).any(|x| *x)).then_some(a)
        });
        let Some(start) = clear else {
            done[f] = Wrapped::Inside;
            continue;
        };
        // two ways to close: knuckle first (flat along a wide handguard), or all joints together (a hook
        // around a thin handle). The one that touches with more of the finger wins, then the one nearer the pose.
        let mut best: Option<(usize, f32, Hand)> = None;
        for together in [false, true] {
            let mut a = start.clone();
            let mut free = first;
            while free < 3 {
                let from: Vec<f32> = (0..3).map(|j| a.bend(f, j)).collect();
                let last = if together { 2 } else { free };
                let at = |s: f32| {
                    let mut b = a.clone();
                    (free..=last).for_each(|j| b.set_bend(f, j, from[j] + (shut[j] - from[j]) * s));
                    b
                };
                // the pieces beyond the joints already stopped are the ones that can still run into it
                let hits = |b: &Hand| touch(b, 0.0).iter().skip(free).position(|x| *x).map(|k| k + free);
                let n = 60;
                let Some(k) = (1..=n).find(|k| hits(&at(*k as f32 / n as f32)).is_some()) else {
                    a = at(1.0);
                    free = last + 1;
                    continue;
                };
                // back to just before it touches
                let (mut lo, mut hi) = ((k - 1) as f32 / n as f32, k as f32 / n as f32);
                for _ in 0..6 {
                    let mid = (lo + hi) * 0.5;
                    if hits(&at(mid)).is_some() {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let piece = hits(&at(hi)).unwrap_or(free);
                a = at(lo);
                free = piece.max(free) + 1;
            }
            let n = touch(&a, 0.12).iter().skip(first).filter(|x| **x).count();
            let bent: f32 = (first..3).map(|j| (a.bend(f, j) - now[j]).abs()).sum();
            if n > 0 && best.as_ref().is_none_or(|b| n > b.0 || (n == b.0 && bent < b.1)) {
                best = Some((n, bent, a));
            }
        }
        match best {
            Some((_, _, a)) => {
                (ROOTS[f]..ROOTS[f] + 3).for_each(|i| out.rot[i] = a.rot[i]);
                done[f] = Wrapped::Touches;
            }
            None => done[f] = Wrapped::Air,
        }
    }
    (out, done)
}

// ---------------------------------------------------------------- the library

/// Saved poses: one file each, kept when Anvil updates and shared by every Anvil window.
pub fn library_dir() -> PathBuf {
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("anvil_handposes_{}", std::process::id()))
    }
    #[cfg(not(test))]
    {
        gun_ref::cache_dir().parent().map(|p| p.to_path_buf()).unwrap_or_else(std::env::temp_dir).join("handposes")
    }
}

fn file_of(name: &str) -> PathBuf {
    let clean: String = name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(48).collect();
    let h = name.trim().to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    library_dir().join(format!("{clean}_{:08x}.json", h as u32))
}

type Library = Option<(Instant, Arc<Vec<CustomPose>>)>;
static LIBRARY: Mutex<Library> = Mutex::new(None);

/// Every saved pose, by name (re-read every few seconds: another Anvil window may have saved one).
pub fn library() -> Arc<Vec<CustomPose>> {
    let mut g = LIBRARY.lock().unwrap();
    if let Some((t, l)) = g.as_ref() {
        if t.elapsed().as_secs_f32() < 2.0 {
            return l.clone();
        }
    }
    let mut list: Vec<CustomPose> = std::fs::read_dir(library_dir())
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| serde_json::from_str::<CustomPose>(&std::fs::read_to_string(e.path()).ok()?).ok())
                .filter(|p| p.valid() && !p.name.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    list.sort_by_key(|p| p.name.to_lowercase());
    let l = Arc::new(list);
    *g = Some((Instant::now(), l.clone()));
    l
}

/// Saves a pose (`lifted`) under its name, over one of the same name.
pub fn save(p: &CustomPose) -> Result<(), String> {
    if p.name.trim().is_empty() {
        return Err("Give the pose a name first".into());
    }
    let dir = library_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    let text = serde_json::to_string(p).map_err(|e| e.to_string())?;
    let f = file_of(&p.name);
    crate::fsx::write_atomic(&f, text.as_bytes()).map_err(|e| format!("Could not write {}: {e}", f.display()))?;
    *LIBRARY.lock().unwrap() = None;
    Ok(())
}

pub fn delete(name: &str) -> Result<(), String> {
    std::fs::remove_file(file_of(name)).map_err(|e| format!("Could not delete that pose: {e}"))?;
    *LIBRARY.lock().unwrap() = None;
    Ok(())
}

pub fn rename(old: &str, new: &str) -> Result<(), String> {
    let new = new.trim();
    if new.is_empty() || new == old {
        return Ok(());
    }
    let lib = library();
    if !new.eq_ignore_ascii_case(old) && lib.iter().any(|p| p.name.eq_ignore_ascii_case(new)) {
        return Err(format!("There already is a pose called \"{new}\""));
    }
    let mut p = lib.iter().find(|p| p.name == old).cloned().ok_or("That pose is gone")?;
    p.name = new.to_string();
    save(&p)?;
    if file_of(old) != file_of(new) {
        delete(old)?;
    }
    Ok(())
}

/// `name`, or `name 2`, `name 3`... when that's taken in the library.
pub fn free_name(name: &str) -> String {
    let lib = library();
    let taken = |n: &str| lib.iter().any(|p| p.name.eq_ignore_ascii_case(n));
    let mut n = name.to_string();
    let mut k = 2;
    while taken(&n) {
        n = format!("{name} {k}");
        k += 1;
    }
    n
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A right hand with its fingers along +Z, palm down (-Y), a little bent.
    pub(crate) fn hand() -> Hand {
        let mut h = Hand { pos: vec![[0.0; 3]; BONES], rot: vec![[0.0, 0.0, 0.0, 1.0]; BONES] };
        h.pos[1] = [0.01, 0.02, -0.08];
        h.rot[1] = (Quat::from_rotation_y(0.2) * Quat::from_rotation_z(0.3)).to_array();
        h.pos[0] = [0.0, 0.0, 0.05];
        for (f, x) in [(1usize, 0.03), (2, 0.01), (3, -0.01), (4, -0.03)] {
            let m = ROOTS[f] - 1;
            h.pos[m] = [x * 0.6, 0.0, 0.03];
            h.pos[m + 1] = [x * 0.4, 0.0, 0.06];
            h.pos[m + 2] = [0.0, 0.0, 0.04];
            h.pos[m + 3] = [0.0, 0.0, 0.025];
            h.pos[m + 4] = [0.0, 0.0, 0.02];
        }
        h.pos[2] = [0.03, -0.01, 0.03];
        h.rot[2] = Quat::from_rotation_y(0.7).to_array();
        h.pos[3] = [0.0, 0.0, 0.035];
        h.pos[4] = [0.0, 0.0, 0.033];
        h.pos[5] = [0.0, 0.0, 0.026];
        for f in 0..5 {
            (0..3).for_each(|j| h.set_bend(f, j, 10.0));
        }
        h
    }

    fn same(a: &[(Vec3, Quat)], b: &[(Vec3, Quat)], tol: f32) {
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            assert!((x.0 - y.0).length() < tol && x.1.angle_between(y.1) < 0.01, "bone {i}: {x:?} != {y:?}");
        }
    }

    fn data(h: &Hand) -> PoseData {
        PoseData { name: "t".into(), pos: h.pos.clone(), rot: h.rot.clone(), left_pos: None, left_rot: None }
    }

    #[test]
    fn a_copied_pose_is_the_hand_that_showed() {
        let d = data(&hand());
        let curl = [0.3, 0.8, -0.4, 1.0, 0.0];
        let c = CustomPose::from_shown(&d, curl, false);
        same(&c.right.world(), &gun_ref::hand_bones(&d, curl, false).0, 1e-5);
        // drawn from its own data with no curl on top, it is the same hand
        same(&gun_ref::hand_bones(&c.data(), [0.0; 5], false).0, &gun_ref::hand_bones(&d, curl, false).0, 1e-5);
        // a pose with a left hand of its own, shown as a left hand: that hand, mirrored
        let mut two = hand();
        two.set_bend(1, 0, 70.0);
        let left = two.mirrored();
        let d = PoseData { left_pos: Some(left.pos.clone()), left_rot: Some(left.rot.clone()), ..data(&hand()) };
        let c = CustomPose::from_shown(&d, [0.0; 5], true);
        same(&c.right.world(), &two.world(), 1e-5);
        let (b, mirror) = gun_ref::hand_bones(&c.data(), [0.0; 5], true);
        assert!(mirror);
        for (x, y) in b.iter().zip(&gun_ref::hand_bones(&d, [0.0; 5], true).0) {
            assert!((Vec3::new(-x.0.x, x.0.y, x.0.z) - y.0).length() < 1e-5);
        }
    }

    #[test]
    fn bends_and_spreads_read_back_and_stop_at_a_fingers_limits() {
        let mut h = hand();
        for f in 1..5 {
            for (j, b) in [(0, 40.0), (1, 90.0), (2, 30.0)] {
                h.set_bend(f, j, b);
                assert!((h.bend(f, j) - b).abs() < 0.01);
            }
            h.set_spread(f, -12.0);
            assert!((h.spread(f) + 12.0).abs() < 0.05 && (h.bend(f, 0) - 40.0).abs() < 0.05, "{} {}", h.spread(f), h.bend(f, 0));
            h.set_bend(f, 1, 500.0);
            assert!(h.bend(f, 1) < 113.0);
            h.set_bend(f, 1, -90.0);
            assert!(h.bend(f, 1) > -6.0, "fingers don't bend backwards");
        }
    }

    #[test]
    fn a_dragged_fingertip_reaches_the_mouse_and_only_that_finger_moves() {
        let h = hand();
        let w = h.world();
        for f in 0..5 {
            let tip = ROOTS[f] + 3;
            // where the tip would be with other bends: a place it can reach
            let goal = h.bent(f, [if f == 0 { 0.0 } else { -6.0 }, 35.0, 30.0, 15.0]);
            let p = goal.world()[tip].0;
            // seen from the side and from above
            for eye in [Vec3::new(0.6, 0.1, 0.0), Vec3::new(0.05, 0.7, 0.1)] {
                let got = h.drag(tip, eye, p - eye);
                let g = got.world();
                let d = (p - eye).normalize();
                let v = g[tip].0 - eye;
                assert!((v - d * v.dot(d)).length() < 0.002, "finger {f} is {} m off the mouse", (v - d * v.dot(d)).length());
                for i in (0..BONES).filter(|i| finger_of(*i) != Some(f)) {
                    assert!((g[i].0 - w[i].0).length() < 1e-6);
                }
            }
            // a middle joint: the tip's own bend stays
            let mid = ROOTS[f] + 1;
            let q = goal.world()[mid].0;
            let got = h.drag(mid, Vec3::new(0.6, 0.1, 0.0), q - Vec3::new(0.6, 0.1, 0.0));
            assert!((got.bend(f, 2) - h.bend(f, 2)).abs() < 0.01 && (got.bend(f, 1) - h.bend(f, 1)).abs() < 0.01);
        }
        // out of reach: still a hand
        let far = h.drag(10, Vec3::new(5.0, 5.0, 5.0), Vec3::X);
        assert!(far.valid() && (0..3).all(|j| far.bend(1, j) < 113.0));
        // dots that aren't on a finger do nothing
        assert_eq!(h.drag(1, Vec3::ZERO, Vec3::X), h);
    }

    #[test]
    fn the_whole_hand_moves_and_turns_in_the_map() {
        let h = hand();
        for mirror in [false, true] {
            let fr = Frame { at: Vec3::new(3.0, -2.0, 7.0), rot: Quat::from_rotation_x(0.6) * Quat::from_rotation_y(0.4), mirror };
            let (q, pivot, by) = (Quat::from_rotation_y(0.7) * Quat::from_rotation_z(0.2), fr.palm(&h), Vec3::new(1.0, 2.0, -3.0));
            let m = fr.moved(&h, q, pivot, by);
            for (a, b) in h.world().iter().zip(&m.world()) {
                let want = pivot + q * (fr.to_map(a.0) - pivot) + by;
                assert!((fr.to_map(b.0) - want).length() < 1e-3, "mirror {mirror}");
            }
            // the same hand seen from a grab turned another way
            let other = Frame { at: Vec3::new(1.0, 1.0, 2.0), rot: Quat::from_rotation_z(0.5) * Quat::from_rotation_x(-0.3), mirror };
            for (a, b) in h.world().iter().zip(&other.rebased(&h, &fr).world()) {
                assert!((fr.to_map(a.0) - other.to_map(b.0)).length() < 1e-3, "mirror {mirror}");
            }
            let p = Vec3::new(0.01, 0.05, -0.02);
            assert!((fr.from_map(fr.to_map(p)) - p).length() < 1e-6);
        }
    }

    #[test]
    fn a_saved_pose_sits_the_same_way_on_a_grab_turned_another_way() {
        let c = CustomPose { name: "x".into(), right: hand(), left: None };
        let (a, b) = (Quat::from_rotation_x(0.35), Quat::from_rotation_x(-0.2) * Quat::from_rotation_y(0.1));
        let there = c.lifted(Some(a)).placed(Some(b));
        for (x, y) in c.right.world().iter().zip(&there.right.world()) {
            assert!((a * x.0 - b * y.0).length() < 1e-5);
        }
        // arrow to arrow: exactly the same pose
        same(&c.lifted(None).placed(None).right.world(), &c.right.world(), 1e-6);
    }

    /// A box around `c` as triangles.
    fn block(c: Vec3, half: Vec3) -> Vec<[Vec3; 3]> {
        let mut m = crate::mesh::TriMesh::default();
        m.add_box(c - half, c + half);
        m.tris.iter().map(|t| t.map(|i| m.pos[i as usize])).collect()
    }

    #[test]
    fn fingers_close_until_they_touch() {
        let mut h = hand();
        h.pos[1] = [0.0, 0.0, 0.0];
        h.rot[1] = [0.0, 0.0, 0.0, 1.0];
        let w = h.world();
        for mirror in [false, true] {
            let fr = Frame { at: Vec3::ZERO, rot: Quat::IDENTITY, mirror };
            // a 3 cm thick bar across the palm side of the fingers
            let bar = block(Vec3::new(0.0, -2.6, 11.0), Vec3::new(9.0, 1.5, 1.5));
            let t = Touch::new(bar.iter().copied(), fr.palm(&h), 30.0);
            let (g, done) = wrap(&h, &fr, &t, [false, true, true, true, true]);
            assert_eq!(done, [Wrapped::Skipped, Wrapped::Touches, Wrapped::Touches, Wrapped::Touches, Wrapped::Touches]);
            for f in 1..5 {
                let parent = w[gun_ref::bone_parent(ROOTS[f]).unwrap()];
                assert!(touching(&g, f, parent, &fr, &t, 0.15).iter().filter(|x| **x).count() >= 2, "finger {f} wraps the bar");
                assert!(!touching(&g, f, parent, &fr, &t, -0.03).iter().any(|x| *x), "finger {f} is inside the bar");
                assert!(g.bend(f, 0) + g.bend(f, 1) + g.bend(f, 2) > 60.0);
            }
            same(&g.world()[2..6], &w[2..6], 1e-6);
        }
        let fr = Frame { at: Vec3::ZERO, rot: Quat::IDENTITY, mirror: false };
        // curled into a handle, with something else in front that a straight finger would reach: the handle
        let mut curled = h.clone();
        (1..5).for_each(|f| [35.0, 60.0, 30.0].into_iter().enumerate().for_each(|(j, b)| curled.set_bend(f, j, b)));
        let mut near = block(Vec3::new(0.0, -2.6, 11.0), Vec3::new(9.0, 1.5, 1.5));
        near.extend(block(Vec3::new(0.0, 0.0, 19.0), Vec3::new(9.0, 6.0, 1.0)));
        let t = Touch::new(near.into_iter(), fr.palm(&h), 30.0);
        let (g, done) = wrap(&curled, &fr, &t, [false, true, true, true, true]);
        assert_eq!(done[1..], [Wrapped::Touches; 4]);
        assert!((1..5).all(|f| g.bend(f, 0) + g.bend(f, 1) + g.bend(f, 2) > 60.0), "still around the handle");
        // nothing in reach: the fingers stay
        let t = Touch::new(block(Vec3::new(0.0, -40.0, 0.0), Vec3::ONE).into_iter(), fr.palm(&h), 80.0);
        let (g, done) = wrap(&h, &fr, &t, [true; 5]);
        assert!(done.iter().all(|d| *d == Wrapped::Air) && g == h);
        // the hand inside the model: said so, not mangled
        let t = Touch::new(block(Vec3::new(0.0, 0.0, 13.0), Vec3::new(9.0, 0.5, 1.0)).into_iter(), fr.palm(&h), 80.0);
        let (g, done) = wrap(&h, &fr, &t, [false, true, true, true, true]);
        assert!(done[1..].iter().all(|d| *d == Wrapped::Inside) && g == h);
    }

    #[test]
    fn saved_poses_come_back_rename_and_go() {
        let mut p = CustomPose { name: "Ruger handguard: C-clamp!".into(), right: hand(), left: Some(hand().mirrored()) };
        save(&p).unwrap();
        assert_eq!(library().iter().find(|x| x.name == p.name), Some(&p));
        assert_eq!(free_name(&p.name), format!("{} 2", p.name));
        // saved again: one pose, the new one
        p.right.set_bend(2, 0, 60.0);
        save(&p).unwrap();
        assert_eq!(library().iter().filter(|x| x.name == p.name).collect::<Vec<_>>(), vec![&p]);
        rename(&p.name, "Clamp").unwrap();
        assert!(library().iter().any(|x| x.name == "Clamp") && !library().iter().any(|x| x.name == p.name));
        save(&CustomPose { name: "Other".into(), ..p.clone() }).unwrap();
        assert!(rename("Other", "clamp").is_err(), "no two poses of one name");
        delete("Clamp").unwrap();
        delete("Other").unwrap();
        assert!(!library().iter().any(|x| x.name == "Clamp"));
        assert!(save(&CustomPose { name: "  ".into(), ..p }).is_err());
    }

    #[test]
    fn a_pack_gets_both_hands_bones() {
        let mut hp = HandPose { base: "AK_Foregrip".into(), curl: [0.2; 5], ..HandPose::default() };
        let v = pose_json(&hp);
        assert!(v.get("right").is_none() && v["curl"][0].as_f64().unwrap() > 0.1, "a game pose goes by name");
        hp.custom = Some(CustomPose { name: "mine".into(), right: hand(), left: None });
        let v = pose_json(&hp);
        assert_eq!(v["curl"], json!([0.0, 0.0, 0.0, 0.0, 0.0]), "the curls are in the bones already");
        for side in ["right", "left"] {
            assert_eq!(v[side]["pos"].as_array().unwrap().len(), 26);
            assert!(v[side]["rot"].as_array().unwrap().iter().all(|q| q.as_array().unwrap().len() == 4));
        }
        assert_eq!(v["left"]["pos"][1][0].as_f64().unwrap(), -v["right"]["pos"][1][0].as_f64().unwrap());
        // in the map file, and from maps without one
        let back: HandPose = serde_json::from_str(&serde_json::to_string(&hp).unwrap()).unwrap();
        assert_eq!(back, hp);
        let old: HandPose = serde_json::from_str(r#"{"base":"","curl":[0,0,0,0,0],"trigger_finger":true,"hand":"both"}"#).unwrap();
        assert_eq!(old.custom, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("custom"));
        // damaged bones in a file never reach a pack
        hp.custom.as_mut().unwrap().right.pos.pop();
        assert!(pose_json(&hp).get("right").is_none());
    }
}
