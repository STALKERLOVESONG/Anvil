use crate::csg::box_minus;
use crate::export_roblox;
use crate::export_unity;
use crate::map::{Hole, Kind, Map, Material, Object, Shape, TextureDef};
use crate::mesh::{primitive, unit_wedge, ModelCache, TriMesh};
use crate::playtest::{Play, PlayInput};
use crate::plugins::{Hit, PluginHost};
use crate::polymesh;
use crate::settings::Settings;
use glam::{Mat3, Vec2, Vec3};
use std::collections::HashMap;

fn out_dir(sub: &str) -> std::path::PathBuf {
    let d = std::env::var("ANVIL_TEST_OUT").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir().join("anvil_tests")).join(sub);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Every non-degenerate triangle of a convex solid must face away from its interior.
fn assert_outward(name: &str, m: &TriMesh) {
    // vertex centroid: strictly inside every convex primitive (unlike the
    // bounding-box center, which lies on a wedge's slope)
    let inside = m.pos.iter().copied().sum::<Vec3>() / m.pos.len() as f32;
    for t in &m.tris {
        let (a, b, c) = (m.pos[t[0] as usize], m.pos[t[1] as usize], m.pos[t[2] as usize]);
        let n = (b - a).cross(c - a);
        if n.length() < 1e-7 {
            continue;
        }
        let centroid = (a + b + c) / 3.0;
        assert!(n.dot(centroid - inside) > 0.0, "{name}: inward-facing triangle {t:?}");
    }
}

#[test]
fn primitives_face_outward() {
    for shape in [Shape::Box, Shape::Wedge, Shape::Cylinder, Shape::Sphere] {
        let m = primitive(shape, Vec3::new(4.0, 2.0, 6.0), 1);
        assert!(!m.tris.is_empty());
        assert_outward(shape.label(), &m);
    }
    assert_outward("Stairs", &primitive(Shape::Stairs, Vec3::ONE, 1));
}

fn sample_map() -> Map {
    let mut map = Map::default();
    map.name = "Sample".into();
    for (i, shape) in Shape::ALL.into_iter().enumerate() {
        let mut o = Object::new(Kind::Brush { shape, size: Vec3::new(4.0, 6.0, 8.0), steps: 4, holes: Vec::new() }, Vec3::new(i as f32 * 10.0, 3.0, 0.0), [200, 100, 50], Material::Brick);
        o.rot.y = 30.0;
        map.add(o);
    }
    map.add(Object::new(Kind::Light { range: 20.0, brightness: 2.0 }, Vec3::new(0.0, 8.0, 0.0), [255, 240, 200], Material::Neon));
    map.add(Object::new(Kind::Spawn { size: Vec3::new(6.0, 1.0, 6.0) }, Vec3::new(0.0, 0.5, 10.0), [90, 200, 110], Material::SmoothPlastic));
    map.add(Object::new(Kind::Prop { model: "missing_model.obj".into(), scale: Vec3::ONE, roblox_mesh_id: "1234567".into() }, Vec3::new(0.0, 0.0, -10.0), [255, 255, 255], Material::Plastic));
    map
}

#[test]
fn map_round_trips_through_json() {
    let mut map = sample_map();
    let f = map.add_folder("House", None);
    map.objects[0].folder = Some(f);
    map.add_texture(TextureDef::new("bricks".into(), "bricks.png".into()));
    let p = out_dir("roundtrip").join("m.anvil");
    map.save(&p).unwrap();
    let back = Map::load(&p).unwrap();
    assert_eq!(back.objects, map.objects);
    assert_eq!(back.folders, map.folders);
    assert_eq!(back.textures, map.textures);
    assert_eq!(back.next_id, map.next_id);
}

#[test]
fn door_hole_splits_wall_into_three_pieces() {
    // 10 wide, 10 tall, 1 thick wall; 2x6 door at the bottom middle, cut through
    let size = Vec3::new(10.0, 10.0, 1.0);
    let hole = Hole { min: Vec3::new(-1.0, -5.1, -0.6), max: Vec3::new(1.0, 1.0, 0.6) };
    let pieces = box_minus(size, &[hole]);
    assert_eq!(pieces.len(), 3, "left, right and lintel: {pieces:?}");
    let vol: f32 = pieces.iter().map(|(a, b)| (*b - *a).x * (*b - *a).y * (*b - *a).z).sum();
    assert!((vol - (100.0 - 2.0 * 6.0)).abs() < 1e-3, "volume {vol}");
    // a window (hole fully inside on X/Y) needs four pieces
    let win = Hole { min: Vec3::new(-1.0, -1.0, -0.6), max: Vec3::new(1.0, 1.0, 0.6) };
    assert_eq!(box_minus(size, &[win]).len(), 4);
    // no hole -> the box itself
    assert_eq!(box_minus(size, &[]).len(), 1);
}

#[test]
fn wedge_pairs_rebuild_the_triangle() {
    // Each wedge's sloped profile, in our WedgePart convention (tall side at +Z),
    // must lie inside the source triangle and together cover its area. This
    // checks our wedge orientation against the classic Roblox triangle method.
    let tris = [[Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0), Vec3::new(3.0, 7.0, 2.0)], [Vec3::new(1.0, 2.0, 3.0), Vec3::new(-4.0, 5.0, 1.0), Vec3::new(2.0, -3.0, 6.0)]];
    let wedge = unit_wedge();
    for t in tris {
        let area = (t[1] - t[0]).cross(t[2] - t[0]).length() * 0.5;
        let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize();
        let mut total = 0.0;
        for (size, pos, rot) in export_roblox::tri_wedges(t[0], t[1], t[2], 0.0) {
            assert!((rot.determinant() - 1.0).abs() < 1e-4, "rotation must be proper");
            // profile corners: unit wedge vertices on the x = -0.5 side, at x = 0 plane
            let mut corners: Vec<Vec3> = wedge.pos.iter().filter(|p| p.x < 0.0).map(|p| pos + rot * (Vec3::new(0.0, p.y, p.z) * size)).collect();
            corners.dedup_by(|a, b| (*a - *b).length() < 1e-4);
            for c in &corners {
                // inside the triangle: barycentric coords >= 0
                let (a, b, cc) = (t[0], t[1], t[2]);
                let w0 = (b - *c).cross(cc - *c).dot(n);
                let w1 = (cc - *c).cross(a - *c).dot(n);
                let w2 = (a - *c).cross(b - *c).dot(n);
                assert!(w0 >= -1e-3 && w1 >= -1e-3 && w2 >= -1e-3, "wedge corner {c} outside triangle {t:?}");
            }
            total += size.y * size.z * 0.5;
        }
        assert!((total - area).abs() < 1e-3 * area.max(1.0), "wedges cover {total}, triangle {area}");
    }
}

#[test]
fn concave_footprint_triangulates_and_extrudes() {
    // L-shaped room
    let pts = [(0.0, 0.0), (8.0, 0.0), (8.0, 4.0), (4.0, 4.0), (4.0, 8.0), (0.0, 8.0)].map(|(x, z)| Vec3::new(x, 0.0, z));
    let (verts, faces, center) = polymesh::prism(&pts, 0.0, 2.0);
    assert!((center.y - 1.0).abs() < 1e-5);
    let top = &faces[0];
    let tris = polymesh::triangulate(&verts, top);
    assert_eq!(tris.len(), 4);
    let area: f32 = tris.iter().map(|t| (verts[t[1] as usize] - verts[t[0] as usize]).cross(verts[t[2] as usize] - verts[t[0] as usize]).y * 0.5).sum();
    assert!((area - 48.0).abs() < 1e-3, "top area {area} (must be +Y facing and cover the L)");
    // every face points away from the solid (check against the prism's side midpoint direction)
    let m = polymesh::poly_trimesh(&verts, &faces);
    let total_vol: f32 = m
        .tris
        .iter()
        .map(|t| {
            let (a, b, c) = (m.pos[t[0] as usize], m.pos[t[1] as usize], m.pos[t[2] as usize]);
            a.dot(b.cross(c)) / 6.0
        })
        .sum();
    assert!((total_vol - 96.0).abs() < 1e-2, "signed volume {total_vol} (positive = outward winding)");

    // extruding the top face keeps the mesh closed and adds 6 side quads
    let (mut v, mut f) = (verts.clone(), faces.clone());
    polymesh::extrude(&mut v, &mut f, &[0], 3.0);
    assert_eq!(f.len(), faces.len() + 6);
    let m2 = polymesh::poly_trimesh(&v, &f);
    let vol2: f32 = m2
        .tris
        .iter()
        .map(|t| {
            let (a, b, c) = (m2.pos[t[0] as usize], m2.pos[t[1] as usize], m2.pos[t[2] as usize]);
            a.dot(b.cross(c)) / 6.0
        })
        .sum();
    assert!((vol2 - 48.0 * 5.0).abs() < 1e-2, "extruded volume {vol2}");
}

#[test]
fn box_poly_and_weld_are_closed() {
    let (v, f) = polymesh::box_poly(Vec3::new(2.0, 4.0, 6.0));
    let m = polymesh::poly_trimesh(&v, &f);
    let vol: f32 = m.tris.iter().map(|t| m.pos[t[0] as usize].dot(m.pos[t[1] as usize].cross(m.pos[t[2] as usize])) / 6.0).sum();
    assert!((vol - 48.0).abs() < 1e-3);
    let (wv, wf) = polymesh::weld(&primitive(Shape::Wedge, Vec3::new(2.0, 2.0, 2.0), 1));
    assert_eq!(wv.len(), 6);
    assert_eq!(wf.len(), 5, "wedge = 3 quads + 2 triangles after welding");
}

fn plugin_index(host: &PluginHost, file: &str) -> usize {
    host.plugins.iter().position(|p| p.file == file).unwrap_or_else(|| panic!("{file} not loaded; log: {:?}", host.log))
}

#[test]
fn snap_to_part_plugin_snaps_flush() {
    let mut host = PluginHost::new();
    let idx = plugin_index(&host, "snap_to_part.rhai");
    let mut map = Map::default();
    let a = map.add(Object::brush(Shape::Box, Vec3::new(2.0, 4.0, 2.0), Vec3::new(0.0, 2.0, 0.0), [1, 2, 3], Material::Plastic));
    let b = map.add(Object::brush(Shape::Box, Vec3::new(2.0, 4.0, 2.0), Vec3::new(10.0, 2.0, 0.0), [1, 2, 3], Material::Plastic));
    let mut bounds = HashMap::new();
    bounds.insert(a, (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 4.0, 1.0)));
    // drag b to x=2.6 (gap of 0.6 to a): should snap flush to x=2 (delta -7.4 -> -8)
    let (bmin, bmax) = (Vec3::new(9.0, 0.0, -1.0), Vec3::new(11.0, 4.0, 1.0));
    let d = host.adjust_move(idx, &map, &ModelCache::default(), &[b], 1.0, bounds.clone(), bmin, bmax, Vec3::new(-7.4, 0.0, 0.0));
    assert!((d.x + 8.0).abs() < 1e-4, "snapped delta {d}");
    // drag b into a (overlap) -> pushed out to flush
    let d = host.adjust_move(idx, &map, &ModelCache::default(), &[b], 1.0, bounds, bmin, bmax, Vec3::new(-9.5, 0.0, 0.0));
    assert!((d.x + 8.0).abs() < 1e-4 || (d.x + 12.0).abs() < 1e-4, "pushed-out delta {d}");
}

#[test]
fn align_sizes_plugin_stretches_to_edge() {
    let mut host = PluginHost::new();
    let idx = plugin_index(&host, "align_sizes.rhai");
    let mut map = Map::default();
    // floor 10 wide centered at 0 (x -5..5), wall at x = 8
    let floor = map.add(Object::brush(Shape::Box, Vec3::new(10.0, 1.0, 10.0), Vec3::new(0.0, -0.5, 0.0), [1, 2, 3], Material::Plastic));
    let wall = map.add(Object::brush(Shape::Box, Vec3::new(1.0, 10.0, 10.0), Vec3::new(8.0, 5.0, 0.0), [1, 2, 3], Material::Plastic));
    let models = ModelCache::default();
    // first click: the floor's +X top edge; second: the wall's -X bottom edge
    let h1 = Hit { id: floor, point: Vec3::new(5.0, 0.0, 0.0), normal: Vec3::X, edge: (Vec3::new(5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, 5.0)) };
    let h2 = Hit { id: wall, point: Vec3::new(7.5, 0.0, 0.0), normal: Vec3::NEG_X, edge: (Vec3::new(7.5, 0.0, -5.0), Vec3::new(7.5, 0.0, 5.0)) };
    let o1 = host.tool_click(idx, &map, &models, &[], 1.0, HashMap::new(), &h1);
    assert!(!o1.has_changes());
    let o2 = host.tool_click(idx, &map, &models, &[], 1.0, HashMap::new(), &h2);
    assert!(o2.has_changes(), "no change; status {:?} log {:?}", o2.status, host.log);
    let mut m = map.clone();
    o2.apply_to(&mut m);
    let f = m.get(floor).unwrap();
    let Kind::Brush { size, .. } = f.kind else { panic!() };
    assert!((size.x - 12.5).abs() < 1e-3, "floor width {}", size.x);
    assert!((f.pos.x - 1.25).abs() < 1e-3, "floor center {}", f.pos.x); // -5 .. 7.5
}

#[test]
fn player_lands_on_floor_and_is_blocked_by_wall() {
    let mut map = Map::default();
    map.add(Object::brush(Shape::Box, Vec3::new(40.0, 1.0, 40.0), Vec3::new(0.0, -0.5, 0.0), [1, 2, 3], Material::Plastic));
    map.add(Object::brush(Shape::Box, Vec3::new(1.0, 10.0, 40.0), Vec3::new(5.0, 5.0, 0.0), [1, 2, 3], Material::Plastic));
    let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
    // spawn above the floor facing +X (yaw = pi/2 looks along +X)
    let mut p = Play::new(&scene, Vec3::new(0.0, 6.0, 0.0), std::f32::consts::FRAC_PI_2, 1.0);
    for _ in 0..120 {
        p.step(&PlayInput::default(), 1.0 / 60.0);
    }
    assert!(p.grounded, "should be standing");
    assert!(p.pos.y.abs() < 0.1, "feet at floor top, got {}", p.pos.y);
    let walk = PlayInput { forward: 1.0, ..Default::default() };
    for _ in 0..180 {
        p.step(&walk, 1.0 / 60.0);
    }
    assert!(p.pos.x < 4.5 && p.pos.x > 3.0, "stopped by the wall at x≈3.5, got {}", p.pos.x);
}

#[test]
fn glb_is_well_formed() {
    let m = primitive(Shape::Box, Vec3::ONE, 1);
    let g = crate::glb::mesh_to_glb(&m, 1.0, "box");
    assert_eq!(&g[0..4], b"glTF");
    assert_eq!(u32::from_le_bytes(g[8..12].try_into().unwrap()) as usize, g.len());
    let jlen = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
    let json: serde_json::Value = serde_json::from_slice(&g[20..20 + jlen]).unwrap();
    assert_eq!(json["accessors"][0]["count"], 36);
    let blen = u32::from_le_bytes(g[20 + jlen..24 + jlen].try_into().unwrap()) as usize;
    assert_eq!(blen, json["buffers"][0]["byteLength"].as_u64().unwrap() as usize);
}

#[test]
fn open_cloud_multipart_body() {
    let c = crate::cloud::Creator { group: false, id: "42".into() };
    let body = crate::cloud::multipart_body("BOUND", "Decal", "bricks", "desc", &c, "bricks.png", "image/png", b"PNGDATA");
    let s = String::from_utf8_lossy(&body);
    assert!(s.starts_with("--BOUND\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n"));
    let json_line = s.split("\r\n").nth(3).unwrap();
    let v: serde_json::Value = serde_json::from_str(json_line).unwrap();
    assert_eq!(v["assetType"], "Decal");
    assert_eq!(v["creationContext"]["creator"]["userId"], "42");
    assert!(s.contains("name=\"fileContent\"; filename=\"bricks.png\"\r\nContent-Type: image/png\r\n\r\nPNGDATA\r\n--BOUND--\r\n"));
}

fn rich_map() -> Map {
    let mut map = sample_map();
    let folder = map.add_folder("House", None);
    let sub = map.add_folder("Upstairs", Some(folder));
    let tex = map.add_texture(TextureDef { roblox_image_id: "111".into(), ..TextureDef::new("bricks".into(), "bricks.png".into()) });
    let mut metal = TextureDef::new("plate".into(), "plate.png".into());
    metal.metallic = true;
    metal.roblox_image_id = "222".into();
    let metal = map.add_texture(metal);
    let mut wall = Object::brush(Shape::Box, Vec3::new(10.0, 10.0, 1.0), Vec3::new(0.0, 5.0, 20.0), [255, 255, 255], Material::Brick);
    if let Kind::Brush { holes, .. } = &mut wall.kind {
        holes.push(Hole { min: Vec3::new(-1.0, -5.1, -0.6), max: Vec3::new(1.0, 1.0, 0.6) });
    }
    wall.texture = Some(tex);
    wall.folder = Some(folder);
    map.add(wall);
    let (v, f, c) = polymesh::prism(&[Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 4.0)], 0.0, 1.0);
    let mut mesh = Object::new(Kind::Mesh { verts: v, faces: f }, c + Vec3::new(30.0, 0.0, 0.0), [100, 100, 100], Material::Metal);
    mesh.texture = Some(metal);
    mesh.folder = Some(sub);
    map.add(mesh);
    let mut decal = Object::new(Kind::Decal { size: Vec2::new(2.0, 2.0) }, Vec3::new(0.0, 5.0, 20.6), [255, 255, 255], Material::SmoothPlastic);
    decal.texture = Some(tex);
    map.add(decal);
    map
}

#[test]
fn roblox_export_is_complete() {
    let map = rich_map();
    let mut cache = ModelCache::default();
    let settings = Settings::default();
    let nodes = export_roblox::build_nodes(&map, &mut cache, &settings);

    let xml = export_roblox::to_rbxmx(&nodes, &map.name);
    assert!(xml.starts_with("<roblox"));
    assert_eq!(xml.matches("<Item ").count(), xml.matches("</Item>").count());
    for class in ["\"Part\"", "\"WedgePart\"", "\"SpawnLocation\"", "\"PointLight\"", "\"SpecialMesh\"", "\"MaterialVariant\"", "\"Texture\"", "\"Decal\""] {
        assert!(xml.contains(class), "missing {class}");
    }
    assert!(xml.contains("rbxassetid://1234567"));
    assert!(xml.contains("<string name=\"Name\">House</string>") && xml.contains("<string name=\"Name\">Upstairs</string>"));
    assert!(xml.contains("<string name=\"MaterialVariantSerialized\">Anvil_plate</string>"));
    assert!(xml.contains("<string name=\"Name\">Piece3</string>"), "door wall should be 3 pieces");

    let lua = export_roblox::to_luau(&nodes, &map.name);
    assert_eq!(lua.matches("\ndo\n").count() + lua.starts_with("do\n") as usize, lua.matches("\nend\n").count());
    assert!(lua.contains("Enum.PartType.Cylinder"));
    assert!(lua.contains("game:GetService(\"MaterialService\")"));
    assert!(lua.contains("Enum.NormalId.Back"));

    let dir = out_dir("roblox");
    std::fs::write(dir.join("sample.rbxmx"), &xml).unwrap();
    std::fs::write(dir.join("sample.lua"), &lua).unwrap();
}

#[test]
fn unity_export_writes_obj_mtl_and_script() {
    let map = rich_map();
    let mut cache = ModelCache::default();
    let settings = Settings::default();
    let dir = out_dir("unity");
    let msg = export_unity::export(&map, &mut cache, &settings, &dir.join("sample.obj")).unwrap();
    assert!(msg.contains("9 objects"), "{msg}"); // 5 brushes + prop + wall + mesh + decal
    let obj = std::fs::read_to_string(dir.join("sample.obj")).unwrap();
    let v = obj.lines().filter(|l| l.starts_with("v ")).count();
    let vn = obj.lines().filter(|l| l.starts_with("vn ")).count();
    let vt = obj.lines().filter(|l| l.starts_with("vt ")).count();
    assert!(vt > 0, "textured objects need UVs");
    for l in obj.lines().filter(|l| l.starts_with("f ")) {
        for part in l[2..].split_whitespace() {
            let idx: Vec<&str> = part.split('/').collect();
            let vi: usize = idx[0].parse().unwrap();
            let ni: usize = idx[2].parse().unwrap();
            assert!(vi >= 1 && vi <= v && ni >= 1 && ni <= vn, "bad face {l}");
            if !idx[1].is_empty() {
                let ti: usize = idx[1].parse().unwrap();
                assert!(ti >= 1 && ti <= vt, "bad uv index {l}");
            }
        }
    }
    assert!(obj.contains("o House__"), "folder prefix");
    let mtl = std::fs::read_to_string(dir.join("sample.mtl")).unwrap();
    assert!(mtl.contains("newmtl Brick_c86432"));
    assert!(mtl.contains("Pm 1"), "metallic texture");
    let cs = std::fs::read_to_string(dir.join("sample_AnvilEntities.cs")).unwrap();
    assert!(cs.contains("LightType.Point") && cs.contains("\"Respawn\""));
}

/// Minimal uncompressed PNG writer (stored deflate blocks) for test snapshots.
fn write_png(path: &std::path::Path, w: usize, h: usize, rgba: &[u8]) {
    let img = image::RgbaImage::from_raw(w as u32, h as u32, rgba.to_vec()).unwrap();
    img.save(path).unwrap();
}

#[test]
fn renders_textured_scene() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    use eframe::egui;
    let dir = out_dir("render");
    // checker texture + bumpy normal map + an alpha "paper" decal
    let checker = image::RgbaImage::from_fn(64, 64, |x, y| if (x / 8 + y / 8) % 2 == 0 { image::Rgba([200, 60, 40, 255]) } else { image::Rgba([240, 220, 200, 255]) });
    checker.save(dir.join("checker.png")).unwrap();
    let normal = image::RgbaImage::from_fn(64, 64, |x, _| {
        let s = ((x as f32 / 64.0) * std::f32::consts::TAU * 4.0).sin();
        image::Rgba([(128.0 + s * 90.0) as u8, 128, 230, 255])
    });
    normal.save(dir.join("normal.png")).unwrap();
    let paper = image::RgbaImage::from_fn(64, 64, |x, y| {
        let d = ((x as f32 - 32.0).powi(2) + (y as f32 - 32.0).powi(2)).sqrt();
        if d < 28.0 {
            image::Rgba([30, 30, 30, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    paper.save(dir.join("paper.png")).unwrap();

    let mut map = Map::default();
    let mut t = TextureDef::new("checker".into(), dir.join("checker.png").to_string_lossy().to_string());
    t.normal_map = dir.join("normal.png").to_string_lossy().to_string();
    let tex = map.add_texture(t);
    let decal_tex = map.add_texture(TextureDef::new("paper".into(), dir.join("paper.png").to_string_lossy().to_string()));
    map.add(Object::brush(Shape::Box, Vec3::new(60.0, 1.0, 40.0), Vec3::new(10.0, -0.5, 0.0), [110, 112, 118], Material::Slate));
    let mut wall = Object::brush(Shape::Box, Vec3::new(16.0, 10.0, 1.0), Vec3::new(4.0, 5.0, -4.0), [255, 255, 255], Material::Brick);
    if let Kind::Brush { holes, .. } = &mut wall.kind {
        holes.push(Hole { min: Vec3::new(-2.0, -5.1, -0.6), max: Vec3::new(2.0, 2.0, 0.6) });
    }
    wall.texture = Some(tex);
    map.add(wall);
    let mut d = Object::new(Kind::Decal { size: Vec2::new(3.0, 3.0) }, Vec3::new(-1.0, 0.03, 3.0), [255, 255, 255], Material::SmoothPlastic);
    d.set_rotation(glam::Quat::from_mat3(&Mat3::from_cols(Vec3::X, Vec3::NEG_Z, Vec3::Y)));
    d.texture = Some(decal_tex);
    map.add(d);
    let (v, f, c) = polymesh::prism(&[Vec3::new(14.0, 0.0, 0.0), Vec3::new(22.0, 0.0, 0.0), Vec3::new(22.0, 0.0, 6.0), Vec3::new(18.0, 0.0, 3.0), Vec3::new(14.0, 0.0, 6.0)], 0.0, 3.0);
    map.add(Object::new(Kind::Mesh { verts: v, faces: f }, c, [90, 160, 220], Material::Plastic));

    let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
    let ctx = egui::Context::default();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 450.0));
    let cam = Camera::looking_at(Vec3::new(-6.0, 14.0, 22.0), Vec3::new(8.0, 2.0, 0.0));
    let opts = RenderOpts { fov: 70.0, grid: 1.0, plane_y: 0.0, show_grid: true, outlines: true, bg: [58, 66, 80], scale: 1.0, filter: true, lighting: Default::default() };
    let mut r = Renderer::default();
    let mut tc = crate::texture::TexCache::default();
    r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
    let (w, h, px) = r.pixels();
    let bg = px.chunks_exact(4).filter(|p| p[0] == 58 && p[1] == 66 && p[2] == 80).count();
    assert!(bg < w * h * 9 / 10, "almost nothing was drawn");
    // the checker must actually show up (both of its colors' hues present)
    let reddish = px.chunks_exact(4).filter(|p| p[0] > 120 && p[1] < 80 && p[2] < 70).count();
    assert!(reddish > 200, "checker texture not visible ({reddish} px)");
    write_png(&dir.join("render3d.png"), w, h, px);
}

/// Drives the bundled Transform Gizmo plugin exactly like the editor does.
mod gizmo {
    use super::*;
    use crate::plugins::{event_map, DrawCmd, ViewInfo};
    use crate::view2d::{View2D, ViewKind};
    use eframe::egui::{pos2, vec2, Pos2, Rect};

    fn setup() -> (PluginHost, usize, Map, u64, ViewInfo) {
        let host = PluginHost::new();
        let idx = plugin_index(&host, "transform_gizmo.rhai");
        let mut map = Map::default();
        let id = map.add(Object::brush(Shape::Box, Vec3::new(2.0, 2.0, 2.0), Vec3::new(0.0, 1.0, 0.0), [1, 2, 3], Material::Plastic));
        let mut v = View2D::new(ViewKind::Top);
        v.center = Vec2::ZERO;
        v.zoom = 8.0;
        let view = ViewInfo::Ortho { view: v, rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)) };
        (host, idx, map, id, view)
    }

    /// pointer_down at `a`, drag to `b`, release. Returns the final map.
    fn drag(host: &mut PluginHost, idx: usize, map: Map, id: u64, view: ViewInfo, a: Pos2, b: Pos2) -> Map {
        let models = ModelCache::default();
        let mut map = map;
        let (out, taken) = host.gizmo_event(idx, "pointer_down", &map, &models, &[id], 1.0, HashMap::new(), view, event_map(&view, a, false, false, false));
        assert!(taken, "gizmo should grab the handle at {a:?}; log {:?}", host.log);
        out.apply_to(&mut map);
        for step in 1..=4 {
            let p = a + (b - a) * (step as f32 / 4.0);
            let (out, _) = host.gizmo_event(idx, "pointer_drag", &map, &models, &[id], 1.0, HashMap::new(), view, event_map(&view, p, false, false, false));
            out.apply_to(&mut map);
        }
        let (out, _) = host.gizmo_event(idx, "pointer_up", &map, &models, &[id], 1.0, HashMap::new(), view, event_map(&view, b, false, false, false));
        out.apply_to(&mut map);
        map
    }

    #[test]
    fn draws_handles() {
        let (mut host, idx, map, id, view) = setup();
        let cmds = host.gizmo_draw(idx, &map, &ModelCache::default(), &[id], 1.0, HashMap::new(), view);
        let lines = cmds.iter().filter(|c| matches!(c, DrawCmd::Line { .. })).count();
        assert!(lines >= 2, "expected X and Z arrows in the top view, got {cmds:?}; log {:?}", host.log);
    }

    #[test]
    fn misses_return_false() {
        let (mut host, idx, map, id, view) = setup();
        let (_, taken) = host.gizmo_event(idx, "pointer_down", &map, &ModelCache::default(), &[id], 1.0, HashMap::new(), view, event_map(&view, pos2(700.0, 100.0), false, false, false));
        assert!(!taken, "clicks away from the handles must fall through to the editor");
    }

    #[test]
    fn plugin_plane_square_moves_in_the_plane() {
        let (mut host, idx, map, id, view) = setup();
        let units = view.units_per_pixel(Vec3::new(0.0, 1.0, 0.0));
        let s = units * 85.0;
        // the XZ square (facing the top view) sits between the X and Z arrows
        let corner = |a: f32| view.project(Vec3::new(a * s, 1.0, a * s)).unwrap();
        let mid = corner(0.32);
        let target = mid + vec2(40.0, 24.0);
        let m = drag(&mut host, idx, map, id, view, mid, target);
        let p = m.get(id).unwrap().pos;
        let (o0, _) = view.ray(mid);
        let (o1, _) = view.ray(target);
        let want = o1 - o0;
        assert!(p.y == 1.0, "Y stays put: {p}");
        assert!((p.x - want.x.round()).abs() < 1e-4 && (p.z - want.z.round()).abs() < 1e-4, "moved {p}, mouse moved {want}");
    }

    #[test]
    fn move_arrow_moves_along_x_with_snapping() {
        let (mut host, idx, map, id, view) = setup();
        let c = pos2(400.0, 300.0);
        // grab the X arrow halfway, drag 80 px right = 10 units at zoom 8
        let m = drag(&mut host, idx, map, id, view, c + vec2(50.0, 0.0), c + vec2(131.0, 3.0));
        let p = m.get(id).unwrap().pos;
        assert!((p.x - 10.0).abs() < 1e-4 && p.y == 1.0 && p.z.abs() < 1e-4, "moved to {p}");
    }

    #[test]
    fn ring_rotates_around_y() {
        let (mut host, idx, map, id, view) = setup();
        host.set_gizmo("rotate", false);
        let c = pos2(400.0, 300.0);
        let r = 0.8 * 85.0;
        let at = |deg: f32| c + vec2(deg.to_radians().cos(), deg.to_radians().sin()) * r;
        // a quarter turn counter-clockwise on screen (seen from above) = +90 degrees about Y
        let m = drag(&mut host, idx, map, id, view, at(-45.0), at(-135.0));
        let rot = m.get(id).unwrap().rot;
        assert!((rot.y - 90.0).abs() < 1e-3 && rot.x.abs() < 1e-3 && rot.z.abs() < 1e-3, "rotation {rot}");
    }

    #[test]
    fn scale_handle_doubles_width() {
        let (mut host, idx, map, id, view) = setup();
        host.set_gizmo("scale", false);
        let c = pos2(400.0, 300.0);
        let m = drag(&mut host, idx, map, id, view, c + vec2(50.0, 0.0), c + vec2(135.0, 0.0));
        let o = m.get(id).unwrap();
        let Kind::Brush { size, .. } = o.kind else { panic!() };
        assert!((size.x - 4.0).abs() < 1e-4 && size.y == 2.0 && size.z == 2.0, "size {size}");
        assert!(o.pos.x.abs() < 1e-4, "scaling about the center keeps it in place: {}", o.pos);
    }
}

/// Building walls: no two pieces may overlap and the outline must be fully covered.
mod corners {
    use super::*;
    use crate::building::house_walls;

    fn contains(o: &Object, p: Vec3, shrink: f32) -> bool {
        match &o.kind {
            Kind::Brush { size, .. } => {
                let l = o.to_local(p);
                l.x.abs() < size.x * 0.5 - shrink && l.z.abs() < size.z * 0.5 - shrink
            }
            Kind::Mesh { verts, faces } => {
                // point in the (convex) top face, in world XZ
                let top: Vec<Vec3> = faces[0].iter().map(|&i| o.to_world(verts[i as usize])).collect();
                let n = top.len();
                let mut sign = 0.0f32;
                for i in 0..n {
                    let (a, b) = (top[i], top[(i + 1) % n]);
                    let c = (b.x - a.x) * (p.z - a.z) - (b.z - a.z) * (p.x - a.x);
                    let len = ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt().max(1e-6);
                    if c.abs() / len < shrink {
                        return false;
                    }
                    if sign == 0.0 {
                        sign = c.signum();
                    } else if c.signum() != sign {
                        return false;
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn check(name: &str, pts: &[Vec3]) {
        let t = 1.0;
        let parts = house_walls(pts, t, 10.0, 0.0, [1, 2, 3], Material::Plastic);
        // no overlaps: sample a grid over the whole area
        let (mn, mx) = pts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        let mut x = mn.x - 2.0;
        while x < mx.x + 2.0 {
            let mut z = mn.z - 2.0;
            while z < mx.z + 2.0 {
                let p = Vec3::new(x, 5.0, z);
                let n = parts.iter().filter(|o| contains(o, p, 1e-3)).count();
                assert!(n <= 1, "{name}: {n} pieces overlap at {p}");
                z += 0.071;
            }
            x += 0.073;
        }
        // no gaps: walk every edge of the outline across the wall's thickness
        let k = pts.len();
        for i in 0..k {
            let (a, b) = (pts[i], pts[(i + 1) % k]);
            let d = (b - a).normalize();
            let nrm = Vec3::new(-d.z, 0.0, d.x);
            let len = (b - a).length();
            let mut s = 0.0;
            while s <= len {
                for off in [-0.45 * t, 0.0, 0.45 * t] {
                    let p = a + d * s + nrm * off + Vec3::Y * 5.0;
                    assert!(parts.iter().any(|o| contains(o, p, -1e-3)), "{name}: gap at {p}");
                }
                s += 0.25;
            }
        }
    }

    #[test]
    fn rectangle_has_clean_corners() {
        check("rect", &[Vec3::new(0.0, 0.0, 0.0), Vec3::new(16.0, 0.0, 0.0), Vec3::new(16.0, 0.0, 12.0), Vec3::new(0.0, 0.0, 12.0)]);
        // counter-wound outline too
        check("rect-rev", &[Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 12.0), Vec3::new(16.0, 0.0, 12.0), Vec3::new(16.0, 0.0, 0.0)]);
        let parts = house_walls(&[Vec3::ZERO, Vec3::new(16.0, 0.0, 0.0), Vec3::new(16.0, 0.0, 12.0), Vec3::new(0.0, 0.0, 12.0)], 1.0, 10.0, 0.0, [1, 2, 3], Material::Plastic);
        assert_eq!(parts.len(), 4, "right angles need no corner pieces");
    }

    #[test]
    fn l_shape_has_clean_corners() {
        let pts = [(0.0, 0.0), (12.0, 0.0), (12.0, 6.0), (6.0, 6.0), (6.0, 12.0), (0.0, 12.0)].map(|(x, z)| Vec3::new(x, 0.0, z));
        check("L", &pts);
    }

    #[test]
    fn angled_outline_gets_corner_pieces() {
        let pts = [(0.0, 0.0), (14.0, 0.0), (18.0, 7.0), (9.0, 13.0), (-2.0, 8.0)].map(|(x, z)| Vec3::new(x, 0.0, z));
        check("pentagon", &pts);
        let parts = house_walls(&pts, 1.0, 10.0, 0.0, [1, 2, 3], Material::Plastic);
        assert_eq!(parts.iter().filter(|o| matches!(o.kind, Kind::Mesh { .. })).count(), 5);
    }
}

#[test]
fn gizmo_scales_meshes() {
    use crate::plugins::{event_map, ViewInfo};
    use crate::view2d::{View2D, ViewKind};
    use eframe::egui::{pos2, vec2, Pos2, Rect};
    let mut host = PluginHost::new();
    let idx = plugin_index(&host, "transform_gizmo.rhai");
    let mut map = Map::default();
    let (v, f) = polymesh::box_poly(Vec3::new(2.0, 2.0, 2.0));
    let id = map.add(Object::new(Kind::Mesh { verts: v, faces: f }, Vec3::new(0.0, 1.0, 0.0), [1, 2, 3], Material::Plastic));
    let mut view = View2D::new(ViewKind::Top);
    view.center = Vec2::ZERO;
    view.zoom = 8.0;
    let view = ViewInfo::Ortho { view, rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)) };
    let models = ModelCache::default();
    host.set_gizmo("scale", false);
    let c = pos2(400.0, 300.0);
    let ev = |p: Pos2| event_map(&view, p, false, false, false);
    let (o, taken) = host.gizmo_event(idx, "pointer_down", &map, &models, &[id], 1.0, HashMap::new(), view, ev(c + vec2(50.0, 0.0)));
    assert!(taken);
    o.apply_to(&mut map);
    let (o, _) = host.gizmo_event(idx, "pointer_drag", &map, &models, &[id], 1.0, HashMap::new(), view, ev(c + vec2(135.0, 0.0)));
    assert!(o.has_changes(), "scaling a mesh must change it");
    o.apply_to(&mut map);
    let Kind::Mesh { verts, .. } = &map.get(id).unwrap().kind else { panic!() };
    let (mn, mx) = verts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), v| (a.min(*v), b.max(*v)));
    assert!(((mx - mn).x - 4.0).abs() < 1e-4 && ((mx - mn).y - 2.0).abs() < 1e-4, "mesh extent {}", mx - mn);
}

/// Source engine content. Real-file tests use the Garry's Mod folder when it
/// exists (set ANVIL_GMOD to point elsewhere) and are skipped otherwise.
mod source_content {
    use super::*;
    use crate::mount::{import_model, Mounts};
    use crate::source::{decode_vtf, load_mdl, Gma, Vpk};

    fn gmod() -> Option<String> {
        let p = std::env::var("ANVIL_GMOD").unwrap_or_else(|_| r"C:\Program Files (x86)\Steam\steamapps\common\GarrysMod".into());
        std::path::Path::new(&p).is_dir().then_some(p)
    }

    #[test]
    fn vpk_v2_round_trip() {
        // build a tiny VPK v2: one file preloaded in the tree, one stored after it
        let mut tree = Vec::new();
        let entry = |tree: &mut Vec<u8>, ext: &str, dir: &str, name: &str, preload: &[u8], off: u32, len: u32| {
            for s in [ext, dir, name] {
                tree.extend(s.as_bytes());
                tree.push(0);
            }
            tree.extend(0u32.to_le_bytes());
            tree.extend((preload.len() as u16).to_le_bytes());
            tree.extend(0x7fffu16.to_le_bytes());
            tree.extend(off.to_le_bytes());
            tree.extend(len.to_le_bytes());
            tree.extend(0xffffu16.to_le_bytes());
            tree.extend(preload);
            tree.extend([0u8, 0, 0]); // end names, dirs, exts
        };
        entry(&mut tree, "vmt", "materials/test", "a", b"\"LightmappedGeneric\" {}", 0, 0);
        tree.pop(); // the next extension follows, so drop only the extension terminator
        let data = b"HELLO-VTF";
        let mut t2 = Vec::new();
        entry(&mut t2, "vtf", "materials/test", "b", b"", 0, data.len() as u32);
        tree.extend(t2);
        let mut f = Vec::new();
        f.extend(0x55aa1234u32.to_le_bytes());
        f.extend(2u32.to_le_bytes());
        f.extend((tree.len() as u32).to_le_bytes());
        f.extend([0u8; 16]);
        f.extend(&tree);
        f.extend(data);
        let p = out_dir("vpk").join("pak01_dir.vpk");
        std::fs::write(&p, f).unwrap();
        let v = Vpk::open(&p).unwrap();
        assert_eq!(v.read("materials/test/a.vmt").as_deref(), Some(&b"\"LightmappedGeneric\" {}"[..]));
        assert_eq!(v.read("materials/test/b.vtf").as_deref(), Some(&data[..]));
    }

    #[test]
    fn reads_real_hl2_oil_drum() {
        let Some(g) = gmod() else { return };
        let mounts = Mounts::build(&[g.clone()]);
        if mounts.read("models/props_c17/oildrum001.mdl").is_none() {
            eprintln!("no Half-Life 2 content mounted here; skipped");
            return;
        }
        assert!(mounts.models.iter().any(|m| m == "models/props_c17/oildrum001.mdl"), "oil drum not indexed; mounts: {:?}", mounts.summary);
        assert!(mounts.materials.iter().any(|m| m == "models/props_c17/oil_drum001a"));

        let m = load_mdl(&|r| mounts.read(r), "models/props_c17/oildrum001.mdl").unwrap();
        assert!(m.tris.len() > 50, "{} triangles", m.tris.len());
        assert_eq!(m.materials[0], "models/props_c17/oil_drum001a", "{:?}", m.materials);
        // a closed drum must have positive volume with our counter-clockwise winding
        let vol: f32 = m.tris.iter().map(|t| m.pos[t[0] as usize].dot(m.pos[t[1] as usize].cross(m.pos[t[2] as usize])) / 6.0).sum();
        assert!(vol > 1000.0, "signed volume {vol} (negative = inside-out)");
        let (mn, mx) = m.pos.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        assert!((mx - mn).y > (mx - mn).x, "the drum should stand upright (Y up): {}", mx - mn);

        let vtf = mounts.read("materials/models/props_c17/oil_drum001a.vtf").unwrap();
        let img = decode_vtf(&vtf, 1024).unwrap();
        assert_eq!((img.w, img.h), (512, 512));
        let avg: u32 = img.data.chunks_exact(4).map(|p| p[0] as u32).sum::<u32>() / (img.w * img.h);
        assert!(avg > 10 && avg < 245, "decoded texture looks blank (avg red {avg})");
        let dir = out_dir("hl2");
        image::RgbaImage::from_raw(img.w, img.h, img.data).unwrap().save(dir.join("oil_drum001a.png")).unwrap();

        // import -> OBJ/MTL/PNG -> load like any library model, textures included
        let obj = import_model(&mounts, "models/props_c17/oildrum001.mdl", 0.07).unwrap();
        let tm = crate::mesh::load_model(&obj.to_string_lossy()).unwrap();
        assert_eq!(tm.uv.len(), tm.pos.len(), "imported prop lost its UVs");
        assert!(tm.materials.iter().any(|t| t.ends_with("oil_drum001a.png") && std::path::Path::new(t).is_file()), "{:?}", tm.materials);

        // render it with its texture
        use crate::view3d::{Camera, RenderOpts, Renderer};
        let mut map = Map::default();
        map.add(Object::brush(Shape::Box, Vec3::new(20.0, 1.0, 20.0), Vec3::new(0.0, -0.5, 0.0), [110, 112, 118], Material::Slate));
        for (i, x) in [-2.5f32, 0.0, 2.5].iter().enumerate() {
            let mut p =
                Object::new(Kind::Prop { model: obj.to_string_lossy().to_string(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::new(*x, 0.0, 0.0), [255, 255, 255], Material::Metal);
            p.rot.y = i as f32 * 40.0;
            map.add(p);
        }
        let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
        let ctx = eframe::egui::Context::default();
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(640.0, 400.0));
        let cam = Camera::looking_at(Vec3::new(0.0, 4.5, 8.0), Vec3::new(0.0, 1.5, 0.0));
        let opts = RenderOpts { fov: 60.0, grid: 1.0, plane_y: 0.0, show_grid: true, outlines: false, bg: [58, 66, 80], scale: 1.0, filter: true, lighting: Default::default() };
        let mut r = Renderer::default();
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
        let (w, h, px) = r.pixels();
        image::RgbaImage::from_raw(w as u32, h as u32, px.to_vec()).unwrap().save(dir.join("oildrums.png")).unwrap();
    }

    #[test]
    fn reads_real_gma_addon() {
        let Some(g) = gmod() else { return };
        let ws = std::path::Path::new(&g).join("garrysmod").join("cache").join("workshop");
        let Some(f) = std::fs::read_dir(&ws).ok().and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "gma"))) else { return };
        let a = Gma::open(&f).unwrap();
        let first = a.names().next().cloned().expect("empty addon");
        assert!(a.read(&first).is_some(), "could not read {first} from {}", f.display());
    }
}

#[test]
fn package_round_trip_works_on_another_pc() {
    let src = out_dir("pak_src").join("assets_here");
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(src.join("tex")).unwrap();
    // a texture, a normal map and a textured OBJ prop with its own .mtl + image
    image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 30, 30, 255])).save(src.join("bricks.png")).unwrap();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([128, 128, 255, 255])).save(src.join("bricks_n.png")).unwrap();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([30, 200, 30, 255])).save(src.join("tex").join("crate.png")).unwrap();
    std::fs::write(src.join("crate.mtl"), "newmtl wood\nKd 1 1 1\nmap_Kd tex/crate.png\n").unwrap();
    std::fs::write(src.join("crate.obj"), "mtllib crate.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 1\nusemtl wood\nf 1/1/1 2/2/1 3/3/1\n").unwrap();
    let mut map = Map::default();
    map.name = "shared".into();
    let mut t = TextureDef::new("bricks".into(), src.join("bricks.png").to_string_lossy().to_string());
    t.normal_map = src.join("bricks_n.png").to_string_lossy().to_string();
    let tex = map.add_texture(t);
    let mut wall = Object::brush(Shape::Box, Vec3::ONE, Vec3::ZERO, [255, 255, 255], Material::Brick);
    wall.texture = Some(tex);
    map.add(wall);
    let model = src.join("crate.obj").to_string_lossy().to_string();
    map.add(Object::new(Kind::Prop { model: model.clone(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255, 255, 255], Material::Wood));
    let mut settings = Settings::default();
    settings.model_library.push(crate::settings::ModelEntry { path: model, roblox_model_id: "999".into(), ..Default::default() });

    let pak = out_dir("pak").join("shared.anvilpak");
    let msg = crate::package::save_package(&map, &settings, &pak).unwrap();
    assert!(!msg.contains("missing"), "{msg}");

    // "another PC": the original files are gone
    std::fs::remove_dir_all(&src).unwrap();
    let o = crate::package::open_package(&pak).unwrap();
    let t = &o.map.textures[0];
    assert!(std::path::Path::new(&t.image).is_file() && std::path::Path::new(&t.normal_map).is_file(), "{t:?}");
    let Kind::Prop { model, .. } = &o.map.objects[1].kind else { panic!() };
    let mesh = crate::mesh::load_model(model).unwrap();
    assert_eq!(mesh.uv.len(), 3, "prop UVs survive");
    assert!(mesh.materials[0].ends_with("crate.png") && std::path::Path::new(&mesh.materials[0]).is_file(), "{:?}", mesh.materials);
    assert_eq!(o.library.len(), 1);
    assert_eq!(o.library[0].path, *model);
    assert_eq!(o.library[0].roblox_model_id, "999", "upload ids travel with the package");
}

#[test]
fn packages_keep_gltf_props_whole() {
    // a Sketchfab-style .gltf with a separate .bin and a texture in a subfolder
    let src = out_dir("pak_gltf_src").join("model");
    std::fs::create_dir_all(src.join("textures")).unwrap();
    image::RgbaImage::from_fn(4, 4, |x, _| image::Rgba([x as u8 * 60, 0, 0, 255])).save(src.join("textures").join("c.png")).unwrap();
    let mut bin: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    bin.extend([0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0].iter().flat_map(|f| f.to_le_bytes()));
    std::fs::write(src.join("scene.bin"), &bin).unwrap();
    let gltf = serde_json::json!({
        "asset": { "version": "2.0" }, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "material": 0 }] }],
        "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }],
        "textures": [{ "source": 0 }], "images": [{ "uri": "textures/c.png" }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
            { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" }
        ],
        "bufferViews": [{ "buffer": 0, "byteLength": 36 }, { "buffer": 0, "byteOffset": 36, "byteLength": 24 }],
        "buffers": [{ "uri": "scene.bin", "byteLength": 60 }]
    });
    std::fs::write(src.join("scene.gltf"), gltf.to_string()).unwrap();
    let model = src.join("scene.gltf").to_string_lossy().to_string();
    let mut map = Map::default();
    map.add(Object::new(Kind::Prop { model, scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::Wood));
    let pak = out_dir("pak_gltf").join("g.anvilpak");
    let msg = crate::package::save_package(&map, &Settings::default(), &pak).unwrap();
    assert!(!msg.contains("missing"), "{msg}");
    std::fs::remove_dir_all(&src).unwrap();
    let o = crate::package::open_package(&pak).unwrap();
    let Kind::Prop { model, .. } = &o.map.objects[0].kind else { panic!() };
    let mesh = crate::mesh::load_model(model).unwrap();
    assert_eq!(mesh.tris.len(), 1);
    assert!(std::path::Path::new(&mesh.materials[0]).is_file(), "texture packed: {:?}", mesh.materials);
}

#[test]
fn textured_glb_embeds_images() {
    let dir = out_dir("glbtex");
    image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255])).save(dir.join("t.png")).unwrap();
    let mut m = primitive(Shape::Box, Vec3::ONE, 1);
    m.uv = vec![Vec2::ZERO; m.pos.len()];
    m.tri_mat = vec![0; m.tris.len()];
    m.materials = vec![dir.join("t.png").to_string_lossy().to_string()];
    let g = crate::glb::mesh_to_glb(&m, 1.0, "box");
    let jlen = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
    let json: serde_json::Value = serde_json::from_slice(&g[20..20 + jlen]).unwrap();
    assert_eq!(json["images"][0]["mimeType"], "image/png");
    assert!(json["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"].is_number());
    assert_eq!(json["meshes"][0]["primitives"][0]["material"], 0);
    assert_eq!(u32::from_le_bytes(g[8..12].try_into().unwrap()) as usize, g.len());
}

/// Timing benchmark on a heavy textured map. Run with:
/// cargo test --release bench_heavy -- --nocapture --ignored
#[test]
#[ignore]
fn bench_heavy_scene() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    use std::time::Instant;
    let dir = out_dir("bench");
    let tex_path = dir.join("brick.png");
    image::RgbaImage::from_fn(512, 512, |x, y| image::Rgba([(x * 7 % 256) as u8, (y * 5 % 256) as u8, ((x ^ y) % 256) as u8, 255])).save(&tex_path).unwrap();
    let mut map = Map::default();
    let tex = map.add_texture(TextureDef::new("brick".into(), tex_path.to_string_lossy().to_string()));
    let mut floor = Object::brush(Shape::Box, Vec3::new(400.0, 1.0, 400.0), Vec3::new(0.0, -0.5, 0.0), [255, 255, 255], Material::Slate);
    floor.texture = Some(tex);
    map.add(floor);
    for i in 0..30 {
        for j in 0..30 {
            let mut o = Object::brush(
                if (i + j) % 5 == 0 { Shape::Cylinder } else { Shape::Box },
                Vec3::new(3.0, 6.0, 3.0),
                Vec3::new(i as f32 * 8.0 - 120.0, 3.0, j as f32 * 8.0 - 120.0),
                [255, 255, 255],
                Material::Brick,
            );
            if (i + j) % 2 == 0 {
                o.texture = Some(tex);
            }
            map.add(o);
        }
    }
    let mut models = ModelCache::default();
    let t = Instant::now();
    let scene = crate::mesh::build_scene(&map, &mut models);
    let full = t.elapsed();
    let mut sc = crate::mesh::SceneCache::default();
    sc.build(&map, &mut models);
    let t = Instant::now();
    let _ = sc.build(&map, &mut models);
    let cached = t.elapsed();
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(1280.0, 720.0));
    let cam = Camera::looking_at(Vec3::new(-150.0, 40.0, 150.0), Vec3::new(0.0, 0.0, 0.0));
    let opts = RenderOpts { fov: 70.0, grid: 1.0, plane_y: 0.0, show_grid: true, outlines: true, bg: [58, 66, 80], scale: 1.0, filter: true, lighting: Default::default() };
    let mut tc = crate::texture::TexCache::default();
    let mut r = Renderer::default();
    r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc); // warm up texture cache
    let frames = 10;
    let t = Instant::now();
    for _ in 0..frames {
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
    }
    let multi = t.elapsed() / frames;
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let t = Instant::now();
    pool.install(|| {
        for _ in 0..frames {
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
        }
    });
    let single = t.elapsed() / frames;
    let t = Instant::now();
    for _ in 0..20 {
        let _ = map.clone();
    }
    let clone = t.elapsed() / 20;
    // Team Create: cost of one sync tick (hash every object) with nothing changed
    let mut hm = map.clone();
    let mut hs = crate::team::Session::host(&mut hm, "b", [0; 3], 0, false, dir.join("tc")).unwrap();
    let pr = crate::team::Presence::default();
    hs.pump(&mut hm, &pr);
    std::thread::sleep(std::time::Duration::from_millis(120));
    let t = Instant::now();
    hs.pump(&mut hm, &pr);
    let tick = t.elapsed();
    let mut lit_opts = RenderOpts { lighting: crate::lighting::preset(2, crate::lighting::sun_dir(-55.0, 45.0), true, 900.0, true), ..opts };
    r.render(&ctx, rect, &cam, &lit_opts, &scene, &[], &HashMap::new(), &mut tc);
    let t = Instant::now();
    for _ in 0..frames {
        r.render(&ctx, rect, &cam, &lit_opts, &scene, &[], &HashMap::new(), &mut tc);
    }
    let medium = t.elapsed() / frames;
    lit_opts.lighting = crate::lighting::preset(3, crate::lighting::sun_dir(-55.0, 45.0), true, 900.0, true);
    r.render(&ctx, rect, &cam, &lit_opts, &scene, &[], &HashMap::new(), &mut tc);
    let t = Instant::now();
    for _ in 0..frames {
        r.render(&ctx, rect, &cam, &lit_opts, &scene, &[], &HashMap::new(), &mut tc);
    }
    let high = t.elapsed() / frames;
    println!("BENCH lighting 1280x720: medium {medium:?}, high {high:?}");
    println!(
        "BENCH objects={} | scene rebuild {:?} | cached scene {:?} | render 1280x720: {:?} all cores vs {:?} one core | whole-map clone {:?} | team sync tick {:?}",
        map.objects.len(),
        full,
        cached,
        multi,
        single,
        clone,
        tick
    );
    let (w, h, px) = r.pixels();
    image::RgbaImage::from_raw(w as u32, h as u32, px.to_vec()).unwrap().save(dir.join("bench.png")).unwrap();
}

#[test]
fn text_mesh_from_installed_fonts() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    let fonts = [r"C:\Windows\Fonts\OCRAEXT.TTF", r"C:\Windows\Fonts\arial.ttf"];
    let mut map = Map::default();
    let mut placed = 0;
    for (i, f) in fonts.iter().enumerate() {
        if !std::path::Path::new(f).is_file() {
            continue;
        }
        let (verts, faces) = crate::text::text_mesh(f, "ANVIL 8B", 4.0, 1.0).unwrap();
        // closed solid: signed volume == front area * depth, and positive (outward faces)
        let m = polymesh::poly_trimesh(&verts, &faces);
        let vol: f32 = m.tris.iter().map(|t| m.pos[t[0] as usize].dot(m.pos[t[1] as usize].cross(m.pos[t[2] as usize])) / 6.0).sum();
        let front: f32 = faces
            .iter()
            .filter(|f| f.len() == 3 && f.iter().all(|&i| verts[i as usize].z > 0.0))
            .map(|f| (verts[f[1] as usize] - verts[f[0] as usize]).cross(verts[f[2] as usize] - verts[f[0] as usize]).z * 0.5)
            .sum();
        assert!(front > 5.0, "{f}: front area {front}");
        assert!((vol - front * 1.0).abs() < front * 0.01, "{f}: volume {vol} vs area*depth {front} (holes / winding wrong)");
        let (mn, _) = verts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(mn.y.abs() < 1e-4, "text should stand on y = 0");
        let mut o = Object::new(Kind::Mesh { verts, faces }, Vec3::new(0.0, i as f32 * 5.0, 0.0), [70, 110, 230], Material::Plastic);
        o.text = Some(crate::map::TextSpec { text: "ANVIL 8B".into(), font: f.to_string(), font_name: "test".into(), height: 4.0, depth: 1.0 });
        map.add(o);
        placed += 1;
    }
    if placed == 0 {
        return;
    }
    // saved as a plain mesh: reloads without needing the font
    let p = out_dir("text").join("text.anvil");
    map.save(&p).unwrap();
    assert_eq!(Map::load(&p).unwrap().objects.len(), placed);

    let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(800.0, 360.0));
    let cam = Camera::looking_at(Vec3::new(4.0, 7.0, 22.0), Vec3::new(0.0, 4.5, 0.0));
    let opts = RenderOpts { fov: 60.0, grid: 1.0, plane_y: -1.0, show_grid: false, outlines: false, bg: [40, 44, 52], scale: 1.0, filter: true, lighting: Default::default() };
    let mut r = Renderer::default();
    r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
    let (w, h, px) = r.pixels();
    image::RgbaImage::from_raw(w as u32, h as u32, px.to_vec()).unwrap().save(out_dir("text").join("text.png")).unwrap();
}

mod faces_and_views {
    use super::*;
    use crate::map::{FaceTex, TexParams};
    use crate::plugins::ViewInfo;
    use crate::view3d::{Camera, RenderOpts, Renderer};
    use eframe::egui::{pos2, vec2, Pos2, Rect};

    fn textures(dir: &std::path::Path) -> (Map, u64, u64) {
        image::RgbaImage::from_fn(32, 32, |x, y| if (x / 4 + y / 4) % 2 == 0 { image::Rgba([230, 230, 230, 255]) } else { image::Rgba([120, 120, 120, 255]) }).save(dir.join("a.png")).unwrap();
        image::RgbaImage::from_fn(32, 32, |x, _| if x % 8 < 4 { image::Rgba([255, 255, 255, 255]) } else { image::Rgba([60, 60, 60, 255]) }).save(dir.join("b.png")).unwrap();
        let mut map = Map::default();
        let a = map.add_texture(TextureDef { roblox_image_id: "111".into(), ..TextureDef::new("plaster".into(), dir.join("a.png").to_string_lossy().to_string()) });
        let b = map.add_texture(TextureDef { roblox_image_id: "222".into(), ..TextureDef::new("stripes".into(), dir.join("b.png").to_string_lossy().to_string()) });
        (map, a, b)
    }

    #[test]
    fn face_textures_preview_and_export() {
        let dir = out_dir("faces");
        let (mut map, a, b) = textures(&dir);
        let mut wall = Object::brush(Shape::Box, Vec3::new(8.0, 6.0, 1.0), Vec3::new(0.0, 3.0, 0.0), [255, 255, 255], Material::Brick);
        wall.texture = Some(a);
        *wall.face_tex_mut(4) = Some(FaceTex { texture: Some(b), params: TexParams { tint: [220, 40, 40], ..TexParams::default() }, uv: None });
        let id = map.add(wall);

        // preview: two texture slots, the +Z face uses the striped one
        let wm = crate::mesh::world_mesh(map.get(id).unwrap(), &map.textures, &mut ModelCache::default());
        assert_eq!(wm.texs.len(), 2);
        let o = map.get(id).unwrap();
        for ti in 0..wm.mesh.tris.len() {
            let face = crate::mesh::tri_face_key(o, &wm.mesh, ti).unwrap();
            let slot = wm.tri_tex[ti] as usize;
            assert_eq!(wm.texs[slot].image.ends_with("b.png"), face == 4, "tri {ti} face {face}");
        }
        assert_eq!(wm.texs.iter().find(|t| t.image.ends_with("b.png")).unwrap().tint, [220, 40, 40]);

        // Roblox: five faces with the object's texture, the Back face (+Z) striped and tinted
        let nodes = export_roblox::build_nodes(&map, &mut ModelCache::default(), &Settings::default());
        let xml = export_roblox::to_rbxmx(&nodes, "t");
        assert_eq!(xml.matches("rbxassetid://111").count(), 5);
        assert_eq!(xml.matches("rbxassetid://222").count(), 1);
        let i = xml.find("rbxassetid://222").unwrap();
        let block = &xml[xml[..i].rfind("<Item class=\"Texture\"").unwrap()..i + 200];
        assert!(block.contains("<token name=\"Face\">2</token>") && block.contains("<R>0.8627451</R>"), "{block}");
        let lua = export_roblox::to_luau(&nodes, "t");
        assert!(lua.contains("tx.Color3 = Color3.fromRGB(220, 40, 40)"));

        // Unity: two textured materials, the tinted one carries the tint
        let msg = export_unity::export(&map, &mut ModelCache::default(), &Settings::default(), &dir.join("faces.obj")).unwrap();
        assert!(msg.contains("2 texture(s)"), "{msg}");
        let mtl = std::fs::read_to_string(dir.join("faces.mtl")).unwrap();
        assert!(mtl.contains("Kd 0.8627 0.1569 0.1569"), "{mtl}");
    }

    #[test]
    fn ortho_camera_rays_hit_what_they_show() {
        for ortho in [0.0f32, 12.0] {
            let mut cam = Camera::looking_at(Vec3::new(10.0, 20.0, 30.0), Vec3::ZERO);
            cam.ortho = ortho;
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 480.0));
            for p in [Vec3::ZERO, Vec3::new(3.0, 1.0, -2.0), Vec3::new(-5.0, 4.0, 2.0)] {
                let s = cam.project(rect, 60.0, p).unwrap();
                let (o, d) = cam.ray(rect, 60.0, s);
                let closest = o + d * (p - o).dot(d);
                assert!((closest - p).length() < 1e-3, "ortho={ortho}: ray misses {p} by {}", (closest - p).length());
            }
        }
    }

    #[test]
    fn vertex_gizmo_moves_rotates_scales() {
        use crate::gizmo::{hit, GDrag, MOVE, ROTATE, SCALE};
        let mut v = crate::view2d::View2D::new(crate::view2d::ViewKind::Top);
        v.center = Vec2::ZERO;
        v.zoom = 8.0;
        let view = ViewInfo::Ortho { view: v, rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)) };
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let c = Vec3::ZERO;
        let pc = pos2(400.0, 300.0);
        // move: grab the X arrow, drag 80 px -> 10 units (grid 1)
        let a = pc + vec2(50.0, 0.0);
        assert_eq!(hit(&view, MOVE, c, axes, a), Some(0));
        let g = GDrag::begin(&view, MOVE, 0, c, axes, a);
        let p = g.xf(&view, a + vec2(80.0, 4.0), 1.0, true).apply(Vec3::new(1.0, 2.0, 3.0));
        assert!((p - Vec3::new(11.0, 2.0, 3.0)).length() < 1e-4, "{p}");
        // rotate a quarter turn about Y
        let r = 0.8 * 85.0;
        let at = |deg: f32| pc + vec2(deg.to_radians().cos(), deg.to_radians().sin()) * r;
        assert_eq!(hit(&view, ROTATE, c, axes, at(-45.0)), Some(1));
        let g = GDrag::begin(&view, ROTATE, 1, c, axes, at(-45.0));
        let p = g.xf(&view, at(-135.0), 1.0, true).apply(Vec3::new(1.0, 0.0, 0.0));
        assert!((p - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-4, "{p}");
        // scale x2 along X around the center
        let g = GDrag::begin(&view, SCALE, 0, c, axes, a);
        let p = g.xf(&view, a + vec2(85.0, 0.0), 1.0, true).apply(Vec3::new(2.0, 1.0, 1.0));
        assert!((p - Vec3::new(4.0, 1.0, 1.0)).length() < 1e-3, "{p}");
    }

    #[test]
    fn renders_top_view_with_face_textures() {
        let dir = out_dir("faces_export");
        let (mut map, a, b) = textures(&dir);
        map.add(Object::brush(Shape::Box, Vec3::new(40.0, 1.0, 30.0), Vec3::new(0.0, -0.5, 0.0), [110, 112, 118], Material::Slate));
        let walls = crate::building::house_walls(
            &[Vec3::new(-10.0, 0.0, -8.0), Vec3::new(10.0, 0.0, -8.0), Vec3::new(10.0, 0.0, 8.0), Vec3::new(-10.0, 0.0, 8.0)],
            1.0,
            8.0,
            0.0,
            [255, 255, 255],
            Material::Brick,
        );
        for mut w in walls {
            w.texture = Some(a);
            *w.face_tex_mut(2) = Some(FaceTex { texture: Some(b), params: TexParams { tint: [220, 60, 50], ..TexParams::default() }, uv: None });
            map.add(w);
        }
        let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
        let ctx = eframe::egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 480.0));
        let mut r = Renderer::default();
        let opts = RenderOpts { fov: 60.0, grid: 1.0, plane_y: 0.0, show_grid: true, outlines: true, bg: [58, 66, 80], scale: 1.0, filter: true, lighting: Default::default() };
        for (name, ortho, yaw, pitch) in [("top", 14.0, 0.0, -std::f32::consts::FRAC_PI_2), ("persp", 0.0, 0.6, -0.6)] {
            let mut cam = Camera::looking_at(Vec3::new(-16.0, 20.0, 24.0), Vec3::ZERO);
            if ortho > 0.0 {
                cam.yaw = yaw;
                cam.pitch = pitch;
                cam.ortho = ortho;
                cam.pos = Vec3::ZERO - cam.forward() * 5000.0;
            }
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
            let (w, h, px) = r.pixels();
            image::RgbaImage::from_raw(w as u32, h as u32, px.to_vec()).unwrap().save(dir.join(format!("{name}.png"))).unwrap();
        }
    }
}

mod knife {
    use crate::knife::knife_cut;
    use crate::map::{FaceTex, Hole, Kind, Map, Material, Object, Shape, TexParams};
    use crate::polymesh;
    use glam::Vec3;
    use std::collections::HashSet;

    fn volume(o: &Object) -> f32 {
        match &o.kind {
            Kind::Brush { size, .. } => size.x * size.y * size.z,
            Kind::Mesh { verts, faces } => {
                let m = polymesh::poly_trimesh(verts, faces);
                m.tris.iter().map(|t| m.pos[t[0] as usize].dot(m.pos[t[1] as usize].cross(m.pos[t[2] as usize])) / 6.0).sum()
            }
            _ => 0.0,
        }
    }

    /// Every edge is used once in each direction: no holes, no flipped faces.
    fn closed(o: &Object) -> bool {
        let Kind::Mesh { faces, .. } = &o.kind else { return true };
        let mut e = HashSet::new();
        for f in faces {
            for i in 0..f.len() {
                if !e.insert((f[i], f[(i + 1) % f.len()])) {
                    return false;
                }
            }
        }
        e.iter().all(|(a, b)| e.contains(&(*b, *a)))
    }

    fn one(o: Object) -> (Map, u64) {
        let mut m = Map::default();
        let id = m.add(o);
        (m, id)
    }

    #[test]
    fn axis_cut_keeps_two_boxes_and_splits_holes() {
        let mut o = Object::brush(Shape::Box, Vec3::new(8.0, 4.0, 2.0), Vec3::new(10.0, 0.0, 0.0), [200; 3], Material::Concrete);
        if let Kind::Brush { holes, .. } = &mut o.kind {
            holes.push(Hole { min: Vec3::new(0.0, -2.0, -1.0), max: Vec3::new(2.0, 1.0, 1.0) });
        }
        let (mut m, id) = one(o);
        let (n, ids) = knife_cut(&mut m, Vec3::new(11.0, 0.0, 0.0), Vec3::X, &[id], true);
        assert_eq!(n, 1);
        assert_eq!(ids.len(), 2);
        let a = m.get(ids[0]).unwrap();
        let b = m.get(ids[1]).unwrap();
        for (p, w, x) in [(a, 5.0, 8.5), (b, 3.0, 12.5)] {
            let Kind::Brush { shape, size, holes, .. } = &p.kind else { panic!("not a brush") };
            assert_eq!(*shape, Shape::Box);
            assert!((size.x - w).abs() < 1e-4, "{size}");
            assert!((p.pos.x - x).abs() < 1e-4, "{}", p.pos);
            assert_eq!(holes.len(), 1, "the door spans the cut, so both halves get part of it");
            // hole stays in the same world place
            let hw = p.pos.x + holes[0].min.x;
            assert!(hw >= 9.999 && hw <= 11.001, "{hw}");
        }
        assert!((volume(a) + volume(b) - 64.0).abs() < 1e-3);
    }

    #[test]
    fn diagonal_cut_makes_two_closed_meshes_with_face_textures() {
        let mut o = Object::brush(Shape::Box, Vec3::new(4.0, 4.0, 4.0), Vec3::new(0.0, 2.0, 0.0), [200; 3], Material::Concrete);
        o.rot = Vec3::new(0.0, 30.0, 0.0);
        let tex = FaceTex { texture: Some(7), params: TexParams::default(), uv: None };
        *o.face_tex_mut(2) = Some(tex.clone()); // +Y top
        let (mut m, id) = one(o.clone());
        let n = Vec3::new(1.0, 0.0, 1.0).normalize();
        let (count, ids) = knife_cut(&mut m, o.pos, n, &[id], true);
        assert_eq!(count, 1);
        assert_eq!(ids.len(), 2);
        let mut total = 0.0;
        for i in &ids {
            let p = m.get(*i).unwrap();
            assert!(matches!(p.kind, Kind::Mesh { .. }));
            assert!(closed(p), "piece {} is not closed", p.name);
            total += volume(p);
            assert!(p.face_tex.iter().any(|f| f.as_ref().is_some_and(|f| f.texture == Some(7))), "top texture kept on both halves");
        }
        assert!((total - 64.0).abs() < 1e-2, "volume {total}");
        // pieces stay where the box was
        let c = (m.get(ids[0]).unwrap().pos + m.get(ids[1]).unwrap().pos) * 0.5;
        assert!((c - o.pos).length() < 1.5, "{c}");
    }

    #[test]
    fn wedge_and_rotated_mesh_split() {
        let mut o = Object::brush(Shape::Wedge, Vec3::new(4.0, 2.0, 6.0), Vec3::ZERO, [200; 3], Material::Concrete);
        o.rot = Vec3::new(0.0, 90.0, 0.0);
        let v0 = 4.0 * 2.0 * 6.0 / 2.0;
        let (mut m, id) = one(o);
        let (count, ids) = knife_cut(&mut m, Vec3::new(0.0, 0.0, 0.5), Vec3::Z, &[id], true);
        assert_eq!(count, 1);
        let total: f32 = ids.iter().map(|i| volume(m.get(*i).unwrap())).sum();
        assert!((total - v0).abs() < 1e-2, "{total} vs {v0}");
        assert!(ids.iter().all(|i| closed(m.get(*i).unwrap())));
    }

    #[test]
    fn slice_keeps_one_object_with_more_faces() {
        let (v, f) = polymesh::box_poly(Vec3::splat(2.0));
        let mut o = Object::new(Kind::Mesh { verts: v, faces: f }, Vec3::new(5.0, 1.0, 0.0), [200; 3], Material::Plastic);
        o.rot = Vec3::new(0.0, 0.0, 0.0);
        let (mut m, id) = one(o.clone());
        let (count, ids) = knife_cut(&mut m, Vec3::new(5.3, 0.0, 0.0), Vec3::new(1.0, 0.2, 0.0).normalize(), &[id], false);
        assert_eq!(count, 1);
        assert_eq!(ids, vec![id]);
        assert_eq!(m.objects.len(), 1);
        let s = m.get(id).unwrap();
        let Kind::Mesh { faces, .. } = &s.kind else { panic!() };
        assert_eq!(faces.len(), 10, "4 side faces split in two + 2 untouched");
        assert!(closed(s));
        assert!((volume(s) - 8.0).abs() < 1e-3);
        assert!((s.pos - o.pos).length() < 1e-5, "slice keeps the pivot");
    }

    #[test]
    fn angled_cut_through_wall_with_door() {
        let mut o = Object::brush(Shape::Box, Vec3::new(12.0, 8.0, 1.0), Vec3::ZERO, [200; 3], Material::Concrete);
        if let Kind::Brush { holes, .. } = &mut o.kind {
            holes.push(Hole { min: Vec3::new(-2.0, -4.0, -0.5), max: Vec3::new(2.0, 2.0, 0.5) });
        }
        let solid = 12.0 * 8.0 - 4.0 * 6.0;
        let (mut m, id) = one(o);
        let (count, ids) = knife_cut(&mut m, Vec3::new(4.0, 0.0, 0.0), Vec3::new(1.0, 0.5, 0.0).normalize(), &[id], true);
        assert_eq!(count, 1);
        let total: f32 = ids.iter().map(|i| volume(m.get(*i).unwrap())).sum();
        assert!((total - solid).abs() < 0.05, "{total} vs {solid}");
        assert!(ids.iter().all(|i| closed(m.get(*i).unwrap())), "the cut runs exactly through box corners; caps must still close");
    }

    #[test]
    fn missing_cut_changes_nothing() {
        let o = Object::brush(Shape::Box, Vec3::splat(2.0), Vec3::ZERO, [200; 3], Material::Concrete);
        let (mut m, id) = one(o);
        let before = serde_json::to_string(&m).unwrap();
        let (count, _) = knife_cut(&mut m, Vec3::new(50.0, 0.0, 0.0), Vec3::new(1.0, 0.3, 0.0).normalize(), &[id], true);
        assert_eq!(count, 0);
        assert_eq!(before, serde_json::to_string(&m).unwrap());
        let (count, _) = knife_cut(&mut m, Vec3::new(50.0, 0.0, 0.0), Vec3::new(1.0, 0.3, 0.0).normalize(), &[id], false);
        assert_eq!(count, 0);
    }
}

mod team_create {
    use crate::map::{Kind, Map, Material, Object, Shape, TextureDef};
    use crate::team::*;
    use glam::Vec3;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    struct P {
        s: Session,
        m: Map,
        pr: Presence,
        got: Vec<Pumped>,
    }

    impl P {
        fn new(s: Session, m: Map) -> P {
            P { s, m, pr: Presence::default(), got: Vec::new() }
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = super::out_dir(&format!("team_{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn wait(ps: &mut [&mut P], what: &str, f: impl Fn(&[&mut P]) -> bool) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(8) {
            for p in ps.iter_mut() {
                let r = p.s.pump(&mut p.m, &p.pr);
                p.got.push(r);
            }
            if f(ps) {
                return;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        panic!("timed out waiting for: {what}");
    }

    fn host_map(dir: &PathBuf) -> (Map, String, Vec<u8>) {
        let png = dir.join("brick.png");
        let img = image::RgbaImage::from_fn(8, 8, |x, y| image::Rgba([(x * 30) as u8, (y * 30) as u8, 99, 255]));
        img.save(&png).unwrap();
        let bytes = std::fs::read(&png).unwrap();
        let mut m = Map::default();
        let tid = m.add_texture(TextureDef::new("brick".into(), png.to_string_lossy().to_string()));
        let mut o = Object::brush(Shape::Box, Vec3::new(4.0, 2.0, 1.0), Vec3::ZERO, [200; 3], Material::Brick);
        o.texture = Some(tid);
        m.add(o);
        (m, png.to_string_lossy().to_string(), bytes)
    }

    #[test]
    fn host_and_guests_edit_together() {
        let d = dir("session");
        let (mut hm, png, png_bytes) = host_map(&d);
        let hs = Session::host(&mut hm, "Hosty", [255, 0, 0], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code.to_lowercase(), "Guesty", [0, 255, 0], d.join("guest_cache")).unwrap(), Map::default());

        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        assert_eq!(h.s.pending[0].name, "Guesty");
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        wait(&mut [&mut h, &mut g], "welcome", |p| p[1].s.welcomed && p[1].m.objects.len() == 1);
        assert!(g.got.iter().any(|r| r.map_replaced));
        assert!(g.got.iter().any(|r| r.block.contains(&png)), "host's file path is blocked for the guest's loaders");
        assert!(g.m.id_base >= 2 << 40 && h.m.id_base == 1 << 40);

        // the texture file comes over and lands in the sandbox folder
        wait(&mut [&mut h, &mut g], "texture download", |p| p[1].got.iter().any(|r| !r.assets.is_empty()));
        let (key, local) = g.got.iter().flat_map(|r| r.assets.clone()).next().unwrap();
        assert_eq!(key, png);
        assert!(local.starts_with(d.join("guest_cache")));
        assert_eq!(std::fs::read(&local).unwrap(), png_bytes);

        // guest moves the wall, host sees it
        let wall = g.m.objects[0].id;
        g.m.get_mut(wall).unwrap().pos = Vec3::new(5.0, 0.0, 0.0);
        wait(&mut [&mut h, &mut g], "guest move", |p| p[0].m.get(wall).is_some_and(|o| o.pos.x == 5.0));
        // guest adds an object in its own id range
        let new_id = g.m.add(Object::brush(Shape::Box, Vec3::ONE, Vec3::Y * 3.0, [1, 2, 3], Material::Plastic));
        assert!(new_id > g.m.id_base);
        wait(&mut [&mut h, &mut g], "guest add", |p| p[0].m.get(new_id).is_some());
        // host adds and renames the map, guest sees it
        let hid = h.m.add(Object::brush(Shape::Wedge, Vec3::ONE, Vec3::ZERO, [9, 9, 9], Material::Plastic));
        h.m.name = "Our level".into();
        wait(&mut [&mut h, &mut g], "host add", |p| p[1].m.get(hid).is_some() && p[1].m.name == "Our level");
        assert_ne!(hid, new_id);
        // guest deletes, host loses it
        g.m.objects.retain(|o| o.id != hid);
        wait(&mut [&mut h, &mut g], "guest delete", |p| p[0].m.get(hid).is_none());

        // selections show in the other person's color
        g.pr.sel = vec![wall];
        g.pr.cam = Vec3::new(1.0, 2.0, 3.0);
        wait(&mut [&mut h, &mut g], "presence", |p| p[0].s.remote_selection().get(&wall) == Some(&[0, 255, 0]));
        assert_eq!(h.s.peers.values().next().unwrap().presence.as_ref().unwrap().cam, Vec3::new(1.0, 2.0, 3.0));

        // a second guest sees both others, but never gets anyone's IP
        let mut g2 = P::new(Session::join(&addr, &code, "Third", [0, 0, 255], d.join("g2_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g, &mut g2], "second join", |p| p[0].s.pending.len() == 1);
        let c2 = h.s.pending[0].conn;
        h.s.approve(c2, &h.m);
        wait(&mut [&mut h, &mut g, &mut g2], "second welcome", |p| p[2].s.welcomed && p[1].s.peers.len() == 2 && p[2].s.peers.len() == 2);
        assert_eq!(g2.m.objects.len(), h.m.objects.len());
        assert!(g2.s.peers.values().all(|r| r.addr.is_none()), "guests don't learn addresses");
        assert!(g2.m.id_base != g.m.id_base);

        // edits flow guest -> host -> other guest
        g2.m.get_mut(wall).unwrap().color = [7, 7, 7];
        wait(&mut [&mut h, &mut g, &mut g2], "relay", |p| p[1].m.get(wall).is_some_and(|o| o.color == [7, 7, 7]));

        // two people edit the same thing at once: everyone ends up agreeing
        g.m.get_mut(wall).unwrap().pos.y = 11.0;
        g2.m.get_mut(wall).unwrap().pos.y = 22.0;
        wait(&mut [&mut h, &mut g, &mut g2], "convergence", |p| {
            let ys: Vec<f32> = p.iter().map(|x| x.m.get(wall).map(|o| o.pos.y).unwrap_or(-1.0)).collect();
            ys[0] == ys[1] && ys[1] == ys[2] && (ys[0] == 11.0 || ys[0] == 22.0)
        });

        // host stops: guests are told why
        h.s.leave("The host stopped the session.");
        wait(&mut [&mut g, &mut g2], "end", |p| p[0].s.ended.is_some() && p[1].s.ended.is_some());
        assert!(g.s.ended.as_ref().unwrap().contains("host stopped"), "{:?}", g.s.ended);
        let mut m = g.m.clone();
        end_ranges(&mut m);
        assert_eq!(m.id_base, 0);
        let fresh = m.add(Object::brush(Shape::Box, Vec3::ONE, Vec3::ZERO, [0; 3], Material::Plastic));
        assert!(g.m.objects.iter().all(|o| o.id != fresh), "ids after the session don't collide");
    }

    #[test]
    fn props_arrive_textured() {
        let d = dir("props");
        // a model pack: models/barrel.obj -> barrel.mtl -> ../textures/wood.png
        let pack = d.join("pack");
        std::fs::create_dir_all(pack.join("models")).unwrap();
        std::fs::create_dir_all(pack.join("textures")).unwrap();
        let wood = pack.join("textures").join("wood.png");
        image::RgbaImage::from_fn(8, 8, |x, y| image::Rgba([120 + x as u8, 70 + y as u8, 30, 255])).save(&wood).unwrap();
        // a file elsewhere the .mtl also points at: must never be sent
        let elsewhere = d.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let secret = elsewhere.join("secret.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])).save(&secret).unwrap();
        std::fs::write(pack.join("models").join("barrel.mtl"), format!("newmtl wood\nKd 1 1 1\nmap_Kd ../textures/wood.png\nmap_Bump {}\n", secret.display())).unwrap();
        std::fs::write(pack.join("models").join("barrel.obj"), "mtllib barrel.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl wood\nf 1/1 2/2 3/3\n").unwrap();
        let model = pack.join("models").join("barrel.obj").to_string_lossy().to_string();
        let mut hm = Map::default();
        hm.add(Object::new(Kind::Prop { model: model.clone(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::Wood));
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        wait(&mut [&mut h, &mut g], "model download", |p| p[1].got.iter().any(|r| r.assets.iter().any(|a| a.0 == model)));
        let local = g.got.iter().flat_map(|r| r.assets.clone()).find(|a| a.0 == model).unwrap().1;
        assert!(local.starts_with(d.join("guest_cache")), "{}", local.display());
        let m = crate::mesh::load_model(&local.to_string_lossy()).unwrap();
        let tex = m.materials.iter().find(|t| !t.is_empty()).expect("the prop arrives with its texture");
        assert!(std::path::Path::new(tex).starts_with(local.parent().unwrap()), "texture sits in the model's sandbox folder: {tex}");
        assert_eq!(std::fs::read(tex).unwrap(), std::fs::read(&wood).unwrap(), "same texture");
        assert_eq!(m.uv.len(), m.pos.len());
        let names: Vec<String> = std::fs::read_dir(local.parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert!(names.iter().all(|n| !n.contains("secret")), "files outside the model's folder area aren't sent: {names:?}");
    }

    #[test]
    fn guest_props_reach_the_host_textured() {
        let d = dir("guest_props");
        let pack = d.join("guestpack");
        std::fs::create_dir_all(&pack).unwrap();
        let tex = pack.join("crate_diffuse.png");
        image::RgbaImage::from_fn(4, 4, |x, _| image::Rgba([x as u8 * 50, 90, 40, 255])).save(&tex).unwrap();
        std::fs::write(pack.join("crate.mtl"), "newmtl c\nmap_Kd crate_diffuse.png\n").unwrap();
        std::fs::write(pack.join("crate.obj"), "mtllib crate.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl c\nf 1/1 2/2 3/3\n").unwrap();
        let model = pack.join("crate.obj").to_string_lossy().to_string();
        let mut hm = Map::default();
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        wait(&mut [&mut h, &mut g], "welcome", |p| p[1].s.welcomed);
        // the guest places a prop from its own disk
        g.m.add(Object::new(Kind::Prop { model: model.clone(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::Wood));
        wait(&mut [&mut h, &mut g], "host gets the model", |p| p[0].got.iter().any(|r| r.assets.iter().any(|a| a.0 == model)));
        let local = h.got.iter().flat_map(|r| r.assets.clone()).find(|a| a.0 == model).unwrap().1;
        let m = crate::mesh::load_model(&local.to_string_lossy()).unwrap();
        let t = m.materials.iter().find(|t| !t.is_empty()).expect("textured on the host too");
        assert_eq!(std::fs::read(t).unwrap(), std::fs::read(&tex).unwrap());
    }

    /// A real Half-Life prop as Anvil imports it (textures two folders up,
    /// in the content folder). Point ANVIL_REAL_CONTENT at a content folder
    /// with models/props_interiors/computer_monitor_p1.obj to run it.
    #[test]
    fn real_imported_prop_arrives_textured() {
        let Ok(src) = std::env::var("ANVIL_REAL_CONTENT") else { return };
        let src = std::path::PathBuf::from(src);
        let rel_obj = "models/props_interiors/computer_monitor_p1.obj";
        if !src.join(rel_obj).is_file() {
            return;
        }
        // copy it into this program's content folder, same layout as an import
        let content = crate::mount::content_dir();
        for rel in [rel_obj, "models/props_interiors/computer_monitor_p1.mtl", "materials/models/props_interiors/computer.png", "materials/models/props_interiors/screen.png"] {
            let to = content.join(rel);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(src.join(rel), &to).unwrap();
        }
        let model = content.join(rel_obj).to_string_lossy().to_string();
        let d = dir("real_prop");
        let mut hm = Map::default();
        hm.add(Object::new(Kind::Prop { model: model.clone(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::Plastic));
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        wait(&mut [&mut h, &mut g], "model", |p| p[1].got.iter().any(|r| r.assets.iter().any(|a| a.0 == model)));
        let local = g.got.iter().flat_map(|r| r.assets.clone()).find(|a| a.0 == model).unwrap().1;
        let m = crate::mesh::load_model(&local.to_string_lossy()).unwrap();
        let texs: Vec<&String> = m.materials.iter().filter(|t| !t.is_empty()).collect();
        println!("REAL prop: {} triangles, textures {:?}", m.tris.len(), texs.iter().map(|t| std::path::Path::new(t).file_name().unwrap().to_string_lossy()).collect::<Vec<_>>());
        assert_eq!(texs.len(), 3, "all three materials textured");
        assert!(texs.iter().all(|t| std::path::Path::new(t).is_file()));
        let monitor_png = std::fs::read(content.join("materials/models/props_interiors/computer.png")).unwrap();
        assert!(texs.iter().any(|t| std::fs::read(t).unwrap() == monitor_png));
    }

    #[test]
    fn hostile_model_bundles_are_refused() {
        let png = {
            let mut c = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255])).write_to(&mut c, image::ImageFormat::Png).unwrap();
            b64_encode(c.get_ref())
        };
        assert!(check_bundle("m.obj", &[("ab12_wood.png".into(), png.clone()), ("m.mtl".into(), b64_encode(b"newmtl x"))]).is_ok());
        for bad in ["../evil.png", ".hidden.png", "sub/x.png", r"sub\x.png", "x.exe", "C:x.png", ""] {
            assert!(check_bundle("m.obj", &[(bad.to_string(), png.clone())]).is_err(), "{bad}");
            assert!(check_bundle("m.glb", &[(bad.to_string(), png.clone())]).is_err(), "{bad}");
        }
        assert!(check_bundle("m.obj", &[("fake.png".into(), b64_encode(b"MZ not a picture"))]).is_err(), "not really an image");
        let many: Vec<(String, String)> = (0..70).map(|i| (format!("t{i}.png"), png.clone())).collect();
        assert!(check_bundle("m.obj", &many).is_err(), "too many files");
        assert!(check_bundle("m.obj", &[("a.png".into(), png.clone()), ("A.PNG".into(), png.clone())]).is_err(), "same name twice");
        // glTF models bring a .bin and textures, nothing else
        assert!(check_bundle("m.glb", &[("x_mesh.bin".into(), b64_encode(&[1, 2, 3])), ("x_tex0.png".into(), png.clone())]).is_ok());
        assert!(check_bundle("m.glb", &[("x.mtl".into(), b64_encode(b"newmtl x"))]).is_err());
        assert!(check_bundle("m.obj", &[("x.bin".into(), b64_encode(&[1]))]).is_err());
        // and a received .gltf may only point at those files
        let files = vec![("x_mesh.bin".to_string(), vec![0u8; 4])];
        assert!(check_gltf(br#"{"buffers":[{"uri":"x_mesh.bin","byteLength":4}]}"#, &files).is_ok());
        for bad in [
            r#"{"buffers":[{"uri":"../../secret.bin"}]}"#,
            r#"{"images":[{"uri":"C:/Users/me/a.png"}]}"#,
            r#"{"images":[{"uri":"other.png"}]}"#,
            r#"{"buffers":[{"uri":"\\\\pc\\share\\a.bin"}]}"#,
            "MZ",
        ] {
            assert!(check_gltf(bad.as_bytes(), &files).is_err(), "{bad}");
        }
    }

    /// A Sketchfab-style .gltf (separate .bin, textures in a subfolder) and a
    /// .glb with an embedded texture both arrive textured.
    #[test]
    fn sketchfab_models_arrive_textured() {
        let d = dir("gltf_props");
        let src = d.join("downloads").join("abc_crate").join("source");
        std::fs::create_dir_all(src.join("textures")).unwrap();
        let tex = src.join("textures").join("crate_baseColor.png");
        image::RgbaImage::from_fn(16, 16, |x, y| image::Rgba([x as u8 * 15, y as u8 * 15, 90, 255])).save(&tex).unwrap();
        let mut bin: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        bin.extend([0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0].iter().flat_map(|f| f.to_le_bytes()));
        std::fs::write(src.join("scene.bin"), &bin).unwrap();
        let gltf = serde_json::json!({
            "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "material": 0 }] }],
            "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }],
            "textures": [{ "source": 0 }], "images": [{ "uri": "textures/crate_baseColor.png" }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" }
            ],
            "bufferViews": [{ "buffer": 0, "byteLength": 36 }, { "buffer": 0, "byteOffset": 36, "byteLength": 24 }],
            "buffers": [{ "uri": "scene.bin", "byteLength": 60 }]
        });
        std::fs::write(src.join("scene.gltf"), gltf.to_string()).unwrap();
        let gltf_model = src.join("scene.gltf").to_string_lossy().to_string();
        // a .glb with its texture inside (what Sketchfab's "glb" download is)
        let png = d.join("t.png");
        image::RgbaImage::from_fn(8, 8, |x, _| image::Rgba([x as u8 * 30, 200, 10, 255])).save(&png).unwrap();
        let mut scene = Map::default();
        let t = scene.add_texture(TextureDef::new("t".into(), png.to_string_lossy().to_string()));
        let mut b = Object::brush(Shape::Box, Vec3::splat(2.0), Vec3::ZERO, [255; 3], Material::Plastic);
        b.texture = Some(t);
        scene.add(b);
        let glb_path = d.join("downloads").join("def_barrel.glb");
        std::fs::write(&glb_path, crate::blender_export::scene_glb(&scene, &mut crate::mesh::ModelCache::default(), 1.0)).unwrap();
        let glb_model = glb_path.to_string_lossy().to_string();

        let mut hm = Map::default();
        for m in [&gltf_model, &glb_model] {
            hm.add(Object::new(Kind::Prop { model: m.clone(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::Plastic));
        }
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        let got = |p: &P, m: &str| p.got.iter().flat_map(|r| r.assets.clone()).find(|a| a.0 == m).map(|a| a.1);
        wait(&mut [&mut h, &mut g], "both models", |p| got(p[1], &gltf_model).is_some() && got(p[1], &glb_model).is_some());
        for m in [&gltf_model, &glb_model] {
            let local = got(&g, m).unwrap();
            assert!(local.starts_with(d.join("guest_cache")), "{}", local.display());
            let theirs = crate::mesh::load_model(m).unwrap();
            let mine = crate::mesh::load_model(&local.to_string_lossy()).unwrap_or_else(|e| panic!("{}: {e}", local.display()));
            assert_eq!(mine.tris.len(), theirs.tris.len(), "same shape");
            assert_eq!(mine.uv.len(), mine.pos.len());
            let t = mine.materials.iter().find(|t| !t.is_empty()).unwrap_or_else(|| panic!("{m} arrives textured: {:?}", mine.materials));
            assert!(std::path::Path::new(t).is_file(), "{t}");
            let a = image::open(t).unwrap().to_rgba8();
            let b = image::open(theirs.materials.iter().find(|t| !t.is_empty()).unwrap()).unwrap().to_rgba8();
            assert_eq!(a.as_raw(), b.as_raw(), "same texture pixels for {m}");
        }
        // only the model's own files went: one .gltf/.glb, one .bin, its textures
        let names: Vec<String> = std::fs::read_dir(got(&g, &gltf_model).unwrap().parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(h.s.log.iter().all(|l| !l.contains("can't be sent")), "{:?}", h.s.log);
    }

    /// Real Sketchfab downloads: set ANVIL_REAL_GLB to model paths split by ';'.
    #[test]
    fn real_sketchfab_models_arrive_textured() {
        let Ok(list) = std::env::var("ANVIL_REAL_GLB") else { return };
        let models: Vec<String> = list.split(';').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect();
        let d = dir("real_glb");
        let mut hm = Map::default();
        for m in &models {
            hm.add(Object::new(Kind::Prop { model: m.clone(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::Plastic));
        }
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        let got = |p: &P, m: &str| p.got.iter().flat_map(|r| r.assets.clone()).find(|a| a.0 == m).map(|a| a.1);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(60) && !models.iter().all(|m| got(&g, m).is_some()) {
            for p in [&mut h, &mut g] {
                let r = p.s.pump(&mut p.m, &p.pr);
                p.got.push(r);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        println!("after {:?}: host log {:?}\nguest log {:?}", t.elapsed(), h.s.log, g.s.log);
        for m in &models {
            let local = got(&g, m).unwrap_or_else(|| panic!("{m} never arrived"));
            let theirs = crate::mesh::load_model(m).unwrap();
            let mine = crate::mesh::load_model(&local.to_string_lossy()).unwrap();
            let tex: Vec<&String> = mine.materials.iter().filter(|t| !t.is_empty()).collect();
            let size: u64 = std::fs::read_dir(local.parent().unwrap()).unwrap().flatten().map(|e| e.metadata().unwrap().len()).sum();
            println!(
                "REAL {}: {} tris (host {}), {} textured materials (host {}), {} KB sent (file {} KB)",
                m.rsplit(['/', '\\']).next().unwrap(),
                mine.tris.len(),
                theirs.tris.len(),
                tex.len(),
                theirs.materials.iter().filter(|t| !t.is_empty()).count(),
                size / 1024,
                std::fs::metadata(m).unwrap().len() / 1024
            );
            assert_eq!(mine.tris.len(), theirs.tris.len());
            assert_eq!(tex.len(), theirs.materials.iter().filter(|t| !t.is_empty()).count());
            assert!(tex.iter().all(|t| image::image_dimensions(t).is_ok()));
        }
        println!("host log: {:?}", h.s.log);
    }

    /// A model with huge textures still gets through: they're shrunk to fit.
    #[test]
    fn big_sketchfab_textures_are_shrunk_to_fit() {
        let d = dir("gltf_big");
        let src = d.join("big");
        std::fs::create_dir_all(&src).unwrap();
        // noise doesn't compress: ~40 MB of png, over the 32 MB transfer limit
        let mut seed = 12345u32;
        let img = image::RgbImage::from_fn(3700, 3700, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgb([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8])
        });
        img.save(src.join("huge.png")).unwrap();
        assert!(std::fs::metadata(src.join("huge.png")).unwrap().len() > 33 * 1024 * 1024);
        let bin: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        std::fs::write(src.join("m.bin"), &bin).unwrap();
        let gltf = serde_json::json!({
            "asset": { "version": "2.0" }, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "material": 0 }] }],
            "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }],
            "textures": [{ "source": 0 }], "images": [{ "uri": "huge.png" }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" }
            ],
            "bufferViews": [{ "buffer": 0, "byteLength": 36 }, { "buffer": 0, "byteOffset": 36, "byteLength": 24 }],
            "buffers": [{ "uri": "m.bin", "byteLength": 60 }]
        });
        std::fs::write(src.join("m.gltf"), gltf.to_string()).unwrap();
        let model = src.join("m.gltf").to_string_lossy().to_string();
        let mut hm = Map::default();
        hm.add(Object::new(Kind::Prop { model: model.clone(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::Plastic));
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        wait(&mut [&mut h, &mut g], "model download", |p| p[1].got.iter().any(|r| r.assets.iter().any(|a| a.0 == model)));
        let local = g.got.iter().flat_map(|r| r.assets.clone()).find(|a| a.0 == model).unwrap().1;
        let m = crate::mesh::load_model(&local.to_string_lossy()).unwrap();
        let t = m.materials.iter().find(|t| !t.is_empty()).expect("still textured");
        let (w, hh) = image::image_dimensions(t).unwrap();
        assert!(w <= 2048 && hh <= 2048 && w >= 1024, "{w}x{hh}");
        assert!(h.s.log.iter().any(|l| l.contains("shrunk to 2048")), "{:?}", h.s.log);
    }

    #[test]
    fn wrong_code_and_versions_are_refused() {
        let d = dir("refuse");
        let mut hm = Map::default();
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("c")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, "WRONG123", "G", [2, 2, 2], d.join("g")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "refusal", |p| p[1].s.ended.is_some());
        assert!(g.s.ended.as_ref().unwrap().contains("Wrong room code"), "{:?}", g.s.ended);
        assert!(h.s.pending.is_empty());

        // an older Anvil gets a clear version message
        let mut raw = TcpStream::connect(&addr).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let hello = serde_json::to_string(&Msg::Hello { proto: PROTOCOL, app: "0.0.1".into(), name: "Old".into(), color: [0; 3], code: h.s.code.clone() }).unwrap();
        raw.write_all(format!("{hello}\n").as_bytes()).unwrap();
        let mut l = String::new();
        BufReader::new(raw).read_line(&mut l).unwrap();
        assert!(l.contains("Version mismatch") && l.contains("0.0.1") && l.contains(APP_VERSION), "{l}");
    }

    /// A hand-written client that sends whatever it likes.
    struct Raw {
        w: TcpStream,
        rx: mpsc::Receiver<String>,
    }

    impl Raw {
        fn connect(addr: &str, code: &str) -> Raw {
            let w = TcpStream::connect(addr).unwrap();
            let r = BufReader::new(w.try_clone().unwrap());
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                for l in r.lines() {
                    let Ok(l) = l else { break };
                    if tx.send(l).is_err() {
                        break;
                    }
                }
                let _ = tx.send("<closed>".into());
            });
            let mut me = Raw { w, rx };
            me.send(&Msg::Hello { proto: PROTOCOL, app: APP_VERSION.into(), name: "Mallory".into(), color: [0; 3], code: code.into() });
            me
        }

        fn send(&mut self, m: &Msg) {
            let s = serde_json::to_string(m).unwrap();
            let _ = self.w.write_all(format!("{s}\n").as_bytes());
        }

        /// Pumps the host until a line containing `needle` arrives.
        fn expect(&mut self, h: &mut P, needle: &str) -> String {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(8) {
                let r = h.s.pump(&mut h.m, &h.pr);
                h.got.push(r);
                while let Ok(l) = self.rx.try_recv() {
                    if needle.split('|').any(|n| l.contains(n)) {
                        return l;
                    }
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            panic!("never got {needle}");
        }
    }

    #[test]
    fn peers_cant_read_files_or_send_bad_data() {
        let d = dir("evil");
        let (mut hm, png, _) = host_map(&d);
        let secret = d.join("secret.png");
        std::fs::write(&secret, b"\x89PNG not for you").unwrap();
        let secret = secret.to_string_lossy().to_string();
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("c")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut raw = Raw::connect(&addr, &code);
        let t = Instant::now();
        while h.s.pending.is_empty() && t.elapsed() < Duration::from_secs(5) {
            h.s.pump(&mut h.m, &h.pr);
            std::thread::sleep(Duration::from_millis(10));
        }
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        raw.expect(&mut h, "Welcome");

        // a file the map doesn't use is never sent
        let other = d.join("unrelated.png");
        std::fs::copy(&png, &other).unwrap();
        raw.send(&Msg::AssetReq { path: other.to_string_lossy().to_string() });
        let l = raw.expect(&mut h, "AssetMissing|AssetData");
        assert!(l.contains("AssetMissing"), "{l}");

        // ...and adding a file to the map yourself doesn't make the host send it
        let mut textures = h.m.textures.clone();
        let mut t = TextureDef::new("x".into(), secret.clone());
        t.id = 999;
        textures.push(t);
        let mut t2 = TextureDef::new("y".into(), r"\\evil-server\share\steal.png".into());
        t2.id = 1000;
        textures.push(t2);
        raw.send(&Msg::Meta { from: 0, seq: 1, name: "m".into(), folders: vec![], textures });
        raw.expect(&mut h, "Ack");
        assert!(h.m.textures.iter().any(|t| t.image == secret));
        let blocked: Vec<String> = h.got.iter().flat_map(|r| r.block.clone()).collect();
        assert!(blocked.contains(&secret) && blocked.iter().any(|p| p.contains("evil-server")), "peer paths are blocked for the host's loaders");
        raw.send(&Msg::AssetReq { path: secret.clone() });
        let l = raw.expect(&mut h, "AssetMissing|AssetData");
        assert!(l.contains("AssetMissing"), "secret leaked: {l}");
        // the host's own texture is fine to share
        raw.send(&Msg::AssetReq { path: png.clone() });
        let l = raw.expect(&mut h, "AssetMissing|AssetData");
        assert!(l.contains("AssetData"), "{l}");

        // broken geometry gets the sender removed and changes nothing
        let before = h.m.objects.clone();
        let mut bad = Object::new(Kind::Mesh { verts: vec![Vec3::ZERO; 3], faces: vec![vec![0, 1, 99]] }, Vec3::ZERO, [0; 3], Material::Plastic);
        bad.id = 5;
        raw.send(&Msg::Upsert { from: 0, seq: 2, objects: vec![bad] });
        raw.expect(&mut h, "removed you");
        assert_eq!(h.m.objects, before);
        assert!(h.s.peers.is_empty());
    }

    #[test]
    fn oversized_hello_is_dropped() {
        let d = dir("big");
        let mut hm = Map::default();
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("c")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let mut h = P::new(hs, hm);
        let mut raw = TcpStream::connect(&addr).unwrap();
        raw.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let junk = vec![b'a'; 200 * 1024];
        let _ = raw.write_all(&junk);
        let t = Instant::now();
        let mut buf = [0u8; 16];
        loop {
            h.s.pump(&mut h.m, &h.pr);
            match raw.read(&mut buf) {
                Ok(0) => break,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_) => break,
                Ok(_) => {}
            }
            assert!(t.elapsed() < Duration::from_secs(6), "host kept the connection open");
        }
        assert!(h.s.pending.is_empty());
    }

    #[test]
    fn helpers_are_safe() {
        use std::net::IpAddr;
        for (ip, ok) in [
            ("192.168.1.5", true),
            ("10.0.0.2", true),
            ("172.20.1.1", true),
            ("127.0.0.1", true),
            ("100.101.102.103", true),
            ("8.8.8.8", false),
            ("1.1.1.1", false),
            ("::1", true),
            ("fd7a:115c:a1e0::1", true),
            ("2001:4860::8888", false),
        ] {
            assert_eq!(is_private_ip(ip.parse::<IpAddr>().unwrap()), ok, "{ip}");
        }
        for n in 0..40usize {
            let data: Vec<u8> = (0..n).map(|i| (i * 37 % 256) as u8).collect();
            assert_eq!(b64_decode(&b64_encode(&data)).unwrap(), data);
        }
        assert!(b64_decode("@@@@").is_none());
        let n = sandbox_name(r"..\..\Windows\System32\evil.png").unwrap();
        assert!(!n.contains('\\') && !n.contains('/') && !n.contains("..") && n.ends_with("_evil.png"), "{n}");
        assert!(sandbox_name("C:/x/run.exe").is_none());
        assert!(sandbox_name("C:/x/model.OBJ").unwrap().ends_with(".obj"));
        let a = new_invite_code();
        assert_eq!(a.len(), 8);
        assert_ne!(a, new_invite_code());
        assert!(crate::texture::is_network_path(r"\\server\share\a.png") && crate::texture::is_network_path("//server/a.png"));
        assert!(!crate::texture::is_network_path(r"C:\a.png"));
        assert!(crate::texture::open_image(r"\\127.0.0.1\c$\nothing.png").is_none());
        let mut o = Object::brush(Shape::Box, Vec3::ONE, Vec3::ZERO, [0; 3], Material::Plastic);
        o.id = 3;
        assert!(validate_object(&o).is_ok());
        o.pos.x = f32::NAN;
        assert!(validate_object(&o).is_err());
    }

    /// Joining with just the room code: the host is found on the network,
    /// a wrong code finds nothing, and the found address really is the room.
    #[test]
    fn room_code_finds_the_room() {
        use crate::room;
        let d = dir("room_code");
        let (mut hm, _, _) = host_map(&d);
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        // the session's own beacon may share ports with other tests: use a private one
        let beacon = room::Beacon::start(&hs.code, hs.port, &[0], false).unwrap();
        let here = [std::net::Ipv4Addr::LOCALHOST];
        let code = hs.code.clone();
        let pretty = format!("{}-{}", &code[..4], &code[4..]).to_lowercase();
        let found = room::find(&pretty, &here, &[beacon.port], Duration::from_secs(3)).unwrap();
        assert_eq!(found.port(), hs.port);

        // a different (valid-looking) code: nobody answers
        let other = if code.starts_with('A') { format!("B{}", &code[1..]) } else { format!("A{}", &code[1..]) };
        let t = Instant::now();
        let e = room::find(&other, &here, &[beacon.port], Duration::from_millis(900)).unwrap_err();
        assert!(e.contains("No room") && t.elapsed() >= Duration::from_millis(800), "{e}");
        // not a code at all
        assert!(room::find("hello", &here, &[beacon.port], Duration::from_millis(100)).unwrap_err().contains("isn't a room code"));
        assert_eq!(room::normalize("abcd ef23"), Some("ABCDEF23".into()));
        assert_eq!(room::normalize("ABCD-EF2O"), None, "O isn't in codes (looks like 0)");

        // join through what the search found
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&found.to_string(), &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        wait(&mut [&mut h, &mut g], "welcome", |p| p[1].s.welcomed);

        // when the room closes, its code stops answering
        drop(beacon);
        h.s.leave("done");
        std::thread::sleep(Duration::from_millis(400));
        assert!(room::find(&code, &here, &[found.port()], Duration::from_millis(600)).is_err());
    }

    /// A raw answer that wasn't made with the room code is ignored.
    #[test]
    fn room_code_answers_must_prove_the_code() {
        use crate::room;
        let fake = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = fake.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            for _ in 0..20 {
                if let Ok((n, from)) = fake.recv_from(&mut buf) {
                    let q = String::from_utf8_lossy(&buf[..n]).to_string();
                    let nonce = q.split(' ').nth(2).unwrap_or("").to_string();
                    let _ = fake.send_to(format!("ANVILROOM2 HERE {nonce} 4444 0123456789abcdef").as_bytes(), from);
                }
            }
        });
        let r = room::find("ABCD-EF23", &[std::net::Ipv4Addr::LOCALHOST], &[port], Duration::from_millis(900));
        assert!(r.is_err(), "a forged answer must not be trusted: {r:?}");
    }

    /// A guest whose window is busy (a file dialog open) sends nothing for a
    /// while: the keep-alive pings keep them in the room.
    #[test]
    fn quiet_guest_stays_in_the_room() {
        let d = dir("quiet");
        let (mut hm, _, _) = host_map(&d);
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        wait(&mut [&mut h, &mut g], "welcome", |p| p[1].s.welcomed);
        // the guest's app freezes for longer than the host's quiet limit (2 s in tests)
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(4) {
            let r = h.s.pump(&mut h.m, &h.pr);
            h.got.push(r);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(h.s.peers.len(), 1, "guest still in the room: {:?}", h.s.log);
        let r = g.s.pump(&mut g.m, &g.pr);
        g.got.push(r);
        assert!(g.s.ended.is_none(), "{:?}", g.s.ended);
        // and edits still flow both ways
        let id = h.m.objects[0].id;
        h.m.get_mut(id).unwrap().pos.y = 9.0;
        wait(&mut [&mut h, &mut g], "edit after the freeze", |p| p[1].m.get(id).is_some_and(|o| o.pos.y == 9.0));
    }

    /// A guest whose connection drops can rejoin with the same code and gets
    /// the room as it is now (edits made while they were away included).
    #[test]
    fn dropped_guest_rejoins_with_the_same_code() {
        let d = dir("rejoin");
        let (mut hm, _, _) = host_map(&d);
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        wait(&mut [&mut h, &mut g], "welcome", |p| p[1].s.welcomed);
        // the connection drops
        h.s.kick(c);
        wait(&mut [&mut h, &mut g], "guest sees it", |p| p[1].s.ended.is_some());
        // the room carries on without them
        h.m.add(Object::brush(Shape::Box, Vec3::ONE, Vec3::new(9.0, 0.0, 0.0), [5; 3], Material::Wood));
        let want = h.m.objects.len();
        // rejoin: same code, approved again
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g], "second join request", |p| p[0].s.pending.len() == 1);
        let c = h.s.pending[0].conn;
        h.s.approve(c, &h.m);
        wait(&mut [&mut h, &mut g], "back in with the current map", |p| p[1].s.welcomed && p[1].m.objects.len() == want);
        let ids = |m: &Map| m.objects.iter().map(|o| o.id).collect::<Vec<_>>();
        assert_eq!(ids(&g.m), ids(&h.m));
    }

    /// A guest imports a Source map in the middle of a session: nobody gets
    /// dropped, and the host (and other guests) get every object, folder and
    /// texture, with each face's texture alignment intact.
    #[test]
    fn guest_imports_a_bsp_without_leaving() {
        let d = dir("bsp_guest");
        let (mut hm, _, _) = host_map(&d);
        let hs = Session::host(&mut hm, "H", [1, 1, 1], 0, false, d.join("host_cache")).unwrap();
        let addr = format!("127.0.0.1:{}", hs.port);
        let code = hs.code.clone();
        let mut h = P::new(hs, hm);
        let mut g = P::new(Session::join(&addr, &code, "G", [2, 2, 2], d.join("guest_cache")).unwrap(), Map::default());
        let mut g2 = P::new(Session::join(&addr, &code, "G2", [3, 3, 3], d.join("g2_cache")).unwrap(), Map::default());
        wait(&mut [&mut h, &mut g, &mut g2], "join requests", |p| p[0].s.pending.len() == 2);
        for c in h.s.pending.iter().map(|p| p.conn).collect::<Vec<_>>() {
            h.s.approve(c, &h.m);
        }
        wait(&mut [&mut h, &mut g, &mut g2], "welcome", |p| p[1].s.welcomed && p[2].s.welcomed);

        // the guest imports (the same steps File > Import Source map does)
        let bsp = crate::bsp::Bsp::parse(&super::bsp_import::synthetic_bsp()).unwrap();
        let content = crate::mount::Layered { files: &bsp.pak, dirs: Vec::new(), base: None };
        let opts = crate::bsp::Options { scale: 0.07, spawn_size: Vec3::new(6.0, 0.2, 6.0), props: true };
        let imp = crate::bsp::import_parsed(&bsp, "synthetic", &content, &opts, &|_| {}).unwrap();
        let ids = crate::bsp::apply(&mut g.m, imp);
        let want = g.m.objects.len();
        wait(&mut [&mut h, &mut g, &mut g2], "import reaches everyone", |p| p[0].m.objects.len() == want && p[2].m.objects.len() == want);
        assert!(g.s.ended.is_none() && g2.s.ended.is_none() && h.s.peers.len() == 2, "everyone still connected: {:?} {:?}", g.s.ended, h.s.log);
        for id in &ids {
            let a = g.m.get(*id).unwrap();
            assert_eq!(Some(a), h.m.get(*id), "host has object {id} exactly");
            assert_eq!(Some(a), g2.m.get(*id), "other guest has object {id} exactly");
        }
        assert_eq!(h.m.folders.len(), g.m.folders.len());
        assert!(h.m.folders.iter().any(|f| f.name == "synthetic"));
        assert_eq!(h.m.textures.len(), g.m.textures.len());
        // the texture picture itself arrives too
        let tex = g.m.textures.iter().find(|t| t.name == "checker").unwrap().image.clone();
        wait(&mut [&mut h, &mut g, &mut g2], "texture file", |p| p[2].got.iter().any(|r| r.assets.iter().any(|a| a.0 == tex)));

        // the host edits an imported brush; the importing guest sees it
        let id = ids[0];
        h.m.get_mut(id).unwrap().pos.x += 5.0;
        let x = h.m.get(id).unwrap().pos.x;
        wait(&mut [&mut h, &mut g, &mut g2], "edit of imported brush", |p| (p[1].m.get(id).unwrap().pos.x - x).abs() < 1e-4);
    }
}

#[test]
fn model_thumbnails_render_framed() {
    use crate::thumbs::*;
    let dir = out_dir("thumbs");
    // a tall thin box: the frame must fit it whatever its size
    let obj = dir.join("pillar.obj");
    let mut s = String::new();
    for (x, y, z) in [(-1.0, 0.0, -1.0), (1.0, 0.0, -1.0), (1.0, 0.0, 1.0), (-1.0, 0.0, 1.0), (-1.0, 30.0, -1.0), (1.0, 30.0, -1.0), (1.0, 30.0, 1.0), (-1.0, 30.0, 1.0)] {
        s += &format!("v {x} {y} {z}\n");
    }
    for f in ["1 2 3 4", "8 7 6 5", "1 5 6 2", "2 6 7 3", "3 7 8 4", "4 8 5 1"] {
        s += &format!("f {f}\n");
    }
    std::fs::write(&obj, s).unwrap();
    let mut map = Map::default();
    map.add(Object::new(Kind::Prop { model: obj.to_string_lossy().to_string(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [220, 60, 60], Material::Plastic));
    let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
    let ctx = eframe::egui::Context::default();
    let mut r = crate::view3d::Renderer::default();
    let px = render_scene(&ctx, &mut r, &scene, &mut crate::texture::TexCache::default()).unwrap();
    assert_eq!(px.len(), THUMB * THUMB * 4);
    let at = |x: usize, y: usize| &px[(y * THUMB + x) * 4..(y * THUMB + x) * 4 + 3];
    assert_eq!(at(1, 1), &[38, 42, 50], "corner is background");
    let c = at(THUMB / 2, THUMB / 2);
    assert!(c[0] > c[1] + 30, "center shows the red model: {c:?}");
    // the whole pillar fits: rows near the top and bottom both have model pixels
    let row_has = |y: usize| (0..THUMB).any(|x| at(x, y) != [38, 42, 50]);
    let first = (0..THUMB).find(|y| row_has(*y)).unwrap();
    let last = (0..THUMB).rev().find(|y| row_has(*y)).unwrap();
    assert!(first > 0 && last < THUMB - 1 && last - first > THUMB / 2, "{first}..{last}");
    image::RgbaImage::from_raw(THUMB as u32, THUMB as u32, px).unwrap().save(dir.join("thumb.png")).unwrap();
    // disk cache name changes when the file changes
    let k1 = cache_key(&obj.to_string_lossy());
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&obj, std::fs::read_to_string(&obj).unwrap() + "\n").unwrap();
    assert_ne!(k1, cache_key(&obj.to_string_lossy()));
}

#[test]
fn preview_shapes_and_extrude_height() {
    use crate::previews::*;
    let c: [Vec3; 8] = std::array::from_fn(|i| Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32));
    let e = box_edges(c);
    assert_eq!(e.len(), 12);
    assert!(e.iter().all(|(a, b)| ((*a - *b).length() - 1.0).abs() < 1e-6), "every edge is one unit long");
    let pts = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 4.0), Vec3::new(0.0, 0.0, 4.0)];
    assert_eq!(prism_edges(&pts, 2.0, 3.0).len(), 12);
    // camera in front of the outline, looking at it: the height is where the
    // mouse ray crosses the vertical plane through the middle
    let cam = Vec3::new(2.0, 5.0, -20.0);
    let target = Vec3::new(2.0, 2.0 + 7.5, 2.0);
    let d = (target - cam).normalize();
    let h = extrude_height_3d(cam, d, &pts, 2.0, Vec3::Z).unwrap();
    assert!((h - 7.5).abs() < 1e-3, "{h}");
    // looking straight down there's no side plane to use
    assert!(extrude_height_3d(cam, Vec3::NEG_Y, &pts, 2.0, Vec3::NEG_Y).is_none());
}

#[test]
fn shift_constrain_shapes() {
    use crate::previews::{outline_rect, square_end};
    use glam::Vec2;
    let r = outline_rect(Vec3::new(1.0, 2.0, 1.0), Vec3::new(5.0, 9.0, -2.0), false);
    assert_eq!(r.len(), 4);
    assert!(r.iter().all(|p| p.y == 2.0), "outline stays on the start height");
    assert_eq!((r[2].x, r[2].z), (5.0, -2.0));
    let sq = outline_rect(Vec3::ZERO, Vec3::new(3.0, 0.0, -7.0), true);
    assert_eq!((sq[2].x, sq[2].z), (7.0, -7.0), "square keeps the drag direction");
    assert!(outline_rect(Vec3::ZERO, Vec3::new(3.0, 0.0, 0.0), false).is_empty());
    assert_eq!(square_end(Vec2::new(1.0, 1.0), Vec2::new(-3.0, 2.0)), Vec2::new(-3.0, 5.0));
}

#[test]
fn randomize_only_touches_ticked_axes() {
    use crate::scatter::{randomize, ScatterSpec};
    let base: Vec<Object> = (0..50).map(|i| Object::brush(Shape::Box, Vec3::ONE, Vec3::new(i as f32, 0.0, 0.0), [0; 3], Material::Wood)).collect();
    let spec = ScatterSpec { pos_axes: [true, false, true], pos_min: -0.5, pos_max: 0.5, rot_axes: [false, true, false], rot_min: -20.0, rot_max: 20.0 };
    let mut a = base.clone();
    randomize(&mut a, 42, &spec);
    let mut b = base.clone();
    randomize(&mut b, 42, &spec);
    assert_eq!(a, b, "same seed, same result");
    let mut moved_any = false;
    for (o, r) in base.iter().zip(&a) {
        let d = r.pos - o.pos;
        assert!(d.y == 0.0 && r.rot.x == 0.0 && r.rot.z == 0.0, "untouched axes stay put");
        assert!(d.x.abs() <= 0.5 && d.z.abs() <= 0.5 && r.rot.y.abs() <= 20.0);
        moved_any |= d.x != 0.0;
    }
    assert!(moved_any);
    let mut c = base.clone();
    randomize(&mut c, 43, &spec);
    assert_ne!(a, c, "another seed, another layout");
}

#[test]
fn spawns_are_flat_and_invisible_in_roblox() {
    assert!(Settings::default().spawn_size.y <= 0.2 + 1e-6);
    let mut map = Map::default();
    map.add(Object::new(Kind::Spawn { size: Vec3::new(6.0, 0.2, 6.0) }, Vec3::ZERO, [90, 200, 110], Material::SmoothPlastic));
    let nodes = export_roblox::build_nodes(&map, &mut ModelCache::default(), &Settings::default());
    let xml = export_roblox::to_rbxmx(&nodes, "m");
    let at = xml.find("\"SpawnLocation\"").unwrap();
    let item = &xml[at..at + xml[at..].find("</Item>").unwrap()];
    assert!(item.contains("<float name=\"Transparency\">1</float>"), "{item}");
    assert!(!item.contains("\"Decal\""));
}

#[test]
fn far_grid_fades_out_instead_of_shimmering() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(640.0, 360.0));
    let cam = Camera::looking_at(Vec3::new(0.0, 6.0, 0.0), Vec3::new(0.0, 4.0, -60.0));
    let bg = [58u8, 66, 80];
    let opts = RenderOpts { fov: 70.0, grid: 1.0, plane_y: 0.0, show_grid: true, outlines: true, bg, scale: 1.0 / ctx.pixels_per_point(), filter: true, lighting: Default::default() };
    let mut r = Renderer::default();
    r.render(&ctx, rect, &cam, &opts, &[], &[], &HashMap::new(), &mut crate::texture::TexCache::default());
    let (w, h, px) = r.pixels();
    // how far each row is from the background, on average
    let row_diff = |y: usize| -> f32 { (0..w).map(|x| (0..3).map(|c| (px[(y * w + x) * 4 + c] as f32 - bg[c] as f32).abs()).sum::<f32>()).sum::<f32>() / w as f32 };
    image::RgbaImage::from_raw(w as u32, h as u32, px.to_vec()).unwrap().save(out_dir("grid").join("grid.png")).unwrap();
    let horizon = (0..h).rev().find(|y| row_diff(*y) < 0.5).unwrap_or(0);
    let near = row_diff(h - 5);
    let far = row_diff(horizon + 3);
    assert!(near > 1.5, "grid visible close up ({near})");
    assert!(far < near * 0.5, "grid fades toward the horizon (near {near}, far {far})");
}

#[test]
fn lighting_shadows_ao_fog_and_lamps() {
    use crate::lighting::*;
    use crate::view3d::{Camera, RenderOpts, Renderer};
    use std::time::Instant;
    let mut map = Map::default();
    map.add(Object::brush(Shape::Box, Vec3::new(120.0, 1.0, 120.0), Vec3::new(0.0, -0.5, 0.0), [200, 200, 200], Material::Concrete));
    map.add(Object::brush(Shape::Box, Vec3::new(40.0, 14.0, 1.0), Vec3::new(0.0, 7.0, -12.0), [190, 180, 170], Material::Brick));
    map.add(Object::brush(Shape::Box, Vec3::new(1.0, 14.0, 30.0), Vec3::new(-20.0, 7.0, 2.5), [190, 180, 170], Material::Brick));
    map.add(Object::brush(Shape::Box, Vec3::new(4.0, 4.0, 4.0), Vec3::new(4.0, 2.0, 2.0), [170, 120, 80], Material::Wood));
    map.add(Object::brush(Shape::Cylinder, Vec3::new(2.0, 10.0, 2.0), Vec3::new(-8.0, 5.0, 4.0), [220, 220, 225], Material::Marble));
    let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(800.0, 450.0));
    let cam = Camera::looking_at(Vec3::new(18.0, 14.0, 30.0), Vec3::new(-4.0, 2.0, -4.0));
    let dir = out_dir("lighting");
    let sun = sun_dir(-55.0, 45.0);
    let lamp = PointLight { pos: Vec3::new(-14.0, 3.0, -6.0), range: 14.0, brightness: 1.2, color: [1.0, 0.55, 0.2] };
    let mut shots = Vec::new();
    for q in 0..5u8 {
        let mut l = preset(q, sun, true, 400.0, true);
        if l.on {
            l.lights = vec![lamp];
        }
        let opts = RenderOpts { fov: 60.0, grid: 1.0, plane_y: 0.0, show_grid: false, outlines: false, bg: [58, 66, 80], scale: 1.0 / ctx.pixels_per_point(), filter: true, lighting: l };
        let mut r = Renderer::default();
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
        let t = Instant::now();
        for _ in 0..3 {
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
        }
        let ms = t.elapsed().as_secs_f32() * 1000.0 / 3.0;
        let (w, h, px) = r.pixels();
        image::RgbaImage::from_raw(w as u32, h as u32, px.to_vec()).unwrap().save(dir.join(format!("q{q}.png"))).unwrap();
        println!("LIGHT quality {} ({}): {ms:.1} ms", q, QUALITY_NAMES[q as usize]);
        shots.push((w, h, px.to_vec()));
    }
    // helpers: brightness of a world point in a shot
    let (w, h, _) = shots[0];
    let k = cam.px_scale(h as f32, 60.0);
    let at = |shot: &Vec<u8>, p: Vec3| -> f32 {
        let v = cam.to_view(p, &cam.basis());
        let (x, y) = ((w as f32 * 0.5 + v.x / v.z * k) as usize, (h as f32 * 0.5 - v.y / v.z * k) as usize);
        let i = (y * w + x) * 4;
        (shot[i] as f32 + shot[i + 1] as f32 + shot[i + 2] as f32) / 3.0
    };
    // the crate's shadow falls away from the sun on the floor
    let shade_spot = Vec3::new(4.0, 0.01, 2.0) - Vec3::new(sun.x, 0.0, sun.z).normalize() * 4.5;
    let open_floor = Vec3::new(12.0, 0.01, 12.0);
    let (lit, shaded) = (at(&shots[2].2, open_floor), at(&shots[2].2, shade_spot));
    assert!(shaded < lit * 0.8, "shadow behind the crate (lit {lit}, shaded {shaded})");
    let (lit0, shaded0) = (at(&shots[0].2, open_floor), at(&shots[0].2, shade_spot));
    assert!((lit0 - shaded0).abs() < 2.0, "no shadows when lighting is off");
    // the lamp warms the floor near it (red > blue there)
    let near_lamp = Vec3::new(-14.0, 0.01, -5.0);
    let v = cam.to_view(near_lamp, &cam.basis());
    let (x, y) = ((w as f32 * 0.5 + v.x / v.z * k) as usize, (h as f32 * 0.5 - v.y / v.z * k) as usize);
    let i = (y * w + x) * 4;
    let s1 = &shots[1].2;
    assert!(s1[i] as f32 > s1[i + 2] as f32 + 25.0, "lamp light is orange: {:?}", &s1[i..i + 3]);
    // the sky is a gradient: the top row is bluer than the horizon
    let top = &shots[1].2[(2 * w + w / 2) * 4..][..3];
    assert!(top[2] > top[0] + 40, "sky at the top is blue: {top:?}");
}

#[test]
fn building_trim_runs_inside_and_doors_cut_it() {
    use crate::building::{house_trim, inset_outline, trim_hole};
    use crate::map::Hole;
    let sq = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 10.0)];
    for pts in [sq.to_vec(), sq.iter().rev().copied().collect::<Vec<_>>()] {
        let inner = inset_outline(&pts, 1.0);
        let (mn, mx) = inner.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        assert!((mn.x - 1.0).abs() < 1e-4 && (mx.z - 9.0).abs() < 1e-4, "inset goes inward either winding: {mn} {mx}");
    }
    let trim = house_trim(&sq, 1.0, 12.0, 0.0, 0.8, 0.25, true, true, [255; 3]);
    let base: Vec<&Object> = trim.iter().filter(|o| o.name.starts_with("Baseboard")).collect();
    let crown: Vec<&Object> = trim.iter().filter(|o| o.name.starts_with("Crown")).collect();
    assert_eq!((base.len(), crown.len()), (4, 4));
    for o in &base {
        let Kind::Brush { size, .. } = &o.kind else { panic!() };
        assert!((o.pos.y - 0.4).abs() < 1e-4 && (size.y - 0.8).abs() < 1e-4);
        // sits against the inside face of the 1-thick walls (inner face at 0.5 / 9.5)
        assert!(o.pos.x > 0.5 && o.pos.x < 9.5 && o.pos.z > 0.5 && o.pos.z < 9.5, "{}", o.pos);
    }
    assert!(crown.iter().all(|o| (o.pos.y - (12.0 - 0.4)).abs() < 1e-4));
    // a door in the front wall (z = 0) cuts the baseboard in front of it, not the crown
    let mut wall = Object::brush(Shape::Box, Vec3::new(10.0, 12.0, 1.0), Vec3::new(5.0, 6.0, 0.0), [255; 3], Material::Brick);
    wall.id = 1;
    // exactly the hole the Door tool cuts (it only spans the wall's thickness)
    let door = Hole { min: Vec3::new(-1.5, -6.1, -0.6), max: Vec3::new(1.5, 1.0, 0.6) };
    let corners2 = crate::building::opening_reach(&wall, &door, 2.0);
    let front = base.iter().find(|o| o.pos.z < 1.0).unwrap();
    let cut2 = trim_hole(front, &corners2).expect("the door cuts the baseboard in front of it");
    let wide = (0..3).map(|k| cut2.max[k] - cut2.min[k]).fold(0.0f32, f32::max);
    assert!(wide >= 3.0 - 1e-3, "cut is at least door-wide: {cut2:?}");
    let back = base.iter().find(|o| o.pos.z > 9.0).unwrap();
    assert!(trim_hole(back, &corners2).is_none(), "the far wall's baseboard is untouched");
    assert!(crown.iter().all(|c| trim_hole(c, &corners2).is_none()), "the crown is above the door");
}

#[test]
fn themes_differ_and_use_the_accent() {
    use crate::themes::*;
    let accent = [200, 40, 160];
    let all: Vec<_> = (0..THEME_NAMES.len() as u8).map(|t| visuals(t, accent)).collect();
    for i in 0..all.len() {
        for j in i + 1..all.len() {
            assert_ne!(all[i].panel_fill, all[j].panel_fill, "{} vs {}", THEME_NAMES[i], THEME_NAMES[j]);
        }
    }
    assert!(!all[1].dark_mode && all[0].dark_mode);
    assert_eq!(all[0].hyperlink_color, eframe::egui::Color32::from_rgb(200, 40, 160));
}

mod collisions {
    use crate::collide::{Mover, World};
    use crate::map::{Map, Material, Object, Shape};
    use crate::mesh::{build_scene, ModelCache};
    use glam::{Quat, Vec3};

    fn world_with(statics: Vec<Object>, mover: &mut Object) -> (Vec<std::sync::Arc<crate::mesh::WorldMesh>>, u64) {
        let mut m = Map::default();
        for s in statics {
            m.add(s);
        }
        let id = m.add(mover.clone());
        mover.id = id;
        let scene = build_scene(&m, &mut ModelCache::default());
        (scene, id)
    }

    fn bx(size: Vec3, pos: Vec3) -> Object {
        Object::brush(Shape::Box, size, pos, [200; 3], Material::Concrete)
    }

    #[test]
    fn drops_onto_the_floor_flush() {
        let mut crate_ = bx(Vec3::splat(2.0), Vec3::new(0.0, 3.0, 0.0));
        let (scene, _) = world_with(vec![bx(Vec3::new(40.0, 1.0, 40.0), Vec3::new(0.0, -0.5, 0.0))], &mut crate_);
        let w = World::new(&scene, vec![Mover::new(&crate_, &mut ModelCache::default())]);
        let (d, hit) = w.resolve_translation(Vec3::new(0.0, -10.0, 0.0));
        let y = 3.0 + d.y;
        assert!(hit.is_some() && (y - 1.0).abs() < 0.05, "rests on the floor at y={y}");
        // resting flush, it can still slide sideways
        let mut on_floor = bx(Vec3::splat(2.0), Vec3::new(0.0, 1.0, 0.0));
        let (scene, _) = world_with(vec![bx(Vec3::new(40.0, 1.0, 40.0), Vec3::new(0.0, -0.5, 0.0))], &mut on_floor);
        let w = World::new(&scene, vec![Mover::new(&on_floor, &mut ModelCache::default())]);
        let (d, hit) = w.resolve_translation(Vec3::new(6.0, 0.0, -3.0));
        assert!(hit.is_none() && d == Vec3::new(6.0, 0.0, -3.0), "{d}");
    }

    #[test]
    fn stops_at_walls_and_slides_along_them() {
        let mut c = bx(Vec3::splat(2.0), Vec3::new(0.0, 1.0, 0.0));
        let wall = bx(Vec3::new(1.0, 6.0, 20.0), Vec3::new(5.0, 3.0, 0.0));
        let (scene, _) = world_with(vec![wall], &mut c);
        let w = World::new(&scene, vec![Mover::new(&c, &mut ModelCache::default())]);
        let (d, _) = w.resolve_translation(Vec3::new(10.0, 0.0, 3.0));
        assert!((d.x - 3.5).abs() < 0.05, "stops flush at the wall: {d}");
        assert!((d.z - 3.0).abs() < 1e-4, "still slides along it: {d}");
        // a thin wall isn't skipped by one big jump
        let mut c2 = bx(Vec3::splat(2.0), Vec3::new(0.0, 1.0, 0.0));
        let thin = bx(Vec3::new(0.2, 6.0, 20.0), Vec3::new(5.0, 3.0, 0.0));
        let (scene, _) = world_with(vec![thin], &mut c2);
        let w = World::new(&scene, vec![Mover::new(&c2, &mut ModelCache::default())]);
        let (d, _) = w.resolve_translation(Vec3::new(30.0, 0.0, 0.0));
        assert!(d.x < 4.0, "didn't tunnel through: {d}");
    }

    #[test]
    fn rotation_stops_at_contact() {
        // a plank pointing along X next to a wall at z = 3: turning 90° would swing it into the wall
        let mut plank = bx(Vec3::new(8.0, 0.5, 0.5), Vec3::new(0.0, 1.0, 0.0));
        let wall = bx(Vec3::new(20.0, 6.0, 1.0), Vec3::new(0.0, 3.0, 3.0));
        let (scene, _) = world_with(vec![wall], &mut plank);
        let w = World::new(&scene, vec![Mover::new(&plank, &mut ModelCache::default())]);
        let target = (plank.pos, Quat::from_rotation_y(90f32.to_radians()));
        let (s, hit) = w.resolve_fraction(&[target]);
        assert!(hit.is_some() && s > 0.2 && s < 0.9, "stopped part way: {s}");
        // the stopped pose really doesn't overlap, and a bit further does
        let q = Quat::IDENTITY.slerp(target.1, s);
        assert!(w.overlap(&[(plank.pos, q)]).is_none());
        assert!(w.overlap(&[(plank.pos, Quat::IDENTITY.slerp(target.1, (s + 0.08).min(1.0)))]).is_some());
    }
}

#[test]
fn plane_handles_move_in_one_plane() {
    use crate::gizmo::{self, GDrag, Xf};
    use crate::plugins::ViewInfo;
    use crate::view3d::Camera;
    use eframe::egui::{pos2, vec2, Rect};
    let cam = Camera::looking_at(Vec3::new(10.0, 12.0, 14.0), Vec3::ZERO);
    let view = ViewInfo::Persp { cam, rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)), fov: 60.0 };
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let c = Vec3::ZERO;
    let s = gizmo::handle_len(&view, c);
    // the XZ square (normal Y = handle 4) is visible from above and picks
    let q = gizmo::plane_quad(c, axes, 4, s);
    let mid = view.project((q[0] + q[2]) * 0.5).unwrap();
    assert_eq!(gizmo::hit(&view, gizmo::MOVE, c, axes, mid), Some(4));
    let g = GDrag::begin(&view, gizmo::MOVE, 4, c, axes, mid);
    match g.xf(&view, mid + vec2(60.0, 25.0), 1.0, true) {
        Xf::Move(d) => {
            assert!(d.y == 0.0 && (d.x != 0.0 || d.z != 0.0), "slides in XZ only: {d}");
            assert!(d.x.fract() == 0.0 && d.z.fract() == 0.0, "snapped: {d}");
        }
        x => panic!("{x:?}"),
    }
}

#[test]
fn prompts_and_teleports_export_to_roblox() {
    use crate::map::PromptSpec;
    let mut map = Map::default();
    let mut pr = PromptSpec { action_text: "Open \"door\"".into(), key: "F".into(), hold: 0.5, ..Default::default() };
    map.add(Object::new(Kind::Prompt { prompt: pr.clone() }, Vec3::new(1.0, 3.0, 2.0), [255; 3], Material::Neon));
    let target = map.add(Object::new(Kind::Target {}, Vec3::new(40.0, 1.0, -10.0), [255; 3], Material::Neon));
    let mut tp = Object::new(
        Kind::Teleport { size: Vec3::new(5.0, 0.4, 5.0), touch: true, dest: Some(target), cooldown: 2.0, exit_offset: Vec3::ZERO, prompt: PromptSpec::default() },
        Vec3::ZERO,
        [150, 90, 235],
        Material::Neon,
    );
    tp.name = "PadA".into();
    map.add(tp.clone());
    // a prompt teleport with a hostile key name: must not end up in the script
    pr.key = "E; game:Destroy() --".into();
    tp.name = "PadB".into();
    tp.kind = Kind::Teleport { size: Vec3::splat(2.0), touch: false, dest: Some(target), cooldown: 1.0, exit_offset: Vec3::new(0.0, 2.0, 0.0), prompt: pr };
    map.add(tp);
    let mut settings = Settings::default();
    settings.roblox_scale = 1.0;
    let nodes = export_roblox::build_nodes(&map, &mut ModelCache::default(), &settings);
    let xml = export_roblox::to_rbxmx(&nodes, "m");
    assert_eq!(xml.matches("class=\"ProximityPrompt\"").count(), 2);
    assert!(xml.contains("<token name=\"KeyboardKeyCode\">102</token>"), "F = 102");
    assert!(xml.contains("<token name=\"GamepadKeyCode\">1000</token>"));
    assert!(xml.contains("<float name=\"HoldDuration\">0.5</float>"));
    assert!(xml.contains("Open &quot;door&quot;"));
    assert_eq!(xml.matches("class=\"Script\"").count(), 2);
    assert!(xml.contains("<ProtectedString name=\"Source\"><![CDATA[-- Teleport made by Anvil"));
    assert!(xml.contains("CFrame.new(40, 1, -10"), "touch pad goes to the target");
    assert!(xml.contains("CFrame.new(40, 3, -10"), "exit offset is added");
    assert!(xml.contains("Touched:Connect") && xml.contains("Triggered:Connect"));
    assert!(!xml.contains("Destroy()"), "key names can't inject code");
    let lua = export_roblox::to_luau(&nodes, "m");
    assert!(lua.contains("pp.KeyboardKeyCode = Enum.KeyCode.F") && lua.contains("Enum.KeyCode.E\n"));
    assert!(!lua.contains("game:Destroy"));
    assert!(lua.contains("sc.Source = \"-- Teleport made by Anvil"));
    let dir = out_dir("roblox_entities");
    std::fs::write(dir.join("entities.lua"), &lua).unwrap();
    std::fs::write(dir.join("teleport_script.lua"), export_roblox::teleport_script("CFrame.new(1, 2, 3)", 2.0, true, "Spot")).unwrap();
    // round-trips through the map file
    let back: Map = serde_json::from_str(&serde_json::to_string(&map).unwrap()).unwrap();
    assert_eq!(back.objects, map.objects);
}

#[test]
fn live_sync_server_is_local_and_token_protected() {
    use crate::livesync::*;
    use std::io::{Read, Write};
    let token = new_token();
    let mut srv = LiveServer::start(0, token.clone()).unwrap();
    let port = srv.port;
    let get = |method: &str, path: &str, host: &str| -> (String, String) {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "{method} {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
        (head.lines().next().unwrap_or("").to_string(), body.to_string())
    };
    let host = format!("127.0.0.1:{port}");
    let mut map = Map::default();
    let wall = map.add(Object::brush(Shape::Box, Vec3::new(8.0, 4.0, 1.0), Vec3::new(1.0, 2.0, 3.0), [10, 20, 30], Material::Brick));
    let mut models = ModelCache::default();
    let settings = Settings::default();
    srv.update(&map, &mut models, &settings);

    let (st, body) = get("GET", &format!("/roblox/state?token={token}"), &host);
    assert!(st.contains("200"), "{st}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["objects"][0]["id"].as_u64(), Some(wall));
    let h1 = v["objects"][0]["hash"].as_str().unwrap().to_string();

    assert!(get("GET", "/roblox/state?token=nope", &host).0.contains("403"), "wrong token refused");
    assert!(get("GET", &format!("/roblox/state?token={token}"), "evil.example:80").0.contains("403"), "foreign Host refused (DNS rebinding)");
    assert!(get("POST", &format!("/roblox/state?token={token}"), &host).0.contains("405"));
    let (_, head_body) = get("GET", &format!("/roblox/state?token={token}"), &host);
    assert!(!head_body.contains("Access-Control"));

    let (_, body) = get("GET", &format!("/roblox/objects?ids={wall}&token={token}"), &host);
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    let part = &v["objects"][0]["nodes"][0];
    assert_eq!(part["t"], "Part");
    assert_eq!(part["cf"][0].as_f64(), Some(1.0 * settings.roblox_scale as f64));
    let (_, body) = get("GET", &format!("/blender/objects?ids={wall}&token={token}"), &host);
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["objects"][0]["pos"], serde_json::json!([1.0, -3.0, 2.0]), "Blender is Z-up");
    assert_eq!(v["objects"][0]["faces"].as_array().unwrap().len(), 12);

    // an edit changes the hash; a delete removes it
    std::thread::sleep(std::time::Duration::from_millis(220));
    map.get_mut(wall).unwrap().pos.x = 9.0;
    srv.update(&map, &mut models, &settings);
    let (_, body) = get("GET", &format!("/roblox/state?token={token}"), &host);
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_ne!(v["objects"][0]["hash"].as_str().unwrap(), h1);
    std::thread::sleep(std::time::Duration::from_millis(220));
    map.objects.clear();
    srv.update(&map, &mut models, &settings);
    let (_, body) = get("GET", &format!("/roblox/state?token={token}"), &host);
    assert!(body.contains("\"objects\":[]"), "{body}");

    let dir = out_dir("livesync");
    std::fs::write(dir.join("AnvilLiveSync.lua"), studio_plugin(port, &token)).unwrap();
    std::fs::write(dir.join("anvil_live_sync.py"), blender_addon(port, &token)).unwrap();
}

#[test]
fn blender_scene_export() {
    use crate::blender_export::*;
    let dir = out_dir("blender");
    let png = dir.join("bricks.png");
    image::RgbaImage::from_fn(16, 16, |x, y| image::Rgba([(x * 15) as u8, 80, (y * 15) as u8, 255])).save(&png).unwrap();
    let mut map = Map::default();
    map.name = "BlendTest".into();
    let tex = map.add_texture(TextureDef::new("bricks".into(), png.to_string_lossy().to_string()));
    let house = map.add_folder("House", None);
    let up = map.add_folder("Upstairs", Some(house));
    let mut wall = Object::brush(Shape::Box, Vec3::new(8.0, 4.0, 1.0), Vec3::new(2.0, 2.0, 0.0), [200, 100, 50], Material::Brick);
    wall.texture = Some(tex);
    wall.folder = Some(house);
    wall.name = "WallA".into();
    map.add(wall);
    let mut c = Object::brush(Shape::Cylinder, Vec3::new(2.0, 6.0, 2.0), Vec3::new(-4.0, 3.0, 2.0), [90, 90, 255], Material::Plastic);
    c.folder = Some(up);
    c.rot.y = 30.0;
    c.name = "Pillar".into();
    map.add(c);
    map.add(Object::new(Kind::Light { range: 20.0, brightness: 2.0 }, Vec3::new(0.0, 8.0, 0.0), [255, 220, 180], Material::Neon));
    map.add(Object::new(Kind::Spawn { size: Vec3::new(6.0, 0.2, 6.0) }, Vec3::ZERO, [0, 255, 0], Material::Plastic));
    let glb = scene_glb(&map, &mut ModelCache::default(), 0.28);
    assert_eq!(&glb[0..4], b"glTF");
    let jl = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + jl]).unwrap();
    let nodes = doc["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 4 + 2, "4 objects + 2 folders");
    assert_eq!(doc["images"].as_array().unwrap().len(), 1, "texture embedded once");
    assert!(doc["extensions"]["KHR_lights_punctual"]["lights"][0]["type"] == "point");
    let wall_node = nodes.iter().find(|n| n["name"] == "WallA").unwrap();
    assert!((wall_node["translation"][0].as_f64().unwrap() - 0.56).abs() < 1e-5, "meters: 2 studs * 0.28");
    let house_node = nodes.iter().find(|n| n["name"] == "House").unwrap();
    assert_eq!(house_node["children"].as_array().unwrap().len(), 2, "wall + Upstairs");
    let path = dir.join("scene.glb");
    std::fs::write(&path, &glb).unwrap();
    if let Some(b) = find_blender("") {
        let out = dir.join("scene.blend");
        let _ = std::fs::remove_file(&out);
        make_blend(&b, &path, &out).unwrap();
        assert!(out.is_file());
        println!("BLEND made with {}", b.display());
    } else {
        println!("BLEND skipped: no Blender");
    }
}

mod security_and_updates {
    use crate::secure::{hex, protect, sha256, unprotect};
    use crate::updater::*;
    use std::io::Write;

    #[test]
    fn sha256_known_answers() {
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let long = vec![b'a'; 1_000_000];
        assert_eq!(hex(&sha256(&long)), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    }

    #[test]
    fn api_key_is_encrypted_for_this_user() {
        let enc = protect("my-secret-roblox-key").expect("DPAPI works on Windows");
        assert!(!enc.contains("my-secret"));
        assert_eq!(unprotect(&enc).as_deref(), Some("my-secret-roblox-key"));
        let mut bad = crate::team::b64_decode(&enc).unwrap();
        let n = bad.len();
        bad[n - 5] ^= 0xff;
        assert!(unprotect(&crate::team::b64_encode(&bad)).is_none(), "tampered data is refused");
    }

    #[test]
    fn update_checks() {
        assert!(is_newer("v0.3.0", "0.2.0") && is_newer("1.0", "0.9.9") && !is_newer("0.2.0", "0.2.0") && !is_newer("0.1.9", "0.2.0"));
        assert!(allowed_url("https://github.com/a/b/releases/download/v1/Anvil.zip"));
        assert!(!allowed_url("http://github.com/x") && !allowed_url("https://evil.com/github.com/") && !allowed_url("https://github.com.evil.io/"));
        assert!(valid_repo("someone/Anvil") && !valid_repo("a/b/c") && !valid_repo("../x") && !valid_repo("a b/c"));
        let sha = "ab".repeat(32);
        let v = serde_json::json!({
            "tag_name": "v0.3.0", "html_url": "https://github.com/o/r/releases/tag/v0.3.0",
            "body": format!("Changes...\n\nSHA-256 Anvil-0.3.0.zip: {sha}\n"),
            "assets": [{"name": "Anvil-0.3.0.zip", "browser_download_url": "https://github.com/o/r/releases/download/v0.3.0/Anvil-0.3.0.zip"}]
        });
        let r = parse_release(&v).unwrap();
        assert_eq!((r.version.as_str(), r.sha256.as_deref()), ("0.3.0", Some(sha.as_str())));
        let mut evil = v.clone();
        evil["assets"][0]["browser_download_url"] = serde_json::json!("https://evil.example/Anvil.zip");
        assert!(parse_release(&evil).is_none(), "assets from outside GitHub are ignored");
    }

    fn zip_with(name: &str, data: &[u8]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn update_zip_must_match_its_hash() {
        let zip = zip_with("Anvil/anvil.exe", b"MZ fake program");
        let good = hex(&sha256(&zip));
        assert_eq!(verify_and_extract(&zip, &good).unwrap(), b"MZ fake program");
        assert!(verify_and_extract(&zip, &"00".repeat(32)).is_err(), "wrong hash refused");
        let not_exe = zip_with("Anvil/anvil.exe", b"#!/bin/sh");
        assert!(verify_and_extract(&not_exe, &hex(&sha256(&not_exe))).is_err());
    }

    #[test]
    fn packages_refuse_too_many_files() {
        let dir = super::out_dir("pak_bomb");
        let p = dir.join("bomb.anvilpak");
        {
            let f = std::fs::File::create(&p).unwrap();
            let mut z = zip::ZipWriter::new(f);
            for i in 0..crate::package::MAX_FILES + 1 {
                z.start_file(format!("f{i}"), zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
            }
            z.finish().unwrap();
        }
        let e = crate::package::open_package(&p).err().expect("refused");
        assert!(e.contains("limited"), "{e}");
    }

    #[test]
    fn new_plugins_wait_for_approval() {
        let mut host = crate::plugins::PluginHost::new();
        let file = "zz_untrusted_test.rhai";
        let path = host.dir.join(file);
        let src = "fn info() { #{ name: \"Untrusted test\", kind: \"command\", description: \"x\" } }\nfn run() { status(\"hi\"); }\n";
        std::fs::write(&path, src).unwrap();
        host.reload();
        assert!(host.plugins.iter().all(|p| p.file != file), "not loaded before approval");
        let pending = host.pending.iter().find(|p| p.file == file).cloned().expect("asks first");
        host.approve(&pending.key);
        host.reload();
        assert!(host.plugins.iter().any(|p| p.file == file), "loads once allowed");
        // changing the file asks again
        std::fs::write(&path, format!("{src}// edited\n")).unwrap();
        host.reload();
        assert!(host.plugins.iter().all(|p| p.file != file) && host.pending.iter().any(|p| p.file == file));
        let _ = std::fs::remove_file(&path);
        // the bundled ones are always trusted
        assert!(host.plugins.iter().any(|p| p.file == "transform_gizmo.rhai"));
    }
}

#[test]
fn mesh_booleans_have_the_right_volume() {
    use crate::mesh_csg::*;
    let vol = |polys: &[Vec<Vec3>]| -> f32 { polys.iter().map(|p| (1..p.len() - 1).map(|i| p[0].dot(p[i].cross(p[i + 1])) / 6.0).sum::<f32>()).sum() };
    let mut models = ModelCache::default();
    let a = Object::brush(Shape::Box, Vec3::splat(2.0), Vec3::ZERO, [0; 3], Material::Plastic);
    let b = Object::brush(Shape::Box, Vec3::splat(2.0), Vec3::new(1.0, 0.5, 0.0), [0; 3], Material::Plastic);
    let (pa, pb) = (object_polys(&a, &mut models), object_polys(&b, &mut models));
    assert!((vol(&pa) - 8.0).abs() < 1e-3);
    // overlap is 1 x 1.5 x 2 = 3
    let u = vol(&csg(pa.clone(), pb.clone(), Op::Union));
    let s = vol(&csg(pa.clone(), pb.clone(), Op::Subtract));
    let i = vol(&csg(pa.clone(), pb.clone(), Op::Intersect));
    assert!((u - 13.0).abs() < 1e-2, "union {u}");
    assert!((s - 5.0).abs() < 1e-2, "subtract {s}");
    assert!((i - 3.0).abs() < 1e-2, "intersect {i}");
    // a sphere bitten out of a wall with a door hole (several boxes inside)
    let mut wall = Object::brush(Shape::Box, Vec3::new(10.0, 6.0, 2.0), Vec3::ZERO, [0; 3], Material::Plastic);
    if let Kind::Brush { holes, .. } = &mut wall.kind {
        holes.push(Hole { min: Vec3::new(-1.0, -3.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) });
    }
    let ball = Object::brush(Shape::Sphere, Vec3::splat(3.0), Vec3::new(4.0, 2.0, 0.0), [0; 3], Material::Plastic);
    let pw = object_polys(&wall, &mut models);
    assert!((vol(&pw) - (120.0 - 16.0)).abs() < 0.05, "wall with door {}", vol(&pw));
    let bitten = csg(pw.clone(), object_polys(&ball, &mut models), Op::Subtract);
    let v = vol(&bitten);
    assert!(v < 104.0 - 1.0 && v > 104.0 - 14.2, "a chunk of the ball came out: {v}");
    let (verts, faces, c) = to_mesh(&bitten).unwrap();
    assert!(!verts.is_empty() && faces.iter().all(|f| f.len() >= 3));
    assert!(c.length() < 6.0);
}

#[test]
fn gltf_models_load_with_transforms_and_textures() {
    // our own scene exporter writes a textured, multi-node .glb: read it back
    let dir = out_dir("gltf_in");
    let png = dir.join("t.png");
    image::RgbaImage::from_fn(8, 8, |x, _| image::Rgba([x as u8 * 30, 10, 200, 255])).save(&png).unwrap();
    let mut map = Map::default();
    let tex = map.add_texture(TextureDef::new("t".into(), png.to_string_lossy().to_string()));
    let mut a = Object::brush(Shape::Box, Vec3::new(2.0, 2.0, 2.0), Vec3::new(10.0, 1.0, 0.0), [255; 3], Material::Plastic);
    a.texture = Some(tex);
    let mut b = Object::brush(Shape::Box, Vec3::new(4.0, 1.0, 1.0), Vec3::new(-3.0, 0.5, 2.0), [255, 0, 0], Material::Plastic);
    b.rot.y = 90.0;
    map.add(a);
    map.add(b);
    let glb = crate::blender_export::scene_glb(&map, &mut ModelCache::default(), 1.0);
    let path = dir.join("scene.glb");
    std::fs::write(&path, glb).unwrap();
    let m = crate::mesh::load_model(&path.to_string_lossy()).unwrap();
    assert_eq!(m.tris.len(), 24, "two boxes");
    let (mn, mx) = m.pos.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
    // b is turned 90°: its 4-long side now runs along Z
    assert!((mn.x - (-3.5)).abs() < 1e-3 && (mx.x - 11.0).abs() < 1e-3, "{mn} {mx}");
    assert!((mn.z - (-1.0)).abs() < 1e-3 && (mx.z - 4.0).abs() < 1e-3, "{mn} {mx}");
    assert!(m.materials.iter().any(|p| p.ends_with(".png") && std::path::Path::new(p).is_file()), "embedded texture saved: {:?}", m.materials);
    assert_eq!(m.uv.len(), m.pos.len());
    // a .gltf can't reach outside its folder
    let bad = dir.join("bad.gltf");
    std::fs::write(&bad, r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"../../secret.bin","byteLength":4}]}"#).unwrap();
    assert!(crate::mesh::load_model(&bad.to_string_lossy()).is_err());
}

mod plugin_web_api {
    use crate::plugin_web::*;

    /// The Sketchfab tests share one saved token, so they take turns.
    static SKETCHFAB: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A plugin host with the bundled Sketchfab plugin freshly installed
    /// (ignores whatever copy an earlier test run left in the folder).
    fn sketchfab_host() -> (crate::plugins::PluginHost, usize) {
        let mut host = crate::plugins::PluginHost::new();
        let _ = std::fs::remove_file(host.dir.join("sketchfab.rhai"));
        host.install_builtins();
        host.reload();
        let idx = host.plugins.iter().position(|p| p.file == "sketchfab.rhai").expect("bundled Sketchfab plugin loads");
        (host, idx)
    }

    #[test]
    fn hosts_are_fenced() {
        let hosts = vec!["api.sketchfab.com".to_string()];
        assert!(url_allowed("https://api.sketchfab.com/v3/search?q=x", &hosts));
        assert!(url_allowed("https://API.sketchfab.com:443/x", &hosts));
        assert!(!url_allowed("http://api.sketchfab.com/x", &hosts), "https only");
        assert!(!url_allowed("https://evil.com/api.sketchfab.com", &hosts));
        assert!(!url_allowed("https://api.sketchfab.com@evil.com/", &hosts), "no user@host tricks");
        assert!(!url_allowed("https://api.sketchfab.com.evil.com/", &hosts));
        assert_eq!(url_encode("a b&c/ä"), "a%20b%26c%2F%C3%A4");
        assert!(!safe_name("../../evil.exe").contains('/') && !safe_name(r"..\x").contains('\\') && !safe_name(".hidden").starts_with('.'));
    }

    #[test]
    fn files_stay_in_the_plugin_folder() {
        let root = plugin_dir("zz_test_plugin.rhai");
        std::fs::create_dir_all(&root).unwrap();
        let outside = super::out_dir("plugin_outside").join("x.zip");
        std::fs::write(&outside, b"PK").unwrap();
        assert!(unzip_in(&outside, &root).is_err(), "can't unzip outside its folder");
        assert!(find_files(&super::out_dir("plugin_outside"), "zip", &root).is_empty());
        // a real zip inside works
        let z = root.join("model.zip");
        {
            use std::io::Write;
            let f = std::fs::File::create(&z).unwrap();
            let mut w = zip::ZipWriter::new(f);
            w.start_file("sub/scene.gltf", zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b"{}").unwrap();
            w.finish().unwrap();
        }
        let dir = unzip_in(&z, &root).unwrap();
        let found = find_files(std::path::Path::new(&dir), "gltf", &root);
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("scene.gltf"));
    }

    /// A download that stops halfway must fail, not leave half a model
    /// that looks finished (a 48 MB Sketchfab chair arrived as 16 MB).
    #[test]
    fn cut_off_downloads_fail() {
        let dir = crate::tests::out_dir("cut_off");
        let p = dir.join("chair.glb");
        let _ = std::fs::remove_file(&p);
        let data = vec![7u8; 3_000_000];
        // the server said 3 MB but only 1 MB came
        let r = save_body(&data[..1_000_000], 3_000_000, &p, &|_| {});
        assert!(r.as_ref().is_err_and(|e| e.contains("cut off")), "{r:?}");
        assert!(!p.exists(), "no half file left behind");
        // the connection breaks partway
        struct Breaks(usize);
        impl std::io::Read for Breaks {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                if self.0 == 0 {
                    return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out"));
                }
                self.0 -= 1;
                b[0] = 1;
                Ok(1)
            }
        }
        assert!(save_body(Breaks(500), 0, &p, &|_| {}).is_err());
        assert!(!p.exists());
        let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        // a whole download, also when replacing an older copy
        std::fs::write(&p, b"old").unwrap();
        let last = std::cell::Cell::new(0);
        save_body(&data[..], 3_000_000, &p, &|g| last.set(g)).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), data);
        assert_eq!(last.get(), 3_000_000, "progress reaches the end");
        // size unknown (or compressed): whatever arrives is kept
        save_body(&data[..10], 0, &p, &|_| {}).unwrap();
        assert_eq!(std::fs::read(&p).unwrap().len(), 10);
    }

    #[test]
    fn panel_plugin_loads_and_draws() {
        let _turn = SKETCHFAB.lock().unwrap_or_else(|e| e.into_inner());
        let (mut host, idx) = sketchfab_host();
        assert_eq!(host.plugins[idx].kind, crate::plugins::PluginKind::Panel);
        assert!(host.plugins[idx].hosts.contains(&"api.sketchfab.com".to_string()));
        let (w, _) = host.panel(idx, &crate::map::Map::default(), &crate::mesh::ModelCache::default(), 1.0);
        assert!(w.iter().any(|x| matches!(x, Widget::Row(items) if items.iter().any(|i| matches!(i, Widget::Button { id, .. } if id == "search")))), "{w:?}");
        let out = host.panel_event(idx, &crate::map::Map::default(), &crate::mesh::ModelCache::default(), 1.0, "q", "barrel");
        assert!(out.status.is_none(), "{:?} {:?}", out.status, host.log);
    }

    #[test]
    fn sketchfab_token_saves_and_forgets() {
        let _turn = SKETCHFAB.lock().unwrap_or_else(|e| e.into_inner());
        let (mut host, idx) = sketchfab_host();
        let (map, models) = (crate::map::Map::default(), crate::mesh::ModelCache::default());
        let ev = |host: &mut crate::plugins::PluginHost, id: &str, v: &str| host.panel_event(idx, &map, &models, 1.0, id, v);
        let out = ev(&mut host, "token_in", "  test-token-123  ");
        assert!(out.status.is_none(), "{:?}", out.status);
        let out = ev(&mut host, "save_token", "");
        assert!(out.status.is_none(), "saving the token failed: {:?}", out.status);
        assert_eq!(secret_get("sketchfab.rhai", "token"), "test-token-123", "saved, trimmed and encrypted");
        let (w, _) = host.panel(idx, &map, &models, 1.0);
        assert!(w.iter().any(|x| matches!(x, Widget::Row(items) if items.iter().any(|i| matches!(i, Widget::Button { id, .. } if id == "forget_token")))));
        let out = ev(&mut host, "forget_token", "");
        assert!(out.status.is_none(), "{:?}", out.status);
        assert_eq!(secret_get("sketchfab.rhai", "token"), "");
    }

    /// The whole Sketchfab plugin, the way clicking through it runs: every
    /// line of the script executes (web replies are canned in test builds).
    #[test]
    fn sketchfab_end_to_end() {
        let _turn = SKETCHFAB.lock().unwrap_or_else(|e| e.into_inner());
        use crate::map::{Map, Material, Object, Shape};
        use glam::Vec3;
        use std::io::Write;
        let (mut host, idx) = sketchfab_host();
        let (map, models) = (Map::default(), crate::mesh::ModelCache::default());
        let mut statuses: Vec<String> = Vec::new();
        let mut ev = |host: &mut crate::plugins::PluginHost, id: &str, v: &str| {
            let out = host.panel_event(idx, &map, &models, 1.0, id, v);
            if let Some(s) = out.status {
                statuses.push(format!("{id}: {s}"));
            }
        };
        let log_start = host.log.len();

        // 1. token
        ev(&mut host, "token_in", "  tok-abc  ");
        ev(&mut host, "save_token", "");
        assert_eq!(secret_get("sketchfab.rhai", "token"), "tok-abc");

        // 2. search, with one complete result and one with almost nothing in it
        let long = format!("Old Barrel: rusty / dented (game-ready) {}", "x".repeat(90));
        mock(
            "https://api.sketchfab.com/v3/search?type=models&downloadable=true&count=24&q=old%20barrel",
            serde_json::json!({ "results": [
                { "uid": "aaa111", "name": long, "user": { "displayName": "Someone" }, "license": { "label": "CC Attribution" },
                  "viewerUrl": "https://sketchfab.com/3d-models/x-aaa111",
                  "thumbnails": { "images": [ { "url": "https://media.sketchfab.com/t_small.jpeg", "width": 100, "height": 100 },
                                              { "url": "https://media.sketchfab.com/t.jpeg", "width": 256, "height": 144 } ] } },
                { "uid": "bbb222", "name": "Crate" }
            ]})
            .to_string()
            .as_bytes(),
        );
        ev(&mut host, "q", "old barrel");
        ev(&mut host, "search", "");
        let (w, _) = host.panel(idx, &map, &models, 1.0);
        let rows: Vec<&Vec<Widget>> = w.iter().filter_map(|x| if let Widget::Row(i) = x { Some(i) } else { None }).collect();
        let has = |id: &str| rows.iter().any(|r| r.iter().any(|i| matches!(i, Widget::Button { id: b, .. } if b == id)));
        assert!(has("dl:aaa111") && has("dl:bbb222"), "{w:?}");
        assert!(rows.iter().any(|r| r.iter().any(|i| matches!(i, Widget::Image { url, .. } if url == "https://media.sketchfab.com/t.jpeg"))), "picks the >=200px thumbnail");

        // 3. downloads: a .glb, and a zipped .gltf with a separate .bin
        let mut cube = Map::default();
        cube.add(Object::brush(Shape::Box, Vec3::splat(2.0), Vec3::ZERO, [200; 3], Material::Wood));
        let glb = crate::blender_export::scene_glb(&cube, &mut crate::mesh::ModelCache::default(), 1.0);
        let tri: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        let gltf = serde_json::json!({
            "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
            "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] }],
            "bufferViews": [{ "buffer": 0, "byteLength": 36 }], "buffers": [{ "uri": "scene.bin", "byteLength": 36 }]
        });
        let mut zip = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut zip);
            z.start_file("source/scene.gltf", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(gltf.to_string().as_bytes()).unwrap();
            z.start_file("source/scene.bin", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&tri).unwrap();
            z.finish().unwrap();
        }
        let s3 = "https://sketchfab-prod-media.s3.amazonaws.com/archives";
        mock("https://api.sketchfab.com/v3/models/aaa111/download", serde_json::json!({ "glb": { "url": format!("{s3}/aaa111/model.glb"), "size": glb.len() } }).to_string().as_bytes());
        mock(&format!("{s3}/aaa111/model.glb"), &glb);
        mock("https://api.sketchfab.com/v3/models/bbb222/download", serde_json::json!({ "gltf": { "url": format!("{s3}/bbb222/model.zip"), "size": 1 } }).to_string().as_bytes());
        mock(&format!("{s3}/bbb222/model.zip"), zip.get_ref());
        ev(&mut host, "dl:aaa111", "");
        ev(&mut host, "dl:bbb222", "");
        assert!(mock_headers("https://api.sketchfab.com/v3/models/aaa111/download").contains(&("Authorization".to_string(), "Token tok-abc".to_string())), "sends the token");

        // 4. the panel finishes the jobs and imports both into the library
        let mut imports = Vec::new();
        let t = std::time::Instant::now();
        while imports.len() < 2 && t.elapsed() < std::time::Duration::from_secs(10) {
            let (_, out) = host.panel(idx, &map, &models, 1.0);
            imports.extend(out.imports);
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert_eq!(imports.len(), 2, "both models imported; log {:?}", &host.log[log_start..]);
        let root = plugin_dir("sketchfab.rhai");
        for (path, name) in &imports {
            assert!(inside(std::path::Path::new(path), &root), "{path}");
            crate::mesh::load_model(path).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        assert!(imports.iter().any(|(p, n)| p.ends_with(".glb") && n.starts_with("Old Barrel")));
        assert!(imports.iter().any(|(p, n)| p.ends_with("scene.gltf") && n == "Crate"));

        ev(&mut host, "forget_token", "");

        // 5. nothing went wrong anywhere along the way
        let errors: Vec<&String> = host.log[log_start..].iter().filter(|l| !l.starts_with("Loaded ")).collect();
        assert!(statuses.is_empty() && errors.is_empty(), "statuses {statuses:?}\nlog {errors:?}");
    }

    /// An OAuth token ("Bearer") works too: the "Token" try is refused, the
    /// plugin retries with "Bearer" and the download goes through.
    #[test]
    fn sketchfab_bearer_token_fallback() {
        let _turn = SKETCHFAB.lock().unwrap_or_else(|e| e.into_inner());
        use crate::map::{Map, Material, Object, Shape};
        let (mut host, idx) = sketchfab_host();
        let (map, models) = (Map::default(), crate::mesh::ModelCache::default());
        host.panel_event(idx, &map, &models, 1.0, "token_in", "oauth-xyz");
        host.panel_event(idx, &map, &models, 1.0, "save_token", "");
        let mut cube = Map::default();
        cube.add(Object::brush(Shape::Box, glam::Vec3::ONE, glam::Vec3::ZERO, [200; 3], Material::Wood));
        let glb = crate::blender_export::scene_glb(&cube, &mut crate::mesh::ModelCache::default(), 1.0);
        let file = "https://sketchfab-prod-media.s3.amazonaws.com/archives/ddd444/m.glb";
        mock_auth("https://api.sketchfab.com/v3/models/ddd444/download", "Bearer oauth-xyz", serde_json::json!({ "glb": { "url": file } }).to_string().as_bytes());
        mock(file, &glb);
        let out = host.panel_event(idx, &map, &models, 1.0, "dl:ddd444", "");
        assert!(out.status.is_none(), "{:?}", out.status);
        let mut imports = Vec::new();
        let t = std::time::Instant::now();
        while imports.is_empty() && t.elapsed() < std::time::Duration::from_secs(10) {
            imports.extend(host.panel(idx, &map, &models, 1.0).1.imports);
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert_eq!(imports.len(), 1, "log {:?}", host.log);
        crate::mesh::load_model(&imports[0].0).unwrap();
        host.panel_event(idx, &map, &models, 1.0, "forget_token", "");
    }

    /// Your case: the plugins folder still has a released (broken) copy. It's
    /// replaced with the fixed one on start, and loads without asking.
    #[test]
    fn broken_released_copy_is_replaced() {
        let _turn = SKETCHFAB.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(old) = std::process::Command::new("git").args(["show", "v0.2.1:plugins/sketchfab.rhai"]).output() else { return };
        if !old.status.success() {
            return;
        }
        let mut host = crate::plugins::PluginHost::new();
        let path = host.dir.join("sketchfab.rhai");
        std::fs::write(&path, &old.stdout).unwrap();
        host.install_builtins();
        host.reload();
        let now = std::fs::read(&path).unwrap();
        let bundled = crate::plugins::BUILTIN.iter().find(|(n, _)| *n == "sketchfab.rhai").unwrap().1;
        assert_eq!(now, bundled.as_bytes(), "the old copy was replaced");
        assert!(host.plugins.iter().any(|p| p.file == "sketchfab.rhai"), "and it loads");
        assert!(host.pending.iter().all(|p| p.file != "sketchfab.rhai"), "without an approval prompt");
    }

    /// Every bundled plugin from every released version (git tags) is either
    /// the current one or on the upgrade list, so nobody is left with an old
    /// broken copy. Skips when git or the tags aren't available.
    #[test]
    fn released_plugins_all_upgrade() {
        let Ok(out) = std::process::Command::new("git").args(["tag", "-l", "v*"]).output() else { return };
        let tags: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let mut checked = 0;
        for tag in &tags {
            for (name, src) in crate::plugins::BUILTIN {
                let Ok(o) = std::process::Command::new("git").args(["show", &format!("{tag}:plugins/{name}")]).output() else { continue };
                if !o.status.success() {
                    continue;
                }
                let h = crate::plugins::fnv(&o.stdout);
                let current = o.stdout == src.as_bytes();
                let listed = crate::plugins::OLD_BUILTINS.iter().any(|(n, x)| *n == name && *x == h);
                assert!(current || listed, "{tag} shipped a different {name} (fnv {h:#018x}); add it to OLD_BUILTINS");
                checked += 1;
            }
        }
        println!("checked {checked} released plugin files from {} tag(s)", tags.len());
    }

    #[test]
    #[ignore] // talks to sketchfab.com
    fn sketchfab_search_live() {
        let (mut host, idx) = sketchfab_host();
        let (map, models) = (crate::map::Map::default(), crate::mesh::ModelCache::default());
        host.panel_event(idx, &map, &models, 1.0, "q", "barrel");
        host.panel_event(idx, &map, &models, 1.0, "search", "");
        let (w, _) = host.panel(idx, &map, &models, 1.0);
        let rows = w.iter().filter(|x| matches!(x, Widget::Row(items) if items.iter().any(|i| matches!(i, Widget::Button { id, .. } if id.starts_with("dl:"))))).count();
        let imgs = w.iter().filter(|x| matches!(x, Widget::Row(items) if items.iter().any(|i| matches!(i, Widget::Image { url, .. } if url.starts_with("https://media.sketchfab.com"))))).count();
        println!("LIVE results {rows}, with thumbnails {imgs}; log {:?}", host.log.iter().rev().take(3).collect::<Vec<_>>());
        assert!(rows > 0);
    }

    /// Sketchfab offers both a .glb and a zipped .gltf of each model; the
    /// plugin downloads whichever is smaller, and remembers which kind of
    /// token works so later downloads need one API call.
    #[test]
    fn sketchfab_takes_the_smaller_download() {
        let _turn = SKETCHFAB.lock().unwrap_or_else(|e| e.into_inner());
        use crate::map::{Map, Material, Object, Shape};
        use std::io::Write;
        let (mut host, idx) = sketchfab_host();
        let (map, models) = (Map::default(), crate::mesh::ModelCache::default());
        host.panel_event(idx, &map, &models, 1.0, "token_in", "tok-small");
        host.panel_event(idx, &map, &models, 1.0, "save_token", "");
        // the zip is the small one here
        let tri: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        let gltf = serde_json::json!({
            "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
            "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] }],
            "bufferViews": [{ "buffer": 0, "byteLength": 36 }], "buffers": [{ "uri": "scene.bin", "byteLength": 36 }]
        });
        let mut zip = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut zip);
            z.start_file("scene.gltf", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(gltf.to_string().as_bytes()).unwrap();
            z.start_file("scene.bin", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&tri).unwrap();
            z.finish().unwrap();
        }
        let mut cube = Map::default();
        cube.add(Object::brush(Shape::Box, glam::Vec3::ONE, glam::Vec3::ZERO, [200; 3], Material::Wood));
        let glb = crate::blender_export::scene_glb(&cube, &mut crate::mesh::ModelCache::default(), 1.0);
        let s3 = "https://sketchfab-prod-media.s3.amazonaws.com/archives";
        mock(
            "https://api.sketchfab.com/v3/models/sss1/download",
            serde_json::json!({ "glb": { "url": format!("{s3}/sss1/m.glb"), "size": 50_000_000 }, "gltf": { "url": format!("{s3}/sss1/m.zip"), "size": 2_000 } }).to_string().as_bytes(),
        );
        mock(&format!("{s3}/sss1/m.glb"), &glb);
        mock(&format!("{s3}/sss1/m.zip"), zip.get_ref());
        host.panel_event(idx, &map, &models, 1.0, "dl:sss1", "");
        let mut imports = Vec::new();
        let t = std::time::Instant::now();
        while imports.is_empty() && t.elapsed() < std::time::Duration::from_secs(10) {
            imports.extend(host.panel(idx, &map, &models, 1.0).1.imports);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(imports.len(), 1, "log {:?}", host.log);
        assert!(imports[0].0.ends_with("scene.gltf"), "took the 2 KB zip, not the 50 MB glb: {}", imports[0].0);
        host.panel_event(idx, &map, &models, 1.0, "forget_token", "");
    }

    /// A cancelled download stops and leaves no file (complete or partial).
    #[test]
    fn cancelled_downloads_leave_nothing() {
        let d = super::out_dir("cancel_dl");
        let p = d.join("big.glb");
        let _ = std::fs::remove_file(&p);
        let data = vec![7u8; 2_000_000];
        let r = save_body_ctl(&data[..], 2_000_000, &p, &|got| got < 600_000);
        assert_eq!(r.unwrap_err(), "cancelled");
        assert!(!p.exists());
        assert!(std::fs::read_dir(&d).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")), "no partial file left");
        // and one that isn't stopped completes
        save_body_ctl(&data[..], 2_000_000, &p, &|_| true).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 2_000_000);
    }

    /// glTF models from Sketchfab often use the specular/glossiness material
    /// kind, or plain colors without pictures: both must show, not white.
    #[test]
    fn gltf_spec_gloss_and_color_materials() {
        let d = super::out_dir("specgloss");
        let png = {
            let mut c = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 100, 50, 255])).write_to(&mut c, image::ImageFormat::Png).unwrap();
            c.into_inner()
        };
        std::fs::write(d.join("leaf.png"), &png).unwrap();
        let tri: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        std::fs::write(d.join("m.bin"), &tri).unwrap();
        let gltf = serde_json::json!({
            "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
            "extensionsUsed": ["KHR_materials_pbrSpecularGlossiness"],
            "images": [{ "uri": "leaf.png" }], "textures": [{ "source": 0 }],
            "materials": [
                { "name": "leaves", "alphaMode": "MASK", "extensions": { "KHR_materials_pbrSpecularGlossiness": { "diffuseTexture": { "index": 0 } } } },
                { "name": "red paint", "extensions": { "KHR_materials_pbrSpecularGlossiness": { "diffuseFactor": [1.0, 0.0, 0.0, 1.0] } } },
                { "name": "blue metal", "pbrMetallicRoughness": { "baseColorFactor": [0.0, 0.0, 0.214, 1.0] } },
                { "name": "tinted", "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 }, "baseColorFactor": [0.5, 0.5, 0.5, 1.0] } }
            ],
            "meshes": [{ "primitives": [
                { "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "material": 0 },
                { "attributes": { "POSITION": 0 }, "material": 1 },
                { "attributes": { "POSITION": 0 }, "material": 2 },
                { "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "material": 3 }
            ] }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" }
            ],
            "bufferViews": [{ "buffer": 0, "byteLength": 36 }, { "buffer": 0, "byteOffset": 36, "byteLength": 24 }],
            "buffers": [{ "uri": "m.bin", "byteLength": 64 }]
        });
        let path = d.join("m.gltf");
        std::fs::write(&path, gltf.to_string()).unwrap();
        let m = crate::mesh::load_model(&path.to_string_lossy()).unwrap();
        assert!(m.materials[0].ends_with("leaf.png"), "spec/gloss diffuse texture used: {:?}", m.materials);
        assert_eq!(m.material_alpha[0], 1, "its alpha mode kept");
        let px = |p: &str| image::open(p).unwrap().to_rgba8().get_pixel(0, 0).0;
        assert_eq!(px(&m.materials[1]), [255, 0, 0, 255], "a color-only material shows its color");
        let blue = px(&m.materials[2]);
        assert!(blue[0] == 0 && blue[1] == 0 && (blue[2] as i32 - 128).abs() <= 1, "linear 0.214 is about sRGB 128: {blue:?}");
        let t = px(&m.materials[3]);
        assert!((t[0] as i32 - 188 * 200 / 255).abs() <= 2, "texture tinted by its color: {t:?}");
        assert_eq!(m.uv.len(), m.pos.len(), "parts without UVs still get their color");
    }

    #[test]
    fn transient_download_errors_are_retried() {
        // (the retry rule only; the retries themselves are timing-based)
        for e in ["download stopped: connection reset", "https://x: status code 503", "timed out reading", "status code 429"] {
            assert!(transient(e), "{e}");
        }
        for e in ["status code 404", "status code 401", "Not allowed: http://x", "download is over 1 GB", "cancelled"] {
            assert!(!transient(e), "{e}");
        }
    }

    /// The Free PBR materials plugin, clicked through for both sites with
    /// canned replies: search, download, unpack, and the material lands in
    /// the texture library with its color, normal and roughness pictures.
    #[test]
    fn pbr_materials_end_to_end() {
        use crate::map::Map;
        use std::io::Write;
        let mut host = crate::plugins::PluginHost::new();
        let _ = std::fs::remove_file(host.dir.join("pbr_materials.rhai"));
        host.install_builtins();
        host.reload();
        let idx = host.plugins.iter().position(|p| p.file == "pbr_materials.rhai").expect("bundled PBR plugin loads");
        let (map, models) = (Map::default(), crate::mesh::ModelCache::default());
        let log_start = host.log.len();
        let jpg = |c: u8| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbImage::from_pixel(8, 8, image::Rgb([c, c, c])).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
            out.into_inner()
        };
        let ev = |host: &mut crate::plugins::PluginHost, id: &str, v: &str| host.panel_event(idx, &map, &models, 1.0, id, v);
        let wait = |host: &mut crate::plugins::PluginHost| {
            let t = std::time::Instant::now();
            loop {
                let (_, out) = host.panel(idx, &map, &models, 1.0);
                if !out.textures.is_empty() || t.elapsed() > std::time::Duration::from_secs(10) {
                    return out.textures;
                }
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
        };
        let root = plugin_dir("pbr_materials.rhai");

        // Poly Haven: search gives slugs, each map is its own picture
        mock("https://api.polyhaven.com/search?t=textures&limit=24&q=red%20brick", br#"{"query":"red brick","results":[{"slug":"red_brick_03","score":0.6},{"slug":"brick_4","score":0.5}]}"#);
        let dl = "https://dl.polyhaven.org/file/ph-assets/Textures/jpg/1k/red_brick_03";
        let files = serde_json::json!({
            "Diffuse": { "1k": { "jpg": { "url": format!("{dl}/red_brick_03_diff_1k.jpg") } } },
            "nor_gl": { "1k": { "jpg": { "url": format!("{dl}/red_brick_03_nor_gl_1k.jpg") } } },
            "Rough": { "1k": { "jpg": { "url": format!("{dl}/red_brick_03_rough_1k.jpg") } } },
            "arm": { "1k": { "jpg": { "url": format!("{dl}/red_brick_03_arm_1k.jpg") } } }
        });
        mock("https://api.polyhaven.com/files/red_brick_03", files.to_string().as_bytes());
        for (n, c) in [("diff", 180u8), ("nor_gl", 128), ("rough", 200)] {
            mock(&format!("{dl}/red_brick_03_{n}_1k.jpg"), &jpg(c));
        }
        ev(&mut host, "q", "red brick");
        let out = ev(&mut host, "search", "");
        assert!(out.status.is_none(), "{:?}", out.status);
        let (w, _) = host.panel(idx, &map, &models, 1.0);
        let rows: Vec<&Vec<Widget>> = w.iter().filter_map(|x| if let Widget::Row(i) = x { Some(i) } else { None }).collect();
        assert!(rows.iter().any(|r| r.iter().any(|i| matches!(i, Widget::Button { id, .. } if id == "dl:red_brick_03"))), "{w:?}");
        assert!(rows.iter().any(|r| r.iter().any(|i| matches!(i, Widget::Label { text, .. } if text == "Red Brick 03"))));
        assert!(rows.iter().any(|r| r.iter().any(|i| matches!(i, Widget::Label { text, .. } if text.contains("Powered by Poly Haven")))), "the credit Poly Haven asks for");
        ev(&mut host, "dl:red_brick_03", "");
        let got = wait(&mut host);
        assert_eq!(got.len(), 1, "log {:?}", &host.log[log_start..]);
        let t = &got[0];
        assert_eq!(t.name, "Red Brick 03");
        for p in [&t.color, &t.normal, &t.roughness] {
            assert!(inside(std::path::Path::new(p), &root) && std::path::Path::new(p).is_file(), "{p}");
        }
        assert!(t.color.contains("color") && t.normal.contains("normal") && t.roughness.contains("roughness"));
        assert!(t.metalness.is_empty(), "no metal map for brick");

        // ambientCG: one zip per material at the chosen size
        let zip_url = "https://ambientcg.com/get?file=Metal049A_1K-JPG.zip";
        let found = serde_json::json!({ "foundAssets": [
            { "assetId": "Metal049A", "displayName": "Metal 049 A",
              "previewImage": { "256-PNG": "https://acg-media.struffelproductions.com/file/ambientCG-Web/media/thumbnail/256-PNG/Metal049A.png" },
              "downloadFolders": { "default": { "downloadFiletypeCategories": { "zip": { "downloads": [
                  { "attribute": "2K-JPG", "downloadLink": "https://ambientcg.com/get?file=Metal049A_2K-JPG.zip" },
                  { "attribute": "1K-JPG", "downloadLink": zip_url } ] } } } } },
            { "assetId": "NoDownloads", "displayName": "Nothing to get" }
        ]});
        mock("https://ambientcg.com/api/v2/full_json?type=Material&limit=24&include=downloadData,previewData&q=red%20brick", found.to_string().as_bytes());
        let mut zip = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut zip);
            for (n, c) in [
                ("Metal049A_1K-JPG_Color.jpg", 150u8),
                ("Metal049A_1K-JPG_NormalGL.jpg", 128),
                ("Metal049A_1K-JPG_NormalDX.jpg", 120),
                ("Metal049A_1K-JPG_Roughness.jpg", 90),
                ("Metal049A_1K-JPG_Metalness.jpg", 250),
            ] {
                z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(&jpg(c)).unwrap();
            }
            z.start_file("Metal049A.png", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"preview").unwrap();
            z.finish().unwrap();
        }
        mock(zip_url, zip.get_ref());
        ev(&mut host, "src:ambientcg", "");
        let (w, _) = host.panel(idx, &map, &models, 1.0);
        let rows: Vec<&Vec<Widget>> = w.iter().filter_map(|x| if let Widget::Row(i) = x { Some(i) } else { None }).collect();
        assert!(rows.iter().any(|r| r.iter().any(|i| matches!(i, Widget::Button { id, .. } if id == "dl:Metal049A"))), "{w:?}");
        assert!(!rows.iter().any(|r| r.iter().any(|i| matches!(i, Widget::Button { id, .. } if id == "dl:NoDownloads"))), "skips assets without a download");
        ev(&mut host, "dl:Metal049A", "");
        let got = wait(&mut host);
        assert_eq!(got.len(), 1, "log {:?}", &host.log[log_start..]);
        let t = &got[0];
        assert_eq!(t.name, "Metal 049 A");
        assert!(t.color.ends_with("_Color.jpg") && t.normal.ends_with("_NormalGL.jpg") && t.roughness.ends_with("_Roughness.jpg") && t.metalness.ends_with("_Metalness.jpg"), "{t:?}");
        assert!(inside(std::path::Path::new(&t.color), &root));

        // nothing went wrong along the way
        let errors: Vec<&String> = host.log[log_start..].iter().filter(|l| !l.starts_with("Loaded ")).collect();
        assert!(errors.is_empty(), "log {errors:?}");
    }

    /// The real sites (run by hand: `cargo test pbr_materials_live -- --ignored`):
    /// searches both, downloads the first hit of each and checks the pictures load.
    #[test]
    #[ignore]
    fn pbr_materials_live() {
        let mut host = crate::plugins::PluginHost::new();
        let _ = std::fs::remove_file(host.dir.join("pbr_materials.rhai"));
        host.install_builtins();
        host.reload();
        let idx = host.plugins.iter().position(|p| p.file == "pbr_materials.rhai").unwrap();
        let (map, models) = (crate::map::Map::default(), crate::mesh::ModelCache::default());
        host.panel_event(idx, &map, &models, 1.0, "q", "brick");
        for src in ["src:polyhaven", "src:ambientcg"] {
            host.panel_event(idx, &map, &models, 1.0, src, "");
            let (w, _) = host.panel(idx, &map, &models, 1.0);
            let first = w
                .iter()
                .find_map(|x| if let Widget::Row(i) = x { i.iter().find_map(|i| if let Widget::Button { id, .. } = i { id.starts_with("dl:").then(|| id.clone()) } else { None }) } else { None })
                .unwrap_or_else(|| panic!("{src}: no results; log {:?}", host.log));
            host.panel_event(idx, &map, &models, 1.0, &first, "");
            let t = std::time::Instant::now();
            let got = loop {
                let (_, out) = host.panel(idx, &map, &models, 1.0);
                if !out.textures.is_empty() {
                    break out.textures;
                }
                assert!(t.elapsed() < std::time::Duration::from_secs(120), "{src}: timed out; log {:?}", host.log);
                std::thread::sleep(std::time::Duration::from_millis(100));
            };
            let m = &got[0];
            eprintln!("{src}: {m:?}");
            for p in [&m.color, &m.normal, &m.roughness] {
                assert!(!p.is_empty(), "{src}: {m:?}");
                image::open(p).unwrap_or_else(|e| panic!("{p}: {e}"));
            }
        }
    }

    /// import_texture only takes pictures from the plugin's own folder.
    #[test]
    fn import_texture_is_fenced() {
        let mut host = crate::plugins::PluginHost::new();
        let src = "fn info() { #{ name: \"Tex test\", kind: \"command\" } }\nfn run() { if import_texture(\"x\", \"C:/Windows/win.ini\", \"\", \"\", \"\") { status(\"took it\"); } }\n";
        let file = "tex_fence_test.rhai";
        std::fs::write(host.dir.join(file), src).unwrap();
        host.approve(&crate::plugins::trust_key(file, src.as_bytes()));
        host.reload();
        let idx = host.plugins.iter().position(|p| p.file == file).expect("test plugin loads");
        let out = host.run_command(idx, &crate::map::Map::default(), &crate::mesh::ModelCache::default(), &[], 1.0, Default::default());
        let _ = std::fs::remove_file(host.dir.join(file));
        assert!(out.textures.is_empty() && out.status.is_none(), "{:?}", out.status);
        assert!(host.log.iter().any(|l| l.contains("import_texture")), "{:?}", host.log);
    }
}

#[test]
fn doors_cut_through_mesh_walls() {
    use crate::mesh_csg::*;
    use crate::mesh_openings::*;
    let vol = |polys: &[Vec<Vec3>]| -> f32 { polys.iter().map(|p| (1..p.len() - 1).map(|i| p[0].dot(p[i].cross(p[i + 1])) / 6.0).sum::<f32>()).sum() };
    let mut models = ModelCache::default();
    // a mesh wall 10 long, 8 high, 1 thick, turned 30 degrees, standing on y = 0
    let (v, f) = polymesh::box_poly(Vec3::new(10.0, 8.0, 1.0));
    let mut wall = Object::new(Kind::Mesh { verts: v, faces: f }, Vec3::new(3.0, 4.0, -2.0), [200; 3], Material::Concrete);
    wall.rot.y = 30.0;
    let wm = crate::mesh::world_mesh(&wall, &[], &mut models);
    let s = Settings::default();
    // aim at the wall's face from in front of it
    let n = wall.rotation() * Vec3::Z;
    let target = wall.pos + n * 0.5 + wall.rotation() * Vec3::new(1.0, -1.0, 0.0);
    let o = target + n * 20.0;
    let cut = plan_mesh_cut(&wm, o, -n, false, &s, 0.0).unwrap();
    assert!((cut.size.z - 1.4).abs() < 0.05, "measured the wall's thickness: {}", cut.size.z);
    assert!((cut.center.y - (s.door_height.min(8.1) / 2.0 - 0.05)).abs() < 0.1, "door stands on the floor: {}", cut.center.y);
    let along = cut.rot * Vec3::X;
    assert!(along.dot(wall.rotation() * Vec3::X).abs() > 0.999, "lined up with the wall");
    let before = vol(&object_polys(&wall, &mut models));
    let after = vol(&csg(object_polys(&wall, &mut models), cutter_polys(cut.center, cut.size, cut.rot), Op::Subtract));
    let door = s.door_width * (s.door_height.min(8.0)) * 1.0;
    assert!((before - after - door).abs() < 0.1, "removed exactly a door's worth: {} vs {door}", before - after);
    // windows get glass and sit at the sill
    let w = plan_mesh_cut(&wm, o, -n, true, &s, 0.0).unwrap();
    assert!(w.glass.is_some() == s.window_glass);
    assert!((w.center.y - w.size.y / 2.0 - s.window_sill).abs() < 0.05);
}

#[test]
fn pbr_maps_reach_the_material_variant() {
    let mut map = Map::default();
    let mut t = TextureDef::new("metal".into(), "C:/x/metal.png".into());
    t.roughness_map = "C:/x/metal_rough.png".into();
    t.roblox_image_id = "111".into();
    t.roblox_roughness_id = "222".into();
    t.roblox_metalness_id = "333".into();
    t.metalness_map = "C:/x/metal_metal.png".into();
    let tid = map.add_texture(t);
    let mut o = Object::brush(Shape::Box, Vec3::ONE, Vec3::ZERO, [255; 3], Material::Metal);
    o.texture = Some(tid);
    map.add(o);
    let nodes = export_roblox::build_nodes(&map, &mut ModelCache::default(), &Settings::default());
    let xml = export_roblox::to_rbxmx(&nodes, "m");
    assert!(xml.contains("<Content name=\"RoughnessMap\"><url>rbxassetid://222</url></Content>"));
    assert!(xml.contains("<Content name=\"MetalnessMap\"><url>rbxassetid://333</url></Content>"));
    let lua = export_roblox::to_luau(&nodes, "m");
    assert!(lua.contains("mv.RoughnessMap = \"rbxassetid://222\"") && lua.contains("mv.MetalnessMap = \"rbxassetid://333\""));
}

#[test]
#[ignore] // talks to GitHub: checks the real published release
fn updater_reads_the_real_release() {
    use crate::updater::*;
    // same version as this build: nothing to offer, but it must parse cleanly
    assert_eq!(check(DEFAULT_REPO), Ok(None));
    let body = std::process::Command::new("gh").args(["api", &format!("repos/{DEFAULT_REPO}/releases/latest")]).output().unwrap().stdout;
    let rel = parse_release(&serde_json::from_slice(&body).unwrap()).expect("release parses");
    let sha = rel.sha256.clone().expect("SHA-256 found in the notes");
    println!("LIVE {} {} sha {}", rel.version, rel.zip_url, sha);
    if let Ok(p) = std::env::var("ANVIL_RELEASE_ZIP") {
        let zip = std::fs::read(p).unwrap();
        let exe = verify_and_extract(&zip, &sha).expect("the published zip passes the updater's checks");
        println!("LIVE exe {} bytes", exe.len());
    }
}

mod stair_maker {
    use crate::map::{Kind, Map, Material, Object, Shape};
    use crate::mesh::{build_scene, ModelCache};
    use crate::stairs::*;
    use glam::Vec3;

    fn spec() -> StairSpec {
        StairSpec { width: 4.0, step_height: 1.0, rise: 12.0, rail: RAIL_LEFT | RAIL_RIGHT, rail_height: 3.0, stringers: true, color: [200; 3], material: Material::Concrete, trim_color: [90, 70, 50] }
    }

    fn bounds(objs: &[Object], pick: impl Fn(&Object) -> bool) -> (Vec3, Vec3) {
        let mut m = Map::default();
        for o in objs.iter().filter(|o| pick(o)) {
            m.add(o.clone());
        }
        let s = build_scene(&m, &mut ModelCache::default());
        s.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), w| (a.min(w.min), b.max(w.max)))
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-3
    }

    #[test]
    fn stairs_fill_the_space_between_the_clicks() {
        let s = spec();
        // floor at y=0, landing 6 up and 8 further along +Z
        let lay = stair_layout(Vec3::ZERO, Vec3::new(0.0, 6.0, 8.0), &s).unwrap();
        assert_eq!(lay.n, 6);
        let objs = build_stairs(&lay, &s, &[], &[], &mut ModelCache::default());
        let steps = |o: &Object| o.name.starts_with("Step");
        assert_eq!(objs.iter().filter(|o| steps(o)).count(), 6);
        let (mn, mx) = bounds(&objs, steps);
        assert!(close(mn, Vec3::new(-2.0, 0.0, 0.0)) && close(mx, Vec3::new(2.0, 6.0, 8.0)), "{mn} {mx}");
        assert_eq!(objs.iter().filter(|o| o.name.starts_with("Trim")).count(), 2);
        assert_eq!(objs.iter().filter(|o| o.name.starts_with("Handrail")).count(), 2);
        assert!(objs.iter().filter(|o| o.name.starts_with("Post")).count() >= 4);
        // clicking the top first gives the same stairs
        let lay2 = stair_layout(Vec3::new(0.0, 6.0, 8.0), Vec3::ZERO, &s).unwrap();
        assert!(close(lay2.bottom, lay.bottom) && (lay2.yaw - lay.yaw).abs() < 1e-5);
    }

    #[test]
    fn stairs_turn_to_face_the_second_click() {
        let s = spec();
        let lay = stair_layout(Vec3::new(10.0, 2.0, 5.0), Vec3::new(18.0, 6.0, 5.0), &s).unwrap();
        let objs = build_stairs(&lay, &s, &[], &[], &mut ModelCache::default());
        let (mn, mx) = bounds(&objs, |o| o.name.starts_with("Step"));
        assert!(close(mn, Vec3::new(10.0, 2.0, 3.0)) && close(mx, Vec3::new(18.0, 6.0, 7.0)), "{mn} {mx}");
        // the rail climbs toward +X
        let rail = objs.iter().find(|o| o.name == "Handrail left").unwrap();
        let along = rail.rotation() * Vec3::Z;
        assert!(along.x > 0.8 && along.y > 0.3 && along.z.abs() < 1e-4, "{along}");
        // walking up toward +X, your left hand is on the -Z side
        let right = objs.iter().find(|o| o.name == "Handrail right").unwrap();
        assert!(rail.pos.z < 5.0 && right.pos.z > 5.0, "{} {}", rail.pos, right.pos);
        // posts stand on the steps
        for p in objs.iter().filter(|o| o.name.starts_with("Post")) {
            let Kind::Brush { size, .. } = &p.kind else { panic!() };
            let foot = p.pos.y - size.y * 0.5;
            let rel = foot - 2.0;
            assert!(rel > 0.9 && rel <= 4.0 + 1e-3 && (rel - rel.round()).abs() < 1e-3, "post foot {foot}");
        }
    }

    #[test]
    fn flat_clicks_use_the_default_height_and_rails_are_optional() {
        let mut s = spec();
        s.rail = 0;
        s.stringers = false;
        let lay = stair_layout(Vec3::ZERO, Vec3::new(-12.0, 0.0, 0.0), &s).unwrap();
        assert!((lay.height - 12.0).abs() < 1e-4 && lay.n == 12);
        let objs = build_stairs(&lay, &s, &[], &[], &mut ModelCache::default());
        assert_eq!(objs.len(), 12);
        assert!(stair_layout(Vec3::ZERO, Vec3::new(0.1, 3.0, 0.0), &s).is_none(), "no run, no stairs");
    }

    #[test]
    fn prefabs_are_stretched_to_each_step() {
        let s = spec();
        let lay = stair_layout(Vec3::ZERO, Vec3::new(0.0, 3.0, 6.0), &s).unwrap();
        // a two-part step: a slab with a nosing strip
        let mut slab = Object::brush(Shape::Box, Vec3::new(2.0, 0.5, 2.0), Vec3::new(100.0, 0.25, 0.0), [1; 3], Material::Wood);
        slab.name = "slab".into();
        let nose = Object::brush(Shape::Cylinder, Vec3::new(2.0, 0.2, 0.2), Vec3::new(100.0, 0.4, -1.0), [2; 3], Material::Metal);
        let objs = build_stairs(&lay, &s, &[slab, nose], &[], &mut ModelCache::default());
        let steps: Vec<&Object> = objs.iter().filter(|o| o.name.starts_with("Step")).collect();
        assert_eq!(steps.len(), 6);
        let (mn, mx) = bounds(&objs, |o| o.name.starts_with("Step 2 "));
        assert!(close(mn, Vec3::new(-2.0, 1.0, 2.0)) && close(mx, Vec3::new(2.0, 2.0, 4.0)), "{mn} {mx}");
        assert!(steps.iter().any(|o| matches!(o.kind, Kind::Brush { shape: Shape::Cylinder, .. })));
    }
}

#[test]
fn title_font_and_logo_load() {
    use eframe::egui;
    let ctx = egui::Context::default();
    let brand = crate::branding::Brand::new(&ctx);
    assert!(brand.logo.is_some(), "logo decodes");
    let icon = crate::branding::window_icon().unwrap();
    assert_eq!((icon.width, icon.height), (256, 256));
    let have_font = std::path::Path::new(r"C:\Windows\Fonts\OCRAEXT.TTF").exists();
    assert_eq!(brand.title_font, have_font);
    let mut width = 0.0;
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            width = ui.label(brand.title(17.0, true)).rect.width();
        });
    });
    assert!(width > 20.0, "title laid out ({width})");
    println!("OCR A Extended found: {have_font}, title width {width}");
}

mod uv_editing {
    use crate::map::{Material, Object, Shape, TexParams, TextureDef};
    use crate::mesh::{box_uv, ModelCache};
    use crate::uv_editor::*;
    use glam::{Vec2, Vec3};

    fn setup() -> (Object, TextureDef, TexParams) {
        let mut o = Object::brush(Shape::Box, Vec3::new(8.0, 4.0, 1.0), Vec3::new(3.0, 2.0, 0.0), [255; 3], Material::Plastic);
        o.rot = Vec3::new(0.0, 25.0, 0.0);
        let mut t = TextureDef::new("t".into(), String::new());
        t.scale = Vec2::new(4.0, 4.0);
        t.offset = Vec2::new(0.3, -0.2);
        (o, t, TexParams { scale: Vec2::new(1.5, 0.75), offset: Vec2::new(0.4, 1.1), rotation: 20.0, tint: [255; 3] })
    }

    fn bbox(uvs: &[[Vec2; 3]]) -> (Vec2, Vec2) {
        uvs.iter().flatten().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(a, b), v| (a.min(*v), b.max(*v)))
    }

    fn near(a: Vec2, b: Vec2) -> bool {
        (a - b).abs().max_element() < 1e-3
    }

    #[test]
    fn fit_to_face_covers_it_exactly_once() {
        let (o, t, p) = setup();
        let mut m = ModelCache::default();
        let fp = fit_params(&o, Some(4), &t, &p, &mut m).unwrap();
        let (a, b) = bbox(&target_uvs(&o, Some(4), &t, &fp, &mut m));
        assert!(near(a, Vec2::ZERO) && near(b, Vec2::ONE), "{a} {b}");
        // whole object: fits the biggest face (the 8x4 front/back)
        let big = largest_face(&o, &mut m).unwrap();
        assert!(big == 4 || big == 5, "{big}");
    }

    #[test]
    fn move_scale_rotate_do_what_the_handles_show() {
        let (o, t, p) = setup();
        let mut m = ModelCache::default();
        let before = target_uvs(&o, Some(4), &t, &p, &mut m);
        let (a0, b0) = bbox(&before);
        let c0 = (a0 + b0) * 0.5;

        // move: every UV shifts by the drag
        let d = Vec2::new(0.25, -0.5);
        let after = target_uvs(&o, Some(4), &t, &moved(&t, &p, d), &mut m);
        for (x, y) in before.iter().flatten().zip(after.iter().flatten()) {
            assert!(near(*x + d, *y), "{x} {y}");
        }

        // scale around the center: center stays, size grows
        let after = target_uvs(&o, Some(4), &t, &scaled(&t, &p, c0, Vec2::splat(2.0)), &mut m);
        for (x, y) in before.iter().flatten().zip(after.iter().flatten()) {
            assert!(near(c0 + (*x - c0) * 2.0, *y), "{x} {y}");
        }

        // rotate around the center: each UV turns around it
        let rp = rotated(&t, &p, c0, 30.0);
        assert!((rp.rotation - 50.0).abs() < 1e-4);
        let after = target_uvs(&o, Some(4), &t, &rp, &mut m);
        for (x, y) in before.iter().flatten().zip(after.iter().flatten()) {
            assert!(near(c0 + rot2(*x - c0, 30.0), *y), "{x} {y}");
        }
    }

    #[test]
    fn snapping_steps() {
        let (_, t, mut p) = setup();
        p.rotation = 22.0;
        p.scale = Vec2::new(1.3, 0.05);
        assert_eq!(snapped(&t, p, 'r').rotation, 15.0);
        let s = snapped(&t, p, 's').scale;
        assert!((s.x - 1.25).abs() < 1e-5 && (s.y - 0.05).abs() < 1e-6, "tiny scales are left alone: {s}");
        let o = snapped(&t, p, 'm').offset;
        let step = tile(&t, &p) / 8.0;
        assert!(((o.x / step.x) - (o.x / step.x).round()).abs() < 1e-4);
    }

    #[test]
    fn viewport_drag_keeps_the_texture_under_the_mouse() {
        let (_, t, p) = setup();
        // a wall facing +Z; grab a point and drag it along the wall
        let tri = [Vec3::new(-4.0, -2.0, 0.5), Vec3::new(4.0, -2.0, 0.5), Vec3::new(4.0, 2.0, 0.5)];
        let (_, u, v) = box_uv(tri, Vec2::ONE, Vec2::ZERO);
        let grab = Vec3::new(1.0, 0.5, 0.5);
        let dl = Vec3::new(1.75, -0.6, 0.0);
        let uv_at = |q: Vec3, p: &TexParams| {
            let (uv, _, _) = box_uv([q, q + Vec3::X, q + Vec3::Y], t.scale * p.scale, t.offset + p.offset);
            rot2(uv[0], p.rotation)
        };
        let mut np = p;
        np.offset = p.offset - Vec2::new(dl.dot(u), -dl.dot(v));
        assert!(near(uv_at(grab, &p), uv_at(grab + dl, &np)));
    }
}

/// Renders a building (walls, crown + baseboard trim, floor, ceiling) from
/// outside a corner and from inside, into test_out/building/.
#[test]
fn building_renders_clean() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    let mut s = crate::settings::Settings::default();
    s.layout_ceiling = true;
    s.trim_crown = true;
    s.trim_baseboard = true;
    let pts = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 14.0), Vec3::new(0.0, 0.0, 14.0)];
    let mut map = Map::default();
    let f = map.add_folder("Building 1", None);
    for mut o in crate::building::house_objects(&pts, &s, 0.0, None, None) {
        o.folder = Some(f);
        map.add(o);
    }
    let wall1 = map.objects.iter().find(|o| o.name == "Wall1").unwrap().id;
    for (at, n, c) in [(Vec3::new(10.0, 7.0, -0.5), Vec3::NEG_Z, [140, 90, 50]), (Vec3::new(10.0, 3.0, 0.5), Vec3::Z, [230, 230, 220])] {
        for o in crate::trim::trim_plan(&map, wall1, at, n, 0.8, 0.3, 1.0, c).unwrap() {
            map.add(o);
        }
    }
    let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
    let dir = out_dir("building");
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(800.0, 450.0));
    for (name, eye, at) in [
        ("outside_top", Vec3::new(26.0, 18.0, -7.0), Vec3::new(20.0, 12.0, 0.0)),
        ("outside_low", Vec3::new(25.0, -2.0, -6.0), Vec3::new(20.0, 0.0, 0.0)),
        ("inside", Vec3::new(3.0, 6.0, 11.0), Vec3::new(19.0, 8.0, 1.0)),
    ] {
        let cam = Camera::looking_at(eye, at);
        let opts = RenderOpts { fov: 70.0, grid: 1.0, plane_y: 0.0, show_grid: false, outlines: false, bg: [58, 66, 80], scale: 1.0, filter: true, lighting: Default::default() };
        let mut r = Renderer::default();
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
        let (w, h, px) = r.pixels();
        write_png(&dir.join(format!("{name}.png")), w, h, px);
    }
    // the floor and ceiling cover the walls' full footprint, flush with their outer faces
    let bounds = |name: &str| {
        let o = map.objects.iter().find(|o| o.name == name).unwrap();
        let m = crate::mesh::world_mesh(o, &[], &mut ModelCache::default());
        m.pos.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)))
    };
    let (wmn, wmx) = map.objects.iter().filter(|o| o.name.starts_with("Wall")).fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), o| {
        let m = crate::mesh::world_mesh(o, &[], &mut ModelCache::default());
        m.pos.iter().fold((a, b), |(a, b), p| (a.min(*p), b.max(*p)))
    });
    for slab in ["Floor", "Ceiling"] {
        let (mn, mx) = bounds(slab);
        assert!((mn.x - wmn.x).abs() < 1e-3 && (mn.z - wmn.z).abs() < 1e-3 && (mx.x - wmx.x).abs() < 1e-3 && (mx.z - wmx.z).abs() < 1e-3, "{slab} {mn} {mx} vs walls {wmn} {wmx}");
    }
}

#[test]
fn trim_wraps_buildings_and_strips_walls() {
    let s = crate::settings::Settings::default();
    // an L-shaped building with a slanted corner
    let pts = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 10.0), Vec3::new(14.0, 0.0, 16.0), Vec3::new(0.0, 0.0, 16.0)];
    let mut map = Map::default();
    let f = map.add_folder("Building 1", None);
    for mut o in crate::building::house_objects(&pts, &s, 0.0, None, None) {
        o.folder = Some(f);
        map.add(o);
    }
    let (outline, t, base, h) = crate::trim::building_outline(&map, Some(f)).expect("outline from the walls");
    assert_eq!(outline.len(), 5);
    for (a, b) in outline.iter().zip(pts.iter()) {
        assert!((*a - *b).length() < 1e-3, "{a} vs {b}");
    }
    assert!((t - s.wall_thickness).abs() < 1e-4 && base.abs() < 1e-4 && (h - s.wall_height).abs() < 1e-4);
    let wall1 = map.objects.iter().find(|o| o.name == "Wall1").unwrap().id;
    // outside face of Wall1 (the z = 0 side, facing -Z), clicked at y = 5.3
    let out = crate::trim::trim_plan(&map, wall1, Vec3::new(10.0, 5.3, -0.5), Vec3::new(0.0, 0.0, -1.0), 0.8, 0.25, 1.0, [200; 3]).unwrap();
    assert!(out.len() >= 5, "wraps all the way around: {}", out.len());
    assert!(out.iter().all(|o| o.folder == Some(f) && o.name.contains("Outside")));
    let bb = |objs: &[Object]| {
        objs.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), o| {
            let m = crate::mesh::world_mesh(o, &[], &mut ModelCache::default());
            m.pos.iter().fold((a, b), |(a, b), p| (a.min(*p), b.max(*p)))
        })
    };
    let (mn, mx) = bb(&out);
    assert!((mn.x + 0.75).abs() < 1e-3 && (mn.z + 0.75).abs() < 1e-3 && (mx.x - 20.75).abs() < 1e-3 && (mx.z - 16.75).abs() < 1e-3, "sits on the outside faces: {mn} {mx}");
    assert!((mn.y - 5.0).abs() < 1e-4 && (mx.y - 5.8).abs() < 1e-4, "height snapped: {mn} {mx}");
    // inside face: a band inside the walls
    let ins = crate::trim::trim_plan(&map, wall1, Vec3::new(10.0, 0.2, 0.5), Vec3::new(0.0, 0.0, 1.0), 0.8, 0.25, 1.0, [200; 3]).unwrap();
    let (mn, mx) = bb(&ins);
    assert!(ins.iter().all(|o| o.name.contains("Inside")));
    assert!((mn.x - 0.5).abs() < 1e-3 && (mn.z - 0.5).abs() < 1e-3 && (mx.x - 19.5).abs() < 1e-3, "on the inside faces: {mn} {mx}");
    assert!(mn.y.abs() < 1e-4, "clicked low = baseboard on the floor: {mn}");
    // the top of a wall is refused
    assert!(crate::trim::trim_plan(&map, wall1, Vec3::new(10.0, 12.0, 0.0), Vec3::Y, 0.8, 0.25, 1.0, [200; 3]).is_err());
    // a lone rotated wall: a strip on the clicked face, its whole length
    let mut w = Object::brush(Shape::Box, Vec3::new(10.0, 8.0, 1.0), Vec3::new(50.0, 4.0, 0.0), [200; 3], Material::Concrete);
    w.rot.y = 30.0;
    let wid = map.add(w.clone());
    let n = w.rotation() * Vec3::Z;
    let hit = w.to_world(Vec3::new(2.0, 1.0, 0.5));
    let strip = crate::trim::trim_plan(&map, wid, hit, n, 0.8, 0.25, 1.0, [200; 3]).unwrap();
    assert_eq!(strip.len(), 1);
    let Kind::Brush { size, .. } = strip[0].kind else { panic!() };
    assert!((size - Vec3::new(10.0, 0.8, 0.25)).length() < 1e-4, "{size}");
    let local = w.to_local(strip[0].pos);
    assert!((local.z - 0.625).abs() < 1e-4 && local.x.abs() < 1e-4, "on the face: {local}");
}

#[test]
fn building_lines_stay_straight() {
    use crate::previews::straighten;
    let o = Vec3::new(2.0, 0.0, 3.0);
    // almost along X: flat along X, length on the grid
    assert_eq!(straighten(o, Vec3::new(9.7, 0.0, 3.6), 1.0), Vec3::new(12.0 - 2.0, 0.0, 3.0));
    // almost diagonal: an exact 45° line, same grid steps on both axes
    let p = straighten(o, Vec3::new(6.2, 0.0, 6.9), 1.0);
    assert!(((p.x - o.x) - (p.z - o.z)).abs() < 1e-5 && (p.x - o.x - 4.0).abs() < 1e-5, "{p}");
    // backwards along -Z
    assert_eq!(straighten(o, Vec3::new(2.4, 0.0, -5.2), 1.0), Vec3::new(2.0, 0.0, -5.0));
    // no grid: keeps the length
    let p = straighten(Vec3::ZERO, Vec3::new(3.3, 0.0, 0.2), 0.0);
    assert!((p - Vec3::new(3.3, 0.0, 0.0)).length() < 1e-5, "{p}");
}

/// Timing for a busy map: `cargo test --release bench_busy_map -- --ignored --nocapture`
/// (ANVIL_BENCH_MODEL = a real model file to scatter instead of spheres).
#[test]
#[ignore]
fn bench_busy_map() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    let mut map = Map::default();
    let s = crate::settings::Settings::default();
    // 6 buildings
    for b in 0..6 {
        let ox = (b % 3) as f32 * 40.0;
        let oz = (b / 3) as f32 * 40.0;
        let pts = [Vec3::new(ox, 0.0, oz), Vec3::new(ox + 24.0, 0.0, oz), Vec3::new(ox + 24.0, 0.0, oz + 18.0), Vec3::new(ox, 0.0, oz + 18.0)];
        for o in crate::building::house_objects(&pts, &s, 0.0, None, None) {
            map.add(o);
        }
    }
    map.add(Object::brush(Shape::Box, Vec3::new(400.0, 1.0, 400.0), Vec3::new(40.0, -1.5, 20.0), [90, 110, 70], Material::Grass));
    let model = std::env::var("ANVIL_BENCH_MODEL").ok();
    for i in 0..150 {
        let p = Vec3::new((i % 15) as f32 * 8.0 - 10.0, 0.0, (i / 15) as f32 * 8.0 - 12.0);
        let o = match &model {
            Some(m) => Object::new(Kind::Prop { model: m.clone(), scale: Vec3::splat(2.0), roblox_mesh_id: String::new() }, p, [200; 3], Material::Plastic),
            None => {
                let mut o = Object::brush(Shape::Sphere, Vec3::splat(2.0), p + Vec3::Y, [180, 120, 90], Material::Plastic);
                if let Kind::Brush { steps, .. } = &mut o.kind {
                    *steps = 64;
                }
                o
            }
        };
        map.add(o);
    }
    let mut models = ModelCache::default();
    let t = std::time::Instant::now();
    let mut sc = crate::mesh::SceneCache::default();
    let scene = sc.build(&map, &mut models);
    let tris: usize = scene.iter().map(|w| w.mesh.tris.len()).sum();
    println!("BENCH scene: {} objects, {} triangles, built in {:?}", scene.len(), tris, t.elapsed());
    let t = std::time::Instant::now();
    let _ = sc.build(&map, &mut models);
    println!("BENCH scene rebuild (nothing changed): {:?}", t.elapsed());
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(1280.0, 720.0));
    let mut tc = crate::texture::TexCache::default();
    for (name, eye, at, lit) in [
        ("overview", Vec3::new(-30.0, 30.0, -40.0), Vec3::new(40.0, 0.0, 30.0), false),
        ("street", Vec3::new(-14.0, 5.0, -16.0), Vec3::new(60.0, 3.0, 50.0), false),
        ("street lit", Vec3::new(-14.0, 5.0, -16.0), Vec3::new(60.0, 3.0, 50.0), true),
    ] {
        let cam = Camera::looking_at(eye, at);
        let mut opts = RenderOpts { fov: 70.0, grid: 1.0, plane_y: 0.0, show_grid: true, outlines: true, bg: [58, 66, 80], scale: 1.0, filter: true, lighting: Default::default() };
        opts.lighting.on = lit;
        let mut r = Renderer::default();
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
        let n = 5;
        let t = std::time::Instant::now();
        for _ in 0..n {
            r.invalidate();
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
        }
        println!("BENCH {name}: {:?} per frame", t.elapsed() / n);
        let (w, h, px) = r.pixels();
        write_png(&out_dir("bench").join(format!("{}.png", name.replace(' ', "_"))), w, h, px);
    }
}

/// Far away, detailed models are drawn from a simplified version: it must
/// look (almost) the same as the full one, and be much lighter.
#[test]
fn far_detail_lods_look_the_same() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    // a bumpy 80x80 sheet: 12,800 triangles
    let n = 80usize;
    let mut verts = Vec::new();
    let mut faces = Vec::new();
    for z in 0..=n {
        for x in 0..=n {
            let (fx, fz) = (x as f32 / n as f32 * 10.0 - 5.0, z as f32 / n as f32 * 10.0 - 5.0);
            verts.push(Vec3::new(fx, (fx * 1.3).sin() * (fz * 0.9).cos() * 1.5, fz));
        }
    }
    for z in 0..n {
        for x in 0..n {
            let i = (z * (n + 1) + x) as u32;
            faces.push(vec![i, i + (n as u32 + 1), i + n as u32 + 2, i + 1]);
        }
    }
    let mut map = Map::default();
    map.add(Object::new(Kind::Mesh { verts, faces }, Vec3::new(0.0, 2.0, 0.0), [200, 160, 120], Material::Plastic));
    let mut mc = ModelCache::default();
    let full = crate::mesh::world_mesh(&map.objects[0], &[], &mut mc);
    assert!(full.mesh.tris.len() >= 12_800);
    assert!(!full.lods.is_empty(), "a detailed model gets simpler versions");
    assert!(full.lods.last().unwrap().tris.len() * 10 < full.mesh.tris.len(), "the coarsest is much lighter: {}", full.lods.last().unwrap().tris.len());
    let with_lod = vec![std::sync::Arc::new(full)];
    let mut plain = crate::mesh::world_mesh(&map.objects[0], &[], &mut mc);
    plain.lods = std::sync::Arc::new(Vec::new());
    let without = vec![std::sync::Arc::new(plain)];
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(640.0, 360.0));
    for dist in [30.0f32, 90.0, 250.0] {
        let cam = Camera::looking_at(Vec3::new(0.0, dist * 0.5, dist), Vec3::new(0.0, 2.0, 0.0));
        let opts = RenderOpts { fov: 70.0, grid: 1.0, plane_y: 0.0, show_grid: false, outlines: false, bg: [0, 0, 0], scale: 1.0, filter: true, lighting: Default::default() };
        let shot = |scene: &[std::sync::Arc<crate::mesh::WorldMesh>]| {
            let mut r = Renderer::default();
            r.render(&ctx, rect, &cam, &opts, scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
            r.pixels().2.chunks_exact(4).map(|p| p[0] > 0 || p[1] > 0 || p[2] > 0).collect::<Vec<bool>>()
        };
        let (a, b) = (shot(&with_lod), shot(&without));
        let covered = b.iter().filter(|x| **x).count();
        let diff = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        assert!(covered > 20, "visible at {dist}");
        println!("LOD at {dist}: {diff} of {covered} pixels differ");
        assert!(diff * 100 <= covered * 6 + 800, "at distance {dist}: {diff} of {covered} pixels differ");
    }
}

/// Profiles a real map: ANVIL_MAP=path cargo test --release bench_real_map -- --ignored --nocapture
#[test]
#[ignore]
fn bench_real_map() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    let Ok(path) = std::env::var("ANVIL_MAP") else { return };
    let mut map = Map::load(std::path::Path::new(&path)).unwrap();
    println!("REAL refit {} old floor/ceiling piece(s)", crate::trim::refit_old_slabs(&mut map));
    let mut models = ModelCache::default();
    let t = std::time::Instant::now();
    let mut sc = crate::mesh::SceneCache::default();
    let scene = sc.build(&map, &mut models);
    let tris: usize = scene.iter().map(|w| w.mesh.tris.len()).sum();
    println!("REAL scene: {} objects, {} triangles, {} textures, built in {:?}", scene.len(), tris, map.textures.len(), t.elapsed());
    let mut kinds: HashMap<&str, (usize, usize)> = HashMap::new();
    for (o, w) in map.objects.iter().filter(|o| !o.hidden).zip(scene.iter()) {
        let e = kinds.entry(o.type_label()).or_default();
        e.0 += 1;
        e.1 += w.mesh.tris.len();
    }
    println!("REAL kinds: {kinds:?}");
    let mut heavy: Vec<(usize, String, usize)> = map.objects.iter().filter(|o| !o.hidden).zip(scene.iter()).map(|(o, w)| (w.mesh.tris.len(), o.name.clone(), w.lods.len())).collect();
    heavy.sort_by(|a, b| b.0.cmp(&a.0));
    println!("REAL heaviest: {:?}", &heavy[..heavy.len().min(8)]);
    let (mn, mx) = scene.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), w| (a.min(w.min), b.max(w.max)));
    println!("REAL bounds {mn} {mx}");
    let c = (mn + mx) * 0.5;
    let ext = (mx - mn) * 0.5;
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(1310.0, 890.0));
    let mut tc = crate::texture::TexCache::default();
    let st = crate::settings::Settings::default();
    let sun = crate::lighting::sun_dir(st.sun_azimuth, st.sun_elevation);
    for q in [0u8, 1, 2] {
        for (name, eye, at) in [
            ("corner", Vec3::new(mn.x - 4.0, mn.y + 6.0, mn.z - 4.0), c),
            ("ground", Vec3::new(c.x, mn.y + 3.0, mn.z - 2.0), Vec3::new(c.x, mn.y + 2.0, mx.z)),
            ("overview", c + Vec3::new(-ext.x, ext.y.max(20.0) + 20.0, -ext.z) * 1.2, c),
            ("user", Vec3::new(36.0, 4.0, -45.0), Vec3::new(20.0, 3.0, 60.0)),
            ("user2", Vec3::new(33.0, 9.0, 40.0), Vec3::new(-60.0, 3.0, -60.0)),
            ("user3", Vec3::new(18.0, 2.5, 31.5), Vec3::new(-100.0, 4.0, 40.0)),
        ] {
            let cam = Camera::looking_at(eye, at);
            let opts = RenderOpts {
                fov: 70.0,
                grid: 1.0,
                plane_y: 0.0,
                show_grid: true,
                outlines: true,
                bg: [58, 66, 80],
                scale: 1.0,
                filter: true,
                lighting: crate::lighting::preset(q, sun, true, st.fog_distance, true),
            };
            let mut r = Renderer::default();
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
            let n = 4;
            let t = std::time::Instant::now();
            for _ in 0..n {
                r.invalidate();
                r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
            }
            println!("REAL light {q} {name}: {:?} per frame", t.elapsed() / n);
            let (w, h, px) = r.pixels();
            write_png(&out_dir("real").join(format!("{name}_q{q}.png")), w, h, px);
        }
    }
}

/// Profiles a whole-map model file the way the editor uses it: read, import,
/// build the scene, draw the 3D view, pick, drag one object.
/// ANVIL_FBX=path cargo test --release bench_import_map_model -- --ignored --nocapture
#[test]
#[ignore]
fn bench_import_map_model() {
    use crate::view3d::{pick_ray, Camera, RenderOpts, Renderer};
    let Ok(path) = std::env::var("ANVIL_FBX") else { return };
    let t = std::time::Instant::now();
    let (s, _) = crate::scene_import::scene(&path).unwrap();
    let parts_with_mesh = s.parts.iter().filter(|p| p.mesh.is_some()).count();
    let file_tris: usize = s.parts.iter().filter_map(|p| p.mesh.as_ref()).map(|m| m.tris.len()).sum();
    let textured: usize = s.parts.iter().filter_map(|p| p.mesh.as_ref()).filter(|m| m.materials.iter().any(|t| !t.is_empty())).count();
    println!("MODEL read in {:?}: {} parts, {} with meshes ({} textured), {} triangles, {} missing pictures", t.elapsed(), s.parts.len(), parts_with_mesh, textured, file_tris, s.missing.len());
    let mut map = Map::default();
    let t = std::time::Instant::now();
    let r = crate::scene_import::import(&mut map, std::path::Path::new(&path), &crate::scene_import::ImportOpts::default(), Vec3::new(6.0, 0.2, 6.0)).unwrap();
    println!("MODEL import {:?}: {}", t.elapsed(), r.summary());
    let mut models = ModelCache::default();
    let mut sc = crate::mesh::SceneCache::default();
    let t = std::time::Instant::now();
    let scene = sc.build(&map, &mut models);
    println!("MODEL first scene build {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let scene2 = sc.build(&map, &mut models);
    println!("MODEL cached scene build {:?}", t.elapsed());
    drop(scene2);
    let tris: usize = scene.iter().map(|w| w.mesh.tris.len()).sum();
    let mut heavy: Vec<(usize, String)> = map.objects.iter().zip(scene.iter()).map(|(o, w)| (w.mesh.tris.len(), o.name.clone())).collect();
    heavy.sort_by(|a, b| b.0.cmp(&a.0));
    println!("MODEL scene {} objects, {} triangles, heaviest {:?}", scene.len(), tris, &heavy[..heavy.len().min(6)]);
    let mut imgs: Vec<&str> = scene.iter().flat_map(|w| w.texs.iter().map(|t| t.image.as_str())).filter(|i| !i.is_empty()).collect();
    imgs.sort_unstable();
    imgs.dedup();
    println!("MODEL {} distinct pictures", imgs.len());
    let (mn, mx) = scene.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), w| (a.min(w.min), b.max(w.max)));
    let c = (mn + mx) * 0.5;
    let ext = (mx - mn) * 0.5;
    println!("MODEL bounds {mn} {mx}");
    // dragging one object: one rebuild per frame
    if let Some(i) = heavy.first().and_then(|h| map.objects.iter().position(|o| o.name == h.1)) {
        let t = std::time::Instant::now();
        for k in 0..5 {
            map.objects[i].pos.x += 0.5 * (k as f32 + 1.0);
            let _ = sc.build(&map, &mut models);
        }
        println!("MODEL drag the heaviest object: {:?} per frame", t.elapsed() / 5);
    }
    let scene = sc.build(&map, &mut models);
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(1310.0, 890.0));
    let mut tc = crate::texture::TexCache::default();
    let st = crate::settings::Settings::default();
    let sun = crate::lighting::sun_dir(st.sun_azimuth, st.sun_elevation);
    let t = std::time::Instant::now();
    for i in &imgs {
        tc.get(i);
    }
    println!("MODEL pictures loaded in {:?}", t.elapsed());
    let views = [
        ("overview", c + Vec3::new(-ext.x, ext.y.max(20.0) + 20.0, -ext.z) * 1.2, c),
        ("street", Vec3::new(c.x, mn.y + 6.0, c.z), Vec3::new(c.x + 50.0, mn.y + 5.0, c.z + 80.0)),
        ("corner", Vec3::new(mn.x + 4.0, mn.y + 8.0, mn.z + 4.0), c),
    ];
    for q in [0u8, 1] {
        for (name, eye, at) in views {
            let cam = Camera::looking_at(eye, at);
            let opts = RenderOpts {
                fov: 70.0,
                grid: 1.0,
                plane_y: 0.0,
                show_grid: true,
                outlines: true,
                bg: [58, 66, 80],
                scale: 1.0,
                filter: true,
                lighting: crate::lighting::preset(q, sun, true, st.fog_distance, true),
            };
            let mut r = Renderer::default();
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
            let n = 4;
            let t = std::time::Instant::now();
            for _ in 0..n {
                r.invalidate();
                r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
            }
            println!("MODEL light {q} {name}: {:?} per frame", t.elapsed() / n);
            let (w, h, px) = r.pixels();
            write_png(&out_dir("model").join(format!("{name}_q{q}.png")), w, h, px);
        }
    }
    // picking: one ray per frame under the mouse
    let t = std::time::Instant::now();
    let mut hits = 0;
    for (_, eye, at) in views {
        for k in 0..10 {
            let d = (at - eye).normalize() + Vec3::new(k as f32 * 0.01, 0.0, 0.0);
            hits += pick_ray(&scene, eye, d.normalize()).is_some() as usize;
        }
    }
    println!("MODEL pick: {:?} per ray ({hits} hits)", t.elapsed() / 30);

    // the whole editor (menus, outliner, inspector, 3D + three 2D views), headless
    let ctx = eframe::egui::Context::default();
    let mut app = crate::app::AnvilApp::with_context(&ctx);
    app.map = map.clone();
    app.cam = Camera::looking_at(views[1].1, views[1].2);
    // the 2D views zoomed out to show the whole map
    for v in app.views.iter_mut() {
        let (ua, _, va, _, _) = v.axes();
        v.center = v.to_uv(c);
        v.zoom = 900.0 / (ext[ua].max(ext[va]) * 2.0);
    }
    let (med, worst) = editor_frames(&mut app, &ctx, 6, |_, _| {});
    println!("MODEL editor, still: median {med:.1} ms, worst {worst:.1} ms");
    let (med, worst) = editor_frames(&mut app, &ctx, 12, |a, i| a.cam.yaw += 0.02 * (i as f32 + 1.0));
    println!("MODEL editor, turning the camera: median {med:.1} ms, worst {worst:.1} ms");
    let heavy_id = map.objects.iter().find(|o| o.name == heavy[0].1).map(|o| o.id).unwrap();
    app.selection = vec![heavy_id];
    let (med, worst) = editor_frames(&mut app, &ctx, 12, |a, _| {
        if let Some(o) = a.map.objects.iter_mut().find(|o| o.id == heavy_id) {
            o.pos.x += 0.25;
        }
    });
    println!("MODEL editor, moving the heaviest object: median {med:.1} ms, worst {worst:.1} ms");
    let (med, worst) = editor_frames(&mut app, &ctx, 12, |a, i| {
        for v in a.views.iter_mut() {
            v.center.x += 3.0 * (i as f32 + 1.0);
        }
    });
    println!("MODEL editor, panning the 2D views: median {med:.1} ms, worst {worst:.1} ms");
}

/// What real model files turn into (ANVIL_REAL_MODELS = paths split by ';'):
/// triangles, each material's picture and whether it exists, UV ranges, and
/// whether the textures reach the renderer.
#[test]
#[ignore]
fn diag_real_models() {
    let Ok(list) = std::env::var("ANVIL_REAL_MODELS") else { return };
    for p in list.split(';').filter(|p| !p.trim().is_empty()) {
        let t = std::time::Instant::now();
        let m = match crate::mesh::load_model(p) {
            Ok(m) => m,
            Err(e) => {
                println!("DIAG {p}: ERROR {e}");
                continue;
            }
        };
        let (umn, umx) = m.uv.iter().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(a, b), u| (a.min(*u), b.max(*u)));
        println!("DIAG {p}: {} tris, {} verts, {} uvs (range {umn}..{umx}), {} uv2, loaded in {:?}", m.tris.len(), m.pos.len(), m.uv.len(), m.uv2.len(), t.elapsed());
        for (i, img) in m.materials.iter().enumerate() {
            let used = m.tri_mat.iter().filter(|s| **s as usize == i).count();
            println!("DIAG   slot {i} ({used} tris): '{img}' exists={} normal='{}'", std::path::Path::new(img).is_file(), m.material_normals.get(i).cloned().unwrap_or_default());
        }
        let mut map = Map::default();
        map.add(Object::new(Kind::Prop { model: p.to_string(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [200, 200, 200], Material::Plastic));
        let mut models = ModelCache::default();
        let wm = crate::mesh::world_mesh(&map.objects[0], &map.textures, &mut models);
        let mut tc = crate::texture::TexCache::default();
        let loaded = wm.texs.iter().filter(|t| tc.get(&t.image).is_some()).count();
        println!("DIAG   renderer: {} texture slots ({loaded} load), {} per-triangle UVs", wm.texs.len(), wm.tri_uv.len());
    }
}

/// Which per-pixel feature costs what, on a real map (ANVIL_MAP).
#[test]
#[ignore]
fn bench_real_map_features() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    let Ok(path) = std::env::var("ANVIL_MAP") else { return };
    let mut map = Map::load(std::path::Path::new(&path)).unwrap();
    let mut models = ModelCache::default();
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(1310.0, 890.0));
    let st = crate::settings::Settings::default();
    let sun = crate::lighting::sun_dir(st.sun_azimuth, st.sun_elevation);
    let cam = Camera::looking_at(Vec3::new(33.0, 9.0, 40.0), Vec3::new(-60.0, 3.0, -60.0));
    let time = |label: &str, map: &Map, models: &mut ModelCache, lit: u8, filter: bool, grid: bool| {
        let scene = crate::mesh::SceneCache::default().build(map, models);
        let mut tc = crate::texture::TexCache::default();
        if let Ok(d) = std::env::var("ANVIL_TEXDIM") {
            tc.set_max_dim(d.parse().unwrap());
        }
        let opts = RenderOpts {
            fov: 70.0,
            grid: 1.0,
            plane_y: 0.0,
            show_grid: grid,
            outlines: true,
            bg: [58, 66, 80],
            scale: 1.0,
            filter,
            lighting: crate::lighting::preset(lit, sun, true, st.fog_distance, true),
        };
        let mut r = Renderer::default();
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
        let n = 10;
        let t = std::time::Instant::now();
        for _ in 0..n {
            r.invalidate();
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
        }
        println!("FEAT {label}: {:?}", t.elapsed() / n);
    };
    time("full (light 1)", &map, &mut models, 1, true, true);
    time("no lighting", &map, &mut models, 0, true, true);
    time("no filtering", &map, &mut models, 1, false, true);
    time("no grid", &map, &mut models, 1, true, false);
    for t in &mut map.textures {
        t.normal_map.clear();
    }
    time("no normal maps", &map, &mut models, 1, true, true);
    for o in &mut map.objects {
        o.texture = None;
        o.face_tex.clear();
    }
    time("no textures", &map, &mut models, 1, true, true);
    time("no textures, no lighting", &map, &mut models, 0, true, true);
}

#[test]
#[ignore]
fn bench_texture_sampling() {
    let img = image::RgbaImage::from_fn(1024, 1024, |x, y| image::Rgba([(x * 7) as u8, (y * 3) as u8, (x ^ y) as u8, 255]));
    let p = out_dir("texbench").join("t.png");
    img.save(&p).unwrap();
    let tex = crate::texture::load(&p.to_string_lossy(), 1024).unwrap();
    for (label, lod, bil) in [("lod0 nearest", 0.0f32, false), ("lod0 bilinear", 0.0, true), ("lod2 nearest", 2.0, false)] {
        let n = 2_000_000;
        let t = std::time::Instant::now();
        let mut acc = 0u32;
        for i in 0..n {
            let u = (i % 1310) as f32 * 0.00071 + (i / 1310) as f32 * 0.0003;
            let v = (i / 1310) as f32 * 0.00093 + 0.1;
            let s = tex.sample_lod(u, v, lod, bil);
            acc = acc.wrapping_add(s[0] as u32 + s[3] as u32);
        }
        println!("TEXBENCH {label}: {:.1} ns per sample ({acc})", t.elapsed().as_nanos() as f64 / n as f64);
    }
}

/// Floors / ceilings from before 0.2.4 (stopping at the wall center line)
/// are refit to the walls' outer edge when a map opens; new ones are left alone.
#[test]
fn old_building_slabs_are_refit() {
    let s = crate::settings::Settings { layout_ceiling: true, wall_thickness: 0.5, ..Default::default() };
    // the slightly crooked outline from a real map
    let pts = [Vec3::new(-27.79, 0.0, -27.71), Vec3::new(27.79, 0.0, -27.71), Vec3::new(28.33, 0.0, 27.61), Vec3::new(-29.04, 0.0, 28.41)];
    let mut map = Map::default();
    let f = map.add_folder("Building 1", None);
    for mut o in crate::building::house_objects(&pts, &s, 0.0, None, None) {
        o.folder = Some(f);
        map.add(o);
    }
    assert_eq!(crate::trim::refit_old_slabs(&mut map), 0, "new buildings are already right");
    // make them like the old ones: slabs on the center line
    for name in ["Floor", "Ceiling"] {
        let old = map.objects.iter().find(|o| o.name == name).unwrap().clone();
        let y = if name == "Floor" { -s.floor_thickness } else { s.wall_height };
        let mut o = crate::building::slab(&pts, y, s.floor_thickness, old.color, old.material);
        o.name = name.into();
        o.folder = Some(f);
        let id = old.id;
        map.remove(&[id]);
        map.add(o);
    }
    assert_eq!(crate::trim::refit_old_slabs(&mut map), 2);
    let outer = crate::building::inset_outline(&pts, -0.25);
    for name in ["Floor", "Ceiling"] {
        let o = map.objects.iter().find(|o| o.name == name).unwrap();
        let m = crate::mesh::world_mesh(o, &[], &mut ModelCache::default());
        for c in &outer {
            assert!(m.pos.iter().any(|p| (Vec3::new(p.x, 0.0, p.z) - Vec3::new(c.x, 0.0, c.z)).length() < 1e-3), "{name} reaches the outer corner {c}");
        }
        let (lo, hi) = m.pos.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
        let want = if name == "Floor" { -s.floor_thickness } else { s.wall_height };
        assert!((lo - want).abs() < 1e-4 && (hi - lo - s.floor_thickness).abs() < 1e-4, "{name} keeps its height: {lo}..{hi}");
    }
    assert_eq!(crate::trim::refit_old_slabs(&mut map), 0, "only once");
}

/// A huge ground reaching behind the camera: its far edge must be a clean
/// straight line (it used to come out in jagged steps on the horizon).
#[test]
fn far_ground_edge_is_straight() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    let mut map = Map::default();
    map.add(Object::brush(Shape::Box, Vec3::new(400.0, 1.0, 400.0), Vec3::new(0.0, -0.5, 0.0), [120, 160, 90], Material::Grass));
    let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
    let ctx = eframe::egui::Context::default();
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(1310.0, 890.0));
    for (eye, at) in [(Vec3::new(0.0, 2.0, 190.0), Vec3::new(0.0, 1.9, -200.0)), (Vec3::new(30.0, 3.0, 150.0), Vec3::new(30.0, 2.8, -200.0))] {
        let cam = Camera::looking_at(eye, at);
        let opts = RenderOpts { fov: 70.0, grid: 1.0, plane_y: 0.0, show_grid: false, outlines: false, bg: [0, 0, 0], scale: 1.0, filter: true, lighting: Default::default() };
        let mut r = Renderer::default();
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
        let (w, h, px) = r.pixels();
        // columns under the far edge itself (it spans about ±320 px around the middle)
        let tops: Vec<usize> = (w / 2 - 250..w / 2 + 250).step_by(3).map(|x| (0..h).find(|y| px[(y * w + x) * 4 + 1] > 0).unwrap_or(h)).collect();
        let (lo, hi) = (*tops.iter().min().unwrap(), *tops.iter().max().unwrap());
        assert!(hi < h, "the ground shows");
        assert!(hi - lo <= 1, "far edge rows {lo}..{hi} (should be one straight line)");
    }
}

#[test]
fn object_list_shift_and_ctrl_select() {
    use crate::app::outliner_pick;
    let order = [10u64, 11, 12, 13, 14, 15, 16];
    // plain click: just that one
    let s = outliner_pick(&[10, 11], &order, None, 12, false, false);
    assert_eq!(s, vec![12]);
    // Shift adds one at a time, and removes when clicked again
    let s = outliner_pick(&s, &order, Some(12), 15, true, false);
    assert_eq!(s, vec![12, 15]);
    let s = outliner_pick(&s, &order, Some(15), 12, true, false);
    assert_eq!(s, vec![15]);
    // Ctrl: everything between the last clicked and this one (either way round)
    let s = outliner_pick(&[11], &order, Some(11), 14, false, true);
    assert_eq!(s, vec![11, 12, 13, 14]);
    let s = outliner_pick(&s, &order, Some(14), 16, false, true);
    assert_eq!(s, vec![11, 12, 13, 14, 15, 16]);
    let s = outliner_pick(&[], &order, Some(16), 13, false, true);
    assert_eq!(s, vec![13, 14, 15, 16]);
    // Ctrl with nothing clicked before: just adds it
    assert_eq!(outliner_pick(&[10], &order, None, 13, false, true), vec![10, 13]);
}

/// Writes what the TRP playtest plugin hands TRP for a real map (ANVIL_MAP)
/// into ANVIL_PLAY_OUT: anvil_scene.glb (PNG pictures only) and anvil_level.gltf.
#[test]
#[ignore]
fn export_for_trp() {
    let (Ok(path), Ok(out)) = (std::env::var("ANVIL_MAP"), std::env::var("ANVIL_PLAY_OUT")) else { return };
    let map = Map::load(std::path::Path::new(&path)).unwrap();
    let mut models = ModelCache::default();
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("anvil_scene.glb"), crate::blender_export::scene_glb_with(&map, &mut models, 0.28, true)).unwrap();
    std::fs::write(out.join("anvil_level.gltf"), crate::play_export::collision_gltf(&map, &mut models, 0.28, true)).unwrap();
    let boxes = crate::play_export::solid_boxes(&map, &mut models, 0.28, true);
    println!("TRP export: {} boxes, start {:?}", boxes.len(), crate::play_export::start(&map, 0.28));
}

#[test]
fn play_export_boxes_keep_doors_open() {
    let mut map = Map::default();
    // a wall with a door cut through it, a wedge ramp, stairs and a prop-like mesh
    let mut wall = Object::brush(Shape::Box, Vec3::new(10.0, 8.0, 1.0), Vec3::new(0.0, 4.0, 0.0), [200; 3], Material::Brick);
    if let Kind::Brush { holes, .. } = &mut wall.kind {
        holes.push(crate::map::Hole { min: Vec3::new(-1.5, -4.1, -0.6), max: Vec3::new(1.5, 2.0, 0.6) });
    }
    wall.rot.y = 30.0;
    map.add(wall.clone());
    map.add(Object::brush(Shape::Wedge, Vec3::new(4.0, 2.0, 8.0), Vec3::new(20.0, 1.0, 0.0), [200; 3], Material::Concrete));
    map.add(Object::new(Kind::Spawn { size: Vec3::new(4.0, 0.2, 4.0) }, Vec3::new(0.0, 0.1, 10.0), [255; 3], Material::Plastic));
    let mut models = ModelCache::default();
    let boxes = crate::play_export::solid_boxes(&map, &mut models, 0.28, true);
    let wall_boxes: Vec<_> = boxes.iter().filter(|b| b.surface == "Concrete" && (b.yaw - 30f32.to_radians()).abs() < 1e-4).collect();
    assert!(wall_boxes.len() >= 3, "the wall is split around its door: {wall_boxes:?}");
    // nothing solid where the door is (its middle, 1 unit up)
    let door = wall.to_world(Vec3::new(0.0, -3.0, 0.0)) * 0.28;
    for b in &wall_boxes {
        let local = glam::Quat::from_rotation_y(-b.yaw) * (door - b.centre);
        assert!(local.abs().cmpgt(b.size * 0.5).any(), "a box fills the doorway: {b:?}");
    }
    // the ramp is steps that climb toward +Z
    let steps: Vec<_> = boxes.iter().filter(|b| (b.centre.x - 20.0 * 0.28).abs() < 1e-3).collect();
    assert!(steps.len() >= 3);
    assert!(steps.windows(2).all(|w| w[1].centre.z > w[0].centre.z && w[1].size.y > w[0].size.y), "{steps:?}");
    // the start stands on the spawn pad
    let (feet, _) = crate::play_export::start(&map, 0.28);
    assert!((feet - Vec3::new(0.0, 0.2, 10.0) * 0.28).length() < 1e-4, "{feet}");
    // and the file is glTF TRP's reader takes: boxes about unit cubes, the start node
    let gltf: serde_json::Value = serde_json::from_slice(&crate::play_export::collision_gltf(&map, &mut models, 0.28, true)).unwrap();
    let nodes = gltf["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), boxes.len() + 1);
    assert!(nodes.iter().any(|n| n["name"] == "start anvil"));
    assert_eq!(gltf["accessors"][0]["min"], serde_json::json!([-0.5, -0.5, -0.5]));
}

/// Plugins can only pick folders / start programs if their info() says
/// `programs: true`, and then only .exe files inside folders the user picked.
#[test]
fn plugin_programs_are_fenced() {
    use crate::plugin_web::*;
    let root = out_dir("programs_fence");
    let picked = root.join("picked");
    std::fs::create_dir_all(picked.join("bin")).unwrap();
    std::fs::write(picked.join("bin").join("game.exe"), b"MZ fake").unwrap();
    std::fs::write(picked.join("bin").join("run.bat"), b"echo hi").unwrap();
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("other.exe"), b"MZ fake").unwrap();
    let plugin = "fence_test.rhai";
    forget_grants(plugin);
    grant_folder(plugin, &picked).unwrap();
    let exe = picked.join("bin").join("game.exe").to_string_lossy().to_string();
    // inside a picked folder: fine
    assert!(check_run(plugin, &exe, &["--x".into()], &[("SPT_DIR".into(), r"C:\games".into())], "").is_ok());
    // not an .exe, outside the picked folders, the plugin's own folder, a share
    assert!(check_run(plugin, &picked.join("bin").join("run.bat").to_string_lossy(), &[], &[], "").is_err());
    assert!(check_run(plugin, &elsewhere.join("other.exe").to_string_lossy(), &[], &[], "").is_err());
    std::fs::create_dir_all(plugin_dir(plugin)).unwrap();
    std::fs::write(plugin_dir(plugin).join("own.exe"), b"MZ").unwrap();
    grant_folder(plugin, &plugin_dir(plugin)).unwrap();
    assert!(check_run(plugin, &plugin_dir(plugin).join("own.exe").to_string_lossy(), &[], &[], "").is_err(), "not something it downloaded into its own folder");
    assert!(check_run(plugin, r"\server\share\x.exe", &[], &[], "").is_err());
    // environment: no PATH-like variables, plain names only
    for bad in ["PATH", "ComSpec", "PATHEXT", "A B", "1X", ""] {
        assert!(check_run(plugin, &exe, &[], &[(bad.into(), "x".into())], "").is_err(), "{bad}");
    }
    // the working folder must be a picked one too
    assert!(check_run(plugin, &exe, &[], &[], &elsewhere.to_string_lossy()).is_err());
    // never asked = never started (in tests the Yes/No box answers no)
    assert_eq!(run_program(plugin, "Fence test", &exe, &[], &[], ""), Err("you said no".into()));
    // and a plugin that didn't ask for programs can't use any of it
    let mut host = crate::plugins::PluginHost::new();
    std::fs::write(
        host.dir.join("no_programs_test.rhai"),
        "fn info() { #{ name: \"np\", kind: \"panel\" } }\nfn panel() { [] }\nfn panel_event(id, v) { pick_folder(\"x\"); run_program(\"nothing.exe\", []); }\n",
    )
    .unwrap();
    host.approve(&crate::plugins::trust_key("no_programs_test.rhai", &std::fs::read(host.dir.join("no_programs_test.rhai")).unwrap()));
    host.reload();
    let idx = host.plugins.iter().position(|p| p.file == "no_programs_test.rhai").expect("loads");
    let log_start = host.log.len();
    host.panel_event(idx, &Map::default(), &ModelCache::default(), 1.0, "go", "");
    let log = host.log[log_start..].join("\n");
    assert!(log.contains("pick_folder: this plugin's info() doesn't say programs: true") && log.contains("run_program: this plugin's info() doesn't say programs: true"), "{log}");
    let _ = std::fs::remove_file(host.dir.join("no_programs_test.rhai"));
}

/// The TRP playtest plugin (ANVIL_TRP_PLUGIN = its .rhai) end to end with a
/// stand-in TRP folder: F5 writes the map's look and boxes into its folder
/// and asks to start trp.exe with them (in tests the answer is no, so
/// nothing runs).
#[test]
#[ignore]
fn trp_playtest_plugin_flow() {
    let Ok(src) = std::env::var("ANVIL_TRP_PLUGIN") else { return };
    crate::plugin_web::forget_grants("trp_playtest.rhai");
    let mut host = crate::plugins::PluginHost::new();
    let bytes = std::fs::read(&src).unwrap();
    std::fs::write(host.dir.join("trp_playtest.rhai"), &bytes).unwrap();
    host.approve(&crate::plugins::trust_key("trp_playtest.rhai", &bytes));
    host.reload();
    let idx = host.plugins.iter().position(|p| p.file == "trp_playtest.rhai").expect("the TRP plugin loads");
    assert!(host.plugins[idx].programs);
    assert_eq!(host.playtest_plugin(), Some(idx), "F5 goes to it");
    let mut map = Map::default();
    map.add(Object::brush(Shape::Box, Vec3::new(20.0, 1.0, 20.0), Vec3::new(0.0, -0.5, 0.0), [120; 3], Material::Concrete));
    map.add(Object::new(Kind::Spawn { size: Vec3::new(4.0, 0.2, 4.0) }, Vec3::new(2.0, 0.1, 3.0), [255; 3], Material::Plastic));
    // before a TRP folder is picked: it says so
    let out = host.playtest(idx, &map, &ModelCache::default(), 1.0);
    assert!(out.status.as_deref().unwrap_or("").contains("pick your TRP folder"), "{:?}", out.status);
    // a TRP folder, picked: ANVIL_TRP_DIR (e.g. an unzipped bundle's), else a stand-in
    let fake = match std::env::var("ANVIL_TRP_DIR") {
        Ok(d) => std::path::PathBuf::from(d),
        Err(_) => {
            let fake = out_dir("fake_trp");
            let exe = fake.join("TRP").join("target").join("release");
            std::fs::create_dir_all(&exe).unwrap();
            std::fs::write(exe.join("trp.exe"), b"MZ stand-in").unwrap();
            fake
        }
    };
    crate::plugin_web::grant_folder("trp_playtest.rhai", &fake).unwrap();
    let (w, _) = host.panel(idx, &map, &ModelCache::default(), 1.0);
    assert!(format!("{w:?}").contains("trp.exe"), "the panel shows TRP found: {w:?}");
    let log_start = host.log.len();
    let out = host.playtest(idx, &map, &ModelCache::default(), 1.0);
    let log = host.log[log_start..].join("\n");
    assert!(log.contains("run_program: you said no"), "it got as far as asking to start trp.exe: {log} / {:?}", out.status);
    let dir = crate::plugin_web::plugin_dir("trp_playtest.rhai");
    let level: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("anvil_level.gltf")).unwrap()).unwrap();
    assert!(level["nodes"].as_array().unwrap().iter().any(|n| n["name"] == "start anvil"));
    let scene = std::fs::read(dir.join("anvil_scene.glb")).unwrap();
    assert!(scene.starts_with(b"glTF"));
    let _ = std::fs::remove_file(host.dir.join("trp_playtest.rhai"));
}

/// The nearest-first pick finds exactly what testing every object would.
#[test]
fn nearest_first_pick_matches_brute_force() {
    let mut map = Map::default();
    let mut seed = 7u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / 16_777_216.0
    };
    for _ in 0..300 {
        let p = Vec3::new(rnd() * 200.0 - 100.0, rnd() * 20.0, rnd() * 200.0 - 100.0);
        let s = Vec3::new(1.0 + rnd() * 8.0, 1.0 + rnd() * 8.0, 1.0 + rnd() * 8.0);
        let mut o = Object::brush(if rnd() > 0.5 { Shape::Box } else { Shape::Sphere }, s, p, [200; 3], Material::Plastic);
        o.rot.y = rnd() * 360.0;
        map.add(o);
    }
    let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
    let brute = |o: Vec3, d: Vec3| {
        let mut best: Option<(f32, u64)> = None;
        for wm in &scene {
            for t in &wm.mesh.tris {
                if let Some(tt) = crate::view3d::ray_tri(o, d, wm.pos[t[0] as usize], wm.pos[t[1] as usize], wm.pos[t[2] as usize]) {
                    if best.is_none_or(|b| tt < b.0) {
                        best = Some((tt, wm.id));
                    }
                }
            }
        }
        best
    };
    for i in 0..200 {
        let o = Vec3::new(rnd() * 240.0 - 120.0, 5.0 + rnd() * 30.0, rnd() * 240.0 - 120.0);
        let d = Vec3::new(rnd() - 0.5, rnd() - 0.8, rnd() - 0.5).normalize();
        let fast = crate::view3d::pick_ray(&scene, o, d).map(|h| (h.t, h.id));
        let slow = brute(o, d);
        match (fast, slow) {
            (Some(a), Some(b)) => assert!((a.0 - b.0).abs() < 1e-3 && (a.1 == b.1 || (a.0 - b.0).abs() < 1e-5), "ray {i}: {a:?} vs {b:?}"),
            (a, b) => assert_eq!(a.is_some(), b.is_some(), "ray {i}: {a:?} vs {b:?}"),
        }
    }
}

/// Each untitled session autosaves to its own file (they used to share one,
/// so a new map overwrote the last one's work), and unsaved work is found.
#[test]
fn autosaves_dont_overwrite_each_other() {
    use crate::autosave::*;
    let dir = out_dir("autosave_names");
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let _ = std::fs::remove_file(e.path());
    }
    let a = file_for(&dir, None, "untitled", 1000);
    let b = file_for(&dir, None, "untitled", 2000);
    assert_ne!(a, b, "two untitled sessions, two files");
    let saved = file_for(&dir, Some(std::path::Path::new(r"C:\maps\My House.anvil")), "untitled", 1000);
    assert_eq!(saved.file_name().unwrap(), "My_House_autosave.anvil");
    assert_eq!(file_for(&dir, Some(std::path::Path::new(r"C:\maps\My House.anvil")), "x", 5), saved, "a saved map keeps one autosave");
    // nothing yet
    assert!(unsaved_work(&dir, &[]).is_none());
    std::fs::write(&a, "{}").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    // a map saved after the autosave: nothing to offer
    let map_file = dir.join("saved_map.anvil");
    std::fs::write(&map_file, "{}").unwrap();
    assert!(unsaved_work(&dir, &[map_file.to_string_lossy().to_string()]).is_none());
    std::thread::sleep(std::time::Duration::from_millis(1100));
    // newer unsaved work: offered, the newest one
    std::fs::write(&b, "{}").unwrap();
    let (found, _) = unsaved_work(&dir, &[map_file.to_string_lossy().to_string()]).unwrap();
    assert_eq!(found, b);
    // old untitled sessions are trimmed to the newest 15
    for i in 0..20 {
        std::fs::write(file_for(&dir, None, "untitled", 10 + i), "{}").unwrap();
    }
    prune(&dir);
    let left = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains('-')).count();
    assert_eq!(left, 15);
    assert!(map_file.is_file(), "maps themselves are never touched");
    assert_eq!(ago(std::time::SystemTime::now()), "just now");
}

/// A tube of quads, 8 around and 3 high: vertex (ring r, around a) = r * 8 + a.
fn tube_faces() -> Vec<Vec<u32>> {
    let mut f = Vec::new();
    for r in 0..3u32 {
        for a in 0..8u32 {
            let (a1, r1) = ((a + 1) % 8, r + 1);
            f.push(vec![r * 8 + a, r * 8 + a1, r1 * 8 + a1, r1 * 8 + a]);
        }
    }
    f
}

#[test]
fn alt_click_loops() {
    use crate::edge_loops::*;
    let f = tube_faces();
    assert_eq!(unique_edges(&f).len(), 8 * 4 + 8 * 3, "rings + uprights");
    // a ring edge in the middle (between around 0 and 1 on ring 1): the loop goes all the way around
    let around = edge_loop(&f, [8, 9]);
    assert_eq!(around.len(), 8, "{around:?}");
    assert!(around.iter().all(|e| e[0] / 8 == 1 && e[1] / 8 == 1), "stays on ring 1: {around:?}");
    // an upright edge: runs bottom to top, stopping at the open ends
    let up = edge_loop(&f, [8, 16]);
    assert_eq!(edge_verts(&up), vec![0, 8, 16, 24], "{up:?}");
    // a border edge: follows the border all the way round
    let border = edge_loop(&f, [0, 1]);
    assert_eq!(border.len(), 8);
    assert!(border.iter().all(|e| e[0] < 8 && e[1] < 8));
    // face ring across an upright edge: the whole row of faces around
    let row = face_ring(&f, [8, 16]);
    let mut row_sorted = row.clone();
    row_sorted.sort_unstable();
    assert_eq!(row_sorted, (8..16).collect::<Vec<usize>>(), "row 1 all the way around: {row:?}");
    // across a ring edge: the column of faces bottom to top
    let mut col = face_ring(&f, [8, 9]);
    col.sort_unstable();
    assert_eq!(col, vec![0, 8, 16]);
    // a triangle stops a loop: no endless walking
    let mut tri = tube_faces();
    tri.push(vec![0, 1, 99]);
    assert!(edge_loop(&tri, [8, 9]).len() <= 8);
}

#[test]
fn copy_paste_objects() {
    use crate::clipboard::*;
    let dir = out_dir("clip");
    let png = dir.join("c.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 10, 10, 255])).save(&png).unwrap();
    let mut a = Map::default();
    let tex = a.add_texture(TextureDef::new("red".into(), png.to_string_lossy().to_string()));
    let folder = a.add_folder("Stuff", None);
    let mut b1 = Object::brush(Shape::Box, Vec3::splat(2.0), Vec3::new(5.0, 1.0, 5.0), [255; 3], Material::Brick);
    b1.texture = Some(tex);
    b1.folder = Some(folder);
    let id1 = a.add(b1);
    let id2 = a.add(Object::brush(Shape::Box, Vec3::splat(2.0), Vec3::new(9.0, 1.0, 5.0), [255; 3], Material::Wood));
    let text = copy(&a, &[id1, id2]).unwrap();
    assert!(parse("hello").is_none() && parse("{\"x\":1}").is_none(), "only Anvil's own clipboard text");
    let clip = parse(&text).unwrap();
    // into the same map: new objects, same texture, same folder, moved
    let n_tex = a.textures.len();
    let ids = paste(&mut a, &clip, Vec3::new(10.0, 0.0, 0.0));
    assert_eq!(ids.len(), 2);
    assert!(!ids.contains(&id1) && !ids.contains(&id2));
    assert_eq!(a.textures.len(), n_tex, "the texture is reused, not doubled");
    let p1 = a.get(ids[0]).unwrap();
    assert_eq!(p1.pos, Vec3::new(15.0, 1.0, 5.0));
    assert_eq!(p1.texture, Some(tex));
    assert_eq!(p1.folder, Some(folder));
    // into another map: the texture comes along, the folder doesn't
    let mut b = Map::default();
    let ids = paste(&mut b, &clip, Vec3::ZERO);
    let p = b.get(ids[0]).unwrap();
    let t = b.texture(p.texture).expect("texture added to the new map");
    assert_eq!(t.image, png.to_string_lossy());
    assert_eq!(p.folder, None);
    assert_eq!(p.pos, Vec3::new(5.0, 1.0, 5.0));
}

/// The MCP server's tools, called the way an assistant calls them.
#[test]
fn mcp_tools_build_a_house() {
    use serde_json::json;
    let dir = out_dir("mcp");
    let path = dir.join("house.anvil");
    let mut st = None;
    let mut call = |name: &str, args: serde_json::Value| -> serde_json::Value {
        let out = crate::mcp::test_call(name, args, &mut st).unwrap_or_else(|e| panic!("{name}: {e}"));
        let text = out.iter().find(|c| c["type"] == "text").map(|c| c["text"].as_str().unwrap().to_string()).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or(json!({ "raw": text, "content": out }))
    };
    call("new_map", json!({ "path": path.to_string_lossy() }));
    let house = call("build_house", json!({ "outline": [[0, 0], [30, 0], [30, 20], [0, 20]], "wall_height": 10 }));
    let objs = house["objects"].as_array().unwrap();
    assert_eq!(objs.iter().filter(|o| o["name"].as_str().unwrap().starts_with("Wall")).count(), 4);
    let wall1 = objs[0]["id"].as_u64().unwrap();
    let cut = call("cut_opening", json!({ "object_id": wall1, "at": [15, 3, 0], "width": 4, "height": 7, "glass": false }));
    assert_eq!(cut["cut"], wall1);
    let roof = call("add_roof", json!({ "kind": "hip", "min": [0, 0], "max": [30, 20], "base_y": 10, "height": 5 }));
    assert!(roof["id"].as_u64().is_some());
    let added = call(
        "add_objects",
        json!({ "objects": [
        { "kind": "box", "pos": [40, 1, 0], "size": [2, 2, 2], "material": "brick", "name": "Crate", "folder": "Yard" },
        { "kind": "spawn", "pos": [15, 0.1, -10] },
        { "kind": "nonsense", "pos": [0, 0, 0] }
    ] }),
    );
    assert_eq!(added["ids"].as_array().unwrap().iter().filter(|x| x.is_u64()).count(), 2, "{added}");
    assert_eq!(added["errors"][0]["index"], 2, "the unknown kind is refused, the rest added: {added}");
    // the map on disk has it all
    let m = Map::load(&path).unwrap();
    assert!(m.objects.iter().any(|o| o.name == "Roof"));
    let w = m.get(wall1).unwrap();
    let Kind::Brush { holes, .. } = &w.kind else { panic!() };
    assert_eq!(holes.len(), 1, "the door is cut");
    // a render comes back as a picture
    let out = crate::mcp::test_call("render", json!({ "eye": [-20, 15, -25], "target": [15, 5, 10], "width": 320, "height": 200 }), &mut st).unwrap();
    assert!(out.iter().any(|c| c["type"] == "image" && c["mimeType"] == "image/png"));
    // and content search says plainly when nothing is mounted
    assert!(crate::mcp::test_call("search_content", json!({ "kind": "materials", "query": "brick" }), &mut st).is_err());
}

/// Roof meshes are closed and every face looks outward (else the renderer
/// would hide them).
#[test]
fn mcp_roofs_face_outward() {
    for kind in ["gable", "hip", "flat"] {
        let (v, f) = crate::mcp::test_roof(kind).unwrap();
        let c = v.iter().copied().sum::<Vec3>() / v.len() as f32;
        for face in &f {
            let n = crate::polymesh::newell(&v, face);
            let fc = face.iter().map(|i| v[*i as usize]).sum::<Vec3>() / face.len() as f32;
            assert!(n.dot(fc - c) > 0.0, "{kind}: a face looks inward");
        }
        let top = v.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!((top - if kind == "flat" { 10.5 } else { 15.0 }).abs() < 1e-4, "{kind} top {top}");
    }
}

/// A model whose picture has see-through parts: with map_d (cut-out) the
/// wall behind shows through the holes; without, the panel is solid.
#[test]
fn cut_out_and_see_through_textures() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    let dir = out_dir("alpha");
    // left half solid white, right half fully transparent
    image::RgbaImage::from_fn(16, 16, |x, _| if x < 8 { image::Rgba([255, 255, 255, 255]) } else { image::Rgba([255, 255, 255, 0]) }).save(dir.join("half.png")).unwrap();
    let quad = "mtllib m.mtl\nv -2 0 0\nv 2 0 0\nv 2 4 0\nv -2 4 0\nvt 0 1\nvt 1 1\nvt 1 0\nvt 0 0\nusemtl a\nf 1/1 2/2 3/3\nf 1/1 3/3 4/4\nf 1/1 4/4 3/3\nf 1/1 3/3 2/2\n";
    let shot = |mtl: &str| {
        std::fs::write(dir.join("m.mtl"), mtl).unwrap();
        std::fs::write(dir.join("panel.obj"), quad).unwrap();
        let mut map = Map::default();
        map.add(Object::brush(Shape::Box, Vec3::new(20.0, 10.0, 1.0), Vec3::new(0.0, 2.0, -5.0), [220, 30, 30], Material::Plastic));
        map.add(Object::new(Kind::Prop { model: dir.join("panel.obj").to_string_lossy().to_string(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::Plastic));
        let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
        let ctx = eframe::egui::Context::default();
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(200.0, 200.0));
        let cam = Camera::looking_at(Vec3::new(0.0, 2.0, 6.0), Vec3::new(0.0, 2.0, 0.0));
        let opts = RenderOpts { fov: 60.0, grid: 1.0, plane_y: 0.0, show_grid: false, outlines: false, bg: [0, 0, 0], scale: 1.0, filter: false, lighting: Default::default() };
        let mut r = Renderer::default();
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
        let (w, _, px) = r.pixels();
        let at = |x: usize, y: usize| [px[(y * w + x) * 4], px[(y * w + x) * 4 + 1], px[(y * w + x) * 4 + 2]];
        (at(60, 100), at(140, 100)) // the panel's left (solid) and right (transparent) halves
    };
    let red = |c: [u8; 3]| c[0] > 100 && c[1] < 60;
    let (l, r) = shot("newmtl a\nmap_Kd half.png\n");
    assert!(!red(l) && !red(r), "no map_d: the whole panel is solid ({l:?} {r:?})");
    let (l, r) = shot("newmtl a\nmap_Kd half.png\nmap_d half.png\n");
    assert!(!red(l) && red(r), "cut-out: the wall shows through the transparent half ({l:?} {r:?})");
    let (l, r) = shot("newmtl a\nmap_Kd half.png\nmap_d half.png\nd 0.999\n");
    assert!(!red(l) && red(r), "see-through: the same, blended ({l:?} {r:?})");
}

// ---------------------------------------------------------------------------
// Source map (.bsp) import
// ---------------------------------------------------------------------------

pub(crate) mod bsp_import {
    use crate::bsp::{self, Bsp, Options};
    use crate::map::{Kind, Map};
    use crate::mount::Layered;
    use glam::{DVec3, Vec3};
    use std::collections::HashMap;
    use std::io::Write;

    fn put_f(v: &mut Vec<u8>, x: f32) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    fn put_i(v: &mut Vec<u8>, x: i32) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    fn put_u16(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    fn put_v(v: &mut Vec<u8>, p: [f32; 3]) {
        p.iter().for_each(|x| put_f(v, *x));
    }

    /// A 2x2 RGBA texture as a VTF 7.2 file.
    pub fn tiny_vtf(w: u16, h: u16) -> Vec<u8> {
        let mut v = b"VTF\0".to_vec();
        put_i(&mut v, 7);
        put_i(&mut v, 2);
        put_i(&mut v, 80); // header size
        put_u16(&mut v, w);
        put_u16(&mut v, h);
        put_i(&mut v, 0); // flags
        put_u16(&mut v, 1); // frames
        put_u16(&mut v, 0);
        v.extend_from_slice(&[0; 4]);
        put_v(&mut v, [0.5; 3]);
        v.extend_from_slice(&[0; 4]);
        put_f(&mut v, 1.0);
        put_i(&mut v, 0); // RGBA8888
        v.push(1); // mips
        put_i(&mut v, -1); // no low-res image
        v.extend_from_slice(&[0, 0]);
        put_u16(&mut v, 1); // depth
        v.resize(80, 0);
        for i in 0..(w as usize * h as usize) {
            v.extend_from_slice(if i % 2 == 0 { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
        }
        v
    }

    /// The six planes of a box (outward normals).
    fn box_planes(mn: [f32; 3], mx: [f32; 3]) -> Vec<([f32; 3], f32)> {
        vec![([1.0, 0.0, 0.0], mx[0]), ([-1.0, 0.0, 0.0], -mn[0]), ([0.0, 1.0, 0.0], mx[1]), ([0.0, -1.0, 0.0], -mn[1]), ([0.0, 0.0, 1.0], mx[2]), ([0.0, 0.0, -1.0], -mn[2])]
    }

    pub const S: [f32; 4] = [0.6, 0.8, 0.0, 13.0];
    pub const T: [f32; 4] = [0.0, 0.3, -1.25, 7.0];

    /// A small map with: a textured world brush (bottom nodraw), a player
    /// clip, a displacement over its brush, a func_breakable (model *1 at
    /// origin 500 0 0), a light, a spawn, a missing prop and a packed texture.
    pub fn synthetic_bsp() -> Vec<u8> {
        let mut planes = Vec::new();
        let mut sides = Vec::new(); // (plane, texinfo)
        let mut brushes = Vec::new(); // (first, num, contents)
        let mut add_brush = |planes: &mut Vec<([f32; 3], f32)>, mn: [f32; 3], mx: [f32; 3], tex: [i16; 6], contents: i32| {
            let first = sides.len();
            for (i, p) in box_planes(mn, mx).into_iter().enumerate() {
                planes.push(p);
                sides.push((planes.len() as u16 - 1, tex[i]));
            }
            brushes.push((first as i32, 6, contents));
        };
        add_brush(&mut planes, [0.0, 0.0, 0.0], [128.0, 64.0, 32.0], [0, 0, 0, 0, 0, 1], 1); // world, bottom nodraw
        add_brush(&mut planes, [0.0, 100.0, 0.0], [64.0, 116.0, 64.0], [2; 6], 0x10000); // player clip
        add_brush(&mut planes, [-16.0, -16.0, 0.0], [16.0, 16.0, 48.0], [0; 6], 1); // func_breakable, local
        add_brush(&mut planes, [200.0, 0.0, -16.0], [328.0, 128.0, 0.0], [1, 1, 1, 1, 0, 1], 1); // displacement's brush
                                                                                                 // the displacement face: the top of the last brush
        let disp_plane = planes.len() as u16 - 2; // +Z of the last box
        let verts: Vec<[f32; 3]> = vec![[200.0, 0.0, 0.0], [328.0, 0.0, 0.0], [328.0, 128.0, 0.0], [200.0, 128.0, 0.0]];

        let mut l: Vec<Vec<u8>> = vec![Vec::new(); 64];
        let ents = concat!(
            "{\n\"classname\" \"worldspawn\"\n}\n",
            "{\n\"classname\" \"light\"\n\"origin\" \"10 20 30\"\n\"_light\" \"255 128 0 400\"\n}\n",
            "{\n\"classname\" \"info_player_start\"\n\"origin\" \"1 2 3\"\n\"angles\" \"0 90 0\"\n}\n",
            "{\n\"classname\" \"func_breakable\"\n\"model\" \"*1\"\n\"origin\" \"500 0 0\"\n\"targetname\" \"crate\"\n}\n",
            "{\n\"classname\" \"prop_physics\"\n\"model\" \"models/nothing/here.mdl\"\n\"origin\" \"0 0 0\"\n}\n",
        );
        l[0] = ents.as_bytes().to_vec();
        l[0].push(0);
        for (n, d) in &planes {
            put_v(&mut l[1], *n);
            put_f(&mut l[1], *d);
            put_i(&mut l[1], 0);
        }
        // texdata strings
        let names = ["test/checker", "TOOLS/TOOLSNODRAW", "tools/toolsplayerclip"];
        for n in names {
            let at = l[43].len() as i32;
            put_i(&mut l[44], at);
            l[43].extend_from_slice(n.as_bytes());
            l[43].push(0);
        }
        for (i, (w, h)) in [(64, 32), (64, 64), (64, 64)].into_iter().enumerate() {
            put_v(&mut l[2], [0.5; 3]);
            put_i(&mut l[2], i as i32);
            put_i(&mut l[2], w);
            put_i(&mut l[2], h);
            put_i(&mut l[2], w);
            put_i(&mut l[2], h);
        }
        // texinfo: 0 textured, 1 nodraw, 2 player clip
        for (i, flags) in [0, 0x80, 0].into_iter().enumerate() {
            S.iter().for_each(|x| put_f(&mut l[6], *x));
            T.iter().for_each(|x| put_f(&mut l[6], *x));
            l[6].extend_from_slice(&[0; 32]);
            put_i(&mut l[6], flags);
            put_i(&mut l[6], i as i32);
        }
        for v in &verts {
            put_v(&mut l[3], *v);
        }
        for e in [[0u16, 1], [1, 2], [2, 3], [3, 0]] {
            put_u16(&mut l[12], 0);
            put_u16(&mut l[12], 0);
            let _ = e;
        }
        l[12].clear();
        put_u16(&mut l[12], 0);
        put_u16(&mut l[12], 0); // edge 0 unused
        for e in [[0u16, 1], [1, 2], [2, 3], [3, 0]] {
            put_u16(&mut l[12], e[0]);
            put_u16(&mut l[12], e[1]);
        }
        for i in 1..=4 {
            put_i(&mut l[13], i);
        }
        // face 0: the displacement
        put_u16(&mut l[7], disp_plane);
        l[7].extend_from_slice(&[0, 0]);
        put_i(&mut l[7], 0);
        put_u16(&mut l[7], 4);
        put_u16(&mut l[7], 0); // texinfo
        put_u16(&mut l[7], 0); // dispinfo
        l[7].resize(56, 0);
        for (f, n, c) in &brushes {
            put_i(&mut l[18], *f);
            put_i(&mut l[18], *n);
            put_i(&mut l[18], *c);
        }
        for (p, t) in &sides {
            put_u16(&mut l[19], *p);
            put_u16(&mut l[19], *t as u16);
            put_u16(&mut l[19], 0); // compilers leave 0 here
            l[19].extend_from_slice(&[0, 0]);
        }
        // models: 0 world (node 0), 1 func_breakable (node 1)
        for (head, ff, nf) in [(0, 0, 1), (1, 1, 0)] {
            put_v(&mut l[14], [-1.0; 3]);
            put_v(&mut l[14], [1.0; 3]);
            put_v(&mut l[14], [0.0; 3]);
            put_i(&mut l[14], head);
            put_i(&mut l[14], ff);
            put_i(&mut l[14], nf);
        }
        // nodes: 0 -> leaf 0 / leaf 1 split on x = 150, 1 -> leaf 2
        for (plane, kids) in [(0, [-1, -2]), (0, [-3, -3])] {
            put_i(&mut l[5], plane);
            put_i(&mut l[5], kids[0]);
            put_i(&mut l[5], kids[1]);
            l[5].extend_from_slice(&[0; 20]);
        }
        // leafs (version 1, 32 bytes): (area, first leafbrush, count)
        for (area, first, n) in [(1u16, 0u16, 2u16), (1, 2, 1), (0, 3, 1)] {
            let mut r = vec![0u8; 32];
            r[6..8].copy_from_slice(&area.to_le_bytes());
            r[24..26].copy_from_slice(&first.to_le_bytes());
            r[26..28].copy_from_slice(&n.to_le_bytes());
            l[10].extend_from_slice(&r);
        }
        for b in [0u16, 1, 3, 2] {
            put_u16(&mut l[17], b);
        }
        // dispinfo 0: power 2 (5x5), its face is face 0
        let mut d = vec![0u8; 176];
        d[0..12].copy_from_slice(&[200.0f32, 0.0, 0.0].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>());
        d[20..24].copy_from_slice(&2i32.to_le_bytes());
        d[36..38].copy_from_slice(&0u16.to_le_bytes());
        l[26] = d;
        for y in 0..5 {
            for x in 0..5 {
                put_v(&mut l[33], [0.0, 0.0, 1.0]);
                put_f(&mut l[33], (x * 4 + y) as f32);
                put_f(&mut l[33], 0.0);
            }
        }
        // packed files
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        z.start_file("materials/test/checker.vmt", o).unwrap();
        z.write_all(b"\"LightmappedGeneric\"\n{\n\"$basetexture\" \"test/checker\"\n}\n").unwrap();
        z.start_file("materials/test/checker.vtf", o).unwrap();
        z.write_all(&tiny_vtf(2, 2)).unwrap();
        z.start_file("../../escape.vmt", o).unwrap();
        z.write_all(b"x").unwrap();
        l[40] = z.finish().unwrap().into_inner();

        // the file
        let mut out = b"VBSP".to_vec();
        put_i(&mut out, 20);
        let mut data = Vec::new();
        let base = 8 + 64 * 16 + 4;
        let mut table = Vec::new();
        for (i, lump) in l.iter().enumerate() {
            put_i(&mut table, (base + data.len()) as i32);
            put_i(&mut table, lump.len() as i32);
            put_i(&mut table, if i == 10 { 1 } else { 0 });
            put_i(&mut table, 0);
            data.extend_from_slice(lump);
            while data.len() % 4 != 0 {
                data.push(0);
            }
        }
        out.extend_from_slice(&table);
        put_i(&mut out, 1);
        out.extend_from_slice(&data);
        out
    }

    fn import(b: &[u8]) -> bsp::Imported {
        let bsp = Bsp::parse(b).unwrap();
        let content = Layered { files: &bsp.pak, dirs: Vec::new(), base: None };
        let opts = Options { scale: 0.07, spawn_size: Vec3::new(6.0, 0.2, 6.0), props: true };
        bsp::import_parsed(&bsp, "synthetic", &content, &opts, &|_| {}).unwrap()
    }

    fn import_with(files: &HashMap<String, Vec<u8>>, b: &[u8]) -> bsp::Imported {
        let bsp = Bsp::parse(b).unwrap();
        let content = Layered { files, dirs: Vec::new(), base: None };
        let opts = Options { scale: 0.07, spawn_size: Vec3::new(6.0, 0.2, 6.0), props: true };
        bsp::import_parsed(&bsp, "synthetic", &content, &opts, &|_| {}).unwrap()
    }

    /// A material whose texture file isn't installed is reported by name,
    /// with the texture it wanted and how many faces it leaves untextured.
    #[test]
    fn bsp_missing_textures_are_named() {
        let b = synthetic_bsp();
        let mut files = Bsp::parse(&b).unwrap().pak;
        files.insert("materials/test/checker.vmt".into(), b"\"LightmappedGeneric\" { \"$basetexture\" \"test/not_installed\" }".to_vec());
        let imp = import_with(&files, &b);
        let lines = &imp.report.missing_materials;
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("test/checker") && lines[0].contains("test/not_installed isn't installed"), "{}", lines[0]);
        assert!(lines[0].contains("11 brush faces") && lines[0].contains("16 terrain faces"), "says what uses it: {}", lines[0]);
        assert!(imp.report.summary().contains("1 materials not found"));
        assert_eq!(imp.report.textures, 0, "nothing claims to be textured");

        // no material at all
        files.remove("materials/test/checker.vmt");
        files.remove("materials/test/checker.vtf");
        let imp = import_with(&files, &b);
        assert!(imp.report.missing_materials[0].starts_with("test/checker: material not found"), "{:?}", imp.report.missing_materials);
    }

    /// $alphatest / $translucent in a map's materials reach the textures;
    /// a picture with alpha but no such setting stays solid (no invented holes).
    #[test]
    fn bsp_material_transparency() {
        let b = synthetic_bsp();
        let mut files = Bsp::parse(&b).unwrap().pak;
        let alpha_of = |files: &HashMap<String, Vec<u8>>| import_with(files, &b).textures[0].alpha;
        assert_eq!(alpha_of(&files), 0, "plain material: solid");
        files.insert("materials/test/checker.vmt".into(), b"\"LightmappedGeneric\" { \"$basetexture\" \"test/checker\" \"$alphatest\" \"1\" }".to_vec());
        assert_eq!(alpha_of(&files), 1, "$alphatest: cut out");
        files.insert("materials/test/checker.vmt".into(), b"\"LightmappedGeneric\" { \"$basetexture\" \"test/checker\" \"$translucent\" 1 }".to_vec());
        assert_eq!(alpha_of(&files), 2, "$translucent: see-through");
        files.insert("materials/test/checker.vmt".into(), b"\"LightmappedGeneric\" { \"$basetexture\" \"test/checker\" \"$alphatest\" \"0\" }".to_vec());
        assert_eq!(alpha_of(&files), 0, "$alphatest 0 is off");
    }

    /// The Inspector's prop Transparency: reads and rewrites the model's
    /// .mtl, and the model then loads with that mode.
    #[test]
    fn prop_transparency_setting() {
        let d = super::out_dir("prop_alpha");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let img = image::RgbaImage::from_fn(4, 4, |x, _| image::Rgba([0, 200, 0, if x < 2 { 0 } else { 255 }]));
        img.save(d.join("leaf.png")).unwrap();
        std::fs::write(d.join("bush.mtl"), "# Imported by Anvil\n\nnewmtl m0_leaf\nKd 1 1 1\nmap_Kd leaf.png\n\nnewmtl m1_plain\nKd 1 0 0\n").unwrap();
        std::fs::write(d.join("bush.obj"), "mtllib bush.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nusemtl m0_leaf\nf 1/1 2/2 3/3\n").unwrap();
        let obj = d.join("bush.obj").to_string_lossy().to_string();
        assert_eq!(crate::model_alpha::model_alpha(&obj), Some(0));
        let load = |p: &str| crate::mesh::load_model(p).unwrap().material_alpha;
        assert_eq!(load(&obj)[0], 0);
        for mode in [1u8, 2, 0, 1] {
            assert_eq!(crate::model_alpha::set_model_alpha(&obj, mode).unwrap(), 1, "one textured material");
            assert_eq!(crate::model_alpha::model_alpha(&obj), Some(mode));
            assert_eq!(load(&obj)[0], mode, "mode {mode} reaches the loaded model");
        }
        let mtl = std::fs::read_to_string(d.join("bush.mtl")).unwrap();
        assert_eq!(mtl.matches("map_d").count(), 1, "no duplicate lines after several changes:\n{mtl}");
        assert!(mtl.contains("newmtl m1_plain\nKd 1 0 0"), "untextured material untouched");
        // not an OBJ / no material file: nothing to set
        assert_eq!(crate::model_alpha::model_alpha(&d.join("leaf.png").to_string_lossy()), None);
    }

    /// Edits the synthetic map in place: texture axes, texture size, where
    /// the world brush is, and (optionally) a slanted top face.
    fn patched_bsp(s: [f32; 4], t: [f32; 4], size: (i32, i32), shift: [f32; 3], slant: bool) -> Vec<u8> {
        let mut b = synthetic_bsp();
        let lump = |b: &[u8], i: usize| {
            let o = 8 + 16 * i;
            (i32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize, i32::from_le_bytes(b[o + 4..o + 8].try_into().unwrap()) as usize)
        };
        let put = |b: &mut Vec<u8>, at: usize, v: f32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        // texinfo 0 (the textured one)
        let (ti, _) = lump(&b, 6);
        for k in 0..4 {
            put(&mut b, ti + k * 4, s[k]);
            put(&mut b, ti + 16 + k * 4, t[k]);
        }
        // texdata 0 size
        let (td, _) = lump(&b, 2);
        b[td + 16..td + 20].copy_from_slice(&size.0.to_le_bytes());
        b[td + 20..td + 24].copy_from_slice(&size.1.to_le_bytes());
        // the world brush's six planes: move them, maybe tilt the top
        let (pl, _) = lump(&b, 1);
        for i in 0..6 {
            let o = pl + i * 20;
            let n: Vec<f32> = (0..3).map(|k| f32::from_le_bytes(b[o + k * 4..o + k * 4 + 4].try_into().unwrap())).collect();
            let d = f32::from_le_bytes(b[o + 12..o + 16].try_into().unwrap());
            let mut nd = d + n[0] * shift[0] + n[1] * shift[1] + n[2] * shift[2];
            if slant && i == 4 {
                // top: through (64, 32, 32) + shift, leaning
                let nn = glam::Vec3::new(0.35, -0.2, 1.0).normalize();
                for k in 0..3 {
                    put(&mut b, o + k * 4, nn[k]);
                }
                nd = nn.dot(glam::Vec3::new(64.0, 32.0, 32.0) + glam::Vec3::from(shift));
            }
            put(&mut b, o + 12, nd);
        }
        b
    }

    /// Hammer alignment survives exactly: rotated, scaled, mirrored and
    /// offset textures, a non-square texture, far-negative coordinates and a
    /// slanted face. Every triangle corner the renderer draws gets Source's
    /// own UV, and the UV editor shows the same numbers.
    #[test]
    fn bsp_uv_alignment_fixtures() {
        let (c, sn) = (30f32.to_radians().cos(), 30f32.to_radians().sin());
        let cases: Vec<(&str, [f32; 4], [f32; 4], (i32, i32), [f32; 3], bool)> = vec![
            ("world aligned", [4.0, 0.0, 0.0, 0.0], [0.0, -4.0, 0.0, 0.0], (64, 32), [0.0; 3], false),
            ("rotated 30 degrees", [4.0 * c, 4.0 * sn, 0.0, 17.0], [-4.0 * sn, 4.0 * c, 0.0, -9.0], (256, 256), [0.0; 3], false),
            ("scale 0.5 + offset", [2.0, 0.0, 0.0, 300.0], [0.0, 0.0, -2.0, -125.0], (512, 512), [0.0; 3], false),
            ("scale 2", [0.5, 0.0, 0.0, 3.0], [0.0, 0.0, -0.5, 1.0], (512, 512), [0.0; 3], false),
            ("mirrored", [-4.0, 0.0, 0.0, 64.0], [0.0, 4.0, 0.0, 0.0], (128, 512), [0.0; 3], false),
            ("non-square, far negative", [4.0, 0.0, 0.0, 37.0], [0.0, 0.0, -4.0, 11.0], (128, 512), [-6000.0, -3500.0, -900.0], false),
            ("slanted face", [3.0, 1.0, 0.5, 5.0], [0.2, -0.4, -4.0, 2.0], (256, 128), [-300.0, 700.0, 40.0], true),
        ];
        let k = 0.07f64;
        for (what, s, t, size, shift, slant) in cases {
            let b = patched_bsp(s, t, size, shift, slant);
            let bsp = Bsp::parse(&b).unwrap();
            let content = Layered { files: &bsp.pak, dirs: Vec::new(), base: None };
            let opts = Options { scale: k as f32, spawn_size: Vec3::ONE, props: false };
            let imp = bsp::import_parsed(&bsp, "uv", &content, &opts, &|_| {}).unwrap();
            let mut map = Map::default();
            let ids = bsp::apply(&mut map, imp);
            let o = map.objects.iter().find(|o| ids.contains(&o.id) && o.folder.and_then(|f| map.folder(f)).is_some_and(|f| f.name == "World")).unwrap().clone();
            let mut cache = crate::mesh::ModelCache::default();
            let wm = crate::mesh::world_mesh(&o, &map.textures, &mut cache);
            let (w, h) = (size.0 as f64, size.1 as f64);
            let source_uv = |p: Vec3| {
                let q = DVec3::new(p.x as f64, -(p.z as f64), p.y as f64) / k;
                let u = (q.x * s[0] as f64 + q.y * s[1] as f64 + q.z * s[2] as f64 + s[3] as f64) / w;
                let v = (q.x * t[0] as f64 + q.y * t[1] as f64 + q.z * t[2] as f64 + t[3] as f64) / h;
                (u, v)
            };
            let mut n = 0;
            for (ti, tr) in wm.mesh.tris.iter().enumerate() {
                for c in 0..3 {
                    let (su, sv) = source_uv(wm.pos[tr[c] as usize]);
                    let uv = wm.tri_uv[ti][c];
                    // relative error (UVs far from 0 lose a little precision in f32)
                    let tol = 2e-3 * (1.0 + su.abs().max(sv.abs()) / 100.0);
                    assert!((uv.x as f64 - su).abs() < tol && (uv.y as f64 - sv).abs() < tol, "{what}: uv {uv} vs Source ({su}, {sv})");
                    n += 1;
                }
            }
            assert!(n >= 24, "{what}: {n} corners checked");
            if slant {
                let Kind::Mesh { verts, .. } = &o.kind else { panic!() };
                assert!(verts.len() >= 8, "{what}: slanted brush built");
            }
            // the UV editor shows exactly what the renderer draws, face by face
            let Kind::Mesh { faces, .. } = &o.kind else { panic!() };
            for f in 0..faces.len() {
                let Some(ft) = o.face_tex[f].clone() else { continue };
                let td = map.textures.iter().find(|x| Some(x.id) == ft.texture).unwrap();
                let ed = crate::uv_editor::target_uvs(&o, Some(f), td, &ft.params, &mut cache);
                let mesh = crate::mesh::local_mesh(&o, &mut cache);
                let drawn: Vec<[glam::Vec2; 3]> = (0..mesh.tris.len()).filter(|ti| crate::mesh::tri_face_key(&o, &mesh, *ti) == Some(f)).map(|ti| wm.tri_uv[ti]).collect();
                assert_eq!(ed.len(), drawn.len(), "{what}: face {f}");
                for (a, b) in ed.iter().zip(&drawn) {
                    for c in 0..3 {
                        assert!((a[c] - b[c]).length() < 1e-4, "{what}: UV editor {a:?} vs view {b:?}");
                    }
                }
            }
            // moving the object keeps the texture on the brush (like Hammer's texture lock)
            let mut moved = o.clone();
            moved.pos += Vec3::new(3.0, 1.0, -2.0);
            let wm2 = crate::mesh::world_mesh(&moved, &map.textures, &mut cache);
            assert!(wm2.tri_uv.iter().zip(&wm.tri_uv).all(|(a, b)| (0..3).all(|c| (a[c] - b[c]).length() < 1e-3)), "{what}: moving keeps UVs");
        }
    }

    /// Visible faces of different objects that lie on one plane, face the
    /// same way and overlap (area in square studs): what flickers on screen.
    fn coplanar_overlap(objs: &[&crate::map::Object], scale: f64) -> f64 {
        let mut faces: Vec<(usize, glam::DVec3, f64, Vec<glam::DVec3>)> = Vec::new();
        for (oi, o) in objs.iter().enumerate() {
            let Kind::Mesh { verts, faces: fs } = &o.kind else { continue };
            for (fi, f) in fs.iter().enumerate() {
                if o.face_tex.get(fi).cloned().flatten().is_none() {
                    continue;
                }
                // in Source units, where the map's own precision lives
                let w: Vec<glam::DVec3> = f.iter().map(|i| (o.pos + verts[*i as usize]).as_dvec3() / scale).collect();
                let n = crate::polymesh::newell(verts, f).as_dvec3().normalize();
                faces.push((oi, n, n.dot(w[0]), w));
            }
        }
        let mut total = 0.0;
        for i in 0..faces.len() {
            for j in i + 1..faces.len() {
                let (a, b) = (&faces[i], &faces[j]);
                if a.0 == b.0 || a.1.dot(b.1) < 0.999 || (a.2 - b.2).abs() > 0.02 {
                    continue;
                }
                let outside: f64 = bsp::subtract_coplanar(&a.3, &b.3, a.1).iter().map(|p| area(p)).sum();
                let ov = area(&a.3) - outside;
                if ov > 0.5 && std::env::var("ANVIL_DEBUG_OVERLAP").is_ok() {
                    eprintln!("overlap {ov:.2}: {} vs {} n {:?} d {:.3}/{:.3} a {:?}", objs[a.0].name, objs[b.0].name, a.1, a.2, b.2, a.3);
                }
                total += ov;
            }
        }
        total
    }

    fn area(p: &[glam::DVec3]) -> f64 {
        let mut a = glam::DVec3::ZERO;
        for k in 1..p.len().saturating_sub(1) {
            a += (p[k] - p[0]).cross(p[k + 1] - p[0]);
        }
        a.length() * 0.5
    }

    /// Two world brushes overlapping (their tops, bottoms and sides on the
    /// same planes): the earlier one gives up the covered part of each shared
    /// face, so nothing flickers and nothing is left uncovered.
    #[test]
    fn bsp_overlapping_brushes_dont_fight() {
        use crate::bsp::{Brush, BrushSide, Model, TexData, TexInfo};
        let mut planes = Vec::new();
        let mut plane = |n: [f64; 3], d: f64| -> u16 {
            let n = DVec3::from(n);
            match planes.iter().position(|(pn, pd): &(DVec3, f64)| (*pn - n).length() < 1e-9 && (pd - d).abs() < 1e-9) {
                Some(i) => i as u16,
                None => {
                    planes.push((n, d));
                    planes.len() as u16 - 1
                }
            }
        };
        let mut sides = Vec::new();
        let mut brushes = Vec::new();
        for (mn, mx) in [([0.0, 0.0, 0.0], [128.0, 128.0, 64.0]), ([64.0, 0.0, 0.0], [192.0, 128.0, 64.0])] {
            let first = sides.len() as i32;
            for (n, d) in [([1.0, 0.0, 0.0], mx[0]), ([-1.0, 0.0, 0.0], -mn[0]), ([0.0, 1.0, 0.0], mx[1]), ([0.0, -1.0, 0.0], -mn[1]), ([0.0, 0.0, 1.0], mx[2]), ([0.0, 0.0, -1.0], -mn[2])] {
                sides.push(BrushSide { plane: plane(n, d), texinfo: 0, dispinfo: 0, bevel: false });
            }
            brushes.push(Brush { first_side: first, num_sides: 6, contents: 1 });
        }
        let b = synthetic_bsp();
        let pak = Bsp::parse(&b).unwrap().pak;
        let bsp = Bsp {
            version: 20,
            planes,
            texinfo: vec![TexInfo { s: [4.0, 0.0, 0.0, 0.0], t: [0.0, -4.0, 0.0, 0.0], flags: 0, texdata: 0 }],
            texdata: vec![TexData { name: "test/checker".into(), width: 64, height: 64 }],
            verts: Vec::new(),
            edges: Vec::new(),
            surfedges: Vec::new(),
            faces: Vec::new(),
            brushes,
            sides,
            models: vec![Model { origin: DVec3::ZERO, headnode: -1, first_face: 0, num_faces: 0 }],
            nodes: Vec::new(),
            leafs: vec![(1, 0, 2)],
            leafbrushes: vec![0, 1],
            dispinfo: Vec::new(),
            dispverts: Vec::new(),
            entities: Vec::new(),
            static_props: Vec::new(),
            pak,
            warnings: Vec::new(),
        };
        let content = Layered { files: &bsp.pak, dirs: Vec::new(), base: None };
        let opts = Options { scale: 1.0, spawn_size: Vec3::ONE, props: false };
        let imp = bsp::import_parsed(&bsp, "overlap", &content, &opts, &|_| {}).unwrap();
        let objs: Vec<&crate::map::Object> = imp.objects.iter().map(|(o, _)| o).collect();
        assert_eq!(objs.len(), 2);
        assert!(coplanar_overlap(&objs, 1.0) < 1e-3, "overlap left: {}", coplanar_overlap(&objs, 1.0));
        // the shared top is covered exactly once: 192 x 128 (Source units = studs here)
        let mut top = 0.0;
        for o in &objs {
            let Kind::Mesh { verts, faces } = &o.kind else { panic!() };
            for f in faces {
                if crate::polymesh::newell(verts, f).y > 0.5 {
                    let w: Vec<DVec3> = f.iter().map(|i| (o.pos + verts[*i as usize]).as_dvec3()).collect();
                    top += area(&w);
                }
            }
        }
        assert!((top - 192.0 * 128.0).abs() < 1.0, "top area {top}");
        // the later brush keeps its whole faces; the earlier one is still editable
        let Kind::Mesh { faces, .. } = &objs[1].kind else { panic!() };
        assert_eq!(faces.len(), 6);
        assert!(objs[0].face_tex.iter().all(|f| f.as_ref().is_some_and(|f| f.uv.is_some())));
    }

    #[test]
    fn coplanar_subtraction_pieces() {
        let sq = |x0: f64, y0: f64, x1: f64, y1: f64| vec![DVec3::new(x0, y0, 0.0), DVec3::new(x1, y0, 0.0), DVec3::new(x1, y1, 0.0), DVec3::new(x0, y1, 0.0)];
        let n = DVec3::Z;
        let a = sq(0.0, 0.0, 10.0, 10.0);
        let sum = |v: Vec<Vec<DVec3>>| v.iter().map(|p| area(p)).sum::<f64>();
        assert!((sum(bsp::subtract_coplanar(&a, &sq(5.0, 5.0, 20.0, 20.0), n)) - 75.0).abs() < 1e-6, "corner bite");
        assert!((sum(bsp::subtract_coplanar(&a, &sq(2.0, 2.0, 4.0, 4.0), n)) - 96.0).abs() < 1e-6, "hole in the middle");
        assert!(bsp::subtract_coplanar(&a, &sq(-1.0, -1.0, 11.0, 11.0), n).is_empty(), "fully covered");
        assert!((sum(bsp::subtract_coplanar(&a, &sq(20.0, 0.0, 30.0, 10.0), n)) - 100.0).abs() < 1e-6, "apart");
        let mut cw = sq(5.0, 5.0, 20.0, 20.0);
        cw.reverse();
        assert!((sum(bsp::subtract_coplanar(&a, &cw, n)) - 75.0).abs() < 1e-6, "either winding");
    }

    /// The user's real test map: after import, no visible faces fight.
    #[test]
    #[ignore]
    fn real_bsp_has_no_fighting_faces() {
        let p = std::env::var("ANVIL_UVDEBUG_BSP").unwrap();
        let dir = std::env::var("ANVIL_UVDEBUG_DIR").unwrap_or_default();
        let bsp = Bsp::parse(&std::fs::read(p).unwrap()).unwrap();
        let content = Layered { files: &bsp.pak, dirs: vec![std::path::PathBuf::from(dir)], base: None };
        let opts = Options { scale: 0.07, spawn_size: Vec3::ONE, props: false };
        let imp = bsp::import_parsed(&bsp, "real", &content, &opts, &|_| {}).unwrap();
        let objs: Vec<&crate::map::Object> = imp.objects.iter().filter(|(_, g)| *g == bsp::Group::World).map(|(o, _)| o).collect();
        let a = coplanar_overlap(&objs, 0.07);
        eprintln!("{} world objects, fighting area {a:.4} square Source units; {}", objs.len(), imp.report.summary());
        assert!(a < 10.0, "faces still fighting");
    }

    #[test]
    fn bsp_brushes_become_textured_meshes() {
        let b = synthetic_bsp();
        let parsed = Bsp::parse(&b).unwrap();
        assert!(parsed.pak.contains_key("materials/test/checker.vtf"));
        assert!(parsed.pak.keys().all(|k| !k.contains("..")), "packed names can't climb out: {:?}", parsed.pak.keys().collect::<Vec<_>>());
        let imp = import(&b);
        let r = &imp.report;
        assert_eq!((r.brushes, r.brush_entities, r.hidden, r.displacements, r.lights, r.spawns, r.textures), (1, 1, 1, 1, 1, 1, 1), "{r:?}");
        assert_eq!(r.missing_models, vec!["models/nothing/here.mdl".to_string()]);

        // the world brush: 5 faces (the nodraw bottom is gone), all textured with their own axes
        let (world, _) = imp.objects.iter().find(|(_, g)| *g == bsp::Group::World).unwrap();
        let Kind::Mesh { verts, faces } = &world.kind else { panic!() };
        assert_eq!(faces.len(), 5);
        assert_eq!(verts.len(), 8);
        assert!(world.face_tex.iter().all(|f| f.as_ref().is_some_and(|f| f.uv.is_some() && f.texture == Some(0))));
        let k = 0.07;
        let size = verts.iter().fold(Vec3::splat(f32::MIN), |a, v| a.max(*v)) * 2.0;
        assert!((size - Vec3::new(128.0, 32.0, 64.0) * k).abs().max_element() < 1e-3, "{size}");
        // faces face outward
        for f in faces {
            let n = crate::polymesh::newell(verts, f);
            let c = crate::polymesh::face_center(verts, f);
            assert!(n.dot(c) > 0.0, "face {f:?} points inward");
        }

        // add to a map and check the texture lines up exactly like in Source
        let mut map = Map::default();
        let ids = bsp::apply(&mut map, imp);
        assert_eq!(map.textures.len(), 1);
        let tex = &map.textures[0];
        assert!(std::path::Path::new(&tex.image).is_file());
        let o = map.get(ids[0]).unwrap();
        let mut cache = crate::mesh::ModelCache::default();
        let wm = crate::mesh::world_mesh(o, &map.textures, &mut cache);
        let (w, h) = (64.0, 32.0);
        let mut checked = 0;
        for (ti, t) in wm.mesh.tris.iter().enumerate() {
            for c in 0..3 {
                let p = wm.pos[t[c] as usize];
                let src = DVec3::new(p.x as f64, -(p.z as f64), p.y as f64) / k as f64;
                let su = (src.x * S[0] as f64 + src.y * S[1] as f64 + src.z * S[2] as f64 + S[3] as f64) / w;
                let sv = (src.x * T[0] as f64 + src.y * T[1] as f64 + src.z * T[2] as f64 + T[3] as f64) / h;
                let uv = wm.tri_uv[ti][c];
                assert!((uv.x as f64 - su).abs() < 2e-3 && (uv.y as f64 - sv).abs() < 2e-3, "uv {uv} vs Source ({su}, {sv}) at {src}");
                checked += 1;
            }
        }
        assert!(checked >= 30);

        // folders
        let root = map.folders.iter().find(|f| f.name == "synthetic").unwrap().id;
        for name in ["World", "Terrain (displacements)", "Brush entities", "Lights", "Spawns", "Clips and invisible walls (hidden)"] {
            assert!(map.folders.iter().any(|f| f.name == name && f.parent == Some(root)), "folder {name}");
        }
        assert!(map.objects.iter().all(|o| o.folder.is_some()));
    }

    #[test]
    fn bsp_terrain_entities_and_clips() {
        let imp = import(&synthetic_bsp());
        let k = 0.07f32;
        let get = |g: bsp::Group| imp.objects.iter().filter(move |(_, og)| *og == g).map(|(o, _)| o);

        // terrain: a 5x5 grid raised by the displacement distances
        let t = get(bsp::Group::Terrain).next().unwrap();
        let Kind::Mesh { verts, faces } = &t.kind else { panic!() };
        assert_eq!((verts.len(), faces.len()), (25, 16));
        let top = verts.iter().map(|v| v.y + t.pos.y).fold(f32::MIN, f32::max);
        assert!((top - 20.0 * k).abs() < 1e-3, "highest point {top}");
        for f in faces {
            assert!(crate::polymesh::newell(verts, f).y > 0.0, "terrain faces up");
        }
        // the displacement's own brush isn't imported as a block
        assert!(get(bsp::Group::World).all(|o| o.pos.x < 150.0 * k));

        // the breakable sits at its entity origin
        let e = get(bsp::Group::BrushEntities).next().unwrap();
        assert!((e.pos - Vec3::new(500.0, 24.0, 0.0) * k).length() < 1e-3, "{}", e.pos);
        assert!(e.name.starts_with("crate"));

        // the clip is kept, hidden, and still solid
        let c = get(bsp::Group::Hidden).next().unwrap();
        assert!(c.hidden && c.collide);

        // light: color, brightness from its intensity, position
        let l = get(bsp::Group::Lights).next().unwrap();
        assert_eq!(l.color, [255, 128, 0]);
        assert!((l.pos - Vec3::new(10.0, 30.0, -20.0) * k).length() < 1e-4);
        let Kind::Light { brightness, range } = l.kind else { panic!() };
        assert!((brightness - 2.0 * 2f32.sqrt()).abs() < 1e-3 && range > 10.0);

        // spawn faces the way the Source one did (yaw 90 = Source +Y = Anvil -Z)
        let s = get(bsp::Group::Spawns).next().unwrap();
        let fwd = s.rotation() * Vec3::X;
        assert!((fwd - Vec3::NEG_Z).length() < 1e-4, "{fwd}");
        assert!((s.pos.x - k).abs() < 1e-4 && (s.pos.z + 2.0 * k).abs() < 1e-4);
    }

    #[test]
    fn bsp_rotations_match_source() {
        // pitch 90 points Source's forward (+X) down
        let q = bsp::source_rotation(DVec3::new(90.0, 0.0, 0.0));
        assert!((q * Vec3::X - Vec3::NEG_Y).length() < 1e-4);
        // yaw 90 turns +X to Source +Y (Anvil -Z); roll 90 turns Source +Y (left) up
        let q = bsp::source_rotation(DVec3::new(0.0, 0.0, 90.0));
        assert!((q * Vec3::NEG_Z - Vec3::Y).length() < 1e-4);
    }

    #[test]
    fn bsp_broken_files_dont_crash() {
        let good = synthetic_bsp();
        assert!(Bsp::parse(b"VBSP").is_err());
        assert!(Bsp::parse(&good[..500]).is_err());
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for round in 0..400 {
            let mut b = good.clone();
            for _ in 0..1 + round % 16 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let i = (seed as usize) % b.len();
                b[i] = (seed >> 32) as u8;
            }
            if let Ok(bsp) = Bsp::parse(&b) {
                let content = Layered { files: &bsp.pak, dirs: Vec::new(), base: None };
                let opts = Options { scale: 0.07, spawn_size: Vec3::ONE, props: false };
                let _ = bsp::import_parsed(&bsp, "x", &content, &opts, &|_| {});
            }
        }
        // a lump pointing past the end is an error, not a crash
        let mut b = good.clone();
        b[8 + 16..8 + 20].copy_from_slice(&i32::MAX.to_le_bytes());
        let _ = Bsp::parse(&b);
    }

    #[test]
    fn game_paths_cant_escape() {
        assert_eq!(crate::source::norm("materials/../../../windows/x"), "materials/windows/x");
        assert_eq!(crate::source::norm("C:/Users/x"), "users/x");
        assert_eq!(crate::source::norm("a/b:c/d"), "a/d");
    }

    /// The user's test map, with whatever content is mounted.
    #[test]
    #[ignore]
    fn real_bsp_imports() {
        let p = std::path::Path::new(r"C:\Users\Bearf\Downloads\gm_low_budget_abandoned_town\gm_low_budget_abandoned_town.bsp");
        let m = crate::mount::Mounts::build(&crate::settings::Settings::load().mounts);
        let opts = Options { scale: 0.07, spawn_size: Vec3::new(6.0, 0.2, 6.0), props: true };
        let t = std::time::Instant::now();
        let imp = bsp::import(p, Some(&m), &opts, &|s| eprintln!("{s}")).unwrap();
        eprintln!("{} in {:?}", imp.report.summary(), t.elapsed());
        assert!(imp.report.brushes > 100);
        assert_eq!(imp.report.spawns, 12);
        assert_eq!(imp.report.lights, 9);
        let _ = HashMap::<u8, u8>::new();
    }
}

/// Imports a real map with generated debug textures (see uvdebug.py) from
/// ANVIL_UVDEBUG_DIR and saves it to ANVIL_UVDEBUG_OUT, to look at.
#[test]
#[ignore]
fn bsp_uv_debug_import() {
    let dir = std::env::var("ANVIL_UVDEBUG_DIR").unwrap();
    let out = std::env::var("ANVIL_UVDEBUG_OUT").unwrap();
    let p = std::env::var("ANVIL_UVDEBUG_BSP").unwrap();
    let bsp = crate::bsp::Bsp::parse(&std::fs::read(p).unwrap()).unwrap();
    let content = crate::mount::Layered { files: &bsp.pak, dirs: vec![std::path::PathBuf::from(dir)], base: None };
    let opts = crate::bsp::Options { scale: 0.07, spawn_size: Vec3::new(6.0, 0.2, 6.0), props: false };
    let imp = crate::bsp::import_parsed(&bsp, "town", &content, &opts, &|_| {}).unwrap();
    eprintln!("{} missing {:?}", imp.report.summary(), imp.report.missing_materials);
    let mut map = Map::default();
    crate::bsp::apply(&mut map, imp);
    map.save(std::path::Path::new(&out)).unwrap();
}

// ---------------------------------------------------------------------------
// Wall tool trim
// ---------------------------------------------------------------------------

mod wall_trim {
    use crate::building::wall_box;
    use crate::map::{Kind, Map, Material, Object};
    use crate::trim::{wall_joins, wall_trim_pieces};
    use glam::Vec3;

    fn corners(o: &Object) -> Vec<Vec3> {
        let Kind::Brush { size, .. } = o.kind else { panic!() };
        let h = size * 0.5;
        (0..8).map(|i| o.to_world(Vec3::new(if i & 1 != 0 { h.x } else { -h.x }, if i & 2 != 0 { h.y } else { -h.y }, if i & 4 != 0 { h.z } else { -h.z }))).collect()
    }

    fn bounds(o: &Object) -> (Vec3, Vec3) {
        corners(o).iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)))
    }

    #[test]
    fn free_wall_gets_flush_strips() {
        // a wall along X from (0,0,0) to (20,0,0): 1 thick, 12 tall, on y = 2
        let mut w = wall_box(Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0), 1.0, 12.0, 2.0, [200; 3], Material::Concrete).unwrap();
        w.name = "Wall_1".into();
        let (h, d) = (0.8, 0.25);
        let t = wall_trim_pieces(&w, [false, false], h, d, true, true, [1, 2, 3]);
        assert_eq!(t.len(), 4, "baseboard + crown, both sides");
        for p in &t {
            let (mn, mx) = bounds(p);
            assert!((mn.x - 0.0).abs() < 1e-4 && (mx.x - 20.0).abs() < 1e-4, "{}: as long as the wall, no overhang ({mn} {mx})", p.name);
            let side_a = mn.z > 0.0;
            if side_a {
                assert!((mn.z - 0.5).abs() < 1e-4 && (mx.z - 0.75).abs() < 1e-4, "{}: on the face, d deep", p.name);
            } else {
                assert!((mx.z + 0.5).abs() < 1e-4 && (mn.z + 0.75).abs() < 1e-4, "{}", p.name);
            }
            if p.name.contains("baseboard") {
                assert!((mn.y - 2.0).abs() < 1e-4 && (mx.y - 2.8).abs() < 1e-4, "baseboard sits on the floor: {mn} {mx}");
            } else {
                assert!((mx.y - 14.0).abs() < 1e-4 && (mn.y - 13.2).abs() < 1e-4, "crown at the top: {mn} {mx}");
            }
            assert!(p.name.starts_with("Trim Wall_1 "), "doors cut pieces named Trim…: {}", p.name);
            assert_eq!(p.color, [1, 2, 3]);
        }
        // nothing picked: nothing made; a huge trim can't be taller than ~half the wall
        assert!(wall_trim_pieces(&w, [false; 2], h, d, false, false, [0; 3]).is_empty());
        let big = wall_trim_pieces(&w, [false; 2], 100.0, d, true, false, [0; 3]);
        let Kind::Brush { size, .. } = big[0].kind else { panic!() };
        assert!(size.y <= 12.0 * 0.45 + 1e-4);
    }

    #[test]
    fn rotated_wall_strips_follow_it() {
        let a = Vec3::new(3.0, 0.0, -4.0);
        let b = a + Vec3::new(10.0, 0.0, 10.0);
        let mut w = wall_box(a, b, 1.0, 10.0, 0.0, [200; 3], Material::Concrete).unwrap();
        w.name = "Wall_2".into();
        let t = wall_trim_pieces(&w, [false, false], 0.8, 0.25, true, false, [9; 3]);
        assert_eq!(t.len(), 2);
        let dir = (b - a).normalize();
        let side = Vec3::new(-dir.z, 0.0, dir.x);
        for p in &t {
            assert!((p.rot.y - w.rot.y).abs() < 1e-4);
            // the strip's center is beside the wall's center line, half a wall + half a strip out
            let rel = p.pos - Vec3::new(w.pos.x, p.pos.y, w.pos.z);
            assert!((rel.dot(side).abs() - (0.5 + 0.125)).abs() < 1e-3, "{}: {}", p.name, rel.dot(side));
            assert!(rel.dot(dir).abs() < 1e-3, "centered along the wall");
        }
    }

    #[test]
    fn corners_join_and_neighbours_update() {
        let mut map = Map::default();
        let mut w1 = wall_box(Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0), 1.0, 12.0, 0.0, [200; 3], Material::Concrete).unwrap();
        w1.name = "Wall_1".into();
        let id1 = map.add(w1);
        let w1 = map.get(id1).unwrap().clone();
        assert_eq!(wall_joins(&map, &w1), [false, false]);
        let mut w2 = wall_box(Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 15.0), 1.0, 12.0, 0.0, [200; 3], Material::Concrete).unwrap();
        w2.name = "Wall_2".into();
        let id2 = map.add(w2);
        let (w1, w2) = (map.get(id1).unwrap().clone(), map.get(id2).unwrap().clone());
        // which end of each wall is at the corner (20, 0)
        let j1 = wall_joins(&map, &w1);
        let j2 = wall_joins(&map, &w2);
        assert_eq!(j1.iter().filter(|x| **x).count(), 1);
        assert_eq!(j2.iter().filter(|x| **x).count(), 1);
        let t1 = wall_trim_pieces(&w1, j1, 0.8, 0.25, true, false, [0; 3]);
        for p in &t1 {
            let (mn, mx) = bounds(p);
            assert!((mn.x - 0.0).abs() < 1e-4, "free end stays flush");
            assert!((mx.x - (20.0 + 0.5 + 0.25)).abs() < 1e-4, "corner end runs past to meet the other wall's strip: {mx}");
        }
        // the outside strips of the two walls meet exactly at the outside corner
        let t2 = wall_trim_pieces(&w2, j2, 0.8, 0.25, true, false, [0; 3]);
        let out1 = t1.iter().map(bounds).max_by(|a, b| a.1.x.total_cmp(&b.1.x)).unwrap();
        let out2 = t2.iter().map(bounds).min_by(|a, b| a.0.z.total_cmp(&b.0.z)).unwrap();
        assert!((out1.1.x - out2.1.x).abs() < 1e-4 && (out1.0.z - out2.0.z).abs() < 1e-4, "outside corner closed: {out1:?} {out2:?}");
    }

    #[test]
    fn wall_trim_settings_are_saved() {
        let mut s = crate::settings::Settings::default();
        assert!(!s.wall_trim, "off unless turned on");
        s.wall_trim = true;
        s.wall_trim_crown = true;
        let text = serde_json::to_string(&s).unwrap();
        let back: crate::settings::Settings = serde_json::from_str(&text).unwrap();
        assert!(back.wall_trim && back.wall_trim_crown && back.wall_trim_baseboard);
        // settings saved by older versions (no such fields) still load
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        for k in ["wall_trim", "wall_trim_baseboard", "wall_trim_crown"] {
            v.as_object_mut().unwrap().remove(k);
        }
        let old: crate::settings::Settings = serde_json::from_value(v).unwrap();
        assert!(!old.wall_trim);
    }

    #[test]
    fn doors_cut_wall_trim() {
        use crate::building::{opening_reach, trim_hole};
        use crate::map::Hole;
        let mut w = wall_box(Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0), 1.0, 12.0, 0.0, [200; 3], Material::Concrete).unwrap();
        w.name = "Wall_1".into();
        let t = wall_trim_pieces(&w, [false; 2], 0.8, 0.25, true, false, [0; 3]);
        // a door 4 wide in the middle, floor to 8 high (wall-local)
        let door = Hole { min: Vec3::new(-2.0, -6.0, -1.0), max: Vec3::new(2.0, 2.0, 1.0) };
        let c = opening_reach(&w, &door, 1.25);
        for p in &t {
            assert!(trim_hole(p, &c).is_some(), "{} is cut by the door", p.name);
        }
        let _ = Kind::Target {};
        let _: Option<Object> = None;
    }
}

/// Times every step of a real Sketchfab download (token from ANVIL_SF_TOKEN,
/// model ids from ANVIL_SF_UIDS): the API call, the download (GLB and the
/// zipped glTF), unzipping, parsing and decoding the textures.
#[test]
#[ignore]
fn sketchfab_profile() {
    use crate::plugin_web as w;
    use std::time::Instant;
    let token = crate::secure::unprotect(&std::env::var("ANVIL_SF_TOKEN").unwrap()).expect("token decrypts");
    let uids: Vec<String> = std::env::var("ANVIL_SF_UIDS").unwrap().split(',').map(|s| s.to_string()).collect();
    let hosts: Vec<String> = ["api.sketchfab.com", "media.sketchfab.com", "sketchfab.com", "sketchfab-prod-media.s3.amazonaws.com"].iter().map(|s| s.to_string()).collect();
    let dir = out_dir("sf_profile");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for uid in uids {
        let t = Instant::now();
        let api = format!("https://api.sketchfab.com/v3/models/{uid}/download");
        let info =
            w::http_get(&api, &[("Authorization".into(), format!("Token {token}"))], &hosts).or_else(|_| w::http_get(&api, &[("Authorization".into(), format!("Bearer {token}"))], &hosts)).unwrap();
        let t_api = t.elapsed();
        let v: serde_json::Value = serde_json::from_str(&info).unwrap();
        for kind in ["glb", "gltf"] {
            let Some(url) = v[kind]["url"].as_str() else {
                eprintln!("{uid}: no {kind}");
                continue;
            };
            let name = format!("{uid}.{}", if kind == "glb" { "glb" } else { "zip" });
            let t = Instant::now();
            let id = w::start_download(url.to_string(), &name, Vec::new(), hosts.clone(), dir.clone());
            loop {
                let (s, _, _) = w::job(id);
                if s == "done" || s.starts_with("error") {
                    assert_eq!(s, "done");
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let t_dl = t.elapsed();
            let path = dir.join(&name);
            let mb = std::fs::metadata(&path).unwrap().len() as f64 / 1e6;
            let t = Instant::now();
            let model = if kind == "gltf" {
                let out = w::unzip_in(&path, &dir).unwrap();
                w::find_files(std::path::Path::new(&out), "gltf", &dir)[0].clone()
            } else {
                path.to_string_lossy().to_string()
            };
            let t_unzip = t.elapsed();
            let t = Instant::now();
            let m = crate::mesh::load_model(&model).unwrap();
            let t_parse = t.elapsed();
            let t = Instant::now();
            let mut n = 0;
            for img in m.materials.iter().chain(&m.material_normals).filter(|s| !s.is_empty()) {
                assert!(crate::texture::load(img, 1024).is_some(), "{img} decodes");
                n += 1;
            }
            let t_tex = t.elapsed();
            eprintln!(
                "{uid} {kind}: api {:?}, download {mb:.1} MB in {:?} ({:.1} MB/s), unzip {:?}, parse {:?} ({} tris), {n} textures decoded in {:?}",
                t_api,
                t_dl,
                mb / t_dl.as_secs_f64().max(1e-3),
                t_unzip,
                t_parse,
                m.tris.len(),
                t_tex
            );
        }
    }
}

/// The outside playtest's starts: every spawn pad, feet on its top, facing
/// the pad's own way (its -Z, as Anvil's playtest has it), in meters; a map
/// without pads starts on top of what's under its middle.
#[test]
fn play_export_starts_follow_spawn_pads() {
    use crate::map::{Kind, Map, Material, Object, Shape};
    let k = 0.28;
    let mut map = Map::default();
    map.add(Object::brush(Shape::Box, Vec3::new(40.0, 1.0, 40.0), Vec3::new(0.0, -0.5, 0.0), [200; 3], Material::Concrete));
    let mut a = Object::new(Kind::Spawn { size: Vec3::new(6.0, 0.2, 6.0) }, Vec3::new(10.0, 0.1, -4.0), [0, 255, 0], Material::Plastic);
    a.rot.y = 90.0;
    map.add(a.clone());
    let mut b = a.clone();
    b.pos = Vec3::new(-8.0, 3.1, 2.0);
    b.rot.y = 225.0;
    map.add(b.clone());
    let mut cache = crate::mesh::ModelCache::default();
    let gl: serde_json::Value = serde_json::from_slice(&crate::play_export::collision_gltf(&map, &mut cache, k, true)).unwrap();
    let nodes = gl["nodes"].as_array().unwrap();
    let node = |name: &str| nodes.iter().find(|n| n["name"] == name).unwrap_or_else(|| panic!("{name}"));
    for (name, pad) in [("start anvil", &a), ("start anvil 2", &b)] {
        let n = node(name);
        let t: Vec<f32> = n["translation"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect();
        let feet = Vec3::new(t[0], t[1], t[2]);
        assert!((feet - (pad.pos + Vec3::Y * 0.1) * k).length() < 1e-4, "{name}: feet on the pad's top, in meters: {feet}");
        let r: Vec<f32> = n["rotation"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect();
        let q = glam::Quat::from_xyzw(r[0], r[1], r[2], r[3]);
        let looks = q * Vec3::NEG_Z;
        let pad_ahead = pad.rotation() * Vec3::NEG_Z;
        assert!((looks - pad_ahead).length() < 1e-4, "{name}: looks the pad's way {pad_ahead}, not {looks}");
        // and that's the way Anvil's own playtest faces you there (yaw = -rot.y)
        let yaw = -pad.rot.y.to_radians();
        assert!((Vec3::new(yaw.sin(), 0.0, -yaw.cos()) - pad_ahead).length() < 1e-4);
    }
    // no pads: on top of the floor under the middle
    let mut bare = Map::default();
    bare.add(Object::brush(Shape::Box, Vec3::new(40.0, 2.0, 40.0), Vec3::new(5.0, 1.0, 5.0), [200; 3], Material::Concrete));
    let gl: serde_json::Value = serde_json::from_slice(&crate::play_export::collision_gltf(&bare, &mut cache, k, true)).unwrap();
    let s = gl["nodes"].as_array().unwrap().iter().find(|n| n["name"] == "start anvil").unwrap().clone();
    let t: Vec<f32> = s["translation"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect();
    assert!((t[1] - 2.0 * k).abs() < 1e-4 && (t[0] - 5.0 * k).abs() < 1e-4, "on the floor's top, over its middle: {t:?}");
}

// ---------------------------------------------------------------------------
// Whole-editor frame benchmark (headless): the real UI, outliner, inspector,
// four views and the software renderer, on big maps.
// ---------------------------------------------------------------------------

/// Runs `n` editor frames, returns (median ms, worst ms).
fn editor_frames(app: &mut crate::app::AnvilApp, ctx: &eframe::egui::Context, n: usize, mut each: impl FnMut(&mut crate::app::AnvilApp, usize)) -> (f64, f64) {
    use eframe::egui;
    let mut times = Vec::with_capacity(n);
    for i in 0..n {
        each(app, i);
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0))), ..Default::default() };
        let t = std::time::Instant::now();
        let out = ctx.run(raw, |ctx| app.frame(ctx));
        let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let worst = times.iter().cloned().fold(0.0, f64::max);
    times.sort_by(|a, b| a.total_cmp(b));
    (times[times.len() / 2], worst)
}

fn busy_map(n: usize) -> Map {
    let dir = out_dir("uibench");
    let png = dir.join("brick.png");
    image::RgbaImage::from_fn(256, 256, |x, y| image::Rgba([(x % 64 * 4) as u8, (y % 64 * 4) as u8, 120, 255])).save(&png).unwrap();
    let mut map = Map::default();
    let tex = map.add_texture(TextureDef::new("brick".into(), png.to_string_lossy().to_string()));
    let f = map.add_folder("Blocks", None);
    let side = (n as f32).sqrt().ceil() as usize;
    for i in 0..n {
        let (x, z) = ((i % side) as f32 * 6.0, (i / side) as f32 * 6.0);
        let mut o = Object::brush(if i % 7 == 0 { Shape::Cylinder } else { Shape::Box }, Vec3::new(4.0, 2.0 + (i % 5) as f32, 4.0), Vec3::new(x, 1.0, z), [200, 180, 160], Material::Brick);
        o.texture = (i % 3 == 0).then_some(tex);
        o.folder = (i % 2 == 0).then_some(f);
        map.add(o);
    }
    for i in 0..30 {
        let mut l = Object::new(Kind::Light { range: 24.0, brightness: 2.0 }, Vec3::new(i as f32 * 20.0, 8.0, 40.0), [255, 230, 200], Material::Neon);
        l.collide = false;
        map.add(l);
    }
    map
}

/// Prints frame times for the editor on big maps. ANVIL_UIBENCH_BSP adds a
/// real Source map.
#[test]
#[ignore]
fn bench_editor_frames() {
    use eframe::egui;
    let ctx = egui::Context::default();
    let mut maps: Vec<(String, Map)> = vec![("3000 objects".into(), busy_map(3000))];
    if let Ok(p) = std::env::var("ANVIL_UIBENCH_BSP") {
        let bsp = crate::bsp::Bsp::parse(&std::fs::read(&p).unwrap()).unwrap();
        let content = crate::mount::Layered { files: &bsp.pak, dirs: Vec::new(), base: None };
        let opts = crate::bsp::Options { scale: 0.07, spawn_size: Vec3::new(6.0, 0.2, 6.0), props: false };
        let imp = crate::bsp::import_parsed(&bsp, "town", &content, &opts, &|_| {}).unwrap();
        let mut m = Map::default();
        crate::bsp::apply(&mut m, imp);
        maps.push(("BSP town".into(), m));
    }
    for (name, map) in maps {
        let mut app = crate::app::AnvilApp::with_context(&ctx);
        app.map = map;
        app.selection.clear();
        // warm up (scene build, textures, first render)
        editor_frames(&mut app, &ctx, 5, |_, _| {});
        let (idle, idle_w) = editor_frames(&mut app, &ctx, 30, |_, _| {});
        let (orbit, orbit_w) = editor_frames(&mut app, &ctx, 30, |a, i| a.cam.yaw = i as f32 * 0.03);
        let all: Vec<u64> = app.map.objects.iter().map(|o| o.id).collect();
        let (sel, sel_w) = editor_frames(&mut app, &ctx, 30, |a, i| {
            a.selection = all.clone();
            a.cam.yaw = 1.0 + i as f32 * 0.0;
        });
        app.selection = vec![all[all.len() / 2]];
        let (one, one_w) = editor_frames(&mut app, &ctx, 30, |_, _| {});
        eprintln!("{name}: idle {idle:.1} ms (worst {idle_w:.1}) | orbiting {orbit:.1} ({orbit_w:.1}) | all selected {sel:.1} ({sel_w:.1}) | one selected {one:.1} ({one_w:.1})");
    }
}

// ---------------------------------------------------------------------------
// Object list (outliner) and per-frame caching
// ---------------------------------------------------------------------------

mod outliner_rows {
    use crate::map::{Kind, Map, Material, Object};
    use crate::outliner::{ancestors, order, rows, Row, RowKind};
    use glam::Vec3;
    use std::collections::HashSet;

    fn obj(map: &mut Map, name: &str, folder: Option<u64>) -> u64 {
        let mut o = Object::new(Kind::Target {}, Vec3::ZERO, [0; 3], Material::Plastic);
        o.name = name.into();
        o.folder = folder;
        map.add(o)
    }

    /// Building (Walls (w1, w2), door), a, b — and a folder whose parent was deleted.
    fn sample() -> (Map, [u64; 8]) {
        let mut m = Map::default();
        let a = obj(&mut m, "Rock A", None);
        let building = m.add_folder("Building", None);
        let walls = m.add_folder("Walls", Some(building));
        let w1 = obj(&mut m, "Wall 1", Some(walls));
        let door = obj(&mut m, "Door", Some(building));
        let w2 = obj(&mut m, "Wall 2", Some(walls));
        let b = obj(&mut m, "Lamp", None);
        let orphan = m.add_folder("Orphan", Some(999_999));
        (m, [a, building, walls, w1, door, w2, b, orphan])
    }

    #[test]
    fn rows_nest_folders_then_objects() {
        let (m, [a, building, walls, w1, door, w2, b, orphan]) = sample();
        let r = rows(&m, &HashSet::new(), "");
        let f = |id, count, depth| Row { kind: RowKind::Folder { id, count }, depth };
        let o = |id, depth| Row { kind: RowKind::Object(id), depth };
        assert_eq!(r, vec![f(building, 3, 0), f(walls, 2, 1), o(w1, 2), o(w2, 2), o(door, 1), f(orphan, 0, 0), o(a, 0), o(b, 0)], "a folder whose parent is gone shows at the top");
        // the order selection ranges use: same, collapsed or not
        assert_eq!(order(&m), vec![w1, w2, door, a, b]);
        // collapsing hides contents but keeps counts
        let closed: HashSet<u64> = [walls].into();
        assert_eq!(rows(&m, &closed, ""), vec![f(building, 3, 0), f(walls, 2, 1), o(door, 1), f(orphan, 0, 0), o(a, 0), o(b, 0)]);
        let closed: HashSet<u64> = [building].into();
        assert_eq!(rows(&m, &closed, "").len(), 4);
        assert_eq!(ancestors(&m, w1), vec![walls, building]);
        assert!(ancestors(&m, a).is_empty());
    }

    #[test]
    fn search_finds_by_name_or_type_any_case() {
        let (m, [_, _, _, w1, _, w2, _, _]) = sample();
        let ids = |r: Vec<Row>| r.into_iter().map(|r| r.kind).collect::<Vec<_>>();
        assert_eq!(ids(rows(&m, &HashSet::new(), "  wALL ")), vec![RowKind::Object(w1), RowKind::Object(w2)]);
        assert_eq!(rows(&m, &HashSet::new(), "target").len(), 5, "by type");
        assert!(rows(&m, &HashSet::new(), "nothing like this").is_empty());
    }

    #[test]
    fn folder_loops_dont_hang() {
        let mut m = Map::default();
        let x = m.add_folder("X", None);
        let y = m.add_folder("Y", Some(x));
        m.folders.iter_mut().find(|f| f.id == x).unwrap().parent = Some(y); // X in Y in X
        let o = obj(&mut m, "inside", Some(y));
        let r = rows(&m, &HashSet::new(), "");
        assert!(r.len() <= 3, "{r:?}");
        let _ = order(&m);
        assert!(ancestors(&m, o).len() <= 2);
    }

    #[test]
    fn rows_for_big_maps_are_fast() {
        let mut m = Map::default();
        let f = m.add_folder("F", None);
        for i in 0..20_000 {
            obj(&mut m, &format!("o{i}"), (i % 2 == 0).then_some(f));
        }
        let t = std::time::Instant::now();
        let r = rows(&m, &HashSet::new(), "");
        assert_eq!(r.len(), 20_001);
        assert!(t.elapsed().as_millis() < 200, "{:?}", t.elapsed());
    }
}

/// The editor's own frame runs headless on a big map, every panel drawn,
/// and selecting everything doesn't explode (the old list was O(n²)).
#[test]
fn editor_frame_with_big_selection() {
    use eframe::egui;
    let ctx = egui::Context::default();
    let mut app = crate::app::AnvilApp::with_context(&ctx);
    app.map = busy_map(1500);
    app.selection = app.map.objects.iter().map(|o| o.id).collect();
    let raw = || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0))), ..Default::default() };
    for _ in 0..3 {
        let _ = ctx.run(raw(), |ctx| app.frame(ctx));
    }
    let t = std::time::Instant::now();
    for _ in 0..5 {
        let _ = ctx.run(raw(), |ctx| app.frame(ctx));
    }
    let per = t.elapsed().as_secs_f64() * 1000.0 / 5.0;
    assert!(per < 400.0, "{per:.0} ms per frame");
    assert_eq!(app.selection.len(), app.map.objects.len(), "drawing never changes the selection");
}

/// Picking copies of the selection keeps its order and skips missing ids.
#[test]
fn selected_objects_in_selection_order() {
    let ctx = eframe::egui::Context::default();
    let mut app = crate::app::AnvilApp::with_context(&ctx);
    let ids: Vec<u64> = (0..5).map(|i| app.map.add(Object::brush(Shape::Box, Vec3::ONE, Vec3::X * i as f32, [0; 3], Material::Plastic))).collect();
    app.selection = vec![ids[3], 999, ids[0], ids[4]];
    let got: Vec<u64> = app.selected_objects().iter().map(|o| o.id).collect();
    assert_eq!(got, vec![ids[3], ids[0], ids[4]]);
}

/// The 3D scene cache notices every texture change that shows, and only those.
#[test]
fn scene_cache_follows_texture_changes() {
    let dir = out_dir("scene_cache_tex");
    for (n, c) in [("a.png", 10u8), ("b.png", 200)] {
        image::RgbaImage::from_pixel(4, 4, image::Rgba([c, c, c, 255])).save(dir.join(n)).unwrap();
    }
    let mut map = Map::default();
    let t = map.add_texture(TextureDef::new("t".into(), dir.join("a.png").to_string_lossy().to_string()));
    let mut o = Object::brush(Shape::Box, Vec3::ONE, Vec3::ZERO, [0; 3], Material::Plastic);
    o.texture = Some(t);
    map.add(o);
    let mut cache = crate::mesh::SceneCache::default();
    let mut models = ModelCache::default();
    let first = cache.build(&map, &mut models);
    let same = cache.build(&map, &mut models);
    assert!(std::sync::Arc::ptr_eq(&first[0], &same[0]), "nothing changed: reused");
    for change in 0..5 {
        let tex = &mut map.textures[0];
        match change {
            0 => tex.image = dir.join("b.png").to_string_lossy().to_string(),
            1 => tex.scale.x *= 2.0,
            2 => tex.offset.y += 1.0,
            3 => tex.alpha = 1,
            _ => tex.metallic = true,
        }
        let before = cache.build(&map, &mut models);
        let _ = before;
    }
    let a = cache.build(&map, &mut models);
    map.textures[0].scale.y = 9.0;
    let b = cache.build(&map, &mut models);
    assert!(!std::sync::Arc::ptr_eq(&a[0], &b[0]), "a tiling change rebuilds it");
    map.textures[0].name = "renamed".into();
    let c = cache.build(&map, &mut models);
    assert!(std::sync::Arc::ptr_eq(&b[0], &c[0]), "a name change doesn't");
}

/// Saving is all or nothing: a save that fails halfway leaves the last good
/// file untouched (and no temporary file), and manual saves keep a .bak.
#[test]
fn saves_are_all_or_nothing() {
    use std::io::Write;
    let d = out_dir("atomic_save");
    let p = d.join("map.anvil");
    let mut map = Map::default();
    map.add(Object::brush(Shape::Box, Vec3::ONE, Vec3::ZERO, [1, 2, 3], Material::Plastic));
    map.save(&p).unwrap();
    let good = std::fs::read(&p).unwrap();
    // a save that dies halfway (disk full, crash): the good map is still there
    let r = crate::fsx::write_atomic_with(&p, |f| {
        f.write_all(b"{\"version\":2,\"name\":\"half")?;
        Err(std::io::Error::other("disk full"))
    });
    assert!(r.is_err());
    assert_eq!(std::fs::read(&p).unwrap(), good, "old file intact");
    assert!(Map::load(&p).is_ok());
    let leftovers: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| n.contains("saving")).collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    // a good save replaces it, and the backup holds the previous one
    crate::fsx::keep_backup(&p).unwrap();
    map.add(Object::brush(Shape::Box, Vec3::ONE, Vec3::X * 5.0, [1, 2, 3], Material::Plastic));
    map.save(&p).unwrap();
    assert_eq!(Map::load(&p).unwrap().objects.len(), 2);
    assert_eq!(Map::load(&d.join("map.anvil.bak")).unwrap().objects.len(), 1);
}

/// A plugin that tries to build a gigantic string or list gets an error
/// (logged), and the editor carries on.
#[test]
fn runaway_plugins_hit_memory_limits() {
    let mut host = crate::plugins::PluginHost::new();
    let file = "zz_runaway_test.rhai";
    let path = host.dir.join(file);
    let src = "fn info() { #{ name: \"Runaway test\", kind: \"command\", description: \"x\" } }\nfn run() { let s = \"0123456789abcdef\"; loop { s += s; } }\nfn grow() { let a = []; loop { a.push(1); a += a; } }\n";
    std::fs::write(&path, src).unwrap();
    host.reload();
    let key = host.pending.iter().find(|p| p.file == file).map(|p| p.key.clone()).expect("asks first");
    host.approve(&key);
    host.reload();
    let idx = host.plugins.iter().position(|p| p.file == file).expect("loads");
    let before = host.log.len();
    let t = std::time::Instant::now();
    let _ = host.run_command(idx, &Map::default(), &ModelCache::default(), &[], 1.0, HashMap::new());
    assert!(t.elapsed().as_secs() < 10, "stopped quickly");
    let log = host.log[before..].join("\n");
    assert!(log.to_lowercase().contains("length") || log.to_lowercase().contains("size") || log.contains("too"), "the plugin's error is logged: {log}");
    let _ = std::fs::remove_file(&path);
}

// ---------------------------------------------------------------------------
// Broken files never crash Anvil (a panic is a crash in the shipped build)
// ---------------------------------------------------------------------------

/// Randomly damaged copies of `good`: flipped bytes, cut short, grown.
fn damaged(good: &[u8], rounds: usize, seed: u64) -> Vec<Vec<u8>> {
    let mut s = seed | 1;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let mut out = Vec::new();
    for r in 0..rounds {
        let mut b = good.to_vec();
        match r % 4 {
            0 => b.truncate((next() as usize) % good.len().max(1)),
            1 => b.extend((0..(next() % 64)).map(|_| next() as u8)),
            _ => {}
        }
        for _ in 0..1 + r % 12 {
            if b.is_empty() {
                break;
            }
            let i = (next() as usize) % b.len();
            b[i] = next() as u8;
        }
        out.push(b);
    }
    out
}

#[test]
fn damaged_files_are_errors_not_crashes() {
    let dir = out_dir("fuzz_files");
    let mut models = ModelCache::default();
    // a model in each format Anvil reads
    let mut cube = Map::default();
    cube.add(Object::brush(Shape::Box, Vec3::splat(2.0), Vec3::ZERO, [200; 3], Material::Wood));
    let glb = crate::blender_export::scene_glb(&cube, &mut models, 1.0);
    let obj = "mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvn 0 0 1\nusemtl a\nf 1/1/1 2/2/1 3/3/1\nf 1/1/1 3/3/1 4/1/1\n";
    std::fs::write(dir.join("m.mtl"), "newmtl a\nKd 1 1 1\nmap_Kd t.png\nmap_d t.png\n").unwrap();
    let mut stl = vec![0u8; 80];
    stl.extend(1u32.to_le_bytes());
    for f in [0.0f32, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        stl.extend(f.to_le_bytes());
    }
    stl.extend([0, 0]);
    let tri: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    std::fs::write(dir.join("scene.bin"), &tri).unwrap();
    let gltf = serde_json::json!({
        "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0, "children": [0] }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" }, { "bufferView": 0, "componentType": 5123, "count": 3, "type": "SCALAR" }],
        "bufferViews": [{ "buffer": 0, "byteLength": 36 }], "buffers": [{ "uri": "scene.bin", "byteLength": 36 }]
    })
    .to_string();
    let cases: Vec<(&str, Vec<u8>)> = vec![("m.glb", glb), ("m.obj", obj.as_bytes().to_vec()), ("m.stl", stl), ("m.gltf", gltf.into_bytes())];
    for (name, good) in &cases {
        let p = dir.join(name);
        std::fs::write(&p, good).unwrap();
        assert!(crate::mesh::load_model(&p.to_string_lossy()).is_ok(), "{name} loads as made");
        for (i, bad) in damaged(good, 300, 0x51ed_2701 ^ name.len() as u64).into_iter().enumerate() {
            std::fs::write(&p, &bad).unwrap();
            let _ = crate::mesh::load_model(&p.to_string_lossy());
            let _ = i;
        }
    }
    // Source textures and materials
    let vtf = bsp_import::tiny_vtf(4, 4);
    assert!(crate::source::decode_vtf(&vtf, 1024).is_ok());
    for bad in damaged(&vtf, 400, 7) {
        let _ = crate::source::decode_vtf(&bad, 1024);
    }
    let vmt = b"\"VertexLitGeneric\"\n{\n\t\"$basetexture\" \"a/b\"\n\t\"$alphatest\" \"1\"\n\tproxies { Sine { resultVar \"$alpha\" } }\n}\n".to_vec();
    for bad in damaged(&vmt, 300, 11) {
        let _ = crate::source::parse_vmt(&String::from_utf8_lossy(&bad));
    }
    // archives: GMA and VPK headers that lie about sizes and counts
    for (name, magic) in [("x.gma", b"GMAD".to_vec()), ("x_dir.vpk", 0x55aa_1234u32.to_le_bytes().to_vec())] {
        let mut good = magic.clone();
        good.extend((0..256u32).map(|i| (i * 7) as u8));
        let p = dir.join(name);
        for bad in damaged(&good, 200, 13) {
            std::fs::write(&p, &bad).unwrap();
            if name.ends_with(".gma") {
                let _ = crate::source::Gma::open(&p);
            } else {
                let _ = crate::source::Vpk::open(&p);
            }
        }
    }
    // models (MDL / VVD / VTX): garbage behind each name
    for (i, bad) in damaged(&[b"IDST".as_slice(), &[0u8; 400]].concat(), 200, 17).into_iter().enumerate() {
        let read = |r: &str| -> Option<Vec<u8>> {
            if r.ends_with(".mdl") {
                Some(bad.clone())
            } else {
                Some(bad.iter().rev().cloned().collect())
            }
        };
        let _ = crate::source::load_mdl(&read, "models/x.mdl");
        let _ = i;
    }
    // maps: a broken .anvil is an error message
    let mut m = Map::default();
    m.add(Object::brush(Shape::Box, Vec3::ONE, Vec3::ZERO, [1, 2, 3], Material::Plastic));
    let p = dir.join("m.anvil");
    m.save(&p).unwrap();
    let good = std::fs::read(&p).unwrap();
    for bad in damaged(&good, 300, 19) {
        std::fs::write(&p, &bad).unwrap();
        let _ = Map::load(&p);
    }
}

// ---------------------------------------------------------------------------
// Enhanced preview: baked lighting and post-processing
// ---------------------------------------------------------------------------

mod enhanced {
    use crate::bake::{bake, Bake, BakeInput, BakeQuality, BakeState, Baker, Sample};
    use crate::lighting::{sun_dir, PointLight};
    use crate::map::{Map, Material, Object, Shape};
    use crate::mesh::{build_scene, ModelCache, WorldMesh};
    use crate::postfx::{self, PostFx};
    use glam::Vec3;
    use std::sync::atomic::{AtomicBool, AtomicU32};
    use std::sync::Arc;

    /// A 60 x 60 floor (top at y = 0) with a 12-high wall along z at x = 0.
    fn walled() -> Map {
        let mut m = Map::default();
        m.add(Object::brush(Shape::Box, Vec3::new(60.0, 1.0, 60.0), Vec3::new(0.0, -0.5, 0.0), [200, 200, 200], Material::Concrete));
        m.add(Object::brush(Shape::Box, Vec3::new(1.0, 12.0, 40.0), Vec3::new(0.0, 6.0, 0.0), [200, 200, 200], Material::Concrete));
        m
    }

    fn lamp() -> PointLight {
        PointLight { pos: Vec3::new(6.0, 3.0, 0.0), range: 20.0, brightness: 1.0, color: [1.0, 1.0, 1.0] }
    }

    /// Sun from -X, 40 degrees up: the wall's shadow falls on the +X side.
    fn input(scene: Vec<Arc<WorldMesh>>, lights: Vec<PointLight>, bounce: f32) -> BakeInput {
        BakeInput { scene, sun: sun_dir(-90.0, 40.0), sun_strength: 0.62, lights, quality: BakeQuality { texel: 1.0, max_samples: 400_000, rays: 16, sun_rays: 1, bounce } }
    }

    fn run(inp: &BakeInput) -> Bake {
        bake(inp, &AtomicU32::new(0), &AtomicBool::new(false)).expect("bake")
    }

    /// The baked light on the floor's top face at (x, z).
    fn floor_at(b: &Bake, floor: &Arc<WorldMesh>, x: f32, z: f32) -> Sample {
        let mb = b.get(floor).expect("floor is baked");
        for (ti, t) in floor.mesh.tris.iter().enumerate() {
            let (a, p1, p2) = (floor.pos[t[0] as usize], floor.pos[t[1] as usize], floor.pos[t[2] as usize]);
            let n = (p1 - a).cross(p2 - a).normalize();
            if n.y < 0.9 || a.y.abs() > 0.01 {
                continue;
            }
            // solve (x, z) = a + (p1 - a) * b1 + (p2 - a) * b2 in the floor plane
            let (e1, e2, d) = (p1 - a, p2 - a, Vec3::new(x, 0.0, z) - a);
            let det = e1.x * e2.z - e1.z * e2.x;
            let b1 = (d.x * e2.z - d.z * e2.x) / det;
            let b2 = (e1.x * d.z - e1.z * d.x) / det;
            if b1 >= -1e-4 && b2 >= -1e-4 && b1 + b2 <= 1.0 + 1e-4 {
                return mb.at(ti, b1, b2).expect("sample");
            }
        }
        panic!("no floor at {x}, {z}");
    }

    #[test]
    fn sun_shadows_cover_the_whole_map() {
        let scene = build_scene(&walled(), &mut ModelCache::default());
        let b = run(&input(scene.clone(), vec![], 0.0));
        let f = &scene[0];
        assert!(floor_at(&b, f, -10.0, 5.0).sun > 0.95, "open floor on the sun side is lit");
        assert!(floor_at(&b, f, 5.0, 5.0).sun < 0.05, "behind the wall is in its shadow");
        assert!(floor_at(&b, f, 25.0, 5.0).sun > 0.95, "past the shadow's end is lit again");
        assert!(floor_at(&b, f, 5.0, 26.0).sun > 0.95, "beside the wall's end is lit");
    }

    #[test]
    fn walls_block_point_lights() {
        let scene = build_scene(&walled(), &mut ModelCache::default());
        let b = run(&input(scene.clone(), vec![lamp()], 0.0));
        let f = &scene[0];
        let front = floor_at(&b, f, 3.0, 3.0).extra[0];
        let behind = floor_at(&b, f, -3.0, 3.0).extra[0];
        assert!(front > 0.2, "the lamp lights the floor in front of it ({front})");
        assert!(behind < 0.02, "the wall shades the floor behind it ({behind})");
        // the live view has no point-light shadows: the same spot gets light there
        let live = crate::lighting::light_at(
            &crate::lighting::Lighting { on: true, lights: vec![lamp()], sun_strength: 0.0, ambient: 0.0, ..Default::default() },
            None,
            Vec3::new(-3.0, 0.0, 3.0),
            Vec3::Y,
            false,
            1,
        );
        assert!(live[0] > 0.08, "the live view leaks light through ({})", live[0]);
    }

    #[test]
    fn corners_get_ambient_occlusion_and_bounce_light() {
        let scene = build_scene(&walled(), &mut ModelCache::default());
        let f = &scene[0];
        let b = run(&input(scene.clone(), vec![], 0.8));
        let corner = floor_at(&b, f, -0.9, 5.0);
        let open = floor_at(&b, f, -22.0, 5.0);
        assert!(open.sky > 0.9, "open floor sees the sky ({})", open.sky);
        assert!(corner.sky < open.sky - 0.1, "the floor by the wall is darker ({} vs {})", corner.sky, open.sky);
        // the sunlit side of the wall bounces light onto the floor in front of it
        let near_wall = floor_at(&b, f, -2.0, 5.0).extra[0];
        assert!(near_wall > 0.01, "bounce light from the sunlit wall ({near_wall})");
        let none = run(&input(scene.clone(), vec![], 0.0));
        assert_eq!(floor_at(&none, f, -2.0, 5.0).extra, [0.0; 3], "no bounce asked for, none added");
    }

    #[test]
    fn bakes_repeat_exactly_and_stop_when_cancelled() {
        let scene = build_scene(&walled(), &mut ModelCache::default());
        let inp = input(scene.clone(), vec![lamp()], 0.8);
        let (a, b) = (run(&inp), run(&inp));
        for (x, z) in [(-10.0, 5.0), (3.0, 3.0), (-0.9, 5.0), (12.0, -18.0)] {
            assert_eq!(floor_at(&a, &scene[0], x, z), floor_at(&b, &scene[0], x, z));
        }
        assert!(bake(&inp, &AtomicU32::new(0), &AtomicBool::new(true)).is_none(), "a cancelled bake returns nothing");
        let p = AtomicU32::new(0);
        bake(&inp, &p, &AtomicBool::new(false)).unwrap();
        assert_eq!(p.into_inner(), 1000, "progress reaches the end");
    }

    #[test]
    fn big_maps_stay_within_the_sample_budget() {
        let scene = build_scene(&super::busy_map(400), &mut ModelCache::default());
        // every triangle has at least its 3 corners: the budget can't go below that
        let corners: usize = scene.iter().map(|w| w.mesh.tris.len() * 3).sum();
        let mut inp = input(scene, vec![], 0.8);
        inp.quality.max_samples = corners + 10_000;
        let b = run(&inp);
        assert!(b.samples <= corners + 10_000, "{} samples (at least {corners})", b.samples);
        assert!(b.texel > 1.0, "the spacing grew ({})", b.texel);
        assert_eq!(b.len(), 400 + 30);
    }

    #[test]
    fn the_cache_key_follows_the_scene_and_lights_not_the_camera() {
        let mut map = walled();
        let mut cache = crate::mesh::SceneCache::default();
        let mut models = ModelCache::default();
        let s1 = cache.build(&map, &mut models);
        let s2 = cache.build(&map, &mut models);
        assert_eq!(input(s1.clone(), vec![lamp()], 0.8).key(), input(s2, vec![lamp()], 0.8).key(), "nothing changed, same bake");
        let mut moved = lamp();
        moved.pos.x += 1.0;
        assert_ne!(input(s1.clone(), vec![lamp()], 0.8).key(), input(s1.clone(), vec![moved], 0.8).key(), "a moved light rebakes");
        map.objects[1].pos.x += 2.0;
        let s3 = cache.build(&map, &mut models);
        assert_ne!(input(s1, vec![], 0.8).key(), input(s3, vec![], 0.8).key(), "a moved wall rebakes");
    }

    #[test]
    fn the_baker_bakes_in_the_background_and_waits_for_edits_to_settle() {
        let mut map = walled();
        let mut cache = crate::mesh::SceneCache::default();
        let mut models = ModelCache::default();
        let mut baker = Baker::default();
        let wait_ready = |baker: &mut Baker, inp: &BakeInput, t0: f64| {
            let start = std::time::Instant::now();
            loop {
                let t = t0 + start.elapsed().as_secs_f64();
                if baker.update(inp.clone(), t) == BakeState::Ready {
                    return;
                }
                assert!(start.elapsed().as_secs() < 60, "bake never finished");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let inp = input(cache.build(&map, &mut models), vec![lamp()], 0.8);
        assert!(matches!(baker.update(inp.clone(), 0.0), BakeState::Baking(_)), "the first bake starts at once");
        wait_ready(&mut baker, &inp, 0.0);
        assert_eq!(baker.current().unwrap().key, inp.key());
        // an edit: the old bake stays while the scene settles, then a new one runs
        map.objects[1].pos.z += 3.0;
        let inp2 = input(cache.build(&map, &mut models), vec![lamp()], 0.8);
        assert_eq!(baker.update(inp2.clone(), 100.0), BakeState::Waiting);
        assert_eq!(baker.update(inp2.clone(), 100.3), BakeState::Waiting);
        assert_eq!(baker.current().unwrap().key, inp.key(), "the last bake is still shown");
        assert!(matches!(baker.update(inp2.clone(), 100.7), BakeState::Baking(_)));
        wait_ready(&mut baker, &inp2, 101.0);
        let b = baker.current().unwrap();
        assert_eq!(b.key, inp2.key());
        // the unchanged floor is in the new bake; so is the moved wall
        assert!(b.get(&inp2.scene[0]).is_some() && b.get(&inp2.scene[1]).is_some());
    }

    fn gray(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        let mut v = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let g = f(x, y);
                v.extend_from_slice(&[g, g, g, 255]);
            }
        }
        v
    }

    #[test]
    fn neutral_effects_change_nothing() {
        let (w, h) = (64, 48);
        let img = gray(w, h, |x, y| ((x * 7 + y * 13) % 256) as u8);
        let mut out = img.clone();
        let mut s = Default::default();
        postfx::process(&mut out, None, w, h, &PostFx::neutral(), &mut s);
        postfx::composite(&mut out, w, h, &PostFx::neutral(), &s);
        assert_eq!(out, img);
    }

    #[test]
    fn highlights_roll_off_and_midtones_stay() {
        assert_eq!(postfx::tone([100.0, 50.0, 10.0], 1.0, true), [100.0, 50.0, 10.0], "below the knee nothing changes");
        let a = postfx::tone([300.0; 3], 1.0, true)[0];
        let b = postfx::tone([600.0; 3], 1.0, true)[0];
        let c = postfx::tone([5000.0; 3], 1.0, true)[0];
        assert!(a < b && b < c && c <= 255.0, "brighter stays brighter, never past white: {a} {b} {c}");
        assert!(a < 255.0 && a > 200.0, "{a}");
        assert_eq!(postfx::tone([100.0; 3], 2.0, false), [200.0; 3], "exposure scales");
    }

    #[test]
    fn edge_smoothing_softens_stairs_and_leaves_flat_areas() {
        let (w, h) = (96, 64);
        // a shallow dark/light edge: long stair steps
        let img = gray(w, h, |x, y| if (y as f32) < 20.0 + x as f32 * 0.25 { 230 } else { 30 });
        let mut out = img.clone();
        postfx::process(&mut out, None, w, h, &PostFx { aa: true, ..PostFx::neutral() }, &mut Default::default());
        let between = out.chunks_exact(4).filter(|p| p[0] > 45 && p[0] < 215).count();
        assert!(between > 40, "edge pixels were blended ({between})");
        // far from the edge nothing moves
        for (x, y) in [(5usize, 2usize), (90, 60), (10, 60)] {
            let i = (y * w + x) * 4;
            assert_eq!(out[i], img[i], "flat area at {x},{y}");
        }
    }

    #[test]
    fn bloom_glows_and_the_vignette_darkens_corners() {
        let (w, h) = (80, 80);
        let img = gray(w, h, |x, y| if (36..44).contains(&x) && (36..44).contains(&y) { 255 } else { 20 });
        let mut out = img.clone();
        let fx = PostFx { bloom: 1.0, ..PostFx::neutral() };
        let mut s = Default::default();
        postfx::process(&mut out, None, w, h, &fx, &mut s);
        postfx::composite(&mut out, w, h, &fx, &s);
        let at = |v: &[u8], x: usize, y: usize| v[(y * w + x) * 4];
        assert!(at(&out, 40, 50) > at(&img, 40, 50) + 5, "glow spreads past the bright square");
        assert_eq!(at(&out, 2, 2), at(&img, 2, 2), "far away stays dark");
        let flat = gray(w, h, |_, _| 180);
        let mut v = flat.clone();
        postfx::composite(&mut v, w, h, &PostFx { vignette: 1.0, ..PostFx::neutral() }, &Default::default());
        assert!(at(&v, 0, 0) < 150 && at(&v, 40, 40) >= 178, "corner {} center {}", at(&v, 0, 0), at(&v, 40, 40));
    }

    /// The renderer reads the bake per pixel: a lamp behind a wall lights the
    /// floor in the live view but not with the bake.
    #[test]
    fn the_renderer_uses_baked_light() {
        use crate::view3d::{Camera, RenderOpts, Renderer};
        use eframe::egui;
        let scene = build_scene(&walled(), &mut ModelCache::default());
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 240.0));
        let cam = Camera::looking_at(Vec3::new(-14.0, 18.0, 12.0), Vec3::new(-3.0, 0.0, 3.0));
        let spot = cam.project(rect, 70.0, Vec3::new(-3.0, 0.0, 3.0)).unwrap();
        let luma = |r: &Renderer| {
            let (w, _, px) = r.pixels();
            let i = (spot.y as usize * w + spot.x as usize) * 4;
            px[i] as i32 + px[i + 1] as i32 + px[i + 2] as i32
        };
        let draw = |lights: Vec<PointLight>, baked: Option<Arc<Bake>>, post: Option<PostFx>| {
            let mut l = crate::lighting::preset(1, sun_dir(-90.0, 40.0), false, 900.0, false);
            l.lights = lights;
            l.baked = baked;
            l.post = post;
            let opts = RenderOpts { fov: 70.0, grid: 1.0, plane_y: 0.0, show_grid: false, outlines: false, bg: [40, 40, 40], scale: 1.0, filter: true, lighting: l };
            let mut r = Renderer::default();
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &Default::default(), &mut crate::texture::TexCache::default());
            r
        };
        let live_dark = luma(&draw(vec![], None, None));
        let live_lamp = luma(&draw(vec![lamp()], None, None));
        assert!(live_lamp > live_dark + 30, "the live view lights the floor behind the wall ({live_dark} -> {live_lamp})");
        let with = Arc::new(run(&input(scene.clone(), vec![lamp()], 0.0)));
        let without = Arc::new(run(&input(scene.clone(), vec![], 0.0)));
        let baked_dark = luma(&draw(vec![], Some(without), None));
        let baked_lamp = luma(&draw(vec![lamp()], Some(with.clone()), None));
        assert!((baked_lamp - baked_dark).abs() <= 3, "baked: the wall keeps the lamp's light off ({baked_dark} vs {baked_lamp})");
        // post-processing changes the picture, and leaves a normal-looking image
        let plain = draw(vec![lamp()], Some(with.clone()), None);
        let post = draw(vec![lamp()], Some(with), Some(PostFx::default()));
        let (a, b) = (plain.finished_pixels(None), post.finished_pixels(Some(&PostFx::default())));
        assert_ne!(a, b);
        let avg = |v: &[u8]| v.chunks_exact(4).map(|p| p[0] as u64 + p[1] as u64 + p[2] as u64).sum::<u64>() / (v.len() / 4) as u64;
        assert!((avg(&a) as i64 - avg(&b) as i64).abs() < 60, "about as bright ({} vs {})", avg(&a), avg(&b));
    }

    /// The editor's 3D view and playtest with the enhanced look: the bake runs
    /// in the background between frames and is then used.
    #[test]
    fn the_editor_bakes_for_the_preview_and_playtest() {
        use eframe::egui;
        let ctx = egui::Context::default();
        let mut app = crate::app::AnvilApp::with_context(&ctx);
        app.map = walled();
        let mut l = Object::new(crate::map::Kind::Light { range: 20.0, brightness: 2.0 }, Vec3::new(6.0, 3.0, 0.0), [255, 220, 180], Material::Neon);
        l.collide = false;
        app.map.add(l);
        app.selection.clear();
        app.settings.enhanced_preview = true;
        let start = std::time::Instant::now();
        while app.bake_state != Some(BakeState::Ready) {
            super::editor_frames(&mut app, &ctx, 1, |_, _| {});
            assert!(start.elapsed().as_secs() < 60, "bake never finished: {:?}", app.bake_state);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let b = app.baker.current().unwrap();
        assert_eq!(b.len(), 3);
        // more frames reuse it (no new bake)
        super::editor_frames(&mut app, &ctx, 3, |_, _| {});
        assert!(Arc::ptr_eq(&b, &app.baker.current().unwrap()));
        assert_eq!(app.bake_state, Some(BakeState::Ready));
        // off: the normal view, nothing baking
        app.settings.enhanced_preview = false;
        super::editor_frames(&mut app, &ctx, 2, |_, _| {});
        assert_eq!(app.bake_state, None);
        // the playtest uses the bake even with the preview off
        app.settings.enhanced_playtest = true;
        app.start_playtest(&ctx);
        super::editor_frames(&mut app, &ctx, 3, |_, _| {});
        assert_eq!(app.bake_state, Some(BakeState::Ready), "the playtest reuses the same bake");
        app.stop_playtest(&ctx);
        app.settings.enhanced_playtest = false;
        app.start_playtest(&ctx);
        super::editor_frames(&mut app, &ctx, 2, |_, _| {});
        assert_eq!(app.bake_state, None, "playtest without the enhanced look");
        app.stop_playtest(&ctx);
    }

    /// Bake times and frame times with the enhanced look (run with --ignored
    /// --nocapture; ANVIL_UIBENCH_BSP adds a real Source map).
    #[test]
    #[ignore]
    fn bench_enhanced() {
        use eframe::egui;
        let mut maps: Vec<(String, Map)> = vec![("3000 objects".into(), super::busy_map(3000))];
        if let Ok(p) = std::env::var("ANVIL_UIBENCH_BSP") {
            let bsp = crate::bsp::Bsp::parse(&std::fs::read(&p).unwrap()).unwrap();
            let content = crate::mount::Layered { files: &bsp.pak, dirs: Vec::new(), base: None };
            let opts = crate::bsp::Options { scale: 0.07, spawn_size: Vec3::new(6.0, 0.2, 6.0), props: false };
            let imp = crate::bsp::import_parsed(&bsp, "town", &content, &opts, &|_| {}).unwrap();
            let mut m = Map::default();
            crate::bsp::apply(&mut m, imp);
            maps.push(("BSP town".into(), m));
        }
        for (name, map) in maps {
            let scene = build_scene(&map, &mut ModelCache::default());
            let tris: usize = scene.iter().map(|w| w.mesh.tris.len()).sum();
            for q in 0..3u8 {
                let inp = BakeInput { scene: scene.clone(), sun: sun_dir(-55.0, 45.0), sun_strength: 0.62, lights: crate::app::map_lights(&map), quality: BakeQuality::preset(q) };
                let b = run(&inp);
                eprintln!(
                    "{name} ({tris} triangles, {} lights): bake {} = {} ms, {} samples, {:.2} studs apart",
                    inp.lights.len(),
                    crate::bake::QUALITY_NAMES[q as usize],
                    b.millis,
                    b.samples,
                    b.texel
                );
            }
            let ctx = egui::Context::default();
            let mut app = crate::app::AnvilApp::with_context(&ctx);
            app.map = map;
            app.selection.clear();
            app.settings.light_quality = 3;
            app.settings.enhanced_preview = false;
            super::editor_frames(&mut app, &ctx, 5, |_, _| {});
            let (live, live_w) = super::editor_frames(&mut app, &ctx, 30, |a, i| a.cam.yaw = i as f32 * 0.03);
            app.settings.enhanced_preview = true;
            while app.bake_state != Some(BakeState::Ready) {
                super::editor_frames(&mut app, &ctx, 1, |_, _| {});
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            super::editor_frames(&mut app, &ctx, 5, |_, _| {});
            let (enh, enh_w) = super::editor_frames(&mut app, &ctx, 30, |a, i| a.cam.yaw = i as f32 * 0.03);
            eprintln!("{name}: orbiting, live High {live:.1} ms (worst {live_w:.1}) | enhanced {enh:.1} ms (worst {enh_w:.1})");
            // one big 3D view (as in the playtest)
            app.layout = crate::app::Layout::Single(0);
            let mut row = format!("{name}, one big view, orbiting:");
            for (label, on, aa) in [("live High", false, false), ("enhanced", true, true), ("enhanced without edge smoothing", true, false)] {
                app.settings.enhanced_preview = on;
                app.settings.post.aa = aa;
                super::editor_frames(&mut app, &ctx, 5, |_, _| {});
                let (t, worst) = super::editor_frames(&mut app, &ctx, 30, |a, i| a.cam.yaw = 2.0 + i as f32 * 0.03);
                row += &format!(" {label} {t:.1} ms (worst {worst:.1}) |");
            }
            eprintln!("{row}");
        }
    }
}

/// Post-processing time on a real 1920x1080 frame (CPU part; the glow and
/// vignette are drawn by the graphics card).
#[test]
#[ignore]
fn bench_postfx_real_frame() {
    use crate::postfx::{process, PostFx};
    use crate::view3d::{Camera, RenderOpts, Renderer};
    use eframe::egui;
    let map = busy_map(3000);
    let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
    let ctx = egui::Context::default();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0));
    let cam = Camera::looking_at(Vec3::new(-20.0, 30.0, -20.0), Vec3::new(80.0, 0.0, 80.0));
    let opts = RenderOpts {
        fov: 70.0,
        grid: 1.0,
        plane_y: 0.0,
        show_grid: false,
        outlines: true,
        bg: [58, 66, 80],
        scale: 1.0,
        filter: true,
        lighting: crate::lighting::preset(2, crate::lighting::sun_dir(-55.0, 45.0), true, 900.0, true),
    };
    let mut r = Renderer::default();
    r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut crate::texture::TexCache::default());
    let (w, h, px) = r.pixels();
    let img = px.to_vec();
    let depth = r.depth().to_vec();
    let mut s = Default::default();
    for (name, fx) in [("aa", PostFx { aa: true, ..PostFx::neutral() }), ("bloom", PostFx { bloom: 0.3, ..PostFx::neutral() }), ("all", PostFx::default())] {
        let mut v = img.clone();
        process(&mut v, Some(&depth), w, h, &fx, &mut s);
        let t = std::time::Instant::now();
        for _ in 0..20 {
            v.copy_from_slice(&img);
            process(&mut v, Some(&depth), w, h, &fx, &mut s);
        }
        eprintln!("{w}x{h} {name}: {:?} per frame", t.elapsed() / 20);
    }
}

/// Writes live vs enhanced pictures of a few scenes to ANVIL_SHOTS (a folder).
#[test]
#[ignore]
fn render_enhanced_samples() {
    use crate::view3d::{Camera, RenderOpts, Renderer};
    use eframe::egui;
    let Ok(dir) = std::env::var("ANVIL_SHOTS") else { return };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    // a small yard: floor, house walls with a door gap, a lamp inside, crates
    let mut yard = Map::default();
    yard.add(Object::brush(Shape::Box, Vec3::new(80.0, 1.0, 80.0), Vec3::new(0.0, -0.5, 0.0), [120, 140, 100], Material::Grass));
    for (p, s) in [
        (Vec3::new(0.0, 6.0, -10.0), Vec3::new(24.0, 12.0, 1.0)),
        (Vec3::new(-12.0, 6.0, 0.0), Vec3::new(1.0, 12.0, 20.0)),
        (Vec3::new(12.0, 6.0, 0.0), Vec3::new(1.0, 12.0, 20.0)),
        (Vec3::new(-7.0, 6.0, 10.0), Vec3::new(10.0, 12.0, 1.0)),
        (Vec3::new(7.0, 6.0, 10.0), Vec3::new(10.0, 12.0, 1.0)),
        (Vec3::new(0.0, 12.5, 0.0), Vec3::new(25.0, 1.0, 21.0)),
    ] {
        yard.add(Object::brush(Shape::Box, s, p, [210, 200, 185], Material::Concrete));
    }
    for (i, x) in [-25.0f32, -20.0, 22.0].iter().enumerate() {
        yard.add(Object::brush(Shape::Box, Vec3::splat(4.0 + i as f32), Vec3::new(*x, 2.0 + i as f32 * 0.5, 20.0), [150, 110, 70], Material::Wood));
    }
    let mut lamp = Object::new(Kind::Light { range: 18.0, brightness: 2.5 }, Vec3::new(0.0, 8.0, 0.0), [255, 200, 140], Material::Neon);
    lamp.collide = false;
    yard.add(lamp);
    let mut scenes: Vec<(&str, Map, Vec3, Vec3)> =
        vec![("yard", yard.clone(), Vec3::new(-30.0, 22.0, 45.0), Vec3::new(0.0, 3.0, 0.0)), ("yard_door", yard, Vec3::new(0.0, 6.0, 26.0), Vec3::new(0.0, 5.0, 0.0))];
    scenes.push(("blocks", busy_map(900), Vec3::new(-15.0, 25.0, -15.0), Vec3::new(60.0, 0.0, 60.0)));
    if let Ok(p) = std::env::var("ANVIL_UIBENCH_BSP") {
        let bsp = crate::bsp::Bsp::parse(&std::fs::read(&p).unwrap()).unwrap();
        let content = crate::mount::Layered { files: &bsp.pak, dirs: Vec::new(), base: None };
        let opts = crate::bsp::Options { scale: 0.07, spawn_size: Vec3::new(6.0, 0.2, 6.0), props: false };
        let imp = crate::bsp::import_parsed(&bsp, "town", &content, &opts, &|_| {}).unwrap();
        let mut m = Map::default();
        crate::bsp::apply(&mut m, imp);
        let spawn = m.objects.iter().find(|o| matches!(o.kind, Kind::Spawn { .. })).map(|o| o.pos).unwrap_or(Vec3::ZERO);
        scenes.push(("town", m, spawn + Vec3::new(0.0, 6.0, 0.0), spawn + Vec3::new(40.0, 2.0, 40.0)));
    }
    let ctx = egui::Context::default();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 540.0));
    let mut textures = crate::texture::TexCache::default();
    for (name, map, eye, target) in scenes {
        let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
        let cam = Camera::looking_at(eye, target);
        let sun = crate::lighting::sun_dir(-55.0, 45.0);
        let all = crate::app::map_lights(&map);
        let mut near = all.clone();
        near.sort_by(|a, b| (a.pos - eye).length_squared().total_cmp(&(b.pos - eye).length_squared()));
        near.truncate(64);
        let shoot = |label: &str, l: crate::lighting::Lighting, textures: &mut crate::texture::TexCache| {
            let post = l.post;
            let opts = RenderOpts { fov: 70.0, grid: 1.0, plane_y: 0.0, show_grid: false, outlines: false, bg: [58, 66, 80], scale: 1.0, filter: true, lighting: l };
            let mut r = Renderer::default();
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), textures);
            let (w, h, _) = r.pixels();
            let px = r.finished_pixels(post.as_ref());
            image::RgbaImage::from_raw(w as u32, h as u32, px).unwrap().save(dir.join(format!("{name}_{label}.png"))).unwrap();
        };
        let mut live = crate::lighting::preset(3, sun, true, 900.0, true);
        live.lights = near.clone();
        shoot("live", live, &mut textures);
        let inp = crate::bake::BakeInput { scene: scene.clone(), sun, sun_strength: 0.62, lights: all, quality: crate::bake::BakeQuality::preset(1) };
        let b = crate::bake::bake(&inp, &std::sync::atomic::AtomicU32::new(0), &std::sync::atomic::AtomicBool::new(false)).unwrap();
        let mut enh = crate::lighting::preset(3, sun, true, 900.0, true);
        enh.lights = near;
        enh.baked = Some(std::sync::Arc::new(b));
        enh.shadows = false;
        enh.ao = false;
        enh.post = Some(crate::postfx::PostFx::default());
        shoot("enhanced", enh, &mut textures);
    }
}

mod controls {
    use super::*;
    use crate::keymap::{Action, Chord, Keymap, Scheme};
    use eframe::egui;
    use std::collections::BTreeMap;

    /// Every preset key parses, and its text reads back as the same key.
    #[test]
    fn preset_keys_parse_and_round_trip() {
        for scheme in Scheme::ALL {
            for a in Action::ALL {
                let k = a.default_key(scheme);
                if k.is_empty() {
                    continue;
                }
                let c = Chord::parse(k).unwrap_or_else(|| panic!("{scheme:?} {}: {k:?} does not parse", a.id()));
                assert_eq!(Chord::parse(&c.text()), Some(c), "{} round trip via {:?}", a.id(), c.text());
            }
        }
        assert_eq!(Chord::parse("ctrl+shift+g").map(Chord::text).as_deref(), Some("Ctrl+Shift+G"));
        assert_eq!(Chord::parse("Del").map(|c| c.key), Some(egui::Key::Delete));
        assert_eq!(Chord::parse("none"), None);
    }

    /// Neither preset gives one key two jobs that can fire at the same time.
    #[test]
    fn presets_have_no_conflicts() {
        for scheme in Scheme::ALL {
            let km = Keymap::new(scheme, &BTreeMap::new());
            let c: Vec<_> = km.conflicts().into_iter().map(|(a, b)| (a.id(), b.id(), km.text(a))).collect();
            assert!(c.is_empty(), "{scheme:?}: {c:?}");
        }
        // ids are unique (they are the settings file's keys)
        let mut ids: Vec<_> = Action::ALL.iter().map(|a| a.id()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), Action::ALL.len());
    }

    /// The presets differ where Studio and Classic differ; overrides win; "" unbinds.
    #[test]
    fn presets_and_overrides() {
        let studio = Keymap::new(Scheme::Studio, &BTreeMap::new());
        let classic = Keymap::new(Scheme::Classic, &BTreeMap::new());
        assert_eq!(studio.text(Action::Union), "Ctrl+Shift+G");
        assert_eq!(studio.text(Action::Ungroup), "Ctrl+U");
        assert_eq!(classic.text(Action::Ungroup), "Ctrl+Shift+G");
        assert_eq!(studio.text(Action::GizmoMove), "Ctrl+2");
        assert_eq!(classic.text(Action::GizmoMove), "W");
        assert!(studio.fly_without_mouse() && studio.shift_speed() < 1.0 && studio.list_ctrl_toggles());
        assert!(!classic.fly_without_mouse() && classic.shift_speed() > 1.0 && !classic.list_ctrl_toggles());

        let mut over = BTreeMap::new();
        over.insert("hide".to_string(), "Alt+H".to_string());
        over.insert("union".to_string(), String::new());
        let km = Keymap::new(Scheme::Studio, &over);
        assert_eq!(km.text(Action::Hide), "Alt+H");
        assert_eq!(km.get(Action::Union), None);
        // a clash made by the user is reported
        over.insert("focus".to_string(), "Alt+H".to_string());
        assert!(!Keymap::new(Scheme::Studio, &over).conflicts().is_empty());
        // old settings files (no controls entry) get the Studio preset
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.controls, Scheme::Studio);
        assert!(s.keys.is_empty());
    }

    fn press(ctx: &egui::Context, app: &mut crate::app::AnvilApp, key: egui::Key, modifiers: egui::Modifiers) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0))),
            modifiers,
            events: vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }],
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| app.frame(ctx));
    }

    /// Keys reach the editor through the keymap: Ctrl+R turns, Alt+A anchors,
    /// Ctrl+3 picks the scale handles, and the Classic preset's W picks move.
    #[test]
    fn keys_drive_the_editor() {
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let ctx = egui::Context::default();
        let mut app = crate::app::AnvilApp::with_context(&ctx);
        app.settings.controls = Scheme::Studio;
        app.settings.keys.clear();
        app.keymap = app.settings.keymap();
        let mut o = Object::brush(Shape::Box, Vec3::new(4.0, 1.0, 2.0), Vec3::ZERO, [0; 3], Material::Plastic);
        o.anchored = false;
        let id = app.map.add(o);
        app.selection = vec![id];
        press(&ctx, &mut app, egui::Key::R, ctrl);
        assert!((app.map.get(id).unwrap().rot.y.abs() - 90.0).abs() < 0.01, "Ctrl+R turns 90°: {:?}", app.map.get(id).unwrap().rot);
        press(&ctx, &mut app, egui::Key::A, egui::Modifiers::ALT);
        assert!(app.map.get(id).unwrap().anchored, "Alt+A anchors");
        press(&ctx, &mut app, egui::Key::Num3, ctrl);
        assert_eq!(app.gizmo_mode, 2, "Ctrl+3 = scale handles");
        press(&ctx, &mut app, egui::Key::W, egui::Modifiers::NONE);
        assert_eq!(app.gizmo_mode, 2, "W flies in Studio, it doesn't pick a handle");

        app.settings.controls = Scheme::Classic;
        app.keymap = app.settings.keymap();
        press(&ctx, &mut app, egui::Key::W, egui::Modifiers::NONE);
        assert_eq!(app.gizmo_mode, 0, "Classic: W = move handles");
    }
}

mod mesh_everything {
    use super::*;
    use crate::mesh_convert::{skin_model, triangle_map};
    use glam::Vec2;

    /// Every textured corner as (world position, uv, picture), rounded.
    fn corners(map: &Map, o: &Object, models: &mut ModelCache) -> Vec<((i64, i64, i64), (i64, i64), String)> {
        let wm = crate::mesh::world_mesh(o, &map.textures, models);
        let mut out = Vec::new();
        for (ti, t) in wm.mesh.tris.iter().enumerate() {
            let slot = wm.tri_tex.get(ti).copied().unwrap_or(crate::mesh::NO_TEX);
            if slot == crate::mesh::NO_TEX {
                continue;
            }
            let img = wm.texs[slot as usize].image.clone();
            for k in 0..3 {
                let p = wm.pos[t[k] as usize];
                let uv = wm.tri_uv[ti][k];
                let r = |x: f32| (x * 1000.0).round() as i64;
                out.push(((r(p.x), r(p.y), r(p.z)), (r(uv.x), r(uv.y)), img.clone()));
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// A triangle's planar mapping gives back exactly the UVs it was made from.
    #[test]
    fn triangle_map_is_exact() {
        let p = [Vec3::new(0.3, -1.0, 2.0), Vec3::new(4.0, 0.5, 1.0), Vec3::new(-1.0, 3.0, 0.2)];
        let t = [Vec2::new(0.1, 0.9), Vec2::new(2.5, 0.3), Vec2::new(-0.4, -1.7)];
        let m = triangle_map(p, t).unwrap();
        for k in 0..3 {
            assert!((m.at(p[k]) - t[k]).length() < 1e-4, "{k}: {:?} vs {:?}", m.at(p[k]), t[k]);
        }
        assert!(triangle_map([Vec3::ZERO, Vec3::X, Vec3::X * 2.0], t).is_none(), "a flat line has no mapping");
    }

    /// A textured quad stored as two loose triangles welds into one quad face.
    #[test]
    fn loose_triangles_weld_into_quads() {
        let mut m = crate::mesh::TriMesh::default();
        let (a, b, c, d) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        m.pos = vec![a, b, c, a, c, d];
        m.uv = vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 0.0)];
        m.tris = vec![[0, 1, 2], [3, 4, 5]];
        m.tri_mat = vec![0, 0];
        m.materials = vec!["pic.png".into()];
        let s = skin_model(&m, Vec3::ONE);
        assert_eq!(s.verts.len(), 4);
        assert_eq!(s.faces.len(), 1, "{:?}", s.faces);
        assert_eq!(s.faces[0].len(), 4);
        assert_eq!(s.face_mat, vec![Some(0)]);
        let map = s.face_map[0].unwrap();
        assert!((map.at(d) - Vec2::new(0.0, 0.0)).length() < 1e-4);
        // different pictures on the two halves stay two faces
        m.tri_mat = vec![0, 1];
        m.materials.push("other.png".into());
        assert_eq!(skin_model(&m, Vec3::ONE).faces.len(), 2);
    }

    /// Tab on a textured, scaled, turned model: it becomes an editable mesh
    /// that looks exactly the same (every corner keeps its picture and UV).
    #[test]
    fn models_become_editable_meshes_with_their_textures() {
        let dir = out_dir("mesh_everything_model");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 30, 255])).save(dir.join("red.png")).unwrap();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([30, 30, 200, 255])).save(dir.join("blue.png")).unwrap();
        std::fs::write(dir.join("box.mtl"), "newmtl red\nKd 1 1 1\nmap_Kd red.png\nnewmtl blue\nKd 1 1 1\nmap_Kd blue.png\n").unwrap();
        // a cube: every side has its own UVs (seams), the top is blue
        let mut obj = String::from("mtllib box.mtl\n");
        for z in [0, 1] {
            for y in [0, 1] {
                for x in [0, 1] {
                    obj += &format!("v {x} {y} {z}\n");
                }
            }
        }
        obj += "vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvt 0.25 0.5\nvt 0.75 0.5\nvt 0.75 1\nvt 0.25 1\n";
        let sides = [[1, 3, 7, 5], [2, 4, 8, 6], [3, 4, 8, 7], [1, 2, 6, 5], [1, 2, 4, 3], [5, 6, 8, 7]];
        let sides: Vec<[usize; 4]> = sides.to_vec();
        for (i, f) in sides.iter().enumerate() {
            let (mat, vt) = if i == 2 { ("blue", 5) } else { ("red", 1) };
            obj += &format!("usemtl {mat}\n");
            obj += &format!("f {}/{} {}/{} {}/{}\n", f[0], vt, f[1], vt + 1, f[2], vt + 2);
            obj += &format!("f {}/{} {}/{} {}/{}\n", f[0], vt, f[2], vt + 2, f[3], vt + 3);
        }
        std::fs::write(dir.join("box.obj"), obj).unwrap();
        let ctx = eframe::egui::Context::default();
        let mut app = crate::app::AnvilApp::with_context(&ctx);
        let mut o = Object::new(
            Kind::Prop { model: dir.join("box.obj").to_string_lossy().to_string(), scale: Vec3::new(2.0, 1.0, 3.0), roblox_mesh_id: String::new() },
            Vec3::new(5.0, 1.0, -2.0),
            [255; 3],
            Material::Plastic,
        );
        o.rot = Vec3::new(0.0, 30.0, 10.0);
        let id = app.map.add(o);
        let before = corners(&app.map, app.map.get(id).unwrap(), &mut app.models);
        assert!(before.len() >= 12, "the model is textured: {}", before.len());
        app.selection = vec![id];
        app.toggle_edit();
        assert!(app.edit.is_some(), "{}", app.status);
        let after_obj = app.map.get(id).unwrap().clone();
        let Kind::Mesh { verts, faces } = &after_obj.kind else { panic!("not a mesh: {:?}", after_obj.kind) };
        assert_eq!(verts.len(), 8, "the cube's corners are shared (welded)");
        assert_eq!(faces.len(), 6, "each side is one quad again");
        let after = corners(&app.map, &after_obj, &mut app.models);
        assert_eq!(before, after, "same pictures and UVs at the same places");
        // undo brings the model back
        app.edit = None;
        app.undo();
        assert!(matches!(app.map.get(id).unwrap().kind, Kind::Prop { .. }));
    }

    /// A decal becomes a one-face mesh with its picture spanning it once.
    #[test]
    fn decals_become_editable_meshes() {
        let dir = out_dir("mesh_everything_decal");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 200, 10, 128])).save(dir.join("sticker.png")).unwrap();
        let ctx = eframe::egui::Context::default();
        let mut app = crate::app::AnvilApp::with_context(&ctx);
        let mut t = TextureDef::new("sticker".into(), dir.join("sticker.png").to_string_lossy().to_string());
        t.scale = Vec2::new(4.0, 4.0);
        t.offset = Vec2::new(0.5, 0.25);
        let tex = app.map.add_texture(t);
        let mut o = Object::new(Kind::Decal { size: Vec2::new(3.0, 2.0) }, Vec3::new(1.0, 4.0, 0.03), [255; 3], Material::SmoothPlastic);
        o.texture = Some(tex);
        o.rot = Vec3::new(0.0, 90.0, 0.0);
        let id = app.map.add(o);
        let before = corners(&app.map, app.map.get(id).unwrap(), &mut app.models);
        app.selection = vec![id];
        assert!(app.convert_to_mesh(id), "{}", app.status);
        let after_obj = app.map.get(id).unwrap().clone();
        assert!(matches!(&after_obj.kind, Kind::Mesh { faces, .. } if faces.len() == 1));
        let after = corners(&app.map, &after_obj, &mut app.models);
        let strip = |v: Vec<((i64, i64, i64), (i64, i64), String)>| v.into_iter().map(|(p, uv, _)| (p, uv)).collect::<Vec<_>>();
        assert_eq!(strip(before), strip(after.clone()), "same UVs at the same places");
        assert!(after.iter().all(|c| c.2.ends_with("sticker.png")));
        let ft = after_obj.face_tex[0].as_ref().unwrap();
        let used = app.map.textures.iter().find(|t| Some(t.id) == ft.texture).unwrap();
        assert_eq!(used.alpha, 2, "see-through like the decal was");
    }

    /// The Faces tool and the knife take models and decals too.
    #[test]
    fn faces_tool_and_knife_take_decals() {
        let ctx = eframe::egui::Context::default();
        let mut app = crate::app::AnvilApp::with_context(&ctx);
        let id = app.map.add(Object::new(Kind::Decal { size: Vec2::new(4.0, 4.0) }, Vec3::ZERO, [255; 3], Material::SmoothPlastic));
        assert_eq!(app.face_on_converted(id, Vec3::new(1.0, 1.0, 0.0)), Some(0));
        assert!(matches!(app.map.get(id).unwrap().kind, Kind::Mesh { .. }));

        let id2 = app.map.add(Object::new(Kind::Decal { size: Vec2::new(4.0, 4.0) }, Vec3::new(10.0, 0.0, 0.0), [255; 3], Material::SmoothPlastic));
        let o = app.map.get(id2).unwrap().clone();
        let mut m = app.map.clone();
        let c = app.editable_version(&o).unwrap();
        *m.get_mut(id2).unwrap() = c;
        let (count, _) = crate::knife::knife_cut(&mut m, Vec3::new(10.0, 0.0, 0.0), Vec3::X, &[id2], true);
        assert_eq!(count, 1, "the converted decal cuts in two");
    }
}

// ---------------------------------------------------------------------------
// Imported model textures and big imported maps
// ---------------------------------------------------------------------------

/// A detailed textured model (too many edges for a wireframe, so its outline
/// box is added) keeps its textures: the box corners get UVs too.
#[test]
fn dense_textured_model_keeps_its_textures() {
    let dir = out_dir("dense_model");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 40, 255])).save(dir.join("red.png")).unwrap();
    std::fs::write(dir.join("grid.mtl"), "newmtl red\nmap_Kd red.png\n").unwrap();
    let n = 90; // 90 x 90 quads: ~24k unique edges
    let mut obj = String::from("mtllib grid.mtl\nusemtl red\n");
    for y in 0..=n {
        for x in 0..=n {
            obj += &format!("v {x} 0 {y}\nvt {} {}\n", x as f32 / n as f32, y as f32 / n as f32);
        }
    }
    let at = |x: usize, y: usize| y * (n + 1) + x + 1;
    for y in 0..n {
        for x in 0..n {
            let (a, b, c, d) = (at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1));
            obj += &format!("f {a}/{a} {d}/{d} {c}/{c} {b}/{b}\n");
        }
    }
    let path = dir.join("grid.obj");
    std::fs::write(&path, obj).unwrap();
    let m = crate::mesh::load_model(&path.to_string_lossy()).unwrap();
    assert!(m.pos.len() > (n + 1) * (n + 1), "the outline box was added (dense model)");
    assert_eq!(m.uv.len(), m.pos.len());
    let mut map = Map::default();
    map.add(Object::new(Kind::Prop { model: path.to_string_lossy().to_string(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [200; 3], Material::Plastic));
    let mut models = ModelCache::default();
    let wm = crate::mesh::world_mesh(&map.objects[0], &map.textures, &mut models);
    assert_eq!(wm.texs.len(), 1, "the picture reaches the 3D view");
    assert!(wm.texs[0].image.ends_with("red.png"));
    // and the exported level / Blender glb
    let glb = crate::blender_export::scene_glb(&map, &mut models, 0.28);
    let jl = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + jl]).unwrap();
    assert_eq!(doc["images"].as_array().map(|a| a.len()), Some(1), "the picture is in the exported glb");
    assert!(doc["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"].is_u64());
}

/// glTF pictures read the UV set they name and their KHR_texture_transform;
/// TEXCOORD_1 is a lightmap only when no picture reads it (Sketchfab models
/// keep texture sets there).
#[test]
fn gltf_texcoord_and_texture_transform() {
    use crate::gltf::UvXf;
    let x = UvXf::of(&serde_json::json!({ "index": 0, "texCoord": 1, "extensions": { "KHR_texture_transform": { "offset": [0.5, 0.25], "scale": [2.0, 2.0] } } }));
    assert_eq!(x.set, 1);
    assert!((x.apply(Vec2::new(0.25, 0.25)) - Vec2::new(1.0, 0.75)).length() < 1e-5);
    let r = UvXf::of(&serde_json::json!({ "index": 0, "extensions": { "KHR_texture_transform": { "rotation": std::f64::consts::FRAC_PI_2 } } }));
    // the spec's rotation: (u, v) -> (cos u + sin v, -sin u + cos v)
    assert!((r.apply(Vec2::new(1.0, 0.0)) - Vec2::new(0.0, -1.0)).length() < 1e-5);
    assert_eq!(UvXf::of(&serde_json::json!({ "index": 3 })).apply(Vec2::new(0.3, 0.7)), Vec2::new(0.3, 0.7));

    // a glb whose picture reads TEXCOORD_1 (scaled 2x) and whose TEXCOORD_0 is junk
    let dir = out_dir("gltf_uvset");
    let mut bin: Vec<u8> = Vec::new();
    let f = |v: &[f32], bin: &mut Vec<u8>| v.iter().for_each(|x| bin.extend(x.to_le_bytes()));
    f(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], &mut bin); // 0..36 positions
    f(&[9.0, 9.0, 9.0, 9.0, 9.0, 9.0], &mut bin); // 36..60 TEXCOORD_0
    f(&[0.0, 0.0, 0.5, 0.0, 0.0, 0.5], &mut bin); // 60..84 TEXCOORD_1
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 200, 10, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let img_off = bin.len();
    bin.extend(&png);
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let json = serde_json::json!({
        "asset": { "version": "2.0" },
        "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
            { "buffer": 0, "byteOffset": 36, "byteLength": 24 },
            { "buffer": 0, "byteOffset": 60, "byteLength": 24 },
            { "buffer": 0, "byteOffset": img_off, "byteLength": png.len() }
        ],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
            { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" },
            { "bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2" }
        ],
        "images": [{ "bufferView": 3, "mimeType": "image/png" }],
        "textures": [{ "source": 0 }],
        "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0, "texCoord": 1, "extensions": { "KHR_texture_transform": { "scale": [2.0, 2.0] } } } } }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "TEXCOORD_0": 1, "TEXCOORD_1": 2 }, "material": 0 }] }]
    });
    let mut js = serde_json::to_vec(&json).unwrap();
    while js.len() % 4 != 0 {
        js.push(b' ');
    }
    let mut glb = Vec::new();
    glb.extend(b"glTF");
    glb.extend(2u32.to_le_bytes());
    glb.extend(((12 + 8 + js.len() + 8 + bin.len()) as u32).to_le_bytes());
    glb.extend((js.len() as u32).to_le_bytes());
    glb.extend(b"JSON");
    glb.extend(&js);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(b"BIN\0");
    glb.extend(&bin);
    let path = dir.join("uvset.glb");
    std::fs::write(&path, glb).unwrap();
    let m = crate::mesh::load_model(&path.to_string_lossy()).unwrap();
    assert!(std::path::Path::new(&m.materials[0]).is_file(), "the embedded picture is saved");
    assert_eq!(&m.uv[..3], &[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)], "TEXCOORD_1, scaled 2x");
    assert!(m.uv2.is_empty(), "TEXCOORD_1 is the picture's set here, not a lightmap");
}

/// Mounted Source props show their textures in the content browser preview.
#[test]
fn source_prop_preview_has_textures() {
    let model = crate::source::SourceModel {
        pos: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
        normal: vec![Vec3::Z; 3],
        uv: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
        tris: vec![[0, 1, 2]],
        tri_mat: vec![0],
        materials: vec!["models/props_c17/FurnitureCouch001a".into()],
    };
    let m = crate::thumbs::source_mesh(&model, 1.0);
    assert_eq!(m.materials, vec![crate::thumbs::source_tex_key("models/props_c17/FurnitureCouch001a")]);
    assert_eq!(m.uv.len(), m.pos.len());
    // a picture put in the cache under that key is what the preview draws
    let mut tc = crate::texture::TexCache::default();
    let md = tc.max_dim();
    tc.put(&m.materials[0], Some(std::sync::Arc::new(crate::texture::TexImage::new(2, 2, vec![255; 16]))), md);
    let mut cache = ModelCache::default();
    cache.insert("mdl:test", m);
    let mut map = Map::default();
    map.add(Object::new(Kind::Prop { model: "mdl:test".into(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [200; 3], Material::Plastic));
    let wm = crate::mesh::world_mesh(&map.objects[0], &map.textures, &mut cache);
    assert_eq!(wm.texs.len(), 1);
    assert!(tc.get(&wm.texs[0].image).is_some());
}

/// The sun's shadow map drawn from simpler versions of detailed models and
/// only the triangles each row band needs still shadows the same place.
#[test]
fn shadow_map_of_a_detailed_model() {
    // a dense 40 x 40 roof (LODs) high over the origin
    let mut m = TriMesh::default();
    let n = 60;
    for y in 0..n {
        for x in 0..n {
            let (x0, z0, s) = (x as f32 * 0.5 - 15.0, y as f32 * 0.5 - 15.0, 0.5);
            m.quad(Vec3::new(x0, 10.0, z0), Vec3::new(x0, 10.0, z0 + s), Vec3::new(x0 + s, 10.0, z0 + s), Vec3::new(x0 + s, 10.0, z0));
        }
    }
    let mut cache = ModelCache::default();
    cache.insert("roof", m);
    let mut map = Map::default();
    map.add(Object::new(Kind::Prop { model: "roof".into(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [200; 3], Material::Plastic));
    let scene = crate::mesh::SceneCache::default().build(&map, &mut cache);
    assert!(!scene[0].lods.is_empty());
    let sm = crate::lighting::ShadowMap::build(&scene, Vec3::Y, Vec3::ZERO, 40.0, 512);
    assert!(sm.light(Vec3::new(0.0, 0.0, 0.0), Vec3::Y, false) < 0.01, "under the roof: shadow");
    assert!(sm.light(Vec3::new(30.0, 0.0, 0.0), Vec3::Y, false) > 0.99, "beside it: sun");
}

mod smooth_shading {
    use super::*;

    fn wm(o: &Object) -> crate::mesh::WorldMesh {
        crate::mesh::world_mesh(o, &[], &mut ModelCache::default())
    }

    /// Box sides stay flat (no per-pixel cost); spheres and cylinders get
    /// corner normals; 0° turns them off; the angle decides what's a crease.
    #[test]
    fn corner_normals_follow_the_angle() {
        let cube = Object::brush(Shape::Box, Vec3::splat(4.0), Vec3::ZERO, [200; 3], Material::Plastic);
        assert_eq!(cube.smooth_angle, crate::map::AUTO_SMOOTH);
        assert!(wm(&cube).tri_cn.is_empty(), "a box at 60° is all crisp edges");
        let mut ball = Object::brush(Shape::Sphere, Vec3::splat(4.0), Vec3::new(3.0, 1.0, 0.0), [200; 3], Material::Plastic);
        let w = wm(&ball);
        assert_eq!(w.tri_cn.len(), w.mesh.tris.len());
        assert!(w.tri_cn.iter().flatten().count() > w.mesh.tris.len() / 2);
        // a smooth corner normal points away from the sphere's middle
        for (ti, cn) in w.tri_cn.iter().enumerate() {
            if let Some(cn) = cn {
                for k in 0..3 {
                    let p = w.pos[w.mesh.tris[ti][k] as usize];
                    let out = (p - ball.pos).normalize();
                    assert!(cn[k].dot(out) > 0.95, "corner normal {:?} vs radial {:?}", cn[k], out);
                }
            }
        }
        ball.smooth_angle = 0.0;
        assert!(wm(&ball).tri_cn.is_empty(), "flat");
        // a cube at 180° is smoothed all over
        let mut blob = cube.clone();
        blob.smooth_angle = 180.0;
        assert!(!wm(&blob).tri_cn.is_empty());
        // old maps without the field load with the default
        let mut v = serde_json::to_value(&cube).unwrap();
        v.as_object_mut().unwrap().remove("smooth_angle");
        let back: Object = serde_json::from_value(v).unwrap();
        assert_eq!(back.smooth_angle, crate::map::AUTO_SMOOTH);
    }

    /// A cube whose file says "shade me like a ball": smoothing at 60° would never do that.
    fn round_cube() -> TriMesh {
        let mut m = crate::mesh::unit_box();
        m.normal = m.pos.iter().map(|p| p.normalize()).collect();
        m
    }

    fn cube_file(name: &str, m: &TriMesh) -> String {
        let p = out_dir("own_normals").join(name);
        std::fs::write(&p, crate::glb::mesh_to_glb(m, 1.0, "cube")).unwrap();
        p.to_string_lossy().to_string()
    }

    fn prop(model: String, scale: Vec3) -> Object {
        Object::new(Kind::Prop { model, scale, roblox_mesh_id: String::new() }, Vec3::new(3.0, 1.0, -2.0), [200; 3], Material::Plastic)
    }

    /// A model's own normals reach the glTF export, whatever the object's turn and
    /// (uneven, tiny) scale; Flat, Smooth and other angles still replace them.
    #[test]
    fn models_keep_their_own_normals() {
        for (i, scale) in [Vec3::ONE, Vec3::new(1.0, 3.0, 0.5), Vec3::splat(0.001)].into_iter().enumerate() {
            let mut map = Map::default();
            let mut o = prop(cube_file("round.glb", &round_cube()), scale);
            o.rot = Vec3::new(20.0, 35.0, -50.0);
            map.add(o);
            let back = |map: &Map| {
                let p = out_dir("own_normals").join(format!("export{i}.glb"));
                std::fs::write(&p, crate::blender_export::scene_glb(map, &mut ModelCache::default(), 1.0)).unwrap();
                crate::mesh::load_model(&p.to_string_lossy()).unwrap()
            };
            let o = map.objects[0].clone();
            // a normal goes through the inverse of the scale: 1 / scale, twice over from the corner's place
            let own = |m: &TriMesh| m.pos.iter().zip(&m.normal).all(|(p, n)| (o.rotation() * (o.rotation().inverse() * (*p - o.pos) / (scale * scale)).normalize()).dot(*n) > 0.999);
            let m = back(&map);
            assert_eq!(m.normal.len(), m.pos.len());
            assert!(own(&m), "scale {scale:?}: the export re-shaded the model");
            for angle in [0.0, 30.0, 180.0] {
                map.objects[0].smooth_angle = angle;
                let m = back(&map);
                assert!(angle == 180.0 || !own(&m), "{angle}° should replace the model's shading");
            }
        }
        // the Roblox upload too
        let m = crate::mesh::load_model(&cube_file("round.glb", &round_cube())).unwrap();
        assert!(m.pos.iter().zip(&m.normal).all(|(p, n)| p.normalize().dot(*n) > 0.999));
    }

    /// Missing or inside-out normals in a file never reach the picture: those
    /// triangles are smoothed the way every model used to be.
    #[test]
    fn bad_model_normals_are_replaced() {
        let shade = |m: TriMesh| {
            let mut c = ModelCache::default();
            c.insert("m", m);
            let o = prop("m".into(), Vec3::ONE);
            let w = crate::mesh::world_mesh(&o, &[], &mut c);
            crate::mesh::object_normals(&o, &w.mesh, &w.pos)
        };
        let plain = shade(crate::mesh::unit_box());
        let mut inside_out = round_cube();
        inside_out.normal.iter_mut().for_each(|n| *n = -*n);
        assert_eq!(shade(inside_out), plain);
        let mut gap = round_cube();
        let t = gap.tris[0];
        gap.normal[t[1] as usize] = Vec3::ZERO;
        let cn = shade(gap);
        assert_eq!(cn[0], plain[0], "a triangle with a missing normal is smoothed");
        assert_ne!(cn[11], plain[11], "the others keep theirs");
    }

    /// `vn` lines of an OBJ are used, for a single model and a map import alike.
    #[test]
    fn obj_normals_are_read() {
        let p = out_dir("own_normals").join("tri.obj");
        std::fs::write(&p, "o t\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvn 0 0.6 0.8\nvn 0 0 1\nf 1//1 2//2 3//1\n").unwrap();
        let want = [Vec3::new(0.0, 0.6, 0.8), Vec3::Z, Vec3::new(0.0, 0.6, 0.8)];
        let m = crate::mesh::load_model(&p.to_string_lossy()).unwrap();
        assert_eq!(m.tris[0].map(|v| m.normal[v as usize]), want);
        let mut map = Map::default();
        crate::scene_import::import(&mut map, &p, &crate::scene_import::ImportOpts { scale: 1.0, apply: true, replace: false }, Vec3::ONE).unwrap();
        let w = crate::mesh::world_mesh(&map.objects[0], &[], &mut ModelCache::default());
        assert!(w.tri_cn[0].unwrap().iter().zip(want).all(|(a, b)| a.dot(b) > 0.9999));
    }

    /// Smooth and flat spheres both draw, and they don't look the same.
    #[test]
    fn smooth_sphere_renders_differently() {
        use crate::view3d::{Camera, RenderOpts, Renderer};
        let shot = |angle: f32| {
            let mut map = Map::default();
            let mut b = Object::brush(Shape::Sphere, Vec3::splat(6.0), Vec3::ZERO, [200, 120, 80], Material::Plastic);
            b.smooth_angle = angle;
            map.add(b);
            let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
            let ctx = eframe::egui::Context::default();
            let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(200.0, 200.0));
            let cam = Camera::looking_at(Vec3::new(0.0, 4.0, 12.0), Vec3::ZERO);
            let opts = RenderOpts { fov: 60.0, grid: 1.0, plane_y: -10.0, show_grid: false, outlines: false, bg: [0, 0, 0], scale: 1.0, filter: true, lighting: Default::default() };
            let mut r = Renderer::default();
            let mut tc = crate::texture::TexCache::default();
            r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
            r.pixels().2.to_vec()
        };
        let (flat, smooth) = (shot(0.0), shot(180.0));
        let drawn = |px: &[u8]| px.chunks_exact(4).filter(|p| p[0] > 0 || p[1] > 0 || p[2] > 0).count();
        assert!(drawn(&flat) > 2000 && drawn(&smooth) > 2000);
        let diff = flat.chunks_exact(4).zip(smooth.chunks_exact(4)).filter(|(a, b)| a[..3] != b[..3]).count();
        assert!(diff > 500, "smooth shading changed only {diff} pixels");
        // flat shading has few distinct shades (one per facet); smooth has many more
        let shades = |px: &[u8]| px.chunks_exact(4).map(|p| (p[0], p[1], p[2])).collect::<std::collections::HashSet<_>>().len();
        assert!(shades(&smooth) > shades(&flat), "{} vs {}", shades(&smooth), shades(&flat));
    }

    /// The Unity OBJ gets one normal per corner, smooth where the object is.
    #[test]
    fn unity_obj_has_corner_normals() {
        let mut map = Map::default();
        map.add(Object::brush(Shape::Cylinder, Vec3::new(4.0, 6.0, 4.0), Vec3::ZERO, [200; 3], Material::Plastic));
        let dir = out_dir("smooth_unity");
        crate::export_unity::export(&map, &mut ModelCache::default(), &Settings::default(), &dir.join("smooth.obj")).unwrap();
        let text = std::fs::read_to_string(dir.join("smooth.obj")).unwrap();
        let normals: std::collections::HashSet<String> = text.lines().filter(|l| l.starts_with("vn ")).map(|l| l.to_string()).collect();
        let faces = text.lines().filter(|l| l.starts_with("f ")).count();
        // a flat cylinder side has one normal per side; smooth corners point many ways
        assert!(normals.len() > faces / 2, "{} distinct normals for {faces} triangles", normals.len());
    }
}

mod modeling_tools {
    use super::*;
    use crate::polymesh::{box_poly, inset, loop_cut, subdivide};

    /// Every edge is shared by exactly two faces (no holes, no cracks).
    fn closed(faces: &[Vec<u32>]) -> bool {
        crate::edge_loops::edge_faces(faces).values().all(|f| f.len() == 2)
    }

    #[test]
    fn inset_shrinks_faces_with_a_ring() {
        let (mut v, mut f) = box_poly(Vec3::splat(4.0));
        let top = f.iter().position(|face| face.iter().all(|&i| v[i as usize].y > 1.9)).unwrap();
        let src = inset(&mut v, &mut f, &[top], 0.5);
        assert_eq!(f.len(), 10);
        assert_eq!(src.len(), 10);
        assert!(src[6..].iter().all(|s| *s == top), "the ring comes from the top face");
        assert!(closed(&f));
        for &i in &f[top] {
            let p = v[i as usize];
            assert!((p.y - 2.0).abs() < 1e-5 && (p.x.abs() - 1.5).abs() < 1e-4 && (p.z.abs() - 1.5).abs() < 1e-4, "{p:?}");
        }
        // too far: stays inside the face
        let (mut v, mut f) = box_poly(Vec3::splat(4.0));
        inset(&mut v, &mut f, &[top], 50.0);
        assert!(f[top].iter().all(|&i| v[i as usize].x.abs() < 2.0 && v[i as usize].z.abs() < 2.0));
    }

    #[test]
    fn subdivide_keeps_or_rounds_the_shape() {
        let (mut v, mut f) = box_poly(Vec3::splat(4.0));
        let src = subdivide(&mut v, &mut f, false);
        assert_eq!(f.len(), 24);
        assert_eq!(src.iter().filter(|s| **s == 0).count(), 4);
        assert!(closed(&f));
        assert!(v.iter().all(|p| p.abs().max_element() <= 2.0 + 1e-5) && v.iter().any(|p| (p.abs() - Vec3::splat(2.0)).length() < 1e-5), "same box");
        let (mut v, mut f) = box_poly(Vec3::splat(4.0));
        subdivide(&mut v, &mut f, true);
        subdivide(&mut v, &mut f, true);
        assert_eq!(f.len(), 96);
        assert!(closed(&f));
        // rounded: the corners pull in toward a sphere-ish shape
        let r: Vec<f32> = v.iter().map(|p| p.length()).collect();
        let (mn, mx) = r.iter().fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
        assert!(mx < 2.0 * 3f32.sqrt() * 0.8, "corners rounded off: {mx}");
        assert!(mx / mn < 1.5, "roughly round: {mn}..{mx}");
    }

    #[test]
    fn loop_cut_goes_round_and_stays_closed() {
        let (mut v, mut f) = box_poly(Vec3::splat(4.0));
        let top = f.iter().position(|face| face.iter().all(|&i| v[i as usize].y > 1.9)).unwrap();
        let e = [f[top][0], f[top][1]];
        let src = loop_cut(&mut v, &mut f, e).unwrap();
        assert_eq!(f.len(), 10, "four faces round the cube split in two");
        assert_eq!(v.len(), 12, "four new vertices");
        assert_eq!(src.len(), 10);
        assert!(closed(&f));
        assert!(f.iter().all(|face| face.len() == 4), "a clean ring of quads");
        assert!(loop_cut(&mut v, &mut f, [0, 999]).is_none());
        // a strip that ends at a bigger face: that face takes the new vertex (no crack)
        let (mut v, mut f) = box_poly(Vec3::splat(4.0));
        let top = f.iter().position(|face| face.iter().all(|&i| v[i as usize].y > 1.9)).unwrap();
        inset(&mut v, &mut f, &[top], 0.5);
        let ring_quad = f.iter().position(|face| face.len() == 4 && face.iter().filter(|&&i| v[i as usize].y > 1.9).count() == 4 && face.iter().any(|&i| v[i as usize].x.abs() > 1.9)).unwrap();
        let q = f[ring_quad].clone();
        // the ring quad's short edge (one outer corner, one inner corner)
        let k = (0..4).find(|&i| (v[q[i] as usize].x.abs() > 1.9) != (v[q[(i + 1) % 4] as usize].x.abs() > 1.9)).unwrap();
        loop_cut(&mut v, &mut f, [q[k], q[(k + 1) % 4]]).unwrap();
        assert!(closed(&f), "no cracks where the strip meets other faces");
    }

    /// In the editor: face textures stay on their faces through the new tools.
    #[test]
    fn tools_keep_face_textures() {
        let ctx = eframe::egui::Context::default();
        let mut app = crate::app::AnvilApp::with_context(&ctx);
        let tex = app.map.add_texture(TextureDef::new("t".into(), "t.png".into()));
        let (v, f) = box_poly(Vec3::splat(4.0));
        let top = f.iter().position(|face| face.iter().all(|&i| v[i as usize].y > 1.9)).unwrap();
        let mut o = Object::new(Kind::Mesh { verts: v, faces: f }, Vec3::ZERO, [200; 3], Material::Plastic);
        *o.face_tex_mut(top) = Some(crate::map::FaceTex { texture: Some(tex), params: Default::default(), uv: None });
        let id = app.map.add(o);
        app.selection = vec![id];
        app.toggle_edit();
        app.set_edit_mode(2);
        app.edit.as_mut().unwrap().faces = vec![top];
        app.edit_inset();
        let textured = |app: &crate::app::AnvilApp| app.map.get(id).unwrap().face_tex.iter().filter(|t| t.is_some()).count();
        assert_eq!(textured(&app), 5, "the inner face and its ring keep the texture");
        app.edit_subdivide(false);
        assert_eq!(textured(&app), 20);
        let Kind::Mesh { faces, .. } = &app.map.get(id).unwrap().kind else { panic!() };
        assert_eq!(faces.len(), 40);
        app.undo();
        app.undo();
        let Kind::Mesh { faces, .. } = &app.map.get(id).unwrap().kind else { panic!() };
        assert_eq!(faces.len(), 6, "undo steps back through both");
    }
}

/// A material a plugin downloaded lands in the map's textures with all its
/// maps, selected and shown, as one undo step.
#[test]
fn plugin_material_joins_the_texture_library() {
    let ctx = eframe::egui::Context::default();
    let mut app = crate::app::AnvilApp::with_context(&ctx);
    let before = app.map.textures.len();
    let out = crate::plugins::Outcome {
        textures: vec![crate::plugins::TexImport {
            name: "Metal 049 A".into(),
            color: "C:/p/Metal049A_1K-JPG_Color.jpg".into(),
            normal: "C:/p/Metal049A_1K-JPG_NormalGL.jpg".into(),
            roughness: "C:/p/Metal049A_1K-JPG_Roughness.jpg".into(),
            metalness: "C:/p/Metal049A_1K-JPG_Metalness.jpg".into(),
        }],
        ..Default::default()
    };
    app.apply_plugin_imports(&out);
    assert_eq!(app.map.textures.len(), before + 1);
    let t = app.map.textures.last().unwrap();
    assert_eq!((t.name.as_str(), t.image.as_str()), ("Metal 049 A", "C:/p/Metal049A_1K-JPG_Color.jpg"));
    assert!(t.normal_map.ends_with("NormalGL.jpg") && t.roughness_map.ends_with("Roughness.jpg") && t.metalness_map.ends_with("Metalness.jpg") && t.metallic);
    assert_eq!(app.active_texture, Some(t.id));
    assert!(app.show_textures);
    app.undo();
    assert_eq!(app.map.textures.len(), before, "one undo step");
}

mod terrain {
    use super::*;
    use crate::terrain::*;

    fn tex_file(name: &str, rgb: [u8; 3]) -> String {
        let p = out_dir("terrain").join(name);
        image::RgbImage::from_pixel(16, 16, image::Rgb(rgb)).save(&p).unwrap();
        p.to_string_lossy().to_string()
    }

    /// The grid: (n+1)^2 corners, two upward triangles per square, outline edges only.
    #[test]
    fn grid_mesh_faces_up() {
        let k = new_terrain(4, 2.0, None);
        let Kind::Terrain { cells, cell, heights, splat, .. } = &k else { panic!() };
        assert_eq!((heights.len(), splat.len()), (25, 25));
        let m = terrain_mesh(*cells, *cell, heights);
        assert_eq!((m.pos.len(), m.tris.len(), m.edges.len()), (25, 32, 16));
        for t in &m.tris {
            let [a, b, c] = t.map(|i| m.pos[i as usize]);
            assert!((b - a).cross(c - a).y > 0.0, "every triangle faces up");
        }
        let (mn, mx) = m.bounds();
        assert_eq!((mn.x, mx.x, mn.z, mx.z), (-4.0, 4.0, -4.0, 4.0), "centered on the object");
        assert_eq!(new_terrain(9999, 1.0, None).clone(), new_terrain(MAX_CELLS, 1.0, None), "size is capped");
    }

    /// Each brush mode does what it says, only inside its radius.
    #[test]
    fn brushes_sculpt_and_paint() {
        let mut k = new_terrain(20, 1.0, Some(1));
        let h = |k: &Kind, x: f32, z: f32| if let Kind::Terrain { cells, cell, heights, .. } = k { height_at(*cells, *cell, heights, x, z).unwrap() } else { 0.0 };
        let dab = |mode, at: Vec3| Dab { mode, at, radius: 4.0, strength: 1.0, dt: 0.1, level: 0.0 };
        for _ in 0..10 {
            assert!(apply(&mut k, &dab(TerrainMode::Raise, Vec3::ZERO)));
        }
        let top = h(&k, 0.0, 0.0);
        assert!(top > 2.0, "raised {top}");
        assert!(h(&k, 2.0, 0.0) > 0.0 && h(&k, 2.0, 0.0) < top, "soft falloff");
        assert_eq!(h(&k, 6.0, 0.0), 0.0, "outside the radius: untouched");
        assert_eq!(h(&k, 0.5, 0.5), h(&k, 0.5, 0.5), "between corners works");
        // smooth pulls the peak down, flatten levels it to the stroke's height
        let before = top;
        for _ in 0..10 {
            apply(&mut k, &dab(TerrainMode::Smooth, Vec3::ZERO));
        }
        assert!(h(&k, 0.0, 0.0) < before);
        for _ in 0..40 {
            apply(&mut k, &Dab { level: 1.0, ..dab(TerrainMode::Flatten, Vec3::ZERO) });
        }
        assert!((h(&k, 0.0, 0.0) - 1.0).abs() < 0.05, "{}", h(&k, 0.0, 0.0));
        for _ in 0..5 {
            apply(&mut k, &dab(TerrainMode::Lower, Vec3::new(-5.0, 0.0, 5.0)));
        }
        assert!(h(&k, -5.0, 5.0) < 0.0);
        // paint: layer 2 takes over in the middle, the weights still add up
        let Kind::Terrain { layers, .. } = &mut k else { panic!() };
        layers[1] = Some(2);
        for _ in 0..20 {
            apply(&mut k, &dab(TerrainMode::Paint(1), Vec3::ZERO));
        }
        let Kind::Terrain { splat, layers, .. } = &k else { panic!() };
        let mid = splat[10 * 21 + 10];
        assert!(mid[1] > 240 && mid[0] < 15, "{mid:?}");
        assert!(splat.iter().all(|s| (s.iter().map(|x| *x as i32).sum::<i32>() - 255).abs() <= 3), "weights add up");
        assert_eq!(splat[0], [255, 0, 0, 0], "far corner unpainted");
        let w = weights(splat, layers);
        assert!((w[10 * 21 + 10][1] - 1.0).abs() < 0.07);
        // a layer without a texture counts as nothing
        let w = weights(&[[100, 100, 55, 0]], &[Some(1), None, Some(3), None]);
        assert!((w[0][0] - 100.0 / 155.0).abs() < 1e-5 && w[0][1] == 0.0);
        // hills change the heights and keep the paint
        let painted = splat.clone();
        let mut hills = k.clone();
        add_hills(&mut hills, 5.0, 7);
        let Kind::Terrain { heights, splat, .. } = &hills else { panic!() };
        assert!(heights.iter().any(|h| h.abs() > 1.0) && *splat == painted);
    }

    /// The scene mesh: each triangle's main layer (for exports), and the
    /// per-vertex weights and ground positions the 3D view blends with.
    #[test]
    fn scene_mesh_carries_the_layers() {
        let mut map = Map::default();
        let grass = map.add_texture(TextureDef::new("grass".into(), tex_file("grass.png", [40, 200, 40])));
        let rock = map.add_texture(TextureDef::new("rock".into(), tex_file("rock.png", [200, 40, 40])));
        let mut kind = new_terrain(8, 2.0, Some(grass));
        if let Kind::Terrain { layers, splat, .. } = &mut kind {
            layers[2] = Some(rock);
            for j in 0..9 {
                for i in 5..9 {
                    splat[j * 9 + i] = [0, 0, 255, 0];
                }
            }
        }
        let id = map.add(Object::new(kind, Vec3::new(10.0, 2.0, 0.0), [255; 3], Material::Grass));
        let wm = crate::mesh::world_mesh(map.get(id).unwrap(), &map.textures, &mut ModelCache::default());
        let sp = wm.splat.as_ref().expect("terrain blends its layers");
        assert_eq!(sp.slot, [Some(0), None, Some(1), None]);
        assert_eq!((wm.texs.len(), wm.tri_tex.len(), sp.st.len(), sp.w.len()), (2, 128, 128, 81));
        for (ti, t) in wm.mesh.tris.iter().enumerate() {
            let x = t.iter().map(|&i| wm.mesh.pos[i as usize].x).sum::<f32>() / 3.0;
            if x < -1.0 {
                assert_eq!(wm.tri_tex[ti], 0, "grass side");
            } else if x > 3.0 {
                assert_eq!(wm.tri_tex[ti], 1, "rock side");
            }
            // floors' top-down mapping: u = x, v = z (in texture tiles)
            let lp = t.map(|i| wm.mesh.pos[i as usize]);
            assert_eq!(sp.st[ti], lp.map(|p| Vec2::new(p.x, p.z)));
        }
        assert!(wm.cast_shadow && wm.solid);
        // without textures it's just a plain ground (no blending, no slots)
        let mut plain = map.get(id).unwrap().clone();
        if let Kind::Terrain { layers, .. } = &mut plain.kind {
            *layers = [None; 4];
        }
        let wm = crate::mesh::world_mesh(&plain, &map.textures, &mut ModelCache::default());
        assert!(wm.splat.is_none() && wm.texs.is_empty());
    }

    /// The 3D view really blends: green on one side, red on the other, a mix between.
    #[test]
    fn view_blends_layers_per_pixel() {
        use crate::view3d::{Camera, RenderOpts, Renderer};
        let mut map = Map::default();
        let grass = map.add_texture(TextureDef::new("grass".into(), tex_file("g2.png", [40, 200, 40])));
        let rock = map.add_texture(TextureDef::new("rock".into(), tex_file("r2.png", [200, 40, 40])));
        // corners at x = -10, -5, 0, 5, 10: grass up to x = 0, rock from x = 5
        let mut kind = new_terrain(4, 5.0, Some(grass));
        if let Kind::Terrain { layers, splat, .. } = &mut kind {
            layers[1] = Some(rock);
            for j in 0..5 {
                for i in 3..5 {
                    splat[j * 5 + i] = [0, 255, 0, 0];
                }
            }
        }
        let mut t = Object::new(kind, Vec3::ZERO, [255; 3], Material::Grass);
        t.smooth_angle = 180.0;
        map.add(t);
        let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
        let ctx = eframe::egui::Context::default();
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(200.0, 200.0));
        let cam = Camera::looking_at(Vec3::new(0.0, 30.0, 0.5), Vec3::ZERO);
        let opts = RenderOpts { fov: 60.0, grid: 1.0, plane_y: -10.0, show_grid: false, outlines: false, bg: [0, 0, 0], scale: 1.0, filter: true, lighting: Default::default() };
        let mut r = Renderer::default();
        let mut tc = crate::texture::TexCache::default();
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
        let (w, _, px) = r.pixels();
        let at = |x: f32| {
            let p = cam.project(rect, 60.0, Vec3::new(x, 0.0, 0.0)).unwrap();
            let o = (p.y as usize * w + p.x as usize) * 4;
            [px[o], px[o + 1], px[o + 2]]
        };
        let (grass_px, rock_px, mid) = (at(-7.0), at(8.0), at(2.5));
        assert!(grass_px[1] > grass_px[0] * 2, "grass side is green: {grass_px:?}");
        assert!(rock_px[0] > rock_px[1] * 2, "rock side is red: {rock_px:?}");
        assert!(mid[0] > 30 && mid[1] > 30 && mid[0] < rock_px[0] && mid[1] < grass_px[1], "blended in between: {mid:?}");
    }

    /// Edit as mesh, exports and Team Create all take terrains.
    #[test]
    fn terrain_works_everywhere_else() {
        let mut map = Map::default();
        let grass = map.add_texture(TextureDef::new("grass".into(), tex_file("g3.png", [40, 200, 40])));
        let mut kind = new_terrain(6, 2.0, Some(grass));
        add_hills(&mut kind, 3.0, 1);
        let id = map.add(Object::new(kind, Vec3::ZERO, [255; 3], Material::Grass));
        let o = map.get(id).unwrap().clone();
        // as an editable mesh: one quad per square, same shape, same texture
        let m = mesh_object(&o).unwrap();
        let Kind::Mesh { verts, faces } = &m.kind else { panic!() };
        assert_eq!((verts.len(), faces.len()), (49, 36));
        assert!(m.face_tex.iter().all(|f| f.as_ref().is_some_and(|f| f.texture == Some(grass))));
        // saved and loaded
        let p = out_dir("terrain").join("t.anvil");
        map.save(&p).unwrap();
        let back = Map::load(&p).unwrap();
        assert_eq!(back.get(id).unwrap().kind, o.kind);
        // Team Create accepts it; broken ones are refused
        assert!(crate::team::validate_object(&o).is_ok());
        let mut bad = o.clone();
        if let Kind::Terrain { heights, .. } = &mut bad.kind {
            heights.pop();
        }
        assert!(crate::team::validate_object(&bad).is_err());
        // exports don't choke on it
        let dir = out_dir("terrain_export");
        crate::export_unity::export(&map, &mut ModelCache::default(), &Settings::default(), &dir.join("t.obj")).unwrap();
        assert!(std::fs::read_to_string(dir.join("t.obj")).unwrap().lines().filter(|l| l.starts_with("f ")).count() >= 72);
        let glb = crate::blender_export::scene_glb(&map, &mut ModelCache::default(), 1.0);
        assert!(glb.len() > 1000);
        // the app: Tab turns it into a mesh, one undo turns it back
        let ctx = eframe::egui::Context::default();
        let mut app = crate::app::AnvilApp::with_context(&ctx);
        app.map = map.clone();
        app.selection = vec![id];
        app.toggle_edit();
        assert!(matches!(app.map.get(id).unwrap().kind, Kind::Mesh { .. }) && app.edit.is_some());
        // New terrain: selected, one undo step
        app.edit = None;
        let n = app.map.objects.len();
        app.add_terrain();
        let t = app.map.get(*app.selection.first().unwrap()).unwrap();
        assert!(matches!(t.kind, Kind::Terrain { .. }) && app.map.objects.len() == n + 1);
        app.undo();
        assert_eq!(app.map.objects.len(), n);
    }

    /// Painted hills, saved as a picture (target/.../terrain/hills.png) to look at.
    #[test]
    fn painted_hills_render() {
        use crate::view3d::{Camera, RenderOpts, Renderer};
        let mut map = Map::default();
        let checker = |name: &str, a: [u8; 3], b: [u8; 3]| {
            let p = out_dir("terrain").join(name);
            image::RgbImage::from_fn(32, 32, |x, y| image::Rgb(if (x / 8 + y / 8) % 2 == 0 { a } else { b })).save(&p).unwrap();
            p.to_string_lossy().to_string()
        };
        let grass = map.add_texture(TextureDef::new("grass".into(), checker("cg.png", [50, 160, 50], [70, 190, 60])));
        let rock = map.add_texture(TextureDef::new("rock".into(), checker("cr.png", [120, 110, 100], [150, 140, 130])));
        let mut kind = new_terrain(48, 2.0, Some(grass));
        add_hills(&mut kind, 10.0, 3);
        if let Kind::Terrain { layers, .. } = &mut kind {
            layers[1] = Some(rock);
        }
        for k in 0..30 {
            let a = k as f32 * 0.4;
            apply(&mut kind, &Dab { mode: TerrainMode::Paint(1), at: Vec3::new(a.cos() * 25.0, 0.0, a.sin() * 25.0), radius: 8.0, strength: 1.0, dt: 0.1, level: 0.0 });
        }
        map.add(Object::new(kind, Vec3::ZERO, [255; 3], Material::Grass));
        let scene = crate::mesh::build_scene(&map, &mut ModelCache::default());
        let ctx = eframe::egui::Context::default();
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(480.0, 320.0));
        let cam = Camera::looking_at(Vec3::new(0.0, 45.0, 70.0), Vec3::ZERO);
        let opts = RenderOpts { fov: 60.0, grid: 1.0, plane_y: -50.0, show_grid: false, outlines: false, bg: [20, 24, 30], scale: 1.0, filter: true, lighting: Default::default() };
        let mut r = Renderer::default();
        let mut tc = crate::texture::TexCache::default();
        r.render(&ctx, rect, &cam, &opts, &scene, &[], &HashMap::new(), &mut tc);
        let (w, h, px) = r.pixels();
        let img = image::RgbaImage::from_raw(w as u32, h as u32, px.to_vec()).unwrap();
        img.save(out_dir("terrain").join("hills.png")).unwrap();
        let drawn = px.chunks_exact(4).filter(|p| p[..3] != [20, 24, 30]).count();
        assert!(drawn > w * h / 3, "{drawn}");
    }
}
