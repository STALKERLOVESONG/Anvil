//! Turning props (imported models) and decals into editable meshes without
//! losing their textures.
//!
//! An editable mesh has no UVs of its own, but each face can carry a texture
//! with an exact planar mapping (`FaceTex::uv`). Any triangle's UVs are an
//! affine function of the position in its plane, so every textured triangle
//! of a model maps exactly; coplanar triangle pairs with the same material
//! and the same mapping are merged back into quads.

use crate::app::AnvilApp;
use crate::map::{FaceTex, Kind, Object, TexParams, TextureDef, UvAxes};
use crate::mesh::TriMesh;
use glam::{Vec2, Vec3};
use std::collections::HashMap;

/// A face's planar mapping: `uv = (p . axes.u + off.x, p . axes.v + off.y)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceMap {
    pub axes: UvAxes,
    pub off: Vec2,
}

impl FaceMap {
    pub fn at(&self, p: Vec3) -> Vec2 {
        Vec2::new(p.dot(self.axes.u) + self.off.x, p.dot(self.axes.v) + self.off.y)
    }
}

/// The planar mapping that puts UVs `t` on the corners `p` of a triangle
/// (None for a degenerate triangle).
pub fn triangle_map(p: [Vec3; 3], t: [Vec2; 3]) -> Option<FaceMap> {
    let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
    let (a, b, c) = (e1.dot(e1), e1.dot(e2), e2.dot(e2));
    let det = a * c - b * b;
    if !(det > 1e-10 * a * c) || a * c <= 0.0 {
        return None;
    }
    // the in-plane vector w with w.e1 = d1 and w.e2 = d2
    let solve = |d1: f32, d2: f32| {
        let x = (d1 * c - d2 * b) / det;
        let y = (d2 * a - d1 * b) / det;
        e1 * x + e2 * y
    };
    let u = solve(t[1].x - t[0].x, t[2].x - t[0].x);
    let v = solve(t[1].y - t[0].y, t[2].y - t[0].y);
    let off = Vec2::new(t[0].x - p[0].dot(u), t[0].y - p[0].dot(v));
    Some(FaceMap { axes: UvAxes { u, v }, off })
}

/// An editable mesh made from a model: shared vertices, faces, and per face
/// the model material (None = untextured) and its mapping.
#[derive(Clone, Debug, Default)]
pub struct Skinned {
    pub verts: Vec<Vec3>,
    pub faces: Vec<Vec<u32>>,
    pub face_mat: Vec<Option<u16>>,
    pub face_map: Vec<Option<FaceMap>>,
}

/// Welds a model (scaled by `scale`) into an editable mesh, keeping each
/// triangle's material and UVs as a face mapping.
pub fn skin_model(m: &TriMesh, scale: Vec3) -> Skinned {
    let key = |p: Vec3| ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64, (p.z * 1000.0).round() as i64);
    let mut index: HashMap<(i64, i64, i64), u32> = HashMap::new();
    let mut verts = Vec::new();
    let mut remap = Vec::with_capacity(m.pos.len());
    for p in &m.pos {
        let p = *p * scale;
        let id = *index.entry(key(p)).or_insert_with(|| {
            verts.push(p);
            (verts.len() - 1) as u32
        });
        remap.push(id);
    }
    let has_uv = m.uv.len() == m.pos.len() && !m.materials.is_empty();
    struct Tri {
        v: [u32; 3],
        mat: Option<u16>,
        map: Option<FaceMap>,
    }
    let mut tris = Vec::with_capacity(m.tris.len());
    for (ti, t) in m.tris.iter().enumerate() {
        let v = [remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]];
        if v[0] == v[1] || v[1] == v[2] || v[0] == v[2] {
            continue;
        }
        let mat = if has_uv { m.tri_mat.get(ti).copied().filter(|&i| m.materials.get(i as usize).is_some_and(|s| !s.trim().is_empty())) } else { None };
        let map = mat.and_then(|_| {
            let p = v.map(|i| verts[i as usize]);
            triangle_map(p, [m.uv[t[0] as usize], m.uv[t[1] as usize], m.uv[t[2] as usize]])
        });
        let mat = if map.is_some() { mat } else { None };
        tris.push(Tri { v, mat, map });
    }
    let normal = |t: &[u32; 3]| (verts[t[1] as usize] - verts[t[0] as usize]).cross(verts[t[2] as usize] - verts[t[0] as usize]).normalize_or_zero();
    let mut edge_tri: HashMap<(u32, u32), usize> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            edge_tri.insert((t.v[k], t.v[(k + 1) % 3]), i);
        }
    }
    let same_map = |a: &Option<FaceMap>, b: &Option<FaceMap>, p: Vec3| match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => (a.at(p) - b.at(p)).abs().max_element() < 1e-3,
        _ => false,
    };
    let mut out = Skinned { verts: Vec::new(), ..Default::default() };
    let mut merged = vec![false; tris.len()];
    for i in 0..tris.len() {
        if merged[i] {
            continue;
        }
        merged[i] = true;
        let t = &tris[i];
        let n = normal(&t.v);
        let mut face = None;
        for k in 0..3 {
            let (a, b, c) = (t.v[k], t.v[(k + 1) % 3], t.v[(k + 2) % 3]);
            let Some(&j) = edge_tri.get(&(b, a)) else { continue };
            let o = &tris[j];
            if merged[j] || o.mat != t.mat || normal(&o.v).dot(n) < 0.9999 {
                continue;
            }
            let d = *o.v.iter().find(|&&x| x != a && x != b).unwrap_or(&a);
            // the other triangle's far corner must map the same way
            if !same_map(&t.map, &o.map, verts[d as usize]) || !same_map(&t.map, &o.map, verts[a as usize]) {
                continue;
            }
            let quad = vec![a, d, b, c];
            let convex = (0..4).all(|q| {
                let p0 = verts[quad[q] as usize];
                let p1 = verts[quad[(q + 1) % 4] as usize];
                let p2 = verts[quad[(q + 2) % 4] as usize];
                (p1 - p0).cross(p2 - p1).dot(n) > -1e-6
            });
            if convex {
                merged[j] = true;
                face = Some(quad);
                break;
            }
        }
        out.faces.push(face.unwrap_or_else(|| t.v.to_vec()));
        out.face_mat.push(t.mat);
        out.face_map.push(t.map);
    }
    out.verts = verts;
    out
}

/// The per-face texture settings that make `map` come out exactly on texture
/// `t` (cancelling the texture's own tile size and offset).
pub fn face_tex_for(t: &TextureDef, map: FaceMap) -> FaceTex {
    let s = Vec2::new(if t.scale.x.abs() < 1e-4 { 1.0 } else { t.scale.x }, if t.scale.y.abs() < 1e-4 { 1.0 } else { t.scale.y });
    FaceTex {
        texture: Some(t.id),
        // uv = (p.u + t.offset + params.offset) / (t.scale * params.scale)
        params: TexParams { scale: Vec2::ONE / s, offset: map.off - t.offset, ..TexParams::default() },
        uv: Some(map.axes),
    }
}

/// The face of an editable mesh nearest to the object-space point `p`.
pub fn face_near(verts: &[Vec3], faces: &[Vec<u32>], p: Vec3) -> Option<usize> {
    let m = crate::polymesh::poly_trimesh(verts, faces);
    m.tris
        .iter()
        .zip(&m.tri_face)
        .map(|(t, f)| {
            let q = crate::playtest::closest_on_tri(p, verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]);
            ((q - p).length_squared(), *f as usize)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, f)| f)
}

impl AnvilApp {
    /// Faces tool on a model or decal: converts it to an editable mesh (same
    /// look) and returns the face under the world point `at`.
    pub(crate) fn face_on_converted(&mut self, id: u64, at: Vec3) -> Option<usize> {
        if !matches!(self.map.get(id)?.kind, Kind::Prop { .. } | Kind::Decal { .. }) {
            return None;
        }
        if !self.convert_to_mesh(id) {
            return None;
        }
        let o = self.map.get(id)?;
        let Kind::Mesh { verts, faces } = &o.kind else { return None };
        face_near(verts, faces, o.to_local(at))
    }

    /// A texture of the map showing `image` (alpha mode `alpha`, normal map
    /// `normal`), reusing one that matches, else adding it.
    fn texture_for_image(&mut self, image: &str, normal: &str, alpha: u8, name: &str) -> u64 {
        if let Some(t) = self.map.textures.iter().find(|t| t.image == image && t.normal_map == normal && t.alpha == alpha) {
            return t.id;
        }
        let mut t = TextureDef::new(name.to_string(), image.to_string());
        t.normal_map = normal.to_string();
        t.alpha = alpha;
        t.scale = Vec2::ONE;
        t.offset = Vec2::ZERO;
        self.map.add_texture(t)
    }

    /// A prop or decal as an editable mesh object (same place, look and
    /// textures), or why it can't be.
    pub(crate) fn editable_version(&mut self, o: &Object) -> Result<Object, String> {
        let mut out = o.clone();
        match &o.kind {
            Kind::Prop { model, scale, .. } => {
                let mesh = self.models.get(model).map_err(|e| format!("Can't read the model: {e}"))?;
                if mesh.tris.len() > 200_000 {
                    return Err(format!("This model has {} triangles; meshes over 200,000 are too big to edit", mesh.tris.len()));
                }
                let sk = skin_model(&mesh, *scale);
                if sk.faces.is_empty() {
                    return Err("The model has no faces to edit".into());
                }
                let mut face_tex = Vec::new();
                // an object texture set by the user wins over the model's own (as when drawn)
                if o.texture.is_none() && o.face_tex.is_empty() {
                    let stem = std::path::Path::new(model).file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string();
                    let mut ids: HashMap<u16, u64> = HashMap::new();
                    for (mat, map) in sk.face_mat.iter().zip(&sk.face_map) {
                        let ft = match (mat, map) {
                            (Some(mi), Some(map)) => {
                                let id = match ids.get(mi) {
                                    Some(id) => *id,
                                    None => {
                                        let i = *mi as usize;
                                        let image = mesh.materials[i].clone();
                                        let normal = mesh.material_normals.get(i).cloned().unwrap_or_default();
                                        let alpha = mesh.material_alpha.get(i).copied().unwrap_or(0);
                                        let id = self.texture_for_image(&image, &normal, alpha, &format!("{stem} {}", i + 1));
                                        ids.insert(*mi, id);
                                        id
                                    }
                                };
                                self.map.textures.iter().find(|t| t.id == id).map(|t| face_tex_for(t, *map))
                            }
                            _ => None,
                        };
                        face_tex.push(ft);
                    }
                    while face_tex.last().is_some_and(|f| f.is_none()) {
                        face_tex.pop();
                    }
                }
                out.face_tex = face_tex;
                out.kind = Kind::Mesh { verts: sk.verts, faces: sk.faces };
            }
            Kind::Decal { size } => {
                let (w, h) = (size.x.max(1e-4), size.y.max(1e-4));
                let verts = vec![Vec3::new(-w * 0.5, -h * 0.5, 0.0), Vec3::new(w * 0.5, -h * 0.5, 0.0), Vec3::new(w * 0.5, h * 0.5, 0.0), Vec3::new(-w * 0.5, h * 0.5, 0.0)];
                // the decal's picture spans the quad once, v down (as drawn)
                let map = FaceMap { axes: UvAxes { u: Vec3::new(1.0 / w, 0.0, 0.0), v: Vec3::new(0.0, -1.0 / h, 0.0) }, off: Vec2::new(0.5, 0.5) };
                out.face_tex.clear();
                if let Some(t) = o.texture.and_then(|id| self.map.textures.iter().find(|t| t.id == id)).cloned() {
                    // decals blend their picture's see-through pixels; keep that look
                    let id = if t.alpha == 0 {
                        let mut twin = t.clone();
                        twin.alpha = 2;
                        twin.name = format!("{} (see-through)", t.name);
                        match self.map.textures.iter().find(|x| x.image == t.image && x.normal_map == t.normal_map && x.alpha == 2 && x.scale == t.scale && x.offset == t.offset) {
                            Some(x) => x.id,
                            None => self.map.add_texture(twin),
                        }
                    } else {
                        t.id
                    };
                    if let Some(t) = self.map.textures.iter().find(|x| x.id == id) {
                        out.face_tex = vec![Some(face_tex_for(t, map))];
                    }
                    out.texture = None;
                }
                out.kind = Kind::Mesh { verts, faces: vec![vec![0, 1, 2, 3]] };
            }
            _ => return Err("Only brushes, meshes, props and decals can be edited by vertex / face".into()),
        }
        out.text = None;
        Ok(out)
    }
}
