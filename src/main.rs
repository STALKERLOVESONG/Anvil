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
mod csg;
mod edge_loops;
mod editmode;
mod entities;
mod export_mustard;
mod export_roblox;
mod export_unity;
mod faces_ui;
mod fsx;
mod gizmo;
mod glb;
mod gltf;
mod gun_maker;
mod gun_maker_ui;
mod gun_ref;
mod item_maker;
mod item_maker_ui;
mod hiding;
mod knife;
mod lighting;
mod livesync;
mod map;
mod mcp;
mod mesh;
mod mesh_csg;
mod mesh_openings;
mod model_alpha;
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
mod secure;
mod settings;
mod source;
mod stairs;
mod team;
mod team_ui;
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

use eframe::egui;

fn main() -> eframe::Result<()> {
    // `anvil.exe --mcp`: the map-building server for AI assistants (no window)
    if std::env::args().any(|a| a == "--mcp") {
        mcp::serve();
        return Ok(());
    }
    // `anvil.exe --export-mustard <map.anvil> <out.mustard>`: a Footlong level pack, no window
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--export-mustard") {
        let (Some(src), Some(dst)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("usage: anvil --export-mustard <map.anvil> <out.mustard>");
            std::process::exit(2);
        };
        let res = map::Map::load(std::path::Path::new(src)).and_then(|m| export_mustard::export(&m, &mut mesh::ModelCache::default(), &settings::Settings::load(), std::path::Path::new(dst)));
        match res {
            Ok(msg) => println!("{msg}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    // `anvil.exe --export-gun <gun.anvil | glock19 | m4 ...> <out.mustard>`: a Gun Maker item pack, no window
    if let Some(i) = args.iter().position(|a| a == "--export-gun") {
        let (Some(src), Some(dst)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("usage: anvil --export-gun <gun.anvil | template> <out.mustard>");
            std::process::exit(2);
        };
        let m = if gun_maker::TEMPLATES.iter().any(|(k, _)| k == src) { Ok(gun_maker::template_map(src)) } else { map::Map::load(std::path::Path::new(src)) };
        match m.and_then(|m| gun_maker::export(&m, &mut mesh::ModelCache::default(), std::path::Path::new(dst))) {
            Ok(msg) => println!("{msg}"),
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
