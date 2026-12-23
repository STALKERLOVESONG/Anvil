//! Editor core: state, menus, library, inspector, outliner, the four
//! viewports and tool interaction. Building tools live in `building.rs`,
//! mesh editing in `editmode.rs` and the tool windows in `windows.rs`.

use crate::cloud::{self, CloudMsg};
use crate::editmode::EditState;
use crate::export_roblox;
use crate::export_unity;
use crate::map::{Kind, Map, Material, Object, Shape};
use crate::mesh::{build_scene, world_mesh, ModelCache, SceneCache, WorldMesh};
use crate::playtest::{Play, PlayInput};
use crate::plugins::{event_map, DrawCmd, Hit, Outcome, PluginHost, PluginKind, ViewInfo};
use crate::settings::{Preset, Settings};
use crate::texture::TexCache;
use crate::view2d::{self, View2D, ViewKind};
use crate::view3d::{pick_ray, ray_plane, Camera, RenderOpts, Renderer};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Key, PointerButton, Pos2, Rect, RichText, Sense, Stroke, StrokeKind};
use glam::{Mat3, Quat, Vec2, Vec3};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tool {
    Select,
    Block,
    Wall,
    Layout,
    Polygon,
    Door,
    Window,
    Trim,
    Prop,
    Decal,
    Light,
    Spawn,
    Text,
    Face,
    Knife,
    Stairs,
    Prompt,
    Teleport,
    Terrain,
    Plugin(usize),
}

impl Tool {
    pub(crate) const BASIC: [Tool; 19] = [
        Tool::Select,
        Tool::Block,
        Tool::Wall,
        Tool::Layout,
        Tool::Polygon,
        Tool::Door,
        Tool::Window,
        Tool::Trim,
        Tool::Prop,
        Tool::Decal,
        Tool::Light,
        Tool::Spawn,
        Tool::Text,
        Tool::Face,
        Tool::Knife,
        Tool::Stairs,
        Tool::Prompt,
        Tool::Teleport,
        Tool::Terrain,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Block => "Block",
            Tool::Wall => "Wall",
            Tool::Layout => "Building",
            Tool::Polygon => "Polygon",
            Tool::Door => "Door",
            Tool::Window => "Window",
            Tool::Trim => "Trim",
            Tool::Prop => "Prop",
            Tool::Decal => "Decal",
            Tool::Light => "Light",
            Tool::Spawn => "Spawn",
            Tool::Text => "Text",
            Tool::Face => "Faces",
            Tool::Knife => "Knife",
            Tool::Stairs => "Stairs",
            Tool::Prompt => "Prompt",
            Tool::Teleport => "Teleport",
            Tool::Terrain => "Terrain",
            Tool::Plugin(_) => "Plugin",
        }
    }

    /// The keymap actions that pick this tool.
    fn actions(self) -> &'static [crate::keymap::Action] {
        use crate::keymap::Action as A;
        match self {
            Tool::Select => &[A::ToolSelect, A::ToolSelect2],
            Tool::Block => &[A::ToolBlock],
            Tool::Wall => &[A::ToolWall],
            Tool::Layout => &[A::ToolBuilding],
            Tool::Polygon => &[A::ToolPolygon],
            Tool::Door => &[A::ToolDoor],
            Tool::Window => &[A::ToolWindow],
            Tool::Prop => &[A::ToolProp],
            Tool::Decal => &[A::ToolDecal],
            Tool::Light => &[A::ToolLight],
            _ => &[],
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Tool::Select => "Click to select (Shift/Ctrl+click adds), drag to move, drag the white handles to resize. Shift+drag clones.",
            Tool::Block => "Drag a rectangle in a 2D view to draw a brush.",
            Tool::Wall => "Drag a line in the Top or 3D view to draw a wall. It stays straight (every 45°); hold Ctrl for any angle.",
            Tool::Layout => "Drag a box in the Top or 3D view for a rectangular building (Alt = square). Or click corners one by one: lines stay straight (every 45°, Ctrl = any angle). Click the first point, double-click or press Enter to build. Backspace removes a point.",
            Tool::Polygon => "Click points of a closed shape, then close it (first point / double-click / Enter) to make an extruded mesh you can edit.",
            Tool::Door => "Click a wall to cut a door opening (a boolean hole). Click a floor to cut a hatch.",
            Tool::Window => "Click a wall to cut a window opening (adds a glass pane if enabled in Settings).",
            Tool::Trim => "Click a wall in the 3D view to run a trim strip along it at that height. On a building it wraps all the way around (outside or inside, whichever side you click). Ctrl = no height snapping.",
            Tool::Prop => "Click to place the selected library model (it drops the moment you press). R / Shift+R turns it 15° (Alt+R: 90°), or Alt+scroll.",
            Tool::Decal => "Click a wall or floor to stick a decal on it. Pick its image in the Textures window.",
            Tool::Light => "Click to place a point light.",
            Tool::Spawn => "Click to place a spawn point (playtest starts here).",
            Tool::Face => "Click faces of walls, floors, meshes, models or decals (Shift/Ctrl+click adds), then give just those faces a texture in the Inspector. Models and decals turn into editable meshes, textures kept.",
            Tool::Prompt => "Click to place a Roblox ProximityPrompt (\"Press E to …\"). Set its text, key, hold time and range in the Inspector.",
            Tool::Teleport => "Click to place a teleport pad, then click where it sends players. Two-way makes a pad back. Exports to Roblox with a working Script.",
            Tool::Stairs => "Click where the stairs start (bottom), then where they end (top: a floor above, the top of a wall or platform). Options and prefabs below.",
            Tool::Knife => "Drag a line across walls or meshes to cut them. Cuts the selection, or everything under the line if nothing is selected. Hold Ctrl in 2D views to skip grid snapping.",
            Tool::Text => "Type your text and pick a font below, then click a wall or the floor to place 3D text. It's saved as a mesh, so everyone sees it even without the font.",
            Tool::Terrain => "Make a terrain (New terrain below), then hold the left button on it in the 3D view to raise, lower, smooth or flatten it, or to paint up to four blended texture layers. Shift lowers.",
            Tool::Plugin(_) => "Plugin tool: click in a viewport.",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    Quad,
    /// 0 = 3D, 1 = Top, 2 = Front, 3 = Side
    Single(usize),
}

pub(crate) enum Drag {
    None,
    Move2D {
        view: usize,
        start_uv: Vec2,
        bmin_uv: Vec2,
        bmin: Vec3,
        bmax: Vec3,
        origs: Vec<(u64, Vec3)>,
    },
    Resize2D {
        view: usize,
        handle: (i32, i32),
        uv_min: Vec2,
        uv_max: Vec2,
        wmin: Vec3,
        wmax: Vec3,
        origs: Vec<Object>,
    },
    Marquee {
        view: usize,
        start: Pos2,
    },
    Create2D {
        view: usize,
        start_uv: Vec2,
    },
    Wall2D {
        view: usize,
        start: Vec3,
    },
    Move3D {
        plane_y: f32,
        start: Vec3,
        bmin: Vec3,
        bmax: Vec3,
        origs: Vec<(u64, Vec3)>,
    },
    Wall3D {
        start: Vec3,
    },
    EditMove2D {
        view: usize,
        start_uv: Vec2,
        origs: Vec<(u32, Vec3)>,
    },
    EditMove3D {
        plane_y: f32,
        start: Vec3,
        origs: Vec<(u32, Vec3)>,
    },
    /// view: Some(2D view index) or None for the 3D view
    EditMarquee {
        view: Option<usize>,
        start: Pos2,
    },
    /// A gizmo plugin owns this drag (slot: 0 = 3D, 1-3 = 2D views)
    Gizmo {
        slot: usize,
    },
    /// The vertex / face gizmo in mesh edit mode.
    EditGizmo {
        slot: usize,
        g: crate::gizmo::GDrag,
        starts: Vec<(u32, Vec3)>,
    },
    /// Knife line (slot: 0 = 3D, 1-3 = 2D views), start in screen space.
    Knife {
        slot: usize,
        start: Pos2,
    },
    /// Door / window tool held down: preview, cut on release.
    Opening {
        slot: usize,
    },
    /// Building / Polygon with Shift: drag out an exact rectangle (Alt = square).
    Outline2D {
        view: usize,
        start: Vec3,
        square: bool,
    },
    Outline3D {
        start: Vec3,
        square: bool,
    },
}

pub(crate) struct BrushTemplate {
    pub shape: Shape,
    pub size: Vec3,
    pub color: [u8; 3],
    pub material: Material,
    pub steps: u32,
    pub transparency: f32,
}

pub struct AnvilApp {
    pub(crate) map: Map,
    pub(crate) path: Option<PathBuf>,
    pub(crate) dirty: bool,
    pub(crate) settings: Settings,
    pub(crate) models: ModelCache,
    /// Downloaded models being parsed (and their textures decoded) in the
    /// background: (model path, the mesh, its decoded textures, size limit)
    pub(crate) warm_tx: std::sync::mpsc::Sender<crate::plugin_panels::Warmed>,
    pub(crate) warm_rx: Receiver<crate::plugin_panels::Warmed>,
    pub(crate) textures: TexCache,
    pub(crate) tex_previews: HashMap<String, egui::TextureHandle>,
    pub(crate) selection: Vec<u64>,
    pub(crate) tool: Tool,
    pub(crate) brush_shape: Shape,
    pub(crate) active_preset: Option<usize>,
    pub(crate) active_model: Option<String>,
    pub(crate) active_texture: Option<u64>,
    pub(crate) work_y: f32,
    pub(crate) views: [View2D; 3],
    /// Each 2D view's wireframe lines, kept while nothing they show changed.
    pub(crate) wire_cache: std::cell::RefCell<HashMap<usize, (u64, std::sync::Arc<Vec<egui::Shape>>)>>,
    pub(crate) cam: Camera,
    pub(crate) renderer: Renderer,
    pub(crate) layout: Layout,
    pub(crate) drag: Drag,
    pub(crate) drag_cur: Pos2,
    pub(crate) undo: Vec<Map>,
    pub(crate) redo: Vec<Map>,
    pub(crate) team: Option<crate::team::Session>,
    pub(crate) brand: crate::branding::Brand,
    pub(crate) uv: crate::uv_editor::UvEditor,
    pub(crate) thumbs: crate::thumbs::Thumbs,
    pub(crate) ghost: crate::previews::Ghost,
    pub(crate) scatter: crate::scatter::ScatterUi,
    /// Textures for new walls / floors from the Wall and Building tools.
    pub(crate) build_wall_texture: Option<u64>,
    pub(crate) build_floor_texture: Option<u64>,
    pub(crate) theme_applied: Option<(u8, [u8; 3])>,
    /// The selection as it was when a gizmo drag started (for collisions).
    pub(crate) gizmo_origs: Vec<Object>,
    /// Teleport tool: the pad waiting for its destination click.
    pub(crate) tp_pending: Option<u64>,
    pub(crate) live: Option<crate::livesync::LiveServer>,
    pub(crate) live_error: String,
    pub(crate) blend_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    /// Footlong baked lighting.
    pub(crate) lm: crate::lightmap_ui::LmState,
    /// Game files window: the game from the headset, game prefabs.
    pub(crate) game: crate::game_pull::GameUi,
    /// Footlong prefabs palette (VendOS, ATM, doors... for .mustard levels).
    pub(crate) fl_prefabs: crate::footlong_prefabs::PaletteUi,
    pub(crate) update: crate::updater::UpdState,
    pub(crate) update_checked: bool,
    pub(crate) update_hidden: bool,
    /// Panel plugins with their window open (file names).
    pub(crate) open_panels: Vec<String>,
    pub(crate) panel_state: crate::plugin_panels::PanelState,
    pub(crate) poly_extrude: Option<crate::previews::PolyExtrude>,
    /// Stair maker: the first click, waiting for the second.
    pub(crate) stair_start: Option<Vec3>,
    pub(crate) team_ui: crate::team_ui::TeamUi,
    pub(crate) inspector_editing: bool,
    pub(crate) show_settings: bool,
    pub(crate) show_help: bool,
    pub(crate) show_textures: bool,
    pub(crate) show_plugins: bool,
    pub(crate) show_export: bool,
    pub(crate) export_tab_roblox: bool,
    pub(crate) status: String,
    pub(crate) cursor_text: String,
    pub(crate) hovered_slot: Option<usize>,
    pub(crate) title: String,
    pub(crate) layout_pts: Vec<Vec3>,
    /// Last object clicked in the object list (where a Ctrl+click range starts).
    pub(crate) outliner_anchor: Option<u64>,
    pub(crate) outliner_search: String,
    /// Folders collapsed in the object list.
    pub(crate) outliner_closed: std::collections::HashSet<u64>,
    /// The selection the list last saw (to reveal new picks from the views).
    pub(crate) outliner_seen_sel: u64,
    /// The last selection change came from the list itself (don't scroll it).
    pub(crate) outliner_clicked: bool,
    /// The list's scroll offset and visible height (to reveal rows).
    pub(crate) outliner_view: (f32, f32),
    /// Turn (degrees about up) for props, spawns and prompts being placed:
    /// R / Shift+R or Alt+scroll while placing.
    pub(crate) place_yaw: f32,
    /// The point under the mouse in the view it's over (where Ctrl+V pastes).
    pub(crate) cursor_world: Option<Vec3>,
    /// The last copy, for Edit > Paste (Ctrl+V reads the system clipboard).
    pub(crate) clip_text: Option<String>,
    /// When this Anvil started (names this session's untitled autosave).
    pub(crate) session_id: u64,
    /// Unsaved work found at start (newest autosave), offered to reopen.
    pub(crate) restore_offer: Option<(PathBuf, std::time::SystemTime)>,
    /// Camera as last drawn, and when it last moved (for drawing faster while moving).
    pub(crate) last_cam: Option<crate::view3d::Camera>,
    pub(crate) cam_moved_at: f64,
    pub(crate) edit: Option<EditState>,
    pub(crate) play: Option<(Play, Layout)>,
    /// Baked light for the enhanced preview and playtest (rebaked in the background).
    pub(crate) baker: crate::bake::Baker,
    /// Where the bake stood last frame (None = not in use).
    pub(crate) bake_state: Option<crate::bake::BakeState>,
    pub(crate) plugins: PluginHost,
    pub(crate) cloud_rx: Option<Receiver<CloudMsg>>,
    pub(crate) cloud_log: Vec<String>,
    pub(crate) cloud_key: String,
    pub(crate) remember_key: bool,
    pub(crate) cloud_textures: bool,
    pub(crate) cloud_props: bool,
    pub(crate) cloud_map: bool,
    pub(crate) cloud_force: bool,
    pub(crate) last_map_asset: Option<String>,
    pub(crate) rename_folder: Option<(u64, String)>,
    // mounted Half-Life / Source content
    pub(crate) show_content: bool,
    pub(crate) mounts: Option<Arc<crate::mount::Mounts>>,
    pub(crate) mounts_rx: Option<Receiver<crate::mount::Mounts>>,
    pub(crate) bsp_job: Option<crate::bsp_ui::BspJob>,
    pub(crate) bsp_pick: Option<crate::bsp_ui::BspPick>,
    /// Transparency of each prop model's materials (None = can't be set), cached.
    pub(crate) prop_alpha: std::collections::HashMap<String, Option<u8>>,
    pub(crate) bsp_report: Option<crate::bsp_ui::BspReport>,
    pub(crate) scene_import: crate::scene_import_ui::SceneImportUi,
    pub(crate) model_import: crate::model_parts_ui::ModelImportUi,
    pub(crate) pose_edit: crate::hand_pose_ui::PoseEdit,
    pub(crate) content_search: String,
    pub(crate) content_tab_models: bool,
    pub(crate) content_filtered: Vec<String>,
    pub(crate) content_key: (String, bool, usize),
    pub(crate) content_sel: Option<String>,
    pub(crate) content_preview: Option<(String, egui::TextureHandle)>,
    pub(crate) last_autosave: f64,
    /// Rebuilds only objects that changed since the last frame.
    pub(crate) scene_cache: SceneCache,
    /// The terrain brush stroke in progress (Terrain tool).
    pub(crate) terrain_stroke: Option<crate::terrain::TerrainStroke>,
    // 3D text tool
    pub(crate) fonts: Option<Vec<crate::text::FontInfo>>,
    pub(crate) fonts_rx: Option<Receiver<Vec<crate::text::FontInfo>>>,
    pub(crate) font_search: String,
    /// Transform gizmo: 0 move, 1 rotate, 2 scale; and local/global axes.
    pub(crate) gizmo_mode: u8,
    /// The active keys (Settings > Controls); rebuilt when the settings change.
    pub(crate) keymap: crate::keymap::Keymap,
    /// What `,` / `.` orbit around: the last focused selection.
    pub(crate) cam_pivot: Option<Vec3>,
    /// Settings > Controls: the action waiting for its new key.
    pub(crate) key_capture: Option<crate::keymap::Action>,
    pub(crate) gizmo_local: bool,
    /// Perspective camera to return to after a 2D (ortho) view.
    pub(crate) persp_cam: Option<Camera>,
    /// 3D view: 0 perspective, 1 top, 2 bottom, 3 front, 4 back, 5 left, 6 right.
    pub(crate) view_preset: u8,
    /// Faces tool selection: (object id, face key).
    pub(crate) face_sel: Vec<(u64, usize)>,
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// What the enhanced preview is (its toggle's hover text).
const ENHANCED_HINT: &str = "Preview baked lighting (sun shadows over the whole map, shadows from lights, ambient occlusion, bounce light) and post-processing (edge smoothing, bloom, color grading), as the playtest shows them.\nOff: the normal 3D view. Options: Settings > Viewports.";

/// Every visible Light object in the map, as the renderer lights with it.
pub(crate) fn map_lights(map: &Map) -> Vec<crate::lighting::PointLight> {
    map.objects
        .iter()
        .filter(|o| !o.hidden)
        .filter_map(|o| match o.kind {
            Kind::Light { range, brightness } => Some(crate::lighting::PointLight {
                pos: o.pos,
                range: range.max(0.1),
                brightness: (brightness * 0.45).clamp(0.0, 4.0),
                color: [o.color[0] as f32 / 255.0, o.color[1] as f32 / 255.0, o.color[2] as f32 / 255.0],
            }),
            _ => None,
        })
        .collect()
}

pub(crate) fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn lighten(c: [u8; 3]) -> Color32 {
    let f = |v: u8| (v as f32 * 0.6 + 255.0 * 0.4) as u8;
    Color32::from_rgb(f(c[0]), f(c[1]), f(c[2]))
}

pub(crate) fn snap(v: f32, g: f32) -> f32 {
    if g > 0.0 {
        (v / g).round() * g
    } else {
        v
    }
}

pub(crate) fn snap2(v: Vec2, g: f32) -> Vec2 {
    Vec2::new(snap(v.x, g), snap(v.y, g))
}

pub(crate) fn fmt_num(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

pub(crate) fn vec3_edit(ui: &mut egui::Ui, v: &mut Vec3, speed: f64, min: Option<f32>) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        for (i, l) in ["x", "y", "z"].iter().enumerate() {
            let mut dv = egui::DragValue::new(&mut v[i]).speed(speed).prefix(format!("{l} ")).max_decimals(3);
            if let Some(m) = min {
                dv = dv.range(m..=1.0e6);
            }
            ch |= ui.add(dv).changed();
        }
    });
    ch
}

pub(crate) fn vec2_edit(ui: &mut egui::Ui, v: &mut Vec2, speed: f64, min: Option<f32>, labels: [&str; 2]) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        for (i, l) in labels.iter().enumerate() {
            let mut dv = egui::DragValue::new(&mut v[i]).speed(speed).prefix(format!("{l} ")).max_decimals(3);
            if let Some(m) = min {
                dv = dv.range(m..=1.0e6);
            }
            ch |= ui.add(dv).changed();
        }
    });
    ch
}

pub(crate) fn material_combo(ui: &mut egui::Ui, id: impl std::hash::Hash, m: &mut Material) -> bool {
    let mut ch = false;
    egui::ComboBox::from_id_salt(id).selected_text(m.label()).width(140.0).show_ui(ui, |ui| {
        for mm in Material::ALL {
            ch |= ui.selectable_value(m, mm, mm.label()).changed();
        }
    });
    ch
}

pub(crate) fn shape_combo(ui: &mut egui::Ui, id: impl std::hash::Hash, s: &mut Shape) -> bool {
    let mut ch = false;
    egui::ComboBox::from_id_salt(id).selected_text(s.label()).width(140.0).show_ui(ui, |ui| {
        for ss in Shape::ALL {
            ch |= ui.selectable_value(s, ss, ss.label()).changed();
        }
    });
    ch
}

pub(crate) fn sel_bounds(scene: &[Arc<WorldMesh>], sel: &[u64]) -> Option<(Vec3, Vec3)> {
    let mut out: Option<(Vec3, Vec3)> = None;
    for wm in scene.iter().filter(|w| sel.contains(&w.id)) {
        out = Some(match out {
            None => (wm.min, wm.max),
            Some((a, b)) => (a.min(wm.min), b.max(wm.max)),
        });
    }
    out
}

/// Rescales objects from an old world AABB to a new one along the given axes.
pub(crate) fn apply_scale(map: &mut Map, origs: &[Object], omin: Vec3, omax: Vec3, nmin: Vec3, nmax: Vec3, axes: &[usize]) {
    for o in origs {
        let Some(obj) = map.get_mut(o.id) else { continue };
        *obj = o.clone();
        let rm = Mat3::from_quat(o.rotation());
        for &a in axes {
            let oe = omax[a] - omin[a];
            if oe.abs() < 1e-6 {
                continue;
            }
            let f = (nmax[a] - nmin[a]) / oe;
            obj.pos[a] = nmin[a] + (o.pos[a] - omin[a]) * f;
            let k = (0..3).max_by(|&i, &j| rm.col(i)[a].abs().partial_cmp(&rm.col(j)[a].abs()).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(a);
            match &mut obj.kind {
                Kind::Brush { size, holes, .. } => {
                    size[k] *= f;
                    for h in holes {
                        h.min[k] *= f;
                        h.max[k] *= f;
                    }
                }
                Kind::Spawn { size } => size[k] *= f,
                Kind::Prop { scale, .. } => scale[k] *= f,
                Kind::Decal { size } => {
                    if k < 2 {
                        size[k] *= f
                    }
                }
                Kind::Mesh { verts, .. } => {
                    for v in verts {
                        v[k] *= f;
                    }
                }
                Kind::Teleport { size, .. } => size[k] *= f,
                Kind::Terrain { cell, heights, .. } => {
                    // across: wider squares; up: taller hills
                    if k == 1 {
                        heights.iter_mut().for_each(|h| *h *= f);
                    } else if f > 0.0 {
                        *cell *= f;
                    }
                }
                Kind::Light { .. } | Kind::Prompt { .. } | Kind::Target {} | Kind::GamePrefab { .. } => {}
            }
        }
    }
}

pub(crate) fn file_name(p: &str) -> String {
    Path::new(p).file_name().and_then(|f| f.to_str()).unwrap_or(p).to_string()
}

/// Draws gizmo / plugin overlay commands on top of a viewport.
pub(crate) fn paint_cmds(painter: &egui::Painter, view: ViewInfo, cmds: &[DrawCmd]) {
    for c in cmds {
        match *c {
            DrawCmd::Line { a, b, color, width } => {
                let seg = match view {
                    ViewInfo::Persp { cam, rect, fov } => cam.project_segment(rect, fov, a, b),
                    _ => view.project(a).zip(view.project(b)),
                };
                if let Some((p, q)) = seg {
                    painter.line_segment([p, q], Stroke::new(width, rgb(color)));
                }
            }
            DrawCmd::Point { p, color, size, square } => {
                if let Some(s) = view.project(p) {
                    if square {
                        let r = Rect::from_center_size(s, vec2(size, size));
                        painter.rect_filled(r, CornerRadius::ZERO, rgb(color));
                        painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0f32, Color32::BLACK), StrokeKind::Inside);
                    } else {
                        painter.circle_filled(s, size * 0.5, rgb(color));
                    }
                }
            }
        }
    }
}

fn rect_center(resp: &egui::Response) -> Pos2 {
    resp.rect.center()
}

fn dist_point_segment(p: Vec3, a: Vec3, b: Vec3) -> (f32, Vec3) {
    let ab = b - a;
    let t = if ab.length_squared() < 1e-12 { 0.0 } else { ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) };
    let q = a + ab * t;
    ((p - q).length(), q)
}

/// The label id of a wearable's attach point (no object: clicking it selects nothing).
const WEAR_LABEL_ID: u64 = u64::MAX - 7;

impl AnvilApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut app = Self::with_context(&cc.egui_ctx);
        // a Gun Maker window (File > Gun Maker): start on the template
        if let (Some(template), _) = crate::gun_maker::launch_args() {
            app.start_gun(&template);
        }
        // an Item Maker window (File > Item Maker)
        if let Some(template) = crate::item_maker::launch_arg() {
            app.start_item(&template);
        }
        app
    }

    /// The editor on an egui context (the window's, or a test's headless one).
    pub fn with_context(egui_ctx: &egui::Context) -> Self {
        let warm = std::sync::mpsc::channel();
        let settings = Settings::load();
        let restore_offer = crate::autosave::unsaved_work(&crate::autosave::dir(), &settings.recent_files);
        let key = cloud::load_key();
        let trusted_plugins = settings.trusted_plugins.clone();
        let mut app = AnvilApp {
            map: Map::default(),
            path: None,
            dirty: false,
            brush_shape: settings.default_shape,
            keymap: settings.keymap(),
            cam_pivot: None,
            key_capture: None,
            settings,
            models: ModelCache::default(),
            warm_tx: warm.0,
            warm_rx: warm.1,
            textures: TexCache::default(),
            tex_previews: HashMap::new(),
            selection: Vec::new(),
            tool: Tool::Select,
            active_preset: None,
            active_model: None,
            active_texture: None,
            work_y: 0.0,
            views: [View2D::new(ViewKind::Top), View2D::new(ViewKind::Front), View2D::new(ViewKind::Side)],
            wire_cache: Default::default(),
            cam: Camera::looking_at(Vec3::new(-34.0, 26.0, 34.0), Vec3::new(0.0, 2.0, 0.0)),
            renderer: Renderer::default(),
            layout: Layout::Quad,
            drag: Drag::None,
            drag_cur: Pos2::ZERO,
            undo: Vec::new(),
            redo: Vec::new(),
            team: None,
            brand: crate::branding::Brand::new(egui_ctx),
            stair_start: None,
            uv: Default::default(),
            thumbs: Default::default(),
            ghost: Default::default(),
            scatter: Default::default(),
            build_wall_texture: None,
            build_floor_texture: None,
            theme_applied: None,
            gizmo_origs: Vec::new(),
            tp_pending: None,
            live: None,
            live_error: String::new(),
            blend_rx: None,
            lm: Default::default(),
            game: Default::default(),
            fl_prefabs: Default::default(),
            update: Default::default(),
            update_checked: false,
            update_hidden: false,
            open_panels: Vec::new(),
            panel_state: Default::default(),
            poly_extrude: None,
            team_ui: Default::default(),
            inspector_editing: false,
            show_settings: false,
            show_help: false,
            show_textures: false,
            show_plugins: false,
            show_export: false,
            export_tab_roblox: true,
            status: "Welcome to Anvil. Press F1 for controls.".into(),
            cursor_text: String::new(),
            hovered_slot: None,
            title: String::new(),
            layout_pts: Vec::new(),
            outliner_anchor: None,
            outliner_search: String::new(),
            outliner_closed: Default::default(),
            outliner_seen_sel: 0,
            outliner_clicked: false,
            outliner_view: (0.0, 0.0),
            place_yaw: 0.0,
            cursor_world: None,
            clip_text: None,
            session_id: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
            restore_offer,
            last_cam: None,
            cam_moved_at: 0.0,
            edit: None,
            play: None,
            baker: Default::default(),
            bake_state: None,
            plugins: PluginHost::new_trusted(&trusted_plugins),
            cloud_rx: None,
            cloud_log: Vec::new(),
            remember_key: !key.is_empty(),
            cloud_key: key,
            cloud_textures: true,
            cloud_props: true,
            cloud_map: true,
            cloud_force: false,
            last_map_asset: None,
            rename_folder: None,
            show_content: false,
            mounts: None,
            mounts_rx: None,
            bsp_job: None,
            bsp_pick: None,
            prop_alpha: Default::default(),
            bsp_report: None,
            scene_import: Default::default(),
            model_import: Default::default(),
            pose_edit: Default::default(),
            content_search: String::new(),
            content_tab_models: true,
            content_filtered: Vec::new(),
            content_key: (String::from("\u{0}"), true, 0),
            content_sel: None,
            content_preview: None,
            last_autosave: 0.0,
            scene_cache: SceneCache::default(),
            terrain_stroke: None,
            fonts: None,
            fonts_rx: None,
            font_search: String::new(),
            gizmo_mode: 0,
            gizmo_local: false,
            persp_cam: None,
            view_preset: 0,
            face_sel: Vec::new(),
        };
        app.starter_map();
        // switch on bundled gizmo plugins the first time they are installed
        for f in app.plugins.newly_installed.clone() {
            let is_gizmo = app.plugins.plugins.iter().any(|p| p.file == f && p.kind == PluginKind::Gizmo);
            if is_gizmo && !app.settings.enabled_plugins.contains(&f) {
                app.settings.enabled_plugins.push(f);
                let _ = app.settings.save();
            }
        }
        // the transform gizmo (move / rotate / scale handles) is always on at start
        const GIZMO: &str = "transform_gizmo.rhai";
        if app.plugins.plugins.iter().any(|p| p.file == GIZMO && p.kind == PluginKind::Gizmo) && !app.settings.enabled_plugins.iter().any(|f| f == GIZMO) {
            app.settings.enabled_plugins.push(GIZMO.into());
            let _ = app.settings.save();
        }
        if let Some(arg) = std::env::args().nth(1) {
            app.open_path(PathBuf::from(arg));
        }
        app
    }

    fn starter_map(&mut self) {
        self.map = Map::default();
        let mut floor = Object::brush(Shape::Box, Vec3::new(64.0, 1.0, 64.0), Vec3::new(0.0, -0.5, 0.0), [110, 112, 118], Material::Slate);
        floor.name = "Baseplate".into();
        self.map.add(floor);
        self.dirty = false;
    }

    // ----- undo / selection helpers --------------------------------------

    pub(crate) fn push_undo(&mut self) {
        self.undo.push(self.map.clone());
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    /// Pushes an undo step for an edit already made to `originals`' objects:
    /// the snapshot is the current map with those objects put back. This
    /// avoids copying the whole map every frame "just in case".
    pub(crate) fn push_undo_restoring(&mut self, originals: Vec<Object>) {
        let mut before = self.map.clone();
        for o in originals {
            if let Some(x) = before.get_mut(o.id) {
                *x = o;
            }
        }
        self.undo.push(before);
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    pub(crate) fn undo(&mut self) {
        if let Some(m) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.map, m));
            self.prune_selection();
            self.dirty = true;
            self.status = "Undo".into();
        }
    }

    fn redo(&mut self) {
        if let Some(m) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.map, m));
            self.prune_selection();
            self.dirty = true;
            self.status = "Redo".into();
        }
    }

    pub(crate) fn prune_selection(&mut self) {
        let map = &self.map;
        self.selection.retain(|id| map.get(*id).is_some());
        if let Some(e) = &mut self.edit {
            match map.get(e.obj).map(|o| &o.kind) {
                Some(Kind::Mesh { verts, faces }) => {
                    e.verts.retain(|v| (*v as usize) < verts.len());
                    e.faces.retain(|f| *f < faces.len());
                }
                _ => self.edit = None,
            }
        }
    }

    pub(crate) fn snap_step(&self) -> f32 {
        if self.settings.snap {
            self.settings.grid
        } else {
            0.0
        }
    }

    pub(crate) fn click_select(&mut self, hit: Option<u64>, add: bool) {
        match hit {
            Some(id) => {
                if add {
                    if let Some(i) = self.selection.iter().position(|s| *s == id) {
                        self.selection.remove(i);
                    } else {
                        self.selection.push(id);
                    }
                } else {
                    self.selection = vec![id];
                }
            }
            None => {
                if !add {
                    self.selection.clear();
                }
            }
        }
    }

    fn sel_positions(&self) -> Vec<(u64, Vec3)> {
        self.selection.iter().filter_map(|id| self.map.get(*id).map(|o| (o.id, o.pos))).collect()
    }

    /// Copies of the selected objects, in selection order (one pass over the map).
    pub(crate) fn selected_objects(&self) -> Vec<Object> {
        if self.selection.len() == 1 {
            return self.map.get(self.selection[0]).cloned().into_iter().collect();
        }
        let at: HashMap<u64, usize> = self.selection.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        let mut v: Vec<(usize, Object)> = self.map.objects.iter().filter_map(|o| at.get(&o.id).map(|i| (*i, o.clone()))).collect();
        v.sort_by_key(|x| x.0);
        v.into_iter().map(|x| x.1).collect()
    }

    /// Ctrl+D: copies of the selection exactly where it is (selected, ready to move).
    pub(crate) fn duplicate_in_place(&mut self) {
        self.push_undo();
        self.duplicate(Vec3::ZERO);
        self.status = format!("Duplicated {} object(s) in place: drag them or use the arrow keys to move them", self.selection.len());
    }

    /// Ctrl+C (Ctrl+X with `cut`): the selection onto the clipboard.
    pub(crate) fn copy_selection(&mut self, ctx: &egui::Context, cut: bool) {
        let Some(text) = crate::clipboard::copy(&self.map, &self.selection) else {
            self.status = "Select something to copy".into();
            return;
        };
        ctx.copy_text(text.clone());
        self.clip_text = Some(text);
        let n = self.selection.len();
        if cut {
            self.delete_selection();
            self.status = format!("Cut {n} object(s): Ctrl+V pastes them where your mouse is");
        } else {
            self.status = format!("Copied {n} object(s): Ctrl+V pastes them where your mouse is");
        }
    }

    /// Pastes clipboard objects: under the mouse when it's over a view
    /// (`at_mouse`), else one grid step over from where they were copied.
    pub(crate) fn paste_text(&mut self, text: &str, at_mouse: bool) {
        let Some(clip) = crate::clipboard::parse(text) else { return };
        let g = self.snap_step();
        let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for o in &clip.objects {
            let wm = world_mesh(o, &clip.textures, &mut self.models);
            if !wm.pos.is_empty() {
                mn = mn.min(wm.min);
                mx = mx.max(wm.max);
            }
        }
        if mn.x > mx.x {
            let c = clip.objects.iter().fold(Vec3::ZERO, |a, o| a + o.pos) / clip.objects.len() as f32;
            (mn, mx) = (c, c);
        }
        let target = if at_mouse && self.hovered_slot.is_some() { self.cursor_world } else { None };
        let delta = match target {
            // the group's bottom middle lands on the point under the mouse
            Some(p) => {
                let d = p - Vec3::new((mn.x + mx.x) * 0.5, mn.y, (mn.z + mx.z) * 0.5);
                Vec3::new(snap(d.x, g), d.y, snap(d.z, g))
            }
            None => {
                let s = self.settings.grid.max(1.0);
                Vec3::new(s, 0.0, s)
            }
        };
        self.push_undo();
        self.selection = crate::clipboard::paste(&mut self.map, &clip, delta);
        self.status = format!("Pasted {} object(s)", self.selection.len());
    }

    /// Duplicates the selection (offset by `offset`) and selects the copies.
    pub(crate) fn duplicate(&mut self, offset: Vec3) {
        let objs = self.selected_objects();
        let mut ids = Vec::new();
        for mut o in objs {
            o.pos += offset;
            o.name = String::new();
            ids.push(self.map.add(o));
        }
        self.selection = ids;
    }

    pub(crate) fn delete_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.push_undo();
        let ids = std::mem::take(&mut self.selection);
        self.map.remove(&ids);
        self.status = format!("Deleted {} object(s)", ids.len());
    }

    pub(crate) fn hide_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.push_undo();
        for id in self.selection.clone() {
            if let Some(o) = self.map.get_mut(id) {
                o.hidden = true;
            }
        }
        self.selection.clear();
    }

    pub(crate) fn unhide_all(&mut self) {
        self.push_undo();
        for o in &mut self.map.objects {
            o.hidden = false;
        }
    }

    fn selection_bounds(&mut self) -> Option<(Vec3, Vec3)> {
        let mut out: Option<(Vec3, Vec3)> = None;
        let use_all = self.selection.is_empty();
        for o in &self.map.objects {
            if o.hidden || !(use_all || self.selection.contains(&o.id)) {
                continue;
            }
            let wm = world_mesh(o, &self.map.textures, &mut self.models);
            out = Some(match out {
                None => (wm.min, wm.max),
                Some((a, b)) => (a.min(wm.min), b.max(wm.max)),
            });
        }
        out
    }

    /// Lighting for the 3D view from the settings and the map's Light objects.
    pub(crate) fn lighting(&self) -> crate::lighting::Lighting {
        let st = &self.settings;
        let sun = crate::lighting::sun_dir(st.sun_azimuth, st.sun_elevation);
        let mut l = crate::lighting::preset(st.light_quality, sun, st.fog_enabled, st.fog_distance, st.sky_enabled);
        if l.on {
            l.lights = self.nearest_lights(map_lights(&self.map));
        }
        l
    }

    /// The 64 lights nearest the camera (what the live view lights with).
    fn nearest_lights(&self, mut lights: Vec<crate::lighting::PointLight>) -> Vec<crate::lighting::PointLight> {
        let cam = self.cam.pos;
        lights.sort_by(|a, b| (a.pos - cam).length_squared().total_cmp(&(b.pos - cam).length_squared()));
        lights.truncate(64);
        lights
    }

    /// Is the enhanced look (baked light, post-processing) wanted right now?
    pub(crate) fn enhanced_wanted(&self) -> bool {
        self.settings.enhanced_preview || (self.play.is_some() && self.settings.enhanced_playtest)
    }

    /// Lighting with baked light and post-processing (the enhanced preview and
    /// playtest). Starts or follows a background bake; until it's done, the
    /// live lighting stands in.
    pub(crate) fn enhanced_lighting(&mut self, scene: &[Arc<WorldMesh>], ctx: &egui::Context) -> crate::lighting::Lighting {
        let st = &self.settings;
        let sun = crate::lighting::sun_dir(st.sun_azimuth, st.sun_elevation);
        // the enhanced look is always lit, even with the live view's lighting off
        let mut l = crate::lighting::preset(st.light_quality.max(1), sun, st.fog_enabled, st.fog_distance, st.sky_enabled);
        let all = map_lights(&self.map);
        let quality = crate::bake::BakeQuality::preset(st.bake_quality);
        let input = crate::bake::BakeInput { scene: scene.to_vec(), sun, sun_strength: l.sun_strength, lights: all.clone(), quality };
        let now = ctx.input(|i| i.time);
        let state = self.baker.update(input, now);
        l.lights = self.nearest_lights(all);
        if let Some(b) = self.baker.current() {
            if state == crate::bake::BakeState::Ready {
                // the bake has the shadows and occlusion: no shadow map or screen-space AO
                l.shadows = false;
                l.ao = false;
            }
            l.baked = Some(b);
        }
        l.post = Some(self.settings.post.sane());
        if state != crate::bake::BakeState::Ready {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        self.bake_state = Some(state);
        l
    }

    /// The 3D view's lighting: enhanced or live.
    fn view_lighting(&mut self, scene: &[Arc<WorldMesh>], ctx: &egui::Context) -> crate::lighting::Lighting {
        if self.enhanced_wanted() {
            self.enhanced_lighting(scene, ctx)
        } else {
            self.baker.cancel();
            self.bake_state = None;
            self.lighting()
        }
    }

    /// A short note on the bake, for the view header and playtest.
    pub(crate) fn bake_note(&self) -> Option<String> {
        match self.bake_state? {
            crate::bake::BakeState::Ready => None,
            crate::bake::BakeState::Waiting => Some("light out of date".into()),
            crate::bake::BakeState::Baking(p) => Some(format!("baking light {:.0}%", p * 100.0)),
        }
    }

    pub(crate) fn focus(&mut self) {
        let Some((mn, mx)) = self.selection_bounds() else { return };
        self.focus_box(mn, mx);
    }

    /// Points the 3D camera and the 2D views at a box (map units).
    pub(crate) fn focus_box(&mut self, mn: Vec3, mx: Vec3) {
        let c = (mn + mx) * 0.5;
        let r = ((mx - mn).length() * 0.5).max(1.0);
        self.cam_pivot = Some(c);
        self.cam.pos = c - self.cam.forward() * (r * 1.9 + 3.0);
        for v in &mut self.views {
            v.center = v.to_uv(c);
            v.zoom = (180.0 / r).clamp(0.05, 200.0);
        }
    }

    // ----- folders --------------------------------------------------------

    pub(crate) fn group_selection(&mut self) {
        if self.selection.is_empty() {
            self.status = "Select objects to group (Shift+click to pick several)".into();
            return;
        }
        let folders: Vec<Option<u64>> = self.selection.iter().filter_map(|id| self.map.get(*id)).map(|o| self.map.folder_of(o)).collect();
        let parent = if folders.windows(2).all(|w| w[0] == w[1]) { folders.first().copied().flatten() } else { None };
        self.push_undo();
        let name = format!("Folder {}", self.map.folders.len() + 1);
        let fid = self.map.add_folder(&name, parent);
        for id in self.selection.clone() {
            if let Some(o) = self.map.get_mut(id) {
                o.folder = Some(fid);
            }
        }
        self.rename_folder = Some((fid, name.clone()));
        self.status = format!("Grouped {} object(s) into '{name}'", self.selection.len());
    }

    fn ungroup_selection(&mut self) {
        let mut fids: Vec<u64> = self.selection.iter().filter_map(|id| self.map.get(*id)).filter_map(|o| self.map.folder_of(o)).collect();
        fids.sort_unstable();
        fids.dedup();
        if fids.is_empty() {
            return;
        }
        self.push_undo();
        for f in &fids {
            self.map.remove_folder(*f);
        }
        self.status = format!("Removed {} folder(s)", fids.len());
    }

    // ----- object creation ------------------------------------------------

    pub(crate) fn brush_template(&self) -> BrushTemplate {
        if let Some(p) = self.active_preset.and_then(|i| self.settings.presets.get(i)) {
            BrushTemplate { shape: p.shape, size: p.size, color: p.color, material: p.material, steps: p.steps, transparency: p.transparency }
        } else {
            let s = &self.settings;
            BrushTemplate { shape: self.brush_shape, size: s.default_size, color: s.default_color, material: s.default_material, steps: s.default_steps, transparency: 0.0 }
        }
    }

    pub(crate) fn make_brush(t: &BrushTemplate, pos: Vec3, size: Vec3) -> Object {
        let mut o = Object::new(Kind::Brush { shape: t.shape, size, steps: t.steps, holes: Vec::new() }, pos, t.color, t.material);
        o.transparency = t.transparency;
        o
    }

    pub(crate) fn add_and_select(&mut self, o: Object) -> u64 {
        self.push_undo();
        let id = self.map.add(o);
        self.selection = vec![id];
        id
    }

    /// Places the current tool's object at `at`. With `on_surface` the object
    /// sits on top of the point instead of being centered on it.
    fn place(&mut self, at: Vec3, on_surface: bool) {
        match self.placement(at, on_surface) {
            Ok(o) => {
                if !self.place_parts(&o) {
                    self.add_and_select(o);
                }
            }
            Err(e) if !e.is_empty() => self.status = e,
            Err(_) => {}
        }
    }

    /// A library model set to come in as separate parts: placed as those, in one folder.
    fn place_parts(&mut self, o: &Object) -> bool {
        let Kind::Prop { model, scale, .. } = &o.kind else { return false };
        let Some(e) = self.settings.model_library.iter().find(|e| e.path == *model) else { return false };
        let split = crate::model_parts::Split::from_key(&e.split);
        let items = match crate::model_parts::placed_items(&crate::scene_import::base_file(model), split, *scale) {
            Ok(i) if !i.is_empty() => i,
            _ => return false,
        };
        self.push_undo();
        let name = Path::new(&crate::scene_import::base_file(model)).file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string();
        self.selection = crate::model_parts::add(&mut self.map, &mut self.models, &items, &name, None, o.pos, o.rotation());
        self.status = format!("Placed {name} as {} parts", items.len());
        true
    }

    /// Tools that drop one object per click (placed the moment you press).
    pub(crate) fn is_place_tool(&self) -> bool {
        matches!(self.tool, Tool::Prop | Tool::Light | Tool::Spawn | Tool::Prompt)
    }

    /// Turns what's being placed by `deg` (R / Shift+R, Alt+scroll).
    pub(crate) fn turn_placement(&mut self, deg: f32) {
        self.place_yaw = (self.place_yaw + deg).rem_euclid(360.0);
        if (self.place_yaw - 360.0).abs() < 1e-3 {
            self.place_yaw = 0.0;
        }
        self.status = format!("Placing turned {:.0}° (R / Shift+R or Alt+scroll to turn)", self.place_yaw);
    }

    /// The object a click with the current tool would add at `at`.
    pub(crate) fn placement(&self, at: Vec3, on_surface: bool) -> Result<Object, String> {
        let s = &self.settings;
        let obj = match self.tool {
            Tool::Block | Tool::Select | Tool::Wall => {
                let t = self.brush_template();
                let mut pos = at;
                if on_surface {
                    pos.y += t.size.y * 0.5;
                }
                Some(Self::make_brush(&t, pos, t.size))
            }
            Tool::Prop => match &self.active_model {
                // game models are in meters: real size in this map's units
                Some(m) if crate::gun_ref::is_game_asset(m) => {
                    let mut o = Object::new(
                        Kind::Prop { model: m.clone(), scale: Vec3::splat(crate::game_pull::game_model_scale(&self.map)), roblox_mesh_id: String::new() },
                        at,
                        [255, 255, 255],
                        Material::SmoothPlastic,
                    );
                    o.name = format!("Game: {}", std::path::Path::new(m).file_stem().and_then(|s| s.to_str()).unwrap_or("prefab"));
                    Some(o)
                }
                Some(m) => Some(Object::new(Kind::Prop { model: m.clone(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, at, [200, 200, 200], Material::SmoothPlastic)),
                None => return Err("Pick a model in the Library panel first (Models > Add…)".into()),
            },
            Tool::Light => {
                let mut pos = at;
                if on_surface {
                    pos.y += 4.0;
                }
                let mut o = Object::new(Kind::Light { range: s.light_range, brightness: s.light_brightness }, pos, [255, 236, 190], Material::Neon);
                o.collide = false;
                Some(o)
            }
            Tool::Prompt => Some(crate::entities::new_prompt(if on_surface { at + Vec3::Y * 2.5 } else { at })),
            Tool::Spawn => {
                let size = s.spawn_size;
                let mut pos = at;
                if on_surface {
                    pos.y += size.y * 0.5;
                }
                Some(Object::new(Kind::Spawn { size }, pos, [90, 200, 110], Material::SmoothPlastic))
            }
            _ => None,
        };
        let mut obj = obj.ok_or_else(String::new)?;
        if matches!(self.tool, Tool::Prop | Tool::Spawn | Tool::Prompt) {
            obj.rot.y = self.place_yaw;
        }
        Ok(obj)
    }

    /// Sticks a decal on a surface with normal `n`.
    pub(crate) fn place_decal(&mut self, at: Vec3, n: Vec3) {
        let z = n.normalize_or_zero();
        if z == Vec3::ZERO {
            return;
        }
        let up_ref = if z.y.abs() > 0.9 { Vec3::NEG_Z } else { Vec3::Y };
        let x = up_ref.cross(z).normalize();
        let y = z.cross(x);
        let mut o = Object::new(Kind::Decal { size: self.settings.decal_size }, at + z * 0.03, [255, 255, 255], Material::SmoothPlastic);
        o.collide = false;
        o.set_rotation(Quat::from_mat3(&Mat3::from_cols(x, y, z)));
        o.texture = self.active_texture.filter(|t| self.map.textures.iter().any(|d| d.id == *t));
        if let Some(t) = self.map.texture(o.texture) {
            o.name = format!("Decal_{}", t.name);
        } else {
            self.status = "Decal placed. Pick its image in Textures > 'Use for decals' (or set it in the Inspector).".into();
        }
        self.add_and_select(o);
    }

    fn create_from_rect(&mut self, view: &View2D, a: Vec2, b: Vec2, scene: &[Arc<WorldMesh>]) {
        let (ua, su, va, sv, da) = view.axes();
        if (a.x - b.x).abs() < 1e-4 || (a.y - b.y).abs() < 1e-4 {
            return;
        }
        let t = self.brush_template();
        let (dmin, dmax) = if view.kind == ViewKind::Top {
            (self.work_y, self.work_y + t.size.y)
        } else if let Some((mn, mx)) = sel_bounds(scene, &self.selection) {
            (mn[da], mx[da])
        } else {
            (-t.size[da] * 0.5, t.size[da] * 0.5)
        };
        let mut mn = Vec3::ZERO;
        let mut mx = Vec3::ZERO;
        let (u0, u1) = (a.x * su, b.x * su);
        let (v0, v1) = (a.y * sv, b.y * sv);
        mn[ua] = u0.min(u1);
        mx[ua] = u0.max(u1);
        mn[va] = v0.min(v1);
        mx[va] = v0.max(v1);
        mn[da] = dmin.min(dmax);
        mx[da] = dmin.max(dmax);
        let o = Self::make_brush(&t, (mn + mx) * 0.5, mx - mn);
        self.add_and_select(o);
    }

    fn create_wall(&mut self, a: Vec3, b: Vec3) {
        if let Some(mut o) = self.wall_object(a, b, 0.0) {
            o.name = format!("Wall_{}", self.map.next_id + 1);
            o.texture = self.build_wall_texture.filter(|t| self.map.textures.iter().any(|d| d.id == *t));
            self.add_wall_with_trim(o);
        }
    }

    /// Hammer's "Make Hollow": turns a box brush into six wall brushes.
    fn hollow(&mut self, id: u64) {
        let Some(o) = self.map.get(id).cloned() else { return };
        let Kind::Brush { shape: Shape::Box, size, .. } = o.kind else {
            self.status = "Hollow only works on Box brushes".into();
            return;
        };
        let t = self.settings.wall_thickness.min(size.min_element() * 0.45);
        let rot = o.rotation();
        let parts = [
            (Vec3::new(0.0, size.y * 0.5 - t * 0.5, 0.0), Vec3::new(size.x, t, size.z), "Ceiling"),
            (Vec3::new(0.0, -size.y * 0.5 + t * 0.5, 0.0), Vec3::new(size.x, t, size.z), "Floor"),
            (Vec3::new(size.x * 0.5 - t * 0.5, 0.0, 0.0), Vec3::new(t, size.y - 2.0 * t, size.z), "WallE"),
            (Vec3::new(-size.x * 0.5 + t * 0.5, 0.0, 0.0), Vec3::new(t, size.y - 2.0 * t, size.z), "WallW"),
            (Vec3::new(0.0, 0.0, size.z * 0.5 - t * 0.5), Vec3::new(size.x - 2.0 * t, size.y - 2.0 * t, t), "WallS"),
            (Vec3::new(0.0, 0.0, -size.z * 0.5 + t * 0.5), Vec3::new(size.x - 2.0 * t, size.y - 2.0 * t, t), "WallN"),
        ];
        self.push_undo();
        self.map.remove(&[id]);
        let mut ids = Vec::new();
        for (off, sz, n) in parts {
            let mut p = o.clone();
            p.kind = Kind::Brush { shape: Shape::Box, size: sz, steps: 1, holes: Vec::new() };
            p.pos = o.pos + rot * off;
            p.name = format!("{}_{n}", o.name);
            ids.push(self.map.add(p));
        }
        self.selection = ids;
        self.status = "Made the brush hollow (6 walls)".into();
    }

    // ----- plugins --------------------------------------------------------

    fn scene_bounds(scene: &[Arc<WorldMesh>]) -> HashMap<u64, (Vec3, Vec3)> {
        scene.iter().map(|w| (w.id, (w.min, w.max))).collect()
    }

    pub(crate) fn apply_outcome(&mut self, out: crate::plugins::Outcome) {
        if out.has_changes() {
            self.push_undo();
            out.apply_to(&mut self.map);
        }
        if let Some(sel) = out.selection {
            self.selection = sel;
            self.prune_selection();
        }
        if let Some(s) = out.status {
            self.status = s;
        }
    }

    pub(crate) fn run_plugin_command(&mut self, idx: usize) {
        let scene = build_scene(&self.map, &mut self.models);
        let out = self.plugins.run_command(idx, &self.map, &self.models, &self.selection, self.settings.grid, Self::scene_bounds(&scene));
        self.apply_outcome(out);
    }

    fn plugin_hit(&mut self, idx: usize, scene: &[Arc<WorldMesh>], hit: Hit) {
        let out = self.plugins.tool_click(idx, &self.map, &self.models, &self.selection, self.settings.grid, Self::scene_bounds(scene), &hit);
        self.apply_outcome(out);
    }

    /// Runs enabled "move" plugins over a drag delta.
    fn hook_move(&mut self, scene: &[Arc<WorldMesh>], bmin: Vec3, bmax: Vec3, mut wd: Vec3) -> Vec3 {
        let enabled: Vec<usize> = self.plugins.plugins.iter().enumerate().filter(|(_, p)| p.kind == PluginKind::Move && self.settings.enabled_plugins.contains(&p.file)).map(|(i, _)| i).collect();
        if enabled.is_empty() {
            return wd;
        }
        let ids = self.selection.clone();
        let bounds: HashMap<u64, (Vec3, Vec3)> = scene.iter().filter(|w| !ids.contains(&w.id)).map(|w| (w.id, (w.min, w.max))).collect();
        for i in enabled {
            wd = self.plugins.adjust_move(i, &self.map, &self.models, &ids, self.settings.grid, bounds.clone(), bmin, bmax, wd);
        }
        wd
    }

    /// The enabled gizmo plugin, if it should be active right now.
    pub(crate) fn active_gizmo(&self) -> Option<usize> {
        if self.tool != Tool::Select || self.selection.is_empty() || self.edit.is_some() || self.play.is_some() {
            return None;
        }
        self.plugins.plugins.iter().position(|p| p.kind == PluginKind::Gizmo && self.settings.enabled_plugins.contains(&p.file))
    }

    /// Applies a plugin result without adding an undo step (live drags).
    fn apply_live(&mut self, out: Outcome) {
        if out.has_changes() {
            out.apply_to(&mut self.map);
            self.dirty = true;
        }
        if let Some(sel) = out.selection {
            self.selection = sel;
            self.prune_selection();
        }
        if let Some(s) = out.status {
            self.status = s;
        }
    }

    /// Routes pointer input to the gizmo plugin. Returns true when the gizmo
    /// owns the interaction and the viewport should ignore it.
    pub(crate) fn gizmo_mode_name(&self) -> &'static str {
        ["move", "rotate", "scale"][self.gizmo_mode.min(2) as usize]
    }

    fn sync_gizmo_state(&mut self) {
        let (m, l) = (self.gizmo_mode_name(), self.gizmo_local);
        self.plugins.set_gizmo(m, l);
    }

    fn gizmo_input(&mut self, slot: usize, view: ViewInfo, resp: &egui::Response, scene: &[Arc<WorldMesh>], ctx: &egui::Context) -> bool {
        self.sync_gizmo_state();
        let here = matches!(self.drag, Drag::Gizmo { slot: s } if s == slot);
        let Some(gi) = self.active_gizmo() else {
            if here {
                self.drag = Drag::None;
            }
            return false;
        };
        let mods = ctx.input(|i| i.modifiers);
        let grid = self.snap_step();
        if resp.drag_started_by(PointerButton::Primary) {
            let start = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()).unwrap_or(rect_center(resp));
            let ev = event_map(&view, start, mods.shift, mods.command, mods.alt);
            let before = self.map.clone();
            let (out, taken) = self.plugins.gizmo_event(gi, "pointer_down", &self.map, &self.models, &self.selection, grid, Self::scene_bounds(scene), view, ev);
            if taken {
                self.gizmo_origs = self.selected_objects();
                self.undo.push(before);
                if self.undo.len() > 200 {
                    self.undo.remove(0);
                }
                self.redo.clear();
                self.dirty = true;
                self.apply_live(out);
                self.drag = Drag::Gizmo { slot };
                self.drag_cur = start;
                return true;
            }
            return false;
        }
        if !here {
            return false;
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                self.drag_cur = p;
            }
            let ev = event_map(&view, self.drag_cur, mods.shift, mods.command, mods.alt);
            let (mut out, _) = self.plugins.gizmo_event(gi, "pointer_drag", &self.map, &self.models, &self.selection, grid, Self::scene_bounds(scene), view, ev);
            let origs = self.gizmo_origs.clone();
            self.collide_objects(scene, &origs, &mut out.changed);
            self.apply_live(out);
        }
        if resp.drag_stopped_by(PointerButton::Primary) {
            let ev = event_map(&view, self.drag_cur, mods.shift, mods.command, mods.alt);
            let (mut out, _) = self.plugins.gizmo_event(gi, "pointer_up", &self.map, &self.models, &self.selection, grid, Self::scene_bounds(scene), view, ev);
            let origs = self.gizmo_origs.clone();
            self.collide_objects(scene, &origs, &mut out.changed);
            self.apply_live(out);
            self.drag = Drag::None;
        }
        true
    }

    /// Draws the gizmo plugin's handles on top of a viewport.
    fn paint_gizmo(&mut self, painter: &egui::Painter, view: ViewInfo, scene: &[Arc<WorldMesh>]) {
        let Some(gi) = self.active_gizmo() else { return };
        self.sync_gizmo_state();
        let cmds = self.plugins.gizmo_draw(gi, &self.map, &self.models, &self.selection, self.snap_step(), Self::scene_bounds(scene), view);
        paint_cmds(painter, view, &cmds);
    }

    fn clear_tool_plugin_state(&mut self) {
        if let Tool::Plugin(i) = self.tool {
            if let Some(f) = self.plugins.plugins.get(i).map(|p| p.file.clone()) {
                self.plugins.clear_state_for(&f);
            }
        }
    }

    // ----- file operations -----------------------------------------------

    pub(crate) fn confirm_discard(&self) -> bool {
        if !self.dirty {
            return true;
        }
        rfd::MessageDialog::new().set_title("Unsaved changes").set_description("Discard unsaved changes to this map?").set_buttons(rfd::MessageButtons::YesNo).show() == rfd::MessageDialogResult::Yes
    }

    pub(crate) fn reset_after_load(&mut self) {
        self.restore_offer = None;
        self.undo.clear();
        self.redo.clear();
        self.selection.clear();
        self.drag = Drag::None;
        self.edit = None;
        self.layout_pts.clear();
        self.active_texture = None;
    }

    fn new_map(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        self.starter_map();
        self.path = None;
        self.reset_after_load();
        self.status = "New map".into();
    }

    fn open_map(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        let Some(p) = rfd::FileDialog::new().add_filter("Anvil map or package", &["anvil", "anvilpak"]).add_filter("Anvil map", &["anvil"]).add_filter("Shared package", &["anvilpak"]).pick_file()
        else {
            return;
        };
        self.open_path(p);
    }

    fn add_recent(&mut self, p: &Path) {
        let s = p.to_string_lossy().to_string();
        self.settings.recent_files.retain(|r| !r.eq_ignore_ascii_case(&s));
        self.settings.recent_files.insert(0, s);
        self.settings.recent_files.truncate(10);
        let _ = self.settings.save();
    }

    /// Opens an .anvil map or an .anvilpak package.
    pub(crate) fn open_path(&mut self, p: PathBuf) {
        let is_pak = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("anvilpak"));
        if is_pak {
            match crate::package::open_package(&p) {
                Ok(o) => {
                    let n = o.library.len();
                    for e in o.library {
                        self.models.forget(&e.path);
                        self.scene_cache.clear();
                        if let Some(x) = self.settings.model_library.iter_mut().find(|x| x.path == e.path) {
                            *x = e;
                        } else {
                            self.settings.model_library.push(e);
                        }
                    }
                    let _ = self.settings.save();
                    self.map = o.map;
                    self.path = None; // saving writes a normal .anvil next to the extracted files
                    self.dirty = false;
                    self.reset_after_load();
                    self.add_recent(&p);
                    self.status = format!("Opened package {} ({} model(s); files in {})", p.display(), n, o.dir.display());
                }
                Err(e) => self.status = e,
            }
            return;
        }
        match Map::load(&p) {
            Ok(mut m) => {
                let refit = crate::trim::refit_old_slabs(&mut m);
                self.map = m;
                self.path = Some(p.clone());
                self.dirty = refit > 0;
                self.reset_after_load();
                self.warm_map_parts();
                self.add_recent(&p);
                self.status = if refit > 0 {
                    format!("Opened {} (fixed {refit} floor / ceiling piece(s) of older buildings so they line up with the walls; save to keep it)", p.display())
                } else {
                    format!("Opened {}", p.display())
                };
            }
            Err(e) => self.status = e,
        }
    }

    pub(crate) fn save_package(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Shared Anvil package", &["anvilpak"]).set_file_name(format!("{}.anvilpak", self.map.name)).save_file() else {
            return;
        };
        self.status = match crate::package::save_package(&self.map, &self.settings, &p) {
            Ok(m) => {
                self.add_recent(&p);
                m
            }
            Err(e) => format!("Package failed: {e}"),
        };
    }

    fn save_to(&mut self, p: PathBuf) {
        // the version being replaced stays as <name>.bak
        let _ = crate::fsx::keep_backup(&p);
        match self.map.save(&p) {
            Ok(()) => {
                self.status = format!("Saved {}", p.display());
                self.add_recent(&p);
                self.path = Some(p);
                self.dirty = false;
            }
            Err(e) => self.status = e,
        }
    }

    fn save(&mut self) {
        match self.path.clone() {
            Some(p) => self.save_to(p),
            None => self.save_as(),
        }
    }

    fn save_as(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Anvil map", &["anvil"]).set_file_name(format!("{}.anvil", self.map.name)).save_file() else {
            return;
        };
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            self.map.name = stem.to_string();
        }
        self.save_to(p);
    }

    pub(crate) fn export_unity(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Wavefront OBJ (Unity)", &["obj"]).set_file_name(format!("{}.obj", self.map.name)).save_file() else {
            return;
        };
        self.status = match export_unity::export(&self.map, &mut self.models, &self.settings, &p) {
            Ok(m) => m,
            Err(e) => format!("Export failed: {e}"),
        };
    }

    pub(crate) fn export_mustard(&mut self) {
        let name = format!("{}.mustard", crate::export_mustard::slug(&self.map.name));
        let Some(p) = rfd::FileDialog::new().add_filter("Footlong level pack", &["mustard"]).set_file_name(name).save_file() else {
            return;
        };
        self.export_mustard_baked(p);
    }

    pub(crate) fn export_rbxmx(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Roblox XML model", &["rbxmx"]).set_file_name(format!("{}.rbxmx", self.map.name)).save_file() else {
            return;
        };
        self.status = match export_roblox::export_rbxmx(&self.map, &mut self.models, &self.settings, &p) {
            Ok(m) => m,
            Err(e) => format!("Export failed: {e}"),
        };
    }

    pub(crate) fn export_luau(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Luau script", &["lua", "luau"]).set_file_name(format!("{}_import.lua", self.map.name)).save_file() else {
            return;
        };
        self.status = match export_roblox::export_luau(&self.map, &mut self.models, &self.settings, &p) {
            Ok(m) => m,
            Err(e) => format!("Export failed: {e}"),
        };
    }

    pub(crate) fn copy_luau(&mut self, ctx: &egui::Context) {
        let s = export_roblox::luau_string(&self.map, &mut self.models, &self.settings);
        ctx.copy_text(s);
        self.status = "Roblox script copied. Paste it into Studio's Command Bar and press Enter.".into();
    }

    pub(crate) fn add_models(&mut self) {
        let Some(files) = rfd::FileDialog::new().add_filter("3D model", &["obj", "fbx", "stl", "glb", "gltf"]).pick_files() else { return };
        self.import_model_files(files, crate::model_parts_ui::Target::Library);
    }

    // ----- playtest -------------------------------------------------------

    /// F5: a plugin's playtest if one offers it (the TRP plugin), else Anvil's own.
    fn playtest_pressed(&mut self, ctx: &egui::Context) {
        match self.plugins.playtest_plugin() {
            Some(i) => {
                let out = self.plugins.playtest(i, &self.map, &self.models, self.settings.grid);
                self.apply_outcome(out);
            }
            None => self.start_playtest(ctx),
        }
    }

    pub(crate) fn start_playtest(&mut self, ctx: &egui::Context) {
        if self.play.is_some() {
            return;
        }
        let scene = build_scene(&self.map, &mut self.models);
        let ups = 1.0 / self.settings.roblox_scale.max(0.0001);
        let spawn = self.map.objects.iter().filter(|o| !o.hidden).find_map(|o| match o.kind {
            Kind::Spawn { size } => Some((o.pos + Vec3::Y * (size.y * 0.5 + 0.05), o.rot.y.to_radians())),
            _ => None,
        });
        let (pos, yaw) = match spawn {
            Some((p, y)) => (p, -y),
            None => {
                let ground = pick_ray(&scene, self.cam.pos, Vec3::NEG_Y).map(|h| h.point.y).unwrap_or(self.work_y);
                (Vec3::new(self.cam.pos.x, ground + 0.05, self.cam.pos.z), self.cam.yaw)
            }
        };
        self.play = Some((Play::new(&scene, pos, yaw, ups), self.layout));
        self.layout = Layout::Single(0);
        self.drag = Drag::None;
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::Confined));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(false));
        self.status = "Playtest: WASD move, mouse look, Space jump, Shift run, Esc to stop".into();
    }

    pub(crate) fn stop_playtest(&mut self, ctx: &egui::Context) {
        if let Some((_, layout)) = self.play.take() {
            self.layout = layout;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(true));
        self.status = "Playtest stopped".into();
    }

    fn play_frame(&mut self, ctx: &egui::Context, rect: Rect, ui: &mut egui::Ui, scene: &[Arc<WorldMesh>]) {
        let sens = 0.0025 * self.settings.mouse_sensitivity;
        let input = ctx.input(|i| {
            let mut look = Vec2::ZERO;
            let mut raw = false;
            for e in &i.raw.events {
                if let egui::Event::MouseMoved(d) = e {
                    look += Vec2::new(d.x, d.y);
                    raw = true;
                }
            }
            if !raw {
                let d = i.pointer.delta();
                look = Vec2::new(d.x, d.y);
            }
            let k = |key: Key| if i.key_down(key) { 1.0 } else { 0.0 };
            PlayInput { forward: k(Key::W) - k(Key::S), right: k(Key::D) - k(Key::A), jump: i.key_down(Key::Space), run: i.modifiers.shift, look: look * sens }
        });
        let dt = ctx.input(|i| i.stable_dt);
        let lighting = self.view_lighting(scene, ctx);
        let note = self.bake_note();
        let Some((play, _)) = self.play.as_mut() else { return };
        play.step(&input, dt);
        let cam = play.camera();
        let speed = Vec2::new(play.vel.x, play.vel.z).length() * self.settings.roblox_scale;
        let grounded = play.grounded;
        let opts = RenderOpts {
            fov: self.settings.fov,
            grid: self.settings.grid,
            plane_y: self.work_y,
            show_grid: false,
            outlines: false,
            bg: self.settings.bg_3d,
            scale: self.settings.render_scale.clamp(0.25, 2.0),
            filter: self.settings.texture_filtering,
            lighting,
        };
        let tex = self.renderer.render(ctx, rect, &cam, &opts, scene, &[], &HashMap::new(), &mut self.textures);
        let painter = ui.painter_at(rect);
        painter.image(tex, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        if let Some(fx) = &opts.lighting.post {
            crate::postfx::paint_overlays(&painter, rect, fx, self.renderer.glow());
        }
        let c = rect.center();
        let w = Color32::from_white_alpha(200);
        painter.line_segment([c - vec2(7.0, 0.0), c + vec2(7.0, 0.0)], Stroke::new(1.5f32, w));
        painter.line_segment([c - vec2(0.0, 7.0), c + vec2(0.0, 7.0)], Stroke::new(1.5f32, w));
        painter.text(
            rect.min + vec2(10.0, 8.0),
            Align2::LEFT_TOP,
            format!(
                "PLAYTEST  ·  WASD move · mouse look · Space jump · Shift run · Esc exit\n{:.1} studs/s{}{}",
                speed,
                if grounded { "" } else { "  (airborne)" },
                note.map(|n| format!("  ·  {n}")).unwrap_or_default()
            ),
            FontId::proportional(14.0),
            Color32::WHITE,
        );
        ctx.request_repaint();
    }

    // ----- keyboard -------------------------------------------------------

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use crate::keymap::Action as A;
        if self.play.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.stop_playtest(ctx);
            }
            return;
        }
        if ctx.wants_keyboard_input() || self.key_capture.is_some() {
            return;
        }
        if self.pose_edit.on.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.pose_edit.on = None;
            return;
        }
        let km = self.keymap.clone();
        let (shift, sec) = ctx.input(|i| (i.modifiers.shift, i.pointer.secondary_down()));
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        let hit = |a: A| ctx.input(|i| km.pressed(i, a));
        // Ctrl+C / Ctrl+X / Ctrl+V arrive as copy / cut / paste events
        if self.edit.is_none() {
            let events = ctx.input(|i| i.events.clone());
            for ev in events {
                match ev {
                    egui::Event::Copy if shift => self.carve_selection(),
                    egui::Event::Copy => self.copy_selection(ctx, false),
                    egui::Event::Cut => self.copy_selection(ctx, true),
                    egui::Event::Paste(text) => {
                        let text = if crate::clipboard::parse(&text).is_some() { Some(text) } else { self.clip_text.clone() };
                        if let Some(t) = text {
                            self.paste_text(&t, true);
                        }
                    }
                    _ => {}
                }
            }
        }
        // the view under the mouse full size, and back
        if hit(A::MaximizeView) {
            self.toggle_max(self.hovered_slot.unwrap_or(0).min(3));
            return;
        }
        if hit(A::PlaytestAnvil) {
            self.start_playtest(ctx);
            return;
        }
        if hit(A::Playtest) {
            self.playtest_pressed(ctx);
            return;
        }
        // keys that work everywhere (also in mesh edit mode)
        if hit(A::Undo) {
            self.undo();
        }
        if hit(A::Redo) || hit(A::RedoAlt) {
            self.redo();
        }
        if hit(A::UvEditor) {
            self.uv.open = !self.uv.open;
        }
        if hit(A::Save) {
            self.save();
        }
        if hit(A::SaveAs) {
            self.save_as();
        }
        if hit(A::OpenMap) {
            self.open_map();
        }
        if hit(A::NewMap) {
            self.new_map();
        }
        if hit(A::Group) {
            self.group_selection();
        }
        if hit(A::Ungroup) {
            self.ungroup_selection();
        }
        if hit(A::Help) {
            self.show_help = !self.show_help;
        }
        if hit(A::Focus) {
            self.focus();
        }
        if sec && !km.fly_without_mouse() {
            return; // Classic: WASD is flying the 3D view
        }
        if hit(A::EditMode) {
            self.toggle_edit();
            return;
        }
        self.gizmo_keys(ctx);
        if self.edit.is_some() {
            if hit(A::SelectAll) {
                self.edit_select_all();
            }
            if hit(A::Extrude) {
                self.edit_extrude();
            }
            if hit(A::EditExit) {
                self.edit = None;
                self.drag = Drag::None;
                self.status = "Left mesh edit mode".into();
            }
            for (a, mode) in [(A::EditVertices, 0), (A::EditEdges, 1), (A::EditFaces, 2)] {
                if hit(a) {
                    self.set_edit_mode(mode);
                }
            }
            if hit(A::Delete) {
                self.edit_delete();
            }
            if hit(A::Merge) {
                self.edit_merge();
            }
            if hit(A::Flip) {
                self.edit_flip();
            }
            return;
        }
        if hit(A::Duplicate) && !self.selection.is_empty() {
            self.duplicate_in_place();
        }
        if hit(A::SelectAll) {
            self.selection = self.map.objects.iter().filter(|o| !o.hidden).map(|o| o.id).collect();
        }
        if hit(A::Hollow) {
            if let Some(id) = self.selection.first().copied() {
                self.hollow(id);
            }
        }
        for (a, op) in [(A::Union, crate::mesh_csg::Op::Union), (A::Subtract, crate::mesh_csg::Op::Subtract), (A::Intersect, crate::mesh_csg::Op::Intersect)] {
            if hit(a) {
                self.boolean_selection(op);
            }
        }
        if hit(A::Rotate90) {
            if self.is_place_tool() {
                self.turn_placement(90.0);
            } else {
                self.turn_selection(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), "Turned 90°");
            }
        }
        if hit(A::Tilt90) {
            self.turn_selection(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), "Tilted 90°");
        }
        if hit(A::Anchor) {
            self.toggle_anchored();
        }
        if matches!(self.tool, Tool::Layout | Tool::Polygon) && !self.layout_pts.is_empty() {
            if hit(A::FinishOutline) {
                self.close_layout();
            }
            if hit(A::UndoPoint) {
                self.layout_pts.pop();
            }
            if hit(A::Deselect) {
                self.layout_pts.clear();
                self.status = "Outline cancelled".into();
                return;
            }
        }
        if hit(A::Delete) {
            self.delete_selection();
        }
        if hit(A::Deselect) {
            if self.poly_extrude.is_some() {
                self.poly_extrude = None;
                self.status = "Polygon cancelled".into();
                return;
            }
            if self.tp_pending.is_some() {
                self.tp_pending = None;
                self.status = "Teleport left without a destination (set it in the Inspector)".into();
                return;
            }
            if self.stair_start.is_some() {
                self.stair_start = None;
                self.status = "Stairs cancelled".into();
                return;
            }
            if matches!(self.drag, Drag::None) {
                self.selection.clear();
            }
            self.drag = Drag::None;
            self.clear_tool_plugin_state();
        }
        if hit(A::GridSmaller) {
            self.settings.grid = (self.settings.grid * 0.5).max(0.125);
            let _ = self.settings.save();
        }
        if hit(A::GridBigger) {
            self.settings.grid = (self.settings.grid * 2.0).min(256.0);
            let _ = self.settings.save();
        }
        if self.is_place_tool() {
            for (a, step) in [(A::TurnPlacement, 15.0), (A::TurnPlacementBack, -15.0), (A::TurnPlacement90, 90.0)] {
                if hit(a) {
                    self.turn_placement(step);
                }
            }
        }
        for t in Tool::BASIC {
            if t.actions().iter().any(|a| hit(*a)) {
                self.tool = t;
                self.layout_pts.clear();
            }
        }
        if hit(A::Hide) {
            self.hide_selection();
        }
        if hit(A::HideOthers) {
            self.hide_unselected();
        }
        if hit(A::UnhideAll) {
            self.unhide_all();
        }
        // Nudge with arrow keys in the hovered 2D view (Top view for 3D).
        let view = match self.hovered_slot {
            Some(s @ 1..=3) => self.views[s - 1],
            _ => self.views[0],
        };
        let g = self.settings.grid;
        let mut d = Vec2::ZERO;
        if pressed(Key::ArrowLeft) {
            d.x -= g;
        }
        if pressed(Key::ArrowRight) {
            d.x += g;
        }
        if pressed(Key::ArrowUp) {
            d.y += g;
        }
        if pressed(Key::ArrowDown) {
            d.y -= g;
        }
        if d != Vec2::ZERO && !self.selection.is_empty() {
            self.push_undo();
            let wd = view.uv_delta_to_world(d);
            let origs = self.sel_positions();
            let scene = self.scene_cache.build(&self.map, &mut self.models);
            let wd = self.collide_translate(&scene, &origs, wd);
            for id in self.selection.clone() {
                if let Some(o) = self.map.get_mut(id) {
                    o.pos += wd;
                }
            }
        }
    }

    /// Turns the selection by `q` around the middle of its bounds (Ctrl+R / Ctrl+T).
    pub(crate) fn turn_selection(&mut self, q: Quat, what: &str) {
        let Some((mn, mx)) = self.selection_bounds() else { return };
        let c = (mn + mx) * 0.5;
        self.push_undo();
        for id in self.selection.clone() {
            if let Some(o) = self.map.get_mut(id) {
                o.pos = c + q * (o.pos - c);
                let r = q * o.rotation();
                o.set_rotation(r);
                o.rot = (o.rot * 1000.0).round() / 1000.0;
            }
        }
        self.status = format!("{what} ({} object(s))", self.selection.len());
    }

    /// Anchors the selection, or unanchors it if the first one is anchored (Alt+A).
    pub(crate) fn toggle_anchored(&mut self) {
        let Some(first) = self.selection.first().and_then(|id| self.map.get(*id)) else { return };
        let on = !first.anchored;
        self.push_undo();
        for id in self.selection.clone() {
            if let Some(o) = self.map.get_mut(id) {
                o.anchored = on;
            }
        }
        self.status = format!("{} {} object(s)", if on { "Anchored" } else { "Unanchored" }, self.selection.len());
    }

    // ----- panels ---------------------------------------------------------

    fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                self.brand_header(ui);
                ui.menu_button("File", |ui| {
                    if ui.add(egui::Button::new("New map").shortcut_text(self.keymap.text(crate::keymap::Action::NewMap))).clicked() {
                        ui.close_menu();
                        self.new_map();
                    }
                    if ui.add(egui::Button::new("Open…").shortcut_text(self.keymap.text(crate::keymap::Action::OpenMap))).clicked() {
                        ui.close_menu();
                        self.open_map();
                    }
                    if ui.add(egui::Button::new("Save").shortcut_text(self.keymap.text(crate::keymap::Action::Save))).clicked() {
                        ui.close_menu();
                        self.save();
                    }
                    if ui.add(egui::Button::new("Save as…").shortcut_text(self.keymap.text(crate::keymap::Action::SaveAs))).clicked() {
                        ui.close_menu();
                        self.save_as();
                    }
                    if ui.button("Save package for sharing (.anvilpak)…").on_hover_text("One file with the map and every texture and model it uses").clicked() {
                        ui.close_menu();
                        self.save_package();
                    }
                    let recent = self.settings.recent_files.clone();
                    ui.menu_button("Open recent", |ui| {
                        if recent.is_empty() {
                            ui.label(RichText::new("Nothing yet").weak());
                        }
                        for r in recent {
                            if ui.button(file_name(&r)).on_hover_text(&r).clicked() {
                                ui.close_menu();
                                if self.confirm_discard() {
                                    self.open_path(PathBuf::from(&r));
                                }
                            }
                        }
                    });
                    if ui.button("Open autosave folder").clicked() {
                        ui.close_menu();
                        let d = crate::autosave::dir();
                        let _ = std::fs::create_dir_all(&d);
                        let _ = std::process::Command::new("explorer").arg(d).spawn();
                    }
                    ui.separator();
                    if ui.button("Half-Life / Source content…").clicked() {
                        ui.close_menu();
                        self.open_content();
                    }
                    if ui
                        .button("Import Source map (.bsp)…")
                        .on_hover_text("Bring a Garry's Mod / Half-Life 2 map in: every brush becomes an editable mesh with its textures, plus terrain, props, lights and spawns")
                        .clicked()
                    {
                        ui.close_menu();
                        self.import_bsp_dialog();
                    }
                    if ui
                        .button("Import map model (FBX, glTF, OBJ)…")
                        .on_hover_text("A level modelled in Blender: every object comes in with its materials, textures and UVs, Y up, in real size. *_col / UCX_* = collision only, *_nocol = no collision, *_spawn_player / *_spawn_enemy empties = spawns")
                        .clicked()
                    {
                        ui.close_menu();
                        self.import_scene_dialog();
                    }
                    ui.separator();
                    if ui.button("Export…").clicked() {
                        ui.close_menu();
                        self.show_export = true;
                    }
                    if self.settings.footlong_tools {
                    ui.menu_button("Gun Maker (new window)", |ui| {
                        let tip = "A new window the same size as this one: the game's own model (from your game files) with every point where the game has it";
                        for (key, label) in crate::gun_maker::STARTERS {
                            if ui.button(label).on_hover_text(tip).clicked() {
                                ui.close_menu();
                                self.open_gun_window(ctx, key);
                            }
                        }
                        ui.separator();
                        for (title, group, prefix) in [("Any game gun…", "Guns", ""), ("Reskin a game gun…", "Guns", "reskin:"), ("New attachment from…", "Attachments", "attachment:")] {
                            ui.menu_button(title, |ui| {
                                if let Some(r) = crate::gun_settings_ui::prefab_menu(ui, group) {
                                    ui.close_menu();
                                    self.open_gun_window(ctx, &format!("{prefix}{r}"));
                                }
                            });
                        }
                        if self.map.gun.is_none() {
                            ui.separator();
                            if ui.button("Start a Glock 17 in this window (replaces this map)").clicked() {
                                ui.close_menu();
                                if self.confirm_discard() {
                                    self.start_gun(crate::gun_maker::STARTERS[0].0);
                                }
                            }
                        }
                    });
                    ui.menu_button("Item Maker (new window)", |ui| {
                        for (key, label) in crate::item_maker::TEMPLATES {
                            if ui.button(label).on_hover_text("A new window the same size as this one: the game item's own model (from your game files), its grips where the game has them and which pockets it fits").clicked() {
                                ui.close_menu();
                                self.open_item_window(ctx, key);
                            }
                        }
                        if self.map.gun.is_none() && self.map.item.is_none() {
                            ui.separator();
                            if ui.button("Start a knife in this window (replaces this map)").clicked() {
                                ui.close_menu();
                                if self.confirm_discard() {
                                    self.start_item("knife");
                                }
                            }
                        }
                    });
                    ui.menu_button("Wearable Maker (new window)", |ui| {
                        for (key, label) in crate::item_maker::WEAR_TEMPLATES {
                            if ui.button(label).on_hover_text("A new window: a hat, glasses or backpack on the game's own wearable, worn where the game wears it, with the game's sosig body to fit it on").clicked() {
                                ui.close_menu();
                                self.open_item_window(ctx, &format!("wear:{key}"));
                            }
                        }
                        if self.map.gun.is_none() && self.map.item.is_none() {
                            ui.separator();
                            if ui.button("Start a hat in this window (replaces this map)").clicked() {
                                ui.close_menu();
                                if self.confirm_discard() {
                                    self.start_item("wear:hat");
                                }
                            }
                        }
                    });
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        ui.close_menu();
                        if self.confirm_discard() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                });
                ui.menu_button("Edit", |ui| {
                    if ui.add(egui::Button::new("UV editor…").shortcut_text(self.keymap.text(crate::keymap::Action::UvEditor))).clicked() {
                        ui.close_menu();
                        self.uv.open = true;
                    }
                    ui.separator();
                    if ui.add(egui::Button::new("Undo").shortcut_text(self.keymap.text(crate::keymap::Action::Undo))).clicked() {
                        ui.close_menu();
                        self.undo();
                    }
                    if ui.add(egui::Button::new("Redo").shortcut_text(self.keymap.text(crate::keymap::Action::Redo))).clicked() {
                        ui.close_menu();
                        self.redo();
                    }
                    ui.separator();
                    if ui.add(egui::Button::new("Copy").shortcut_text("Ctrl+C")).clicked() {
                        ui.close_menu();
                        self.copy_selection(ui.ctx(), false);
                    }
                    if ui.add(egui::Button::new("Cut").shortcut_text("Ctrl+X")).clicked() {
                        ui.close_menu();
                        self.copy_selection(ui.ctx(), true);
                    }
                    if ui.add(egui::Button::new("Paste").shortcut_text("Ctrl+V")).clicked() {
                        ui.close_menu();
                        if let Some(t) = self.clip_text.clone() {
                            self.paste_text(&t, false);
                        }
                    }
                    if ui.add(egui::Button::new("Duplicate in place").shortcut_text(self.keymap.text(crate::keymap::Action::Duplicate))).clicked() {
                        ui.close_menu();
                        if !self.selection.is_empty() {
                            self.duplicate_in_place();
                        }
                    }
                    if ui.add(egui::Button::new("Delete").shortcut_text(self.keymap.text(crate::keymap::Action::Delete))).clicked() {
                        ui.close_menu();
                        self.delete_selection();
                    }
                    ui.separator();
                    if ui.add(egui::Button::new("Group into folder").shortcut_text(self.keymap.text(crate::keymap::Action::Group))).clicked() {
                        ui.close_menu();
                        self.group_selection();
                    }
                    if ui.add(egui::Button::new("Ungroup").shortcut_text(self.keymap.text(crate::keymap::Action::Ungroup))).clicked() {
                        ui.close_menu();
                        self.ungroup_selection();
                    }
                    ui.separator();
                    ui.menu_button("Boolean (first selected = base)", |ui| {
                        if ui.add(egui::Button::new("Union: merge the others into it").shortcut_text(self.keymap.text(crate::keymap::Action::Union))).clicked() {
                            ui.close_menu();
                            self.boolean_selection(crate::mesh_csg::Op::Union);
                        }
                        if ui.add(egui::Button::new("Subtract: cut the others out of it").shortcut_text(self.keymap.text(crate::keymap::Action::Subtract))).clicked() {
                            ui.close_menu();
                            self.boolean_selection(crate::mesh_csg::Op::Subtract);
                        }
                        if ui.add(egui::Button::new("Intersect: keep only the overlap").shortcut_text(self.keymap.text(crate::keymap::Action::Intersect))).clicked() {
                            ui.close_menu();
                            self.boolean_selection(crate::mesh_csg::Op::Intersect);
                        }
                    });
                    if ui.add(egui::Button::new("Boolean: carve with selection").shortcut_text("Ctrl+Shift+C")).clicked() {
                        ui.close_menu();
                        self.carve_selection();
                    }
                    if ui.add(egui::Button::new("Make hollow").shortcut_text(self.keymap.text(crate::keymap::Action::Hollow))).clicked() {
                        ui.close_menu();
                        if let Some(id) = self.selection.first().copied() {
                            self.hollow(id);
                        }
                    }
                    if ui.add(egui::Button::new("Turn 90°").shortcut_text(self.keymap.text(crate::keymap::Action::Rotate90))).clicked() {
                        ui.close_menu();
                        self.turn_selection(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), "Turned 90°");
                    }
                    if ui.add(egui::Button::new("Tilt 90°").shortcut_text(self.keymap.text(crate::keymap::Action::Tilt90))).clicked() {
                        ui.close_menu();
                        self.turn_selection(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), "Tilted 90°");
                    }
                    if ui.add(egui::Button::new("Anchor / unanchor").shortcut_text(self.keymap.text(crate::keymap::Action::Anchor))).clicked() {
                        ui.close_menu();
                        self.toggle_anchored();
                    }
                    if ui.add(egui::Button::new("Edit mesh (vertices / faces)").shortcut_text(self.keymap.text(crate::keymap::Action::EditMode))).clicked() {
                        ui.close_menu();
                        self.toggle_edit();
                    }
                    ui.separator();
                    if ui.add(egui::Button::new("Select all").shortcut_text(self.keymap.text(crate::keymap::Action::SelectAll))).clicked() {
                        ui.close_menu();
                        self.selection = self.map.objects.iter().filter(|o| !o.hidden).map(|o| o.id).collect();
                    }
                    if ui.add(egui::Button::new("Select none").shortcut_text(self.keymap.text(crate::keymap::Action::Deselect))).clicked() {
                        ui.close_menu();
                        self.selection.clear();
                    }
                    if ui.add(egui::Button::new("Hide selected").shortcut_text(self.keymap.text(crate::keymap::Action::Hide))).clicked() {
                        ui.close_menu();
                        self.hide_selection();
                    }
                    if ui.button("Randomize offset / rotation…").on_hover_text("Small random nudges so clutter looks hand-placed").clicked() {
                        ui.close_menu();
                        self.scatter.open = true;
                    }
                    if ui.add(egui::Button::new("Hide everything else").shortcut_text(self.keymap.text(crate::keymap::Action::HideOthers))).clicked() {
                        ui.close_menu();
                        self.hide_unselected();
                    }
                    if ui.add(egui::Button::new("Unhide all").shortcut_text(self.keymap.text(crate::keymap::Action::UnhideAll))).clicked() {
                        ui.close_menu();
                        self.unhide_all();
                    }
                });
                ui.menu_button("Team", |ui| {
                    let label = if self.team.is_some() { "Team Create (in a session)…" } else { "Team Create…" };
                    if ui.button(label).on_hover_text("Edit this map together with friends on your network").clicked() {
                        ui.close_menu();
                        self.team_ui.open = true;
                    }
                });
                ui.menu_button("View", |ui| {
                    let items = [("Four views", Layout::Quad), ("3D only", Layout::Single(0)), ("Top only", Layout::Single(1)), ("Front only", Layout::Single(2)), ("Side only", Layout::Single(3))];
                    for (label, l) in items {
                        if ui.selectable_label(self.layout == l, label).clicked() {
                            ui.close_menu();
                            self.layout = l;
                        }
                    }
                    ui.separator();
                    ui.menu_button("Theme", |ui| {
                        for (i, name) in crate::themes::THEME_NAMES.iter().enumerate() {
                            if ui.selectable_label(self.settings.theme == i as u8, *name).clicked() {
                                self.settings.theme = i as u8;
                                let _ = self.settings.save();
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label("Accent");
                            if ui.color_edit_button_srgb(&mut self.settings.accent).changed() {
                                let _ = self.settings.save();
                            }
                        });
                    });
                    ui.menu_button("3D lighting", |ui| {
                        for (i, name) in crate::lighting::QUALITY_NAMES.iter().enumerate() {
                            if ui.selectable_label(self.settings.light_quality == i as u8, *name).clicked() {
                                self.settings.light_quality = i as u8;
                                let _ = self.settings.save();
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        if ui.checkbox(&mut self.settings.enhanced_preview, "Enhanced preview").on_hover_text(ENHANCED_HINT).changed() {
                            let _ = self.settings.save();
                        }
                        ui.label(RichText::new("Sun, fog, sky and effects: Settings > Viewports").small().weak());
                    });
                    if ui.add(egui::Button::new("Focus selection").shortcut_text(self.keymap.text(crate::keymap::Action::Focus))).clicked() {
                        ui.close_menu();
                        self.focus();
                    }
                    if ui.button("Reset 3D camera").clicked() {
                        ui.close_menu();
                        self.cam = Camera::looking_at(Vec3::new(-34.0, 26.0, 34.0), Vec3::new(0.0, 2.0, 0.0));
                    }
                });
                if ui.button("Content").on_hover_text("Mounted Half-Life / Garry's Mod props and textures").clicked() {
                    if self.show_content {
                        self.show_content = false;
                    } else {
                        self.open_content();
                    }
                }
                if ui.button("Textures").clicked() {
                    self.show_textures = !self.show_textures;
                }
                if ui.button("Plugins").clicked() {
                    self.show_plugins = !self.show_plugins;
                }
                if ui.button("Export").clicked() {
                    self.show_export = !self.show_export;
                }
                if ui.button("Settings").clicked() {
                    self.show_settings = !self.show_settings;
                }
                if self.settings.footlong_tools && ui.button("Footlong prefabs").on_hover_text("Place the game's own VendOS, ATMs, Tippy terminals, doors, lights... in a .mustard level (by reference: no game files are exported)").clicked() {
                    self.fl_prefabs.open = !self.fl_prefabs.open;
                }
                if self.settings.footlong_tools && ui.button("Game").on_hover_text("Your H3VR2 from the headset (adb) and its prefabs: guns, items, hands").clicked() {
                    self.game.open = !self.game.open;
                }
                if ui.button("Help").clicked() {
                    self.show_help = !self.show_help;
                }
            });
        });
    }

    /// The toolbar under the menus: playtest, how the selection moves, the
    /// grid and the work plane, and the view layout.
    fn toolbar(&mut self, ctx: &egui::Context) {
        let fill = ctx.style().visuals.panel_fill;
        egui::TopBottomPanel::top("toolbar").frame(egui::Frame::NONE.fill(fill).inner_margin(egui::Margin { left: 8, right: 8, top: 3, bottom: 4 })).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let plugin_play = self.plugins.playtest_plugin().map(|i| self.plugins.plugins[i].name.clone());
                let tip = match &plugin_play {
                    Some(n) => format!("Playtest with the {n} plugin (F5). Shift+F5: Anvil's own"),
                    None => "Walk around the map (F5)".to_string(),
                };
                let accent = ui.visuals().selection.bg_fill;
                if ui.add(egui::Button::new(RichText::new("▶  Playtest").strong()).fill(accent)).on_hover_text(tip).clicked() {
                    self.playtest_pressed(ctx);
                }
                if plugin_play.is_some() && ui.button("Anvil's own").on_hover_text("Anvil's built-in playtest (Shift+F5)").clicked() {
                    self.start_playtest(ctx);
                }
                ui.separator();
                self.gizmo_toolbar(ui);
                ui.separator();
                ui.label(RichText::new("Grid").weak());
                if ui.small_button("−").on_hover_text("Halve the grid ([)").clicked() {
                    self.settings.grid = (self.settings.grid * 0.5).max(0.125);
                    let _ = self.settings.save();
                }
                ui.label(RichText::new(fmt_num(self.settings.grid)).monospace());
                if ui.small_button("+").on_hover_text("Double the grid (])").clicked() {
                    self.settings.grid = (self.settings.grid * 2.0).min(256.0);
                    let _ = self.settings.save();
                }
                if ui.selectable_label(self.settings.snap, "Snap").on_hover_text("Snap moves and new objects to the grid (hold Ctrl to place freely)").clicked() {
                    self.settings.snap = !self.settings.snap;
                    let _ = self.settings.save();
                }
                ui.separator();
                ui.label(RichText::new("Work plane").weak()).on_hover_text("Height used for walls, buildings, top-view placement and the 3D ground grid");
                ui.add(egui::DragValue::new(&mut self.work_y).speed(0.25).max_decimals(2));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let quad = self.layout == Layout::Quad;
                    if ui.selectable_label(!quad, "1 view").on_hover_text("Just one view, full size (Ctrl+Space over a view, or double-click its title)").clicked() && quad {
                        self.layout = Layout::Single(self.hovered_slot.unwrap_or(0).min(3));
                    }
                    if ui.selectable_label(quad, "4 views").on_hover_text("3D, Top, Front and Side (Ctrl+Space)").clicked() {
                        self.layout = Layout::Quad;
                    }
                    ui.separator();
                    self.boolean_toolbar(ui);
                });
            });
        });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        let fill = ctx.style().visuals.panel_fill;
        egui::TopBottomPanel::bottom("status").frame(egui::Frame::NONE.fill(fill).inner_margin(egui::Margin { left: 8, right: 8, top: 3, bottom: 3 })).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let tool = match self.tool {
                    Tool::Plugin(i) => self.plugins.plugins.get(i).map(|p| p.name.clone()).unwrap_or_default(),
                    t => t.label().to_string(),
                };
                let mode = if self.edit.is_some() { " · mesh edit" } else { "" };
                ui.label(RichText::new(format!("{tool}{mode}")).strong());
                ui.separator();
                // the facts sit on the right; the message gets the rest
                let mut open_team = false;
                let r = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("{} objects · {} selected", self.map.objects.len(), self.selection.len())).weak());
                    ui.separator();
                    ui.label(RichText::new(format!("grid {} · plane {}", fmt_num(self.settings.grid), fmt_num(self.work_y))).weak());
                    if !self.cursor_text.is_empty() {
                        ui.separator();
                        ui.label(RichText::new(&self.cursor_text).monospace().weak());
                    }
                    if self.team_status(ui) {
                        open_team = true;
                    }
                    ui.separator();
                    ui.add(egui::Label::new(&self.status).truncate()).on_hover_text(&self.status);
                });
                let _ = r;
                if open_team {
                    self.team_ui.open = true;
                }
            });
        });
    }

    fn library_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("library").resizable(true).default_width(250.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt("lib_scroll").show(ui, |ui| {
                crate::themes::section_header(ui, "Tools", |_| {});
                let groups: [(&str, &[Tool]); 4] = [
                    ("Edit", &[Tool::Select, Tool::Face, Tool::Knife]),
                    ("Build", &[Tool::Block, Tool::Wall, Tool::Layout, Tool::Polygon, Tool::Stairs, Tool::Door, Tool::Window, Tool::Trim, Tool::Text]),
                    ("Place", &[Tool::Prop, Tool::Decal, Tool::Light, Tool::Spawn, Tool::Terrain]),
                    ("Gameplay", &[Tool::Prompt, Tool::Teleport]),
                ];
                let gap = ui.spacing().item_spacing.x;
                let w = ((ui.available_width() - gap) / 2.0).floor().max(60.0);
                let mut pick = None;
                for (group, tools) in groups {
                    ui.label(RichText::new(group).small().weak());
                    for row in tools.chunks(2) {
                        ui.horizontal(|ui| {
                            for t in row {
                                let key = t.actions().iter().map(|a| self.keymap.text(*a)).find(|k| !k.is_empty());
                                if crate::themes::tool_button(ui, self.tool == *t, t.label(), key.as_deref(), w).on_hover_text(t.hint()).clicked() {
                                    pick = Some(*t);
                                }
                            }
                        });
                    }
                    ui.add_space(2.0);
                }
                let plugin_tools: Vec<(usize, String, String)> =
                    self.plugins.plugins.iter().enumerate().filter(|(_, p)| p.kind == PluginKind::Tool).map(|(i, p)| (i, p.name.clone(), p.description.clone())).collect();
                if !plugin_tools.is_empty() {
                    ui.label(RichText::new("Plugins").small().weak());
                    for row in plugin_tools.chunks(2) {
                        ui.horizontal(|ui| {
                            for (i, name, desc) in row {
                                if crate::themes::tool_button(ui, self.tool == Tool::Plugin(*i), name, None, w).on_hover_text(desc).clicked() {
                                    pick = Some(Tool::Plugin(*i));
                                }
                            }
                        });
                    }
                }
                if let Some(t) = pick {
                    self.tool = t;
                    self.layout_pts.clear();
                }
                let hint = match self.tool {
                    Tool::Plugin(i) => self.plugins.plugins.get(i).map(|p| p.description.clone()).unwrap_or_default(),
                    t => t.hint().to_string(),
                };
                self.tool_settings_panel(ui, &hint);
                if matches!(self.tool, Tool::Select | Tool::Block) {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Brush shape").small().weak());
                    ui.horizontal_wrapped(|ui| {
                        for s in Shape::ALL {
                            if ui.selectable_label(self.brush_shape == s && self.active_preset.is_none(), s.label()).clicked() {
                                self.brush_shape = s;
                                self.active_preset = None;
                                self.tool = Tool::Block;
                            }
                        }
                    });
                }

                let (mut add_models, mut open_content) = (false, false);
                let mut models_open = false;
                crate::themes::section(
                    ui,
                    "models",
                    "Models",
                    |ui| {
                        open_content = ui.small_button("Half-Life…").on_hover_text("Browse mounted Half-Life / GMod props").clicked();
                        add_models = ui.small_button("Add…").on_hover_text("Add .fbx, .glb, .gltf, .obj or .stl files (or drop them on the window)").clicked();
                    },
                    |_| models_open = true,
                );
                if add_models {
                    self.add_models();
                }
                if open_content {
                    self.open_content();
                }
                if models_open {
                    if self.settings.model_library.is_empty() {
                        ui.label(RichText::new("Add model files (.fbx, .glb, .obj, .stl) to place them as props, or drop them on the window.").small().weak());
                    }
                    let mut remove: Option<usize> = None;
                    let lib_paths: Vec<String> = self.settings.model_library.iter().map(|m| m.path.clone()).collect();
                    let uictx = ui.ctx().clone();
                    for (i, path) in lib_paths.iter().enumerate() {
                        let thumb = self.model_thumb(&uictx, path);
                        let err = matches!(self.models.peek(path), Some(Err(_)));
                        ui.horizontal(|ui| {
                            let mut name = self.settings.model_library.iter().find(|e| e.path == *path).map(|e| e.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| file_name(path));
                            if err {
                                name = format!("(!) {name}");
                            }
                            let sel = self.active_model.as_deref() == Some(path.as_str());
                            let pick = match thumb {
                                Some(t) => ui.add(egui::ImageButton::new((t, vec2(40.0, 40.0))).selected(sel)).on_hover_text(path).clicked(),
                                None => {
                                    ui.add_sized([40.0, 40.0], egui::Spinner::new());
                                    false
                                }
                            };
                            if ui.selectable_label(sel, name).on_hover_text(path).clicked() || pick {
                                self.active_model = Some(path.clone());
                                self.tool = Tool::Prop;
                            }
                            if let Some(e) = self.settings.model_library.iter().find(|e| e.path == *path).filter(|e| !e.split.is_empty()) {
                                let tip = match e.split.as_str() {
                                    "loose" => "Placed as separate parts (its loose pieces). Add the file again to change that.",
                                    "material" => "Placed as separate parts (one per material). Add the file again to change that.",
                                    _ => "Placed as separate parts (one per object). Add the file again to change that.",
                                };
                                ui.label(RichText::new("parts").small().weak()).on_hover_text(tip);
                            }
                            if ui.small_button("x").on_hover_text("Remove from library").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        let m = self.settings.model_library.remove(i);
                        if self.active_model.as_deref() == Some(m.path.as_str()) {
                            self.active_model = None;
                        }
                        let _ = self.settings.save();
                    }
                }

                let mut textures_open = false;
                let mut open_textures = false;
                crate::themes::section(
                    ui,
                    "textures",
                    "Textures",
                    |ui| open_textures = ui.small_button("Open…").on_hover_text("The Textures window: add, tile, set transparency").clicked(),
                    |_| textures_open = true,
                );
                if open_textures {
                    self.show_textures = true;
                }
                if textures_open {
                    let mut pick = None;
                    let uictx = ui.ctx().clone();
                    for t in &self.map.textures {
                        let sel = self.active_texture == Some(t.id);
                        ui.horizontal(|ui| {
                            if let Some(id) = crate::windows::preview(&uictx, &mut self.textures, &mut self.tex_previews, &t.image) {
                                ui.dnd_drag_source(egui::Id::new(("texdrag", t.id)), crate::faces_ui::TexDrop(t.id), |ui| {
                                    ui.add(egui::Image::new((id, vec2(22.0, 22.0))));
                                })
                                .response
                                .on_hover_text("Drag onto an object in a view (hold Alt for just one face)");
                            }
                            if ui.selectable_label(sel, &t.name).on_hover_text("Active texture for decals and 'Apply'").clicked() {
                                pick = Some(t.id);
                            }
                        });
                    }
                    if let Some(id) = pick {
                        self.active_texture = Some(id);
                    }
                    if self.map.textures.is_empty() {
                        ui.label(RichText::new("No textures yet: Textures > Add texture…").small().weak());
                    }
                }
            });
        });
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        if self.edit.is_some() {
            self.edit_panel(ui);
            return;
        }
        if self.tool == Tool::Face {
            self.face_sel.retain(|f| self.map.get(f.0).is_some());
            if self.face_sel.is_empty() {
                ui.label(RichText::new("Faces tool: click faces to texture them separately.").weak());
            } else {
                let targets = self.face_sel.clone();
                self.face_tex_panel(ui, targets);
                if ui.small_button("Clear face selection").clicked() {
                    self.face_sel.clear();
                }
            }
            return;
        }
        if self.selection.is_empty() {
            ui.label(RichText::new("Nothing selected.").weak());
            return;
        }
        if self.inspector_hide_row(ui) || self.selection.is_empty() {
            return;
        }
        // the selection before an edit, for its undo step: only needed when
        // an edit can start this frame (a click, a drag, typing), not every frame
        let may_edit = ui.input(|i| {
            i.pointer.any_pressed() || i.pointer.any_down() || i.pointer.any_released() || i.events.iter().any(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_)))
        }) || ui.memory(|m| m.focused().is_some());
        let before_objs = if may_edit && !self.inspector_editing { self.selected_objects() } else { Vec::new() };
        let mut changed = false;
        let mut save_preset = false;
        let mut rotate = false;
        let mut snap_now = false;
        let mut hollow = false;
        let mut pick_model = false;
        let mut set_alpha: Option<(String, u8)> = None;
        let mut set_tex_alpha: Option<(u64, u8)> = None;
        let tex_alpha: HashMap<u64, (String, u8)> = self.map.textures.iter().map(|t| (t.id, (t.name.clone(), t.alpha))).collect();
        let mut to_mesh = false;
        let mut edit_mesh = false;
        let mut clear_holes = false;
        let mut remove_hole: Option<usize> = None;
        let n = self.selection.len();
        let id = self.selection[0];
        let lib = &self.settings.model_library;
        let folders: Vec<(u64, String)> = self.map.folders.iter().map(|f| (f.id, self.map.folder_path(f.id))).collect();
        let textures: Vec<(u64, String)> = self.map.textures.iter().map(|t| (t.id, t.name.clone())).collect();
        let dests: Vec<(u64, String)> = self.teleport_dests().into_iter().filter(|d| d.0 != id).collect();
        let speed = (self.settings.grid as f64 * 0.25).max(0.01);
        if n > 1 {
            ui.label(RichText::new(format!("{n} selected. Color, material, texture, folder and flags apply to all.")).small().weak());
        }
        let mut shared = None;
        if let Some(o) = self.map.get_mut(id) {
            let shared_before = (o.color, o.material, o.transparency, o.collide, o.anchored, o.folder, o.texture, o.smooth_angle);
            egui::Grid::new("insp_grid").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label("Name");
                changed |= ui.text_edit_singleline(&mut o.name).changed();
                ui.end_row();
                ui.label("Type");
                ui.label(o.type_label());
                ui.end_row();
                ui.label("Folder");
                let cur = folders.iter().find(|f| Some(f.0) == o.folder).map(|f| f.1.clone()).unwrap_or_else(|| "(none)".into());
                egui::ComboBox::from_id_salt("insp_folder").selected_text(cur).width(150.0).show_ui(ui, |ui| {
                    changed |= ui.selectable_value(&mut o.folder, None, "(none)").changed();
                    for (fid, path) in &folders {
                        changed |= ui.selectable_value(&mut o.folder, Some(*fid), path).changed();
                    }
                });
                ui.end_row();
                ui.label("Position");
                changed |= vec3_edit(ui, &mut o.pos, speed, None);
                ui.end_row();
                ui.label("Rotation");
                changed |= vec3_edit(ui, &mut o.rot, 1.0, None);
                ui.end_row();
                match &mut o.kind {
                    Kind::Brush { shape, size, steps, holes } => {
                        ui.label("Shape");
                        changed |= shape_combo(ui, "insp_shape", shape);
                        ui.end_row();
                        ui.label("Size");
                        changed |= vec3_edit(ui, size, speed, Some(0.01));
                        ui.end_row();
                        if *shape == Shape::Stairs {
                            ui.label("Steps");
                            changed |= ui.add(egui::DragValue::new(steps).range(1..=128)).changed();
                            ui.end_row();
                        }
                        if !holes.is_empty() {
                            ui.label(format!("Openings ({})", holes.len()));
                            ui.vertical(|ui| {
                                for (i, h) in holes.iter_mut().enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.label(format!("#{}", i + 1));
                                        if ui.small_button("x").on_hover_text("Remove this opening").clicked() {
                                            remove_hole = Some(i);
                                        }
                                    });
                                    ui.label(RichText::new("min").small());
                                    changed |= vec3_edit(ui, &mut h.min, speed, None);
                                    ui.label(RichText::new("max").small());
                                    changed |= vec3_edit(ui, &mut h.max, speed, None);
                                }
                                clear_holes = ui.small_button("Remove all openings").clicked();
                            });
                            ui.end_row();
                        }
                    }
                    Kind::Mesh { verts, faces } => {
                        ui.label("Mesh");
                        ui.label(format!("{} vertices, {} faces", verts.len(), faces.len()));
                        ui.end_row();
                    }
                    Kind::Prop { model, scale, roblox_mesh_id } => {
                        ui.label("Model");
                        ui.horizontal(|ui| {
                            ui.label(file_name(model)).on_hover_text(model.as_str());
                            if ui.small_button("…").on_hover_text("Use the selected library model").clicked() {
                                pick_model = true;
                            }
                        });
                        ui.end_row();
                        ui.label("Scale");
                        changed |= vec3_edit(ui, scale, 0.01, Some(0.001));
                        ui.end_row();
                        let cur = *self.prop_alpha.entry(model.clone()).or_insert_with(|| crate::model_alpha::model_alpha(model));
                        if let Some(cur) = cur {
                            ui.label("Transparency");
                            let mut want = cur;
                            egui::ComboBox::from_id_salt("prop_alpha")
                                .selected_text(["Solid", "Cut out", "See-through"][cur.min(2) as usize])
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut want, 0, "Solid");
                                    ui.selectable_value(&mut want, 1, "Cut out").on_hover_text("The picture's see-through parts are holes: leaves, bushes, fences, grates");
                                    ui.selectable_value(&mut want, 2, "See-through").on_hover_text("Blended by the picture's alpha: glass, smoke");
                                })
                                .response
                                .on_hover_text("How this model's textures use their transparency. Changes every copy of the model.");
                            if want != cur {
                                set_alpha = Some((model.clone(), want));
                            }
                            ui.end_row();
                        }
                        ui.label("Roblox Mesh ID");
                        let hint = lib.iter().find(|m| m.path == *model).map(|m| m.roblox_mesh_id.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "from library".into());
                        changed |= ui.add(egui::TextEdit::singleline(roblox_mesh_id).hint_text(hint)).changed();
                        ui.end_row();
                    }
                    Kind::Decal { size } => {
                        ui.label("Size");
                        changed |= vec2_edit(ui, size, speed, Some(0.01), ["w", "h"]);
                        ui.end_row();
                    }
                    Kind::Terrain { cells, cell, layers, .. } => {
                        ui.label("Terrain");
                        ui.label(RichText::new(format!("{c}×{c} squares of {cell} studs: {} studs across", fmt_num(*cells as f32 * *cell), c = cells, cell = fmt_num(*cell))).small());
                        ui.end_row();
                        for (l, layer) in layers.iter_mut().enumerate() {
                            ui.label(format!("Layer {}", l + 1));
                            let cur = textures.iter().find(|t| Some(t.0) == *layer).map(|t| t.1.clone()).unwrap_or_else(|| "(none)".into());
                            egui::ComboBox::from_id_salt(("insp_terrain_layer", l)).selected_text(cur).width(150.0).show_ui(ui, |ui| {
                                changed |= ui.selectable_value(layer, None, "(none)").changed();
                                for (tid, name) in &textures {
                                    changed |= ui.selectable_value(layer, Some(*tid), name).changed();
                                }
                            });
                            ui.end_row();
                        }
                        ui.label("");
                        ui.label(RichText::new("Sculpt and paint it with the Terrain tool.").small().weak());
                        ui.end_row();
                    }
                    Kind::Light { range, brightness } => {
                        ui.label("Range");
                        changed |= ui.add(egui::DragValue::new(range).speed(0.25).range(0.0..=1000.0)).changed();
                        ui.end_row();
                        ui.label("Brightness");
                        changed |= ui.add(egui::DragValue::new(brightness).speed(0.05).range(0.0..=100.0)).changed();
                        ui.end_row();
                    }
                    Kind::Spawn { size } => {
                        ui.label("Size");
                        changed |= vec3_edit(ui, size, speed, Some(0.01));
                        ui.end_row();
                    }
                    k @ (Kind::Prompt { .. } | Kind::Teleport { .. } | Kind::Target {}) => {
                        changed |= crate::entities::entity_ui(ui, k, &dests, speed);
                    }
                    Kind::GamePrefab { prefab, options } => {
                        changed |= crate::footlong_prefabs::inspector_ui(ui, prefab, options);
                    }
                }
                ui.label("Color");
                changed |= ui.color_edit_button_srgb(&mut o.color).changed();
                ui.end_row();
                ui.label("Material");
                changed |= material_combo(ui, "insp_mat", &mut o.material);
                ui.end_row();
                ui.label("Texture");
                let cur = textures.iter().find(|t| Some(t.0) == o.texture).map(|t| t.1.clone()).unwrap_or_else(|| "(none)".into());
                egui::ComboBox::from_id_salt("insp_tex").selected_text(cur).width(150.0).show_ui(ui, |ui| {
                    changed |= ui.selectable_value(&mut o.texture, None, "(none)").changed();
                    for (tid, name) in &textures {
                        changed |= ui.selectable_value(&mut o.texture, Some(*tid), name).changed();
                    }
                });
                ui.end_row();
                if o.texture.is_some() || !o.face_tex.is_empty() {
                    ui.label("Texture settings");
                    ui.vertical(|ui| {
                        changed |= crate::faces_ui::tex_params_ui(ui, &mut o.tex_params, "obj_tex_params");
                        if ui.small_button("Open UV editor").on_hover_text(format!("Drag the texture into place ({})", self.keymap.text(crate::keymap::Action::UvEditor))).clicked() {
                            self.uv.open = true;
                        }
                        if !o.face_tex.is_empty() {
                            let n = o.face_tex.iter().filter(|f| f.is_some()).count();
                            ui.label(RichText::new(format!("{n} face(s) have their own texture (Faces tool)")).small().weak());
                        }
                    });
                    ui.end_row();
                    // how each texture on it uses its picture's transparency
                    // (the texture's own setting, shared by everything using it)
                    let mut used: Vec<u64> = o.texture.into_iter().chain(o.face_tex.iter().flatten().filter_map(|f| f.texture)).collect();
                    used.sort_unstable();
                    used.dedup();
                    for (i, tid) in used.iter().take(6).enumerate() {
                        let Some((name, cur)) = tex_alpha.get(tid) else { continue };
                        ui.label(if i == 0 { "Texture transparency" } else { "" });
                        ui.horizontal(|ui| {
                            let mut want = *cur;
                            egui::ComboBox::from_id_salt(("insp_tex_alpha", *tid)).selected_text(["Solid", "Cut out", "See-through"][(*cur).min(2) as usize]).width(95.0).show_ui(ui, |ui| {
                                ui.selectable_value(&mut want, 0, "Solid");
                                ui.selectable_value(&mut want, 1, "Cut out").on_hover_text("The picture's see-through parts are holes: fences, grates, leaves");
                                ui.selectable_value(&mut want, 2, "See-through").on_hover_text("Blended by the picture's alpha: glass, water");
                            });
                            ui.label(RichText::new(name).small().weak()).on_hover_text("This is the texture's setting: everything using it changes");
                            if want != *cur {
                                set_tex_alpha = Some((*tid, want));
                            }
                        });
                        ui.end_row();
                    }
                    if used.len() > 6 {
                        ui.label("");
                        ui.label(RichText::new(format!("+{} more textures (Textures window)", used.len() - 6)).small().weak());
                        ui.end_row();
                    }
                }
                ui.label("Transparency");
                changed |= ui.add(egui::Slider::new(&mut o.transparency, 0.0..=1.0)).changed();
                ui.end_row();
                ui.label("Flags");
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut o.collide, "CanCollide").changed();
                    changed |= ui.checkbox(&mut o.anchored, "Anchored").changed();
                });
                ui.end_row();
                if !matches!(o.kind, Kind::Light { .. } | Kind::Decal { .. } | Kind::Prompt { .. } | Kind::Target {} | Kind::GamePrefab { .. }) {
                    ui.label("Shading").on_hover_text(
                        "Smooth: faces that meet at less than the angle are shaded as one smooth surface (sharper edges stay crisp). An imported model keeps its own shading on Auto at 60°. Also used by the Unity, Blender and Footlong exports.",
                    );
                    changed |= shading_edit(ui, &mut o.smooth_angle);
                    ui.end_row();
                }
            });
            let shared_after = (o.color, o.material, o.transparency, o.collide, o.anchored, o.folder, o.texture, o.smooth_angle);
            if shared_after != shared_before {
                shared = Some(shared_after);
            }
            ui.horizontal_wrapped(|ui| {
                rotate = ui.button("Rotate 90° Y").clicked();
                snap_now = ui.button("Snap to grid").clicked();
                match &o.kind {
                    Kind::Brush { shape, .. } => {
                        save_preset = ui.button("Save as preset").clicked();
                        if *shape == Shape::Box {
                            hollow = ui.button("Make hollow").clicked();
                        }
                        to_mesh = ui.button("Convert to editable mesh").clicked();
                    }
                    Kind::Mesh { .. } => {
                        edit_mesh = ui.button("Edit mesh (Tab)").clicked();
                    }
                    Kind::Prop { .. } | Kind::Decal { .. } => {
                        edit_mesh = ui.button("Edit as mesh (Tab)").on_hover_text("Turns it into an editable mesh with the same textures, then edits its vertices / faces").clicked();
                    }
                    _ => {}
                }
            });
        }
        if n == 1 {
            self.text_inspector(ui, id);
        }
        if let Some((c, m, t, col, anc, folder, tex, smooth)) = shared {
            for sid in self.selection.clone() {
                if let Some(o) = self.map.get_mut(sid) {
                    o.smooth_angle = smooth;
                    o.color = c;
                    o.material = m;
                    o.transparency = t;
                    o.collide = col;
                    o.anchored = anc;
                    o.folder = folder;
                    o.texture = tex;
                }
            }
        }
        if let Some(i) = remove_hole {
            if let Some(Object { kind: Kind::Brush { holes, .. }, .. }) = self.map.get_mut(id) {
                if i < holes.len() {
                    holes.remove(i);
                    changed = true;
                }
            }
        }
        if clear_holes {
            if let Some(Object { kind: Kind::Brush { holes, .. }, .. }) = self.map.get_mut(id) {
                holes.clear();
                changed = true;
            }
        }
        if changed {
            if !self.inspector_editing {
                if before_objs.is_empty() {
                    self.push_undo();
                } else {
                    self.push_undo_restoring(before_objs);
                }
                self.inspector_editing = true;
            }
            self.dirty = true;
        }
        if rotate {
            self.push_undo();
            let origs = self.selected_objects();
            let mut turned = origs.clone();
            for o in &mut turned {
                o.rot.y = (o.rot.y + 90.0) % 360.0;
            }
            let scene = self.scene_cache.build(&self.map, &mut self.models);
            self.collide_objects(&scene, &origs, &mut turned);
            for o in turned {
                if let Some(x) = self.map.get_mut(o.id) {
                    *x = o;
                }
            }
        }
        if snap_now {
            self.push_undo();
            let g = self.settings.grid;
            for sid in self.selection.clone() {
                if let Some(o) = self.map.get_mut(sid) {
                    o.pos = Vec3::new(snap(o.pos.x, g * 0.5), snap(o.pos.y, g * 0.5), snap(o.pos.z, g * 0.5));
                }
            }
        }
        if let Some((tid, mode)) = set_tex_alpha {
            self.push_undo();
            if let Some(t) = self.map.textures.iter_mut().find(|t| t.id == tid) {
                t.alpha = mode;
                self.status = format!("Texture '{}' is now {}", t.name, ["solid", "cut out", "see-through"][mode.min(2) as usize]);
            }
            self.scene_cache.clear();
        }
        if let Some((model, mode)) = set_alpha {
            match crate::model_alpha::set_model_alpha(&model, mode) {
                Ok(n) => {
                    self.models.forget(&model);
                    self.forget_thumb(&model);
                    self.scene_cache.clear();
                    self.prop_alpha.remove(&model);
                    self.status = format!("{} is now {} ({n} material(s), every copy)", file_name(&model), ["solid", "cut out", "see-through"][mode.min(2) as usize]);
                }
                Err(e) => self.status = format!("Couldn't change it: {e}"),
            }
        }
        if pick_model {
            if let Some(m) = self.active_model.clone() {
                self.push_undo();
                if let Some(Object { kind: Kind::Prop { model, .. }, .. }) = self.map.get_mut(id) {
                    *model = m;
                }
            } else {
                self.status = "Select a model in the Library first".into();
            }
        }
        if save_preset {
            if let Some(o) = self.map.get(id) {
                if let Kind::Brush { shape, size, steps, .. } = o.kind {
                    self.settings.presets.push(Preset { name: o.name.clone(), shape, size, color: o.color, material: o.material, steps, transparency: o.transparency });
                    let _ = self.settings.save();
                    self.status = format!("Saved preset '{}'", o.name);
                }
            }
        }
        if hollow {
            self.hollow(id);
        }
        if to_mesh {
            self.convert_to_mesh(id);
        }
        if edit_mesh {
            self.toggle_edit();
        }
    }

    /// Inspector on top, Objects below, with a draggable split between them.
    fn right_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("inspector").resizable(true).default_width(330.0).width_range(260.0..=640.0).show(ctx, |ui| {
            let h = ui.available_height();
            egui::TopBottomPanel::bottom("objects_panel")
                .resizable(true)
                .default_height(h * 0.42)
                .height_range(120.0..=(h - 140.0).max(160.0))
                .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 0, right: 0, top: 6, bottom: 2 }))
                .show_inside(ui, |ui| self.objects_panel(ui));
            egui::CentralPanel::default().frame(egui::Frame::NONE).show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(if self.edit.is_some() { "Mesh edit" } else { "Inspector" });
                    if self.edit.is_none() && !self.selection.is_empty() {
                        ui.label(RichText::new(format!("{} selected", self.selection.len())).weak());
                    }
                });
                ui.add_space(2.0);
                egui::ScrollArea::vertical().id_salt("insp_scroll").auto_shrink([false, false]).show(ui, |ui| {
                    self.inspector(ui);
                });
            });
        });
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_help;
        let km = self.keymap.clone();
        let mut settings = false;
        egui::Window::new("Controls").open(&mut open).default_width(520.0).default_height(560.0).vscroll(true).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Preset: {}", km.scheme.label())).strong());
                if ui.button("Change keys…").on_hover_text("Settings > Controls & shortcuts").clicked() {
                    settings = true;
                }
            });
            ui.label(RichText::new(km.scheme.hint()).small().weak());
            let fly = if km.fly_without_mouse() { "mouse over the 3D view" } else { "hold right mouse" };
            let speed = if km.shift_speed() < 1.0 { "slower" } else { "faster" };
            let mouse = [
                ("Right drag (3D)", "Look around".to_string()),
                (
                    "WASD / Q E",
                    format!(
                        "Fly ({fly}; Shift = {speed}). Keys: {} {} {} {} / {} {}",
                        km.text(crate::keymap::Action::FlyForward),
                        km.text(crate::keymap::Action::FlyLeft),
                        km.text(crate::keymap::Action::FlyBack),
                        km.text(crate::keymap::Action::FlyRight),
                        km.text(crate::keymap::Action::FlyDown),
                        km.text(crate::keymap::Action::FlyUp)
                    ),
                ),
                ("Middle drag", "Pan".to_string()),
                ("Scroll", if km.zoom_to_cursor() { "Zoom toward the cursor".to_string() } else { "Dolly forward / back (2D: zoom at the cursor)".to_string() }),
                ("Drag (Select)", "Move the selection (snaps to the grid; hold Ctrl for free)".to_string()),
                ("Drag handles", "Resize the selection".to_string()),
                ("Shift + drag", "Clone and move".to_string()),
                ("Shift / Ctrl + click", "Add to / remove from the selection".to_string()),
                (
                    "Object list",
                    if km.list_ctrl_toggles() { "Ctrl+click adds or removes one, Shift+click selects a range" } else { "Shift+click adds or removes one, Ctrl+click selects a range" }.to_string(),
                ),
                ("Double-click a view title", "Maximize / restore that view".to_string()),
            ];
            egui::CollapsingHeader::new("Mouse").default_open(true).show(ui, |ui| {
                egui::Grid::new("help_mouse").num_columns(2).striped(true).show(ui, |ui| {
                    for (k, v) in mouse {
                        ui.label(RichText::new(k).strong());
                        ui.label(v);
                        ui.end_row();
                    }
                    for (k, v) in crate::keymap::FIXED {
                        ui.label(RichText::new(*k).strong());
                        ui.label(*v);
                        ui.end_row();
                    }
                });
            });
            let mut groups: Vec<&str> = Vec::new();
            for a in crate::keymap::Action::ALL {
                if !groups.contains(&a.group()) {
                    groups.push(a.group());
                }
            }
            for g in groups {
                egui::CollapsingHeader::new(g).id_salt(("help", g)).default_open(g != "Camera").show(ui, |ui| {
                    egui::Grid::new(("help_grid", g)).num_columns(2).striped(true).show(ui, |ui| {
                        for a in crate::keymap::Action::ALL.iter().filter(|a| a.group() == g) {
                            let k = km.text(*a);
                            if k.is_empty() {
                                continue;
                            }
                            ui.label(RichText::new(k).strong().monospace());
                            ui.label(a.label());
                            ui.end_row();
                        }
                    });
                });
            }
        });
        if settings {
            self.show_settings = true;
        }
        self.show_help = open;
    }

    // ----- viewports ------------------------------------------------------

    fn viewports(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::from_gray(12))).show(ctx, |ui| {
            let full = ui.max_rect();
            let mut scene = self.scene_cache.build(&self.map, &mut self.models);
            if self.map.gun.is_some() && self.play.is_none() {
                scene.extend(crate::gun_ref::overlays(&self.map, &mut self.models, &self.selection));
            }
            if self.map.item.is_some() && self.play.is_none() {
                scene.extend(crate::maker_ref::item_overlays(&self.map, &mut self.models, &self.selection));
            }
            if self.play.is_some() {
                self.play_frame(ctx, full, ui, &scene);
                return;
            }
            if !ui.rect_contains_pointer(full) {
                self.hovered_slot = None;
            }
            let rects: Vec<(usize, Rect)> = match self.layout {
                Layout::Quad => {
                    let g = 1.5;
                    let m = full.center();
                    vec![
                        (0, Rect::from_min_max(full.min, pos2(m.x - g, m.y - g))),
                        (1, Rect::from_min_max(pos2(m.x + g, full.min.y), pos2(full.max.x, m.y - g))),
                        (2, Rect::from_min_max(pos2(full.min.x, m.y + g), pos2(m.x - g, full.max.y))),
                        (3, Rect::from_min_max(pos2(m.x + g, m.y + g), full.max)),
                    ]
                }
                Layout::Single(s) => vec![(s, full)],
            };
            let prof = std::env::var_os("ANVIL_PROFILE").is_some();
            for (slot, r) in rects {
                let t = std::time::Instant::now();
                if slot == 0 {
                    self.view_3d(ui, r, &scene);
                } else {
                    self.view_2d(ui, slot - 1, r, &scene);
                }
                if prof {
                    eprintln!("VIEW {slot}: {:?}", t.elapsed());
                }
            }
        });
    }

    /// Gun / Item Maker: a coloured, labelled badge on every point; hover one for what it does, click to select it.
    fn paint_maker_labels_3d(&mut self, painter: &egui::Painter, rect: Rect, resp: &egui::Response) {
        if !crate::gun_ref::prefs().labels {
            return;
        }
        let mut labels = Vec::new();
        if let Some(spec) = &self.map.gun {
            for t in &spec.points {
                if let Some(o) = self.map.get(t.object).filter(|o| !o.hidden) {
                    labels.push(crate::maker_ref::Label { id: t.object, pos: o.pos, color: t.point.color(), icon: t.point.icon(), name: t.point.label(), help: t.point.help() });
                }
            }
        }
        if let Some(spec) = &self.map.item {
            for t in &spec.points {
                if let Some(o) = self.map.get(t.object).filter(|o| !o.hidden) {
                    labels.push(crate::maker_ref::Label { id: t.object, pos: o.pos, color: t.point.color(), icon: t.point.icon(), name: t.point.label(), help: t.point.help() });
                }
            }
            // a wearable's attach point: the origin, where the game wears it
            if let Some(w) = &spec.wear {
                labels.push(crate::maker_ref::Label {
                    id: WEAR_LABEL_ID,
                    pos: glam::Vec3::ZERO,
                    color: [120, 230, 140],
                    icon: "AT",
                    name: if w.slot.link() == "torso" { "Worn here (sosig torso)" } else { "Worn here (sosig head)" },
                    help: w.slot.help(),
                });
            }
        }
        if labels.is_empty() {
            return;
        }
        let (cam, fov) = (self.cam, self.settings.fov);
        // a handguard the hand can hold anywhere on
        let end = |p| self.map.gun.as_ref().and_then(|s| s.point_object(&self.map, p)).and_then(|id| self.map.get(id)).filter(|o| !o.hidden).map(|o| o.pos);
        if let (Some(a), Some(b)) = (end(crate::gun_maker::Point::GripSupport), end(crate::gun_maker::Point::SupportEnd)) {
            if let Some((a, b)) = cam.project_segment(rect, fov, a, b) {
                painter.line_segment([a, b], Stroke::new(3.0f32, Color32::from_rgb(255, 170, 60)));
            }
        }
        let clicked = resp.clicked_by(egui::PointerButton::Primary);
        if let Some(id) = crate::maker_ref::paint_labels(painter, |p| cam.project(rect, fov, p), &labels, &self.selection, resp.hover_pos(), clicked).filter(|id| *id != WEAR_LABEL_ID) {
            self.selection = vec![id];
        }
    }

    fn toggle_max(&mut self, slot: usize) {
        self.layout = if self.layout == Layout::Quad { Layout::Single(slot) } else { Layout::Quad };
    }

    fn view_2d(&mut self, ui: &mut egui::Ui, vi: usize, rect: Rect, scene: &[Arc<WorldMesh>]) {
        let resp = ui.interact(rect, ui.id().with(("view2d", vi)), Sense::click_and_drag());
        let ctx = ui.ctx().clone();

        if let Some(hp) = resp.hover_pos() {
            self.hovered_slot = Some(vi + 1);
            let cv = self.views[vi];
            let top = cv.kind == ViewKind::Top;
            self.cursor_world = Some(cv.uv_to_world(cv.screen_to_uv(rect, hp), if top { self.work_y } else { 0.0 }));
            let scroll = ctx.input(|i| i.raw_scroll_delta.y);
            if scroll != 0.0 {
                let v = &mut self.views[vi];
                let before = v.screen_to_uv(rect, hp);
                v.zoom = (v.zoom * (scroll * 0.0025).exp()).clamp(0.02, 500.0);
                let c = rect.center();
                v.center = Vec2::new(before.x - (hp.x - c.x) / v.zoom, before.y + (hp.y - c.y) / v.zoom);
            }
            let v = self.views[vi];
            let w = v.uv_to_world(v.screen_to_uv(rect, hp), f32::NAN);
            let (ua, _, va, _, _) = v.axes();
            let names = ["X", "Y", "Z"];
            self.cursor_text = format!("{} {}  {} {}", names[ua], fmt_num(w[ua]), names[va], fmt_num(w[va]));
        }
        if resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary) {
            let d = resp.drag_delta();
            let v = &mut self.views[vi];
            v.center.x -= d.x / v.zoom;
            v.center.y += d.y / v.zoom;
        }
        let header = Rect::from_min_size(rect.min, vec2(rect.width(), 22.0));
        if resp.double_clicked() && resp.interact_pointer_pos().is_some_and(|p| header.contains(p)) {
            self.toggle_max(vi + 1);
        }

        let view = ViewInfo::Ortho { view: self.views[vi], rect };
        if !self.gizmo_input(vi + 1, view, &resp, scene, &ctx) {
            self.input_2d(vi, rect, &resp, scene, &ctx);
        }
        self.context_pick_2d(vi, rect, &resp, scene);
        resp.context_menu(|ui| self.object_context_menu(ui));
        self.texture_drop_2d(vi, rect, &resp, scene, &ctx);
        self.paint_2d(ui, vi, rect, scene);
        let painter = ui.painter_at(rect);
        self.paint_gizmo(&painter, ViewInfo::Ortho { view: self.views[vi], rect }, scene);
    }

    fn plugin_click_2d(&mut self, idx: usize, view: &View2D, rect: Rect, scene: &[Arc<WorldMesh>], p: Pos2) {
        let Some(id) = view2d::pick(view, rect, scene, p) else {
            self.status = "Click on a part".into();
            return;
        };
        let Some(wm) = scene.iter().find(|w| w.id == id) else { return };
        let (_, _, _, _, da) = view.axes();
        let center = (wm.min + wm.max) * 0.5;
        let pts: Vec<Pos2> = wm.pos.iter().map(|q| view.world_to_screen(rect, *q)).collect();
        let mut best: Option<(f32, [u32; 2])> = None;
        for e in &wm.mesh.edges {
            let d = view2d::dist_to_segment(p, pts[e[0] as usize], pts[e[1] as usize]);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, *e));
            }
        }
        let Some((_, e)) = best else { return };
        let mut a = wm.pos[e[0] as usize];
        let mut b = wm.pos[e[1] as usize];
        a[da] = center[da];
        b[da] = center[da];
        let mut normal = Vec3::ZERO;
        normal[da] = 1.0;
        let point = (a + b) * 0.5;
        self.plugin_hit(idx, scene, Hit { id, point, normal, edge: (a, b) });
    }

    fn input_2d(&mut self, vi: usize, rect: Rect, resp: &egui::Response, scene: &[Arc<WorldMesh>], ctx: &egui::Context) {
        if self.edit.is_some() {
            self.edit_input_2d(vi, rect, resp, scene, ctx);
            return;
        }
        let view = self.views[vi];
        let (ua, su, va, sv, da) = view.axes();
        let mods = ctx.input(|i| i.modifiers);
        let add = mods.command || mods.shift;
        let g = self.snap_step();
        let header = Rect::from_min_size(rect.min, vec2(rect.width(), 22.0));
        self.hover_2d(&view, rect, resp.hover_pos(), mods.command);
        if self.poly_extrude.is_some() {
            if resp.clicked() {
                self.extrude_click();
            }
            return;
        }

        if resp.double_clicked() && matches!(self.tool, Tool::Layout | Tool::Polygon) && self.layout_pts.len() >= 3 {
            self.close_layout();
            return;
        }

        // props, lights, spawns and prompts drop the moment you press
        if self.is_place_tool() && self.edit.is_none() && resp.hovered() && ctx.input(|i| i.pointer.primary_pressed()) && !mods.alt {
            if let Some(p) = resp.hover_pos().filter(|p| !header.contains(*p)) {
                let top = view.kind == ViewKind::Top;
                let at = view.uv_to_world(snap2(view.screen_to_uv(rect, p), g), if top { self.work_y } else { 0.0 });
                self.place(at, top);
            }
        }

        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                if !header.contains(p) || self.tool != Tool::Select {
                    let raw_uv = view.screen_to_uv(rect, p);
                    let uv = snap2(raw_uv, g);
                    match self.tool {
                        Tool::Select => {
                            let hit = view2d::pick(&view, rect, scene, p);
                            self.click_select(hit, add);
                        }
                        Tool::Wall => self.status = "Drag in the Top or 3D view to draw a wall".into(),
                        Tool::Trim => self.status = "Click a wall in the 3D view to add trim".into(),
                        Tool::Layout | Tool::Polygon => {
                            if view.kind == ViewKind::Top {
                                let _ = uv;
                                let w = self.straight_point(view.uv_to_world(raw_uv, self.work_y), mods.command);
                                let near_first = self.layout_pts.first().is_some_and(|f| (view.world_to_screen(rect, *f) - p).length() < 9.0);
                                self.layout_click(w, near_first);
                            } else {
                                self.status = "Draw outlines in the Top view (or on the ground in 3D)".into();
                            }
                        }
                        Tool::Door | Tool::Window => {
                            if let Some(id) = view2d::pick(&view, rect, scene, p) {
                                let depth = self.map.get(id).map(|o| o.pos[da]).unwrap_or(0.0);
                                let at = view.uv_to_world(raw_uv, depth);
                                self.cut_opening_at(id, at, crate::mesh_openings::view_ray(&view, at), self.tool == Tool::Window, !mods.command);
                            } else {
                                self.status = "Click on a wall".into();
                            }
                        }
                        Tool::Decal => {
                            let (at, n) = match view.kind {
                                ViewKind::Top => (view.uv_to_world(uv, self.work_y), Vec3::Y),
                                ViewKind::Front => (view.uv_to_world(uv, 0.0), Vec3::Z),
                                ViewKind::Side => (view.uv_to_world(uv, 0.0), Vec3::NEG_X),
                            };
                            self.place_decal(at, n);
                        }
                        Tool::Plugin(i) => self.plugin_click_2d(i, &view, rect, scene, p),
                        Tool::Knife => self.status = "Knife: drag a line across what you want to cut".into(),
                        Tool::Teleport => {
                            let top = view.kind == ViewKind::Top;
                            self.teleport_click(view.uv_to_world(uv, if top { self.work_y } else { 0.0 }));
                        }
                        Tool::Stairs => {
                            let pt = self.stair_point_2d(&view, rect, p);
                            self.stair_click(pt);
                        }
                        Tool::Face => {
                            let hit = view2d::pick(&view, rect, scene, p);
                            let f = match view.kind {
                                ViewKind::Top => 2,
                                ViewKind::Front => 4,
                                ViewKind::Side => 1,
                            };
                            self.face_click_2d(hit, f, add);
                        }
                        Tool::Text => {
                            let (at, yaw) = match view.kind {
                                ViewKind::Top => (view.uv_to_world(uv, self.work_y), 0.0),
                                ViewKind::Front => (view.uv_to_world(uv, 0.0), 0.0),
                                ViewKind::Side => (view.uv_to_world(uv, 0.0), -90.0),
                            };
                            self.place_text(at, yaw, None);
                        }
                        _ if self.is_place_tool() => {} // already placed on the press
                        _ => {
                            let top = view.kind == ViewKind::Top;
                            let at = view.uv_to_world(uv, if top { self.work_y } else { 0.0 });
                            self.place(at, top);
                        }
                    }
                }
            }
        }

        if resp.drag_started_by(PointerButton::Primary) {
            let start = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()).unwrap_or(rect.center());
            self.drag_cur = start;
            let uv = view.screen_to_uv(rect, start);
            self.drag = match self.tool {
                Tool::Select => {
                    if let Some((handle, bmin, bmax)) = self.handle_at(&view, rect, scene, start) {
                        self.push_undo();
                        let (a, b) = (view.to_uv(bmin), view.to_uv(bmax));
                        Drag::Resize2D { view: vi, handle, uv_min: a.min(b), uv_max: a.max(b), wmin: bmin, wmax: bmax, origs: self.selected_objects() }
                    } else if let Some(id) = view2d::pick(&view, rect, scene, start) {
                        if !self.selection.contains(&id) {
                            if !mods.command {
                                self.selection.clear();
                            }
                            self.selection.push(id);
                        }
                        let (bmin, bmax) = sel_bounds(scene, &self.selection).unwrap_or((Vec3::ZERO, Vec3::ZERO));
                        self.push_undo();
                        if mods.shift {
                            self.duplicate(Vec3::ZERO);
                            self.status = "Cloned selection".into();
                        }
                        let (a, b) = (view.to_uv(bmin), view.to_uv(bmax));
                        Drag::Move2D { view: vi, start_uv: uv, bmin_uv: a.min(b), bmin, bmax, origs: self.sel_positions() }
                    } else {
                        Drag::Marquee { view: vi, start }
                    }
                }
                Tool::Wall if view.kind == ViewKind::Top => Drag::Wall2D { view: vi, start: view.uv_to_world(snap2(uv, g), self.work_y) },
                Tool::Block | Tool::Wall => Drag::Create2D { view: vi, start_uv: snap2(uv, g) },
                Tool::Door | Tool::Window => Drag::Opening { slot: vi + 1 },
                Tool::Layout | Tool::Polygon if view.kind == ViewKind::Top && self.layout_pts.is_empty() => {
                    Drag::Outline2D { view: vi, start: view.uv_to_world(snap2(uv, g), self.work_y), square: mods.alt }
                }
                Tool::Knife => Drag::Knife { slot: vi + 1, start: if mods.command { start } else { view.uv_to_screen(rect, snap2(uv, g)) } },
                _ => Drag::None,
            };
        }

        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                self.drag_cur = p;
            }
            let cur_uv = view.screen_to_uv(rect, self.drag_cur);
            if let Drag::Outline2D { square, .. } | Drag::Outline3D { square, .. } = &mut self.drag {
                *square = mods.alt;
            }
            let mut moved: Option<(Vec3, Vec3, Vec3, Vec<(u64, Vec3)>)> = None;
            match &self.drag {
                Drag::Move2D { view: dv, start_uv, bmin_uv, bmin, bmax, origs } if *dv == vi => {
                    let target = *bmin_uv + (cur_uv - *start_uv);
                    let wd = view.uv_delta_to_world(snap2(target, g) - *bmin_uv);
                    moved = Some((wd, *bmin, *bmax, origs.clone()));
                }
                Drag::Resize2D { view: dv, handle, uv_min, uv_max, wmin, wmax, origs } if *dv == vi => {
                    let c = snap2(cur_uv, g);
                    let minsz = if g > 0.0 { g } else { 0.01 };
                    let (mut a, mut b) = (*uv_min, *uv_max);
                    match handle.0 {
                        1 => b.x = c.x.max(a.x + minsz),
                        -1 => a.x = c.x.min(b.x - minsz),
                        _ => {}
                    }
                    match handle.1 {
                        1 => b.y = c.y.max(a.y + minsz),
                        -1 => a.y = c.y.min(b.y - minsz),
                        _ => {}
                    }
                    let mut nmin = *wmin;
                    let mut nmax = *wmax;
                    let mut axes = vec![ua, va];
                    if mods.shift {
                        // Shift: same factor on every axis (the unseen one scales about its middle)
                        let ow = (*uv_max - *uv_min).max(Vec2::splat(1e-6));
                        let (fu, fv) = ((b.x - a.x) / ow.x, (b.y - a.y) / ow.y);
                        let f = match (handle.0 != 0, handle.1 != 0) {
                            (true, true) => fu.max(fv),
                            (true, false) => fu,
                            (false, true) => fv,
                            _ => 1.0,
                        };
                        let fit = |lo: f32, hi: f32, h: i32| match h {
                            1 => (lo, lo + (hi - lo) * f),
                            -1 => (hi - (hi - lo) * f, hi),
                            _ => {
                                let (c, half) = ((lo + hi) * 0.5, (hi - lo) * f * 0.5);
                                (c - half, c + half)
                            }
                        };
                        let (ax0, ax1) = fit(uv_min.x, uv_max.x, handle.0);
                        let (ay0, ay1) = fit(uv_min.y, uv_max.y, handle.1);
                        a = Vec2::new(ax0, ay0);
                        b = Vec2::new(ax1, ay1);
                        let (dc, dh) = ((wmin[da] + wmax[da]) * 0.5, (wmax[da] - wmin[da]) * f * 0.5);
                        nmin[da] = dc - dh;
                        nmax[da] = dc + dh;
                        axes.push(da);
                    }
                    let (x0, x1) = (a.x * su, b.x * su);
                    nmin[ua] = x0.min(x1);
                    nmax[ua] = x0.max(x1);
                    let (y0, y1) = (a.y * sv, b.y * sv);
                    nmin[va] = y0.min(y1);
                    nmax[va] = y0.max(y1);
                    apply_scale(&mut self.map, origs, *wmin, *wmax, nmin, nmax, &axes);
                }
                _ => {}
            }
            if let Some((wd, bmin, bmax, origs)) = moved {
                let wd = self.hook_move(scene, bmin, bmax, wd);
                let wd = self.collide_translate(scene, &origs, wd);
                for (id, p) in origs {
                    if let Some(o) = self.map.get_mut(id) {
                        o.pos = p + wd;
                    }
                }
            }
        }

        if resp.drag_stopped_by(PointerButton::Primary) {
            let drag = std::mem::replace(&mut self.drag, Drag::None);
            let cur_uv = view.screen_to_uv(rect, self.drag_cur);
            match drag {
                Drag::Marquee { view: dv, start } if dv == vi => {
                    let r = Rect::from_two_pos(start, self.drag_cur);
                    if !add {
                        self.selection.clear();
                    }
                    let mut have: std::collections::HashSet<u64> = self.selection.iter().copied().collect();
                    for wm in scene {
                        if r.contains_rect(view.screen_rect(rect, wm.min, wm.max)) && have.insert(wm.id) {
                            self.selection.push(wm.id);
                        }
                    }
                }
                Drag::Create2D { view: dv, start_uv } if dv == vi => {
                    let end = snap2(cur_uv, g);
                    let end = if mods.shift { crate::previews::square_end(start_uv, end) } else { end };
                    self.create_from_rect(&view, start_uv, end, scene);
                }
                Drag::Outline2D { view: dv, start, square } if dv == vi => {
                    let uv = if mods.command { cur_uv } else { snap2(cur_uv, g) };
                    let pts = crate::previews::outline_rect(start, view.uv_to_world(uv, start.y), square);
                    if !pts.is_empty() {
                        self.layout_pts = pts;
                        self.close_layout();
                    }
                }
                Drag::Wall2D { view: dv, start } if dv == vi => {
                    let end = self.straight_end(start, view.uv_to_world(cur_uv, self.work_y), mods.command);
                    self.create_wall(start, end);
                }
                Drag::Opening { slot } if slot == vi + 1 => {
                    if let Some(id) = view2d::pick(&view, rect, scene, self.drag_cur) {
                        let depth = self.map.get(id).map(|o| o.pos[da]).unwrap_or(0.0);
                        let at = view.uv_to_world(cur_uv, depth);
                        self.cut_opening_at(id, at, crate::mesh_openings::view_ray(&view, at), self.tool == Tool::Window, !mods.command);
                    }
                }
                Drag::Knife { slot, start } if slot == vi + 1 => {
                    let end = if mods.command { self.drag_cur } else { view.uv_to_screen(rect, snap2(cur_uv, g)) };
                    self.knife_release_2d(&view, rect, scene, start, end);
                }
                _ => {}
            }
        }
    }

    fn handle_at(&self, view: &View2D, rect: Rect, scene: &[Arc<WorldMesh>], p: Pos2) -> Option<((i32, i32), Vec3, Vec3)> {
        if self.tool != Tool::Select || self.selection.is_empty() {
            return None;
        }
        let (bmin, bmax) = sel_bounds(scene, &self.selection)?;
        let r = view.screen_rect(rect, bmin, bmax);
        view2d::handles(r).into_iter().find(|(_, hp)| (*hp - p).length() < 7.0).map(|(h, _)| (h, bmin, bmax))
    }

    /// Every object's outline in a 2D view (selected ones last, in red).
    fn wireframes(&self, view: &View2D, rect: Rect, scene: &[Arc<WorldMesh>]) -> std::sync::Arc<Vec<egui::Shape>> {
        let mut out = Vec::new();
        // wireframe lines are costly to draw: past this many, detailed props
        // (not selected ones) show as their outline box
        let mut budget: usize = 40_000;
        let selected: std::collections::HashSet<u64> = self.selection.iter().copied().collect();
        let mut pts: Vec<Pos2> = Vec::new();
        // in a flat view many edges land on the same line (a box's 12 edges
        // are 4 lines): draw each line once
        let mut drawn: std::collections::HashSet<[i32; 4]> = std::collections::HashSet::new();
        let key = |a: Pos2, b: Pos2| {
            let (a, b) = if (a.x, a.y) <= (b.x, b.y) { (a, b) } else { (b, a) };
            [(a.x * 4.0).round() as i32, (a.y * 4.0).round() as i32, (b.x * 4.0).round() as i32, (b.y * 4.0).round() as i32]
        };
        for pass in 0..2 {
            for wm in scene {
                let sel = selected.contains(&wm.id);
                if (pass == 1) != sel {
                    continue;
                }
                let r = view.screen_rect(rect, wm.min, wm.max);
                if !r.intersects(rect) {
                    continue;
                }
                let col = if sel { Color32::from_rgb(255, 72, 72) } else { lighten(wm.color) };
                if r.width() < 3.0 && r.height() < 3.0 {
                    out.push(egui::Shape::circle_filled(r.center(), 2.0, col));
                    continue;
                }
                let stroke = Stroke::new(if sel { 1.6f32 } else { 1.0 }, col);
                let dense = wm.mesh.edges.len() > 300;
                if dense && (r.width().max(r.height()) < 120.0 || (!sel && wm.mesh.edges.len() > budget)) {
                    // dense prop drawn small: its outline box reads just as well
                    out.push(egui::Shape::rect_stroke(r, CornerRadius::ZERO, stroke, StrokeKind::Middle));
                    continue;
                }
                if dense && !sel {
                    budget -= wm.mesh.edges.len();
                }
                pts.clear();
                pts.extend(wm.pos.iter().map(|p| view.world_to_screen(rect, *p)));
                drawn.clear();
                for e in &wm.mesh.edges {
                    let (a, b) = (pts[e[0] as usize], pts[e[1] as usize]);
                    // skip lines that are off this view or shorter than a pixel
                    if (a - b).length_sq() < 0.25 || !rect.intersects(Rect::from_two_pos(a, b)) {
                        continue;
                    }
                    if drawn.insert(key(a, b)) {
                        out.push(egui::Shape::line_segment([a, b], stroke));
                    }
                }
            }
        }

        std::sync::Arc::new(out)
    }

    fn paint_2d(&self, ui: &egui::Ui, vi: usize, rect: Rect, scene: &[Arc<WorldMesh>]) {
        let painter = ui.painter_at(rect);
        let view = self.views[vi];
        let (ua, _, va, _, _) = view.axes();
        painter.rect_filled(rect, CornerRadius::ZERO, rgb(self.settings.bg_2d));
        view.draw_grid(&painter, rect, self.settings.grid);

        // the wireframes only change with the view, the scene or the
        // selection: reuse last frame's lines when none of those did
        let wire_key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (view.kind as u8, view.center.x.to_bits(), view.center.y.to_bits(), view.zoom.to_bits()).hash(&mut h);
            (rect.min.x.to_bits(), rect.min.y.to_bits(), rect.max.x.to_bits(), rect.max.y.to_bits()).hash(&mut h);
            for wm in scene {
                (Arc::as_ptr(wm) as usize).hash(&mut h);
            }
            self.selection.hash(&mut h);
            h.finish()
        };
        let cached = self.wire_cache.borrow().get(&vi).filter(|c| c.0 == wire_key).map(|c| c.1.clone());
        match cached {
            Some(shapes) => painter.extend(shapes.iter().cloned()),
            None => {
                let shapes = self.wireframes(&view, rect, scene);
                painter.extend(shapes.iter().cloned());
                self.wire_cache.borrow_mut().insert(vi, (wire_key, shapes));
            }
        }

        let font = FontId::proportional(12.0);
        if self.tool == Tool::Select && self.edit.is_none() {
            if let Some((bmin, bmax)) = sel_bounds(scene, &self.selection) {
                let r = view.screen_rect(rect, bmin, bmax);
                painter.rect_stroke(r.expand(2.0), CornerRadius::ZERO, Stroke::new(1.0f32, Color32::from_rgb(255, 205, 70)), StrokeKind::Outside);
                for (_, hp) in view2d::handles(r.expand(2.0)) {
                    let hr = Rect::from_center_size(hp, vec2(7.0, 7.0));
                    painter.rect_filled(hr, CornerRadius::ZERO, Color32::WHITE);
                    painter.rect_stroke(hr, CornerRadius::ZERO, Stroke::new(1.0f32, Color32::BLACK), StrokeKind::Inside);
                }
                let size = bmax - bmin;
                painter.text(r.center_top() - vec2(0.0, 8.0), Align2::CENTER_BOTTOM, format!("{} x {}", fmt_num(size[ua]), fmt_num(size[va])), font.clone(), Color32::from_rgb(255, 205, 70));
            }
        }

        self.paint_team_2d(&painter, &view, rect, scene);
        self.paint_entities_2d(&painter, &view, rect);
        if self.tool == Tool::Stairs {
            self.paint_stair_preview_2d(&painter, &view, rect, ui.input(|i| i.pointer.hover_pos()));
        }
        {
            let (hp, down, free) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_down(), i.modifiers.command));
            self.paint_previews_2d(&painter, vi, &view, rect, scene, hp, down, free);
        }
        if self.edit.is_some() {
            self.paint_edit_2d(&painter, &view, rect);
        }

        let g = self.snap_step();
        let preview = Color32::from_rgb(120, 220, 255);
        // building / polygon outline in progress
        if view.kind == ViewKind::Top && !self.layout_pts.is_empty() {
            let pts: Vec<Pos2> = self.layout_pts.iter().map(|p| view.world_to_screen(rect, *p)).collect();
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], Stroke::new(2.0f32, preview));
            }
            if let Some(hp) = ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p)) {
                let free = ui.input(|i| i.modifiers.command);
                let cur = view.world_to_screen(rect, self.straight_point(view.uv_to_world(view.screen_to_uv(rect, hp), self.work_y), free));
                if let Some(last) = pts.last() {
                    painter.line_segment([*last, cur], Stroke::new(1.0f32, preview.gamma_multiply(0.6)));
                }
            }
            for (i, p) in pts.iter().enumerate() {
                painter.circle_filled(*p, if i == 0 { 6.0 } else { 4.0 }, if i == 0 { Color32::from_rgb(255, 205, 70) } else { preview });
            }
        }
        match &self.drag {
            Drag::Marquee { view: dv, start } if *dv == vi => {
                let r = Rect::from_two_pos(*start, self.drag_cur);
                painter.rect_filled(r, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(120, 200, 255, 24));
                painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0f32, preview), StrokeKind::Inside);
            }
            Drag::EditMarquee { view: Some(dv), start } if *dv == vi => {
                let r = Rect::from_two_pos(*start, self.drag_cur);
                painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0f32, preview), StrokeKind::Inside);
            }
            Drag::Create2D { view: dv, start_uv } if *dv == vi => {
                let end = snap2(view.screen_to_uv(rect, self.drag_cur), g);
                let end = if ui.input(|i| i.modifiers.shift) { crate::previews::square_end(*start_uv, end) } else { end };
                let r = Rect::from_two_pos(view.uv_to_screen(rect, *start_uv), view.uv_to_screen(rect, end));
                painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.5f32, preview), StrokeKind::Inside);
                let d = (end - *start_uv).abs();
                painter.text(r.center_top() - vec2(0.0, 6.0), Align2::CENTER_BOTTOM, format!("{} x {}", fmt_num(d.x), fmt_num(d.y)), font.clone(), preview);
            }
            Drag::Wall2D { view: dv, start } if *dv == vi => {
                let end = self.straight_end(*start, view.uv_to_world(view.screen_to_uv(rect, self.drag_cur), self.work_y), ui.input(|i| i.modifiers.command));
                let (a, b) = (view.world_to_screen(rect, *start), view.world_to_screen(rect, end));
                let thick = (self.settings.wall_thickness * view.zoom).max(2.0);
                painter.line_segment([a, b], Stroke::new(thick, preview.gamma_multiply(0.5)));
                painter.line_segment([a, b], Stroke::new(1.0f32, preview));
                let len = (end - *start).length();
                painter.text(b + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, format!("{} long", fmt_num(len)), font.clone(), preview);
            }
            Drag::Knife { slot, start } if *slot == vi + 1 => {
                let snap_on = !ui.input(|i| i.modifiers.command);
                let end = if snap_on { view.uv_to_screen(rect, snap2(view.screen_to_uv(rect, self.drag_cur), g)) } else { self.drag_cur };
                paint_knife_line(&painter, *start, end, self.settings.knife_split);
            }
            _ => {}
        }

        painter.text(rect.min + vec2(8.0, 5.0), Align2::LEFT_TOP, view.label(), FontId::proportional(13.0), Color32::from_gray(170));
        let hovered = self.hovered_slot == Some(vi + 1);
        painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0f32, if hovered { Color32::from_gray(120) } else { Color32::from_gray(45) }), StrokeKind::Inside);
    }

    fn view_3d(&mut self, ui: &mut egui::Ui, rect: Rect, scene: &[Arc<WorldMesh>]) {
        let resp = ui.interact(rect, ui.id().with("view3d"), Sense::click_and_drag());
        let ctx = ui.ctx().clone();
        if resp.hovered() {
            self.hovered_slot = Some(0);
        }
        let header = Rect::from_min_size(rect.min, vec2(rect.width(), 22.0));
        if resp.double_clicked() && resp.interact_pointer_pos().is_some_and(|p| header.contains(p)) {
            self.toggle_max(0);
        }
        let gview = ViewInfo::Persp { cam: self.cam, rect, fov: self.settings.fov };
        let posing = self.pose_input(rect, &resp, &ctx);
        if posing || self.gizmo_input(0, gview, &resp, scene, &ctx) {
            self.camera_nav(rect, &resp, &ctx);
        } else {
            self.input_3d(rect, &resp, scene, &ctx);
        }
        if !posing {
            self.context_pick_3d(rect, &resp, scene);
        }
        resp.context_menu(|ui| self.object_context_menu(ui));
        self.texture_drop_3d(rect, &resp, scene, &ctx);
        let drop_resp = resp.clone();

        // while the camera moves, a slow view draws at lower resolution, then
        // sharp again a moment after it stops
        let now = ctx.input(|i| i.time);
        if self.last_cam != Some(self.cam) {
            self.last_cam = Some(self.cam);
            self.cam_moved_at = now;
        }
        let moving = now - self.cam_moved_at < 0.2;
        let mut scale = self.settings.render_scale.clamp(0.25, 2.0);
        if moving && self.settings.fast_motion && self.renderer.full_ms > 14.0 {
            scale *= (14.0 / self.renderer.full_ms).sqrt().clamp(0.4, 0.8);
        }
        if moving {
            ctx.request_repaint_after(std::time::Duration::from_millis(220));
        }
        let lighting = self.view_lighting(scene, &ctx);
        let opts = RenderOpts {
            fov: self.settings.fov,
            grid: self.settings.grid,
            plane_y: self.work_y,
            show_grid: self.settings.show_grid_3d,
            outlines: self.settings.outlines_3d,
            bg: self.settings.bg_3d,
            scale,
            filter: self.settings.texture_filtering,
            lighting,
        };
        let remote = self.team_remote_sel();
        let tex = self.renderer.render(&ctx, rect, &self.cam, &opts, scene, &self.selection, &remote, &mut self.textures);
        let painter = ui.painter_at(rect);
        painter.image(tex, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        if let Some(fx) = &opts.lighting.post {
            crate::postfx::paint_overlays(&painter, rect, fx, self.renderer.glow());
        }

        let fov = self.settings.fov;
        let preview = Color32::from_rgb(120, 220, 255);
        if let Drag::Wall3D { start } = &self.drag {
            let (o, d) = self.cam.ray(rect, fov, self.drag_cur);
            if let Some(p) = ray_plane(o, d, self.work_y) {
                let end = self.straight_end(*start, Vec3::new(p.x, self.work_y, p.z), resp.ctx.input(|i| i.modifiers.command));
                let h = Vec3::Y * self.settings.wall_height;
                for (a, b) in [(*start, end), (*start + h, end + h), (*start, *start + h), (end, end + h)] {
                    if let Some((sa, sb)) = self.cam.project_segment(rect, fov, a, b) {
                        painter.line_segment([sa, sb], Stroke::new(1.5f32, preview));
                    }
                }
            }
        }
        if !self.layout_pts.is_empty() {
            let mut pts = self.layout_pts.clone();
            if let Some(hp) = resp.hover_pos() {
                let (o, d) = self.cam.ray(rect, fov, hp);
                if let Some(p) = ray_plane(o, d, self.work_y) {
                    let free = resp.ctx.input(|i| i.modifiers.command);
                    pts.push(self.straight_point(Vec3::new(p.x, self.work_y, p.z), free));
                }
            }
            for w in pts.windows(2) {
                if let Some((a, b)) = self.cam.project_segment(rect, fov, w[0], w[1]) {
                    painter.line_segment([a, b], Stroke::new(2.0f32, preview));
                }
            }
            for (i, p) in self.layout_pts.iter().enumerate() {
                if let Some(s) = self.cam.project(rect, fov, *p) {
                    painter.circle_filled(s, if i == 0 { 6.0 } else { 4.0 }, if i == 0 { Color32::from_rgb(255, 205, 70) } else { preview });
                }
            }
        }
        if self.tool == Tool::Face {
            self.paint_face_selection(&painter, rect, scene);
        }
        if let Some(start) = self.is_knife_drag(0) {
            paint_knife_line(&painter, start, self.drag_cur, self.settings.knife_split);
        }
        self.paint_team_3d(&painter, rect);
        self.paint_entities_3d(&painter, rect);
        if !posing {
            self.paint_maker_labels_3d(&painter, rect, &resp);
        }
        self.paint_texture_drop_hover(&painter, rect, &drop_resp, scene);
        if self.tool == Tool::Stairs {
            self.paint_stair_preview_3d(&painter, rect, scene, resp.hover_pos());
        }
        if self.tool == Tool::Terrain && self.edit.is_none() {
            self.paint_terrain_brush(&painter, rect, scene, resp.hover_pos());
        }
        {
            let (down, free) = ui.input(|i| (i.pointer.primary_down(), i.modifiers.command));
            self.paint_previews_3d(&painter, rect, scene, resp.hover_pos(), down, free);
        }
        if posing {
            self.paint_pose_edit(&painter, rect);
        } else {
            self.paint_gizmo(&painter, ViewInfo::Persp { cam: self.cam, rect, fov }, scene);
        }
        if self.edit.is_some() {
            self.paint_edit_3d(&painter, rect);
            if let Drag::EditMarquee { view: None, start } = &self.drag {
                painter.rect_stroke(Rect::from_two_pos(*start, self.drag_cur), CornerRadius::ZERO, Stroke::new(1.0f32, preview), StrokeKind::Inside);
            }
        }

        let bar = Rect::from_min_size(rect.min + vec2(4.0, 3.0), vec2((rect.width() - 8.0).max(10.0), 20.0));
        let mut pick: Option<u8> = None;
        let cur = self.view_preset;
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (i, label) in ["Persp", "Top", "Bottom", "Front", "Back", "Left", "Right"].iter().enumerate() {
                    let r = ui.selectable_label(cur == i as u8, RichText::new(*label).small().strong());
                    if r.clicked() {
                        pick = Some(i as u8);
                    }
                }
                ui.add_space(6.0);
                let hint = if cur == 0 { "right-drag: look  ·  WASD fly" } else { "right/middle-drag: pan  ·  scroll: zoom" };
                ui.label(RichText::new(hint).small().color(Color32::from_gray(190)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let on = self.settings.enhanced_preview;
                    let r = ui.selectable_label(on, RichText::new(if on { "Enhanced: On" } else { "Enhanced: Off" }).small().strong()).on_hover_text(match self.baker.current() {
                        Some(b) if on => format!("{ENHANCED_HINT}\n\nLast bake: {} objects, {} light samples about {:.1} studs apart, {:.1} s.", b.len(), b.samples, b.texel, b.millis as f32 / 1000.0),
                        _ => ENHANCED_HINT.to_string(),
                    });
                    if r.clicked() {
                        self.settings.enhanced_preview = !on;
                        let _ = self.settings.save();
                    }
                    if on {
                        if let Some(n) = self.bake_note() {
                            ui.label(RichText::new(n).small().color(Color32::from_gray(200)));
                        }
                    }
                });
            });
        });
        if let Some(v) = pick {
            self.set_view(v, rect);
        }
        let hovered = self.hovered_slot == Some(0);
        painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0f32, if hovered { Color32::from_gray(140) } else { Color32::from_gray(45) }), StrokeKind::Inside);
    }

    /// Camera keys and mouse: right drag looks, WASD / Q E fly (while the
    /// right mouse is held, or whenever the mouse is over the view with the
    /// Studio preset), middle drag pans, scroll zooms, `,` / `.` orbit.
    fn camera_nav(&mut self, rect: Rect, resp: &egui::Response, ctx: &egui::Context) {
        use crate::keymap::Action as A;
        let (dt, scroll, sec_down, mods) = ctx.input(|i| (i.stable_dt.min(0.1), i.raw_scroll_delta.y, i.pointer.secondary_down(), i.modifiers));
        let km = self.keymap.clone();
        let held = |a: A| ctx.input(|i| km.held(i, a));
        let typing = ctx.wants_keyboard_input();
        let mouse_fly = sec_down && (resp.hovered() || resp.dragged_by(PointerButton::Secondary));
        let flying = !typing && (mouse_fly || (km.fly_without_mouse() && resp.hovered()));
        let boost = if mods.shift { km.shift_speed() } else { 1.0 };
        if self.cam.is_ortho() {
            // flat views: pan with right / middle drag (or WASD), zoom to the cursor
            let upp = self.cam.ortho * 2.0 / rect.height().max(1.0);
            if resp.dragged_by(PointerButton::Secondary) || resp.dragged_by(PointerButton::Middle) {
                let d = resp.drag_delta();
                self.cam.pos += (-self.cam.right() * d.x + self.cam.up() * d.y) * upp;
            }
            if flying {
                let mut mv = Vec3::ZERO;
                for (a, dir) in [(A::FlyForward, self.cam.up()), (A::FlyBack, -self.cam.up()), (A::FlyRight, self.cam.right()), (A::FlyLeft, -self.cam.right())] {
                    if held(a) {
                        mv += dir;
                    }
                }
                if mv != Vec3::ZERO {
                    self.cam.pos += mv * self.cam.ortho * dt * boost;
                    ctx.request_repaint();
                }
                if mouse_fly {
                    ctx.request_repaint();
                }
            }
            if let (true, Some(hp)) = (scroll != 0.0, resp.hover_pos()) {
                let fov = self.settings.fov;
                let before = self.cam.ray(rect, fov, hp).0;
                self.cam.ortho = (self.cam.ortho * (-scroll * 0.0025).exp()).clamp(0.25, 50_000.0);
                let after = self.cam.ray(rect, fov, hp).0;
                self.cam.pos += before - after;
            }
            return;
        }

        if resp.dragged_by(PointerButton::Secondary) {
            let d = resp.drag_delta();
            self.cam.yaw += d.x * 0.005;
            self.cam.pitch = (self.cam.pitch - d.y * 0.005).clamp(-1.54, 1.54);
        }
        if flying {
            let (f, r) = (self.cam.forward(), self.cam.right());
            let mut mv = Vec3::ZERO;
            for (a, dir) in [(A::FlyForward, f), (A::FlyBack, -f), (A::FlyRight, r), (A::FlyLeft, -r), (A::FlyUp, Vec3::Y), (A::FlyDown, -Vec3::Y)] {
                if held(a) {
                    mv += dir;
                }
            }
            if mv != Vec3::ZERO {
                self.cam.pos += mv.normalize() * self.settings.cam_speed * boost * dt;
                ctx.request_repaint();
            }
            if mouse_fly {
                ctx.request_repaint();
            }
            // `,` / `.`: circle around the last focused selection (or the point ahead)
            let turn = (held(A::OrbitRight) as i32 - held(A::OrbitLeft) as i32) as f32;
            if turn != 0.0 {
                let fw = self.cam.forward();
                let pivot = self.cam_pivot.unwrap_or_else(|| ray_plane(self.cam.pos, fw, self.work_y).filter(|p| (*p - self.cam.pos).length() < 400.0).unwrap_or(self.cam.pos + fw * 40.0));
                let a = turn * std::f32::consts::FRAC_PI_2 * dt * boost;
                self.cam.pos = pivot + Quat::from_rotation_y(a) * (self.cam.pos - pivot);
                self.cam.yaw -= a;
                ctx.request_repaint();
            }
        }
        if resp.dragged_by(PointerButton::Middle) {
            let d = resp.drag_delta();
            let k = self.settings.cam_speed * 0.01;
            self.cam.pos += (-self.cam.right() * d.x + self.cam.up() * d.y) * k;
        }
        if resp.hovered() && scroll != 0.0 {
            let step = scroll * 0.0025 * self.settings.cam_speed;
            let dir = match resp.hover_pos() {
                Some(hp) if km.zoom_to_cursor() => self.cam.ray(rect, self.settings.fov, hp).1,
                _ => self.cam.forward(),
            };
            self.cam.pos += dir * step;
        }
    }

    fn input_3d(&mut self, rect: Rect, resp: &egui::Response, scene: &[Arc<WorldMesh>], ctx: &egui::Context) {
        let fov = self.settings.fov;
        let g = self.snap_step();
        let mods = ctx.input(|i| i.modifiers);
        let add = mods.command || mods.shift;
        // Alt+scroll turns what's being placed (instead of moving the camera)
        if self.is_place_tool() && mods.alt && resp.hovered() {
            let wheel = ctx.input(|i| i.raw_scroll_delta.y);
            if wheel != 0.0 {
                self.turn_placement(if wheel > 0.0 { 15.0 } else { -15.0 });
                ctx.input_mut(|i| {
                    i.smooth_scroll_delta = egui::Vec2::ZERO;
                    i.raw_scroll_delta = egui::Vec2::ZERO;
                });
            }
        }
        self.camera_nav(rect, resp, ctx);
        // one pick under the mouse per frame, for the readout and the placing ghost
        let under = resp.hover_pos().and_then(|hp| {
            let (o, d) = self.cam.ray(rect, fov, hp);
            pick_ray(scene, o, d).map(|h| h.point).or_else(|| ray_plane(o, d, self.work_y))
        });
        if let Some(p) = under {
            self.cursor_text = format!("X {}  Y {}  Z {}", fmt_num(p.x), fmt_num(p.y), fmt_num(p.z));
        }
        if resp.hovered() {
            self.cursor_world = under;
        }

        self.hover_3d(rect, under, resp.hover_pos(), mods.command);
        // props, lights, spawns and prompts drop the moment you press: no
        // waiting for the release, and a slight wiggle doesn't eat the click
        if self.is_place_tool() && self.edit.is_none() && self.poly_extrude.is_none() && resp.hovered() && ctx.input(|i| i.pointer.primary_pressed()) && !mods.alt {
            if let Some(pt) = under {
                self.place(Vec3::new(snap(pt.x, g), pt.y, snap(pt.z, g)), true);
            }
        }
        if self.poly_extrude.is_some() {
            if resp.clicked() {
                self.extrude_click();
            }
            return;
        }
        if self.uv.open {
            if mods.alt && resp.drag_started_by(PointerButton::Primary) {
                let start = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()).unwrap_or(rect.center());
                let (o, d) = self.cam.ray(rect, fov, start);
                if self.uv_view_drag_start(scene, o, d, start.x, mods.shift) {
                    return;
                }
            }
            if self.uv.vdrag.is_some() {
                if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged_by(PointerButton::Primary)) {
                    let (o, d) = self.cam.ray(rect, fov, p);
                    self.uv_view_drag(o, d, p.x, mods.command);
                }
                if resp.drag_stopped() || !ctx.input(|i| i.pointer.primary_down()) {
                    self.uv.vdrag = None;
                }
                return;
            }
        }
        if self.edit.is_some() {
            self.edit_input_3d(rect, resp, scene, ctx);
            return;
        }
        if self.tool == Tool::Terrain {
            self.terrain_input_3d(rect, resp, scene, ctx);
            return;
        }

        if resp.double_clicked() && matches!(self.tool, Tool::Layout | Tool::Polygon) && self.layout_pts.len() >= 3 {
            self.close_layout();
            return;
        }

        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let (o, d) = self.cam.ray(rect, fov, p);
                match self.tool {
                    Tool::Select => {
                        let hit = pick_ray(scene, o, d).map(|h| h.id);
                        self.click_select(hit, add);
                    }
                    Tool::Wall => self.status = "Drag on the ground to draw a wall".into(),
                    Tool::Layout | Tool::Polygon => {
                        if let Some(q) = ray_plane(o, d, self.work_y) {
                            let w = self.straight_point(Vec3::new(q.x, self.work_y, q.z), mods.command);
                            let near_first = self.layout_pts.first().and_then(|f| self.cam.project(rect, fov, *f)).is_some_and(|s| (s - p).length() < 9.0);
                            self.layout_click(w, near_first);
                        }
                    }
                    Tool::Door | Tool::Window => match pick_ray(scene, o, d) {
                        Some(h) => self.cut_opening_at(h.id, h.point, (o, d), self.tool == Tool::Window, !mods.command),
                        None => self.status = "Click on a wall".into(),
                    },
                    Tool::Trim => match pick_ray(scene, o, d) {
                        Some(h) => self.place_trim(h.id, h.point, h.normal, !mods.command),
                        None => self.status = "Click on a wall".into(),
                    },
                    Tool::Decal => {
                        let hit = crate::view3d::pick_ray_where(scene, o, d, |w| w.decal);
                        match hit {
                            Some(h) => self.place_decal(h.point, h.normal),
                            None => {
                                if let Some(q) = ray_plane(o, d, self.work_y) {
                                    self.place_decal(q, Vec3::Y);
                                }
                            }
                        }
                    }
                    Tool::Knife => self.status = "Knife: drag a line across what you want to cut".into(),
                    Tool::Teleport => {
                        let pt = pick_ray(scene, o, d).map(|h| h.point).or_else(|| ray_plane(o, d, self.work_y));
                        if let Some(pt) = pt {
                            self.teleport_click(Vec3::new(snap(pt.x, g), pt.y, snap(pt.z, g)));
                        }
                    }
                    Tool::Stairs => {
                        if let Some(pt) = self.stair_point_3d(rect, scene, p) {
                            self.stair_click(pt);
                        }
                    }
                    Tool::Face => {
                        // models and decals become editable meshes on the first face click
                        let hit = pick_ray(scene, o, d).and_then(|h| self.face_at(scene, h.id, h.tri).or_else(|| self.face_on_converted(h.id, h.point)).map(|f| (h.id, f)));
                        self.click_face(hit, add);
                    }
                    Tool::Text => {
                        let f = self.cam.forward();
                        let face_cam = (-f.x).atan2(-f.z).to_degrees();
                        match pick_ray(scene, o, d) {
                            Some(h) if h.normal.y.abs() < 0.5 => {
                                // on a wall: lie flat against it, facing out
                                let yaw = h.normal.x.atan2(h.normal.z).to_degrees();
                                self.place_text(h.point, yaw, Some(h.normal));
                            }
                            Some(h) => self.place_text(h.point, face_cam, None),
                            None => {
                                if let Some(q) = ray_plane(o, d, self.work_y) {
                                    self.place_text(q, face_cam, None);
                                }
                            }
                        }
                    }
                    Tool::Plugin(i) => {
                        if let Some(h) = pick_ray(scene, o, d) {
                            if let Some(wm) = scene.iter().find(|w| w.id == h.id) {
                                let mut best: Option<(f32, Vec3, Vec3)> = None;
                                for e in &wm.mesh.edges {
                                    let (a, b) = (wm.pos[e[0] as usize], wm.pos[e[1] as usize]);
                                    let (dd, _) = dist_point_segment(h.point, a, b);
                                    if best.is_none_or(|bb| dd < bb.0) {
                                        best = Some((dd, a, b));
                                    }
                                }
                                if let Some((_, a, b)) = best {
                                    self.plugin_hit(i, scene, Hit { id: h.id, point: h.point, normal: h.normal, edge: (a, b) });
                                }
                            }
                        } else {
                            self.status = "Click on a part".into();
                        }
                    }
                    _ if self.is_place_tool() => {} // already placed on the press
                    _ => {
                        let pt = pick_ray(scene, o, d).map(|h| h.point).or_else(|| ray_plane(o, d, self.work_y));
                        if let Some(pt) = pt {
                            self.place(Vec3::new(snap(pt.x, g), pt.y, snap(pt.z, g)), true);
                        }
                    }
                }
            }
        }

        if resp.drag_started_by(PointerButton::Primary) {
            let start = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()).unwrap_or(rect.center());
            self.drag_cur = start;
            let (o, d) = self.cam.ray(rect, fov, start);
            match self.tool {
                Tool::Select => {
                    if let Some(h) = pick_ray(scene, o, d) {
                        if !self.selection.contains(&h.id) {
                            if !mods.command {
                                self.selection.clear();
                            }
                            self.selection.push(h.id);
                        }
                        let (bmin, bmax) = sel_bounds(scene, &self.selection).unwrap_or((Vec3::ZERO, Vec3::ZERO));
                        self.push_undo();
                        if mods.shift {
                            self.duplicate(Vec3::ZERO);
                        }
                        self.drag = Drag::Move3D { plane_y: h.point.y, start: h.point, bmin, bmax, origs: self.sel_positions() };
                    }
                }
                Tool::Knife => self.drag = Drag::Knife { slot: 0, start },
                Tool::Door | Tool::Window => self.drag = Drag::Opening { slot: 0 },
                Tool::Layout | Tool::Polygon if self.layout_pts.is_empty() => {
                    if let Some(p) = ray_plane(o, d, self.work_y) {
                        self.drag = Drag::Outline3D { start: Vec3::new(snap(p.x, g), self.work_y, snap(p.z, g)), square: mods.alt };
                    }
                }
                Tool::Wall => {
                    if let Some(p) = ray_plane(o, d, self.work_y) {
                        self.drag = Drag::Wall3D { start: Vec3::new(snap(p.x, g), self.work_y, snap(p.z, g)) };
                    }
                }
                _ => {}
            }
        }

        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                self.drag_cur = p;
            }
            if let Drag::Outline3D { square, .. } = &mut self.drag {
                *square = mods.alt;
            }
            let mut moved = None;
            if let Drag::Move3D { plane_y, start, bmin, bmax, origs } = &self.drag {
                let (o, d) = self.cam.ray(rect, fov, self.drag_cur);
                if let Some(p) = ray_plane(o, d, *plane_y) {
                    let dd = p - *start;
                    let wd = Vec3::new(snap(dd.x, g), 0.0, snap(dd.z, g));
                    moved = Some((wd, *bmin, *bmax, origs.clone()));
                }
            }
            if let Some((wd, bmin, bmax, origs)) = moved {
                let wd = self.hook_move(scene, bmin, bmax, wd);
                let wd = self.collide_translate(scene, &origs, wd);
                for (id, p) in origs {
                    if let Some(o) = self.map.get_mut(id) {
                        o.pos = p + wd;
                    }
                }
            }
        }

        if resp.drag_stopped_by(PointerButton::Primary) {
            let drag = std::mem::replace(&mut self.drag, Drag::None);
            if let Drag::Wall3D { start } = drag {
                let (o, d) = self.cam.ray(rect, fov, self.drag_cur);
                if let Some(p) = ray_plane(o, d, self.work_y) {
                    self.create_wall(start, self.straight_end(start, Vec3::new(p.x, self.work_y, p.z), mods.command));
                }
            } else if let Drag::Outline3D { start, square } = drag {
                let (o, d) = self.cam.ray(rect, fov, self.drag_cur);
                if let Some(p) = ray_plane(o, d, start.y) {
                    let pts = crate::previews::outline_rect(start, Vec3::new(snap(p.x, g), start.y, snap(p.z, g)), square);
                    if !pts.is_empty() {
                        self.layout_pts = pts;
                        self.close_layout();
                    }
                }
            } else if let Drag::Opening { slot: 0 } = drag {
                let (o, d) = self.cam.ray(rect, fov, self.drag_cur);
                if let Some(h) = pick_ray(scene, o, d) {
                    self.cut_opening_at(h.id, h.point, (o, d), self.tool == Tool::Window, !mods.command);
                }
            } else if let Drag::Knife { slot: 0, start } = drag {
                let end = self.drag_cur;
                self.knife_release_3d(rect, scene, start, end);
            }
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let t = format!(
            "Anvil{} - {}{}",
            if self.map.gun.is_some() {
                " Gun Maker"
            } else if self.map.item.as_ref().is_some_and(|i| i.is_wearable()) {
                " Wearable Maker"
            } else if self.map.item.is_some() {
                " Item Maker"
            } else {
                ""
            },
            self.map.name,
            if self.dirty { " *" } else { "" }
        );
        if t != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
            self.title = t;
        }
    }
}

impl AnvilApp {
    /// The text tool's font (Arial or the first installed font by default).
    fn text_font(&mut self) -> Option<(String, String)> {
        if self.settings.text_font_path.is_empty() || !Path::new(&self.settings.text_font_path).is_file() {
            let f = crate::text::default_font()?;
            self.settings.text_font_path = f.path;
            self.settings.text_font_name = f.name;
        }
        Some((self.settings.text_font_path.clone(), self.settings.text_font_name.clone()))
    }

    fn ensure_fonts(&mut self) {
        if self.fonts.is_none() && self.fonts_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(crate::text::system_fonts());
            });
            self.fonts_rx = Some(rx);
        }
    }

    /// Font picker with search. Returns the chosen font, if one was clicked.
    fn font_picker(&mut self, ui: &mut egui::Ui, current: &str) -> Option<crate::text::FontInfo> {
        self.ensure_fonts();
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.label("Font");
            ui.label(RichText::new(if current.is_empty() { "(default)" } else { current }).strong());
        });
        ui.add(egui::TextEdit::singleline(&mut self.font_search).hint_text("search fonts").desired_width(200.0));
        match &self.fonts {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Finding installed fonts…");
                });
            }
            Some(fonts) => {
                let q = self.font_search.to_ascii_lowercase();
                let list: Vec<&crate::text::FontInfo> = fonts.iter().filter(|f| q.is_empty() || f.name.to_ascii_lowercase().contains(&q)).collect();
                let row = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
                egui::ScrollArea::vertical().id_salt("font_list").max_height(140.0).auto_shrink([false, true]).show_rows(ui, row, list.len(), |ui, range| {
                    for f in &list[range] {
                        if ui.selectable_label(f.name == current, &f.name).on_hover_text(&f.path).clicked() {
                            picked = Some((*f).clone());
                        }
                    }
                });
                ui.label(RichText::new(format!("{} fonts", fonts.len())).small().weak());
            }
        }
        picked
    }

    pub(crate) fn text_tool_panel(&mut self, ui: &mut egui::Ui) {
        ui.group(|ui| {
            ui.label(RichText::new("Text").strong());
            ui.add(egui::TextEdit::multiline(&mut self.settings.text_content).desired_rows(2).desired_width(f32::INFINITY));
            let cur = self.settings.text_font_name.clone();
            if let Some(f) = self.font_picker(ui, &cur) {
                self.settings.text_font_path = f.path;
                self.settings.text_font_name = f.name;
            }
            ui.horizontal(|ui| {
                ui.label("Height");
                ui.add(egui::DragValue::new(&mut self.settings.text_height).speed(0.1).range(0.05..=1000.0));
                ui.label("Depth");
                ui.add(egui::DragValue::new(&mut self.settings.text_depth).speed(0.05).range(0.01..=1000.0));
            });
        });
    }

    /// Builds the text mesh and places it standing at `at` (or flat on a wall).
    pub(crate) fn place_text(&mut self, at: Vec3, yaw_deg: f32, wall_normal: Option<Vec3>) {
        let Some((path, name)) = self.text_font() else {
            self.status = "No fonts found on this PC".into();
            return;
        };
        let (text, h, d) = (self.settings.text_content.clone(), self.settings.text_height, self.settings.text_depth);
        match crate::text::text_mesh(&path, &text, h, d) {
            Ok((verts, faces)) => {
                let mut pos = at;
                if let Some(n) = wall_normal {
                    pos += n * (d * 0.5 + 0.01);
                    pos.y -= h * 0.35; // roughly center the letters on the click
                }
                let mut o = Object::new(Kind::Mesh { verts, faces }, pos, self.settings.default_color, self.settings.default_material);
                o.rot.y = yaw_deg;
                let short: String = text.chars().take(24).collect::<String>().replace('\n', " ");
                o.name = format!("Text: {short}");
                o.text = Some(crate::map::TextSpec { text, font: path, font_name: name, height: h, depth: d });
                self.add_and_select(o);
                self.status = "Placed 3D text. Edit or rebuild it in the Inspector.".into();
            }
            Err(e) => self.status = e,
        }
    }

    /// Inspector section for text objects: edit and rebuild.
    fn text_inspector(&mut self, ui: &mut egui::Ui, id: u64) {
        let Some(spec) = self.map.get(id).and_then(|o| o.text.clone()) else { return };
        let mut spec2 = spec.clone();
        let mut rebuild = false;
        ui.separator();
        ui.label(RichText::new("3D text").strong());
        ui.add(egui::TextEdit::multiline(&mut spec2.text).desired_rows(2).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            ui.label("Height");
            ui.add(egui::DragValue::new(&mut spec2.height).speed(0.1).range(0.05..=1000.0));
            ui.label("Depth");
            ui.add(egui::DragValue::new(&mut spec2.depth).speed(0.05).range(0.01..=1000.0));
        });
        let have_font = Path::new(&spec2.font).is_file();
        if !have_font {
            ui.label(RichText::new(format!("Font '{}' isn't installed here. The text still shows; pick a font to rebuild it.", spec2.font_name)).small().weak());
        }
        egui::CollapsingHeader::new(format!("Font: {}", spec2.font_name)).id_salt(("text_font", id)).show(ui, |ui| {
            if let Some(f) = self.font_picker(ui, &spec2.font_name) {
                spec2.font = f.path;
                spec2.font_name = f.name;
                rebuild = true;
            }
        });
        if ui.button("Rebuild text").clicked() {
            rebuild = true;
        }
        if rebuild || spec2 != spec {
            if rebuild || ui.ctx().input(|i| i.key_pressed(Key::Enter)) || spec2.height != spec.height || spec2.depth != spec.depth || spec2.font != spec.font {
                match crate::text::text_mesh(&spec2.font, &spec2.text, spec2.height, spec2.depth) {
                    Ok((verts, faces)) => {
                        self.push_undo();
                        if let Some(o) = self.map.get_mut(id) {
                            o.kind = Kind::Mesh { verts, faces };
                            o.face_tex.clear();
                            let short: String = spec2.text.chars().take(24).collect::<String>().replace('\n', " ");
                            o.name = format!("Text: {short}");
                            o.text = Some(spec2);
                        }
                    }
                    Err(e) => self.status = e,
                }
            } else if let Some(o) = self.map.get_mut(id) {
                // typing: keep the text, rebuild on Enter / button
                o.text = Some(spec2);
            }
        }
    }
}

impl AnvilApp {
    /// Switches the 3D view between perspective and the six flat views.
    pub(crate) fn set_view(&mut self, v: u8, rect: Rect) {
        const BACK: f32 = 5000.0;
        let fw = self.cam.forward();
        let target =
            if self.cam.is_ortho() { self.cam.pos + fw * BACK } else { ray_plane(self.cam.pos, fw, self.work_y).filter(|p| (*p - self.cam.pos).length() < 400.0).unwrap_or(self.cam.pos + fw * 40.0) };
        if v == 0 {
            match self.persp_cam.take() {
                Some(c) => self.cam = c,
                None => {
                    self.cam.ortho = 0.0;
                    self.cam.pitch = self.cam.pitch.clamp(-1.5, 1.5);
                    self.cam.pos = target - self.cam.forward() * 40.0;
                }
            }
            self.view_preset = 0;
            return;
        }
        let half = if self.cam.is_ortho() {
            self.cam.ortho
        } else {
            self.persp_cam = Some(self.cam);
            (target - self.cam.pos).length().max(5.0) * (self.settings.fov.to_radians() * 0.5).tan()
        };
        use std::f32::consts::{FRAC_PI_2, PI};
        let (yaw, pitch) = match v {
            1 => (0.0, -FRAC_PI_2),
            2 => (0.0, FRAC_PI_2),
            3 => (0.0, 0.0),
            4 => (PI, 0.0),
            5 => (FRAC_PI_2, 0.0),
            _ => (-FRAC_PI_2, 0.0),
        };
        self.cam.yaw = yaw;
        self.cam.pitch = pitch;
        self.cam.ortho = half.max(1.0);
        self.cam.pos = target - self.cam.forward() * BACK;
        self.view_preset = v;
        let _ = rect;
    }

    /// Move / rotate / scale handles and local / global axes (W E R X, or Ctrl+2-4 / Ctrl+L).
    fn gizmo_keys(&mut self, ctx: &egui::Context) {
        use crate::keymap::Action as A;
        if self.edit.is_none() && self.is_place_tool() {
            return; // R turns what's being placed
        }
        let km = &self.keymap;
        let hit = |a: A| ctx.input(|i| km.pressed(i, a));
        let mode = [(A::GizmoMove, 0u8), (A::GizmoRotate, 1), (A::GizmoScale, 2)].into_iter().find(|(a, _)| hit(*a)).map(|(_, m)| m);
        let space = hit(A::GizmoSpace);
        if let Some(m) = mode {
            self.gizmo_mode = m;
            if self.edit.is_none() {
                self.tool = Tool::Select;
            }
        }
        if space {
            self.gizmo_local = !self.gizmo_local;
        }
        if mode.is_some() || space {
            self.status = format!("Gizmo: {} ({} axes)", self.gizmo_mode_name(), if self.gizmo_local { "local" } else { "global" });
        }
    }

    /// Move / Rotate / Scale and Local / Global buttons.
    fn gizmo_toolbar(&mut self, ui: &mut egui::Ui) {
        if ui.selectable_label(self.settings.collisions, "⛶ Collisions").on_hover_text("On: moving and rotating stop flush against other parts instead of passing through them").clicked() {
            self.settings.collisions = !self.settings.collisions;
            let _ = self.settings.save();
        }
        use crate::keymap::Action as A;
        for (i, (label, a)) in [("✥ Move", A::GizmoMove), ("⟳ Rotate", A::GizmoRotate), ("⤢ Scale", A::GizmoScale)].iter().enumerate() {
            if ui.selectable_label(self.gizmo_mode == i as u8, *label).on_hover_text(self.keymap.text(*a)).clicked() {
                self.gizmo_mode = i as u8;
                if self.edit.is_none() {
                    self.tool = Tool::Select;
                }
            }
        }
        let space = if self.gizmo_local { "Local" } else { "Global" };
        if ui
            .selectable_label(self.gizmo_local, space)
            .on_hover_text(format!("{}: move / rotate / scale along the object's own axes (Local) or the world's (Global)", self.keymap.text(A::GizmoSpace)))
            .clicked()
        {
            self.gizmo_local = !self.gizmo_local;
        }
    }
}

/// Flat / Smooth / Auto (angle) for `Object::smooth_angle`; true when changed.
pub(crate) fn shading_edit(ui: &mut egui::Ui, angle: &mut f32) -> bool {
    let before = *angle;
    ui.horizontal(|ui| {
        if ui.selectable_label(*angle <= 0.0, "Flat").on_hover_text("Every face shaded on its own (crisp, low-poly look)").clicked() {
            *angle = 0.0;
        }
        if ui
            .selectable_label(*angle > 0.0 && *angle < 180.0, "Auto")
            .on_hover_text("Smooth where faces meet at less than the angle; sharper edges stay hard. At 60° an imported model keeps the shading it was made with")
            .clicked()
            && (*angle <= 0.0 || *angle >= 180.0)
        {
            *angle = crate::map::AUTO_SMOOTH;
        }
        if ui.selectable_label(*angle >= 180.0, "Smooth").on_hover_text("Everything shaded as one smooth surface").clicked() {
            *angle = 180.0;
        }
        if *angle > 0.0 && *angle < 180.0 {
            ui.add(egui::DragValue::new(angle).speed(1.0).range(1.0..=179.0).suffix("°"));
        }
    });
    *angle != before
}

/// The selection after clicking `id` in the object list:
/// plain click = just it; Shift = add or remove it (one by one);
/// Ctrl = add everything between the last clicked object and it.
pub(crate) fn outliner_pick(sel: &[u64], order: &[u64], anchor: Option<u64>, id: u64, shift: bool, ctrl: bool) -> Vec<u64> {
    let mut out = sel.to_vec();
    if ctrl {
        let a = anchor.and_then(|a| order.iter().position(|x| *x == a));
        let b = order.iter().position(|x| *x == id);
        match (a, b) {
            (Some(a), Some(b)) => {
                for x in &order[a.min(b)..=a.max(b)] {
                    if !out.contains(x) {
                        out.push(*x);
                    }
                }
            }
            _ => {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
    } else if shift {
        match out.iter().position(|x| *x == id) {
            Some(i) => {
                out.remove(i);
            }
            None => out.push(id),
        }
    } else {
        out = vec![id];
    }
    out
}

impl eframe::App for AnvilApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame(ctx);
    }
}

impl AnvilApp {
    /// One frame of the whole editor (what `eframe::App::update` runs).
    pub(crate) fn frame(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.any_down()) && ctx.memory(|m| m.focused().is_none()) {
            self.inspector_editing = false;
        }
        self.textures.set_max_dim(self.settings.preview_texture_size);
        crate::themes::apply(ctx, self.settings.theme, self.settings.accent, &mut self.theme_applied);
        self.thumbs.begin_frame();
        if let Some(rx) = &self.fonts_rx {
            if let Ok(f) = rx.try_recv() {
                self.fonts = Some(f);
                self.fonts_rx = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }
        }
        self.poll_cloud(ctx);
        self.poll_mounts(ctx);
        self.poll_bsp_import(ctx);
        self.poll_warmed(ctx);
        self.poll_team(ctx);
        self.poll_live();
        self.poll_blend(ctx);
        self.poll_lm_bake(ctx);
        self.poll_update(ctx);
        self.gun_maker_window(ctx);
        self.item_maker_window(ctx);
        if self.live.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        let now = ctx.input(|i| i.time);
        if self.last_autosave == 0.0 {
            self.last_autosave = now;
        }
        if self.dirty && self.settings.autosave_minutes > 0.0 && now - self.last_autosave > self.settings.autosave_minutes as f64 * 60.0 {
            self.autosave_now(now);
        }
        if self.dirty && self.settings.autosave_minutes > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs(30));
        }
        self.shortcuts(ctx);
        self.update_title(ctx);
        if self.play.is_none() {
            self.menu_bar(ctx);
            self.toolbar(ctx);
            self.update_banner(ctx);
            self.restore_banner(ctx);
            self.bsp_report_window(ctx);
            self.scene_import_window(ctx);
            self.model_import_window(ctx);
            self.status_bar(ctx);
            self.library_panel(ctx);
            self.right_panel(ctx);
        }
        self.viewports(ctx);
        if self.play.is_none() {
            self.settings_window(ctx);
            if self.settings.footlong_tools {
                self.game_files_window(ctx);
                self.footlong_prefabs_window(ctx);
            }
            self.help_window(ctx);
            self.textures_window(ctx);
            self.plugins_window(ctx);
            self.export_window(ctx);
            self.content_window(ctx);
            self.team_window(ctx);
            self.about_window(ctx);
            self.plugin_trust_window(ctx);
            self.plugin_panels(ctx);
            self.end_ghost_frame();
            self.uv_window(ctx);
            self.scatter_window(ctx);
        }
    }
}

/// Dashed red line + scissors-ish end marks while dragging the knife.
pub(crate) fn paint_knife_line(painter: &egui::Painter, a: Pos2, b: Pos2, split: bool) {
    let col = if split { Color32::from_rgb(255, 80, 80) } else { Color32::from_rgb(255, 200, 70) };
    let d = b - a;
    let len = d.length();
    if len < 1.0 {
        return;
    }
    let dir = d / len;
    let mut t = 0.0;
    while t < len {
        let e = (t + 8.0).min(len);
        painter.line_segment([a + dir * t, a + dir * e], Stroke::new(2.0f32, col));
        t += 13.0;
    }
    painter.circle_filled(a, 3.5, col);
    painter.circle_filled(b, 3.5, col);
}
