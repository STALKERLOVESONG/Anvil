//! File > Import map model: a whole level modelled in Blender (or anything
//! else) as FBX, glTF / GLB or OBJ, brought in with its hierarchy.
//!
//! Every mesh node becomes a prop whose model is `<file>#<node>` (with the
//! import options after a `?`), so the viewport, the lightmap baker and every
//! export load that one node from the file: its materials (one per slot),
//! textures (color, normal, roughness / metal) and UVs (UV0 for pictures, UV1
//! for baked light when the file has it). Nodes with children become folders.
//!
//! Units and axes: the file's own (FBX GlobalSettings; glTF is meters, Y up;
//! OBJ is taken as meters, Y up, Blender's default) are turned into Anvil
//! studs (0.28 m), Y up. `scale` multiplies on top.
//!
//! Names (Blender's .001 suffixes are ignored):
//! - `*_col`, `UCX_*`  collision only: solid but not drawn in the Footlong level
//! - `*_nocol`         drawn only: players and items pass through
//! - `*_spawn_player`  (usually an empty) a player spawn, facing the node's front
//! - `*_spawn_enemy`   an enemy spawn
//!
//! Importing the same file again replaces what the last import brought in.

use crate::export_mustard::METERS_PER_STUD;
use crate::map::{Kind, Map, Material, Object};
use crate::mesh::TriMesh;
use glam::{Mat4, Quat, Vec3};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// A light node.
#[derive(Clone, Debug, Default)]
pub struct PartLight {
    /// Linear RGB.
    pub color: [f32; 3],
    /// About 1 = a normal room light.
    pub intensity: f32,
    pub range_m: Option<f32>,
}

/// One node of the file.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub name: String,
    /// Index of the parent part.
    pub parent: Option<usize>,
    /// Node space -> meters, Y up (the file's axes and units already applied).
    pub world: Mat4,
    /// In node space, one material slot per material.
    pub mesh: Option<TriMesh>,
    /// Linear base color and name per material slot.
    pub colors: Vec<[f32; 3]>,
    pub material_names: Vec<String>,
    pub light: Option<PartLight>,
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub parts: Vec<Part>,
    /// The node-space direction an empty "looks" along (Blender's front, -Y,
    /// as FBX stores it; +Z in glTF).
    pub forward_local: Vec3,
    /// Pictures the file names that weren't found.
    pub missing: Vec<String>,
    /// Picture files on this PC the model uses (FBX), for sharing it.
    pub pictures: Vec<String>,
    /// A fixed turn of every node's own axes (Blender's Z-up objects -> Y up),
    /// put into the meshes so the props' rotations come out clean.
    pub local_fix: Mat4,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImportOpts {
    /// Multiplies the file's real size (1 = as modelled).
    pub scale: f32,
    /// Bake each node's rotation / scale into its mesh (the prop keeps only its
    /// position). Off: props keep the node's rotation, scale goes into the mesh.
    pub apply: bool,
    /// Remove what an earlier import of the same file brought in.
    pub replace: bool,
}

impl Default for ImportOpts {
    fn default() -> Self {
        ImportOpts { scale: 1.0, apply: false, replace: true }
    }
}

fn ext_of(p: &str) -> String {
    Path::new(p).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn is_scene_file(p: &str) -> bool {
    matches!(ext_of(p).as_str(), "fbx" | "glb" | "gltf" | "obj")
}

// ---------------------------------------------------------------------------
// Reading (cached: every prop of a file shares one read)
// ---------------------------------------------------------------------------

type Cached = (Option<std::time::SystemTime>, u64, Arc<Scene>, Vec<String>);

fn cache() -> &'static Mutex<HashMap<String, Cached>> {
    static C: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn read_scene(path: &str) -> Result<Scene, String> {
    if crate::texture::is_network_path(path) {
        return Err("Network paths (\\\\server\\...) aren't opened, for safety. Copy the file to this PC.".into());
    }
    match ext_of(path).as_str() {
        "fbx" => crate::fbx::load_scene(path),
        "glb" | "gltf" => crate::gltf::load_parts(path),
        "obj" => obj_parts(path),
        e => Err(format!("Unsupported file '.{e}' (use .fbx, .glb, .gltf or .obj)")),
    }
}

/// Unique, path-safe keys for the parts (their names; repeats get ~2, ~3...).
fn part_keys(s: &Scene) -> Vec<String> {
    let mut seen: HashMap<String, u32> = HashMap::new();
    s.parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut k: String = p.name.chars().map(|c| if matches!(c, '#' | '?' | '&' | '\\' | '/' | '\n' | '\r') { '_' } else { c }).collect();
            if k.trim().is_empty() {
                k = format!("node{i}");
            }
            let n = seen.entry(k.clone()).or_insert(0);
            *n += 1;
            if *n > 1 {
                format!("{k}~{n}")
            } else {
                k
            }
        })
        .collect()
}

/// The scene in `path` (read once until the file changes) and its part keys.
pub fn scene(path: &str) -> Result<(Arc<Scene>, Vec<String>), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Could not read {path}: {e}"))?;
    let (mtime, len) = (meta.modified().ok(), meta.len());
    if let Some((t, l, s, k)) = cache().lock().unwrap().get(path) {
        if *t == mtime && *l == len {
            return Ok((s.clone(), k.clone()));
        }
    }
    let s = Arc::new(read_scene(path)?);
    let keys = part_keys(&s);
    let mut c = cache().lock().unwrap();
    if c.len() > 8 {
        c.clear();
    }
    c.insert(path.to_string(), (mtime, len, s.clone(), keys.clone()));
    Ok((s, keys))
}

// ---------------------------------------------------------------------------
// Prop model paths: <file>#<key>?apply=1&scale=2
// ---------------------------------------------------------------------------

pub fn part_path(file: &str, key: &str, o: &ImportOpts) -> String {
    let mut q = Vec::new();
    if o.apply {
        q.push("apply=1".to_string());
    }
    if (o.scale - 1.0).abs() > 1e-6 {
        q.push(format!("scale={}", o.scale));
    }
    if q.is_empty() {
        format!("{file}#{key}")
    } else {
        format!("{file}#{key}?{}", q.join("&"))
    }
}

/// How a mesh is cut into pieces (see `PartRef::steps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cut {
    /// Its loose pieces: triangles that share no corner position.
    Loose,
    /// One piece per material.
    Material,
}

/// A prop's model path that names a part of a file:
/// `<file>#<key>?apply=1&scale=2&same=1&pick=m1,l3`. An empty key is the whole file.
#[derive(Clone, Debug, PartialEq)]
pub struct PartRef {
    pub file: String,
    pub key: String,
    pub opts: ImportOpts,
    /// OBJ: the object's other materials too (each material of an object is a part of its own there).
    pub same: bool,
    /// The whole of a Blender .fbx standing up. A plain path loads those on their side, as Anvil 1.2.3 to 1.2.5
    /// did: maps made then have them turned by hand.
    pub up: bool,
    /// Then this piece of it, cut again for every further step.
    pub steps: Vec<(Cut, usize)>,
}

impl PartRef {
    pub fn parse(p: &str) -> Option<PartRef> {
        let (file, rest) = p.rsplit_once('#')?;
        let (key, query) = rest.split_once('?').unwrap_or((rest, ""));
        if !is_scene_file(file) && !(key.is_empty() && ext_of(file) == "stl") {
            return None;
        }
        let mut r = PartRef { file: file.to_string(), key: key.to_string(), opts: ImportOpts { scale: 1.0, apply: false, replace: false }, same: false, up: false, steps: Vec::new() };
        for kv in query.split('&') {
            match kv.split_once('=') {
                Some(("apply", v)) => r.opts.apply = v == "1",
                Some(("scale", v)) => r.opts.scale = v.parse().unwrap_or(1.0),
                Some(("same", v)) => r.same = v == "1",
                Some(("up", v)) => r.up = v == "1",
                Some(("pick", v)) => {
                    for x in v.split(',').take(MAX_CUTS) {
                        let cut = match x.get(..1) {
                            Some("l") => Cut::Loose,
                            Some("m") => Cut::Material,
                            _ => return None,
                        };
                        r.steps.push((cut, x[1..].parse().ok()?));
                    }
                }
                _ => {}
            }
        }
        Some(r)
    }

    /// The model a cut starts from: the file itself when it's the whole of it.
    pub fn base(&self) -> String {
        if self.key.is_empty() && self.steps.is_empty() && !self.up {
            self.file.clone()
        } else {
            self.path()
        }
    }

    pub fn path(&self) -> String {
        let mut p = part_path(&self.file, &self.key, &self.opts);
        let mut add = |q: String| {
            p.push(if p.rsplit_once('#').is_some_and(|x| x.1.contains('?')) { '&' } else { '?' });
            p.push_str(&q);
        };
        if self.same {
            add("same=1".into());
        }
        if self.up {
            add("up=1".into());
        }
        if !self.steps.is_empty() {
            let v: Vec<String> = self.steps.iter().map(|(c, i)| format!("{}{i}", if *c == Cut::Loose { "l" } else { "m" })).collect();
            add(format!("pick={}", v.join(",")));
        }
        p
    }
}

/// How often a piece can be cut again.
const MAX_CUTS: usize = 6;

/// `<file>#<key>?...` -> (file, key, options), when the file part is a scene file.
pub fn split_part_path(p: &str) -> Option<(String, String, ImportOpts)> {
    PartRef::parse(p).map(|r| (r.file, r.key, r.opts))
}

/// The model path that shows all of `file` in one piece, the way up it was made.
pub fn whole_path(file: &str) -> String {
    let turned = ext_of(file) == "fbx" && scene(file).is_ok_and(|(s, _)| s.local_fix != Mat4::IDENTITY);
    if turned {
        let opts = ImportOpts { scale: 1.0, apply: false, replace: false };
        PartRef { file: file.to_string(), key: String::new(), opts, same: false, up: true, steps: Vec::new() }.path()
    } else {
        file.to_string()
    }
}

/// The file behind a prop's model path (the path itself when it names no part).
pub fn base_file(model: &str) -> String {
    part_file(model).unwrap_or_else(|| model.to_string())
}

/// `model` with its file swapped for `file` (its part, options and cuts stay).
pub fn with_file(model: &str, file: &str) -> String {
    match model.rsplit_once('#') {
        Some((_, part)) if PartRef::parse(model).is_some() => format!("{file}#{part}"),
        _ => file.to_string(),
    }
}

/// Where a node goes: (prop position, prop rotation, node space -> prop space).
pub(crate) fn placement(world_m: Mat4, o: &ImportOpts, fix: Mat4) -> (Vec3, Quat, Mat4) {
    let w = Mat4::from_scale(Vec3::splat(o.scale / METERS_PER_STUD)) * world_m;
    let t = w.w_axis.truncate();
    if !o.apply {
        // w = (w * fix^-1) * fix: the prop takes the first part, the mesh the turn
        let w2 = w * fix.inverse();
        let (s, r, t) = w2.to_scale_rotation_translation();
        let again = Mat4::from_scale_rotation_translation(s, r, t);
        let err = (0..4).map(|c| (again.col(c) - w2.col(c)).abs().max_element()).fold(0.0f32, f32::max);
        let size = (0..3).map(|c| w2.col(c).truncate().length()).fold(0.0f32, f32::max).max(1e-6);
        if s.is_finite() && r.is_finite() && err <= size * 1e-3 + 1e-4 {
            return (t, r, Mat4::from_scale(s) * fix);
        }
        // sheared (non-uniform scale under a rotated parent): bake it
    }
    (t, Quat::IDENTITY, Mat4::from_translation(-t) * w)
}

/// The mesh of one part, in its prop's space (for `mesh::load_model`).
pub fn load_part(model_path: &str) -> Result<TriMesh, String> {
    let mut r = PartRef::parse(model_path).ok_or("not a model part path")?;
    if let Some((cut, i)) = r.steps.pop() {
        let all = crate::model_parts::cut_model(&r.base(), cut)?;
        return all.get(i).map(|p| p.mesh.clone()).ok_or_else(|| format!("{model_path}: the file has changed, that piece is gone"));
    }
    let PartRef { file, key, opts: o, same, up, .. } = r;
    if key.is_empty() {
        return if up { load_whole(&file, true) } else { crate::mesh::load_model(&file) };
    }
    let (s, keys) = scene(&file)?;
    let i = keys.iter().position(|k| *k == key).ok_or_else(|| format!("'{key}' is no longer in {}", Path::new(&file).file_name().and_then(|n| n.to_str()).unwrap_or("the file")))?;
    let joined = same.then(|| joined_part(&s, i)).flatten();
    let part = joined.as_ref().unwrap_or(&s.parts[i]);
    let mut m = part.mesh.clone().ok_or_else(|| format!("'{key}' has no mesh"))?;
    let (_, _, x) = placement(part.world, &o, s.local_fix);
    for p in &mut m.pos {
        *p = x.transform_point3(*p);
    }
    for n in &mut m.normal {
        *n = crate::mesh::turn_normal(&x, *n);
    }
    if x.determinant() < 0.0 {
        for t in &mut m.tris {
            t.swap(1, 2);
        }
    }
    finish_materials(&mut m, &part.colors);
    Ok(m)
}

/// The parts after `i` that are the same object (an OBJ object is read as one part per material).
pub(crate) fn same_run(s: &Scene, i: usize) -> usize {
    let p = &s.parts[i];
    1 + s.parts[i + 1..].iter().take_while(|q| q.name == p.name && q.parent.is_none() && q.mesh.is_some()).count()
}

/// The object part `i` starts, with all its materials; its pivot is the bottom middle. None = it has one.
pub(crate) fn joined_part(s: &Scene, i: usize) -> Option<Part> {
    let n = same_run(s, i);
    if n < 2 {
        return None;
    }
    let mut m = TriMesh::default();
    for p in &s.parts[i..i + n] {
        let q = p.mesh.as_ref()?;
        let base = m.pos.len() as u32;
        m.pos.extend(q.pos.iter().map(|v| p.world.transform_point3(*v)));
        m.normal.extend(q.normal.iter().copied());
        m.uv.extend(q.uv.iter().copied());
        m.tris.extend(q.tris.iter().map(|t| t.map(|v| v + base)));
        m.tri_mat.extend(q.tri_mat.iter().copied());
    }
    let first = s.parts[i].mesh.as_ref()?;
    m.materials = first.materials.clone();
    m.material_normals = first.material_normals.clone();
    m.material_alpha = first.material_alpha.clone();
    m.material_mr = first.material_mr.clone();
    m.material_metal = first.material_metal.clone();
    m.material_rough = first.material_rough.clone();
    let (mn, mx) = m.bounds();
    let pivot = Vec3::new((mn.x + mx.x) * 0.5, mn.y, (mn.z + mx.z) * 0.5);
    m.pos.iter_mut().for_each(|p| *p -= pivot);
    Some(Part { world: Mat4::from_translation(pivot), mesh: Some(m), ..s.parts[i].clone() })
}

/// A whole scene file (an FBX model) as one mesh, the way glTF models load:
/// every node in place (meters, Y up), materials merged into shared slots. Without `up` a Blender file's
/// objects lie on their side (see `PartRef::up`).
pub fn load_whole(path: &str, up: bool) -> Result<TriMesh, String> {
    let (s, _) = scene(path)?;
    let mut out = TriMesh::default();
    // slot key (picture, normal map, transparency, metal/rough picture, color) -> merged slot
    let mut slots: HashMap<(String, String, u8, String, String, [u32; 3]), u16> = HashMap::new();
    let mut colors: Vec<[f32; 3]> = Vec::new();
    let mut any_uv2 = false;
    for p in &s.parts {
        let Some(m) = &p.mesh else { continue };
        let x = if up { p.world } else { p.world * s.local_fix };
        let base = out.pos.len() as u32;
        out.pos.extend(m.pos.iter().map(|q| x.transform_point3(*q)));
        out.normal.extend((0..m.pos.len()).map(|i| m.normal.get(i).map_or(Vec3::ZERO, |n| crate::mesh::turn_normal(&x, *n))));
        let uv_ok = m.uv.len() == m.pos.len();
        out.uv.extend((0..m.pos.len()).map(|i| if uv_ok { m.uv[i] } else { glam::Vec2::ZERO }));
        any_uv2 |= m.uv2.len() == m.pos.len();
        out.uv2.extend((0..m.pos.len()).map(|i| m.uv2.get(i).copied().unwrap_or(glam::Vec2::ZERO)));
        let flip = x.determinant() < 0.0;
        let mut remap: HashMap<u16, u16> = HashMap::new();
        for (ti, t) in m.tris.iter().enumerate() {
            out.tris.push(if flip { [base + t[0], base + t[2], base + t[1]] } else { [base + t[0], base + t[1], base + t[2]] });
            let local = m.tri_mat.get(ti).copied().unwrap_or(0);
            let slot = *remap.entry(local).or_insert_with(|| {
                let i = local as usize;
                let color = p.colors.get(i).copied().unwrap_or([0.8; 3]);
                let key = (
                    m.materials.get(i).cloned().unwrap_or_default(),
                    m.material_normals.get(i).cloned().unwrap_or_default(),
                    m.material_alpha.get(i).copied().unwrap_or(0),
                    m.material_mr.get(i).cloned().unwrap_or_default(),
                    m.material_occ.get(i).cloned().unwrap_or_default(),
                    color.map(|c| (c * 255.0) as u32),
                );
                *slots.entry(key.clone()).or_insert_with(|| {
                    out.materials.push(key.0);
                    out.material_normals.push(key.1);
                    out.material_alpha.push(key.2);
                    out.material_mr.push(key.3);
                    out.material_occ.push(key.4);
                    out.material_metal.push(m.material_metal.get(i).copied().unwrap_or(0.0));
                    out.material_rough.push(m.material_rough.get(i).copied().unwrap_or(0.85));
                    colors.push(color);
                    (out.materials.len() - 1) as u16
                })
            });
            out.tri_mat.push(slot);
        }
    }
    if out.tris.is_empty() {
        return Err("No meshes in this file".into());
    }
    if !any_uv2 {
        out.uv2.clear();
    }
    if out.materials.is_empty() {
        out.tri_mat.clear();
    }
    finish_materials(&mut out, &colors);
    if out.materials.is_empty() {
        out.uv.clear();
        out.tri_mat.clear();
    }
    Ok(out)
}

/// Untextured slots show their color: a small picture of it when other slots
/// have pictures or the colors differ; one color only = the object's color.
fn finish_materials(m: &mut TriMesh, colors: &[[f32; 3]]) {
    if m.materials.is_empty() {
        return;
    }
    let any_tex = m.materials.iter().any(|t| !t.trim().is_empty());
    let used: Vec<u16> = {
        let mut u: Vec<u16> = m.tri_mat.clone();
        u.sort_unstable();
        u.dedup();
        u
    };
    let distinct = {
        let mut c: Vec<[u32; 3]> = used.iter().filter_map(|s| colors.get(*s as usize)).map(|c| c.map(|x| (x * 255.0) as u32)).collect();
        c.sort_unstable();
        c.dedup();
        c.len()
    };
    if !any_tex && distinct <= 1 {
        m.materials.clear();
        m.material_normals.clear();
        m.material_alpha.clear();
        m.material_mr.clear();
        m.material_occ.clear();
        m.material_metal.clear();
        m.material_rough.clear();
        return;
    }
    let cache = crate::gltf::cache_dir();
    for (i, img) in m.materials.iter_mut().enumerate() {
        if img.trim().is_empty() {
            let c = colors.get(i).copied().unwrap_or([0.8; 3]);
            *img = crate::gltf::color_image([c[0], c[1], c[2], 1.0], &cache);
        }
    }
}

/// The color an untextured, single-color part shows (sRGB).
pub(crate) fn part_color(p: &Part) -> [u8; 3] {
    let c = p.colors.first().copied().unwrap_or([0.8; 3]);
    let s = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        let v = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u8
    };
    [s(c[0]), s(c[1]), s(c[2])]
}

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

/// Lowercase, without Blender's ".001" duplicate suffix.
pub fn base_name(name: &str) -> String {
    let n = name.trim().to_ascii_lowercase();
    match n.rsplit_once('.') {
        Some((a, b)) if !b.is_empty() && b.chars().all(|c| c.is_ascii_digit()) => a.to_string(),
        _ => n,
    }
}

/// `*_col` / `UCX_*`: collision only (solid, never drawn in the level).
pub fn is_collision_only(name: &str) -> bool {
    let b = base_name(name);
    b.ends_with("_col") || b.ends_with("_collision") || b.starts_with("ucx_") || b == "col" || b == "collision"
}

/// `*_nocol`: drawn, not solid.
pub fn is_no_collide(name: &str) -> bool {
    let b = base_name(name);
    b.ends_with("_nocol") || b.ends_with("_nocollide") || b.ends_with("_nocollision")
}

/// `*_spawn_player` / `*_spawn_enemy` -> Some(enemy?).
pub fn spawn_kind(name: &str) -> Option<bool> {
    let b = base_name(name);
    if b.contains("spawn_enemy") || b.contains("enemy_spawn") {
        Some(true)
    } else if b.contains("spawn_player") || b.contains("player_spawn") {
        Some(false)
    } else {
        None
    }
}

/// A Roblox-style material that fits the names (footsteps, Roblox export).
pub(crate) fn guess_material(names: &[&str]) -> Material {
    let all = names.join(" ").to_ascii_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| all.contains(x));
    if has(&["glass", "window"]) {
        Material::Glass
    } else if has(&["plank", "crate", "wood", "floorboard"]) {
        Material::WoodPlanks
    } else if has(&["diamond", "tread"]) {
        Material::DiamondPlate
    } else if has(&["rust", "corrod"]) {
        Material::CorrodedMetal
    } else if has(&["metal", "steel", "iron", "rail", "pipe"]) {
        Material::Metal
    } else if has(&["brick"]) {
        Material::Brick
    } else if has(&["concrete", "cement", "plaster"]) {
        Material::Concrete
    } else if has(&["tile", "marble"]) {
        Material::Marble
    } else if has(&["cobble"]) {
        Material::Cobblestone
    } else if has(&["rock", "stone", "slate"]) {
        Material::Slate
    } else if has(&["grass", "lawn"]) {
        Material::Grass
    } else if has(&["sand", "dirt"]) {
        Material::Sand
    } else if has(&["fabric", "cloth", "carpet"]) {
        Material::Fabric
    } else {
        Material::SmoothPlastic
    }
}

// ---------------------------------------------------------------------------
// Into the map
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub ids: Vec<u64>,
    pub meshes: usize,
    pub collision_only: usize,
    pub no_collide: usize,
    pub player_spawns: usize,
    pub enemy_spawns: usize,
    pub lights: usize,
    pub folders: usize,
    pub replaced: usize,
    pub missing_textures: Vec<String>,
    pub with_lightmap_uv: usize,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut s = format!("{} meshes", self.meshes);
        if self.collision_only > 0 {
            s += &format!(", {} collision only", self.collision_only);
        }
        if self.no_collide > 0 {
            s += &format!(", {} not solid", self.no_collide);
        }
        if self.player_spawns + self.enemy_spawns > 0 {
            s += &format!(", {} player / {} enemy spawns", self.player_spawns, self.enemy_spawns);
        }
        if self.lights > 0 {
            s += &format!(", {} lights", self.lights);
        }
        if self.with_lightmap_uv > 0 {
            s += &format!(", {} with their own lightmap UVs", self.with_lightmap_uv);
        }
        if self.replaced > 0 {
            s += &format!(" (replaced {} from the last import)", self.replaced);
        }
        if !self.missing_textures.is_empty() {
            s += &format!(", {} textures not found", self.missing_textures.len());
        }
        s
    }
}

fn same_file(a: &str, b: &str) -> bool {
    let n = |s: &str| s.replace('\\', "/").to_ascii_lowercase();
    n(a) == n(b)
}

/// The file a prop's model comes from, when it is a part of a scene file.
pub fn part_file(model: &str) -> Option<String> {
    split_part_path(model).map(|(f, _, _)| f)
}

/// The path a file's props name (canonical, without `\\?\`).
pub(crate) fn canonical(path: &Path) -> String {
    std::fs::canonicalize(path).map(|p| strip_verbatim(&p)).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().to_string()
}

/// Reads a file into the scene cache ahead of `import` (on a background
/// thread: a big FBX takes seconds).
pub fn preload(path: &Path) -> Result<(), String> {
    scene(&canonical(path)).map(|_| ())
}

/// Adds the file's nodes to `map`. Returns what came in.
pub fn import(map: &mut Map, path: &Path, o: &ImportOpts, spawn_size: Vec3) -> Result<Report, String> {
    let file = canonical(path);
    let (s, keys) = scene(&file)?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("import").to_string();
    let mut r = Report { missing_textures: s.missing.clone(), ..Default::default() };

    // the root folder (the same one again when re-importing)
    let root = match map.folders.iter().find(|f| f.parent.is_none() && f.name == stem).map(|f| f.id) {
        Some(id) => id,
        None => map.add_folder(&stem, None),
    };
    if o.replace {
        let in_root: std::collections::HashSet<u64> = map.folder_objects(root).into_iter().collect();
        let old: Vec<u64> = map
            .objects
            .iter()
            .filter(|ob| match &ob.kind {
                Kind::Prop { model, .. } => part_file(model).is_some_and(|f| same_file(&f, &file)),
                Kind::Spawn { .. } | Kind::Light { .. } => in_root.contains(&ob.id),
                _ => false,
            })
            .map(|ob| ob.id)
            .collect();
        r.replaced = old.len();
        map.remove(&old);
        // sub-folders left empty
        loop {
            let empty: Vec<u64> = map
                .folders
                .iter()
                .filter(|f| f.id != root && is_under(map, f.id, root) && map.objects.iter().all(|ob| ob.folder != Some(f.id)) && map.folders.iter().all(|c| c.parent != Some(f.id)))
                .map(|f| f.id)
                .collect();
            if empty.is_empty() {
                break;
            }
            map.folders.retain(|f| !empty.contains(&f.id));
        }
    }

    // nodes with children become folders
    let has_kids: Vec<bool> = (0..s.parts.len()).map(|i| s.parts.iter().any(|p| p.parent == Some(i))).collect();
    let mut folder_of_part: HashMap<usize, u64> = HashMap::new();
    fn folder_for(i: usize, s: &Scene, map: &mut Map, root: u64, cache: &mut HashMap<usize, u64>, depth: u32, made: &mut usize) -> u64 {
        if let Some(f) = cache.get(&i) {
            return *f;
        }
        let parent = match s.parts[i].parent {
            Some(p) if depth < 64 => folder_for(p, s, map, root, cache, depth + 1, made),
            _ => root,
        };
        let name = if s.parts[i].name.trim().is_empty() { format!("node {i}") } else { s.parts[i].name.clone() };
        let id = match map.folders.iter().find(|f| f.parent == Some(parent) && f.name == name) {
            Some(f) => f.id,
            None => {
                *made += 1;
                map.add_folder(&name, Some(parent))
            }
        };
        cache.insert(i, id);
        id
    }
    for (i, p) in s.parts.iter().enumerate() {
        let folder = match p.parent {
            Some(pi) if has_kids[pi] => folder_for(pi, &s, map, root, &mut folder_of_part, 0, &mut r.folders),
            _ => root,
        };
        let (pos, rot, _) = placement(p.world, o, s.local_fix);
        if let Some(enemy) = spawn_kind(&p.name) {
            // the node's point is where feet go; it faces along its front
            let w = Mat4::from_scale(Vec3::splat(o.scale / METERS_PER_STUD)) * p.world;
            let f = w.transform_vector3(s.forward_local);
            let flat = Vec3::new(f.x, 0.0, f.z);
            let yaw = if flat.length_squared() > 1e-8 { (-flat.x).atan2(-flat.z) } else { 0.0 };
            let mut ob = Object::new(Kind::Spawn { size: spawn_size }, pos - Vec3::Y * spawn_size.y * 0.5, if enemy { [220, 60, 60] } else { [60, 200, 90] }, Material::SmoothPlastic);
            ob.rot = Vec3::new(0.0, yaw.to_degrees(), 0.0);
            ob.name = p.name.clone();
            ob.collide = false;
            ob.folder = Some(folder);
            r.ids.push(map.add(ob));
            if enemy {
                r.enemy_spawns += 1;
            } else {
                r.player_spawns += 1;
            }
            continue;
        }
        if let Some(l) = &p.light {
            let c = l.color.map(|c| (c.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8);
            let range = l.range_m.map(|m| m * o.scale / METERS_PER_STUD).unwrap_or(40.0).clamp(4.0, 400.0);
            let mut ob = Object::new(Kind::Light { range, brightness: l.intensity.clamp(0.05, 10.0) }, pos, c, Material::Neon);
            ob.name = p.name.clone();
            ob.collide = false;
            ob.folder = Some(folder);
            r.ids.push(map.add(ob));
            r.lights += 1;
            continue;
        }
        let Some(mesh) = &p.mesh else { continue };
        let model = part_path(&file, &keys[i], o);
        let mut names: Vec<&str> = p.material_names.iter().map(|s| s.as_str()).collect();
        names.push(&p.name);
        let mut ob = Object::new(Kind::Prop { model, scale: Vec3::ONE, roblox_mesh_id: String::new() }, pos, part_color(p), guess_material(&names));
        ob.set_rotation(rot);
        ob.name = p.name.clone();
        ob.folder = Some(folder);
        if is_collision_only(&p.name) {
            // a ghost in the editor; the Footlong level keeps only its collider
            ob.transparency = 0.7;
            r.collision_only += 1;
        } else if is_no_collide(&p.name) {
            ob.collide = false;
            r.no_collide += 1;
        }
        if !mesh.uv2.is_empty() {
            r.with_lightmap_uv += 1;
        }
        r.meshes += 1;
        r.ids.push(map.add(ob));
    }
    if r.ids.is_empty() && r.replaced == 0 {
        if map.folders.iter().any(|f| f.id == root) && map.objects.iter().all(|ob| ob.folder != Some(root)) && map.folders.iter().all(|f| f.parent != Some(root)) {
            map.folders.retain(|f| f.id != root);
        }
        return Err("Nothing to import: the file has no meshes, spawns or lights".into());
    }
    Ok(r)
}

fn is_under(map: &Map, mut f: u64, root: u64) -> bool {
    for _ in 0..64 {
        match map.folder(f).and_then(|x| x.parent) {
            Some(p) if p == root => return true,
            Some(p) => f = p,
            None => return false,
        }
    }
    false
}

/// `\\?\C:\x` -> `C:\x` (canonicalize's form, which other code would refuse as a network path).
fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

// ---------------------------------------------------------------------------
// Pictures made on import (kept in the glTF texture cache)
// ---------------------------------------------------------------------------

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// A glossiness picture turned into roughness.
pub fn inverted_gray(file: &str, cache: &Path) -> String {
    let p = cache.join(format!("inv_{:016x}.png", fnv(file)));
    if p.is_file() {
        return p.to_string_lossy().to_string();
    }
    let Some(img) = crate::texture::open_image(file) else { return file.to_string() };
    let mut g = img.to_luma8();
    g.pixels_mut().for_each(|px| px.0[0] = 255 - px.0[0]);
    let _ = std::fs::create_dir_all(cache);
    if g.save(&p).is_ok() {
        p.to_string_lossy().to_string()
    } else {
        file.to_string()
    }
}

/// Separate roughness / metal pictures packed the glTF way (G rough, B metal).
pub fn packed_metal_rough(rough: &str, metal: &str, rough_f: f32, metal_f: f32, cache: &Path) -> String {
    let p = cache.join(format!("mr_{:016x}.png", fnv(&format!("{rough}|{metal}|{rough_f:.3}|{metal_f:.3}"))));
    if p.is_file() {
        return p.to_string_lossy().to_string();
    }
    let Some(bytes) = crate::blender_export::pack_metal_rough(rough, metal, rough_f, metal_f) else { return String::new() };
    let _ = std::fs::create_dir_all(cache);
    if std::fs::write(&p, bytes).is_ok() {
        p.to_string_lossy().to_string()
    } else {
        String::new()
    }
}

// ---------------------------------------------------------------------------
// OBJ: one part per object / group
// ---------------------------------------------------------------------------

fn obj_parts(path: &str) -> Result<Scene, String> {
    let opts = tobj::LoadOptions { triangulate: true, single_index: true, ..Default::default() };
    let dir = Path::new(path).parent().map(|d| d.to_path_buf()).unwrap_or_default();
    let file = std::fs::File::open(path).map_err(|e| format!("OBJ error: {e}"))?;
    let mut reader = std::io::BufReader::new(file);
    let (models, materials) = tobj::load_obj_buf(&mut reader, &opts, |p| {
        let full = if p.is_absolute() { p.to_path_buf() } else { dir.join(p) };
        if crate::texture::is_network_path(&full.to_string_lossy()) {
            return Err(tobj::LoadError::OpenFileFailed);
        }
        tobj::load_mtl(&full)
    })
    .map_err(|e| format!("OBJ error: {e}"))?;
    let mats = materials.unwrap_or_default();
    let mut missing = Vec::new();
    let mut resolve = |t: &Option<String>| -> String {
        match t {
            Some(t) if !t.trim().is_empty() => {
                let p = Path::new(t.trim());
                let full = if p.is_absolute() { p.to_path_buf() } else { dir.join(p) };
                if full.is_file() {
                    full.to_string_lossy().to_string()
                } else {
                    missing.push(t.clone());
                    String::new()
                }
            }
            _ => String::new(),
        }
    };
    let images: Vec<(String, String)> = mats.iter().map(|m| (resolve(&m.diffuse_texture), resolve(&m.normal_texture))).collect();
    let mut parts = Vec::new();
    for model in models {
        let pos: Vec<Vec3> = model.mesh.positions.chunks_exact(3).map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        if pos.is_empty() || model.mesh.indices.len() < 3 {
            continue;
        }
        let (mn, mx) = pos.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        // the pivot: bottom middle of the object
        let pivot = Vec3::new((mn.x + mx.x) * 0.5, mn.y, (mn.z + mx.z) * 0.5);
        let mut m = TriMesh { pos: pos.iter().map(|p| *p - pivot).collect(), ..Default::default() };
        m.normal = crate::mesh::obj_normals(&model.mesh);
        let has_uv = model.mesh.texcoords.len() / 2 == pos.len();
        m.uv = if has_uv { model.mesh.texcoords.chunks_exact(2).map(|t| glam::Vec2::new(t[0], 1.0 - t[1])).collect() } else { vec![glam::Vec2::ZERO; pos.len()] };
        let slot = model.mesh.material_id.unwrap_or(0) as u16;
        for t in model.mesh.indices.chunks_exact(3) {
            m.tris.push([t[0], t[1], t[2]]);
            m.tri_mat.push(slot);
        }
        let mut colors = Vec::new();
        let mut names = Vec::new();
        for (i, mat) in mats.iter().enumerate() {
            let (img, nrm) = images[i].clone();
            m.materials.push(if has_uv { img } else { String::new() });
            m.material_normals.push(if has_uv { nrm } else { String::new() });
            m.material_alpha.push(if mat.dissolve.is_some_and(|d| d < 0.999) { 2 } else { 0 });
            m.material_mr.push(String::new());
            m.material_metal.push(0.0);
            m.material_rough.push(0.85);
            // .mtl colors are sRGB-ish: make them linear like the other formats
            let d = mat.diffuse.unwrap_or([0.8; 3]);
            colors.push(d.map(|c| c.clamp(0.0, 1.0).powf(2.2)));
            names.push(mat.name.clone());
        }
        if mats.is_empty() {
            m.tri_mat.clear();
        } else {
            let last = (mats.len() - 1) as u16;
            m.tri_mat.iter_mut().for_each(|s| *s = (*s).min(last));
        }
        parts.push(Part { name: model.name.clone(), parent: None, world: Mat4::from_translation(pivot), mesh: Some(m), colors, material_names: names, light: None });
    }
    if parts.is_empty() {
        return Err("No meshes in this OBJ".into());
    }
    Ok(Scene { parts, forward_local: Vec3::NEG_Z, missing, pictures: Vec::new(), local_fix: Mat4::IDENTITY })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fbx::write::{file, n, p, s, N, P};

    fn png_bytes() -> Vec<u8> {
        let img = image::RgbImage::from_fn(4, 4, |x, y| if (x + y) % 2 == 0 { image::Rgb([200, 200, 190]) } else { image::Rgb([90, 90, 85]) });
        let mut c = std::io::Cursor::new(Vec::new());
        img.write_to(&mut c, image::ImageFormat::Png).unwrap();
        c.into_inner()
    }

    fn props70(list: Vec<N>) -> N {
        n("Properties70", vec![], list)
    }

    fn model(id: i64, name: &str, class: &str, t: [f64; 3], r: [f64; 3], sc: [f64; 3]) -> N {
        let d = |v: [f64; 3]| v.iter().map(|x| P::D(*x)).collect::<Vec<_>>();
        n(
            "Model",
            vec![P::L(id), s(&format!("{name}\u{0}\u{1}Model")), s(class)],
            vec![
                n("Version", vec![P::I(232)], vec![]),
                props70(vec![
                    p("Lcl Translation", "Lcl Translation", d(t)),
                    p("Lcl Rotation", "Lcl Rotation", d(r)),
                    p("Lcl Scaling", "Lcl Scaling", d(sc)),
                    p("DefaultAttributeIndex", "int", vec![P::I(0)]),
                ]),
                n("Shading", vec![s("T")], vec![]),
                n("Culling", vec![s("CullingOff")], vec![]),
            ],
        )
    }

    /// polys: lists of corner indices; uv0/uv1 per polygon corner; mats per polygon
    fn geometry(id: i64, name: &str, verts: &[[f64; 3]], polys: &[Vec<i32>], uv1: bool, mats: &[i32]) -> N {
        let mut pvi = Vec::new();
        let mut uv = Vec::new();
        let mut uvb = Vec::new();
        for poly in polys {
            for (k, v) in poly.iter().enumerate() {
                pvi.push(if k + 1 == poly.len() { !*v } else { *v });
                let p = verts[*v as usize];
                uv.extend([p[0] * 0.25, p[1] * 0.25]); // planar, tiles every 4 m
                uvb.extend([(p[0] + 5.0) / 10.0, (p[1] + 5.0) / 10.0]);
            }
        }
        let idx: Vec<i32> = (0..pvi.len() as i32).collect();
        let layer = |li: i32, name: &str, data: Vec<f64>| {
            n(
                "LayerElementUV",
                vec![P::I(li)],
                vec![
                    n("Version", vec![P::I(101)], vec![]),
                    n("Name", vec![s(name)], vec![]),
                    n("MappingInformationType", vec![s("ByPolygonVertex")], vec![]),
                    n("ReferenceInformationType", vec![s("IndexToDirect")], vec![]),
                    n("UV", vec![P::Ad(data)], vec![]),
                    n("UVIndex", vec![P::Ai(idx.clone())], vec![]),
                ],
            )
        };
        let mut kids = vec![
            n("GeometryVersion", vec![P::I(124)], vec![]),
            n("Vertices", vec![P::Ad(verts.iter().flatten().copied().collect())], vec![]),
            n("PolygonVertexIndex", vec![P::Ai(pvi)], vec![]),
            layer(0, "UVMap", uv),
        ];
        if uv1 {
            kids.push(layer(1, "Lightmap", uvb));
        }
        kids.push(n(
            "LayerElementMaterial",
            vec![P::I(0)],
            vec![
                n("Version", vec![P::I(101)], vec![]),
                n("Name", vec![s("")], vec![]),
                n("MappingInformationType", vec![s(if mats.len() == 1 { "AllSame" } else { "ByPolygon" })], vec![]),
                n("ReferenceInformationType", vec![s("IndexToDirect")], vec![]),
                n("Materials", vec![P::Ai(mats.to_vec())], vec![]),
            ],
        ));
        n("Geometry", vec![P::L(id), s(&format!("{name}\u{0}\u{1}Geometry")), s("Mesh")], kids)
    }

    /// `geo` with normals pointing straight away from `mid` (nothing smoothing would come up with).
    fn round_normals(mut geo: N, mid: [f64; 3], verts: &[[f64; 3]], per_corner: Option<&[Vec<i32>]>) -> N {
        let of = |v: usize| [0, 1, 2].map(|k| verts[v][k] - mid[k]);
        let (map, data) = match per_corner {
            Some(polys) => ("ByPolygonVertex", polys.iter().flatten().flat_map(|v| of(*v as usize)).collect()),
            None => ("ByVertice", (0..verts.len()).rev().flat_map(of).collect()),
        };
        let mut kids = vec![
            n("MappingInformationType", vec![s(map)], vec![]),
            n("ReferenceInformationType", vec![s(if per_corner.is_some() { "Direct" } else { "IndexToDirect" })], vec![]),
            n("Normals", vec![P::Ad(data)], vec![]),
        ];
        if per_corner.is_none() {
            kids.push(n("NormalsIndex", vec![P::Ai((0..verts.len() as i32).rev().collect())], vec![]));
        }
        geo.kids.push(n("LayerElementNormal", vec![P::I(0)], kids));
        geo
    }

    fn material(id: i64, name: &str, c: [f64; 3]) -> N {
        n(
            "Material",
            vec![P::L(id), s(&format!("{name}\u{0}\u{1}Material")), s("")],
            vec![
                n("Version", vec![P::I(102)], vec![]),
                n("ShadingModel", vec![s("Phong")], vec![]),
                props70(vec![p("DiffuseColor", "Color", vec![P::D(c[0]), P::D(c[1]), P::D(c[2])]), p("Shininess", "double", vec![P::D(2.0)])]),
            ],
        )
    }

    fn cube(c: [f64; 3], h: f64) -> Vec<[f64; 3]> {
        let mut v = Vec::new();
        for z in [-h, h] {
            for y in [-h, h] {
                for x in [-h, h] {
                    v.push([c[0] + x, c[1] + y, c[2] + z]);
                }
            }
        }
        v
    }

    /// Outward (CCW from outside) quads of `cube`.
    fn cube_faces() -> Vec<Vec<i32>> {
        vec![vec![0, 2, 3, 1], vec![4, 5, 7, 6], vec![0, 1, 5, 4], vec![2, 6, 7, 3], vec![0, 4, 6, 2], vec![1, 3, 7, 5]]
    }

    /// A small level the way Blender's FBX exporter writes it (default settings:
    /// Forward -Z, Up Y, All Local, so roots carry -90 X and scale 100 while the
    /// mesh data stays Z up in meters).
    pub(crate) fn blender_like_fbx(version: u32) -> Vec<u8> {
        let root_r = [-90.0, 0.0, 0.0];
        let hundred = [100.0; 3];
        // a 10 x 10 m floor in two halves (two materials) + an L-shaped ledge (one concave n-gon)
        let floor_v = vec![[-5.0, -5.0, 0.0], [0.0, -5.0, 0.0], [5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [0.0, 5.0, 0.0], [-5.0, 5.0, 0.0]];
        let floor = geometry(201, "Floor", &floor_v, &[vec![0, 1, 4, 5], vec![1, 2, 3, 4]], true, &[0, 1]);
        let ledge_v = vec![[0.0, 0.0, 1.0], [3.0, 0.0, 1.0], [3.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 3.0, 1.0], [0.0, 3.0, 1.0]];
        let ledge = geometry(202, "Ledge", &ledge_v, &[vec![0, 1, 2, 3, 4, 5]], false, &[0]);
        let (crate_v, wall_v) = (cube([0.0, 0.0, 0.5], 0.5), cube([0.0, 0.0, 1.5], 1.5));
        let crate_g = round_normals(geometry(203, "Crate", &crate_v, &cube_faces(), false, &[0]), [0.0, 0.0, 0.5], &crate_v, Some(&cube_faces()));
        let wall = round_normals(geometry(204, "Wall_col", &wall_v, &cube_faces(), false, &[0]), [0.0, 0.0, 1.5], &wall_v, None);
        let glass = geometry(205, "Glass_nocol", &cube([0.0, 0.0, 1.0], 1.0), &cube_faces(), false, &[0]);
        let objects = n(
            "Objects",
            vec![],
            vec![
                model(101, "Floor", "Mesh", [0.0; 3], root_r, hundred),
                floor,
                model(102, "Ledge", "Mesh", [0.0; 3], root_r, hundred),
                ledge,
                model(103, "Props", "Null", [0.0; 3], root_r, hundred),
                // child of Props: Blender location (2, 3, 0) in the parent's (Blender) space, mirrored in X
                model(104, "Crate", "Mesh", [2.0, 3.0, 0.0], [0.0, 0.0, 30.0], [-1.0, 1.0, 1.0]),
                crate_g,
                model(105, "Wall_col", "Mesh", [-400.0, 0.0, 0.0], root_r, hundred),
                wall,
                model(106, "Glass_nocol", "Mesh", [400.0, 0.0, 0.0], root_r, hundred),
                glass,
                // at Blender (0, -4, 0), no rotation: faces Blender -Y (roots are written Y up, in cm)
                model(107, "P1_spawn_player", "Null", [0.0, 0.0, 400.0], root_r, hundred),
                // at Blender (0, 4, 0), turned 180 about Z: Rx(-90) * Rz(180) as FBX XYZ angles
                model(108, "Grunt_spawn_enemy.001", "Null", [0.0, 0.0, -400.0], [-90.0, 180.0, 0.0], hundred),
                material(301, "Concrete", [0.8, 0.8, 0.8]),
                material(302, "RedPaint", [0.8, 0.05, 0.05]),
                material(303, "Wood", [0.4, 0.25, 0.1]),
                n(
                    "Texture",
                    vec![P::L(401), s("concrete\u{0}\u{1}Texture"), s("")],
                    vec![n("Type", vec![s("TextureVideoClip")], vec![]), n("FileName", vec![s("C:/nowhere/concrete.png")], vec![]), n("RelativeFilename", vec![s("textures/concrete.png")], vec![])],
                ),
                n(
                    "Video",
                    vec![P::L(501), s("concrete\u{0}\u{1}Video"), s("Clip")],
                    vec![
                        n("Type", vec![s("Clip")], vec![]),
                        n("Filename", vec![s("C:/nowhere/concrete.png")], vec![]),
                        n("RelativeFilename", vec![s("textures/concrete.png")], vec![]),
                        n("Content", vec![P::R(png_bytes())], vec![]),
                    ],
                ),
                n(
                    "Texture",
                    vec![P::L(402), s("lost\u{0}\u{1}Texture"), s("")],
                    vec![n("FileName", vec![s("C:/nowhere/lost_wood.png")], vec![]), n("RelativeFilename", vec![s("lost_wood.png")], vec![])],
                ),
            ],
        );
        let oo = |c: i64, pa: i64| n("C", vec![s("OO"), P::L(c), P::L(pa)], vec![]);
        let op = |c: i64, pa: i64, prop: &str| n("C", vec![s("OP"), P::L(c), P::L(pa), s(prop)], vec![]);
        let conns = n(
            "Connections",
            vec![],
            vec![
                oo(101, 0),
                oo(201, 101),
                oo(301, 101),
                oo(302, 101),
                oo(102, 0),
                oo(202, 102),
                oo(301, 102),
                oo(103, 0),
                oo(104, 103),
                oo(203, 104),
                oo(303, 104),
                oo(105, 0),
                oo(204, 105),
                oo(106, 0),
                oo(205, 106),
                oo(107, 0),
                oo(108, 0),
                op(401, 301, "DiffuseColor"),
                oo(501, 401),
                op(402, 303, "DiffuseColor"),
            ],
        );
        let gs = n(
            "GlobalSettings",
            vec![],
            vec![
                n("Version", vec![P::I(1000)], vec![]),
                props70(vec![
                    p("UpAxis", "int", vec![P::I(1)]),
                    p("UpAxisSign", "int", vec![P::I(1)]),
                    p("FrontAxis", "int", vec![P::I(2)]),
                    p("FrontAxisSign", "int", vec![P::I(1)]),
                    p("CoordAxis", "int", vec![P::I(0)]),
                    p("CoordAxisSign", "int", vec![P::I(1)]),
                    p("UnitScaleFactor", "double", vec![P::D(1.0)]),
                ]),
            ],
        );
        let header = n("FBXHeaderExtension", vec![], vec![n("FBXVersion", vec![P::I(version as i32)], vec![]), n("Creator", vec![s("Blender (stable FBX IO) - 4.2.0 - 5.12.3")], vec![])]);
        file(version, &[header, n("Creator", vec![s("Blender (stable FBX IO) - 4.2.0 - 5.12.3")], vec![]), gs, objects, conns])
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("anvil_scene_import_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    fn world_of(map: &Map, name: &str, models: &mut crate::mesh::ModelCache) -> crate::mesh::WorldMesh {
        let o = map.objects.iter().find(|o| o.name == name).unwrap_or_else(|| panic!("{name} not imported"));
        crate::mesh::world_mesh(o, &map.textures, models)
    }

    /// 6 x signed volume (positive = faces point out).
    fn volume6(w: &crate::mesh::WorldMesh) -> f32 {
        w.mesh.tris.iter().map(|t| w.pos[t[0] as usize].dot(w.pos[t[1] as usize].cross(w.pos[t[2] as usize]))).sum()
    }

    #[test]
    fn fbx_level_imports_like_blender_made_it() {
        for version in [7400, 7500] {
            for apply in [false, true] {
                let path = tmp(&format!("level_{version}.fbx"));
                std::fs::write(&path, blender_like_fbx(version)).unwrap();
                let mut map = Map::default();
                let opts = ImportOpts { scale: 1.0, apply, replace: true };
                let r = import(&mut map, &path, &opts, Vec3::new(6.0, 0.2, 6.0)).unwrap();
                assert_eq!((r.meshes, r.collision_only, r.no_collide, r.player_spawns, r.enemy_spawns), (5, 1, 1, 1, 1), "{r:?}");
                assert_eq!(r.with_lightmap_uv, 1);
                assert!(r.missing_textures.iter().any(|m| m.contains("lost_wood")), "{:?}", r.missing_textures);
                let mut models = crate::mesh::ModelCache::default();
                let k = 1.0 / METERS_PER_STUD;

                // the floor: flat at y 0, 10 m square, facing up, two material slots, one textured
                let f = world_of(&map, "Floor", &mut models);
                assert!((f.min - Vec3::new(-5.0, 0.0, -5.0) * k).abs().max_element() < 1e-3 && (f.max - Vec3::new(5.0, 0.0, 5.0) * k).abs().max_element() < 1e-3, "{:?} {:?}", f.min, f.max);
                for t in &f.mesh.tris {
                    let (a, b, c) = (f.pos[t[0] as usize], f.pos[t[1] as usize], f.pos[t[2] as usize]);
                    assert!((b - a).cross(c - a).y > 0.0, "floor faces down");
                }
                assert_eq!(f.texs.len(), 2);
                assert!(f.texs[0].image.ends_with(".png") && std::path::Path::new(&f.texs[0].image).is_file(), "embedded picture saved: {}", f.texs[0].image);
                assert!(!f.texs[1].image.is_empty(), "the red half shows its color");
                assert_eq!(f.mesh.uv2.len(), f.mesh.pos.len());
                let fo = map.objects.iter().find(|o| o.name == "Floor").unwrap();
                if !apply {
                    // the root's -90 X turns into no rotation at all once Y is up
                    assert!(fo.rot.abs().max_element() < 0.01, "{:?}", fo.rot);
                }

                // the L ledge: 1 m up, 5 m² (concave n-gon triangulated right), facing up
                let l = world_of(&map, "Ledge", &mut models);
                let area: f32 = l.mesh.tris.iter().map(|t| (l.pos[t[1] as usize] - l.pos[t[0] as usize]).cross(l.pos[t[2] as usize] - l.pos[t[0] as usize]).y * 0.5).sum();
                assert!((area - 5.0 * k * k).abs() < 0.01 * k * k, "ledge area {area}");
                assert!((l.min.y - k).abs() < 1e-3);

                // the crate: child of a -90 X / x100 parent, mirrored: Blender (2, 3, 0.5) -> Anvil (2, 0.5, -3) m, faces still out
                let c = world_of(&map, "Crate", &mut models);
                let mid = (c.min + c.max) * 0.5 / k;
                assert!((mid - Vec3::new(2.0, 0.5, -3.0)).abs().max_element() < 1e-3, "crate at {mid:?}");
                assert!(volume6(&c) > 0.0, "mirrored crate turned inside out");
                assert!((volume6(&c) / 6.0 - k * k * k).abs() < 0.01 * k * k * k);

                // both cubes keep the file's normals (straight out from the middle), turned and mirrored with them
                for name in ["Crate", "Wall_col"] {
                    let w = world_of(&map, name, &mut models);
                    let mid = (w.min + w.max) * 0.5;
                    assert_eq!(w.tri_cn.len(), 12, "{name}");
                    for (t, cn) in w.mesh.tris.iter().zip(&w.tri_cn) {
                        for (v, n) in t.iter().zip(cn.unwrap()) {
                            let out = (w.pos[*v as usize] - mid).normalize();
                            assert!(n.dot(out) > 0.9999, "{name}: {n:?}, should be {out:?}");
                        }
                    }
                }

                // names
                let wall = map.objects.iter().find(|o| o.name == "Wall_col").unwrap();
                assert!(wall.collide && crate::export_mustard::is_collision_only(wall));
                assert!(!map.objects.iter().find(|o| o.name == "Glass_nocol").unwrap().collide);
                let sp = map.objects.iter().find(|o| o.name == "P1_spawn_player").unwrap();
                assert!(matches!(sp.kind, Kind::Spawn { .. }));
                let feet = sp.to_world(Vec3::Y * 0.1) / k;
                assert!((feet - Vec3::new(0.0, 0.0, 4.0)).abs().max_element() < 1e-3, "spawn at {feet:?}");
                let face = sp.rotation() * Vec3::NEG_Z;
                assert!(face.z > 0.99, "player spawn should face Blender -Y = Anvil +Z: {face:?}");
                let en = map.objects.iter().find(|o| o.name.starts_with("Grunt_spawn_enemy")).unwrap();
                assert!((en.rotation() * Vec3::NEG_Z).z < -0.99, "enemy turned 180");
                // folders: the file, then Props (it has children)
                let crate_o = map.objects.iter().find(|o| o.name == "Crate").unwrap();
                assert_eq!(map.folder_path(crate_o.folder.unwrap()), format!("level_{version}/Props"));

                // again: replaces, no duplicates
                let r2 = import(&mut map, &path, &opts, Vec3::new(6.0, 0.2, 6.0)).unwrap();
                assert_eq!(r2.replaced, 7);
                assert_eq!(map.objects.len(), 7);
            }
        }
    }

    #[test]
    fn imported_level_bakes_and_exports_to_mustard() {
        let path = tmp("bake_level.fbx");
        std::fs::write(&path, blender_like_fbx(7400)).unwrap();
        let mut map = Map::default();
        map.name = "fbx yard".into();
        import(&mut map, &path, &ImportOpts::default(), Vec3::new(6.0, 0.2, 6.0)).unwrap();
        let mut models = crate::mesh::ModelCache::default();
        let lm = crate::lightmap::LmSettings { texels_per_meter: 4.0, samples: 8, probe_spacing: 4.0, ..Default::default() };
        let sun = crate::lighting::sun_dir(-55.0, 45.0);
        let b = crate::lightmap::bake(&map, &mut models, sun, &lm, &Default::default(), &Default::default()).unwrap();
        let wall = map.objects.iter().find(|o| o.name == "Wall_col").unwrap().id;
        let floor = map.objects.iter().find(|o| o.name == "Floor").unwrap().id;
        let uvm = b.uv_map();
        assert!(uvm.contains_key(&floor) && !uvm.contains_key(&wall), "the floor is lightmapped, the collision box isn't");
        let bytes = crate::export_mustard::pack_bytes_baked(&map, &mut models, &crate::settings::Settings::default(), Some(&b)).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut lj = String::new();
        std::io::Read::read_to_string(&mut za.by_name("levels/fbx_yard/level.json").unwrap(), &mut lj).unwrap();
        let lv: serde_json::Value = serde_json::from_str(&lj).unwrap();
        assert_eq!(lv["collisionOnly"], serde_json::json!([wall]));
        assert_eq!(lv["nonSolid"].as_array().unwrap().len(), 1);
        assert_eq!(lv["playerSpawns"].as_array().unwrap().len(), 1);
        assert_eq!(lv["enemySpawns"].as_array().unwrap().len(), 1);
        assert!(lv["bakedLighting"]["renderers"][floor.to_string()].is_object());
        // the glb: every mesh is there, the collision box with a see-through material
        let mut glb = Vec::new();
        std::io::Read::read_to_end(&mut za.by_name("levels/fbx_yard/geometry.glb").unwrap(), &mut glb).unwrap();
        let jl = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + jl]).unwrap();
        let node = doc["nodes"].as_array().unwrap().iter().find(|n| n["extras"]["anvil_id"] == serde_json::json!(wall)).unwrap();
        let mat = &doc["materials"][doc["meshes"][node["mesh"].as_u64().unwrap() as usize]["primitives"][0]["material"].as_u64().unwrap() as usize];
        assert_eq!(mat["alphaMode"], "BLEND");
        assert_eq!(mat["pbrMetallicRoughness"]["baseColorFactor"][3], 0.0);
        let fnode = doc["nodes"].as_array().unwrap().iter().find(|n| n["extras"]["anvil_id"] == serde_json::json!(floor)).unwrap();
        let fmesh = &doc["meshes"][fnode["mesh"].as_u64().unwrap() as usize];
        assert_eq!(fmesh["primitives"].as_array().unwrap().len(), 2, "two materials on the floor");
        assert!(fmesh["primitives"][0]["attributes"]["TEXCOORD_1"].is_u64());
    }

    #[test]
    fn glb_and_obj_go_through_the_same_path() {
        // glTF: Anvil's own level export, read back node by node
        let path = tmp("level.glb");
        let mut src = Map::default();
        let mut floor = Object::brush(crate::map::Shape::Box, Vec3::new(20.0, 1.0, 20.0), Vec3::new(0.0, -0.5, 0.0), [120, 120, 120], Material::Concrete);
        floor.name = "Ground".into();
        src.add(floor);
        let mut c = Object::brush(crate::map::Shape::Box, Vec3::new(4.0, 4.0, 4.0), Vec3::new(5.0, 2.0, 3.0), [120, 90, 50], Material::Wood);
        c.name = "Crate_nocol".into();
        c.rot.y = 30.0;
        src.add(c);
        let mut pad = Object::new(Kind::Spawn { size: Vec3::new(6.0, 0.2, 6.0) }, Vec3::new(0.0, 0.1, 8.0), [0, 255, 0], Material::Plastic);
        pad.name = "A_spawn_player".into();
        src.add(pad);
        let mut models = crate::mesh::ModelCache::default();
        std::fs::write(&path, crate::blender_export::scene_glb(&src, &mut models, METERS_PER_STUD)).unwrap();
        let mut map = Map::default();
        let r = import(&mut map, &path, &ImportOpts::default(), Vec3::new(6.0, 0.2, 6.0)).unwrap();
        assert_eq!((r.meshes, r.no_collide, r.player_spawns), (2, 1, 1), "{r:?}");
        let c = world_of(&map, "Crate_nocol", &mut models);
        let mid = (c.min + c.max) * 0.5;
        assert!((mid - Vec3::new(5.0, 2.0, 3.0)).abs().max_element() < 1e-3, "{mid:?}");
        let co = map.objects.iter().find(|o| o.name == "Crate_nocol").unwrap();
        assert!((co.rot.y - 30.0).abs() < 0.01, "kept its rotation: {:?}", co.rot);

        // OBJ: one part per object
        let obj = tmp("level.obj");
        std::fs::write(&obj, "o Floor\nv -1 0 -1\nv 1 0 -1\nv 1 0 1\nv -1 0 1\nf 1 4 3 2\no Rail_col\nv 0 0 0\nv 1 0 0\nv 1 1 0\nf 5 6 7\n").unwrap();
        let mut map = Map::default();
        let r = import(&mut map, &obj, &ImportOpts::default(), Vec3::new(6.0, 0.2, 6.0)).unwrap();
        assert_eq!((r.meshes, r.collision_only), (2, 1), "{r:?}");
        let f = world_of(&map, "Floor", &mut models);
        assert!((f.max.x - 1.0 / METERS_PER_STUD).abs() < 1e-3);
    }

    /// One textured quad model (UVs, one material) plus the extra objects and
    /// connections a test adds, as a binary FBX.
    fn quad_model_fbx(mat_name: &str, extra: Vec<N>, extra_conns: Vec<N>) -> Vec<u8> {
        let verts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        let mut objs = vec![model(101, "Quad", "Mesh", [0.0; 3], [0.0; 3], [1.0; 3]), geometry(201, "Quad", &verts, &[vec![0, 1, 2, 3]], false, &[0]), material(301, mat_name, [0.8, 0.8, 0.8])];
        objs.extend(extra);
        let oo = |c: i64, pa: i64| n("C", vec![s("OO"), P::L(c), P::L(pa)], vec![]);
        let mut conns = vec![oo(101, 0), oo(201, 101), oo(301, 101)];
        conns.extend(extra_conns);
        let header = n("FBXHeaderExtension", vec![], vec![n("FBXVersion", vec![P::I(7400)], vec![])]);
        file(7400, &[header, n("Objects", vec![], objs), n("Connections", vec![], conns)])
    }

    fn texture_node(id: i64, file: &str, rel: &str) -> N {
        n("Texture", vec![P::L(id), s("tex\u{0}\u{1}Texture"), s("")], vec![n("FileName", vec![s(file)], vec![]), n("RelativeFilename", vec![s(rel)], vec![])])
    }

    fn video_node(id: i64, file: &str, content: Option<Vec<u8>>) -> N {
        let mut kids = vec![n("Type", vec![s("Clip")], vec![]), n("Filename", vec![s(file)], vec![]), n("RelativeFilename", vec![s(file)], vec![])];
        if let Some(c) = content {
            kids.push(n("Content", vec![P::R(c)], vec![]));
        }
        n("Video", vec![P::L(id), s("vid\u{0}\u{1}Video"), s("Clip")], kids)
    }

    /// A fresh folder per test (models + textures laid out the Sketchfab way).
    fn case_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("anvil_fbx_model_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("source")).unwrap();
        std::fs::create_dir_all(d.join("textures")).unwrap();
        d
    }

    /// An FBX dropped in as a plain model (Add models, Gun / Item Maker) loads
    /// in one piece with its texture, UVs matched to the positions.
    fn assert_textured(m: &TriMesh, picture: &str) {
        assert!(!m.materials.is_empty(), "no material slots");
        assert!(m.materials[0].replace('\\', "/").ends_with(picture), "slot 0 is {:?}, wanted {picture}", m.materials[0]);
        assert!(Path::new(&m.materials[0]).is_file());
        assert_eq!(m.uv.len(), m.pos.len(), "UVs must match positions or the textures are dropped");
        // FBX V points up, Anvil's pictures down: the quad's (0,0) corner is at the bottom of the picture
        let i = m.pos.iter().position(|p| p.length() < 1e-4).unwrap();
        assert!((m.uv[i] - glam::Vec2::new(0.0, 1.0)).length() < 1e-4, "{:?}", m.uv[i]);
    }

    #[test]
    fn fbx_model_finds_pictures_named_after_its_material() {
        // Sketchfab "source" download: source/Ruger.fbx + textures/Ruger_Base_color.png, no texture links
        let d = case_dir("byname");
        std::fs::write(d.join("textures/Ruger_Base_color.png"), png_bytes()).unwrap();
        std::fs::write(d.join("textures/Ruger_Normal_OpenGL.png"), png_bytes()).unwrap();
        std::fs::write(d.join("textures/Clip_Base_color.png"), png_bytes()).unwrap();
        let f = d.join("source/Ruger.fbx");
        std::fs::write(&f, quad_model_fbx("Ruger", vec![], vec![])).unwrap();
        let m = crate::mesh::load_model(&f.to_string_lossy()).unwrap();
        assert_textured(&m, "Ruger_Base_color.png");
        assert!(m.material_normals[0].ends_with("Ruger_Normal_OpenGL.png"), "{:?}", m.material_normals);
        // and it reaches the renderer
        let mut map = Map::default();
        map.add(Object::new(Kind::Prop { model: f.to_string_lossy().to_string(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [200; 3], Material::Plastic));
        let wm = crate::mesh::world_mesh(&map.objects[0], &map.textures, &mut crate::mesh::ModelCache::default());
        assert_eq!(wm.texs.len(), 1);
        assert_eq!(wm.tri_uv.len(), wm.mesh.tris.len());
    }

    #[test]
    fn fbx_model_with_a_broken_texture_link_uses_the_textures_folder() {
        // the texture points at a folder on the author's PC ("."): one material,
        // one base color picture in textures/ -> that's the one
        let d = case_dir("broken");
        std::fs::write(d.join("textures/hoodie_Mat_BaseColor.png"), png_bytes()).unwrap();
        std::fs::write(d.join("textures/hoodie_Mat_NormalOpenGL.png"), png_bytes()).unwrap();
        std::fs::write(d.join("textures/hoodie_Mat_Roughness.png"), png_bytes()).unwrap();
        let oo = |c: i64, pa: i64| n("C", vec![s("OO"), P::L(c), P::L(pa)], vec![]);
        let op = n("C", vec![s("OP"), P::L(401), P::L(301), s("DiffuseColor")], vec![]);
        let f = d.join("source/hoodie.fbx");
        std::fs::write(
            &f,
            quad_model_fbx("TT_checker_512x512_UV_GRID", vec![texture_node(401, "D:\\,MyProjects\\hudi\\bake", "."), video_node(501, "D:\\,MyProjects\\hudi\\bake", None)], vec![op, oo(501, 401)]),
        )
        .unwrap();
        let m = crate::mesh::load_model(&f.to_string_lossy()).unwrap();
        assert_textured(&m, "hoodie_Mat_BaseColor.png");
        assert!(m.material_normals[0].ends_with("hoodie_Mat_NormalOpenGL.png"));
    }

    #[test]
    fn fbx_embedded_picture_is_shared_by_every_texture_naming_it() {
        // Maya / Max write the picture's bytes once; a second Video for the same file is empty
        let d = case_dir("embedded");
        let oo = |c: i64, pa: i64| n("C", vec![s("OO"), P::L(c), P::L(pa)], vec![]);
        let op = |c: i64| n("C", vec![s("OP"), P::L(c), P::L(301), s("DiffuseColor")], vec![]);
        let extra = vec![
            texture_node(402, "C:/artist/wood.png", "wood.png"),
            video_node(502, "C:/artist/wood.png", None),
            // an unrelated texture slot elsewhere holds the bytes
            texture_node(403, "C:/artist/WOOD.PNG", "WOOD.PNG"),
            video_node(503, "C:/artist/WOOD.PNG", Some(png_bytes())),
        ];
        let f = d.join("source/embedded.fbx");
        std::fs::write(&f, quad_model_fbx("Wood", extra, vec![op(402), oo(502, 402), oo(503, 403)])).unwrap();
        let m = crate::mesh::load_model(&f.to_string_lossy()).unwrap();
        assert!(!m.materials.is_empty() && Path::new(&m.materials[0]).is_file(), "{:?}", m.materials);
        assert_eq!(m.uv.len(), m.pos.len());
    }

    #[test]
    fn ascii_fbx_embedded_picture_is_base64() {
        let png = png_bytes();
        let b64 = crate::team::b64_encode(&png);
        let half = b64.len() / 2;
        let v = crate::fbx::Node {
            name: "Video".into(),
            props: vec![crate::fbx::Prop::I(9)],
            children: vec![crate::fbx::Node { name: "Content".into(), props: vec![crate::fbx::Prop::S(b64[..half].into()), crate::fbx::Prop::S(b64[half..].into())], children: vec![] }],
        };
        assert_eq!(crate::fbx::video_bytes(&v).as_deref(), Some(png.as_slice()));
    }

    #[test]
    fn ascii_fbx_reads() {
        let text = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXVersion: 7400
}
GlobalSettings:  {
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",2
		P: "UpAxisSign", "int", "Integer", "",1
		P: "FrontAxis", "int", "Integer", "",1
		P: "FrontAxisSign", "int", "Integer", "",-1
		P: "CoordAxis", "int", "Integer", "",0
		P: "CoordAxisSign", "int", "Integer", "",1
		P: "UnitScaleFactor", "double", "Number", "",100
	}
}
Objects:  {
	Geometry: 10, "Geometry::Tri", "Mesh" {
		Vertices: *9 {
			a: 0,0,0,1,0,0,
			0,1,0
		}
		PolygonVertexIndex: *3 {
			a: 0,1,-3
		}
	}
	Model: 20, "Model::Tri", "Mesh" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A",0,0,2
		}
	}
}
Connections:  {
	C: "OO",20,0
	C: "OO",10,20
}
"#;
        let path = tmp("tri_ascii.fbx");
        std::fs::write(&path, text).unwrap();
        let s = crate::fbx::load_scene(&path.to_string_lossy()).unwrap();
        let tri = s.parts.iter().find(|p| p.name == "Tri").unwrap();
        // Z up, meters (unit 100 cm): the (0,0,2) offset is 2 m up
        let w = tri.world.transform_point3(Vec3::ZERO);
        assert!((w - Vec3::new(0.0, 2.0, 0.0)).abs().max_element() < 1e-5, "{w:?}");
        assert_eq!(tri.mesh.as_ref().unwrap().tris.len(), 1);
    }

    /// Writes the Blender-like sample level to $ANVIL_FBX_OUT (for trying the importer by hand).
    #[test]
    #[ignore]
    fn write_sample_fbx() {
        let out = std::env::var("ANVIL_FBX_OUT").unwrap();
        std::fs::write(&out, blender_like_fbx(7400)).unwrap();
    }
}
