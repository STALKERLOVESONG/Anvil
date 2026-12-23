//! Autodesk FBX reading (binary 7.x, as Blender, Maya and 3ds Max write it,
//! and ASCII 7.x) into the parts of a scene: one part per model node, with
//! its world transform, its mesh (every material slot, UV0 and UV1, embedded
//! or referenced textures) and its light. `scene_import` turns the parts into
//! Anvil objects.
//!
//! The file's axes (GlobalSettings UpAxis / FrontAxis / CoordAxis) and units
//! (UnitScaleFactor, centimeters per file unit) are read, so a Blender export
//! with any axis setting lands Y up, in meters.

use crate::mesh::TriMesh;
use crate::scene_import::{Part, PartLight, Scene};
use glam::{DVec3, Mat4, Vec2, Vec3};
use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Polygons beyond this many triangles in one file are refused (a map, not a scan).
const MAX_TRIS: usize = 6_000_000;
/// Arrays longer than this are treated as a broken file.
const MAX_ARRAY: usize = 200_000_000;

// ---------------------------------------------------------------------------
// The node tree
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum Prop {
    I(i64),
    F(f64),
    S(String),
    R(Vec<u8>),
    Ai(Vec<i64>),
    Af(Vec<f64>),
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub props: Vec<Prop>,
    pub children: Vec<Node>,
}

impl Node {
    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// The first property of child `name` as a string.
    fn str_of(&self, name: &str) -> Option<&str> {
        match self.child(name)?.props.first()? {
            Prop::S(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn floats_of(&self, name: &str) -> Vec<f64> {
        self.child(name).and_then(|c| c.props.first()).map(prop_floats).unwrap_or_default()
    }

    fn ints_of(&self, name: &str) -> Vec<i64> {
        self.child(name).and_then(|c| c.props.first()).map(prop_ints).unwrap_or_default()
    }

    fn id(&self) -> Option<i64> {
        match self.props.first()? {
            Prop::I(i) => Some(*i),
            _ => None,
        }
    }

    /// The object's own name ("Cube" from "Cube\0\x01Model" or "Model::Cube").
    fn object_name(&self) -> String {
        match self.props.get(1) {
            Some(Prop::S(s)) => clean_name(s),
            _ => String::new(),
        }
    }

    fn sub_class(&self) -> &str {
        match self.props.get(2) {
            Some(Prop::S(s)) => s.as_str(),
            _ => "",
        }
    }

    /// Properties70 value(s) of `name` (the values after the four header strings).
    fn p70(&self, name: &str) -> Option<&[Prop]> {
        let p = self.child("Properties70").or_else(|| self.child("Properties60"))?;
        p.children.iter().find(|c| matches!(c.props.first(), Some(Prop::S(s)) if s == name)).map(|c| if c.props.len() > 4 { &c.props[4..] } else { &c.props[c.props.len().min(1)..] })
    }

    fn p70_f(&self, name: &str) -> Option<f64> {
        self.p70(name)?.first().and_then(prop_f)
    }

    fn p70_v3(&self, name: &str) -> Option<DVec3> {
        let v = self.p70(name)?;
        (v.len() >= 3).then(|| DVec3::new(prop_f(&v[0]).unwrap_or(0.0), prop_f(&v[1]).unwrap_or(0.0), prop_f(&v[2]).unwrap_or(0.0)))
    }
}

fn prop_f(p: &Prop) -> Option<f64> {
    match p {
        Prop::I(i) => Some(*i as f64),
        Prop::F(f) => Some(*f),
        _ => None,
    }
}

fn prop_floats(p: &Prop) -> Vec<f64> {
    match p {
        Prop::Af(v) => v.clone(),
        Prop::Ai(v) => v.iter().map(|x| *x as f64).collect(),
        Prop::F(f) => vec![*f],
        Prop::I(i) => vec![*i as f64],
        _ => Vec::new(),
    }
}

fn prop_ints(p: &Prop) -> Vec<i64> {
    match p {
        Prop::Ai(v) => v.clone(),
        Prop::Af(v) => v.iter().map(|x| *x as i64).collect(),
        Prop::I(i) => vec![*i],
        _ => Vec::new(),
    }
}

/// "Cube\0\x01Model" (binary) or "Model::Cube" (ASCII) -> "Cube".
fn clean_name(s: &str) -> String {
    if let Some((a, _)) = s.split_once("\u{0}\u{1}") {
        return a.to_string();
    }
    match s.split_once("::") {
        Some((_, b)) => b.to_string(),
        None => s.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Binary
// ---------------------------------------------------------------------------

const MAGIC: &[u8] = b"Kaydara FBX Binary  \0";

struct Rd<'a> {
    b: &'a [u8],
    off: usize,
}

impl Rd<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8], String> {
        let s = self.b.get(self.off..self.off.checked_add(n).ok_or("bad length")?).ok_or("the file ends early (damaged FBX?)")?;
        self.off += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.bytes(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
}

pub fn parse_binary(b: &[u8]) -> Result<(u32, Vec<Node>), String> {
    if !b.starts_with(MAGIC) || b.len() < 27 {
        return Err("not a binary FBX".into());
    }
    let version = u32::from_le_bytes(b[23..27].try_into().unwrap());
    let wide = version >= 7500;
    let mut r = Rd { b, off: 27 };
    let mut top = Vec::new();
    while r.off < b.len() {
        match read_node(&mut r, wide, 0)? {
            Some(n) => top.push(n),
            None => break,
        }
    }
    Ok((version, top))
}

fn read_node(r: &mut Rd, wide: bool, depth: u32) -> Result<Option<Node>, String> {
    if depth > 64 {
        return Err("FBX nodes nest too deep".into());
    }
    let (end, nprops, plen) = if wide { (r.u64()? as usize, r.u64()? as usize, r.u64()? as usize) } else { (r.u32()? as usize, r.u32()? as usize, r.u32()? as usize) };
    let nlen = r.u8()? as usize;
    if end == 0 {
        return Ok(None); // the null record that closes a list
    }
    if end > r.b.len() || end < r.off {
        return Err("a node runs past the end of the file (damaged FBX?)".into());
    }
    let name = String::from_utf8_lossy(r.bytes(nlen)?).to_string();
    let pstart = r.off;
    let mut props = Vec::with_capacity(nprops.min(64));
    for _ in 0..nprops {
        props.push(read_prop(r)?);
    }
    r.off = pstart + plen;
    let mut children = Vec::new();
    while r.off < end {
        match read_node(r, wide, depth + 1)? {
            Some(c) => children.push(c),
            None => break,
        }
    }
    r.off = end;
    Ok(Some(Node { name, props, children }))
}

fn read_prop(r: &mut Rd) -> Result<Prop, String> {
    let t = r.u8()?;
    Ok(match t {
        b'Y' => Prop::I(i16::from_le_bytes(r.bytes(2)?.try_into().unwrap()) as i64),
        b'C' => Prop::I(r.u8()? as i64),
        b'I' => Prop::I(r.u32()? as i32 as i64),
        b'L' => Prop::I(r.u64()? as i64),
        b'F' => Prop::F(f32::from_le_bytes(r.bytes(4)?.try_into().unwrap()) as f64),
        b'D' => Prop::F(f64::from_le_bytes(r.bytes(8)?.try_into().unwrap())),
        b'S' => {
            let n = r.u32()? as usize;
            Prop::S(String::from_utf8_lossy(r.bytes(n)?).to_string())
        }
        b'R' => {
            let n = r.u32()? as usize;
            Prop::R(r.bytes(n)?.to_vec())
        }
        b'f' | b'd' | b'i' | b'l' | b'b' | b'c' => {
            let len = r.u32()? as usize;
            let enc = r.u32()?;
            let clen = r.u32()? as usize;
            let raw = r.bytes(clen)?;
            let size = match t {
                b'd' | b'l' => 8,
                b'f' | b'i' => 4,
                _ => 1,
            };
            if len > MAX_ARRAY {
                return Err("an FBX array is too large".into());
            }
            let data: Vec<u8> = if enc == 1 {
                let mut out = Vec::with_capacity(len * size);
                flate2::read::ZlibDecoder::new(raw).take((len * size) as u64).read_to_end(&mut out).map_err(|e| format!("compressed FBX data: {e}"))?;
                out
            } else {
                raw.to_vec()
            };
            if data.len() < len * size {
                return Err("an FBX array is shorter than it says".into());
            }
            let ch = data.chunks_exact(size).take(len);
            match t {
                b'd' => Prop::Af(ch.map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect()),
                b'f' => Prop::Af(ch.map(|c| f32::from_le_bytes(c.try_into().unwrap()) as f64).collect()),
                b'l' => Prop::Ai(ch.map(|c| i64::from_le_bytes(c.try_into().unwrap())).collect()),
                b'i' => Prop::Ai(ch.map(|c| i32::from_le_bytes(c.try_into().unwrap()) as i64).collect()),
                _ => Prop::Ai(ch.map(|c| c[0] as i64).collect()),
            }
        }
        _ => return Err(format!("unknown FBX property type '{}'", t as char)),
    })
}

// ---------------------------------------------------------------------------
// ASCII
// ---------------------------------------------------------------------------

struct Ascii<'a> {
    s: &'a [u8],
    i: usize,
}

impl Ascii<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    /// Spaces and tabs (and newlines too when `nl`), plus ; comments.
    fn skip(&mut self, nl: bool) {
        while let Some(c) = self.peek() {
            match c {
                b' ' | b'\t' | b'\r' => self.i += 1,
                b'\n' if nl => self.i += 1,
                b';' => {
                    while self.peek().is_some_and(|c| c != b'\n') {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
    }

    fn word(&mut self) -> String {
        let st = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'|' | b'-' | b'+' | b'.')) {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[st..self.i]).to_string()
    }

    fn node(&mut self, depth: u32) -> Result<Node, String> {
        if depth > 64 {
            return Err("FBX nodes nest too deep".into());
        }
        let name = self.word();
        if name.is_empty() || self.peek() != Some(b':') {
            return Err(format!("ASCII FBX: expected a node name near byte {}", self.i));
        }
        self.i += 1;
        let mut n = Node { name, ..Default::default() };
        loop {
            self.skip(false);
            match self.peek() {
                None | Some(b'\n') | Some(b'}') => return Ok(n),
                Some(b'{') => {
                    self.i += 1;
                    loop {
                        self.skip(true);
                        match self.peek() {
                            Some(b'}') => {
                                self.i += 1;
                                return Ok(n);
                            }
                            None => return Ok(n),
                            _ => n.children.push(self.node(depth + 1)?),
                        }
                    }
                }
                Some(b',') => {
                    self.i += 1;
                    self.skip(true);
                }
                Some(b'"') => {
                    self.i += 1;
                    let st = self.i;
                    while self.peek().is_some_and(|c| c != b'"') {
                        self.i += 1;
                    }
                    n.props.push(Prop::S(String::from_utf8_lossy(&self.s[st..self.i]).to_string()));
                    self.i += 1;
                }
                Some(b'*') => {
                    // *N { a: 1,2,3 }
                    self.i += 1;
                    let _count = self.word();
                    self.skip(true);
                    if self.peek() != Some(b'{') {
                        return Err("ASCII FBX: bad array".into());
                    }
                    self.i += 1;
                    self.skip(true);
                    let _a = self.word();
                    if self.peek() == Some(b':') {
                        self.i += 1;
                    }
                    let mut vals: Vec<&str> = Vec::new();
                    let st = self.i;
                    while self.peek().is_some_and(|c| c != b'}') {
                        self.i += 1;
                    }
                    let body = std::str::from_utf8(&self.s[st..self.i]).map_err(|_| "ASCII FBX: bad text")?;
                    self.i += 1;
                    vals.extend(body.split([',', '\n', '\r', ' ', '\t']).map(str::trim).filter(|v| !v.is_empty()));
                    if vals.iter().all(|v| v.parse::<i64>().is_ok()) {
                        n.props.push(Prop::Ai(vals.iter().filter_map(|v| v.parse().ok()).collect()));
                    } else {
                        n.props.push(Prop::Af(vals.iter().map(|v| v.parse().unwrap_or(0.0)).collect()));
                    }
                }
                Some(_) => {
                    let w = self.word();
                    if w.is_empty() {
                        self.i += 1; // something odd: step over it
                        continue;
                    }
                    if let Ok(i) = w.parse::<i64>() {
                        n.props.push(Prop::I(i));
                    } else if let Ok(f) = w.parse::<f64>() {
                        n.props.push(Prop::F(f));
                    } else {
                        n.props.push(Prop::S(w)); // T, Y, N, W...
                    }
                }
            }
        }
    }
}

pub fn parse_ascii(text: &[u8]) -> Result<Vec<Node>, String> {
    let mut a = Ascii { s: text, i: 0 };
    let mut out = Vec::new();
    loop {
        a.skip(true);
        if a.peek().is_none() {
            break;
        }
        out.push(a.node(0)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Scene
// ---------------------------------------------------------------------------

fn euler(deg: DVec3, order: i64) -> Mat4 {
    let (x, y, z) = (Mat4::from_rotation_x(deg.x.to_radians() as f32), Mat4::from_rotation_y(deg.y.to_radians() as f32), Mat4::from_rotation_z(deg.z.to_radians() as f32));
    // eEulerXYZ = rotate about X first, then Y, then Z
    match order {
        1 => y * z * x, // XZY
        2 => x * z * y, // YZX
        3 => z * x * y, // YXZ
        4 => y * x * z, // ZXY
        5 => x * y * z, // ZYX
        _ => z * y * x, // XYZ (and spheric)
    }
}

fn v3f(v: DVec3) -> Vec3 {
    v.as_vec3()
}

/// The model's transform relative to its parent (FBX's full pivot formula).
fn local_matrix(m: &Node) -> Mat4 {
    let g = |k: &str, d: f64| m.p70_v3(k).unwrap_or(DVec3::splat(d));
    let order = m.p70_f("RotationOrder").unwrap_or(0.0) as i64;
    let t = Mat4::from_translation(v3f(g("Lcl Translation", 0.0)));
    let r = euler(g("Lcl Rotation", 0.0), order);
    let s = Mat4::from_scale(v3f(g("Lcl Scaling", 1.0)));
    let roff = Mat4::from_translation(v3f(g("RotationOffset", 0.0)));
    let rp = Mat4::from_translation(v3f(g("RotationPivot", 0.0)));
    let pre = euler(g("PreRotation", 0.0), 0);
    let post = euler(g("PostRotation", 0.0), 0);
    let soff = Mat4::from_translation(v3f(g("ScalingOffset", 0.0)));
    let sp = Mat4::from_translation(v3f(g("ScalingPivot", 0.0)));
    t * roff * rp * pre * r * post.inverse() * rp.inverse() * soff * sp * s * sp.inverse()
}

/// The mesh-only offset (3ds Max's object offset), not inherited by children.
fn geometric_matrix(m: &Node) -> Mat4 {
    let g = |k: &str, d: f64| m.p70_v3(k).unwrap_or(DVec3::splat(d));
    Mat4::from_translation(v3f(g("GeometricTranslation", 0.0))) * euler(g("GeometricRotation", 0.0), 0) * Mat4::from_scale(v3f(g("GeometricScaling", 1.0)))
}

/// File axes -> Y up, right-handed (X right, Y up, Z toward the viewer).
fn axis_matrix(gs: Option<&Node>) -> Mat4 {
    let Some(gs) = gs else { return Mat4::IDENTITY };
    let gi = |k: &str, d: f64| gs.p70_f(k).unwrap_or(d) as i64;
    let (ua, us) = (gi("UpAxis", 1.0).clamp(0, 2) as usize, gi("UpAxisSign", 1.0).signum() as f32);
    let (fa, fs) = (gi("FrontAxis", 2.0).clamp(0, 2) as usize, gi("FrontAxisSign", 1.0).signum() as f32);
    let (ca, cs) = (gi("CoordAxis", 0.0).clamp(0, 2) as usize, gi("CoordAxisSign", 1.0).signum() as f32);
    if ua == fa || ua == ca || fa == ca {
        return Mat4::IDENTITY;
    }
    let row = |axis: usize, sign: f32| {
        let mut r = [0.0f32; 3];
        r[axis] = if sign == 0.0 { 1.0 } else { sign };
        r
    };
    let (x, y, mut z) = (row(ca, cs), row(ua, us), row(fa, fs));
    let m3 = glam::Mat3::from_cols_array(&[x[0], y[0], z[0], x[1], y[1], z[1], x[2], y[2], z[2]]);
    if m3.determinant() < 0.0 {
        z = z.map(|c| -c); // keep it right-handed (FBX data always is)
        return Mat4::from_mat3(glam::Mat3::from_cols_array(&[x[0], y[0], z[0], x[1], y[1], z[1], x[2], y[2], z[2]]));
    }
    Mat4::from_mat3(m3)
}

/// Which slot a texture feeds, by the material property it is connected to.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Color,
    Normal,
    Bump,
    Rough,
    Metal,
    Alpha,
}

fn slot_of(prop: &str) -> Option<Slot> {
    let p = prop.to_ascii_lowercase();
    Some(if p.contains("diffusecolor") || p == "diffuse" || p.contains("basecolor") || p.contains("base_color") || p.contains("albedo") {
        Slot::Color
    } else if p.contains("normalmap") || p.contains("normalcamera") || p.contains("normal_camera") {
        Slot::Normal
    } else if p == "bump" {
        Slot::Bump
    } else if p.contains("shininess") || p.contains("roughness") || p.contains("glossiness") {
        Slot::Rough
    } else if p.contains("reflectionfactor") || p.contains("metalness") || p.contains("metallic") {
        Slot::Metal
    } else if p.contains("transparen") || p.contains("opacity") {
        Slot::Alpha
    } else {
        return None;
    })
}

struct Ctx<'a> {
    dir: PathBuf,
    path: String,
    cache: PathBuf,
    objects: HashMap<i64, &'a Node>,
    /// child id -> [(parent id, property name)]
    parents: HashMap<i64, Vec<(i64, String)>>,
    /// parent id -> [(child id, property name)], in file order
    kids: HashMap<i64, Vec<(i64, String)>>,
    blender: bool,
    /// Embedded pictures by lowercase file name (a Video with Content), for
    /// textures whose own Video is only a reference to the same file.
    embedded: HashMap<String, &'a Node>,
    /// The .fbx's file stem (Autodesk tools extract embedded media to `<stem>.fbm`).
    stem: String,
    /// How many materials the file has.
    material_count: usize,
    /// Pictures in the folders around the .fbx (read once, when needed).
    nearby: std::cell::OnceCell<Vec<PathBuf>>,
    /// Pictures the file names that weren't found.
    missing: std::cell::RefCell<Vec<String>>,
    /// Picture files used (not the embedded ones).
    pictures: std::cell::RefCell<Vec<String>>,
}

impl Ctx<'_> {
    fn kids_of(&self, id: i64, class: &str) -> Vec<(&Node, &str)> {
        self.kids.get(&id).into_iter().flatten().filter_map(|(c, p)| self.objects.get(c).filter(|n| n.name == class).map(|n| (*n, p.as_str()))).collect()
    }

    /// A Video's embedded picture saved to the cache ("" = none / unreadable).
    fn save_video(&self, video: &Node) -> String {
        match video_bytes(video) {
            Some(bytes) => crate::gltf::save_embedded_any(&bytes, &self.path, video.id().unwrap_or(0) as u64, &self.cache),
            None => String::new(),
        }
    }

    /// A Texture node -> an image file (embedded pictures are saved to the cache).
    fn texture_file(&self, tex: &Node) -> String {
        let tid = tex.id().unwrap_or(0);
        for (video, _) in self.kids_of(tid, "Video") {
            let f = self.save_video(video);
            if !f.is_empty() {
                return f;
            }
        }
        let mut names: Vec<String> = Vec::new();
        for k in ["RelativeFilename", "FileName", "Filename"] {
            if let Some(s) = tex.str_of(k) {
                names.push(s.to_string());
            }
        }
        for (video, _) in self.kids_of(tid, "Video") {
            for k in ["RelativeFilename", "Filename", "FileName"] {
                if let Some(s) = video.str_of(k) {
                    names.push(s.to_string());
                }
            }
        }
        // the same picture embedded once, under another Video node
        for n in &names {
            if let Some(v) = self.embedded.get(&file_key(n)) {
                let f = self.save_video(v);
                if !f.is_empty() {
                    return f;
                }
            }
        }
        self.used(self.find_image(&names))
    }

    /// Folders a model's pictures usually sit in: next to the .fbx, a textures
    /// folder beside or above it (Sketchfab's source/ + textures/ layout).
    fn picture_dirs(&self) -> Vec<PathBuf> {
        vec![
            self.dir.clone(),
            self.dir.join("textures"),
            self.dir.join("Textures"),
            self.dir.join("..").join("textures"),
            self.dir.join("..").join("Textures"),
            self.dir.join(format!("{}.fbm", self.stem)),
        ]
    }

    /// Pictures for a material that links none: files named after it
    /// ("Ruger_Base_color.png" for "Ruger", "DefaultMaterial_Normal.png"), or,
    /// when the file has a single material, the one base color picture around.
    /// Returns (color, normal).
    fn pictures_by_name(&self, material: &str) -> (String, String) {
        let files = self.nearby.get_or_init(|| {
            let mut v: Vec<PathBuf> = Vec::new();
            // "textures" and "Textures" are one folder on Windows: list each picture once
            let mut seen = std::collections::HashSet::new();
            for d in self.picture_dirs() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten().take(500) {
                    let p = e.path();
                    let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
                    if p.is_file()
                        && matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "tga" | "bmp")
                        && seen.insert(std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone()).to_string_lossy().to_ascii_lowercase())
                    {
                        v.push(p);
                    }
                }
            }
            v
        });
        let stem = |p: &PathBuf| p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase().replace([' ', '-', '.'], "_");
        let is_color = |s: &str| ["basecolor", "base_color", "albedo", "diffuse", "_diff", "_color", "_col"].iter().any(|t| s.contains(t)) && !s.contains("normal");
        let is_normal = |s: &str| s.contains("normal") || s.ends_with("_nrm") || s.ends_with("_n") || s.contains("_nrm_");
        let m = material.trim().to_ascii_lowercase().replace([' ', '-', '.'], "_");
        let named = |s: &str| !m.is_empty() && (s.starts_with(&format!("{m}_")) || s.contains(&format!("_{m}_")));
        let pick = |want: &dyn Fn(&str) -> bool, by_name: bool| files.iter().find(|p| want(&stem(p)) && (!by_name || named(&stem(p)))).map(|p| p.to_string_lossy().to_string());
        let mut color = pick(&is_color, true);
        let mut normal = pick(&is_normal, true);
        if color.is_none() && self.material_count <= 1 {
            // only from a textures folder: a loose picture beside the model could be anything
            let in_tex_dir =
                |p: &PathBuf| p.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("textures") || n.to_ascii_lowercase().ends_with(".fbm"));
            let colors: Vec<&PathBuf> = files.iter().filter(|p| in_tex_dir(p) && is_color(&stem(p))).collect();
            if colors.len() == 1 {
                color = Some(colors[0].to_string_lossy().to_string());
                let normals: Vec<&PathBuf> = files.iter().filter(|p| in_tex_dir(p) && is_normal(&stem(p))).collect();
                if normals.len() == 1 {
                    normal = Some(normals[0].to_string_lossy().to_string());
                }
            }
        }
        match color {
            Some(c) => (c, normal.unwrap_or_default()),
            None => (String::new(), String::new()),
        }
    }

    /// Notes a picture file the model uses.
    fn used(&self, p: String) -> String {
        let mut all = self.pictures.borrow_mut();
        if !p.is_empty() && !all.contains(&p) {
            all.push(p.clone());
        }
        p
    }

    /// The first of `names` that exists: as written (relative to the .fbx, or
    /// absolute), else the file name next to the .fbx or in a textures folder.
    fn find_image(&self, names: &[String]) -> String {
        let ok = |p: &Path| p.is_file() && !crate::texture::is_network_path(&p.to_string_lossy());
        for n in names.iter().map(|n| n.trim().replace('\\', "/")).filter(|n| !n.is_empty()) {
            let p = Path::new(&n);
            let full = if p.is_absolute() { p.to_path_buf() } else { self.dir.join(p) };
            if ok(&full) {
                return full.to_string_lossy().to_string();
            }
        }
        // the file name in the usual places: next to the .fbx, a textures folder
        // (Sketchfab's source/ + textures/ layout), the .fbm folder Autodesk
        // tools extract embedded media to; then the same name as another format
        let dirs = [
            self.dir.clone(),
            self.dir.join("textures"),
            self.dir.join("Textures"),
            self.dir.join("..").join("textures"),
            self.dir.join("..").join("Textures"),
            self.dir.join(format!("{}.fbm", self.stem)),
            self.dir.join("..").join("source").join(format!("{}.fbm", self.stem)),
        ];
        for n in names.iter().map(|n| n.trim().replace('\\', "/")) {
            let Some(file) = Path::new(&n).file_name() else { continue };
            for d in &dirs {
                let p = d.join(file);
                if ok(&p) {
                    return p.to_string_lossy().to_string();
                }
            }
        }
        for n in names.iter().map(|n| n.trim().replace('\\', "/")) {
            let Some(stem) = Path::new(&n).file_stem().and_then(|s| s.to_str()) else { continue };
            for d in &dirs {
                for ext in ["png", "jpg", "jpeg", "tga", "bmp"] {
                    let p = d.join(format!("{stem}.{ext}"));
                    if ok(&p) {
                        return p.to_string_lossy().to_string();
                    }
                }
            }
        }
        if let Some(n) = names.iter().find(|n| !n.trim().is_empty()) {
            let mut m = self.missing.borrow_mut();
            if !m.contains(n) {
                m.push(n.clone());
            }
        }
        String::new()
    }
}

/// A Video node's embedded picture: raw bytes in binary files, base64 text
/// (possibly split over several strings) in ASCII ones.
pub(crate) fn video_bytes(video: &Node) -> Option<std::borrow::Cow<'_, [u8]>> {
    let c = video.child("Content")?;
    match c.props.first()? {
        Prop::R(b) if !b.is_empty() => Some(std::borrow::Cow::Borrowed(b.as_slice())),
        Prop::S(_) => {
            let text: String = c.props.iter().filter_map(|p| if let Prop::S(s) = p { Some(s.trim()) } else { None }).collect();
            (!text.is_empty()).then(|| crate::team::b64_decode(&text)).flatten().filter(|b| !b.is_empty()).map(std::borrow::Cow::Owned)
        }
        _ => None,
    }
}

/// "C:\\x\\Wood.PNG" -> "wood.png" (how embedded pictures are matched up).
fn file_key(name: &str) -> String {
    let n = name.trim().replace('\\', "/");
    Path::new(&n).file_name().and_then(|f| f.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// A material's look, read from its properties and connected textures.
#[derive(Clone)]
struct Look {
    image: String,
    normal: String,
    mr: String,
    metal: f32,
    rough: f32,
    alpha: u8,
    color: [f32; 3],
    name: String,
}

fn material_look(cx: &Ctx, mat: &Node) -> Look {
    let mid = mat.id().unwrap_or(0);
    let mut l = Look { image: String::new(), normal: String::new(), mr: String::new(), metal: 0.0, rough: 0.85, alpha: 0, color: [0.8; 3], name: mat.object_name() };
    if let Some(c) = mat.p70_v3("DiffuseColor").or_else(|| mat.p70_v3("Diffuse")).or_else(|| mat.p70_v3("Maya|baseColor")) {
        l.color = [c.x as f32, c.y as f32, c.z as f32].map(|v| v.clamp(0.0, 1.0));
    }
    // Blender writes roughness as Shininess = (1 - roughness) * 10 and metal as ReflectionFactor
    if cx.blender {
        if let Some(s) = mat.p70_f("Shininess").or_else(|| mat.p70_f("ShininessExponent")) {
            l.rough = (1.0 - s as f32 / 10.0).clamp(0.02, 1.0);
        }
        if let Some(m) = mat.p70_f("ReflectionFactor") {
            l.metal = (m as f32).clamp(0.0, 1.0);
        }
    } else if let Some(s) = mat.p70_f("ShininessExponent").or_else(|| mat.p70_f("Shininess")) {
        l.rough = ((2.0 / (s.max(0.0) + 2.0)).sqrt() as f32).clamp(0.05, 1.0);
    }
    let opacity = mat.p70_f("Opacity").map(|o| o as f32).or_else(|| mat.p70_f("TransparencyFactor").map(|t| 1.0 - t as f32)).unwrap_or(1.0);
    if opacity < 0.999 && opacity > 0.0 {
        l.alpha = 2;
    }
    let (mut rough_map, mut metal_map, mut bump) = (String::new(), String::new(), String::new());
    for (tex, prop) in cx.kids_of(mid, "Texture") {
        let Some(slot) = slot_of(prop) else { continue };
        let f = cx.texture_file(tex);
        if f.is_empty() {
            continue;
        }
        match slot {
            Slot::Color if l.image.is_empty() => l.image = f,
            Slot::Normal if l.normal.is_empty() => l.normal = f,
            Slot::Bump => bump = f,
            Slot::Rough => {
                rough_map = f;
                if prop.to_ascii_lowercase().contains("gloss") {
                    rough_map = crate::scene_import::inverted_gray(&rough_map, &cx.cache);
                }
            }
            Slot::Metal => metal_map = f,
            Slot::Alpha => l.alpha = l.alpha.max(1),
            _ => {}
        }
    }
    // no picture linked (Sketchfab "source" downloads, Substance exports):
    // pictures named after the material, next to the model
    if l.image.is_empty() {
        let (c, n) = cx.pictures_by_name(&l.name);
        let (c, n) = (cx.used(c), cx.used(n));
        if !c.is_empty() {
            l.image = c;
            if l.normal.is_empty() {
                l.normal = n;
            }
            l.color = [1.0; 3];
        }
    }
    // 3ds Max puts normal maps on Bump; a real bump (height) map isn't used
    if l.normal.is_empty() && !bump.is_empty() {
        let low = bump.to_ascii_lowercase();
        if low.contains("norm") || low.contains("_nrm") || low.contains("_n.") {
            l.normal = bump;
        }
    }
    if !rough_map.is_empty() || !metal_map.is_empty() {
        l.mr = crate::scene_import::packed_metal_rough(&rough_map, &metal_map, l.rough, l.metal, &cx.cache);
        if !l.mr.is_empty() {
            l.rough = 1.0;
            l.metal = 1.0;
        }
    }
    l
}

/// Layer element lookup: the data index for polygon-vertex `pv` (vertex `v`, polygon `poly`).
fn layer_index(mapping: &str, reference: &str, idx: &[i64], pv: usize, v: usize, poly: usize) -> Option<usize> {
    let direct = match mapping {
        "ByPolygonVertex" => pv,
        "ByVertice" | "ByVertex" | "ByControlPoint" => v,
        "ByPolygon" => poly,
        "AllSame" => 0,
        _ => pv,
    };
    if reference == "Direct" {
        Some(direct)
    } else {
        idx.get(direct).and_then(|i| usize::try_from(*i).ok())
    }
}

struct UvLayer {
    mapping: String,
    reference: String,
    data: Vec<f64>,
    index: Vec<i64>,
}

fn uv_layers(geo: &Node) -> Vec<(i64, String, UvLayer)> {
    let mut out: Vec<(i64, String, UvLayer)> = geo
        .children_named("LayerElementUV")
        .map(|l| {
            (
                l.id().unwrap_or(0),
                l.str_of("Name").unwrap_or("").to_string(),
                UvLayer {
                    mapping: l.str_of("MappingInformationType").unwrap_or("ByPolygonVertex").to_string(),
                    reference: l.str_of("ReferenceInformationType").unwrap_or("Direct").to_string(),
                    data: l.floats_of("UV"),
                    index: l.ints_of("UVIndex"),
                },
            )
        })
        .collect();
    out.sort_by_key(|l| l.0);
    out
}

fn uv_at(l: &UvLayer, pv: usize, v: usize, poly: usize) -> Vec2 {
    layer_index(&l.mapping, &l.reference, &l.index, pv, v, poly).and_then(|i| Some(Vec2::new(*l.data.get(i * 2)? as f32, *l.data.get(i * 2 + 1)? as f32))).unwrap_or(Vec2::ZERO)
}

/// The mesh's normals (its first normal layer).
fn normal_layer(geo: &Node) -> Option<UvLayer> {
    let l = geo.children_named("LayerElementNormal").min_by_key(|l| l.id().unwrap_or(0))?;
    Some(UvLayer {
        mapping: l.str_of("MappingInformationType").unwrap_or("ByPolygonVertex").to_string(),
        reference: l.str_of("ReferenceInformationType").unwrap_or("Direct").to_string(),
        data: l.floats_of("Normals"),
        index: l.ints_of("NormalsIndex"),
    })
}

fn normal_at(l: &UvLayer, pv: usize, v: usize, poly: usize) -> Vec3 {
    layer_index(&l.mapping, &l.reference, &l.index, pv, v, poly).and_then(|i| l.data.get(i * 3..i * 3 + 3)).map(|n| Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32)).unwrap_or(Vec3::ZERO)
}

/// One polygon -> triangles (indices into `ring`), following its own winding.
pub(crate) fn triangulate(pts: &[Vec3]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[0, 1, 2]];
    }
    // Newell normal
    let mut nrm = Vec3::ZERO;
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        nrm += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    let nrm = nrm.normalize_or_zero();
    let convex = nrm != Vec3::ZERO && (0..n).all(|i| (pts[(i + 1) % n] - pts[i]).cross(pts[(i + 2) % n] - pts[(i + 1) % n]).dot(nrm) >= -1e-9);
    if convex || nrm == Vec3::ZERO {
        if n == 4 {
            // the shorter diagonal makes the better pair of triangles
            if (pts[0] - pts[2]).length_squared() <= (pts[1] - pts[3]).length_squared() {
                return vec![[0, 1, 2], [0, 2, 3]];
            }
            return vec![[0, 1, 3], [1, 2, 3]];
        }
        return (1..n - 1).map(|i| [0, i, i + 1]).collect();
    }
    let (ax, ay) = if nrm.x.abs() > 0.9 { (Vec3::Y, Vec3::Z) } else { (Vec3::X, Vec3::Y) };
    let u = (ax - nrm * ax.dot(nrm)).normalize();
    let w = nrm.cross(u);
    let _ = ay;
    let flat: Vec<f64> = pts.iter().flat_map(|p| [p.dot(u) as f64, p.dot(w) as f64]).collect();
    match earcutr::earcut(&flat, &[], 2) {
        Ok(idx) if idx.len() >= 3 => idx
            .chunks_exact(3)
            .map(|t| {
                let (a, b, c) = (t[0], t[1], t[2]);
                // keep the polygon's own facing
                if (pts[b] - pts[a]).cross(pts[c] - pts[a]).dot(nrm) < 0.0 {
                    [a, c, b]
                } else {
                    [a, b, c]
                }
            })
            .collect(),
        _ => (1..n - 1).map(|i| [0, i, i + 1]).collect(),
    }
}

/// A Geometry node -> a mesh in the model's own space (geometric offset applied).
fn geometry_mesh(cx: &Ctx, geo: &Node, geo_m: Mat4, looks: &[Look], tri_budget: &mut usize) -> Result<TriMesh, String> {
    let verts = geo.floats_of("Vertices");
    let pvi = geo.ints_of("PolygonVertexIndex");
    let cp: Vec<Vec3> = verts.chunks_exact(3).map(|c| geo_m.transform_point3(Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32))).collect();
    let flip = geo_m.determinant() < 0.0;
    let uvs = uv_layers(geo);
    let normals = normal_layer(geo);
    // UV0 for pictures; UV1 (or the set named like "lightmap") for baked light
    let uv0 = uvs.first().map(|l| &l.2);
    let uv1 = uvs.iter().skip(1).find(|l| l.1.to_ascii_lowercase().contains("light")).or_else(|| uvs.get(1)).map(|l| &l.2);
    let mat_layer = geo.child("LayerElementMaterial");
    let mat_map = mat_layer.and_then(|l| l.str_of("MappingInformationType")).unwrap_or("AllSame").to_string();
    let mat_idx = mat_layer.map(|l| l.ints_of("Materials")).unwrap_or_default();

    let mut m = TriMesh::default();
    let mut weld: HashMap<[u32; 10], u32> = HashMap::new();
    let mut poly: Vec<(usize, usize)> = Vec::new(); // (control point, polygon-vertex index)
    let mut poly_no = 0usize;
    let mut any_uv1 = false;
    let _ = cx;
    for (pv, raw) in pvi.iter().enumerate() {
        let end = *raw < 0;
        let v = if end { !*raw } else { *raw } as usize;
        poly.push((v, pv));
        if !end {
            continue;
        }
        if poly.iter().all(|(v, _)| *v < cp.len()) && poly.len() >= 3 {
            let pts: Vec<Vec3> = poly.iter().map(|(v, _)| cp[*v]).collect();
            let slot = match mat_map.as_str() {
                "AllSame" => mat_idx.first().copied().unwrap_or(0),
                _ => mat_idx.get(poly_no).copied().unwrap_or(0),
            }
            .clamp(0, u16::MAX as i64 - 1) as u16;
            let corner: Vec<u32> = poly
                .iter()
                .map(|&(v, pvx)| {
                    let p = cp[v];
                    let t0 = uv0.map(|l| uv_at(l, pvx, v, poly_no)).unwrap_or(Vec2::ZERO);
                    let t1 = uv1.map(|l| uv_at(l, pvx, v, poly_no));
                    any_uv1 |= t1.is_some();
                    let t1 = t1.unwrap_or(Vec2::ZERO);
                    let nr = normals.as_ref().map(|l| crate::mesh::turn_normal(&geo_m, normal_at(l, pvx, v, poly_no))).unwrap_or(Vec3::ZERO);
                    let key = [p.x, p.y, p.z, t0.x, t0.y, t1.x, t1.y, nr.x, nr.y, nr.z].map(f32::to_bits);
                    *weld.entry(key).or_insert_with(|| {
                        m.pos.push(p);
                        // FBX UVs have v up; Anvil's pictures are v down
                        m.uv.push(Vec2::new(t0.x, 1.0 - t0.y));
                        m.uv2.push(t1);
                        m.normal.push(nr);
                        (m.pos.len() - 1) as u32
                    })
                })
                .collect();
            for t in triangulate(&pts) {
                let tri = [corner[t[0]], corner[t[1]], corner[t[2]]];
                m.tris.push(if flip { [tri[0], tri[2], tri[1]] } else { tri });
                m.tri_mat.push(slot);
            }
            *tri_budget += pts.len() - 2;
            if *tri_budget > MAX_TRIS {
                return Err("This file has too many polygons for a map (over 6 million triangles)".into());
            }
        }
        poly.clear();
        poly_no += 1;
    }
    if !any_uv1 {
        m.uv2.clear();
    }
    // material slots of this model
    for l in looks {
        m.materials.push(l.image.clone());
        m.material_normals.push(l.normal.clone());
        m.material_alpha.push(l.alpha);
        m.material_mr.push(l.mr.clone());
        m.material_metal.push(l.metal);
        m.material_rough.push(l.rough);
    }
    if looks.is_empty() {
        m.tri_mat.iter_mut().for_each(|s| *s = 0);
    } else {
        let last = (looks.len() - 1) as u16;
        m.tri_mat.iter_mut().for_each(|s| *s = (*s).min(last));
    }
    Ok(m)
}

/// Reads a .fbx into scene parts (world transforms in meters, Y up).
pub fn load_scene(path: &str) -> Result<Scene, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read {path}: {e}"))?;
    let (version, top) = if bytes.starts_with(MAGIC) {
        parse_binary(&bytes)?
    } else if bytes.windows(10).take(4096).any(|w| w == b"FBXVersion") || bytes.starts_with(b"; FBX") {
        let t = parse_ascii(&bytes)?;
        let v = t.iter().find(|n| n.name == "FBXHeaderExtension").and_then(|h| h.child("FBXVersion")).and_then(|c| c.props.first()).and_then(prop_f).unwrap_or(7000.0) as u32;
        (v, t)
    } else {
        return Err("Not an FBX file".into());
    };
    if version < 7000 {
        return Err(format!("This is an old FBX ({version}); export it again as FBX 7.4 or newer (Blender always writes 7.4)"));
    }
    let find = |n: &str| top.iter().find(|t| t.name == n);
    let objects_node = find("Objects").ok_or("The FBX has no Objects")?;
    let gs = find("GlobalSettings");
    let blender = find("Creator").and_then(|c| match c.props.first() {
        Some(Prop::S(s)) => Some(s.to_ascii_lowercase().contains("blender")),
        _ => None,
    }) == Some(true)
        || find("FBXHeaderExtension").and_then(|h| h.str_of("Creator")).is_some_and(|s| s.to_ascii_lowercase().contains("blender"));
    let unit_cm = gs.and_then(|g| g.p70_f("UnitScaleFactor")).filter(|u| *u > 0.0 && u.is_finite()).unwrap_or(1.0);
    let axes = axis_matrix(gs);
    let to_meters = axes * Mat4::from_scale(Vec3::splat((unit_cm * 0.01) as f32));

    let mut objects: HashMap<i64, &Node> = HashMap::new();
    for o in &objects_node.children {
        if let Some(id) = o.id() {
            objects.insert(id, o);
        }
    }
    let mut parents: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
    let mut kids: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
    if let Some(conns) = find("Connections") {
        for c in conns.children.iter().filter(|c| c.name == "C" || c.name == "Connect") {
            let (Some(Prop::S(_kind)), Some(child), Some(parent)) = (c.props.first(), c.props.get(1).and_then(prop_f), c.props.get(2).and_then(prop_f)) else { continue };
            let prop = match c.props.get(3) {
                Some(Prop::S(s)) => s.clone(),
                _ => String::new(),
            };
            parents.entry(child as i64).or_default().push((parent as i64, prop.clone()));
            kids.entry(parent as i64).or_default().push((child as i64, prop));
        }
    }
    let dir = Path::new(path).parent().map(|d| d.to_path_buf()).unwrap_or_default();
    let mut embedded: HashMap<String, &Node> = HashMap::new();
    for v in objects_node.children.iter().filter(|n| n.name == "Video" && video_bytes(n).is_some()) {
        for k in ["RelativeFilename", "Filename", "FileName"] {
            if let Some(s) = v.str_of(k) {
                let key = file_key(s);
                if !key.is_empty() {
                    embedded.entry(key).or_insert(v);
                }
            }
        }
    }
    let stem = Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
    let material_count = objects_node.children.iter().filter(|n| n.name == "Material").count();
    let cx = Ctx {
        dir,
        path: path.to_string(),
        cache: crate::gltf::cache_dir(),
        objects,
        parents,
        kids,
        blender,
        embedded,
        stem,
        material_count,
        nearby: Default::default(),
        missing: Default::default(),
        pictures: Default::default(),
    };

    // models in file order, each with its parent model
    let models: Vec<&Node> = objects_node.children.iter().filter(|n| n.name == "Model" && n.id().is_some()).collect();
    let index_of: HashMap<i64, usize> = models.iter().enumerate().map(|(i, m)| (m.id().unwrap(), i)).collect();
    let parent_of: Vec<Option<usize>> = models.iter().map(|m| cx.parents.get(&m.id().unwrap()).into_iter().flatten().find_map(|(p, _)| index_of.get(p).copied())).collect();
    // world matrices (parents first, guarding against cycles)
    let mut world: Vec<Option<Mat4>> = vec![None; models.len()];
    fn resolve(i: usize, models: &[&Node], parent_of: &[Option<usize>], world: &mut Vec<Option<Mat4>>, depth: u32) -> Mat4 {
        if let Some(w) = world[i] {
            return w;
        }
        let local = local_matrix(models[i]);
        let w = match parent_of[i] {
            Some(p) if depth < 128 && p != i => resolve(p, models, parent_of, world, depth + 1) * local,
            _ => local,
        };
        world[i] = Some(w);
        w
    }
    let mut parts: Vec<Part> = Vec::new();
    let mut tri_budget = 0usize;
    let mut look_cache: HashMap<i64, usize> = HashMap::new();
    let mut looks_all: Vec<Look> = Vec::new();
    for (i, m) in models.iter().enumerate() {
        let w = to_meters * resolve(i, &models, &parent_of, &mut world, 0);
        let mid = m.id().unwrap();
        let mut part = Part { name: m.object_name(), parent: parent_of[i], world: w, ..Default::default() };
        let class = m.sub_class();
        if class == "Mesh" || !cx.kids_of(mid, "Geometry").is_empty() {
            if let Some((geo, _)) = cx.kids_of(mid, "Geometry").into_iter().find(|(g, _)| g.sub_class() == "Mesh" || g.child("Vertices").is_some()) {
                let mats: Vec<usize> = cx
                    .kids_of(mid, "Material")
                    .into_iter()
                    .map(|(mat, _)| {
                        let id = mat.id().unwrap_or(0);
                        *look_cache.entry(id).or_insert_with(|| {
                            looks_all.push(material_look(&cx, mat));
                            looks_all.len() - 1
                        })
                    })
                    .collect();
                let owned: Vec<Look> = mats.iter().map(|i| looks_all[*i].clone()).collect();
                let mesh = geometry_mesh(&cx, geo, geometric_matrix(m), &owned, &mut tri_budget)?;
                if !mesh.tris.is_empty() {
                    part.colors = owned.iter().map(|l| l.color).collect();
                    part.material_names = owned.iter().map(|l| l.name.clone()).collect();
                    part.mesh = Some(mesh);
                }
            }
        } else if class == "Light" {
            if let Some((attr, _)) = cx.kids_of(mid, "NodeAttribute").into_iter().next() {
                let kind = attr.p70_f("LightType").unwrap_or(0.0) as i64;
                if kind != 1 {
                    let c = attr.p70_v3("Color").unwrap_or(DVec3::ONE);
                    let range = (attr.p70_f("EnableFarAttenuation").unwrap_or(0.0) != 0.0).then(|| attr.p70_f("FarAttenuationEnd")).flatten().map(|r| (r * unit_cm * 0.01) as f32);
                    part.light = Some(PartLight { color: [c.x as f32, c.y as f32, c.z as f32], intensity: attr.p70_f("Intensity").unwrap_or(100.0) as f32 / 100.0, range_m: range });
                }
            }
        }
        parts.push(part);
    }
    let missing = cx.missing.take();
    let pictures = cx.pictures.take();
    // Blender objects are Z up inside: turn that into the mesh so props don't all carry -90 X
    let local_fix = if blender { Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) } else { Mat4::IDENTITY };
    Ok(Scene { parts, forward_local: -Vec3::Y, missing, pictures, local_fix })
}

#[cfg(test)]
pub(crate) mod write {
    //! A small binary FBX writer for tests (the layout Blender's exporter uses).
    use std::io::Write as _;

    pub enum P {
        I(i32),
        L(i64),
        D(f64),
        S(String),
        R(Vec<u8>),
        Ad(Vec<f64>),
        Ai(Vec<i32>),
    }

    pub struct N {
        pub name: String,
        pub props: Vec<P>,
        pub kids: Vec<N>,
    }

    pub fn n(name: &str, props: Vec<P>, kids: Vec<N>) -> N {
        N { name: name.into(), props, kids }
    }

    pub fn s(v: &str) -> P {
        P::S(v.into())
    }

    /// A Properties70 "P" record.
    pub fn p(name: &str, ty: &str, vals: Vec<P>) -> N {
        let mut props = vec![s(name), s(ty), s(""), s("A")];
        props.extend(vals);
        n("P", props, vec![])
    }

    fn props_bytes(props: &[P]) -> Vec<u8> {
        let mut o = Vec::new();
        for pr in props {
            match pr {
                P::I(v) => {
                    o.push(b'I');
                    o.extend(v.to_le_bytes());
                }
                P::L(v) => {
                    o.push(b'L');
                    o.extend(v.to_le_bytes());
                }
                P::D(v) => {
                    o.push(b'D');
                    o.extend(v.to_le_bytes());
                }
                P::S(v) => {
                    o.push(b'S');
                    o.extend((v.len() as u32).to_le_bytes());
                    o.extend(v.as_bytes());
                }
                P::R(v) => {
                    o.push(b'R');
                    o.extend((v.len() as u32).to_le_bytes());
                    o.extend(v);
                }
                P::Ad(v) => {
                    let raw: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
                    array(&mut o, b'd', v.len(), &raw);
                }
                P::Ai(v) => {
                    let raw: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
                    array(&mut o, b'i', v.len(), &raw);
                }
            }
        }
        o
    }

    fn array(o: &mut Vec<u8>, t: u8, len: usize, raw: &[u8]) {
        o.push(t);
        o.extend((len as u32).to_le_bytes());
        // like Blender: arrays over 128 bytes are zlib-compressed
        if raw.len() > 128 {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(raw).unwrap();
            let c = z.finish().unwrap();
            o.extend(1u32.to_le_bytes());
            o.extend((c.len() as u32).to_le_bytes());
            o.extend(c);
        } else {
            o.extend(0u32.to_le_bytes());
            o.extend((raw.len() as u32).to_le_bytes());
            o.extend(raw);
        }
    }

    fn node(out: &mut Vec<u8>, nd: &N, wide: bool) {
        let start = out.len();
        let pb = props_bytes(&nd.props);
        let hdr = if wide { 25 } else { 13 };
        out.extend(std::iter::repeat_n(0u8, hdr - 1));
        out.push(nd.name.len() as u8);
        out.extend(nd.name.as_bytes());
        out.extend(&pb);
        if !nd.kids.is_empty() {
            for k in &nd.kids {
                node(out, k, wide);
            }
            out.extend(std::iter::repeat_n(0u8, hdr));
        }
        let end = out.len();
        if wide {
            out[start..start + 8].copy_from_slice(&(end as u64).to_le_bytes());
            out[start + 8..start + 16].copy_from_slice(&(nd.props.len() as u64).to_le_bytes());
            out[start + 16..start + 24].copy_from_slice(&(pb.len() as u64).to_le_bytes());
        } else {
            out[start..start + 4].copy_from_slice(&(end as u32).to_le_bytes());
            out[start + 4..start + 8].copy_from_slice(&(nd.props.len() as u32).to_le_bytes());
            out[start + 8..start + 12].copy_from_slice(&(pb.len() as u32).to_le_bytes());
        }
    }

    pub fn file(version: u32, top: &[N]) -> Vec<u8> {
        let wide = version >= 7500;
        let mut out = Vec::new();
        out.extend(super::MAGIC);
        out.extend([0x1A, 0x00]);
        out.extend(version.to_le_bytes());
        for t in top {
            node(&mut out, t, wide);
        }
        out.extend(std::iter::repeat_n(0u8, if wide { 25 } else { 13 }));
        out.extend([0u8; 16]); // footer id (not read)
        out
    }
}
