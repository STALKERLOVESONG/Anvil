//! Pictures of Anvil's own windows for checking a layout without opening one: runs the editor off screen and
//! draws what egui made on the CPU. Ignored tests; ANVIL_SHOTS = the folder the pictures go to.

use crate::app::{AnvilApp, Layout};
use crate::map::Map;
use eframe::egui::{self, epaint, Color32, Pos2, Rect};
use glam::Vec3;
use std::collections::HashMap;
use std::path::PathBuf;

const SIZE: [usize; 2] = [1920, 1080];

#[derive(Default)]
struct Screen {
    tex: HashMap<egui::TextureId, egui::ColorImage>,
    time: f64,
}

impl Screen {
    fn frame(&mut self, app: &mut AnvilApp, ctx: &egui::Context) -> egui::FullOutput {
        self.time += 0.5; // windows have faded in
        let raw = egui::RawInput { time: Some(self.time), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(SIZE[0] as f32, SIZE[1] as f32))), ..Default::default() };
        let out = ctx.run(raw, |ctx| app.frame(ctx));
        for (id, d) in &out.textures_delta.set {
            let img = match &d.image {
                epaint::ImageData::Color(c) => (**c).clone(),
                epaint::ImageData::Font(f) => egui::ColorImage { size: f.size, pixels: f.srgba_pixels(None).collect() },
            };
            match d.pos {
                None => {
                    self.tex.insert(*id, img);
                }
                Some([x, y]) => {
                    if let Some(t) = self.tex.get_mut(id) {
                        for (r, row) in img.pixels.chunks(img.size[0]).enumerate() {
                            let at = (y + r) * t.size[0] + x;
                            t.pixels[at..at + row.len()].copy_from_slice(row);
                        }
                    }
                }
            }
        }
        out
    }

    fn save(&mut self, app: &mut AnvilApp, ctx: &egui::Context, name: &str) {
        let Ok(dir) = std::env::var("ANVIL_SHOTS") else { return };
        for _ in 0..3 {
            self.frame(app, ctx);
        }
        let out = self.frame(app, ctx);
        let mut px = vec![[0.0f32; 3]; SIZE[0] * SIZE[1]];
        for p in ctx.tessellate(out.shapes, 1.0) {
            let epaint::Primitive::Mesh(m) = p.primitive else { continue };
            let Some(tex) = self.tex.get(&m.texture_id) else { continue };
            for t in m.indices.chunks_exact(3) {
                triangle(&mut px, p.clip_rect, tex, [0, 1, 2].map(|k| m.vertices[t[k] as usize]));
            }
        }
        let bytes: Vec<u8> = px.iter().flat_map(|c| c.map(|v| v.clamp(0.0, 255.0) as u8)).collect();
        image::RgbImage::from_raw(SIZE[0] as u32, SIZE[1] as u32, bytes).unwrap().save(PathBuf::from(dir).join(format!("{name}.png"))).unwrap();
    }
}

fn triangle(px: &mut [[f32; 3]], clip: Rect, tex: &egui::ColorImage, v: [epaint::Vertex; 3]) {
    let [a, b, c] = v.map(|v| v.pos);
    let area = (b - a).x * (c - a).y - (b - a).y * (c - a).x;
    if area.abs() < 1e-6 {
        return;
    }
    let r = Rect::from_points(&[a, b, c]).intersect(clip);
    let edge = |p: Pos2, q: Pos2, s: Pos2| ((q - p).x * (s - p).y - (q - p).y * (s - p).x) / area;
    for y in r.min.y.max(0.0) as usize..(r.max.y.ceil().max(0.0) as usize).min(SIZE[1]) {
        for x in r.min.x.max(0.0) as usize..(r.max.x.ceil().max(0.0) as usize).min(SIZE[0]) {
            let s = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
            let w = [edge(b, c, s), edge(c, a, s), edge(a, b, s)];
            if w.iter().any(|w| *w < 0.0) || !clip.contains(s) {
                continue;
            }
            let mix = |f: &dyn Fn(&epaint::Vertex) -> f32| w[0] * f(&v[0]) + w[1] * f(&v[1]) + w[2] * f(&v[2]);
            let at = |u: f32, n: usize| ((u * n as f32) as usize).min(n - 1);
            let t: Color32 = tex.pixels[at(mix(&|v| v.uv.y), tex.size[1]) * tex.size[0] + at(mix(&|v| v.uv.x), tex.size[0])];
            let alpha = mix(&|v| v.color.a() as f32) * t.a() as f32 / 65025.0;
            let d = &mut px[y * SIZE[0] + x];
            for k in 0..3 {
                d[k] = mix(&|v| v.color.to_array()[k] as f32) * t.to_array()[k] as f32 / 255.0 + d[k] * (1.0 - alpha);
            }
        }
    }
}

/// ANVIL_MAP = a gun .anvil: its support grip with the pose being edited.
#[test]
#[ignore]
fn pose_editor_window() {
    let Ok(path) = std::env::var("ANVIL_MAP") else { return };
    let ctx = egui::Context::default(); // it has Anvil's fonts
    let mut app = AnvilApp::with_context(&ctx);
    app.map = serde_json::from_str::<Map>(&std::fs::read_to_string(path).unwrap()).unwrap();
    app.layout = Layout::Single(0);
    app.status.clear();
    let id = app.map.gun.as_ref().unwrap().points.iter().find(|t| t.point == crate::gun_maker::Point::GripSupport).unwrap().object;
    app.selection = vec![id];
    let c = app.map.get(id).unwrap().pos;
    app.cam = crate::view3d::Camera::looking_at(c + Vec3::new(-24.0, 2.0, 14.0), c + Vec3::new(0.0, 2.0, 5.0));
    let mut screen = Screen::default();
    screen.save(&mut app, &ctx, "window_pose_before");
    app.pose_edit.wrap = true;
    app.pose_wrap_pressed();
    app.pose_edit.on = Some(id);
    screen.save(&mut app, &ctx, "window_pose_editor");
    // the handguard line: both ends marked
    app.pose_edit.on = None;
    let mut models = std::mem::take(&mut app.models);
    println!("{:?}", crate::grab_line::hold_along(&mut app.map, &mut models));
    app.models = models;
    app.cam = crate::view3d::Camera::looking_at(c + Vec3::new(-55.0, 6.0, 0.0), c);
    screen.save(&mut app, &ctx, "window_grab_line");
}

/// ANVIL_MODEL = a model with several objects: the Import model window in the Gun Maker.
#[test]
#[ignore]
fn import_model_window() {
    let Ok(path) = std::env::var("ANVIL_MODEL") else { return };
    let ctx = egui::Context::default(); // it has Anvil's fonts
    let mut app = AnvilApp::with_context(&ctx);
    app.map = crate::gun_maker::new_gun("m4", "gun", false);
    app.layout = Layout::Single(0);
    app.import_model_files(vec![PathBuf::from(path)], crate::model_parts_ui::Target::Gun(None));
    Screen::default().save(&mut app, &ctx, "window_import");
}
