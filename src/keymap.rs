//! Keyboard shortcuts: one table of editor actions, two presets
//! (Roblox Studio-style, the default, and the classic Anvil keys) and
//! per-action overrides saved in Settings.
//!
//! The preset also picks a few mouse habits: Studio flies the 3D camera with
//! WASD/QE whenever the mouse is over the view (Shift = slower) and zooms
//! toward the cursor; Classic flies only while the right mouse is held
//! (Shift = faster) and dollies straight ahead.

use egui::{InputState, Key};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scheme {
    /// Roblox Studio-style keys and camera.
    #[default]
    Studio,
    /// The keys Anvil used before 1.3 (Hammer / Unity-style).
    Classic,
}

impl Scheme {
    pub const ALL: [Scheme; 2] = [Scheme::Studio, Scheme::Classic];

    pub fn label(self) -> &'static str {
        match self {
            Scheme::Studio => "Roblox Studio",
            Scheme::Classic => "Classic Anvil",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Scheme::Studio => {
                "WASD / Q E fly the 3D camera whenever the mouse is over it (Shift = slower), right drag looks, scroll zooms toward the cursor. \
                 Ctrl+1-4 select / move / scale / rotate, Ctrl+L local axes, Ctrl+U ungroup, Ctrl+Shift+G union. Object list: Ctrl+click adds one, Shift+click a range."
            }
            Scheme::Classic => {
                "Hold right mouse to look and fly with WASD / Q E (Shift = faster), scroll dollies straight ahead. W / E / R / X gizmo, \
                 Ctrl+Shift+G ungroup, Ctrl+U UV editor. Object list: Shift+click adds one, Ctrl+click a range."
            }
        }
    }
}

/// A key plus the modifiers that must be held (exactly) with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Chord {
    pub const fn new(key: Key) -> Self {
        Chord { key, ctrl: false, shift: false, alt: false }
    }

    /// "Ctrl+Shift+G", "F5", "[" … (`""` / `"none"` = no key).
    pub fn parse(s: &str) -> Option<Chord> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return None;
        }
        let (mut ctrl, mut shift, mut alt) = (false, false, false);
        let mut rest = s;
        loop {
            let lower = rest.to_ascii_lowercase();
            if lower.starts_with("ctrl+") {
                ctrl = true;
                rest = &rest[5..];
            } else if lower.starts_with("shift+") {
                shift = true;
                rest = &rest[6..];
            } else if lower.starts_with("alt+") {
                alt = true;
                rest = &rest[4..];
            } else {
                break;
            }
        }
        let rest = if rest.eq_ignore_ascii_case("del") { "Delete" } else { rest };
        let key = Key::from_name(rest).or_else(|| Key::ALL.iter().copied().find(|k| k.symbol_or_name() == rest || k.name().eq_ignore_ascii_case(rest)))?;
        Some(Chord { key, ctrl, shift, alt })
    }

    /// The text shown in menus and saved in Settings.
    pub fn text(self) -> String {
        let mut s = String::new();
        if self.ctrl {
            s += "Ctrl+";
        }
        if self.shift {
            s += "Shift+";
        }
        if self.alt {
            s += "Alt+";
        }
        s += match self.key {
            Key::Delete => "Del",
            Key::Escape => "Esc",
            Key::Space => "Space",
            k => k.symbol_or_name(),
        };
        s
    }

    /// Pressed this frame with exactly these modifiers.
    pub fn pressed(self, i: &InputState) -> bool {
        let m = i.modifiers;
        m.command == self.ctrl && m.shift == self.shift && m.alt == self.alt && i.key_pressed(self.key)
    }
}

/// Where an action's key works: everywhere, only outside / inside mesh edit
/// mode, the transform handles (not while placing), only while placing
/// (Prop, Light, Spawn, Prompt tools), or as a held camera key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    Objects,
    MeshEdit,
    Gizmo,
    Placing,
    Camera,
}

impl Scope {
    fn overlaps(self, other: Scope) -> bool {
        use Scope::*;
        let apart = |a: Scope, b: Scope| (self == a && other == b) || (self == b && other == a);
        !(apart(Objects, MeshEdit) || apart(Placing, MeshEdit) || apart(Placing, Gizmo))
    }
}

macro_rules! actions {
    ($($name:ident, $id:literal, $group:literal, $label:literal, $scope:ident, $studio:literal, $classic:literal;)*) => {
        /// Everything a key can be bound to.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Action {
            $($name,)*
        }

        impl Action {
            pub const ALL: &'static [Action] = &[$(Action::$name,)*];

            /// Stable name used in the settings file.
            pub fn id(self) -> &'static str {
                match self {
                    $(Action::$name => $id,)*
                }
            }

            pub fn group(self) -> &'static str {
                match self {
                    $(Action::$name => $group,)*
                }
            }

            pub fn label(self) -> &'static str {
                match self {
                    $(Action::$name => $label,)*
                }
            }

            pub fn scope(self) -> Scope {
                match self {
                    $(Action::$name => Scope::$scope,)*
                }
            }

            /// The preset's key for this action ("" = none).
            pub fn default_key(self, scheme: Scheme) -> &'static str {
                match (self, scheme) {
                    $(
                        (Action::$name, Scheme::Studio) => $studio,
                        (Action::$name, Scheme::Classic) => $classic,
                    )*
                }
            }
        }
    };
}

actions! {
    // name, id, group, label, scope, Studio key, Classic key
    NewMap, "new_map", "File", "New map", Global, "Ctrl+N", "Ctrl+N";
    OpenMap, "open_map", "File", "Open map", Global, "Ctrl+O", "Ctrl+O";
    Save, "save", "File", "Save", Global, "Ctrl+S", "Ctrl+S";
    SaveAs, "save_as", "File", "Save as", Global, "Ctrl+Shift+S", "Ctrl+Shift+S";
    Playtest, "playtest", "File", "Playtest", Global, "F5", "F5";
    PlaytestAnvil, "playtest_anvil", "File", "Anvil's own playtest", Global, "Shift+F5", "Shift+F5";

    Undo, "undo", "Edit", "Undo", Global, "Ctrl+Z", "Ctrl+Z";
    Redo, "redo", "Edit", "Redo", Global, "Ctrl+Y", "Ctrl+Y";
    RedoAlt, "redo_alt", "Edit", "Redo (second key)", Global, "Ctrl+Shift+Z", "Ctrl+Shift+Z";
    SelectAll, "select_all", "Edit", "Select all", Global, "Ctrl+A", "Ctrl+A";
    Deselect, "deselect", "Edit", "Select none / cancel", Objects, "Escape", "Escape";
    Delete, "delete", "Edit", "Delete", Global, "Delete", "Delete";
    Duplicate, "duplicate", "Edit", "Duplicate in place", Objects, "Ctrl+D", "Ctrl+D";
    Group, "group", "Edit", "Group into folder", Global, "Ctrl+G", "Ctrl+G";
    Ungroup, "ungroup", "Edit", "Ungroup", Global, "Ctrl+U", "Ctrl+Shift+G";
    Union, "union", "Edit", "Union (merge into the first selected)", Objects, "Ctrl+Shift+G", "";
    Subtract, "subtract", "Edit", "Subtract / negate (cut out of the first selected)", Objects, "Ctrl+Shift+N", "Ctrl+Shift+N";
    Intersect, "intersect", "Edit", "Intersect (keep only the overlap)", Objects, "Ctrl+Shift+I", "Ctrl+Shift+I";
    Hollow, "hollow", "Edit", "Make box hollow", Objects, "Ctrl+H", "Ctrl+H";
    Rotate90, "rotate90", "Edit", "Turn selection 90° (around Y)", Objects, "Ctrl+R", "Ctrl+R";
    Tilt90, "tilt90", "Edit", "Tilt selection 90° (around X)", Objects, "Ctrl+T", "Ctrl+T";
    Anchor, "anchor", "Edit", "Anchor / unanchor selection", Objects, "Alt+A", "Alt+A";
    UvEditor, "uv_editor", "Edit", "UV editor", Global, "Alt+U", "Ctrl+U";

    ToolSelect, "tool_select", "Tools", "Select tool", Objects, "Ctrl+1", "1";
    GizmoMove, "gizmo_move", "Tools", "Move handles", Gizmo, "Ctrl+2", "W";
    GizmoScale, "gizmo_scale", "Tools", "Scale handles", Gizmo, "Ctrl+3", "R";
    GizmoRotate, "gizmo_rotate", "Tools", "Rotate handles", Gizmo, "Ctrl+4", "E";
    GizmoSpace, "gizmo_space", "Tools", "Local / global axes", Gizmo, "Ctrl+L", "X";
    ToolSelect2, "tool_select_2", "Tools", "Select tool (second key)", Objects, "1", "";
    ToolBlock, "tool_block", "Tools", "Block tool", Objects, "2", "2";
    ToolWall, "tool_wall", "Tools", "Wall tool", Objects, "3", "3";
    ToolBuilding, "tool_building", "Tools", "Building tool", Objects, "4", "4";
    ToolPolygon, "tool_polygon", "Tools", "Polygon tool", Objects, "5", "5";
    ToolDoor, "tool_door", "Tools", "Door tool", Objects, "6", "6";
    ToolWindow, "tool_window", "Tools", "Window tool", Objects, "7", "7";
    ToolProp, "tool_prop", "Tools", "Prop tool", Objects, "8", "8";
    ToolDecal, "tool_decal", "Tools", "Decal tool", Objects, "9", "9";
    ToolLight, "tool_light", "Tools", "Light tool", Objects, "0", "0";
    TurnPlacement, "turn_placement", "Tools", "Turn what you're placing 15°", Placing, "R", "R";
    TurnPlacementBack, "turn_placement_back", "Tools", "Turn what you're placing -15°", Placing, "Shift+R", "Shift+R";
    TurnPlacement90, "turn_placement_90", "Tools", "Turn what you're placing 90°", Placing, "Alt+R", "Alt+R";
    FinishOutline, "finish_outline", "Tools", "Building / polygon: close the outline", Objects, "Enter", "Enter";
    UndoPoint, "undo_point", "Tools", "Building / polygon: remove the last point", Objects, "Backspace", "Backspace";

    EditMode, "edit_mode", "Mesh edit", "Enter / leave mesh edit mode", Global, "Tab", "Tab";
    EditExit, "edit_exit", "Mesh edit", "Leave mesh edit mode", MeshEdit, "Escape", "Escape";
    EditVertices, "edit_vertices", "Mesh edit", "Vertex select", MeshEdit, "1", "1";
    EditEdges, "edit_edges", "Mesh edit", "Edge select", MeshEdit, "2", "2";
    EditFaces, "edit_faces", "Mesh edit", "Face select", MeshEdit, "3", "3";
    Extrude, "extrude", "Mesh edit", "Extrude", MeshEdit, "Ctrl+E", "Ctrl+E";
    Merge, "merge", "Mesh edit", "Merge vertices", MeshEdit, "M", "M";
    Flip, "flip", "Mesh edit", "Flip faces", MeshEdit, "N", "N";

    Focus, "focus", "View", "Focus selection", Global, "F", "F";
    Hide, "hide", "View", "Hide selected", Objects, "H", "H";
    HideOthers, "hide_others", "View", "Hide everything else", Objects, "Shift+H", "Shift+H";
    UnhideAll, "unhide_all", "View", "Unhide all", Objects, "U", "U";
    GridSmaller, "grid_smaller", "View", "Halve the grid", Objects, "[", "[";
    GridBigger, "grid_bigger", "View", "Double the grid", Objects, "]", "]";
    MaximizeView, "maximize_view", "View", "Maximize the view under the mouse", Global, "Ctrl+Space", "Ctrl+Space";
    Help, "help", "View", "Controls sheet", Global, "F1", "F1";

    FlyForward, "fly_forward", "Camera", "Fly forward", Camera, "W", "W";
    FlyBack, "fly_back", "Camera", "Fly back", Camera, "S", "S";
    FlyLeft, "fly_left", "Camera", "Fly left", Camera, "A", "A";
    FlyRight, "fly_right", "Camera", "Fly right", Camera, "D", "D";
    FlyUp, "fly_up", "Camera", "Fly up", Camera, "E", "E";
    FlyDown, "fly_down", "Camera", "Fly down", Camera, "Q", "Q";
    OrbitLeft, "orbit_left", "Camera", "Orbit left around the focus", Camera, ",", ",";
    OrbitRight, "orbit_right", "Camera", "Orbit right around the focus", Camera, ".", ".";
}

/// Shortcuts egui handles itself, shown in the controls sheet only.
pub const FIXED: &[(&str, &str)] = &[
    ("Ctrl+C / Ctrl+X / Ctrl+V", "Copy / cut / paste objects (pastes where the mouse is; works between Anvil windows)"),
    ("Ctrl+Shift+C", "Boolean: carve every Box brush the selected boxes overlap"),
    ("Arrow keys", "Nudge the selection one grid step in the hovered view"),
    ("Alt+click (mesh edit)", "Select an edge loop"),
    ("Alt+drag (3D)", "Slide a face's texture (UV)"),
    ("Alt+scroll", "Turn what you're placing"),
];

/// The active key table.
#[derive(Clone, Debug, PartialEq)]
pub struct Keymap {
    pub scheme: Scheme,
    binds: Vec<Option<Chord>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap::new(Scheme::Studio, &BTreeMap::new())
    }
}

impl Keymap {
    /// The preset's keys, with `overrides` (action id → key text, "" = none) on top.
    pub fn new(scheme: Scheme, overrides: &BTreeMap<String, String>) -> Self {
        let binds = Action::ALL
            .iter()
            .map(|a| match overrides.get(a.id()) {
                Some(s) => Chord::parse(s),
                None => Chord::parse(a.default_key(scheme)),
            })
            .collect();
        Keymap { scheme, binds }
    }

    pub fn get(&self, a: Action) -> Option<Chord> {
        let i = Action::ALL.iter().position(|x| *x == a)?;
        self.binds[i]
    }

    /// The key as menu text ("" when unbound).
    pub fn text(&self, a: Action) -> String {
        self.get(a).map(Chord::text).unwrap_or_default()
    }

    pub fn pressed(&self, i: &InputState, a: Action) -> bool {
        self.get(a).is_some_and(|c| c.pressed(i))
    }

    /// A camera key held down (Shift allowed: it changes the speed).
    pub fn held(&self, i: &InputState, a: Action) -> bool {
        self.get(a).is_some_and(|c| c.ctrl == i.modifiers.command && c.alt == i.modifiers.alt && i.key_down(c.key))
    }

    /// Studio flies with WASD whenever the mouse is over the 3D view.
    pub fn fly_without_mouse(&self) -> bool {
        self.scheme == Scheme::Studio
    }

    /// Camera speed multiplier while Shift is held.
    pub fn shift_speed(&self) -> f32 {
        match self.scheme {
            Scheme::Studio => 0.25,
            Scheme::Classic => 3.0,
        }
    }

    /// Scroll moves toward the point under the mouse (Studio) or straight ahead.
    pub fn zoom_to_cursor(&self) -> bool {
        self.scheme == Scheme::Studio
    }

    /// Object list: Ctrl+click toggles one and Shift+click selects a range
    /// (Studio / Windows), or the other way round (Classic).
    pub fn list_ctrl_toggles(&self) -> bool {
        self.scheme == Scheme::Studio
    }

    /// Pairs of actions that share a key where both can fire.
    pub fn conflicts(&self) -> Vec<(Action, Action)> {
        let mut out = Vec::new();
        for (i, a) in Action::ALL.iter().enumerate() {
            for (j, b) in Action::ALL.iter().enumerate().skip(i + 1) {
                let (Some(ca), Some(cb)) = (self.binds[i], self.binds[j]) else { continue };
                if !a.scope().overlaps(b.scope()) {
                    continue;
                }
                let camera = a.scope() == Scope::Camera || b.scope() == Scope::Camera;
                if camera && !self.fly_without_mouse() && a.scope() != b.scope() {
                    continue; // Classic: camera keys only work while the right mouse is held
                }
                let same = if camera { ca.key == cb.key && ca.ctrl == cb.ctrl && ca.alt == cb.alt } else { ca == cb };
                if same {
                    out.push((*a, *b));
                }
            }
        }
        out
    }
}
