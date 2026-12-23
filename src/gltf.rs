//! glTF 2.0 model import (.glb and .gltf with external or embedded data),
//! e.g. Sketchfab downloads. Meshes from the whole node tree are flattened
//! into one model with their transforms applied; base-color and normal
//! textures are kept (embedded images are saved next to anvil.exe).

use crate::mesh::TriMesh;
use glam::{Mat4, Quat, Vec2, Vec3};
use serde_json::Value;
use std::path::{Path, PathBuf};

const MAX_TRIS: usize = 3_000_000;

struct Gltf {
    json: Value,
    bin: Option<Vec<u8>>,
    dir: PathBuf,
    buffers: Vec<Vec<u8>>,
}

fn data_uri(uri: &str) -> Option<Vec<u8>> {
    let rest = uri.strip_prefix("data:")?;
    let (_, b64) = rest.split_once(";base64,")?;
    crate::team::b64_decode(b64)
}

/// Relative file next to the .gltf (never an absolute or ../ path).
fn safe_join(dir: &Path, uri: &str) -> Option<PathBuf> {
    let uri = uri.replace("%20", " ");
    let p = Path::new(&uri);
    if p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::Prefix(_))) || crate::texture::is_network_path(&uri) {
        return None;
    }
    Some(dir.join(p))
}

impl Gltf {
    fn open(path: &str) -> Result<Gltf, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Could not read {path}: {e}"))?;
        let dir = Path::new(path).parent().map(|d| d.to_path_buf()).unwrap_or_default();
        let (json, bin) = if bytes.len() >= 12 && &bytes[0..4] == b"glTF" {
            let mut off = 12;
            let (mut json, mut bin) = (None, None);
            while off + 8 <= bytes.len() {
                let len = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()) as usize;
                let kind = &bytes[off + 4..off + 8];
                let body = bytes.get(off + 8..off + 8 + len).ok_or("glb chunk runs past the end")?;
                match kind {
                    b"JSON" => json = Some(serde_json::from_slice::<Value>(body).map_err(|e| format!("Bad glTF JSON: {e}"))?),
                    b"BIN\0" => bin = Some(body.to_vec()),
                    _ => {}
                }
                off += 8 + len;
            }
            (json.ok_or("glb has no JSON")?, bin)
        } else {
            (serde_json::from_slice::<Value>(&bytes).map_err(|e| format!("Bad glTF JSON: {e}"))?, None)
        };
        let mut g = Gltf { json, bin, dir, buffers: Vec::new() };
        let bufs = g.json["buffers"].as_array().cloned().unwrap_or_default();
        for (i, b) in bufs.iter().enumerate() {
            let data = match b["uri"].as_str() {
                Some(u) if u.starts_with("data:") => data_uri(u).ok_or("bad embedded buffer")?,
                Some(u) => std::fs::read(safe_join(&g.dir, u).ok_or("buffer path not allowed")?).map_err(|e| format!("Missing {u}: {e}"))?,
                None if i == 0 => g.bin.clone().ok_or("glb has no binary chunk")?,
                None => Vec::new(),
            };
            g.buffers.push(data);
        }
        Ok(g)
    }

    fn view(&self, i: usize) -> Option<(&[u8], usize)> {
        let v = &self.json["bufferViews"][i];
        let buf = self.buffers.get(v["buffer"].as_u64()? as usize)?;
        let off = v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = v["byteLength"].as_u64()? as usize;
        Some((buf.get(off..off + len)?, v["byteStride"].as_u64().unwrap_or(0) as usize))
    }

    /// An accessor as f32 rows (`n` components each), normalizing ints.
    fn floats(&self, i: usize) -> Option<Vec<Vec<f32>>> {
        let a = &self.json["accessors"][i];
        let count = a["count"].as_u64()? as usize;
        let n = match a["type"].as_str()? {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => return None,
        };
        let ct = a["componentType"].as_u64()?;
        let size = match ct {
            5126 | 5125 => 4,
            5123 | 5122 => 2,
            5121 | 5120 => 1,
            _ => return None,
        };
        let norm = a["normalized"].as_bool().unwrap_or(false);
        let Some(bv) = a["bufferView"].as_u64() else { return Some(vec![vec![0.0; n]; count]) };
        let (data, stride) = self.view(bv as usize)?;
        let off = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let stride = if stride == 0 { n * size } else { stride };
        let mut out = Vec::with_capacity(count);
        for k in 0..count {
            let base = off + k * stride;
            let mut row = Vec::with_capacity(n);
            for c in 0..n {
                let p = base + c * size;
                let b = data.get(p..p + size)?;
                row.push(match ct {
                    5126 => f32::from_le_bytes(b.try_into().ok()?),
                    5125 => u32::from_le_bytes(b.try_into().ok()?) as f32,
                    5123 => {
                        let v = u16::from_le_bytes(b.try_into().ok()?) as f32;
                        if norm {
                            v / 65535.0
                        } else {
                            v
                        }
                    }
                    5122 => {
                        let v = i16::from_le_bytes(b.try_into().ok()?) as f32;
                        if norm {
                            (v / 32767.0).max(-1.0)
                        } else {
                            v
                        }
                    }
                    5121 => {
                        let v = b[0] as f32;
                        if norm {
                            v / 255.0
                        } else {
                            v
                        }
                    }
                    _ => {
                        let v = b[0] as i8 as f32;
                        if norm {
                            (v / 127.0).max(-1.0)
                        } else {
                            v
                        }
                    }
                });
            }
            out.push(row);
        }
        Some(out)
    }

    fn indices(&self, i: usize) -> Option<Vec<u32>> {
        let a = &self.json["accessors"][i];
        let count = a["count"].as_u64()? as usize;
        let ct = a["componentType"].as_u64()?;
        let (data, _) = self.view(a["bufferView"].as_u64()? as usize)?;
        let off = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let size = match ct {
            5125 => 4,
            5123 => 2,
            5121 => 1,
            _ => return None,
        };
        (0..count)
            .map(|k| {
                let p = off + k * size;
                let b = data.get(p..p + size)?;
                Some(match size {
                    4 => u32::from_le_bytes(b.try_into().ok()?),
                    2 => u16::from_le_bytes(b.try_into().ok()?) as u32,
                    _ => b[0] as u32,
                })
            })
            .collect()
    }

    /// A texture index -> an image file on disk (embedded ones are saved).
    fn image_file(&self, tex: Option<u64>, model: &str, cache: &Path) -> String {
        let Some(t) = tex else { return String::new() };
        let Some(src) = self.json["textures"][t as usize]["source"].as_u64() else { return String::new() };
        let img = &self.json["images"][src as usize];
        if let Some(u) = img["uri"].as_str() {
            if let Some(bytes) = u.starts_with("data:").then(|| data_uri(u)).flatten() {
                return save_embedded(&bytes, model, src, cache);
            }
            return safe_join(&self.dir, u).map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        }
        if let Some((bytes, _)) = img["bufferView"].as_u64().and_then(|bv| self.view(bv as usize)) {
            return save_embedded(bytes, model, src, cache);
        }
        String::new()
    }
}

/// An embedded picture of any format Anvil reads (FBX embeds TGA / BMP too).
pub(crate) fn save_embedded_any(bytes: &[u8], model: &str, idx: u64, cache: &Path) -> String {
    let ext = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Tga) => "tga",
        Ok(image::ImageFormat::Bmp) => "bmp",
        _ => return save_embedded(bytes, model, idx, cache),
    };
    let h = model.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    let _ = std::fs::create_dir_all(cache);
    let p = cache.join(format!("{h:016x}_{idx}.{ext}"));
    if !p.is_file() {
        let _ = std::fs::write(&p, bytes);
    }
    p.to_string_lossy().to_string()
}

fn save_embedded(bytes: &[u8], model: &str, idx: u64, cache: &Path) -> String {
    let ext = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::Png) => "png",
        _ => return String::new(),
    };
    let h = model.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    let _ = std::fs::create_dir_all(cache);
    let p = cache.join(format!("{h:016x}_{idx}.{ext}"));
    if !p.is_file() {
        let _ = std::fs::write(&p, bytes);
    }
    p.to_string_lossy().to_string()
}

/// How a material's picture sits on the mesh: which UV set it reads
/// (`texCoord`) and its KHR_texture_transform (offset, rotation, scale).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UvXf {
    pub set: usize,
    pub offset: Vec2,
    pub rotation: f32,
    pub scale: Vec2,
}

impl Default for UvXf {
    fn default() -> Self {
        UvXf { set: 0, offset: Vec2::ZERO, rotation: 0.0, scale: Vec2::ONE }
    }
}

impl UvXf {
    /// A texture info object (`baseColorTexture` etc.) -> its UV set and transform.
    pub(crate) fn of(info: &Value) -> UvXf {
        let mut x = UvXf { set: info["texCoord"].as_u64().unwrap_or(0) as usize, ..Default::default() };
        let t = &info["extensions"]["KHR_texture_transform"];
        if t.is_object() {
            let v2 = |k: &str, d: f32| {
                t[k].as_array().filter(|a| a.len() == 2).map(|a| Vec2::new(a[0].as_f64().unwrap_or(d as f64) as f32, a[1].as_f64().unwrap_or(d as f64) as f32)).unwrap_or(Vec2::splat(d))
            };
            x.offset = v2("offset", 0.0);
            x.scale = v2("scale", 1.0);
            x.rotation = t["rotation"].as_f64().unwrap_or(0.0) as f32;
            if let Some(s) = t["texCoord"].as_u64() {
                x.set = s as usize;
            }
        }
        x
    }

    fn is_identity(&self) -> bool {
        self.offset == Vec2::ZERO && self.rotation == 0.0 && self.scale == Vec2::ONE
    }

    /// The spec's order: scale, then rotate, then offset.
    pub(crate) fn apply(&self, uv: Vec2) -> Vec2 {
        if self.is_identity() {
            return uv;
        }
        let s = uv * self.scale;
        let (sn, cs) = self.rotation.sin_cos();
        Vec2::new(cs * s.x + sn * s.y, -sn * s.x + cs * s.y) + self.offset
    }
}

/// The base color texture info of a material (metal/rough or spec/gloss kind).
fn base_info(mat: &Value) -> &Value {
    let a = &mat["pbrMetallicRoughness"]["baseColorTexture"];
    if a.is_object() {
        a
    } else {
        &mat["extensions"]["KHR_materials_pbrSpecularGlossiness"]["diffuseTexture"]
    }
}

/// Whether any texture of the file reads a UV set other than the first (then
/// TEXCOORD_1 is a texture set, as in many Sketchfab models, not a lightmap).
fn textures_use_other_sets(json: &Value) -> bool {
    json["materials"].as_array().into_iter().flatten().any(|m| {
        [base_info(m), &m["normalTexture"], &m["occlusionTexture"], &m["emissiveTexture"], &m["pbrMetallicRoughness"]["metallicRoughnessTexture"]].iter().any(|t| t.is_object() && UvXf::of(t).set != 0)
    })
}

/// A material's picture: the metal/rough `baseColorTexture`, or the
/// `diffuseTexture` of the older specular/glossiness kind (many Sketchfab
/// models use that one).
fn base_texture(mat: &Value) -> Option<u64> {
    mat["pbrMetallicRoughness"]["baseColorTexture"]["index"].as_u64().or_else(|| mat["extensions"]["KHR_materials_pbrSpecularGlossiness"]["diffuseTexture"]["index"].as_u64())
}

/// A material's color (linear RGBA), if it sets one.
fn base_color(mat: &Value) -> Option<[f32; 4]> {
    let f = mat["pbrMetallicRoughness"]["baseColorFactor"].as_array().or_else(|| mat["extensions"]["KHR_materials_pbrSpecularGlossiness"]["diffuseFactor"].as_array())?;
    if f.len() != 4 {
        return None;
    }
    let c: Vec<f32> = f.iter().map(|x| (x.as_f64().unwrap_or(1.0) as f32).clamp(0.0, 1.0)).collect();
    Some([c[0], c[1], c[2], c[3]])
}

fn to_srgb(c: f32) -> u8 {
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// A small picture of one flat color (for a material that has a color but
/// no texture), so the model shows its real colors instead of white.
pub(crate) fn color_image(c: [f32; 4], cache: &Path) -> String {
    let px = [to_srgb(c[0]), to_srgb(c[1]), to_srgb(c[2]), (c[3] * 255.0).round() as u8];
    let p = cache.join(format!("color_{:02x}{:02x}{:02x}{:02x}.png", px[0], px[1], px[2], px[3]));
    if !p.is_file() {
        let _ = std::fs::create_dir_all(cache);
        let _ = image::RgbaImage::from_pixel(4, 4, image::Rgba(px)).save(&p);
    }
    if p.is_file() {
        p.to_string_lossy().to_string()
    } else {
        String::new()
    }
}

/// A texture multiplied by its material color (made once, kept in the cache).
fn tinted_image(file: &str, c: [f32; 4], cache: &Path) -> String {
    let key = fnv(&format!("{file}|{:?}", c));
    let p = cache.join(format!("tint_{key:016x}.png"));
    if p.is_file() {
        return p.to_string_lossy().to_string();
    }
    let Some(img) = crate::texture::open_image(file) else { return file.to_string() };
    let mut img = img.to_rgba8();
    let m = [to_srgb(c[0]) as u32, to_srgb(c[1]) as u32, to_srgb(c[2]) as u32, (c[3] * 255.0).round() as u32];
    for px in img.pixels_mut() {
        for k in 0..4 {
            px.0[k] = (px.0[k] as u32 * m[k] / 255) as u8;
        }
    }
    let _ = std::fs::create_dir_all(cache);
    if img.save(&p).is_ok() {
        p.to_string_lossy().to_string()
    } else {
        file.to_string()
    }
}

pub fn cache_dir() -> PathBuf {
    crate::mount::content_dir().join("gltf_textures")
}

fn node_matrix(n: &Value) -> Mat4 {
    if let Some(m) = n["matrix"].as_array().filter(|m| m.len() == 16) {
        let f: Vec<f32> = m.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
        return Mat4::from_cols_slice(&f);
    }
    let v3 = |k: &str, d: f32| -> Vec3 {
        n[k].as_array()
            .filter(|a| a.len() == 3)
            .map(|a| Vec3::new(a[0].as_f64().unwrap_or(0.0) as f32, a[1].as_f64().unwrap_or(0.0) as f32, a[2].as_f64().unwrap_or(0.0) as f32))
            .unwrap_or(Vec3::splat(d))
    };
    let r = n["rotation"]
        .as_array()
        .filter(|a| a.len() == 4)
        .map(|a| Quat::from_xyzw(a[0].as_f64().unwrap_or(0.0) as f32, a[1].as_f64().unwrap_or(0.0) as f32, a[2].as_f64().unwrap_or(0.0) as f32, a[3].as_f64().unwrap_or(1.0) as f32).normalize())
        .unwrap_or(Quat::IDENTITY);
    Mat4::from_scale_rotation_translation(v3("scale", 1.0), r, v3("translation", 0.0))
}

/// The file's materials as empty-mesh slots (plus a last "no material" slot),
/// with each one's linear color and name.
fn read_materials(g: &Gltf, path: &str, cache: &Path) -> (TriMesh, Vec<[f32; 3]>, Vec<String>, Vec<UvXf>) {
    let mut m = TriMesh::default();
    let (mut colors, mut names, mut xfs) = (Vec::new(), Vec::new(), Vec::new());
    let mats = g.json["materials"].as_array().cloned().unwrap_or_default();
    for mat in &mats {
        let tex = g.image_file(base_texture(mat), path, cache);
        let color = base_color(mat);
        let white = |c: [f32; 4]| c.iter().all(|x| *x > 0.98);
        m.materials.push(match (tex.is_empty(), color) {
            // no picture: show the material's color
            (true, Some(c)) if !white(c) => color_image(c, cache),
            // a picture tinted by its color
            (false, Some(c)) if !white(c) => tinted_image(&tex, c, cache),
            _ => tex,
        });
        colors.push(color.map(|c| [c[0], c[1], c[2]]).unwrap_or([0.8; 3]));
        names.push(mat["name"].as_str().unwrap_or("").to_string());
        xfs.push(UvXf::of(base_info(mat)));
        m.material_normals.push(g.image_file(mat["normalTexture"]["index"].as_u64(), path, cache));
        m.material_alpha.push(match mat["alphaMode"].as_str() {
            Some("MASK") => 1,
            Some("BLEND") => 2,
            _ => 0,
        });
        // metal / rough: glTF's defaults are 1.0 for both when the material leaves them out
        let pbr = &mat["pbrMetallicRoughness"];
        m.material_mr.push(g.image_file(pbr["metallicRoughnessTexture"]["index"].as_u64(), path, cache));
        m.material_occ.push(g.image_file(mat["occlusionTexture"]["index"].as_u64(), path, cache));
        m.material_metal.push(pbr["metallicFactor"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32);
        m.material_rough.push(pbr["roughnessFactor"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32);
    }
    m.materials.push(String::new());
    m.material_normals.push(String::new());
    m.material_alpha.push(0);
    m.material_mr.push(String::new());
    m.material_occ.push(String::new());
    m.material_metal.push(0.0);
    m.material_rough.push(0.85);
    colors.push([0.8; 3]);
    names.push(String::new());
    xfs.push(UvXf::default());
    (m, colors, names, xfs)
}

/// The scene's root nodes (all nodes when the file names no scene).
fn roots(g: &Gltf) -> Vec<usize> {
    let scene = g.json["scene"].as_u64().unwrap_or(0) as usize;
    let r: Vec<usize> = g.json["scenes"][scene]["nodes"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).map(|i| i as usize).collect()).unwrap_or_default();
    if r.is_empty() {
        (0..g.json["nodes"].as_array().map(|a| a.len()).unwrap_or(0)).collect()
    } else {
        r
    }
}

/// Appends a node's triangle primitives to `m` (positions through `xf`).
#[allow(clippy::too_many_arguments)]
fn add_primitives(g: &Gltf, mesh: &Value, xf: Mat4, no_mat: u16, uv_xf: &[UvXf], m: &mut TriMesh, uvs: &mut Vec<Vec2>, uv2: &mut Vec<Vec2>, any_uv2: &mut bool) -> Result<(), String> {
    let flip = xf.determinant() < 0.0;
    // TEXCOORD_1 is a lightmap layout only when no texture reads it
    let lightmap_set = !textures_use_other_sets(&g.json);
    for prim in mesh["primitives"].as_array().into_iter().flatten() {
        if prim["mode"].as_u64().unwrap_or(4) != 4 {
            continue; // only triangle lists
        }
        let Some(pos) = prim["attributes"]["POSITION"].as_u64().and_then(|a| g.floats(a as usize)) else { continue };
        let mat = prim["material"].as_u64().map(|x| x as u16).unwrap_or(no_mat);
        // the picture's own UV set and placement (texCoord, KHR_texture_transform)
        let t = uv_xf.get(mat as usize).copied().unwrap_or_default();
        let uv = prim["attributes"][format!("TEXCOORD_{}", t.set)].as_u64().or_else(|| prim["attributes"]["TEXCOORD_0"].as_u64()).and_then(|a| g.floats(a as usize));
        let lm = if lightmap_set { prim["attributes"]["TEXCOORD_1"].as_u64().and_then(|a| g.floats(a as usize)) } else { None };
        let base = m.pos.len() as u32;
        for p in &pos {
            m.pos.push(xf.transform_point3(Vec3::new(p[0], p[1], p[2])));
        }
        let nrm = prim["attributes"]["NORMAL"].as_u64().and_then(|a| g.floats(a as usize)).filter(|n| n.len() == pos.len());
        match &nrm {
            Some(n) => m.normal.extend(n.iter().map(|n| if n.len() == 3 { crate::mesh::turn_normal(&xf, Vec3::new(n[0], n[1], n[2])) } else { Vec3::ZERO })),
            None => m.normal.extend(std::iter::repeat_n(Vec3::ZERO, pos.len())),
        }
        match &uv {
            Some(u) if u.len() == pos.len() => uvs.extend(u.iter().map(|r| t.apply(Vec2::new(r[0], r[1])))),
            _ => uvs.extend(std::iter::repeat_n(Vec2::ZERO, pos.len())),
        }
        match &lm {
            Some(u) if u.len() == pos.len() => {
                *any_uv2 = true;
                uv2.extend(u.iter().map(|t| Vec2::new(t[0], t[1])))
            }
            _ => uv2.extend(std::iter::repeat_n(Vec2::ZERO, pos.len())),
        }
        let idx: Vec<u32> = match prim["indices"].as_u64() {
            Some(a) => g.indices(a as usize).ok_or("bad index data")?,
            None => (0..pos.len() as u32).collect(),
        };
        for t in idx.chunks_exact(3) {
            if t.iter().any(|i| *i as usize >= pos.len()) {
                continue;
            }
            let tri = if flip { [base + t[0], base + t[2], base + t[1]] } else { [base + t[0], base + t[1], base + t[2]] };
            m.tris.push(tri);
            m.tri_mat.push(mat);
        }
        if m.tris.len() > MAX_TRIS {
            return Err("This model has too many triangles (over 3 million)".into());
        }
    }
    Ok(())
}

/// Reads a .glb / .gltf as scene parts (one per node) for map import.
pub fn load_parts(path: &str) -> Result<crate::scene_import::Scene, String> {
    use crate::scene_import::{Part, PartLight, Scene};
    let g = Gltf::open(path)?;
    let cache = cache_dir();
    let (mats, colors, names, uv_xf) = read_materials(&g, path, &cache);
    let no_mat = (mats.materials.len() - 1) as u16;
    let lights = g.json["extensions"]["KHR_lights_punctual"]["lights"].as_array().cloned().unwrap_or_default();
    let mut parts: Vec<Part> = Vec::new();
    let mut stack: Vec<(usize, Mat4, Option<usize>, u32)> = roots(&g).into_iter().rev().map(|i| (i, Mat4::IDENTITY, None, 0)).collect();
    let mut total = 0usize;
    while let Some((ni, parent_m, parent, depth)) = stack.pop() {
        if depth > 64 {
            continue;
        }
        let node = &g.json["nodes"][ni];
        let world = parent_m * node_matrix(node);
        let mut part = Part { name: node["name"].as_str().unwrap_or("").to_string(), parent, world, ..Default::default() };
        if let Some(mi) = node["mesh"].as_u64() {
            let mut m = TriMesh {
                materials: mats.materials.clone(),
                material_normals: mats.material_normals.clone(),
                material_alpha: mats.material_alpha.clone(),
                material_mr: mats.material_mr.clone(),
                material_occ: mats.material_occ.clone(),
                material_metal: mats.material_metal.clone(),
                material_rough: mats.material_rough.clone(),
                ..Default::default()
            };
            let (mut uvs, mut uv2, mut any2) = (Vec::new(), Vec::new(), false);
            add_primitives(&g, &g.json["meshes"][mi as usize], Mat4::IDENTITY, no_mat, &uv_xf, &mut m, &mut uvs, &mut uv2, &mut any2)?;
            total += m.tris.len();
            if total > MAX_TRIS * 2 {
                return Err("This file has too many triangles for a map".into());
            }
            if part.name.is_empty() {
                part.name = g.json["meshes"][mi as usize]["name"].as_str().unwrap_or("").to_string();
            }
            if !m.tris.is_empty() {
                m.uv = uvs;
                if any2 {
                    m.uv2 = uv2;
                }
                part.colors = colors.clone();
                part.material_names = names.clone();
                part.mesh = Some(m);
            }
        }
        if let Some(li) = node["extensions"]["KHR_lights_punctual"]["light"].as_u64() {
            let l = &lights.get(li as usize).cloned().unwrap_or_default();
            if l["type"].as_str() != Some("directional") {
                let c = l["color"].as_array().map(|a| [0, 1, 2].map(|i| a.get(i).and_then(|x| x.as_f64()).unwrap_or(1.0) as f32)).unwrap_or([1.0; 3]);
                // Anvil writes brightness * 40 (candela)
                part.light = Some(PartLight { color: c, intensity: l["intensity"].as_f64().unwrap_or(40.0) as f32 / 40.0, range_m: l["range"].as_f64().map(|r| r as f32) });
            }
        }
        let me = parts.len();
        parts.push(part);
        for c in node["children"].as_array().into_iter().flatten().filter_map(|x| x.as_u64()).collect::<Vec<_>>().into_iter().rev() {
            stack.push((c as usize, world, Some(me), depth + 1));
        }
    }
    if parts.iter().all(|p| p.mesh.is_none() && p.light.is_none()) && parts.iter().all(|p| crate::scene_import::spawn_kind(&p.name).is_none()) {
        return Err("No meshes in this glTF".into());
    }
    // glTF is meters, Y up, like Anvil's exports; Blender's glTF exporter turns an object's front (-Y) into +Z
    Ok(Scene { parts, forward_local: Vec3::Z, missing: Vec::new(), pictures: Vec::new(), local_fix: Mat4::IDENTITY })
}

/// Loads a .glb / .gltf into one triangle mesh.
pub fn load(path: &str) -> Result<TriMesh, String> {
    let g = Gltf::open(path)?;
    let cache = cache_dir();
    let (mut m, _, _, uv_xf) = read_materials(&g, path, &cache);
    let no_mat = (m.materials.len() - 1) as u16;
    // walk the scene
    let mut stack: Vec<(usize, Mat4, u32)> = roots(&g).into_iter().map(|i| (i, Mat4::IDENTITY, 0)).collect();
    let (mut uvs, mut uv2, mut any2): (Vec<Vec2>, Vec<Vec2>, bool) = (Vec::new(), Vec::new(), false);
    while let Some((ni, parent, depth)) = stack.pop() {
        if depth > 64 {
            continue;
        }
        let node = &g.json["nodes"][ni];
        let world = parent * node_matrix(node);
        for c in node["children"].as_array().into_iter().flatten().filter_map(|x| x.as_u64()) {
            stack.push((c as usize, world, depth + 1));
        }
        let Some(mi) = node["mesh"].as_u64() else { continue };
        add_primitives(&g, &g.json["meshes"][mi as usize], world, no_mat, &uv_xf, &mut m, &mut uvs, &mut uv2, &mut any2)?;
    }
    if m.tris.is_empty() {
        return Err("No triangle meshes in this glTF".into());
    }
    // glTF uv origin is top-left like images; Anvil's sampler is the same (v down)
    // parts without UVs just get no texture (their slot has no image)
    if m.materials.iter().any(|t| !t.is_empty()) {
        m.uv = uvs;
    } else {
        m.materials.clear();
        m.material_normals.clear();
        m.tri_mat.clear();
    }
    Ok(m)
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// An image as a png / jpg file, shrunk to fit `max_tex` (if given).
/// Other formats are converted; anything that can't be read is dropped.
fn portable_image(bytes: &[u8], max_tex: Option<u32>) -> Option<(Vec<u8>, &'static str)> {
    let fmt = image::guess_format(bytes).ok()?;
    let ext = match fmt {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        _ => "",
    };
    if !ext.is_empty() && max_tex.is_none() {
        return Some((bytes.to_vec(), ext));
    }
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    r.limits(crate::texture::image_limits());
    let img = r.decode().ok()?;
    let m = max_tex.unwrap_or(16384);
    if !ext.is_empty() && img.width() <= m && img.height() <= m {
        return Some((bytes.to_vec(), ext));
    }
    let img = if img.width() > m || img.height() > m { img.resize(m, m, image::imageops::FilterType::Triangle) } else { img };
    let mut out = Vec::new();
    if fmt != image::ImageFormat::Jpeg && img.color().has_alpha() {
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some((out, "png"))
    } else {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&img.to_rgb8()).ok()?;
        Some((out, "jpg"))
    }
}

/// A .glb / .gltf made portable, to send to Team Create friends or pack:
/// one .gltf (JSON) plus a single .bin and its textures as separate png / jpg
/// files, all with flat names (no folders). Textures bigger than `max_tex`
/// are shrunk. Every outside file it reads must pass `allow`.
/// Returns (gltf JSON, [(file name, contents)]).
pub fn bundle(path: &str, allow: &dyn Fn(&Path) -> bool, max_tex: Option<u32>) -> Result<(Vec<u8>, Vec<(String, Vec<u8>)>), String> {
    let g = Gltf::open(path)?;
    for b in g.json["buffers"].as_array().into_iter().flatten() {
        if let Some(u) = b["uri"].as_str().filter(|u| !u.starts_with("data:")) {
            if !safe_join(&g.dir, u).is_some_and(|p| allow(&p)) {
                return Err(format!("{u} can't be shared"));
            }
        }
    }
    let tag = format!("{:08x}", fnv(path) as u32);
    let mut json = g.json.clone();
    let mut files = Vec::new();
    let mut image_views = std::collections::HashSet::new();
    let images = g.json["images"].as_array().cloned().unwrap_or_default();
    for (i, img) in images.iter().enumerate() {
        let bytes = if let Some(u) = img["uri"].as_str() {
            if u.starts_with("data:") {
                data_uri(u)
            } else {
                safe_join(&g.dir, u).filter(|p| allow(p)).and_then(|p| std::fs::read(p).ok())
            }
        } else if let Some(bv) = img["bufferView"].as_u64() {
            image_views.insert(bv as usize);
            g.view(bv as usize).map(|(b, _)| b.to_vec())
        } else {
            None
        };
        json["images"][i] = match bytes.and_then(|b| portable_image(&b, max_tex)) {
            Some((b, ext)) => {
                let name = format!("{tag}_tex{i}.{ext}");
                files.push((name.clone(), b));
                serde_json::json!({ "uri": name })
            }
            None => serde_json::json!({}),
        };
    }
    // one new buffer with every view the mesh data uses (embedded images now
    // live in their own files, so their bytes are left out)
    let mut used = std::collections::HashSet::new();
    for a in g.json["accessors"].as_array().into_iter().flatten() {
        for v in [&a["bufferView"], &a["sparse"]["indices"]["bufferView"], &a["sparse"]["values"]["bufferView"]] {
            if let Some(v) = v.as_u64() {
                used.insert(v as usize);
            }
        }
    }
    let mut bin: Vec<u8> = vec![0];
    let views = g.json["bufferViews"].as_array().cloned().unwrap_or_default();
    for i in 0..views.len() {
        let keep = used.contains(&i) || !image_views.contains(&i);
        match g.view(i).filter(|_| keep) {
            Some((data, _)) => {
                while bin.len() % 4 != 0 {
                    bin.push(0);
                }
                json["bufferViews"][i]["buffer"] = 0.into();
                json["bufferViews"][i]["byteOffset"] = bin.len().into();
                bin.extend_from_slice(data);
            }
            None => json["bufferViews"][i] = serde_json::json!({ "buffer": 0, "byteOffset": 0, "byteLength": 1 }),
        }
    }
    let bin_name = format!("{tag}_mesh.bin");
    json["buffers"] = serde_json::json!([{ "uri": bin_name, "byteLength": bin.len() }]);
    files.push((bin_name, bin));
    Ok((serde_json::to_vec(&json).map_err(|e| e.to_string())?, files))
}

/// Every file a .gltf points at (buffer and image `uri`s that aren't data:).
pub fn referenced_files(json: &Value) -> Vec<String> {
    ["buffers", "images"].iter().flat_map(|k| json[*k].as_array().cloned().unwrap_or_default()).filter_map(|v| v["uri"].as_str().map(|s| s.to_string())).filter(|u| !u.starts_with("data:")).collect()
}
