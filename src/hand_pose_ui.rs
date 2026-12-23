//! Editing a grip's fingers on the gun or item itself: the pose panel (your own
//! pose, wrap, copy, saved poses) and the dots on the hand in the 3D view.

use crate::app::{paint_cmds, AnvilApp};
use crate::gizmo::{self, GDrag};
use crate::gun_maker::HandPose;
use crate::gun_ref::{self, PoseData};
use crate::hand_poses::{self, finger_of, CustomPose, Frame, Hand, Touch, Wrapped, FINGERS, ROOTS};
use crate::map::Map;
use crate::plugins::ViewInfo;
use eframe::egui::{self, pos2, Color32, PointerButton, Pos2, Rect, RichText, Stroke};
use glam::{Quat, Vec3};
use std::sync::Arc;

const DOT_PX: f32 = 13.0;
const COLORS: [Color32; 5] = [Color32::from_rgb(255, 120, 90), Color32::from_rgb(255, 205, 70), Color32::from_rgb(120, 225, 110), Color32::from_rgb(90, 190, 255), Color32::from_rgb(205, 140, 255)];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Fingers,
    Move,
    Turn,
}

enum Dragging {
    /// A finger's dot: which bone, the hand as it was, and how far from the dot's middle it was taken.
    Joint(usize, Hand, egui::Vec2),
    Body(GDrag, Hand),
}

/// The pose being edited in the 3D view.
#[derive(Default)]
pub(crate) struct PoseEdit {
    /// The grip point being edited.
    pub on: Option<u64>,
    pub mode: Mode,
    /// The grip the panel showed last.
    seen: Option<u64>,
    finger: Option<usize>,
    hot: Option<usize>,
    drag: Option<Dragging>,
    /// "Copy": a pose as the library keeps it.
    clip: Option<CustomPose>,
    pub wrap: bool,
    renaming: Option<(String, String)>,
    deleting: Option<String>,
    pub message: String,
    /// The 3D view as last drawn (for tests).
    #[cfg(test)]
    rect: Option<Rect>,
}

/// A selected grip: where its hand is.
pub(crate) struct Grip {
    pub id: u64,
    /// The pose it holds now.
    pub data: Option<Arc<PoseData>>,
    /// Where the hand shows, and where the grab is without a "Grip angle" turn.
    shown: Frame,
    plain: Frame,
    pub left: bool,
    /// How the grab is turned, unless the hand turns with the arrow.
    grab: Option<Quat>,
    /// The index finger belongs to the trigger.
    trigger: bool,
}

/// The grip point `id` of a gun or item map, holding `hp`.
pub(crate) fn grip(map: &Map, id: u64, hp: &HandPose) -> Option<Grip> {
    let o = map.get(id)?;
    let (at, turn) = (o.pos, o.rotation());
    if let Some(spec) = &map.gun {
        let p = spec.point_of(id).filter(|p| p.is_grip())?;
        let left = gun_ref::shows_left(p, hp);
        let (a, r) = gun_ref::game_grip_xf(spec, p, hp, at, turn);
        let (a0, r0) = gun_ref::game_grip_xf(spec, p, &HandPose { rake: None, ..hp.clone() }, at, turn);
        return Some(Grip {
            id,
            data: gun_ref::grip_pose(spec, p, hp),
            shown: Frame { at: a, rot: r, mirror: left },
            plain: Frame { at: a0, rot: r0, mirror: left },
            left,
            grab: (!hp.rotate).then_some(r0),
            trigger: p == crate::gun_maker::Point::GripMain && hp.trigger_finger,
        });
    }
    let spec = map.item.as_ref()?;
    let p = spec.point_of(id).filter(|p| p.is_grip())?;
    let left = crate::maker_ref::item_shows_left(p, hp);
    let f = Frame { at, rot: turn, mirror: left };
    Some(Grip { id, data: crate::maker_ref::item_pose(spec, p, hp), shown: f, plain: f, left, grab: None, trigger: false })
}

/// The grip gets this pose; what it had on top (curls, grip angle) is in the bones now.
fn set(hp: &mut HandPose, c: CustomPose) {
    hp.custom = Some(c);
    hp.curl = [0.0; 5];
    hp.rake = None;
}

/// A pose of the grip's own, exactly as its hand shows now.
fn make_own(hp: &mut HandPose, g: &Grip) -> bool {
    let Some(d) = &g.data else { return false };
    let mut c = CustomPose::from_shown(d, hp.curl, g.left);
    c.right = g.plain.rebased(&c.right, &g.shown);
    c.name = hand_poses::free_name(&format!("{} mine", if d.name.is_empty() { "Hand" } else { &d.name }));
    set(hp, c);
    true
}

fn my_poses_menu(ui: &mut egui::Ui, hp: &mut HandPose, ed: &mut PoseEdit, g: &Grip) {
    let lib = hand_poses::library();
    ui.menu_button(format!("My poses ({})", lib.len()), |ui| {
        ui.set_min_width(260.0);
        if lib.is_empty() {
            ui.label("Nothing saved yet. Edit a hand, name it and press Save: then it's here for every gun and item.");
        }
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            for p in lib.iter() {
                ui.horizontal(|ui| {
                    if ed.deleting.as_deref() == Some(&p.name) {
                        ui.label(format!("Delete \"{}\" for good?", p.name));
                        if ui.small_button("Delete").clicked() {
                            ed.message = hand_poses::delete(&p.name).err().unwrap_or_else(|| format!("Deleted \"{}\". Grips that use it keep their copy.", p.name));
                            ed.deleting = None;
                        }
                        if ui.small_button("Keep").clicked() {
                            ed.deleting = None;
                        }
                        return;
                    }
                    if ed.renaming.as_ref().is_some_and(|r| r.0 == p.name) {
                        let (old, mut new) = ed.renaming.clone().unwrap_or_default();
                        ui.add(egui::TextEdit::singleline(&mut new).desired_width(150.0));
                        let ok = ui.small_button("OK").clicked();
                        ed.renaming = Some((old.clone(), new.clone()));
                        if ok {
                            ed.message = hand_poses::rename(&old, &new).err().unwrap_or_default();
                            ed.renaming = None;
                        }
                        return;
                    }
                    if ui.button(&p.name).on_hover_text("Use it on this grip").clicked() {
                        set(hp, CustomPose { name: p.name.clone(), ..p.placed(g.grab) });
                        ui.close_menu();
                    }
                    if ui.small_button("Rename").clicked() {
                        ed.renaming = Some((p.name.clone(), p.name.clone()));
                    }
                    if ui.small_button("Delete").clicked() {
                        ed.deleting = Some(p.name.clone());
                    }
                });
            }
        });
    });
}

/// The grip's own pose: make one from the game's, edit it on the gun, wrap, copy, save.
pub(crate) fn panel(ui: &mut egui::Ui, hp: &mut HandPose, ed: &mut PoseEdit, g: &Grip) {
    if ed.seen != Some(g.id) {
        // another grip: its usual hand, and no news about the last one
        (ed.seen, ed.message) = (Some(g.id), String::new());
        gun_ref::show_side(None);
    }
    let editing = ed.on == Some(g.id);
    ui.horizontal_wrapped(|ui| {
        let txt = if editing { "Done editing" } else { "Edit fingers on the hand" };
        let b = egui::Button::new(RichText::new(txt).strong()).selected(editing);
        if ui
            .add_enabled(g.data.is_some(), b)
            .on_hover_text("Shows dots on the hand in the 3D view: drag a fingertip or a joint to bend and spread that finger. The game's pose isn't changed: this grip gets its own copy.")
            .on_disabled_hover_text("Read your game files first (Game reference), so there's a hand to start from")
            .clicked()
        {
            if editing {
                ed.on = None;
            } else if hp.custom.is_some() || make_own(hp, g) {
                (ed.on, ed.mode, ed.finger) = (Some(g.id), Mode::Fingers, None);
                let mut p = gun_ref::prefs();
                p.show_hands = true;
                gun_ref::set_prefs(p);
            }
        }
        if ui.add_enabled(g.data.is_some(), egui::Button::new("Wrap fingers")).on_hover_text("Closes every finger until it touches your model. Put the palm where it should be first.").clicked() {
            ed.wrap = true;
        }
        my_poses_menu(ui, hp, ed, g);
        if let Some(c) = ed.clip.clone() {
            if ui.button("Paste pose").on_hover_text(format!("Puts the copied pose (\"{}\") on this grip", c.name)).clicked() {
                set(hp, CustomPose { name: c.name.clone(), ..c.placed(g.grab) });
            }
        }
        if ui.add_enabled(g.data.is_some(), egui::Button::new("Copy pose")).on_hover_text("Then select another grip and press Paste pose").clicked() {
            let mut tmp = hp.clone();
            if tmp.custom.is_some() || make_own(&mut tmp, g) {
                ed.clip = tmp.custom.map(|c| CustomPose { name: c.name.clone(), ..c.lifted(g.grab) });
                ed.message = "Copied. Select another grip and press Paste pose.".into();
            }
        }
    });
    if hp.custom.is_some() {
        ui.horizontal(|ui| {
            ui.label("Your pose");
            let Some(c) = hp.custom.as_mut() else { return };
            ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(150.0).hint_text("name"));
            let there = hand_poses::library().iter().any(|p| p.name.eq_ignore_ascii_case(c.name.trim()));
            if ui
                .add_enabled(!c.name.trim().is_empty(), egui::Button::new(if there { "Save over" } else { "Save" }))
                .on_hover_text("Keeps it under My poses, to use on any gun or item. This gun keeps its own copy.")
                .clicked()
            {
                c.name = c.name.trim().to_string();
                let keep = CustomPose { name: c.name.clone(), ..c.lifted(g.grab) };
                ed.message = hand_poses::save(&keep).err().unwrap_or_else(|| format!("Saved \"{}\" under My poses", c.name));
            }
            if ui.button("Back to the game's").on_hover_text("Drops this grip's own pose (Ctrl+Z brings it back)").clicked() {
                hp.custom = None;
                ed.on = None;
            }
        });
    }
    if let Some(c) = hp.custom.as_mut() {
        ui.horizontal(|ui| {
            if hp.hand == "both" {
                ui.label("Show");
                for (l, n) in [(false, "Right hand"), (true, "Left hand")] {
                    if ui.selectable_label(g.left == l, n).clicked() {
                        gun_ref::show_side(Some(l));
                    }
                }
                let mut same = c.left.is_none();
                if ui.checkbox(&mut same, "Both the same").on_hover_text("On: the other hand is the mirror image. Off: pose each hand on its own.").changed() {
                    if same {
                        // the hand on screen is the one to keep
                        if let (true, Some(l)) = (g.left, &c.left) {
                            c.right = l.mirrored();
                        }
                        c.left = None;
                    } else {
                        c.left = Some(c.right.mirrored());
                    }
                }
            }
        });
        if c.left.is_some() && hp.hand == "both" {
            ui.horizontal(|ui| {
                if ui.small_button(if g.left { "Copy the right hand to this one" } else { "Copy the left hand to this one" }).on_hover_text("As its mirror image").clicked() {
                    if g.left {
                        c.left = Some(c.right.mirrored());
                    } else if let Some(l) = &c.left {
                        c.right = l.mirrored();
                    }
                }
            });
        }
        if editing {
            ui.horizontal(|ui| {
                for (m, n, tip) in [
                    (Mode::Fingers, "Fingers", "Drag the dots: a fingertip bends the whole finger, a joint bends up to there"),
                    (Mode::Move, "Move hand", "Drag the arrows to slide the hand on the gun"),
                    (Mode::Turn, "Turn hand", "Drag the rings to turn the hand (Shift: steps of 15°)"),
                ] {
                    ui.selectable_value(&mut ed.mode, m, n).on_hover_text(tip);
                }
            });
            if ed.mode == Mode::Fingers {
                ui.horizontal(|ui| {
                    for (f, n) in FINGERS.iter().enumerate() {
                        if ui.selectable_label(ed.finger == Some(f), RichText::new(*n).color(COLORS[f])).clicked() {
                            ed.finger = Some(f);
                        }
                    }
                });
                if let Some(f) = ed.finger {
                    let h = c.side_mut(g.left);
                    ui.horizontal(|ui| {
                        for (j, n) in ["Knuckle", "Middle", "Tip"].iter().enumerate() {
                            let mut b = h.bend(f, j);
                            ui.label(*n);
                            if ui.add(egui::DragValue::new(&mut b).speed(0.5).max_decimals(0).suffix("°")).on_hover_text("How far it's bent").changed() {
                                h.set_bend(f, j, b);
                            }
                        }
                        let mut s = h.spread(f);
                        ui.label("Spread");
                        if ui.add(egui::DragValue::new(&mut s).speed(0.3).max_decimals(0).suffix("°")).changed() {
                            h.set_spread(f, s);
                        }
                    });
                } else {
                    ui.label(RichText::new("Drag a dot on the hand in the 3D view. Right-drag still looks around.").weak().small());
                }
            }
        }
    }
    if !ed.message.is_empty() {
        ui.label(RichText::new(&ed.message).color(Color32::from_rgb(150, 210, 160)).small());
    }
}

/// The bones that get a dot: every finger's two middle joints and its tip.
fn dots() -> impl Iterator<Item = usize> {
    ROOTS.into_iter().flat_map(|r| r + 1..r + 4)
}

impl AnvilApp {
    /// The grip being edited and its pose; ends the edit when it's gone or no longer selected.
    fn editing_grip(&mut self) -> Option<(Grip, CustomPose)> {
        let id = self.pose_edit.on?;
        let found = (self.selection.first() == Some(&id)).then(|| self.pose_of(id)).flatten().and_then(|hp| Some((grip(&self.map, id, &hp)?, hp.custom.filter(|c| c.valid())?)));
        if found.is_none() {
            self.pose_edit.on = None;
            self.pose_edit.drag = None;
        }
        found
    }

    fn pose_of(&self, id: u64) -> Option<HandPose> {
        if let Some(g) = &self.map.gun {
            return g.points.iter().find(|t| t.object == id && t.point.is_grip()).map(|t| t.pose.clone().unwrap_or_default());
        }
        self.map.item.as_ref()?.points.iter().find(|t| t.object == id && t.point.is_grip()).map(|t| t.pose.clone().unwrap_or_default())
    }

    fn set_pose(&mut self, id: u64, hp: HandPose) {
        if let Some(t) = self.map.gun.as_mut().and_then(|g| g.points.iter_mut().find(|t| t.object == id)) {
            t.pose = Some(hp.clone());
        }
        if let Some(t) = self.map.item.as_mut().and_then(|g| g.points.iter_mut().find(|t| t.object == id)) {
            t.pose = Some(hp);
        }
        self.dirty = true;
    }

    fn set_hand(&mut self, g: &Grip, mut c: CustomPose, h: Hand) {
        *c.side_mut(g.left) = h;
        if let Some(mut hp) = self.pose_of(g.id) {
            hp.custom = Some(c);
            self.set_pose(g.id, hp);
        }
    }

    /// Mouse on the hand while a pose is edited. True = the view does nothing else with it (the camera still moves).
    pub(crate) fn pose_input(&mut self, rect: Rect, resp: &egui::Response, ctx: &egui::Context) -> bool {
        let Some((g, c)) = self.editing_grip() else { return false };
        let (hand, mirror) = c.side(g.left);
        let (hand, fr) = (hand.clone(), Frame { mirror, ..g.plain });
        let view = ViewInfo::Persp { cam: self.cam, rect, fov: self.settings.fov };
        let near = |m: Pos2| {
            let w = hand.world();
            dots().filter_map(|i| Some((i, (view.project(fr.to_map(w[i].0))? - m)))).filter(|(_, d)| d.length() < DOT_PX).min_by(|a, b| a.1.length().total_cmp(&b.1.length()))
        };
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let gmode = if self.pose_edit.mode == Mode::Turn { gizmo::ROTATE } else { gizmo::MOVE };
        if self.pose_edit.drag.is_none() {
            self.pose_edit.hot = resp.hover_pos().filter(|_| self.pose_edit.mode == Mode::Fingers).and_then(near).map(|x| x.0);
        }
        if resp.clicked_by(PointerButton::Primary) {
            self.pose_edit.finger = self.pose_edit.hot.and_then(finger_of);
        }
        if resp.drag_started_by(PointerButton::Primary) {
            let m = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()).unwrap_or(rect.center());
            self.pose_edit.drag = match self.pose_edit.mode {
                Mode::Fingers => near(m).map(|(i, off)| Dragging::Joint(i, hand.clone(), off)),
                _ => {
                    let p = fr.palm(&hand);
                    gizmo::hit(&view, gmode, p, axes, m).map(|a| Dragging::Body(GDrag::begin(&view, gmode, a, p, axes, m), hand.clone()))
                }
            };
            if let Some(Dragging::Joint(i, ..)) = &self.pose_edit.drag {
                self.pose_edit.finger = finger_of(*i);
            }
            if self.pose_edit.drag.is_some() {
                self.push_undo();
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let (Some(m), Some(d)) = (resp.interact_pointer_pos(), &self.pose_edit.drag) {
                let new = match d {
                    Dragging::Joint(i, start, off) => {
                        let (o, d) = view.ray(m + *off);
                        start.drag(*i, fr.from_map(o), fr.dir_from_map(d))
                    }
                    Dragging::Body(gd, start) => match gd.xf(&view, m, 0.0, ctx.input(|i| i.modifiers.shift)) {
                        gizmo::Xf::Move(by) => fr.moved(start, Quat::IDENTITY, Vec3::ZERO, by),
                        gizmo::Xf::Rotate { q, pivot, .. } => fr.moved(start, q, pivot, Vec3::ZERO),
                        gizmo::Xf::Scale { .. } => start.clone(),
                    },
                };
                self.set_hand(&g, c, new);
                ctx.request_repaint();
            }
        }
        if resp.drag_stopped_by(PointerButton::Primary) {
            self.pose_edit.drag = None;
        }
        true
    }

    /// The dots on the hand (or the arrows / rings that move all of it).
    pub(crate) fn paint_pose_edit(&mut self, painter: &egui::Painter, rect: Rect) {
        #[cfg(test)]
        {
            self.pose_edit.rect = Some(rect);
        }
        let Some((g, c)) = self.editing_grip() else { return };
        let (hand, mirror) = c.side(g.left);
        let fr = Frame { mirror, ..g.plain };
        let view = ViewInfo::Persp { cam: self.cam, rect, fov: self.settings.fov };
        if self.pose_edit.mode != Mode::Fingers {
            let gmode = if self.pose_edit.mode == Mode::Turn { gizmo::ROTATE } else { gizmo::MOVE };
            let hot = match &self.pose_edit.drag {
                Some(Dragging::Body(d, _)) => Some(d.axis),
                _ => painter.ctx().pointer_hover_pos().and_then(|m| gizmo::hit(&view, gmode, fr.palm(hand), [Vec3::X, Vec3::Y, Vec3::Z], m)),
            };
            paint_cmds(painter, view, &gizmo::draw(&view, gmode, fr.palm(hand), [Vec3::X, Vec3::Y, Vec3::Z], hot));
        } else {
            let w = hand.world();
            let at = |i: usize| view.project(fr.to_map(w[i].0));
            let hot = match &self.pose_edit.drag {
                Some(Dragging::Joint(i, ..)) => Some(*i),
                _ => self.pose_edit.hot,
            };
            for (f, r) in ROOTS.into_iter().enumerate() {
                let on = self.pose_edit.finger == Some(f);
                for i in r..r + 3 {
                    if let (Some(a), Some(b)) = (at(i), at(i + 1)) {
                        painter.line_segment([a, b], Stroke::new(if on { 3.5f32 } else { 2.0 }, COLORS[f].gamma_multiply(if on { 1.0 } else { 0.7 })));
                    }
                }
                for i in r + 1..r + 4 {
                    let Some(p) = at(i) else { continue };
                    let tip = i == r + 3;
                    let rad = if tip { 7.0 } else { 5.0 } + if hot == Some(i) { 2.5 } else { 0.0 };
                    painter.circle(p, rad, COLORS[f], Stroke::new(if hot == Some(i) { 2.5f32 } else { 1.2 }, if hot == Some(i) { Color32::WHITE } else { Color32::BLACK }));
                }
            }
            if let Some((i, p)) = hot.and_then(|i| Some((i, at(i)?))) {
                let f = finger_of(i).unwrap_or(0);
                let what = if i == ROOTS[f] + 3 { "drag to bend it all" } else { "drag to bend up to here" };
                painter.text(p + egui::vec2(14.0, -10.0), egui::Align2::LEFT_BOTTOM, format!("{}: {what}", FINGERS[f]), egui::FontId::proportional(13.0), Color32::WHITE);
            }
        }
        let tip = match self.pose_edit.mode {
            Mode::Fingers => "Editing the hand: drag the dots. Esc when done.",
            Mode::Move => "Moving the hand: drag the arrows. Esc when done.",
            Mode::Turn => "Turning the hand: drag the rings. Esc when done.",
        };
        painter.text(pos2(rect.center().x, rect.min.y + 30.0), egui::Align2::CENTER_TOP, tip, egui::FontId::proportional(14.0), Color32::from_rgb(255, 230, 150));
    }

    /// "Wrap fingers" pressed: close them on the model.
    pub(crate) fn pose_wrap_pressed(&mut self) {
        if !std::mem::take(&mut self.pose_edit.wrap) {
            return;
        }
        let Some(id) = self.selection.first().copied() else { return };
        let mut m = self.map.clone();
        match wrap_grip(&mut m, &mut self.models, id) {
            Ok(msg) => {
                self.push_undo();
                self.map = m;
                self.pose_edit.message = msg;
            }
            Err(e) => self.pose_edit.message = e,
        }
    }
}

/// Closes the fingers of the grip `id` on the gun's or item's parts (the base's own model when it has none).
pub(crate) fn wrap_grip(map: &mut Map, models: &mut crate::mesh::ModelCache, id: u64) -> Result<String, String> {
    let tagged = |m: &Map| {
        m.gun
            .as_ref()
            .and_then(|g| g.points.iter().find(|t| t.object == id).map(|t| t.pose.clone().unwrap_or_default()))
            .or_else(|| m.item.as_ref().and_then(|g| g.points.iter().find(|t| t.object == id).map(|t| t.pose.clone().unwrap_or_default())))
    };
    let mut hp = tagged(map).ok_or("Select a grip first")?;
    let g = grip(map, id, &hp).ok_or("Select a grip first")?;
    if hp.custom.is_none() && !make_own(&mut hp, &g) {
        return Err("Read your game files first (Game reference), so there's a hand to start from".into());
    }
    let mut c = hp.custom.clone().ok_or("no pose")?;
    let (hand, mirror) = c.side(g.left);
    let (hand, fr) = (hand.clone(), Frame { mirror, ..g.plain });
    let parts: Vec<u64> = map.gun.as_ref().map(|s| s.parts.iter().map(|p| p.object).collect()).or_else(|| map.item.as_ref().map(|s| s.parts.iter().map(|p| p.object).collect())).unwrap_or_default();
    let mut meshes: Vec<Arc<crate::mesh::WorldMesh>> = parts.iter().filter_map(|i| map.get(*i)).filter(|o| !o.hidden).map(|o| Arc::new(crate::mesh::world_mesh(o, &map.textures, models))).collect();
    if meshes.is_empty() {
        meshes.extend(gun_ref::base_model(map, models));
    }
    let tris = meshes.iter().flat_map(|w| w.mesh.tris.iter().map(|t| t.map(|i| w.pos[i as usize])));
    let t = Touch::new(tris, fr.palm(&hand), 25.0);
    if t.is_empty() {
        return Err("There's no model near this hand to close on".into());
    }
    let (new, done) = hand_poses::wrap(&hand, &fr, &t, [true, !g.trigger, true, true, true]);
    let names = |w: Wrapped| (0..5).filter(|f| done[*f] == w).map(|f| FINGERS[f].to_lowercase()).collect::<Vec<_>>().join(", ");
    if !done.contains(&Wrapped::Touches) {
        return Err(if done.contains(&Wrapped::Inside) {
            "The fingers start inside the model. Move the hand out a little (Move hand), then wrap again.".into()
        } else {
            "No finger reaches the model. Move the hand closer (Move hand), then wrap again.".into()
        });
    }
    *c.side_mut(g.left) = new;
    set(&mut hp, c);
    if let Some(t) = map.gun.as_mut().and_then(|s| s.points.iter_mut().find(|t| t.object == id)) {
        t.pose = Some(hp.clone());
    }
    if let Some(t) = map.item.as_mut().and_then(|s| s.points.iter_mut().find(|t| t.object == id)) {
        t.pose = Some(hp);
    }
    let mut msg = format!("Closed on the model: {}.", names(Wrapped::Touches));
    for (w, why) in [(Wrapped::Air, "didn't reach it"), (Wrapped::Inside, "started inside it, so it was left alone")] {
        if done.contains(&w) {
            msg += &format!(" {}: {why}.", names(w));
        }
    }
    if g.trigger {
        msg += " The index finger is for the trigger.";
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Layout;
    use crate::gun_maker::{self, Point, Role};
    use crate::map::{Material, Object, Shape};
    use crate::mesh::ModelCache;

    /// A pistol whose main grip has a pose of its own, turned with the arrow (no game files needed).
    fn gun() -> (Map, u64) {
        let mut m = gun_maker::tests::sample_gun();
        let spec = m.gun.as_mut().unwrap();
        let t = spec.points.iter_mut().find(|t| t.point == Point::GripMain).unwrap();
        let mut hand = hand_poses::tests::hand();
        (hand.pos[1], hand.rot[1]) = ([0.0; 3], [0.0, 0.0, 0.0, 1.0]);
        t.pose = Some(HandPose { rotate: true, custom: Some(CustomPose { name: "test".into(), right: hand, left: None }), ..HandPose::default() });
        let id = t.object;
        let o = m.get_mut(id).unwrap();
        (o.pos, o.rot) = (Vec3::new(1.0, -20.0, 3.0), Vec3::ZERO);
        (m, id)
    }

    fn own(m: &Map, id: u64) -> CustomPose {
        m.gun.as_ref().unwrap().points.iter().find(|t| t.object == id).unwrap().pose.clone().unwrap().custom.unwrap()
    }

    fn frame(app: &mut AnvilApp, ctx: &egui::Context, events: Vec<egui::Event>) {
        // wide, so the Gun Maker window is beside the hand
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(2400.0, 1080.0))), events, ..Default::default() };
        let _ = ctx.run(raw, |ctx| app.frame(ctx));
    }

    fn drag(app: &mut AnvilApp, ctx: &egui::Context, a: Pos2, b: Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(app, ctx, vec![egui::Event::PointerMoved(a)]);
        frame(app, ctx, vec![button(a, true)]);
        for k in 1..=4 {
            frame(app, ctx, vec![egui::Event::PointerMoved(a + (b - a) * (k as f32 / 4.0))]);
        }
        frame(app, ctx, vec![button(b, false)]);
        frame(app, ctx, vec![]);
    }

    #[test]
    fn dragging_the_dots_in_the_3d_view_poses_the_hand() {
        let ctx = egui::Context::default();
        let mut app = AnvilApp::with_context(&ctx);
        let (m, id) = gun();
        app.map = m;
        app.selection = vec![id];
        app.layout = Layout::Single(0);
        app.pose_edit.on = Some(id);
        let g = |app: &AnvilApp| grip(&app.map, id, &app.pose_of(id).unwrap()).unwrap();
        assert!(!g(&app).left);
        let fr = g(&app).plain;
        let start = own(&app.map, id).right;
        // from the hand's right: its little finger is nearest... the view is only for the test
        let c = fr.palm(&start);
        app.cam = crate::view3d::Camera::looking_at(c + Vec3::new(18.0, 26.0, 2.0), c + Vec3::new(-3.0, 0.0, 3.0));
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![]);
        let view = ViewInfo::Persp { cam: app.cam, rect: app.pose_edit.rect.expect("the dots are drawn"), fov: app.settings.fov };
        let at = |h: &Hand, i: usize| view.project(fr.to_map(h.world()[i].0)).unwrap();
        // the middle fingertip, to where more bend puts it
        let mut goal = start.clone();
        for (j, b) in [30.0, 35.0, 20.0].into_iter().enumerate() {
            goal.set_bend(2, j, b);
        }
        drag(&mut app, &ctx, at(&start, 15), at(&goal, 15));
        let got = own(&app.map, id).right;
        assert!((at(&got, 15) - at(&goal, 15)).length() < 3.0, "the fingertip is under the mouse");
        assert!((0..3).map(|j| got.bend(2, j)).sum::<f32>() > 45.0);
        assert_eq!((got.rot[7], got.rot[17], got.pos.clone()), (start.rot[7], start.rot[17], start.pos.clone()), "only that finger moved");
        assert_eq!(app.pose_edit.finger, Some(2));
        assert_eq!(app.selection, vec![id], "the click didn't pick a part");
        // one undo step for the whole drag
        app.undo();
        assert_eq!(own(&app.map, id).right, start);
        // moving the hand with an arrow: the fingers keep their bends
        app.pose_edit.mode = Mode::Move;
        let a = view.project(c + Vec3::Z * 0.0).unwrap();
        drag(&mut app, &ctx, a, a + egui::vec2(60.0, 0.0));
        let got = own(&app.map, id).right;
        assert!((fr.palm(&got) - c).length() > 1.0, "the hand moved");
        assert_eq!(got.rot[2..], start.rot[2..]);
        // Esc ends it, and the grip stays selected
        let key = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame(&mut app, &ctx, vec![key]);
        assert_eq!((app.pose_edit.on, app.selection.clone()), (None, vec![id]));
    }

    #[test]
    fn wrapping_closes_on_the_guns_own_parts_and_exports() {
        let (mut m, id) = gun();
        let at = m.get(id).unwrap().pos;
        let mut models = ModelCache::default();
        let before = own(&m, id);
        assert!(wrap_grip(&mut m, &mut models, id).is_err(), "nothing in reach");
        assert_eq!(own(&m, id), before);
        let bar = m.add(Object::brush(Shape::Box, Vec3::new(18.0, 3.0, 3.0), at + Vec3::new(0.0, -2.6, 11.0), [90; 3], Material::SmoothPlastic));
        m.gun.as_mut().unwrap().set_role(bar, Some(Role::Foregrip));
        let msg = wrap_grip(&mut m, &mut models, id).unwrap();
        assert!(msg.contains("middle, ring, little"), "{msg}");
        let after = own(&m, id);
        assert_eq!(after.right.rot[7], before.right.rot[7], "the index finger is for the trigger");
        assert!(after.right.bend(2, 0) + after.right.bend(2, 1) > 60.0);
        let v = gun_maker::item_json(&m, m.gun.as_ref().unwrap(), &[]);
        let g = v["grips"].as_array().unwrap().iter().find(|g| g["point"] == "grip_main").unwrap();
        assert_eq!(g["pose"]["right"]["rot"].as_array().unwrap().len(), 26);
        assert_eq!(g["pose"]["left"]["pos"].as_array().unwrap().len(), 26);
        assert_eq!(g["rotate"], true);
    }

    #[test]
    fn a_grip_angle_goes_into_the_copied_bones() {
        let (m, id) = gun();
        let shown = Frame { at: Vec3::new(2.0, 1.0, -3.0), rot: Quat::from_rotation_x(0.4), mirror: true };
        let plain = Frame { at: Vec3::new(2.0, 2.0, -2.0), rot: Quat::IDENTITY, mirror: true };
        let hand = own(&m, id).right;
        let g = Grip { id, data: Some(Arc::new(CustomPose { name: String::new(), right: hand.clone(), left: None }.data())), shown, plain, left: true, grab: Some(plain.rot), trigger: false };
        let mut hp = HandPose { rake: Some(20.0), curl: [0.0, 0.5, 0.0, 0.0, 0.0], ..HandPose::default() };
        let want = gun_ref::hand_bones(g.data.as_ref().unwrap(), hp.curl, true).0;
        assert!(make_own(&mut hp, &g));
        assert_eq!((hp.rake, hp.curl), (None, [0.0; 5]));
        for (a, b) in want.iter().zip(&hp.custom.unwrap().right.world()) {
            assert!((shown.to_map(a.0) - plain.to_map(b.0)).length() < 1e-3, "the hand doesn't jump");
        }
    }

    #[test]
    fn an_items_own_pose_exports_turned_with_its_arrow() {
        let mut m = crate::item_maker::template_map("knife");
        let mut spec = m.item.clone().unwrap();
        let p = crate::item_maker::Point::GripMain;
        let id = spec.point_object(&m, p).unwrap_or_else(|| crate::item_maker::add_point(&mut m, &mut spec, p, Vec3::ZERO, Vec3::ZERO));
        let json = |m: &Map| crate::item_maker::item_json(m, m.item.as_ref().unwrap(), &[], None)["grips"][0].clone();
        m.item = Some(spec);
        assert!(json(&m).get("rotate").is_none() && json(&m)["pose"].get("right").is_none(), "a game pose exports as before");
        let t = m.item.as_mut().unwrap().points.iter_mut().find(|t| t.object == id).unwrap();
        t.pose = Some(HandPose { custom: Some(CustomPose { name: "k".into(), right: hand_poses::tests::hand(), left: None }), ..HandPose::default() });
        assert_eq!(json(&m)["rotate"], true);
        assert_eq!(json(&m)["pose"]["right"]["pos"].as_array().unwrap().len(), 26);
    }

    /// Pictures of a real gun's grip before and after "Wrap fingers": ANVIL_MAP = the .anvil, ANVIL_SHOTS = a folder.
    #[test]
    #[ignore]
    fn render_wrapped_grips() {
        use crate::view3d::{Camera, RenderOpts, Renderer};
        let (Ok(path), Ok(dir)) = (std::env::var("ANVIL_MAP"), std::env::var("ANVIL_SHOTS")) else { return };
        let mut map: Map = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut models = ModelCache::default();
        let mut tex = crate::texture::TexCache::default();
        let grips: Vec<(u64, Point)> = map.gun.as_ref().unwrap().points.iter().filter(|t| t.point.is_grip()).map(|t| (t.object, t.point)).collect();
        for (id, p) in grips {
            for step in ["game", "wrapped"] {
                if step == "wrapped" {
                    println!("{}: {:?}", p.key(), wrap_grip(&mut map, &mut models, id));
                }
                let mut scene = crate::mesh::build_scene(&map, &mut models);
                scene.extend(gun_ref::overlays(&map, &mut models, &[id]).into_iter().skip(gun_ref::prefs().show_gun as usize));
                let c = map.get(id).unwrap().pos;
                for (name, eye) in [("left", Vec3::new(-34.0, 6.0, 8.0)), ("right", Vec3::new(34.0, 6.0, 8.0)), ("below", Vec3::new(-8.0, -34.0, 8.0))] {
                    let ctx = egui::Context::default();
                    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(700.0, 500.0));
                    let lighting = crate::lighting::preset(2, crate::lighting::sun_dir(40.0, 50.0), false, 1000.0, true);
                    let opts = RenderOpts { fov: 45.0, grid: 1.0, plane_y: -60.0, show_grid: false, outlines: false, bg: [140, 170, 210], scale: 1.0, filter: true, lighting };
                    let mut rr = Renderer::default();
                    rr.render(&ctx, rect, &Camera::looking_at(c + eye, c), &opts, &scene, &[], &std::collections::HashMap::new(), &mut tex);
                    let (w, h, _) = rr.pixels();
                    let px = rr.finished_pixels(None);
                    image::RgbaImage::from_raw(w as u32, h as u32, px).unwrap().save(std::path::Path::new(&dir).join(format!("{}_{name}_{step}.png", p.key()))).unwrap();
                }
            }
        }
    }
}
