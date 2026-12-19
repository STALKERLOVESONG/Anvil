//! Terrain: a height-field ground you sculpt (raise, lower, smooth, flatten)
//! and paint with up to four blended textures (`Kind::Terrain`).

use crate::map::Kind;
use crate::mesh::TriMesh;
use glam::{Vec2, Vec3};

/// The most squares along a side (257 x 257 corners).
pub const MAX_CELLS: u32 = 256;

/// What a terrain brush stroke does.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum TerrainMode {
    #[default]
    Raise,
    Lower,
    Smooth,
    Flatten,
    /// Paints texture layer 0..4.
    Paint(u8),
}

impl TerrainMode {
    pub fn label(self) -> String {
        match self {
            TerrainMode::Raise => "Raise".into(),
            TerrainMode::Lower => "Lower".into(),
            TerrainMode::Smooth => "Smooth".into(),
            TerrainMode::Flatten => "Flatten".into(),
            TerrainMode::Paint(l) => format!("Paint {}", l + 1),
        }
    }
}

/// A brush dab: where (terrain-local), how big and how hard.
#[derive(Clone, Copy, Debug)]
pub struct Dab {
    pub mode: TerrainMode,
    /// Center in terrain-local space (only X and Z count).
    pub at: Vec3,
    pub radius: f32,
    /// 0..1.
    pub strength: f32,
    /// Seconds this dab stands for (strokes are frame-rate independent).
    pub dt: f32,
    /// Flatten: the local height to flatten towards.
    pub level: f32,
}

/// A new flat terrain, all layer 1.
pub fn new_terrain(cells: u32, cell: f32, base: Option<u64>) -> Kind {
    let cells = cells.clamp(1, MAX_CELLS);
    let n = ((cells + 1) * (cells + 1)) as usize;
    Kind::Terrain { cells, cell: cell.max(0.01), heights: vec![0.0; n], layers: [base, None, None, None], splat: vec![[255, 0, 0, 0]; n] }
}

/// Local position of grid corner (i along X, j along Z).
pub fn corner(cells: u32, cell: f32, heights: &[f32], i: u32, j: u32) -> Vec3 {
    let half = cells as f32 * cell * 0.5;
    let h = heights.get((j * (cells + 1) + i) as usize).copied().unwrap_or(0.0);
    Vec3::new(i as f32 * cell - half, h, j as f32 * cell - half)
}

/// The terrain's triangles (two per square, wound to face up), with only the
/// outline as wireframe edges.
pub fn terrain_mesh(cells: u32, cell: f32, heights: &[f32]) -> TriMesh {
    let cells = cells.clamp(1, MAX_CELLS);
    let n = cells + 1;
    let mut m = TriMesh::default();
    m.pos.reserve((n * n) as usize);
    for j in 0..n {
        for i in 0..n {
            m.pos.push(corner(cells, cell, heights, i, j));
        }
    }
    let id = |i: u32, j: u32| j * n + i;
    m.tris.reserve((cells * cells * 2) as usize);
    for j in 0..cells {
        for i in 0..cells {
            let (a, b, c, d) = (id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1));
            // alternate the diagonal so slopes don't all lean one way
            if (i + j) % 2 == 0 {
                m.tris.push([a, c, b]);
                m.tris.push([a, d, c]);
            } else {
                m.tris.push([a, d, b]);
                m.tris.push([b, d, c]);
            }
        }
    }
    for k in 0..cells {
        m.edges.push([id(k, 0), id(k + 1, 0)]);
        m.edges.push([id(k, cells), id(k + 1, cells)]);
        m.edges.push([id(0, k), id(0, k + 1)]);
        m.edges.push([id(cells, k), id(cells, k + 1)]);
    }
    m
}

/// Each corner's layer weights, adding up to 1 (layers without a texture count as 0).
pub fn weights(splat: &[[u8; 4]], layers: &[Option<u64>; 4]) -> Vec<[f32; 4]> {
    splat
        .iter()
        .map(|s| {
            let mut w = [0.0f32; 4];
            for l in 0..4 {
                if layers[l].is_some() {
                    w[l] = s[l] as f32;
                }
            }
            let sum: f32 = w.iter().sum();
            if sum <= 0.0 {
                // nothing painted with a real texture here: the first layer that has one
                if let Some(l) = layers.iter().position(|x| x.is_some()) {
                    w[l] = 1.0;
                }
                return w;
            }
            w.map(|x| x / sum)
        })
        .collect()
}

/// The layer that shows most on a triangle (for exports, which get one texture per triangle).
pub fn dominant(w: &[[f32; 4]], t: [u32; 3]) -> usize {
    let mut s = [0.0f32; 4];
    for c in t {
        if let Some(x) = w.get(c as usize) {
            for l in 0..4 {
                s[l] += x[l];
            }
        }
    }
    (0..4).max_by(|a, b| s[*a].total_cmp(&s[*b])).unwrap_or(0)
}

/// Terrain-local height at (x, z), between the corners (None = outside).
pub fn height_at(cells: u32, cell: f32, heights: &[f32], x: f32, z: f32) -> Option<f32> {
    let half = cells as f32 * cell * 0.5;
    let (fx, fz) = ((x + half) / cell, (z + half) / cell);
    if !(0.0..=cells as f32).contains(&fx) || !(0.0..=cells as f32).contains(&fz) {
        return None;
    }
    let (i, j) = ((fx.floor() as u32).min(cells - 1), (fz.floor() as u32).min(cells - 1));
    let (u, v) = (fx - i as f32, fz - j as f32);
    let h = |i: u32, j: u32| heights.get((j * (cells + 1) + i) as usize).copied().unwrap_or(0.0);
    let top = h(i, j) * (1.0 - u) + h(i + 1, j) * u;
    let bottom = h(i, j + 1) * (1.0 - u) + h(i + 1, j + 1) * u;
    Some(top * (1.0 - v) + bottom * v)
}

/// Applies one brush dab. Returns whether anything changed.
pub fn apply(kind: &mut Kind, dab: &Dab) -> bool {
    let Kind::Terrain { cells, cell, heights, splat, .. } = kind else { return false };
    let (cells, cell) = (*cells, *cell);
    let n = (cells + 1) as usize;
    if heights.len() != n * n || splat.len() != n * n || dab.radius <= 0.0 {
        return false;
    }
    let half = cells as f32 * cell * 0.5;
    let r = dab.radius;
    // corners the brush can reach
    let lo = |v: f32| (((v - r + half) / cell).floor().max(0.0) as usize).min(n - 1);
    let hi = |v: f32| (((v + r + half) / cell).ceil().max(0.0) as usize).min(n - 1);
    let (i0, i1, j0, j1) = (lo(dab.at.x), hi(dab.at.x), lo(dab.at.z), hi(dab.at.z));
    let s = dab.strength.clamp(0.0, 1.0);
    let dt = dab.dt.clamp(0.0, 0.25);
    let old = heights.clone();
    let mut changed = false;
    for j in j0..=j1 {
        for i in i0..=i1 {
            let p = Vec2::new(i as f32 * cell - half, j as f32 * cell - half);
            let d = p.distance(Vec2::new(dab.at.x, dab.at.z)) / r;
            if d >= 1.0 {
                continue;
            }
            // soft falloff: full in the middle, nothing at the rim
            let f = (1.0 - d * d).powi(2);
            let k = i + j * n;
            match dab.mode {
                TerrainMode::Raise | TerrainMode::Lower => {
                    // up to the brush's radius per second at full strength
                    let dh = r * s * f * dt * if dab.mode == TerrainMode::Raise { 1.0 } else { -1.0 };
                    heights[k] += dh;
                    changed |= dh != 0.0;
                }
                TerrainMode::Smooth | TerrainMode::Flatten => {
                    let target = if dab.mode == TerrainMode::Flatten {
                        dab.level
                    } else {
                        let at = |ii: usize, jj: usize| old[ii + jj * n];
                        let mut sum = 0.0;
                        let mut cnt = 0.0;
                        for (di, dj) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                            let (ii, jj) = (i as i64 + di, j as i64 + dj);
                            if ii >= 0 && jj >= 0 && (ii as usize) < n && (jj as usize) < n {
                                sum += at(ii as usize, jj as usize);
                                cnt += 1.0;
                            }
                        }
                        if cnt > 0.0 {
                            sum / cnt
                        } else {
                            old[k]
                        }
                    };
                    let a = (s * f * dt * 12.0).min(1.0);
                    let nh = old[k] + (target - old[k]) * a;
                    changed |= nh != heights[k];
                    heights[k] = nh;
                }
                TerrainMode::Paint(l) => {
                    let l = (l as usize).min(3);
                    let a = (s * f * dt * 6.0).min(1.0);
                    let mut w = splat[k].map(|x| x as f32 / 255.0);
                    let sum: f32 = w.iter().sum();
                    if sum > 0.0 {
                        w = w.map(|x| x / sum);
                    } else {
                        w = [0.0; 4];
                    }
                    let nl = w[l] + (1.0 - w[l]) * a;
                    let rest = 1.0 - w[l];
                    for (m, x) in w.iter_mut().enumerate() {
                        *x = if m == l {
                            nl
                        } else if rest > 1e-6 {
                            *x * (1.0 - nl) / rest
                        } else {
                            0.0
                        };
                    }
                    let nw = w.map(|x| (x * 255.0).round().clamp(0.0, 255.0) as u8);
                    changed |= nw != splat[k];
                    splat[k] = nw;
                }
            }
        }
    }
    changed
}

/// Rolling hills: smooth random bumps about `amp` high (keeps the paint).
pub fn add_hills(kind: &mut Kind, amp: f32, seed: u64) {
    let Kind::Terrain { cells, heights, .. } = kind else { return };
    let n = (*cells + 1) as usize;
    // value noise on a few octaves, each 2x finer and half as strong
    let hash = |x: i64, z: i64, o: u64| -> f32 {
        let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (z as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ seed.wrapping_add(o).wrapping_mul(0x1656_67B1_9E37_79F9);
        h ^= h >> 31;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 29;
        (h >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
    };
    let noise = |x: f32, z: f32, o: u64| {
        let (x0, z0) = (x.floor(), z.floor());
        let (u, v) = (x - x0, z - z0);
        let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
        let (xi, zi) = (x0 as i64, z0 as i64);
        let a = hash(xi, zi, o) * (1.0 - u) + hash(xi + 1, zi, o) * u;
        let b = hash(xi, zi + 1, o) * (1.0 - u) + hash(xi + 1, zi + 1, o) * u;
        a * (1.0 - v) + b * v
    };
    for j in 0..n {
        for i in 0..n {
            // about three big hills across, whatever the terrain's size
            let (x, z) = (i as f32 / (n - 1).max(1) as f32 * 3.0, j as f32 / (n - 1).max(1) as f32 * 3.0);
            let mut h = 0.0;
            let mut a = 1.0;
            let mut f = 1.0;
            for o in 0..4 {
                h += noise(x * f, z * f, o) * a;
                a *= 0.5;
                f *= 2.0;
            }
            heights[j * n + i] += h * amp / 1.875;
        }
    }
}

/// The terrain as an editable polygon mesh: one quad per square, each with
/// the texture that shows most there.
pub fn to_mesh(kind: &Kind) -> Option<(Vec<Vec3>, Vec<Vec<u32>>, Vec<Option<u64>>)> {
    let Kind::Terrain { cells, cell, heights, layers, splat } = kind else { return None };
    let m = terrain_mesh(*cells, *cell, heights);
    let w = weights(splat, layers);
    let n = cells + 1;
    let mut faces = Vec::new();
    let mut tex = Vec::new();
    for j in 0..*cells {
        for i in 0..*cells {
            let (a, b, c, d) = (j * n + i, j * n + i + 1, (j + 1) * n + i + 1, (j + 1) * n + i);
            // counter-clockwise seen from above (+Y)
            faces.push(vec![a, d, c, b]);
            let mut sum = [0.0f32; 4];
            for k in [a, b, c, d] {
                for (l, x) in w[k as usize].iter().enumerate() {
                    sum[l] += x;
                }
            }
            let l = (0..4).max_by(|x, y| sum[*x].total_cmp(&sum[*y])).unwrap_or(0);
            tex.push(layers[l]);
        }
    }
    Some((m.pos, faces, tex))
}

/// A copy of a terrain object as a plain editable mesh (mesh edit mode,
/// exports that build meshes from parts): each square keeps the texture
/// that shows most on it.
pub fn mesh_object(o: &crate::map::Object) -> Option<crate::map::Object> {
    let (verts, faces, tex) = to_mesh(&o.kind)?;
    let mut m = o.clone();
    m.kind = Kind::Mesh { verts, faces };
    m.face_tex = tex.into_iter().map(|t| t.map(|t| crate::map::FaceTex { texture: Some(t), params: o.tex_params, uv: None })).collect();
    m.texture = None;
    Some(m)
}

use crate::mesh::WorldMesh;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke};
use std::sync::Arc;

/// A brush stroke in progress: which terrain, and the height Flatten keeps.
#[derive(Clone, Copy, Debug)]
pub struct TerrainStroke {
    pub id: u64,
    pub level: f32,
}

impl crate::app::AnvilApp {
    /// The nearest terrain under a ray (`only` = that one terrain): (id, world point).
    fn terrain_hit(&self, scene: &[Arc<WorldMesh>], o: Vec3, d: Vec3, only: Option<u64>) -> Option<(u64, Vec3)> {
        let is_terrain = |id: u64| matches!(self.map.get(id).map(|x| &x.kind), Some(Kind::Terrain { .. }));
        crate::view3d::pick_ray_where(scene, o, d, |w| !is_terrain(w.id) || only.is_some_and(|x| x != w.id)).map(|h| (h.id, h.point))
    }

    /// The Terrain tool in the 3D view: hold the left button to sculpt or paint.
    pub(crate) fn terrain_input_3d(&mut self, rect: Rect, resp: &egui::Response, scene: &[Arc<WorldMesh>], ctx: &egui::Context) {
        let fov = self.settings.fov;
        let (pressed, down, mods, dt) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.modifiers, i.stable_dt));
        if !down {
            self.terrain_stroke = None;
        }
        let Some(p) = resp.hover_pos().or(resp.interact_pointer_pos()) else { return };
        let (o, d) = self.cam.ray(rect, fov, p);
        if pressed && resp.hovered() && !mods.alt {
            match self.terrain_hit(scene, o, d, None) {
                Some((id, at)) => {
                    let level = self.map.get(id).map(|t| t.to_local(at).y).unwrap_or(0.0);
                    self.push_undo();
                    self.terrain_stroke = Some(TerrainStroke { id, level });
                    self.selection = vec![id];
                }
                None if !self.map.objects.iter().any(|x| matches!(x.kind, Kind::Terrain { .. })) => {
                    self.status = "No terrain yet: click New terrain in the tool panel".into();
                }
                None => self.status = "Click on a terrain".into(),
            }
        }
        let Some(stroke) = self.terrain_stroke.filter(|_| down) else { return };
        let Some((_, at)) = self.terrain_hit(scene, o, d, Some(stroke.id)) else { return };
        let mut mode = self.settings.terrain_mode;
        // Shift does the opposite
        if mods.shift {
            mode = match mode {
                TerrainMode::Raise => TerrainMode::Lower,
                TerrainMode::Lower => TerrainMode::Raise,
                m => m,
            };
        }
        let Some(t) = self.map.get_mut(stroke.id) else { return };
        let sc = t.scale();
        let local = t.to_local(at) / sc.max(Vec3::splat(1e-4));
        let dab = Dab { mode, at: local, radius: self.settings.terrain_radius / sc.x.abs().max(1e-4), strength: self.settings.terrain_strength, dt: dt.min(0.1), level: stroke.level };
        if apply(&mut t.kind, &dab) {
            self.dirty = true;
        }
        ctx.request_repaint();
    }

    /// The brush ring on the terrain under the mouse.
    pub(crate) fn paint_terrain_brush(&self, painter: &egui::Painter, rect: Rect, scene: &[Arc<WorldMesh>], hover: Option<Pos2>) {
        let Some(p) = hover else { return };
        let fov = self.settings.fov;
        let (o, d) = self.cam.ray(rect, fov, p);
        let Some((id, at)) = self.terrain_hit(scene, o, d, self.terrain_stroke.map(|s| s.id)) else { return };
        let Some(t) = self.map.get(id) else { return };
        let Kind::Terrain { cells, cell, heights, .. } = &t.kind else { return };
        let sc = t.scale().max(Vec3::splat(1e-4));
        let c = t.to_local(at) / sc;
        let r = self.settings.terrain_radius / sc.x.abs();
        let col = match self.settings.terrain_mode {
            TerrainMode::Paint(_) => Color32::from_rgb(120, 220, 255),
            _ => Color32::from_rgb(255, 205, 70),
        };
        let ring = |rr: f32| -> Vec<Pos2> {
            (0..=48)
                .filter_map(|k| {
                    let a = k as f32 / 48.0 * std::f32::consts::TAU;
                    let (x, z) = (c.x + rr * a.cos(), c.z + rr * a.sin());
                    let y = height_at(*cells, *cell, heights, x, z).unwrap_or(c.y);
                    let w = t.pos + t.rotation() * (Vec3::new(x, y + 0.05, z) * sc);
                    self.cam.project(rect, fov, w)
                })
                .collect()
        };
        painter.add(egui::Shape::line(ring(r), Stroke::new(2.0f32, col)));
        painter.add(egui::Shape::line(ring(r * 0.5), Stroke::new(1.0f32, col.gamma_multiply(0.5))));
    }

    /// Makes a new flat terrain in front of the camera (on the work plane).
    pub(crate) fn add_terrain(&mut self) {
        let (cells, cell) = (self.settings.terrain_cells, self.settings.terrain_cell);
        let f = self.cam.forward();
        let ahead = Vec3::new(f.x, 0.0, f.z).normalize_or_zero() * (cells as f32 * cell * 0.25).min(60.0);
        let at = Vec3::new(self.cam.pos.x + ahead.x, self.work_y, self.cam.pos.z + ahead.z);
        let base = self.active_texture.filter(|id| self.map.textures.iter().any(|t| t.id == *id));
        let mut o = crate::map::Object::new(new_terrain(cells, cell, base), at, [120, 150, 90], crate::map::Material::Grass);
        o.name = "Terrain".into();
        o.smooth_angle = 180.0;
        self.push_undo();
        let id = self.map.add(o);
        self.selection = vec![id];
        self.status = format!("Added a {}×{} terrain. Hold the left button on it to sculpt; pick layers to paint.", cells, cells);
    }

    /// The Terrain tool's options. Returns whether a setting changed.
    pub(crate) fn terrain_panel(&mut self, ui: &mut egui::Ui) -> bool {
        let mut ch = false;
        ui.horizontal_wrapped(|ui| {
            for m in [TerrainMode::Raise, TerrainMode::Lower, TerrainMode::Smooth, TerrainMode::Flatten] {
                ch |= ui.selectable_value(&mut self.settings.terrain_mode, m, m.label()).changed();
            }
        });
        // the selected terrain (or the only one) gets its paint layers shown here
        let target = self.selection.iter().copied().find(|id| matches!(self.map.get(*id).map(|o| &o.kind), Some(Kind::Terrain { .. }))).or_else(|| {
            let mut all = self.map.objects.iter().filter(|o| matches!(o.kind, Kind::Terrain { .. }));
            match (all.next(), all.next()) {
                (Some(o), None) => Some(o.id),
                _ => None,
            }
        });
        let textures: Vec<(u64, String)> = self.map.textures.iter().map(|t| (t.id, t.name.clone())).collect();
        ui.label(RichText::new("Paint").strong());
        let mut new_layers = None;
        if let Some(Kind::Terrain { layers, .. }) = target.and_then(|id| self.map.get(id)).map(|o| &o.kind) {
            let mut ls = *layers;
            egui::Grid::new("terrain_layers").num_columns(2).show(ui, |ui| {
                for (l, layer) in ls.iter_mut().enumerate() {
                    ch |= ui
                        .selectable_value(&mut self.settings.terrain_mode, TerrainMode::Paint(l as u8), format!("Layer {}", l + 1))
                        .on_hover_text("Paint this layer (blends with the others)")
                        .changed();
                    let cur = textures.iter().find(|t| Some(t.0) == *layer).map(|t| t.1.clone()).unwrap_or_else(|| "(none)".into());
                    egui::ComboBox::from_id_salt(("terrain_layer", l)).selected_text(cur).width(140.0).show_ui(ui, |ui| {
                        ui.selectable_value(layer, None, "(none)");
                        for (tid, name) in &textures {
                            ui.selectable_value(layer, Some(*tid), name);
                        }
                    });
                    ui.end_row();
                }
            });
            if ls != *layers {
                new_layers = Some(ls);
            }
            if textures.is_empty() {
                ui.label(RichText::new("No textures yet: add some in the Textures window (or get free ones with Plugins > Free PBR materials).").small().weak());
            }
        } else {
            ui.label(RichText::new("Select a terrain to pick its paint layers.").small().weak());
        }
        if let (Some(ls), Some(id)) = (new_layers, target) {
            self.push_undo();
            if let Some(Kind::Terrain { layers, .. }) = self.map.get_mut(id).map(|o| &mut o.kind) {
                *layers = ls;
            }
        }
        egui::Grid::new("terrain_brush").num_columns(2).show(ui, |ui| {
            ui.label("Radius");
            ch |= ui.add(egui::Slider::new(&mut self.settings.terrain_radius, 0.5..=200.0).logarithmic(true).suffix(" studs")).changed();
            ui.end_row();
            ui.label("Strength");
            ch |= ui.add(egui::Slider::new(&mut self.settings.terrain_strength, 0.01..=1.0)).changed();
            ui.end_row();
        });
        ui.label(RichText::new("Hold the left button on the terrain. Shift: lower instead of raise (and back).").small().weak());
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("New");
            ch |=
                ui.add(egui::DragValue::new(&mut self.settings.terrain_cells).range(4..=MAX_CELLS).suffix(" squares")).on_hover_text("Squares along each side (more = finer detail, slower)").changed();
            ui.label("of");
            ch |= ui.add(egui::DragValue::new(&mut self.settings.terrain_cell).range(0.25..=64.0).speed(0.1).suffix(" studs")).changed();
        });
        ui.horizontal(|ui| {
            if ui.button("New terrain").clicked() {
                self.add_terrain();
            }
            if let Some(id) = target {
                if ui.button("Add hills").on_hover_text("Rolling random hills on the selected terrain").clicked() {
                    self.push_undo();
                    let seed = (ui.ctx().input(|i| i.time) * 1000.0) as u64;
                    let amp = self.settings.terrain_radius.max(2.0);
                    if let Some(o) = self.map.get_mut(id) {
                        add_hills(&mut o.kind, amp, seed);
                    }
                }
            }
        });
        ch
    }
}
