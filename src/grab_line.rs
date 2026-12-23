//! A handguard the hand can hold anywhere along its length (H3VR2Lib "grabLines"): from the support grip to a
//! second point at its front end. Measures the handguard, writes the line, and adds one to a finished pack.

use crate::gun_maker::{GunSpec, HandPose, Point};
use crate::gun_ref;
use crate::hand_poses;
use glam::{Mat4, Quat, Vec3};
use serde_json::{json, Value};
use std::io::{Read, Write};

/// Half a hand, cm: the line's ends stay this far inside the handguard's.
const HALF_HAND: f32 = 4.5;
const STEP: f32 = 0.5;
/// How far a magazine reaches ahead of its seated point, cm.
const MAG_FRONT: f32 = 4.0;
/// Shorter than this isn't worth a line, cm.
const SHORTEST: f32 = 3.0;

/// Where the model is cut at `z`: its lowest point near the middle, and its half width.
fn slice(tris: &[[Vec3; 3]], z: f32, top: f32) -> Option<(f32, f32)> {
    let (mut low, mut half) = (f32::MAX, 0.0f32);
    for t in tris {
        let mut cut = [Vec3::ZERO; 3];
        let mut n = 0;
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if (a.z <= z) != (b.z <= z) {
                cut[n] = a.lerp(b, (z - a.z) / (b.z - a.z));
                n += 1;
            }
        }
        if n < 2 {
            continue;
        }
        let (a, b) = if cut[0].x <= cut[1].x { (cut[0], cut[1]) } else { (cut[1], cut[0]) };
        for p in [a, b] {
            if p.y < top {
                half = half.max(p.x.abs());
            }
        }
        // the piece of the cut within 1.5 cm of the middle
        if a.x < 1.5 && b.x > -1.5 {
            let w = b.x - a.x;
            for x in [-1.5f32, 1.5] {
                low = low.min(if w > 1e-6 { a.y + (b.y - a.y) * (x.clamp(a.x, b.x) - a.x) / w } else { a.y.min(b.y) });
            }
        }
    }
    (low < f32::MAX && half > 0.5).then_some((low, half))
}

/// The part of the gun a hand could hold like it holds `at` (cm, gun space): how far it runs back and forward with
/// about the same underside and width. The two ends for the hand, following the underside; None when there is no
/// room to move. `mag` = where the magazine sits: the hand stays in front of it.
pub fn span(tris: &[[Vec3; 3]], at: Vec3, mag: Option<f32>) -> Option<(Vec3, Vec3)> {
    // only what's near the line, so a long gun stays quick
    let near: Vec<[Vec3; 3]> = tris.iter().filter(|t| t.iter().map(|v| v.x.abs()).fold(f32::MAX, f32::min) < 6.0).copied().collect();
    let top = at.y + 2.0;
    let (low0, half0) = slice(&near, at.z, top)?;
    if (low0 - at.y).abs() > 8.0 {
        return None; // that isn't what the hand holds
    }
    let run = |dir: f32| {
        let (mut z, mut low, mut end) = (at.z, low0, (at.z, low0));
        // a slot or a screw hole may break the outline for a moment
        let mut gap = 0;
        while (z - at.z).abs() < 60.0 && gap < 5 {
            z += dir * STEP;
            match slice(&near, z, top) {
                Some((l, h)) if (l - low).abs() < 0.45 && (l - low0).abs() < 2.5 && h > half0 * 0.6 && h < half0 * 1.6 => {
                    (low, end, gap) = (l, (z, l), 0);
                }
                _ => gap += 1,
            }
        }
        end
    };
    let (back, front) = (run(-1.0), run(1.0));
    let clear = mag.map(|m| m + MAG_FRONT + HALF_HAND).filter(|m| *m < at.z);
    let (a, b) = ((back.0 + HALF_HAND).max(clear.unwrap_or(f32::MIN)), front.0 - HALF_HAND);
    if b - a < SHORTEST {
        return None;
    }
    // where the hand holds now stays in reach
    let (a, b) = (a.min(at.z), b.max(at.z));
    // the hand keeps its height over the underside
    let y = |z: f32| {
        let (e, w) = if z < at.z { (back, at.z - back.0) } else { (front, front.0 - at.z) };
        at.y + (e.1 - low0) * if w > 0.1 { (z - at.z).abs() / w } else { 0.0 }
    };
    Some((Vec3::new(at.x, y(a), a), Vec3::new(at.x, y(b), b)))
}

/// Triangles (cm) of the parts a support hand can hold: everything but the magazine and what moves.
fn holdable(map: &crate::map::Map, models: &mut crate::mesh::ModelCache) -> Vec<[Vec3; 3]> {
    let Some(spec) = &map.gun else { return Vec::new() };
    let mut out = Vec::new();
    for p in spec.parts.iter().filter(|p| p.role.motion().is_none()) {
        if let Some(o) = map.get(p.object).filter(|o| !o.hidden) {
            let w = crate::mesh::world_mesh(o, &map.textures, models);
            out.extend(w.mesh.tris.iter().map(|t| t.map(|i| w.pos[i as usize])));
        }
    }
    if out.is_empty() {
        if let Some(w) = gun_ref::base_model(map, models) {
            out.extend(w.mesh.tris.iter().map(|t| t.map(|i| w.pos[i as usize])));
        }
    }
    out
}

/// "Hold anywhere along the handguard": measures it and puts the support grip at its rear and the end point at its
/// front. When it can't be measured the end point goes 10 cm ahead, to be moved by hand.
pub fn hold_along(map: &mut crate::map::Map, models: &mut crate::mesh::ModelCache) -> Result<String, String> {
    let mut spec = map.gun.clone().ok_or("not a gun")?;
    let id = spec.point_object(map, Point::GripSupport).ok_or("Add the Support grip first")?;
    let (at, rot) = map.get(id).map(|o| (o.pos, o.rotation())).ok_or("Add the Support grip first")?;
    // measured from the middle of a line that's already there
    let old = spec.point_object(map, Point::SupportEnd);
    let mid = old.and_then(|e| map.get(e)).map_or(at, |e| (at + e.pos) * 0.5);
    let mag = spec.point_object(map, Point::MagSeated).and_then(|m| map.get(m)).map(|o| o.pos.z);
    let found = span(&holdable(map, models), mid, mag);
    if found.is_none() && old.is_some() {
        return Err("Couldn't measure the handguard here. Move the two ends by hand.".into());
    }
    let (a, b) = found.unwrap_or((at, at + Vec3::Z * 10.0));
    if let Some(o) = map.get_mut(id) {
        o.pos = a;
    }
    match old.and_then(|e| map.get_mut(e)) {
        Some(o) => o.pos = b,
        None => {
            crate::gun_maker::add_point(map, &mut spec, Point::SupportEnd, b, rot);
        }
    }
    map.gun = Some(spec);
    Ok(match found {
        Some(_) => format!("The hand can hold {:.0} cm of the handguard. Move G2 and G2+ to change where it starts and ends.", (b - a).length()),
        None => "Couldn't measure the handguard here: move the G2+ point to its front end.".into(),
    })
}

/// Back to holding one place: the middle of the line.
pub fn hold_one_place(map: &mut crate::map::Map) -> Result<String, String> {
    let mut spec = map.gun.clone().ok_or("not a gun")?;
    let (Some(a), Some(b)) = (spec.point_object(map, Point::GripSupport), spec.point_object(map, Point::SupportEnd)) else { return Err("There's no line to remove".into()) };
    if let Some(e) = map.get(b).map(|o| o.pos) {
        if let Some(o) = map.get_mut(a) {
            o.pos = (o.pos + e) * 0.5;
        }
    }
    spec.points.retain(|t| t.object != b);
    map.remove(&[b]);
    map.gun = Some(spec);
    Ok("The hand holds one place again".into())
}

/// Turns the support grip's `grips` entry into a line that ends at `end` (cm). The entry stays, numbered, when the
/// line can point at the same grab by its number; otherwise the line picks the grab the way the entry did and
/// carries the pose, and the entry goes (the loader gives each grab out once).
fn write(grips: &mut Vec<Value>, spec: &GunSpec, hp: &HandPose, start: (Vec3, Quat), end: Vec3) -> Option<Value> {
    let i = grips.iter().position(|g| g["point"] == Point::GripSupport.key())?;
    if hp.off || (end - start.0).length() < 1.0 {
        return None;
    }
    let (a, rot) = gun_ref::game_grip_xf(spec, Point::GripSupport, hp, start.0, start.1);
    let b = a + (end - start.0);
    let pose = |p: Vec3| json!({ "pos": [p.x / 100.0, p.y / 100.0, p.z / 100.0], "rot": [rot.x, rot.y, rot.z, rot.w] });
    let mut line = json!({ "name": "handguard", "start": pose(a), "end": pose(b), "replace": true, "slide": !hp.line_fixed });
    // a borrowed pose is only loaded ahead of time for a `grips` entry
    let borrowed = hp.custom.is_none() && hp.base.starts_with("extref://");
    let number = hp.index.or_else(|| {
        let info = gun_ref::info(&spec.base).filter(|_| borrowed)?;
        let g = gun_ref::base_grip(&info, Point::GripSupport)?;
        info.grips.iter().position(|x| std::ptr::eq(x, g)).map(|n| n as u32)
    });
    match number.filter(|_| spec.action != "semi") {
        Some(n) => {
            grips[i]["index"] = json!(n);
            line["grip"] = json!(n);
        }
        None => {
            grips.remove(i);
            line["grip"] = json!(Point::GripSupport.key());
            line["startPose"] = hand_poses::pose_json(hp);
        }
    }
    Some(line)
}

/// The gun's `grabLines` for its item file (and its `grips` changed to fit).
pub fn export(map: &crate::map::Map, spec: &GunSpec, grips: &mut Vec<Value>) -> Option<Value> {
    let at = |p| spec.point_object(map, p).and_then(|id| map.get(id));
    let (s, e) = (at(Point::GripSupport)?, at(Point::SupportEnd)?);
    let hp = spec.points.iter().find(|t| t.point == Point::GripSupport)?.pose.clone().unwrap_or_default();
    write(grips, spec, &hp, (s.pos, s.rotation()), e.pos).map(|l| json!([l]))
}

fn floats<const N: usize>(v: &Value) -> Option<[f32; N]> {
    let a: Vec<f32> = v.as_array()?.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect();
    a.try_into().ok()
}

/// A finished gun's item given a grab line on its handguard; None (and why) when it has nothing to slide along.
fn add_to_item(item: &mut Value, model: impl Fn(&str) -> Option<Vec<u8>>) -> Result<String, String> {
    if item["grabLines"].as_array().is_some_and(|l| !l.is_empty()) {
        return Err("has a grab line already".into());
    }
    let mut grips = item["grips"].as_array().cloned().unwrap_or_default();
    let entry = grips.iter().find(|g| g["point"] == "grip_support").cloned().ok_or("no support grip")?;
    let point = |k: &str| Some(Vec3::from(floats::<3>(&item["points"][k]["pos"])?) * 100.0);
    let at = point("grip_support").ok_or("no support grip point")?;
    if point("grip_main").is_some_and(|m| (m - at).length() < 9.0) {
        return Err("the support hand holds the pistol grip".into());
    }
    let turn = floats::<4>(&item["points"]["grip_support"]["rot"]).map_or(Quat::IDENTITY, |q| Quat::from_array(q).normalize());
    let spec = GunSpec { base: item["base"].as_str().unwrap_or("").into(), action: item["action"].as_str().unwrap_or("").into(), ..GunSpec::default() };
    let pose = &entry["pose"];
    let bones = |k: &str| serde_json::from_value::<hand_poses::Hand>(pose[k].clone()).ok().filter(|h| h.valid());
    let hp = HandPose {
        base: pose["base"].as_str().unwrap_or("").into(),
        curl: floats::<5>(&pose["curl"]).unwrap_or_default(),
        trigger_finger: pose["triggerFinger"].as_bool().unwrap_or(false),
        rotate: entry["rotate"].as_bool().unwrap_or(false),
        index: entry["index"].as_u64().map(|n| n as u32),
        rake: entry["rake"].as_f64().map(|r| r as f32),
        off: entry["off"].as_bool().unwrap_or(false),
        custom: bones("right").map(|right| hand_poses::CustomPose { name: String::new(), right, left: bones("left") }),
        ..HandPose::default()
    };
    if !hp.rotate && gun_ref::info(&spec.base).is_none() {
        return Err(format!("read {} from your game files in the Gun Maker first", gun_ref::short(&spec.base)));
    }
    let mut tris = Vec::new();
    for p in item["parts"].as_array().into_iter().flatten().filter(|p| p["follow"].as_str().is_none_or(|f| f == "root")) {
        let Some(t) = p["model"].as_str().filter(|_| p["role"] != "magazine").and_then(&model).and_then(|b| crate::mag_rounds::glb_triangles(&b)) else { continue };
        let q = floats::<4>(&p["pivot"]["rot"]).map_or(Quat::IDENTITY, |q| Quat::from_array(q).normalize());
        let m = Mat4::from_rotation_translation(q, floats::<3>(&p["pivot"]["pos"]).map_or(Vec3::ZERO, Vec3::from));
        tris.extend(t.iter().map(|t| t.map(|v| m.transform_point3(v) * 100.0)));
    }
    let (a, b) = span(&tris, at, point("mag_seated").map(|m| m.z)).ok_or("nothing even to hold along there")?;
    let line = write(&mut grips, &spec, &hp, (a, turn), b).ok_or("its support grab is off")?;
    item["grips"] = json!(grips);
    item["grabLines"] = json!([line]);
    Ok(format!("the hand holds {:.0} cm, from {:.1} to {:.1} cm ahead of the origin", (b - a).length(), a.z, b.z))
}

type PackFile = (String, Vec<u8>, zip::CompressionMethod);

fn unpack(bytes: &[u8]) -> Result<Vec<PackFile>, String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        let mut b = Vec::new();
        f.read_to_end(&mut b).map_err(|e| e.to_string())?;
        files.push((f.name().to_string(), b, f.compression()));
    }
    Ok(files)
}

fn repack(files: Vec<PackFile>) -> Result<Vec<u8>, String> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, b, m) in files {
        let o = zip::write::SimpleFileOptions::default().compression_method(m).last_modified_time(zip::DateTime::default());
        zw.start_file(name, o).map_err(|e| e.to_string())?;
        zw.write_all(&b).map_err(|e| e.to_string())?;
    }
    Ok(zw.finish().map_err(|e| e.to_string())?.into_inner())
}

/// The guns in a pack: which file each is, and its item.
fn guns(files: &[PackFile]) -> Result<Vec<(usize, Value)>, String> {
    let mut out = Vec::new();
    for (i, f) in files.iter().enumerate().filter(|(_, f)| f.0.starts_with("items/") && f.0.ends_with(".json")) {
        let text = f.1.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&f.1);
        let item: Value = serde_json::from_slice(text).map_err(|e| format!("{}: {e}", f.0))?;
        if item["kind"].as_str().unwrap_or("gun") == "gun" {
            out.push((i, item));
        }
    }
    Ok(out)
}

/// `--grab-lines`: every gun of a finished pack that has a handguard gets a line on it. Everything else stays.
pub fn add_to_pack(bytes: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut files = unpack(bytes)?;
    let mut said = Vec::new();
    for (i, mut item) in guns(&files)? {
        let r = add_to_item(&mut item, |p| files.iter().find(|f| f.0 == p).map(|f| f.1.clone()));
        if r.is_ok() {
            files[i].1 = serde_json::to_vec_pretty(&item).map_err(|e| e.to_string())?;
        }
        said.push(format!("{}: {}", item["id"].as_str().unwrap_or("?"), r.unwrap_or_else(|e| format!("left as it is ({e})"))));
    }
    Ok((repack(files)?, said))
}

/// Puts this map's own hand poses (and its handguard line) into a finished pack of the same gun. Grips without a
/// pose of their own, and everything else in the pack, stay as they are there.
pub fn hands_into_pack(map: &crate::map::Map, bytes: &[u8]) -> Result<(Vec<u8>, String), String> {
    let mut spec = map.gun.clone().ok_or("not a gun")?;
    let id = crate::export_mustard::slug(&spec.id);
    let mut files = unpack(bytes)?;
    let mut all = guns(&files)?;
    let n = all.iter().position(|(_, g)| g["id"] == id.as_str()).ok_or_else(|| format!("That pack has no gun with the id \"{id}\""))?;
    let (file, mut item) = all.swap_remove(n);
    let theirs = item["grips"].as_array().cloned().unwrap_or_default();
    // the pack may have picked a grab by its number since
    for t in spec.points.iter_mut().filter(|t| t.point.is_grip()) {
        let hp = t.pose.get_or_insert_with(HandPose::default);
        if hp.index.is_none() {
            hp.index = theirs.iter().find(|g| g["point"] == t.point.key()).and_then(|g| g["index"].as_u64()).map(|n| n as u32);
        }
    }
    let own: Vec<Point> = spec.points.iter().filter(|t| t.pose.as_ref().is_some_and(|p| p.custom.as_ref().is_some_and(|c| c.valid()))).map(|t| t.point).collect();
    let line = spec.point_object(map, Point::SupportEnd).is_some();
    if own.is_empty() && !line {
        return Err("No grip here has a pose of its own yet: select one and press Edit fingers on the hand".into());
    }
    if !line && own.contains(&Point::GripSupport) && item["grabLines"].as_array().is_some_and(|l| !l.is_empty()) {
        return Err("That pack's handguard can be held anywhere along it. Press \"Hold anywhere along the handguard\" here too, then try again.".into());
    }
    let mine = crate::gun_maker::item_json(map, &spec, &[]);
    let mut grips = theirs;
    let mut done = Vec::new();
    for p in own.iter().copied().chain((line && !own.contains(&Point::GripSupport)).then_some(Point::GripSupport)) {
        let at = grips.iter().position(|g| g["point"] == p.key());
        let new = mine["grips"].as_array().and_then(|l| l.iter().find(|g| g["point"] == p.key())).cloned();
        match (at, new) {
            (Some(i), Some(g)) => grips[i] = g,
            (None, Some(g)) => grips.push(g),
            // the line has it now
            (Some(i), None) => {
                grips.remove(i);
            }
            (None, None) => {}
        }
        item["points"][p.key()] = mine["points"][p.key()].clone();
        done.push(p.label());
    }
    if line {
        item["grabLines"] = mine["grabLines"].clone();
        item["points"][Point::SupportEnd.key()] = mine["points"][Point::SupportEnd.key()].clone();
    }
    item["grips"] = json!(grips);
    files[file].1 = serde_json::to_vec_pretty(&item).map_err(|e| e.to_string())?;
    Ok((repack(files)?, format!("{}{}", done.join(", "), if line { ", held anywhere along the handguard" } else { "" })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gun_maker::{self, Role};
    use crate::map::{Map, Material, Object, Shape};
    use crate::mesh::ModelCache;

    fn rifle() -> Map {
        let mut m = gun_maker::new_gun("m4", "gun", false);
        let mut spec = m.gun.clone().unwrap();
        spec.base = "extref://footlong.base/NotOnThisPC".into();
        spec.points.clear();
        // receiver, handguard (30 cm), thin barrel, magazine
        for (role, size, pos) in [
            (Role::Frame, [3.0, 9.0, 20.0], [0.0, -2.0, -10.0]),
            (Role::Foregrip, [4.4, 4.4, 30.0], [0.0, 0.0, 15.0]),
            (Role::Barrel, [1.6, 1.6, 45.0], [0.0, 0.0, 22.5]),
            (Role::Magazine, [2.2, 20.0, 6.0], [0.0, -12.0, -3.0]),
        ] {
            let id = m.add(Object::brush(Shape::Box, Vec3::from(size), Vec3::from(pos), [90; 3], Material::SmoothPlastic));
            spec.set_role(id, Some(role));
        }
        gun_maker::add_point(&mut m, &mut spec, Point::GripMain, Vec3::new(0.0, -9.0, -17.0), Quat::IDENTITY);
        gun_maker::add_point(&mut m, &mut spec, Point::GripSupport, Vec3::new(0.0, -1.0, 12.0), Quat::IDENTITY);
        m.gun = Some(spec);
        m
    }

    fn item(m: &Map) -> Value {
        gun_maker::item_json(m, m.gun.as_ref().unwrap(), &[])
    }

    #[test]
    fn the_line_runs_along_the_handguard_and_no_further() {
        let mut m = rifle();
        assert!(item(&m).get("grabLines").is_none());
        let msg = hold_along(&mut m, &mut ModelCache::default()).unwrap();
        // 21 cm, measured in half-centimetre steps
        assert!(msg.contains("20 cm") || msg.contains("21 cm"), "{msg}");
        let z = |p| m.get(m.gun.as_ref().unwrap().point_object(&m, p).unwrap()).unwrap().pos;
        assert!((z(Point::GripSupport) - Vec3::new(0.0, -1.0, 4.5)).length() < 0.6, "{:?}", z(Point::GripSupport));
        assert!((z(Point::SupportEnd) - Vec3::new(0.0, -1.0, 25.5)).length() < 0.6, "{:?}", z(Point::SupportEnd));
        let v = item(&m);
        let l = &v["grabLines"][0];
        assert_eq!((l["grip"].as_str(), l["replace"].as_bool(), l["slide"].as_bool()), (Some("grip_support"), Some(true), Some(true)));
        assert!((l["end"]["pos"][2].as_f64().unwrap() - 0.255).abs() < 0.006);
        // the loader hands each grab out once: the line has it now
        assert!(v["grips"].as_array().unwrap().iter().all(|g| g["point"] != "grip_support"));
        assert_eq!(l["startPose"]["base"], "");
        // measured again: the same place
        hold_along(&mut m, &mut ModelCache::default()).unwrap();
        assert!((item(&m)["grabLines"][0]["end"]["pos"][2].as_f64().unwrap() - 0.255).abs() < 0.006);
        // and back to one place
        hold_one_place(&mut m).unwrap();
        assert!(item(&m).get("grabLines").is_none());
        assert!(item(&m)["grips"].as_array().unwrap().iter().any(|g| g["point"] == "grip_support"));
    }

    #[test]
    fn a_numbered_grab_keeps_its_entry_and_a_still_hand_says_so() {
        let mut m = rifle();
        hold_along(&mut m, &mut ModelCache::default()).unwrap();
        let t = m.gun.as_mut().unwrap().points.iter_mut().find(|t| t.point == Point::GripSupport).unwrap();
        t.pose = Some(HandPose { index: Some(3), line_fixed: true, rotate: true, ..HandPose::default() });
        let v = item(&m);
        assert_eq!(v["grabLines"][0]["grip"], 3);
        assert_eq!(v["grabLines"][0]["slide"], false);
        assert!(v["grabLines"][0].get("startPose").is_none(), "the entry has the pose");
        assert_eq!(v["grips"].as_array().unwrap().iter().find(|g| g["point"] == "grip_support").unwrap()["index"], 3);
        // a self-loading conversion makes its own fore-end grab: no number for that
        m.gun.as_mut().unwrap().action = "semi".into();
        assert_eq!(item(&m)["grabLines"][0]["grip"], "grip_support");
    }

    #[test]
    fn a_finished_pack_gets_a_line_and_keeps_the_rest() {
        let mut m = rifle();
        let t = m.gun.as_mut().unwrap().points.iter_mut().find(|t| t.point == Point::GripSupport).unwrap();
        t.pose = Some(HandPose { rotate: true, ..HandPose::default() });
        let pack = gun_maker::pack_bytes(&m, &mut ModelCache::default()).unwrap();
        let (out, said) = add_to_pack(&pack).unwrap();
        assert!(said.iter().any(|s| s.contains("20 cm") || s.contains("21 cm")), "{said:?}");
        let read = |b: &[u8]| {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(b.to_vec())).unwrap();
            (0..z.len())
                .map(|i| {
                    let mut f = z.by_index(i).unwrap();
                    let mut v = Vec::new();
                    f.read_to_end(&mut v).unwrap();
                    (f.name().to_string(), v)
                })
                .collect::<Vec<_>>()
        };
        let (a, b) = (read(&pack), read(&out));
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.0, y.0);
            assert!(x.1 == y.1 || x.0.starts_with("items/"), "{} changed", x.0);
        }
        assert!(add_to_pack(&out).unwrap().1.iter().any(|s| s.contains("already")), "not twice");
    }

    #[test]
    fn own_poses_go_into_a_finished_pack_and_the_rest_stays() {
        let mut m = rifle();
        let pack = gun_maker::pack_bytes(&m, &mut ModelCache::default()).unwrap();
        // what was done to the pack since: a mount, and the main grip on another grab
        let mut files = unpack(&pack).unwrap();
        let (i, mut item) = guns(&files).unwrap().remove(0);
        item["mountsAdd"] = json!([{ "name": "_StockMount" }]);
        let g = item["grips"].as_array_mut().unwrap().iter_mut().find(|g| g["point"] == "grip_main").unwrap();
        (g["index"], g["rake"]) = (json!(4), json!(12.5));
        files[i].1 = serde_json::to_vec(&item).unwrap();
        let pack = repack(files).unwrap();
        assert!(hands_into_pack(&m, &pack).is_err(), "nothing of its own to put in");
        let own = |m: &mut Map, p: Point| {
            let t = m.gun.as_mut().unwrap().points.iter_mut().find(|t| t.point == p).unwrap();
            t.pose = Some(HandPose { custom: Some(hand_poses::CustomPose { name: "x".into(), right: hand_poses::tests::hand(), left: None }), ..HandPose::default() });
        };
        own(&mut m, Point::GripSupport);
        let read = |b: &[u8]| guns(&unpack(b).unwrap()).unwrap().remove(0).1;
        let grip = |v: &Value, p: &str| v["grips"].as_array().unwrap().iter().find(|g| g["point"] == p).cloned();
        let v = read(&hands_into_pack(&m, &pack).unwrap().0);
        assert_eq!(v["mountsAdd"][0]["name"], "_StockMount");
        assert_eq!(grip(&v, "grip_main").unwrap()["rake"], 12.5, "a grip without its own pose stays");
        assert_eq!(grip(&v, "grip_support").unwrap()["pose"]["right"]["pos"].as_array().unwrap().len(), 26);
        // the main grip too: still on the grab the pack picked
        own(&mut m, Point::GripMain);
        hold_along(&mut m, &mut ModelCache::default()).unwrap();
        let v = read(&hands_into_pack(&m, &pack).unwrap().0);
        assert_eq!(grip(&v, "grip_main").unwrap()["index"], 4);
        assert!(grip(&v, "grip_support").is_none());
        assert_eq!(v["grabLines"][0]["startPose"]["right"]["rot"].as_array().unwrap().len(), 26);
        // another gun's pack
        m.gun.as_mut().unwrap().id = "someone_else".into();
        assert!(hands_into_pack(&m, &pack).is_err());
    }

    #[test]
    fn nothing_to_slide_along() {
        // a pistol's front: too short
        let mut m = crate::mesh::TriMesh::default();
        m.add_box(Vec3::new(-1.4, -3.0, 0.0), Vec3::new(1.4, 1.0, 9.0));
        let t: Vec<[Vec3; 3]> = m.tris.iter().map(|t| t.map(|i| m.pos[i as usize])).collect();
        assert_eq!(span(&t, Vec3::new(0.0, -2.0, 5.0), None), None);
        // a long one with a magazine under its rear: the hand stays ahead of it
        let mut m = crate::mesh::TriMesh::default();
        m.add_box(Vec3::new(-2.0, -3.0, -10.0), Vec3::new(2.0, 1.0, 30.0));
        let t: Vec<[Vec3; 3]> = m.tris.iter().map(|t| t.map(|i| m.pos[i as usize])).collect();
        let (a, b) = span(&t, Vec3::new(0.0, -2.0, 15.0), Some(-1.0)).unwrap();
        assert!((a.z - 7.5).abs() < 0.6 && (b.z - 25.5).abs() < 0.6, "{a} {b}");
        assert_eq!(span(&[], Vec3::ZERO, None), None);
    }

    /// What `--grab-lines` does with real packs: ANVIL_PACKS = a folder of .mustard files, ANVIL_OUT = where the new ones go.
    #[test]
    #[ignore]
    fn lines_for_a_folder_of_packs() {
        let (Ok(dir), Ok(out)) = (std::env::var("ANVIL_PACKS"), std::env::var("ANVIL_OUT")) else { return };
        for e in std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "mustard")) {
            match add_to_pack(&std::fs::read(e.path()).unwrap()) {
                Ok((b, said)) => {
                    said.iter().for_each(|s| println!("{s}"));
                    if said.iter().any(|s| s.contains("the hand holds ")) {
                        std::fs::write(std::path::Path::new(&out).join(e.file_name()), b).unwrap();
                    }
                }
                Err(x) => println!("{:?}: {x}", e.file_name()),
            }
        }
    }
}
