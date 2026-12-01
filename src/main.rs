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
mod export_roblox;
mod export_unity;
mod faces_ui;
mod fsx;
mod gizmo;
mod glb;
mod gltf;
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
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1500.0, 920.0]).with_min_inner_size([900.0, 600.0]).with_title("Anvil");
    if let Some(icon) = branding::window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("Anvil", options, Box::new(|cc| Ok(Box::new(app::AnvilApp::new(cc)))))
}
