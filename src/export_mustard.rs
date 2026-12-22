//! Footlong (H3VR2) level export: a `.mustard` pack that H3VR2Lib's level
//! loader lists and plays. A pack is a zip of data only (no code):
//!
//! ```text
//! manifest.json                    pack id, name, version, the levels in it
//! levels/<slug>/level.json         spawns, sun, ambient, non-solid objects, kill height
//! levels/<slug>/geometry.glb       the textured scene (`blender_export::scene_glb_with`, PNG only)
//! levels/<slug>/lightmap-N.png     baked light (optional, see `crate::lightmap`): RGBE HDR
//! ```
//!
//! With baked lighting, every lightmapped object gets lightmap UVs (TEXCOORD_1)
//! and level.json gets "bakedLighting": the lightmaps, each object's lightmap
//! and scale/offset (by Anvil id, glTF UV convention) and light probes. The
//! level's lights and sun are then in the lightmaps already.
//!
//! Everything is in glTF space: meters, Y up, right-handed. The loader turns
//! it into Unity's left-handed space (X mirrored) itself.
//!
//! "prefabs" lists the Footlong prefabs placed from the palette (see
//! `crate::footlong_prefabs`): catalog id, glTF-space position and rotation
//! (the prefab's front is +Z) and options. No game asset goes in the pack.
//!
//! Player spawns are the spawn pads. Spawn pads and targets whose name or
//! folder contains "enemy" are enemy spawn points instead.
//!
//! Objects named `*_col` or `UCX_*` (the Unreal / Blender convention, used by
//! File > Import map model too) are collision only: level.json lists them in
//! "collisionOnly", their mesh is the collider and is written with a fully
//! see-through material, and they get no lightmap. `*_nocol` objects are
//! simply not solid (Collide off).

use crate::map::{Kind, Map, Object};
use crate::mesh::{world_mesh, ModelCache};
use crate::settings::Settings;
use glam::Vec3;
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::Path;

/// Bumped when level.json changes in a way old loaders can't read.
pub const LEVEL_FORMAT: u32 = 1;

/// Meters per stud (the same as Roblox's).
pub const METERS_PER_STUD: f32 = 0.28;

/// A pack name safe for paths and ids: lowercase letters, digits, `-` and `_`.
pub fn slug(name: &str) -> String {
    let s: String = name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(48).collect();
    let s = s.trim_matches('_').to_string();
    if s.is_empty() {
        "level".into()
    } else {
        s
    }
}

/// `*_col` / `UCX_*`: a collider that isn't drawn (see the module notes).
pub fn is_collision_only(o: &Object) -> bool {
    o.collide
        && !matches!(o.kind, Kind::Spawn { .. } | Kind::Light { .. } | Kind::Prompt { .. } | Kind::Target {} | Kind::Teleport { .. } | Kind::GamePrefab { .. })
        && crate::scene_import::is_collision_only(&o.name)
}

/// Ids of the collision-only objects.
pub fn collision_only_ids(map: &Map) -> std::collections::HashSet<u64> {
    map.objects.iter().filter(|o| !o.hidden && is_collision_only(o)).map(|o| o.id).collect()
}

fn is_enemy(map: &Map, o: &Object) -> bool {
    let folder = o.folder.map(|f| map.folder_path(f)).unwrap_or_default();
    o.name.to_lowercase().contains("enemy") || folder.to_lowercase().contains("enemy")
}

/// Where a pad or target faces (its own -Z, as the playtest has it), flat.
fn facing(o: &Object) -> [f32; 3] {
    let f = o.rotation() * Vec3::NEG_Z;
    let flat = Vec3::new(f.x, 0.0, f.z);
    let f = if flat.length_squared() > 1e-6 { flat.normalize() } else { Vec3::NEG_Z };
    [f.x, f.y, f.z]
}

fn v3(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// level.json for `map` (`k` = meters per stud).
pub fn level_json(map: &Map, models: &mut ModelCache, settings: &Settings, k: f32) -> Value {
    let mut players = Vec::new();
    let mut enemies = Vec::new();
    let mut non_solid = Vec::new();
    let mut collision_only = Vec::new();
    let mut surfaces = serde_json::Map::new();
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for o in map.objects.iter().filter(|o| !o.hidden) {
        match &o.kind {
            Kind::Spawn { size } => {
                let feet = o.to_world(Vec3::Y * size.y * 0.5) * k;
                let entry = json!({ "name": o.name, "pos": v3(feet), "forward": facing(o) });
                if is_enemy(map, o) {
                    enemies.push(entry);
                } else {
                    players.push(entry);
                }
            }
            Kind::Target {} if is_enemy(map, o) => {
                enemies.push(json!({ "name": o.name, "pos": v3(o.pos * k), "forward": facing(o) }));
            }
            Kind::Light { .. } | Kind::Prompt { .. } | Kind::Target {} | Kind::GamePrefab { .. } => {}
            _ => {
                let solid = o.collide && !matches!(o.kind, Kind::Decal { .. });
                if !solid {
                    non_solid.push(o.id);
                } else if is_collision_only(o) {
                    collision_only.push(o.id);
                }
                let wm = world_mesh(o, &map.textures, models);
                if !wm.pos.is_empty() {
                    mn = mn.min(wm.min * k);
                    mx = mx.max(wm.max * k);
                    // what bullets do on it in the game (see footlong_surfaces)
                    if solid {
                        let t = crate::footlong_surfaces::thickness_m(o, wm.min, wm.max, k);
                        surfaces.insert(o.id.to_string(), crate::footlong_surfaces::entry(o, t));
                    }
                }
            }
        }
    }
    if mn.x > mx.x {
        (mn, mx) = (Vec3::ZERO, Vec3::ZERO);
    }
    // no spawn pad: stand on top of the middle of the map
    if players.is_empty() {
        let mid = (mn + mx) * 0.5;
        players.push(json!({ "name": "default", "pos": [mid.x, mx.y, mid.z], "forward": [0.0, 0.0, -1.0] }));
    }
    let sun = crate::lighting::sun_dir(settings.sun_azimuth, settings.sun_elevation);
    let prefabs = crate::footlong_prefabs::level_json(map, k);
    let mut level = json!({
        "formatVersion": LEVEL_FORMAT,
        "name": map.name,
        "geometry": "geometry.glb",
        "units": "meters",
        "playerSpawns": players,
        "enemySpawns": enemies,
        "nonSolid": non_solid,
        "collisionOnly": collision_only,
        "surfaces": surfaces,
        "sun": { "towardSun": v3(sun), "color": [1.0, 0.96, 0.9], "intensity": 1.0 },
        "ambient": { "color": [0.55, 0.6, 0.7], "intensity": 1.0 },
        "bounds": { "min": v3(mn), "max": v3(mx) },
        "killY": mn.y - 30.0,
        "navigation": navigation_json(settings.footlong_navmesh, &non_solid),
    });
    // the game's own objects (VendOS, ATMs, doors...): references only, H3VR2Lib spawns them
    if !prefabs.is_empty() {
        level["prefabs"] = Value::Array(prefabs);
    }
    level
}

/// level.json's "navigation": H3VR2Lib builds the navmesh when the level loads,
/// with Unity's own builder (a NavMeshSurface on the level, like the game's
/// procedural levels), so sosigs walk it exactly like the game's levels.
/// The values are the game's: every H3VR2 scene's NavMeshData uses agent type 0
/// (Humanoid): radius 0.4, height 1.7, max slope 45, step 0.75 (0.55 in the hub),
/// min region area 2, voxel 0.1333 (radius / 3), tile 256. Walkable = the level's
/// solid objects (its colliders); `exclude` lists Anvil ids left out.
pub fn navigation_json(bake: bool, non_solid: &[u64]) -> Value {
    json!({
        "bake": bake,
        "agentTypeID": 0,
        "agentRadius": 0.4,
        "agentHeight": 1.7,
        "agentSlope": 45.0,
        "agentClimb": 0.75,
        "minRegionArea": 2.0,
        "voxelSize": 0.13333334,
        "tileSize": 256,
        "geometry": "colliders",
        "exclude": non_solid,
    })
}

/// The whole pack as zip bytes.
#[allow(dead_code)] // the unbaked pack (tests, plugins)
pub fn pack_bytes(map: &Map, models: &mut ModelCache, settings: &Settings) -> Result<Vec<u8>, String> {
    pack_bytes_baked(map, models, settings, None)
}

/// `pack_bytes` with baked lighting.
pub fn pack_bytes_baked(map: &Map, models: &mut ModelCache, settings: &Settings, bake: Option<&crate::lightmap::LmBake>) -> Result<Vec<u8>, String> {
    pack_bytes_for_file(map, models, settings, bake, None)
}

/// The pack's id and folder name: the export file's name when there is one (`dm_crossfire.mustard` ->
/// `anvil.dm_crossfire`), else the map's name. Every map exported before it was saved used to be
/// `anvil.untitled`, and packs with the same id hide each other in the game.
pub fn pack_slug(map_name: &str, file_stem: Option<&str>) -> String {
    match file_stem.map(slug) {
        Some(s) if s != "level" => s,
        _ => slug(map_name),
    }
}

/// `pack_bytes_baked`, named after the file it is written to (see `pack_slug`).
pub fn pack_bytes_for_file(map: &Map, models: &mut ModelCache, settings: &Settings, bake: Option<&crate::lightmap::LmBake>, file_stem: Option<&str>) -> Result<Vec<u8>, String> {
    let map = &*crate::gun_ref::without_game_assets(map); // game models stay on this PC
    let k = METERS_PER_STUD;
    let slug = pack_slug(&map.name, file_stem);
    // an unsaved map's name is "untitled": show the file's name in the game instead
    let display_name =
        if map.name.trim().is_empty() || map.name.trim().eq_ignore_ascii_case("untitled") { file_stem.map(str::to_string).unwrap_or_else(|| map.name.clone()) } else { map.name.clone() };
    let mut level = level_json(map, models, settings, k);
    let glb = crate::blender_export::scene_glb_lightmapped(map, models, k, true, bake.map(|b| std::sync::Arc::new(b.uv_map())), &collision_only_ids(map));
    let mut extra: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(b) = bake {
        level["bakedLighting"] = crate::lightmap::level_json(b);
        // the same sun and sky as the bake, for anything that isn't lightmapped
        let s = &b.settings;
        level["sun"]["color"] = json!(s.sun_color);
        level["sun"]["intensity"] = json!(if s.sun { s.sun_intensity } else { 0.0 });
        let sky = if s.environment == 0 { [0.0; 3] } else { s.sky_color.map(|c| c * s.sky_intensity) };
        level["ambient"] = json!({ "color": sky, "intensity": 1.0 });
        for (i, a) in b.atlases.iter().enumerate() {
            extra.push((format!("levels/{slug}/lightmap-{i}.png"), crate::lightmap::atlas_png(a)));
        }
    }
    let manifest = json!({
        "format": "mustard",
        "formatVersion": 1,
        "type": "level",
        "id": format!("anvil.{slug}"),
        "name": display_name,
        "version": "1.0.0",
        "generator": format!("Anvil {}", env!("CARGO_PKG_VERSION")),
        "levels": [format!("levels/{slug}/level.json")],
    });
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let deflate = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    // PNGs inside are already compressed; storing it keeps the pack checker's ratio test happy too
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let files: [(String, Vec<u8>, _); 3] = [
        ("manifest.json".into(), serde_json::to_vec_pretty(&manifest).unwrap_or_default(), deflate),
        (format!("levels/{slug}/level.json"), serde_json::to_vec_pretty(&level).unwrap_or_default(), deflate),
        (format!("levels/{slug}/geometry.glb"), glb, stored),
    ];
    for (name, bytes, opts) in files.into_iter().chain(extra.into_iter().map(|(n, b)| (n, b, stored))) {
        zw.start_file(name, opts).map_err(|e| e.to_string())?;
        zw.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    Ok(zw.finish().map_err(|e| e.to_string())?.into_inner())
}

/// Largest .mustard pack Anvil will write (H3VR2Lib accepts packs up to the same size).
pub const MAX_PACK_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Writes `<name>.mustard`. Returns a status line.
pub fn export(map: &Map, models: &mut ModelCache, settings: &Settings, path: &Path) -> Result<String, String> {
    export_baked(map, models, settings, None, path)
}

/// `export` with baked lighting.
pub fn export_baked(map: &Map, models: &mut ModelCache, settings: &Settings, bake: Option<&crate::lightmap::LmBake>, path: &Path) -> Result<String, String> {
    let stem = path.file_stem().and_then(|n| n.to_str());
    let bytes = pack_bytes_for_file(map, models, settings, bake, stem)?;
    if bytes.len() as u64 > MAX_PACK_BYTES {
        return Err(format!("the pack is {} MB; Footlong packs can be at most 2 GB (use smaller textures)", bytes.len() / 1_048_576));
    }
    crate::fsx::write_atomic(path, &bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok(format!(
        "Exported {} ({} KB{}). Copy it to the headset's Android/data/com.rustltd.h3vr2/files/H3Loader/mustard folder.",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("level.mustard"),
        bytes.len() / 1024,
        bake.map(|b| format!(", baked lighting: {} lightmap(s)", b.atlases.len())).unwrap_or_default()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Material, Shape};
    use std::io::Read as _;

    fn sample() -> Map {
        let mut m = Map::default();
        m.name = "Test Yard!".into();
        m.add(Object::brush(Shape::Box, Vec3::new(40.0, 1.0, 40.0), Vec3::new(0.0, -0.5, 0.0), [120, 120, 120], Material::Concrete));
        let mut ghost = Object::brush(Shape::Box, Vec3::new(2.0, 2.0, 2.0), Vec3::new(5.0, 1.0, 0.0), [200, 0, 0], Material::Glass);
        ghost.collide = false;
        let ghost = m.add(ghost);
        let mut pad = Object::new(Kind::Spawn { size: Vec3::new(4.0, 1.0, 4.0) }, Vec3::new(0.0, 0.5, 10.0), [0, 255, 0], Material::Plastic);
        pad.name = "Start".into();
        m.add(pad);
        let mut enemy = Object::new(Kind::Target {}, Vec3::new(0.0, 1.0, -10.0), [255, 0, 0], Material::Plastic);
        enemy.name = "Enemy 1".into();
        m.add(enemy);
        let _ = ghost;
        m
    }

    /// Exports a real map without the window (the exe may be locked by running copies):
    /// `ANVIL_MAP=<map.anvil> ANVIL_OUT=<out.mustard> cargo test --release export_map_from_env -- --ignored`
    #[test]
    #[ignore]
    fn export_map_from_env() {
        let (src, dst) = (std::env::var("ANVIL_MAP").unwrap(), std::env::var("ANVIL_OUT").unwrap());
        let map = Map::load(Path::new(&src)).unwrap();
        println!("{}", export(&map, &mut ModelCache::default(), &Settings::default(), Path::new(&dst)).unwrap());
    }

    #[test]
    fn baked_pack_has_lightmaps_and_uv2() {
        let map = sample();
        let lm = crate::lightmap::LmSettings { texels_per_meter: 2.0, samples: 8, probe_spacing: 6.0, ..Default::default() };
        let sun = crate::lighting::sun_dir(-55.0, 45.0);
        let b = crate::lightmap::bake(&map, &mut ModelCache::default(), sun, &lm, &Default::default(), &Default::default()).unwrap();
        let bytes = pack_bytes_baked(&map, &mut ModelCache::default(), &Settings::default(), Some(&b)).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = za.file_names().map(String::from).collect();
        assert!(names.contains(&"levels/test_yard/lightmap-0.png".to_string()), "{names:?}");
        let mut lj = String::new();
        za.by_name("levels/test_yard/level.json").unwrap().read_to_string(&mut lj).unwrap();
        let lv: Value = serde_json::from_str(&lj).unwrap();
        assert_eq!(lv["bakedLighting"]["lightmaps"][0]["file"], "lightmap-0.png");
        let mut glb = Vec::new();
        za.by_name("levels/test_yard/geometry.glb").unwrap().read_to_end(&mut glb).unwrap();
        let js = String::from_utf8_lossy(&glb[20..20 + u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize]).to_string();
        assert!(js.contains("TEXCOORD_1"));
    }

    #[test]
    fn pack_id_comes_from_the_file_name() {
        assert_eq!(pack_slug("untitled", Some("8jzi1r")), "8jzi1r");
        assert_eq!(pack_slug("Dm Crossfire", Some("dm_crossfire")), "dm_crossfire");
        assert_eq!(pack_slug("untitled", Some("My Map (2)")), "my_map__2");
        assert_eq!(pack_slug("Test Yard!", None), "test_yard");
        assert_eq!(pack_slug("Test Yard!", Some("!!!")), "test_yard"); // a file name with nothing usable
        let mut m = sample();
        m.name = "untitled".into();
        let bytes = pack_bytes_for_file(&m, &mut ModelCache::default(), &Settings::default(), None, Some("cumbine")).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut s = String::new();
        z.by_name("manifest.json").unwrap().read_to_string(&mut s).unwrap();
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["id"], "anvil.cumbine");
        assert_eq!(v["name"], "cumbine");
        assert!(z.by_name("levels/cumbine/level.json").is_ok());
    }

    #[test]
    fn slug_is_path_safe() {
        assert_eq!(slug("Test Yard!"), "test_yard");
        assert_eq!(slug("../../evil"), "evil");
        assert_eq!(slug("   "), "level");
    }

    #[test]
    fn level_has_game_bullet_surfaces() {
        let mut map = sample();
        // a 2 stud (0.56 m) concrete wall, a plank crate, a glass pane and a non-solid box
        let wall = map.add(Object::brush(Shape::Box, Vec3::new(20.0, 12.0, 2.0), Vec3::new(0.0, 6.0, -10.0), [200, 200, 200], Material::Concrete));
        let crate_ = map.add(Object::brush(Shape::Box, Vec3::new(4.0, 4.0, 4.0), Vec3::new(5.0, 2.0, 0.0), [160, 120, 70], Material::WoodPlanks));
        let glass = map.add(Object::brush(Shape::Box, Vec3::new(6.0, 4.0, 0.2), Vec3::new(-5.0, 4.0, 0.0), [200, 220, 255], Material::Glass));
        let mut ghost = Object::brush(Shape::Box, Vec3::new(2.0, 2.0, 2.0), Vec3::new(0.0, 1.0, 5.0), [255, 0, 0], Material::Metal);
        ghost.collide = false;
        let ghost = map.add(ghost);
        let lv = level_json(&map, &mut ModelCache::default(), &Settings::default(), METERS_PER_STUD);
        let s = &lv["surfaces"];
        assert_eq!(s[wall.to_string()]["surface"], "Concrete_200mm");
        assert_eq!(s[wall.to_string()]["material"], "Concrete");
        assert!((s[wall.to_string()]["thickness"].as_f64().unwrap() - 0.56).abs() < 1e-3);
        assert_eq!(s[crate_.to_string()]["surface"], "WoodSpruce_24mm");
        assert_eq!(s[glass.to_string()]["surface"], "SafetyGlass_Solid");
        assert!(s.get(ghost.to_string()).is_none(), "non-solid objects get no surface");
    }

    #[test]
    fn level_has_spawns_and_non_solid() {
        let map = sample();
        let lv = level_json(&map, &mut ModelCache::default(), &Settings::default(), METERS_PER_STUD);
        let p = &lv["playerSpawns"][0]["pos"];
        assert!((p[1].as_f64().unwrap() - 1.0 * 0.28).abs() < 1e-4, "feet on top of the pad: {p}");
        assert!((p[2].as_f64().unwrap() - 10.0 * 0.28).abs() < 1e-4);
        assert_eq!(lv["enemySpawns"].as_array().unwrap().len(), 1);
        assert_eq!(lv["nonSolid"].as_array().unwrap().len(), 1);
        assert!(lv["killY"].as_f64().unwrap() < -29.0);
        assert_eq!(lv["navigation"]["bake"], true);
        assert_eq!(lv["navigation"]["agentTypeID"], 0);
    }

    /// Raid maps name their pads attack_<faction>_<n> / defend_<faction>_<n>: the mode reads side and
    /// faction from the name, so both sides are player spawns with their names kept.
    #[test]
    fn raid_spawn_names_reach_level_json() {
        let mut map = sample();
        for name in ["attack_swat_1", "defend_redneck_1"] {
            let mut pad = Object::new(Kind::Spawn { size: Vec3::new(4.0, 1.0, 4.0) }, Vec3::new(0.0, 0.5, 0.0), [0, 255, 0], Material::Plastic);
            pad.name = name.into();
            map.add(pad);
        }
        let lv = level_json(&map, &mut ModelCache::default(), &Settings::default(), METERS_PER_STUD);
        let names: Vec<&str> = lv["playerSpawns"].as_array().unwrap().iter().filter_map(|s| s["name"].as_str()).collect();
        assert_eq!(names, ["Start", "attack_swat_1", "defend_redneck_1"]);
    }

    #[test]
    fn pack_is_data_only_zip() {
        let map = sample();
        let bytes = pack_bytes(&map, &mut ModelCache::default(), &Settings::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = za.file_names().map(String::from).collect();
        assert!(names.contains(&"manifest.json".to_string()));
        assert!(names.contains(&"levels/test_yard/level.json".to_string()));
        assert!(names.contains(&"levels/test_yard/geometry.glb".to_string()));
        for n in &names {
            assert!(n.ends_with(".json") || n.ends_with(".glb"), "{n}");
            assert!(!n.contains(".."));
        }
        let mut glb = Vec::new();
        za.by_name("levels/test_yard/geometry.glb").unwrap().read_to_end(&mut glb).unwrap();
        assert_eq!(&glb[0..4], b"glTF");
    }
}
