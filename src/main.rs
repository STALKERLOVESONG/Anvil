#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autosave;
mod bake;
mod blender_export;
mod branding;
mod bsp;
mod bsp_ui;
mod building;
mod clipboard;
mod cloud;
mod collide;
mod content_ui;
mod controls_ui;
mod csg;
mod edge_loops;
mod editmode;
mod entities;
mod export_mustard;
mod export_roblox;
mod export_unity;
mod faces_ui;
mod fbx;
mod footlong_prefabs;
mod footlong_surfaces;
mod fsx;
mod game_pull;
mod gizmo;
mod glb;
mod gltf;
mod grab_line;
mod gun_maker;
mod gun_maker_ui;
mod gun_ref;
mod gun_settings_ui;
mod hand_pose_ui;
mod hand_poses;
mod hiding;
mod item_maker;
mod item_maker_ui;
mod keymap;
mod knife;
mod lighting;
mod lightmap;
mod lightmap_ui;
mod livesync;
mod mag_rounds;
mod maker_ref;
mod map;
mod mcp;
mod mesh;
mod mesh_convert;
mod mesh_csg;
mod mesh_openings;
mod model_alpha;
mod model_parts;
mod model_parts_ui;
mod mount;
mod outliner;
mod package;
mod play_export;
mod playtest;
mod plugin_panels;
mod plugin_web;
mod plugins;
mod polymesh;
mod postfx;
mod previews;
mod room;
mod scatter;
mod scene_import;
mod scene_import_ui;
mod secure;
mod settings;
mod sosig_picker;
mod source;
mod stairs;
mod team;
mod team_ui;
mod terrain;
mod text;
mod texture;
mod themes;
mod thumbs;
mod tool_panel;
mod trim;
mod updater;
mod uv_editor;
mod view2d;
mod view3d;
mod windows;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod ui_shots;

use eframe::egui;

fn main() -> eframe::Result<()> {
    // `anvil.exe --mcp`: the map-building server for AI assistants (no window)
    if std::env::args().any(|a| a == "--mcp") {
        mcp::serve();
        return Ok(());
    }
    // `anvil.exe --export-mustard <map.anvil> <out.mustard> [--bake] [--preset indoor|outdoor]`: a Footlong
    // level pack, no window (--bake: with baked lighting, using the Footlong bake settings; --preset: the
    // H3VR2 indoor preset (no sun, black ambient: roofed levels) or outdoor preset instead of the saved ones)
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--export-mustard") {
        let (Some(src), Some(dst)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("usage: anvil --export-mustard <map.anvil> <out.mustard> [--bake] [--preset indoor|outdoor]");
            std::process::exit(2);
        };
        let bake = args.iter().any(|a| a == "--bake");
        let preset = match args.iter().position(|a| a == "--preset").map(|p| args.get(p + 1).map(|s| s.as_str())) {
            None => None,
            Some(Some("indoor")) => Some(lightmap::LmSettings::h3vr2_indoor()),
            Some(Some("outdoor")) => Some(lightmap::LmSettings::h3vr2_outdoor()),
            Some(other) => {
                eprintln!("--preset must be indoor or outdoor, not {}", other.unwrap_or("nothing"));
                std::process::exit(2);
            }
        };
        let res = map::Map::load(std::path::Path::new(src)).and_then(|m| {
            let mut s = settings::Settings::load();
            if let Some(p) = preset {
                s.footlong_bake = p;
            }
            let mut models = mesh::ModelCache::default();
            let baked = if bake {
                let sun = lighting::sun_dir(s.sun_azimuth, s.sun_elevation);
                let progress = std::sync::Arc::new(lightmap::LmProgress::default());
                let p2 = progress.clone();
                let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let s2 = stop.clone();
                let watcher = std::thread::spawn(move || {
                    let mut last = String::new();
                    while !s2.load(std::sync::atomic::Ordering::Relaxed) {
                        let (stage, f) = p2.read();
                        let line = format!("{stage} {:.0}%", f * 100.0);
                        if line != last {
                            eprintln!("bake: {line}");
                            last = line;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                });
                let b = lightmap::bake(&m, &mut models, sun, &s.footlong_bake, &progress, &std::sync::atomic::AtomicBool::new(false));
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                let _ = watcher.join();
                let b = b.ok_or("bake cancelled")?;
                eprintln!("bake: {} lightmap(s), {} texels at {:.1} texels/m in {:.1} s", b.atlases.len(), b.texels, b.texels_per_meter, b.millis as f32 / 1000.0);
                Some(b)
            } else {
                None
            };
            export_mustard::export_baked(&m, &mut models, &s, baked.as_ref(), std::path::Path::new(dst))
        });
        match res {
            Ok(msg) => println!("{msg}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    // `anvil.exe --export-gun <gun.anvil | reskin:extref://... > <out.mustard>`: a Gun Maker item pack, no window
    if let Some(i) = args.iter().position(|a| a == "--export-gun") {
        let (Some(src), Some(dst)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("usage: anvil --export-gun <gun.anvil | reskin:extref://...> <out.mustard>");
            std::process::exit(2);
        };
        let m = if std::path::Path::new(src).is_file() {
            map::Map::load(std::path::Path::new(src))
        } else {
            let (kind, reskin, base) = gun_maker::parse_start(src);
            Ok(gun_maker::new_gun(base, kind, reskin))
        };
        match m.and_then(|m| gun_maker::export(&m, &mut mesh::ModelCache::default(), std::path::Path::new(dst))) {
            Ok(msg) => println!("{msg}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    // `anvil.exe --fit-rounds <in.mustard> <out.mustard>`: a gun pack's magazines given their own round layout
    if let Some(i) = args.iter().position(|a| a == "--fit-rounds") {
        let (Some(src), Some(dst)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("usage: anvil --fit-rounds <in.mustard> <out.mustard>");
            std::process::exit(2);
        };
        match std::fs::read(src).map_err(|e| format!("Couldn't read {src}: {e}")).and_then(|b| mag_rounds::fit_pack(&b)).and_then(|(b, lines)| {
            fsx::write_atomic(std::path::Path::new(dst), &b).map_err(|e| format!("Could not write {dst}: {e}"))?;
            Ok(lines)
        }) {
            Ok(lines) => lines.iter().for_each(|l| println!("{l}")),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    // `anvil.exe --grab-lines <in.mustard> <out.mustard>`: a finished gun held anywhere along its handguard
    if let Some(i) = args.iter().position(|a| a == "--grab-lines") {
        let (Some(src), Some(dst)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("usage: anvil --grab-lines <in.mustard> <out.mustard>");
            std::process::exit(2);
        };
        match std::fs::read(src).map_err(|e| format!("Couldn't read {src}: {e}")).and_then(|b| grab_line::add_to_pack(&b)).and_then(|(b, lines)| {
            fsx::write_atomic(std::path::Path::new(dst), &b).map_err(|e| format!("Could not write {dst}: {e}"))?;
            Ok(lines)
        }) {
            Ok(lines) => lines.iter().for_each(|l| println!("{l}")),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    // `anvil.exe --export-item <item.anvil | knife | hatchet ...> <out.mustard>`: an Item Maker item pack, no window
    if let Some(i) = args.iter().position(|a| a == "--export-item") {
        let (Some(src), Some(dst)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("usage: anvil --export-item <item.anvil | template> <out.mustard>");
            std::process::exit(2);
        };
        let m = if item_maker::TEMPLATES.iter().any(|(k, _)| k == src) { Ok(item_maker::template_map(src)) } else { map::Map::load(std::path::Path::new(src)) };
        match m.and_then(|m| item_maker::export(&m, &mut mesh::ModelCache::default(), std::path::Path::new(dst))) {
            Ok(msg) => println!("{msg}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    // `--gun <template> [--size w h]`: a Gun Maker window (opened from File > Gun Maker, the same size as the editor)
    let (gun, size) = gun_maker::launch_args();
    let title = if gun.is_some() {
        "Anvil Gun Maker"
    } else if item_maker::launch_arg().is_some() {
        "Anvil Item Maker"
    } else {
        "Anvil"
    };
    let mut viewport = egui::ViewportBuilder::default().with_inner_size(size.unwrap_or([1500.0, 920.0])).with_min_inner_size([900.0, 600.0]).with_title(title);
    if let Some(icon) = branding::window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("Anvil", options, Box::new(|cc| Ok(Box::new(app::AnvilApp::new(cc)))))
}
