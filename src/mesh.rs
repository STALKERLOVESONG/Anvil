//! Triangle meshes: built-in primitives, model loading (.obj / .stl) and
//! world-space scene building shared by the viewports and exporters.

use crate::csg::box_minus;
use crate::map::{Hole, Kind, Map, Object, Shape, TextureDef};
use crate::polymesh::poly_trimesh;
use glam::{Mat3, Mat4, Vec2, Vec3};
use std::collections::{HashMap, HashSet};
use std::f32::consts::{PI, TAU};
use std::path::Path;
use std::sync::Arc;

/// Triangles wound counter-clockwise when seen from outside, plus the
/// "feature" edges used for wireframes (so boxes don't show diagonals).
#[derive(Clone, Default, Debug)]
pub struct TriMesh {
    pub pos: Vec<Vec3>,
    pub tris: Vec<[u32; 3]>,
    pub edges: Vec<[u32; 2]>,
    /// Polygon face index per triangle (editable meshes only).
    pub tri_face: Vec<u32>,
    /// Per-vertex texture coordinates (image space, v down) for textured models.
    pub uv: Vec<Vec2>,
    /// Material index per triangle (textured models).
    pub tri_mat: Vec<u16>,
    /// Diffuse image path per material ("" = untextured).
    pub materials: Vec<String>,
    /// Normal map path per material ("" = none).
    pub material_normals: Vec<String>,
    /// Transparency per material: 0 solid, 1 cut-out (the picture's
    /// see-through pixels are holes: fences, leaves), 2 see-through (glass).
    pub material_alpha: Vec<u8>,
    /// PBR per material (imported glTF): packed metal/rough picture
    /// (glTF layout: roughness in G, metal in B; "" = none) and the factors.
    pub material_mr: Vec<String>,
    /// Ambient occlusion picture per material (glTF: R channel; often the metal/rough picture itself), "" = none.
    pub material_occ: Vec<String>,
    pub material_metal: Vec<f32>,
    pub material_rough: Vec<f32>,
    /// Per-vertex lightmap UVs from the model file (FBX / glTF UV1), empty = none:
    /// the baker then lays this mesh out as one chart from them instead of unwrapping it.
    pub uv2: Vec<Vec2>,
    /// Per-vertex normals from the model file, as its author made them (hard edges,
    /// weighted normals). Zero = none at that vertex; empty = the file has none.
    pub normal: Vec<Vec3>,
}

/// Turns a model file's normals by `m` (positions went through the same matrix, and
/// triangles are rewound when it mirrors). Vertices without a usable one get zero.
pub fn turn_normal(m: &Mat4, n: Vec3) -> Vec3 {
    let x = Mat3::from_mat4(*m);
    let out = cofactor(x) * n * if x.determinant() < 0.0 { -1.0 } else { 1.0 };
    unit(out)
}

/// The matrix that turns normals the way `m` turns a triangle's own (its corners' cross product).
fn cofactor(m: Mat3) -> Mat3 {
    Mat3::from_cols(m.y_axis.cross(m.z_axis), m.z_axis.cross(m.x_axis), m.x_axis.cross(m.y_axis))
}

/// `v` at length 1 however tiny it is (millimeter models scale normals by 1e-6), zero when it has no direction.
fn unit(v: Vec3) -> Vec3 {
    let big = v.abs().max_element();
    if big > 0.0 && big.is_finite() {
        (v / big).normalize_or_zero()
    } else {
        Vec3::ZERO
    }
}

impl TriMesh {
    pub fn v(&mut self, p: Vec3) -> u32 {
        self.pos.push(p);
        (self.pos.len() - 1) as u32
    }

    pub fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        let (i, j, k, l) = (self.v(a), self.v(b), self.v(c), self.v(d));
        self.tris.push([i, j, k]);
        self.tris.push([i, k, l]);
        self.edges.extend([[i, j], [j, k], [k, l], [l, i]]);
    }

    pub fn tri(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        let (i, j, k) = (self.v(a), self.v(b), self.v(c));
        self.tris.push([i, j, k]);
        self.edges.extend([[i, j], [j, k], [k, i]]);
    }

    pub fn add_box(&mut self, mn: Vec3, mx: Vec3) {
        let p = |x: bool, y: bool, z: bool| Vec3::new(if x { mx.x } else { mn.x }, if y { mx.y } else { mn.y }, if z { mx.z } else { mn.z });
        let (f, t) = (false, true);
        self.quad(p(t, f, t), p(t, f, f), p(t, t, f), p(t, t, t)); // +X
        self.quad(p(f, f, f), p(f, f, t), p(f, t, t), p(f, t, f)); // -X
        self.quad(p(f, t, t), p(t, t, t), p(t, t, f), p(f, t, f)); // +Y
        self.quad(p(f, f, f), p(t, f, f), p(t, f, t), p(f, f, t)); // -Y
        self.quad(p(f, f, t), p(t, f, t), p(t, t, t), p(f, t, t)); // +Z
        self.quad(p(t, f, f), p(f, f, f), p(f, t, f), p(t, t, f)); // -Z
    }

    pub fn scaled(mut self, s: Vec3) -> Self {
        for p in &mut self.pos {
            *p *= s;
        }
        self
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        if self.pos.is_empty() {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        let mut mn = Vec3::splat(f32::MAX);
        let mut mx = Vec3::splat(f32::MIN);
        for p in &self.pos {
            mn = mn.min(*p);
            mx = mx.max(*p);
        }
        (mn, mx)
    }
}

pub fn unit_box() -> TriMesh {
    let mut m = TriMesh::default();
    m.add_box(Vec3::splat(-0.5), Vec3::splat(0.5));
    m
}

/// Matches Roblox's WedgePart: full height at the back (+Z), slope facing front (-Z).
pub fn unit_wedge() -> TriMesh {
    let h = 0.5;
    let a = Vec3::new(-h, -h, -h);
    let b = Vec3::new(h, -h, -h);
    let c = Vec3::new(h, -h, h);
    let d = Vec3::new(-h, -h, h);
    let e = Vec3::new(-h, h, h);
    let f = Vec3::new(h, h, h);
    let mut m = TriMesh::default();
    m.quad(a, b, c, d); // bottom
    m.quad(d, c, f, e); // back
    m.quad(b, a, e, f); // slope
    m.tri(a, d, e); // -X side
    m.tri(b, f, c); // +X side
    m
}

/// Cylinder along the local Y axis.
pub fn unit_cylinder(seg: u32) -> TriMesh {
    let mut m = TriMesh::default();
    let mut bot = Vec::new();
    let mut top = Vec::new();
    for i in 0..seg {
        let a = i as f32 / seg as f32 * TAU;
        let (s, c) = a.sin_cos();
        bot.push(m.v(Vec3::new(0.5 * c, -0.5, 0.5 * s)));
        top.push(m.v(Vec3::new(0.5 * c, 0.5, 0.5 * s)));
    }
    let cb = m.v(Vec3::new(0.0, -0.5, 0.0));
    let ct = m.v(Vec3::new(0.0, 0.5, 0.0));
    let every = (seg / 8).max(1);
    for i in 0..seg as usize {
        let j = (i + 1) % seg as usize;
        m.tris.push([bot[j], bot[i], top[i]]);
        m.tris.push([bot[j], top[i], top[j]]);
        m.tris.push([ct, top[j], top[i]]);
        m.tris.push([cb, bot[i], bot[j]]);
        m.edges.push([bot[i], bot[j]]);
        m.edges.push([top[i], top[j]]);
        if i as u32 % every == 0 {
            m.edges.push([bot[i], top[i]]);
        }
    }
    m
}

pub fn unit_sphere(stacks: u32, slices: u32) -> TriMesh {
    let mut m = TriMesh::default();
    for i in 0..=stacks {
        let th = PI * i as f32 / stacks as f32;
        for j in 0..=slices {
            let ph = TAU * j as f32 / slices as f32;
            m.v(Vec3::new(0.5 * th.sin() * ph.cos(), 0.5 * th.cos(), 0.5 * th.sin() * ph.sin()));
        }
    }
    let idx = |i: u32, j: u32| i * (slices + 1) + j;
    for i in 0..stacks {
        for j in 0..slices {
            let (a, b, c, d) = (idx(i, j), idx(i + 1, j), idx(i + 1, j + 1), idx(i, j + 1));
            if i != 0 {
                m.tris.push([a, d, c]);
            }
            if i != stacks - 1 {
                m.tris.push([a, c, b]);
            }
            if j % 2 == 0 {
                m.edges.push([a, b]);
            }
            if i > 0 && i % 2 == 0 {
                m.edges.push([a, d]);
            }
        }
    }
    // equator ring for a clean silhouette in the side views
    let eq = stacks / 2;
    for j in 0..slices {
        m.edges.push([idx(eq, j), idx(eq, j + 1)]);
    }
    m
}

/// Per-step boxes (in unit space) for a staircase that climbs towards +Z.
pub fn stair_boxes(steps: u32) -> Vec<(Vec3, Vec3)> {
    let n = steps.max(1);
    (0..n)
        .map(|i| {
            let f0 = i as f32 / n as f32;
            let f1 = (i + 1) as f32 / n as f32;
            (Vec3::new(-0.5, -0.5, -0.5 + f0), Vec3::new(0.5, -0.5 + f1, -0.5 + f1))
        })
        .collect()
}

pub fn unit_stairs(steps: u32) -> TriMesh {
    let mut m = TriMesh::default();
    for (mn, mx) in stair_boxes(steps) {
        m.add_box(mn, mx);
    }
    m
}

pub fn octahedron() -> TriMesh {
    let mut m = TriMesh::default();
    for sx in [-1.0f32, 1.0] {
        for sy in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                let x = Vec3::new(0.5 * sx, 0.0, 0.0);
                let y = Vec3::new(0.0, 0.5 * sy, 0.0);
                let z = Vec3::new(0.0, 0.0, 0.5 * sz);
                if sx * sy * sz > 0.0 {
                    m.tri(x, y, z);
                } else {
                    m.tri(x, z, y);
                }
            }
        }
    }
    m
}

pub fn primitive(shape: Shape, size: Vec3, steps: u32) -> TriMesh {
    let m = match shape {
        Shape::Box => unit_box(),
        Shape::Wedge => unit_wedge(),
        Shape::Cylinder => unit_cylinder(24),
        Shape::Sphere => unit_sphere(12, 16),
        Shape::Stairs => unit_stairs(steps),
    };
    m.scaled(size)
}

/// Brush mesh including any boolean holes (Box brushes only).
pub fn brush_mesh(shape: Shape, size: Vec3, steps: u32, holes: &[Hole]) -> TriMesh {
    if shape == Shape::Box && !holes.is_empty() {
        let mut m = TriMesh::default();
        for (mn, mx) in box_minus(size, holes) {
            m.add_box(mn, mx);
        }
        m
    } else {
        primitive(shape, size, steps)
    }
}

pub fn decal_quad(size: Vec2) -> TriMesh {
    let (w, h) = (size.x * 0.5, size.y * 0.5);
    let mut m = TriMesh::default();
    m.quad(Vec3::new(-w, -h, 0.0), Vec3::new(w, -h, 0.0), Vec3::new(w, h, 0.0), Vec3::new(-w, h, 0.0));
    m
}

// ---------------------------------------------------------------------------
// Model loading
// ---------------------------------------------------------------------------

const MAX_WIRE_EDGES: usize = 12_000;

pub fn load_model(path: &str) -> Result<TriMesh, String> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if crate::texture::is_network_path(path) {
        return Err("Network paths (\\\\server\\...) aren't opened, for safety. Copy the file to this PC.".into());
    }
    // one node of a whole-map file (File > Import map model): `<file>#<node>?options`
    let part = (!Path::new(path).is_file()).then(|| crate::scene_import::split_part_path(path)).flatten();
    let mut m = match ext.as_str() {
        _ if part.is_some() => crate::scene_import::load_part(path)?,
        "obj" => load_obj(path)?,
        "stl" => load_stl(path)?,
        "glb" | "gltf" => crate::gltf::load(path)?,
        "fbx" => crate::scene_import::load_whole(path, false)?,
        _ => return Err(format!("Unsupported model format '.{ext}' (use .obj, .fbx, .stl, .glb or .gltf)")),
    };
    if m.tris.is_empty() {
        return Err("Model has no triangles".into());
    }
    if m.normal.iter().all(|n| *n == Vec3::ZERO) {
        m.normal.clear();
    }
    match unique_edges(&m.tris, MAX_WIRE_EDGES) {
        Some(e) => m.edges = e,
        None => {
            // Too dense for a readable wireframe: show the bounding box instead.
            let (mn, mx) = m.bounds();
            let mut bb = TriMesh::default();
            bb.add_box(mn, mx);
            let base = m.pos.len() as u32;
            let n = bb.pos.len();
            m.pos.extend(bb.pos);
            // the box corners need UVs too, or the model's textures are dropped
            // (`world_mesh` only uses UVs that match the positions one for one)
            if !m.uv.is_empty() {
                m.uv.extend(std::iter::repeat_n(Vec2::ZERO, n));
            }
            if !m.uv2.is_empty() {
                m.uv2.extend(std::iter::repeat_n(Vec2::ZERO, n));
            }
            if !m.normal.is_empty() {
                m.normal.extend(std::iter::repeat_n(Vec3::ZERO, n));
            }
            m.edges = bb.edges.iter().map(|e| [e[0] + base, e[1] + base]).collect();
        }
    }
    Ok(m)
}

fn load_obj(path: &str) -> Result<TriMesh, String> {
    let opts = tobj::LoadOptions { triangulate: true, single_index: true, ..Default::default() };
    let dir = Path::new(path).parent().map(|d| d.to_path_buf()).unwrap_or_default();
    let file = std::fs::File::open(path).map_err(|e| format!("OBJ error: {e}"))?;
    let mut reader = std::io::BufReader::new(file);
    // .mtl files named inside the OBJ never resolve to network shares
    let (models, materials) = tobj::load_obj_buf(&mut reader, &opts, |p| {
        let full = if p.is_absolute() { p.to_path_buf() } else { dir.join(p) };
        if crate::texture::is_network_path(&full.to_string_lossy()) {
            return Err(tobj::LoadError::OpenFileFailed);
        }
        tobj::load_mtl(&full)
    })
    .map_err(|e| format!("OBJ error: {e}"))?;
    let resolve = |t: &Option<String>| -> String {
        match t {
            Some(t) if !t.trim().is_empty() => {
                let p = Path::new(t.trim());
                let full = if p.is_absolute() { p.to_path_buf() } else { dir.join(p) };
                full.to_string_lossy().to_string()
            }
            _ => String::new(),
        }
    };
    let mut m = TriMesh::default();
    if let Ok(mats) = &materials {
        for mat in mats {
            m.materials.push(resolve(&mat.diffuse_texture));
            m.material_normals.push(resolve(&mat.normal_texture));
            let see = mat.dissolve.is_some_and(|d| d < 0.999_9);
            m.material_alpha.push(match (&mat.dissolve_texture, see) {
                (Some(_), true) => 2,
                (Some(_), false) => 1,
                (None, true) => 2,
                (None, false) => 0,
            });
        }
    }
    let has_tex = m.materials.iter().any(|t| !t.is_empty());
    let all_uv = models.iter().all(|md| md.mesh.texcoords.len() / 2 == md.mesh.positions.len() / 3);
    for model in models {
        let base = m.pos.len() as u32;
        for p in model.mesh.positions.chunks_exact(3) {
            m.pos.push(Vec3::new(p[0], p[1], p[2]));
        }
        m.normal.extend(obj_normals(&model.mesh));
        if has_tex && all_uv {
            for t in model.mesh.texcoords.chunks_exact(2) {
                m.uv.push(Vec2::new(t[0], 1.0 - t[1]));
            }
        }
        let mat = model.mesh.material_id.unwrap_or(0).min(u16::MAX as usize) as u16;
        for t in model.mesh.indices.chunks_exact(3) {
            m.tris.push([base + t[0], base + t[1], base + t[2]]);
            m.tri_mat.push(mat);
        }
    }
    if !(has_tex && all_uv) {
        m.uv.clear();
        m.materials.clear();
        m.material_normals.clear();
        m.material_alpha.clear();
    }
    Ok(m)
}

/// An OBJ object's `vn` normals, one per vertex (zeros when it has none).
pub fn obj_normals(mesh: &tobj::Mesh) -> Vec<Vec3> {
    let n = mesh.positions.len() / 3;
    if mesh.normals.len() == n * 3 {
        mesh.normals.chunks_exact(3).map(|v| unit(Vec3::new(v[0], v[1], v[2]))).collect()
    } else {
        vec![Vec3::ZERO; n]
    }
}

fn load_stl(path: &str) -> Result<TriMesh, String> {
    let data = std::fs::read(path).map_err(|e| format!("Could not read {path}: {e}"))?;
    let mut m = TriMesh::default();
    let binary_count = if data.len() >= 84 {
        let n = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as usize;
        (84 + n * 50 == data.len()).then_some(n)
    } else {
        None
    };
    let push = |m: &mut TriMesh, a: Vec3, b: Vec3, c: Vec3| {
        let (i, j, k) = (m.v(a), m.v(b), m.v(c));
        m.tris.push([i, j, k]);
    };
    if let Some(n) = binary_count {
        let rd = |o: usize| f32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
        for i in 0..n {
            let off = 84 + i * 50 + 12;
            let v = |k: usize| Vec3::new(rd(off + k * 12), rd(off + k * 12 + 4), rd(off + k * 12 + 8));
            push(&mut m, v(0), v(1), v(2));
        }
    } else {
        let text = String::from_utf8_lossy(&data);
        let mut verts = Vec::new();
        for line in text.lines() {
            if let Some(rest) = line.trim().strip_prefix("vertex") {
                let f: Vec<f32> = rest.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if f.len() == 3 {
                    verts.push(Vec3::new(f[0], f[1], f[2]));
                }
            }
        }
        for c in verts.chunks_exact(3) {
            push(&mut m, c[0], c[1], c[2]);
        }
    }
    Ok(m)
}

fn unique_edges(tris: &[[u32; 3]], cap: usize) -> Option<Vec<[u32; 2]>> {
    let mut set = HashSet::new();
    for t in tris {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            set.insert(if a < b { (a, b) } else { (b, a) });
            if set.len() > cap {
                return None;
            }
        }
    }
    Some(set.into_iter().map(|(a, b)| [a, b]).collect())
}

/// Loaded models, keyed by file path. Failures are cached too so a missing
/// file doesn't get re-read every frame.
#[derive(Default, Clone)]
pub struct ModelCache {
    items: HashMap<String, Result<Arc<TriMesh>, String>>,
    /// Team Create: map path -> local copy (None = not downloaded yet, don't open).
    alias: HashMap<String, Option<String>>,
    /// Levels of detail per model (built once, shared by every copy placed),
    /// with the mesh they were built from.
    lods: HashMap<String, (usize, Arc<Vec<Lod>>)>,
}

impl ModelCache {
    pub fn get(&mut self, path: &str) -> Result<Arc<TriMesh>, String> {
        if let Some(v) = self.items.get(path) {
            return v.clone();
        }
        // a part of a file (`<file>#<part>`) comes from wherever that file does
        let of_file = || crate::scene_import::part_file(path).and_then(|f| self.alias.get(&f));
        let known = if self.alias.is_empty() { None } else { self.alias.get(path).or_else(of_file) };
        let v = match known {
            Some(None) => return Err("Waiting for this model from the Team Create host".into()),
            Some(Some(real)) => load_model(&crate::scene_import::with_file(path, real)),
            None => load_model(path),
        }
        .map(Arc::new);
        self.items.insert(path.to_string(), v.clone());
        v
    }

    /// Makes `path` load from `real` instead (None: never open `path`).
    pub fn alias(&mut self, path: &str, real: Option<String>) {
        self.items.retain(|k, _| k != path && crate::scene_import::part_file(k).is_none_or(|f| f != path));
        self.alias.insert(path.to_string(), real);
    }

    /// Puts an in-memory mesh under a made-up path.
    pub fn insert(&mut self, path: &str, m: TriMesh) {
        self.items.insert(path.to_string(), Ok(Arc::new(m)));
        self.lods.remove(path);
    }

    /// A mesh loaded elsewhere, with its levels of detail already built there.
    pub fn insert_with_lods(&mut self, path: &str, m: TriMesh, lods: Option<Vec<Lod>>) {
        let m = Arc::new(m);
        self.items.insert(path.to_string(), Ok(m.clone()));
        match lods {
            Some(l) => {
                self.lods.insert(path.to_string(), (Arc::as_ptr(&m) as usize, Arc::new(l)));
            }
            None => {
                self.lods.remove(path);
            }
        }
    }

    /// The model is being loaded elsewhere: show the placeholder until
    /// `insert` (or `set_failed`) arrives, instead of loading it here.
    pub fn set_pending(&mut self, path: &str) {
        self.items.insert(path.to_string(), Err("Getting this model ready…".into()));
        self.lods.remove(path);
    }

    pub fn set_failed(&mut self, path: &str, e: String) {
        self.items.insert(path.to_string(), Err(e));
        self.lods.remove(path);
    }

    pub fn peek(&self, path: &str) -> Option<&Result<Arc<TriMesh>, String>> {
        self.items.get(path)
    }

    pub fn forget(&mut self, path: &str) {
        self.items.remove(path);
        self.lods.remove(path);
    }

    /// Levels of detail for the model at `path` (its local mesh `m`).
    pub fn lods_for(&mut self, path: &str, m: &Arc<TriMesh>) -> Arc<Vec<Lod>> {
        let key = Arc::as_ptr(m) as usize;
        if let Some((k, l)) = self.lods.get(path) {
            if *k == key {
                return l.clone();
            }
        }
        let l = Arc::new(local_lods(m));
        self.lods.insert(path.to_string(), (key, l.clone()));
        l
    }
}

/// Levels of detail of a model, as `ModelCache::lods_for` builds them (for
/// building them off the UI thread), None when it's too simple for any.
pub fn model_lods(m: &TriMesh) -> Option<Vec<Lod>> {
    (m.tris.len() >= LOD_MIN_TRIS).then(|| local_lods(m))
}

fn local_lods(m: &TriMesh) -> Vec<Lod> {
    let (mn, mx) = m.pos.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
    build_lods(&m.pos, &m.tris, mn, mx)
}

fn missing_model() -> TriMesh {
    unit_box().scaled(Vec3::splat(2.0))
}

/// Object-space mesh (before the object's transform is applied).
pub fn local_mesh(obj: &Object, cache: &mut ModelCache) -> Arc<TriMesh> {
    match &obj.kind {
        Kind::Brush { shape, size, steps, holes } => Arc::new(brush_mesh(*shape, *size, *steps, holes)),
        Kind::Mesh { verts, faces } => Arc::new(poly_trimesh(verts, faces)),
        Kind::Prop { model, .. } => cache.get(model).unwrap_or_else(|_| Arc::new(missing_model())),
        Kind::Decal { size } => Arc::new(decal_quad(*size)),
        Kind::Terrain { cells, cell, heights, .. } => Arc::new(crate::terrain::terrain_mesh(*cells, *cell, heights)),
        Kind::Light { .. } => Arc::new(octahedron().scaled(Vec3::splat(1.2))),
        Kind::Spawn { size } => Arc::new(unit_box().scaled(*size)),
        Kind::Prompt { .. } => Arc::new(octahedron().scaled(Vec3::splat(0.9))),
        Kind::Teleport { size, .. } => Arc::new(unit_box().scaled(*size)),
        Kind::Target {} => Arc::new(octahedron().scaled(Vec3::splat(0.7))),
        Kind::GamePrefab { prefab, .. } => Arc::new(crate::footlong_prefabs::marker_mesh(prefab)),
    }
}

/// Planar box mapping in object space. Returns per-corner UVs and the
/// surface tangent (U) / up (V) directions in object space.
pub fn box_uv(p: [Vec3; 3], scale: Vec2, offset: Vec2) -> ([Vec2; 3], Vec3, Vec3) {
    let n = (p[1] - p[0]).cross(p[2] - p[0]);
    let a = n.abs();
    let (u_axis, v_axis) = if a.x >= a.y && a.x >= a.z {
        (Vec3::new(0.0, 0.0, -n.x.signum()), Vec3::Y)
    } else if a.y >= a.z {
        (Vec3::X, Vec3::NEG_Z)
    } else {
        (Vec3::new(n.z.signum(), 0.0, 0.0), Vec3::Y)
    };
    let sx = if scale.x.abs() < 1e-4 { 1.0 } else { scale.x };
    let sy = if scale.y.abs() < 1e-4 { 1.0 } else { scale.y };
    let uv = p.map(|q| Vec2::new((q.dot(u_axis) + offset.x) / sx, (-q.dot(v_axis) + offset.y) / sy));
    (uv, u_axis, v_axis)
}

/// A face's planar mapping: its own axes when it has them (faces imported
/// from Source maps), otherwise the box mapping. Returns the same as `box_uv`.
pub fn face_uv(p: [Vec3; 3], axes: Option<&crate::map::UvAxes>, scale: Vec2, offset: Vec2) -> ([Vec2; 3], Vec3, Vec3) {
    let Some(a) = axes else { return box_uv(p, scale, offset) };
    let sx = if scale.x.abs() < 1e-4 { 1.0 } else { scale.x };
    let sy = if scale.y.abs() < 1e-4 { 1.0 } else { scale.y };
    let uv = p.map(|q| Vec2::new((q.dot(a.u) + offset.x) / sx, (q.dot(a.v) + offset.y) / sy));
    // box_uv's second axis points the way V decreases (image "up")
    (uv, a.u.normalize_or_zero(), -a.v.normalize_or_zero())
}

/// Which box face (0..6 = +X -X +Y -Y +Z -Z) a local-space normal points at.
pub fn box_face_dir(n: Vec3) -> usize {
    let a = n.abs();
    if a.x >= a.y && a.x >= a.z {
        if n.x >= 0.0 {
            0
        } else {
            1
        }
    } else if a.y >= a.z {
        if n.y >= 0.0 {
            2
        } else {
            3
        }
    } else if n.z >= 0.0 {
        4
    } else {
        5
    }
}

/// The face key a triangle belongs to (for per-face textures):
/// brushes use the box direction, meshes their polygon index.
pub fn tri_face_key(obj: &Object, mesh: &TriMesh, ti: usize) -> Option<usize> {
    match obj.kind {
        Kind::Mesh { .. } => mesh.tri_face.get(ti).map(|f| *f as usize),
        Kind::Brush { .. } => {
            let t = mesh.tris.get(ti)?;
            let (a, b, c) = (mesh.pos[t[0] as usize], mesh.pos[t[1] as usize], mesh.pos[t[2] as usize]);
            Some(box_face_dir((b - a).cross(c - a)))
        }
        _ => None,
    }
}

pub fn rotate_uv(uv: [Vec2; 3], deg: f32) -> [Vec2; 3] {
    if deg.abs() < 1e-4 {
        return uv;
    }
    let (s, c) = deg.to_radians().sin_cos();
    uv.map(|v| Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c))
}

/// Texture info carried into the renderer.
#[derive(Clone)]
pub struct SceneTex {
    pub image: String,
    pub normal: String,
    pub metallic: bool,
    pub tint: [u8; 3],
    /// 0 solid, 1 cut-out, 2 see-through (`TriMesh::material_alpha`).
    pub alpha: u8,
    /// Separate grayscale roughness / metalness pictures (TextureDef), "" = none.
    pub rough_map: String,
    pub metal_map: String,
    /// A glTF-packed metal/rough picture (imported models), "" = none.
    pub mr_map: String,
    /// An ambient occlusion picture (R channel; imported models), "" = none.
    pub occ_map: String,
    /// Metalness and roughness, 0..1 (multiply the maps when there are any).
    pub metal_f: f32,
    pub rough_f: f32,
}

impl SceneTex {
    /// From a custom texture: its maps, or the metal flag's look when it has none.
    pub fn from_def(t: &crate::map::TextureDef, tint: [u8; 3]) -> SceneTex {
        let rough_map = t.roughness_map.trim().to_string();
        let metal_map = t.metalness_map.trim().to_string();
        SceneTex {
            image: t.image.clone(),
            normal: t.normal_map.clone(),
            metallic: t.metallic,
            tint,
            alpha: t.alpha,
            metal_f: if !metal_map.is_empty() {
                1.0
            } else if t.metallic {
                0.9
            } else {
                0.0
            },
            rough_f: if !rough_map.is_empty() {
                1.0
            } else if t.metallic {
                0.35
            } else {
                0.85
            },
            rough_map,
            metal_map,
            mr_map: String::new(),
            occ_map: String::new(),
        }
    }
}

/// A terrain's blended layers.
pub struct Splat {
    /// Each layer's slot in `WorldMesh::texs` (None = no texture on that layer).
    pub slot: [Option<u16>; 4],
    /// Layer UV = stud position / scale + offset.
    pub scale: [Vec2; 4],
    pub offset: [Vec2; 4],
    /// Per vertex: how much of each layer (adds up to 1).
    pub w: Vec<[f32; 4]>,
    /// Per triangle: corner positions in studs on the ground (local X, Z, scaled).
    pub st: Vec<[Vec2; 3]>,
}

/// Marks an untextured triangle in `WorldMesh::tri_tex`.
pub const NO_TEX: u16 = u16::MAX;

/// An object's mesh transformed into world space.
pub struct WorldMesh {
    pub id: u64,
    pub mesh: Arc<TriMesh>,
    pub pos: Vec<Vec3>,
    pub min: Vec3,
    pub max: Vec3,
    pub color: [u8; 3],
    pub alpha: f32,
    /// Texture slots used by this object.
    pub texs: Vec<SceneTex>,
    /// Slot per triangle (`NO_TEX` = untextured); empty when `texs` is empty.
    pub tri_tex: Vec<u16>,
    /// Per-triangle corner UVs (textured objects only).
    pub tri_uv: Vec<[Vec2; 3]>,
    /// Per-triangle world tangent / up / normal (normal-mapped objects only).
    pub tri_tbn: Vec<Mat3>,
    /// Smooth shading: per-triangle world corner normals (None = a flat
    /// triangle); empty when the whole object is flat.
    pub tri_cn: Vec<Option<[Vec3; 3]>>,
    /// Terrain texture blending (the 3D view mixes the layers per pixel;
    /// everything else uses `tri_tex`, the layer that shows most).
    pub splat: Option<Arc<Splat>>,
    pub decal: bool,
    pub solid: bool,
    /// Throws a sun shadow (not lights, decals or spawn pads).
    pub cast_shadow: bool,
    /// Simpler versions for drawing far away, finest first (detailed models
    /// only). Built in model space: `lod_scale` turns their cell size into world units.
    pub lods: Arc<Vec<Lod>>,
    pub lod_scale: f32,
}

/// A simplified version of a detailed mesh: nearby vertices (within `cell`
/// world units) merged into one. Each entry is (original triangle, its
/// corners after merging), so per-triangle UVs / textures still apply.
pub struct Lod {
    pub cell: f32,
    pub tris: Vec<(u32, [u32; 3])>,
}

/// Models with fewer triangles than this are always drawn in full.
const LOD_MIN_TRIS: usize = 1500;

/// Vertex-clustering levels of detail for a world-space mesh.
pub fn build_lods(pos: &[Vec3], tris: &[[u32; 3]], min: Vec3, max: Vec3) -> Vec<Lod> {
    let mut out: Vec<Lod> = Vec::new();
    if tris.len() < LOD_MIN_TRIS {
        return out;
    }
    let diag = (max - min).length();
    if diag <= 0.0 || !diag.is_finite() {
        return out;
    }
    let mut last = tris.len();
    for div in [160.0f32, 64.0, 24.0, 8.0] {
        let cell = diag / div;
        let mut rep: HashMap<(i32, i32, i32), u32> = HashMap::new();
        let map: Vec<u32> = pos
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let c = ((p.x - min.x) / cell).floor() as i32;
                let d = ((p.y - min.y) / cell).floor() as i32;
                let e = ((p.z - min.z) / cell).floor() as i32;
                *rep.entry((c, d, e)).or_insert(i as u32)
            })
            .collect();
        let mut seen = HashSet::new();
        let mut lt = Vec::new();
        for (ti, t) in tris.iter().enumerate() {
            let r = [map[t[0] as usize], map[t[1] as usize], map[t[2] as usize]];
            if r[0] == r[1] || r[1] == r[2] || r[0] == r[2] {
                continue;
            }
            let mut key = r;
            key.sort_unstable();
            if seen.insert(key) {
                lt.push((ti as u32, r));
            }
        }
        // only worth keeping if it's clearly simpler than the level before
        if lt.len() * 10 < last * 7 {
            last = lt.len();
            out.push(Lod { cell, tris: lt });
        }
    }
    out
}

pub fn world_mesh(obj: &Object, textures: &[TextureDef], cache: &mut ModelCache) -> WorldMesh {
    let mesh = local_mesh(obj, cache);
    let m = obj.matrix();
    let pos: Vec<Vec3> = mesh.pos.iter().map(|p| m.transform_point3(*p)).collect();
    let mut mn = Vec3::splat(f32::MAX);
    let mut mx = Vec3::splat(f32::MIN);
    for p in &pos {
        mn = mn.min(*p);
        mx = mx.max(*p);
    }
    if pos.is_empty() {
        mn = obj.pos;
        mx = obj.pos;
    }
    let decal = matches!(obj.kind, Kind::Decal { .. });
    let find = |id: Option<u64>| id.and_then(|id| textures.iter().find(|t| t.id == id));
    let texdef = find(obj.texture);
    let mut tri_uv = Vec::new();
    let mut tri_tbn = Vec::new();
    let mut texs: Vec<SceneTex> = Vec::new();
    let mut tri_tex = Vec::new();
    let mut splat = None;
    if let Kind::Terrain { layers, splat: sp, .. } = &obj.kind {
        let sc = obj.scale();
        let rot = Mat3::from_quat(obj.rotation());
        let w = crate::terrain::weights(sp, layers);
        let mut slot = [None; 4];
        let (mut scale, mut offset) = ([Vec2::ONE; 4], [Vec2::ZERO; 4]);
        let mut any_normal = false;
        for l in 0..4 {
            if let Some(t) = find(layers[l]) {
                slot[l] = Some(texs.len() as u16);
                texs.push(SceneTex::from_def(t, obj.tex_params.tint));
                let ps = t.scale * obj.tex_params.scale;
                scale[l] = Vec2::new(if ps.x.abs() < 1e-4 { 1.0 } else { ps.x }, if ps.y.abs() < 1e-4 { 1.0 } else { ps.y });
                offset[l] = t.offset + obj.tex_params.offset;
                any_normal |= !t.normal_map.trim().is_empty();
            }
        }
        if slot.iter().any(|x| x.is_some()) {
            let mut st = Vec::with_capacity(mesh.tris.len());
            for tr in &mesh.tris {
                let lp = tr.map(|i| mesh.pos[i as usize] * sc);
                let c = lp.map(|p| Vec2::new(p.x, p.z));
                st.push(c);
                let l = crate::terrain::dominant(&w, *tr);
                let l = if slot[l].is_some() { l } else { slot.iter().position(|x| x.is_some()).unwrap_or(0) };
                tri_tex.push(slot[l].unwrap_or(NO_TEX));
                // the same top-down mapping floors get (box_uv)
                tri_uv.push(c.map(|q| (q + offset[l]) / scale[l]));
                let n = (lp[1] - lp[0]).cross(lp[2] - lp[0]).normalize_or_zero();
                tri_tbn.push(Mat3::from_cols(rot * Vec3::X, rot * Vec3::NEG_Z, rot * n));
            }
            if !any_normal {
                tri_tbn.clear();
            }
            splat = Some(Arc::new(Splat { slot, scale, offset, w, st }));
        }
    } else if texdef.is_none() && obj.face_tex.is_empty() && !mesh.materials.is_empty() && mesh.uv.len() == mesh.pos.len() {
        // a model with its own textures (e.g. an imported Half-Life prop)
        for (i, img) in mesh.materials.iter().enumerate() {
            let metal_f = mesh.material_metal.get(i).copied().unwrap_or(0.0);
            texs.push(SceneTex {
                image: img.clone(),
                normal: mesh.material_normals.get(i).cloned().unwrap_or_default(),
                metallic: metal_f > 0.5,
                tint: obj.tex_params.tint,
                alpha: mesh.material_alpha.get(i).copied().unwrap_or(0),
                rough_map: String::new(),
                metal_map: String::new(),
                mr_map: mesh.material_mr.get(i).cloned().unwrap_or_default(),
                occ_map: mesh.material_occ.get(i).cloned().unwrap_or_default(),
                metal_f,
                rough_f: mesh.material_rough.get(i).copied().unwrap_or(0.85),
            });
        }
        for t in &mesh.tris {
            tri_uv.push([mesh.uv[t[0] as usize], mesh.uv[t[1] as usize], mesh.uv[t[2] as usize]]);
        }
        tri_tex = mesh.tri_mat.clone();
    } else if texdef.is_some() || obj.face_tex.iter().any(|f| f.is_some()) {
        let rot = Mat3::from_quat(obj.rotation());
        let sc = obj.scale();
        let decal_size = match obj.kind {
            Kind::Decal { size } => size,
            _ => Vec2::ONE,
        };
        let mut slots: Vec<(u64, crate::map::TexParams)> = Vec::new();
        let mut any_normal = false;
        let mut tbns = Vec::with_capacity(mesh.tris.len());
        for (ti, tr) in mesh.tris.iter().enumerate() {
            let lp = [mesh.pos[tr[0] as usize] * sc, mesh.pos[tr[1] as usize] * sc, mesh.pos[tr[2] as usize] * sc];
            let face = tri_face_key(obj, &mesh, ti);
            let (def, params, axes) = match face.and_then(|f| obj.face_tex.get(f)).and_then(|f| f.as_ref()) {
                Some(ft) => (find(ft.texture), ft.params, ft.uv.as_ref()),
                None => (texdef, obj.tex_params, None),
            };
            let Some(t) = def else {
                tri_tex.push(NO_TEX);
                tri_uv.push([Vec2::ZERO; 3]);
                tbns.push(Mat3::IDENTITY);
                continue;
            };
            let slot = match slots.iter().position(|(id, p)| *id == t.id && *p == params) {
                Some(i) => i,
                None => {
                    slots.push((t.id, params));
                    texs.push(SceneTex::from_def(t, params.tint));
                    any_normal |= !t.normal_map.trim().is_empty();
                    slots.len() - 1
                }
            };
            tri_tex.push(slot as u16);
            if decal {
                let uv = lp.map(|q| Vec2::new(q.x / decal_size.x.max(1e-4) + 0.5, 0.5 - q.y / decal_size.y.max(1e-4)));
                tri_uv.push(uv);
                tbns.push(Mat3::from_cols(rot * Vec3::X, rot * Vec3::Y, rot * Vec3::Z));
            } else {
                let (uv, ua, va) = face_uv(lp, axes, t.scale * params.scale, t.offset + params.offset);
                tri_uv.push(rotate_uv(uv, params.rotation));
                let n = (lp[1] - lp[0]).cross(lp[2] - lp[0]).normalize_or_zero();
                tbns.push(Mat3::from_cols(rot * ua, rot * va, rot * n));
            }
        }
        if any_normal {
            tri_tbn = tbns;
        }
    }
    let solid = obj.collide && !matches!(obj.kind, Kind::Light { .. } | Kind::Decal { .. });
    let lods = match &obj.kind {
        _ if decal || mesh.tris.len() < LOD_MIN_TRIS => Arc::new(Vec::new()),
        Kind::Prop { model, .. } => cache.lods_for(model, &mesh),
        _ => Arc::new(local_lods(&mesh)),
    };
    let lod_scale = obj.scale().abs().max_element();
    let tri_cn = if decal || obj.smooth_angle <= 0.0 { Vec::new() } else { corner_normals(&mesh.tris, &pos, object_normals(obj, &mesh, &pos)) };
    WorldMesh {
        id: obj.id,
        mesh,
        pos,
        min: mn,
        max: mx,
        color: obj.color,
        alpha: if decal { (1.0 - obj.transparency).clamp(0.05, 1.0) } else { (1.0 - obj.transparency).clamp(0.15, 1.0) },
        texs,
        tri_tex,
        tri_uv,
        tri_tbn,
        tri_cn,
        splat,
        decal,
        solid,
        cast_shadow: !matches!(obj.kind, Kind::Light { .. } | Kind::Decal { .. } | Kind::Spawn { .. } | Kind::Prompt { .. } | Kind::Target {} | Kind::GamePrefab { .. }),
        lods,
        lod_scale,
    }
}

/// An object's per-triangle world corner normals (`pos` = its world positions, at any
/// uniform scale). On Auto a model keeps the normals its file came with; Flat, Smooth
/// or another angle replaces them, as do corners the file has no normal for.
pub fn object_normals(obj: &Object, mesh: &TriMesh, pos: &[Vec3]) -> Vec<[Vec3; 3]> {
    if obj.smooth_angle != crate::map::AUTO_SMOOTH || mesh.normal.is_empty() || mesh.normal.len() != mesh.pos.len() {
        return smooth_normals(&mesh.tris, pos, obj.smooth_angle);
    }
    let x = cofactor(Mat3::from_mat4(obj.matrix()));
    let world: Vec<Vec3> = mesh.normal.iter().map(|n| unit(x * *n)).collect();
    let own = |t: &[u32; 3]| {
        let n = t.map(|v| world[v as usize]);
        let face = unit((pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]));
        // normals pointing into the model (a badly made file) would light it inside out
        let facing = (n[0] + n[1] + n[2]).dot(face) > -1.5;
        (facing && n.iter().all(|c| *c != Vec3::ZERO)).then_some(n)
    };
    let kept: Vec<Option<[Vec3; 3]>> = mesh.tris.iter().map(own).collect();
    if kept.iter().all(|k| k.is_some()) {
        return kept.into_iter().flatten().collect();
    }
    let made = smooth_normals(&mesh.tris, pos, obj.smooth_angle);
    kept.into_iter().zip(made).map(|(k, m)| k.unwrap_or(m)).collect()
}

/// Per-triangle corner normals: faces meeting at under `angle` degrees are
/// smoothed together, sharper edges stay hard (0 = all flat, 180 = all
/// smooth). Corners are matched by position, so seams in the UVs don't show
/// as creases.
pub fn smooth_normals(tris: &[[u32; 3]], pos: &[Vec3], angle: f32) -> Vec<[Vec3; 3]> {
    if angle <= 0.0 {
        return tris.iter().map(|t| [(pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]).normalize_or_zero(); 3]).collect();
    }
    let cos_limit = if angle >= 180.0 { -1.0001 } else { angle.to_radians().cos() };
    let key = |p: Vec3| ((p.x * 2000.0).round() as i64, (p.y * 2000.0).round() as i64, (p.z * 2000.0).round() as i64);
    let mut face_n = Vec::with_capacity(tris.len());
    let mut at: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    for (ti, t) in tris.iter().enumerate() {
        let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
        face_n.push((b - a).cross(c - a)); // area-weighted
        for &v in t {
            at.entry(key(pos[v as usize])).or_default().push(ti);
        }
    }
    tris.iter()
        .enumerate()
        .map(|(ti, t)| {
            let own = face_n[ti].normalize_or_zero();
            let corner = |v: u32| {
                let mut sum = Vec3::ZERO;
                if let Some(list) = at.get(&key(pos[v as usize])) {
                    for &oj in list {
                        let n = face_n[oj];
                        if n.normalize_or_zero().dot(own) >= cos_limit {
                            sum += n;
                        }
                    }
                }
                let s = sum.normalize_or_zero();
                if s == Vec3::ZERO {
                    own
                } else {
                    s
                }
            };
            [corner(t[0]), corner(t[1]), corner(t[2])]
        })
        .collect()
}

/// Corner normals for drawing: None where a triangle comes out flat anyway
/// (box sides, walls), so only curved parts pay for smooth shading.
fn corner_normals(tris: &[[u32; 3]], pos: &[Vec3], cn: Vec<[Vec3; 3]>) -> Vec<Option<[Vec3; 3]>> {
    let out: Vec<Option<[Vec3; 3]>> = tris
        .iter()
        .zip(cn)
        .map(|(t, c)| {
            let n = (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]).normalize_or_zero();
            if c.iter().all(|x| x.dot(n) > 0.99999) {
                None
            } else {
                Some(c)
            }
        })
        .collect();
    if out.iter().all(|c| c.is_none()) {
        Vec::new()
    } else {
        out
    }
}

pub fn build_scene(map: &Map, cache: &mut ModelCache) -> Vec<Arc<WorldMesh>> {
    map.objects.iter().filter(|o| !o.hidden).map(|o| Arc::new(world_mesh(o, &map.textures, cache))).collect()
}

/// Rebuilds only the objects that changed since last frame.
#[derive(Default)]
pub struct SceneCache {
    items: HashMap<u64, (Object, u64, Arc<WorldMesh>)>,
}

/// What of the textures changes how objects look (hashed without building
/// a string every frame).
fn textures_hash(t: &[TextureDef]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for x in t {
        (x.id, &x.image, &x.normal_map, x.metallic, x.alpha).hash(&mut h);
        for f in [x.scale.x, x.scale.y, x.offset.x, x.offset.y] {
            f.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

impl SceneCache {
    pub fn build(&mut self, map: &Map, cache: &mut ModelCache) -> Vec<Arc<WorldMesh>> {
        let th = textures_hash(&map.textures);
        let mut out = Vec::with_capacity(map.objects.len());
        let mut keep = std::collections::HashSet::with_capacity(map.objects.len());
        for o in map.objects.iter().filter(|o| !o.hidden) {
            keep.insert(o.id);
            let textured = o.texture.is_some() || !o.face_tex.is_empty() || matches!(o.kind, Kind::Terrain { .. });
            if let Some((old, h, wm)) = self.items.get(&o.id) {
                if old == o && (!textured || *h == th) {
                    out.push(wm.clone());
                    continue;
                }
            }
            let wm = Arc::new(world_mesh(o, &map.textures, cache));
            self.items.insert(o.id, (o.clone(), th, wm.clone()));
            out.push(wm);
        }
        self.items.retain(|id, _| keep.contains(id));
        out
    }

    /// Forget the objects showing model `path` (it was just loaded or changed).
    pub fn forget_model(&mut self, path: &str) {
        self.items.retain(|_, (o, _, _)| !matches!(&o.kind, Kind::Prop { model, .. } if model == path));
    }

    /// Forget everything (e.g. after a model file changed on disk).
    pub fn clear(&mut self) {
        self.items.clear();
    }
}
