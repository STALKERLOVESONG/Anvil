//! UI themes: dark (default), light, Hammer grey, midnight blue and high
//! contrast, each with a pickable accent color. Every theme shares one
//! style (spacing, text sizes, corners) so panels line up the same way, and
//! a few small helpers (section headers, tool buttons, info bars) keep the
//! panels consistent.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, RichText, Shadow, Stroke, TextStyle, Visuals};

pub const THEME_NAMES: [&str; 5] = ["Dark", "Light", "Hammer grey", "Midnight blue", "High contrast"];

fn c(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

/// A theme's surfaces, darkest to lightest (or the other way for light).
struct Palette {
    /// Behind panels: menu, toolbar, side panels.
    panel: [u8; 3],
    /// Floating windows and grouped frames.
    window: [u8; 3],
    /// Text fields, list backgrounds, inputs.
    field: [u8; 3],
    /// Buttons at rest, hovered, pressed.
    widget: [u8; 3],
    hover: [u8; 3],
    active: [u8; 3],
    /// Lines between things (separators, frame edges).
    line: [u8; 3],
    text: [u8; 3],
}

fn palette(theme: u8) -> Palette {
    match theme {
        // light: soft grey surfaces, not paper white
        1 => Palette {
            panel: [232, 233, 236],
            window: [242, 243, 245],
            field: [252, 252, 253],
            widget: [220, 222, 226],
            hover: [208, 211, 217],
            active: [194, 198, 206],
            line: [200, 202, 208],
            text: [28, 30, 34],
        },
        // Hammer grey: the classic neutral mid grey
        2 => Palette { panel: [58, 58, 58], window: [66, 66, 66], field: [40, 40, 40], widget: [82, 82, 82], hover: [96, 96, 96], active: [112, 112, 112], line: [78, 78, 78], text: [226, 226, 226] },
        // midnight blue
        3 => Palette { panel: [20, 25, 38], window: [26, 32, 48], field: [13, 17, 27], widget: [36, 45, 66], hover: [47, 58, 84], active: [58, 71, 102], line: [42, 51, 72], text: [214, 222, 238] },
        // high contrast: black and white, strong edges
        4 => Palette { panel: [0, 0, 0], window: [10, 10, 10], field: [0, 0, 0], widget: [30, 30, 30], hover: [56, 56, 56], active: [80, 80, 80], line: [200, 200, 200], text: [255, 255, 255] },
        // dark (default): neutral charcoal with a slight cool cast, low glare
        // for long sessions; text kept off pure white
        _ => Palette { panel: [32, 33, 37], window: [38, 40, 44], field: [24, 25, 28], widget: [50, 52, 58], hover: [62, 65, 72], active: [74, 78, 87], line: [50, 52, 58], text: [218, 220, 224] },
    }
}

pub fn visuals(theme: u8, accent: [u8; 3]) -> Visuals {
    let p = palette(theme);
    let light = theme == 1;
    let mut v = if light { Visuals::light() } else { Visuals::dark() };
    let radius = CornerRadius::same(3);
    v.panel_fill = c(p.panel);
    v.window_fill = c(p.window);
    v.extreme_bg_color = c(p.field);
    v.code_bg_color = c(p.field);
    v.faint_bg_color = c(p.window);
    v.window_stroke = Stroke::new(1.0f32, c(p.line));
    v.window_corner_radius = CornerRadius::same(5);
    v.menu_corner_radius = CornerRadius::same(4);
    v.window_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if light { 40 } else { 110 }) };
    v.popup_shadow = Shadow { offset: [0, 3], blur: 10, spread: 0, color: Color32::from_black_alpha(if light { 35 } else { 90 }) };
    v.override_text_color = None;
    let text = c(p.text);
    v.widgets.noninteractive.bg_fill = c(p.window);
    v.widgets.noninteractive.weak_bg_fill = c(p.window);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0f32, c(p.line)); // separators
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0f32, text);
    v.widgets.noninteractive.corner_radius = radius;
    for (w, fill) in [(&mut v.widgets.inactive, p.widget), (&mut v.widgets.hovered, p.hover), (&mut v.widgets.active, p.active), (&mut v.widgets.open, p.hover)] {
        w.bg_fill = c(fill);
        w.weak_bg_fill = c(fill);
        w.fg_stroke = Stroke::new(1.0f32, text);
        w.corner_radius = radius;
        w.expansion = 0.0;
    }
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.open.bg_stroke = Stroke::new(1.0f32, c(p.line));
    // the accent marks what's selected, focused and hovered
    let a = c(accent);
    v.selection.bg_fill = if light { a.gamma_multiply(0.45) } else { a.gamma_multiply(0.62) };
    v.selection.stroke = Stroke::new(1.0f32, if light { Color32::BLACK } else { Color32::WHITE });
    v.hyperlink_color = a;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0f32, a.gamma_multiply(0.85));
    v.widgets.active.bg_stroke = Stroke::new(1.0f32, a);
    v.text_cursor.stroke = Stroke::new(2.0f32, a);
    v.slider_trailing_fill = true;
    v.striped = false;
    v.indent_has_left_vline = true;
    if theme == 4 {
        v.override_text_color = Some(Color32::WHITE);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive] {
            w.bg_stroke = Stroke::new(1.0f32, Color32::from_gray(200));
        }
        v.window_stroke = Stroke::new(1.5f32, Color32::WHITE);
        v.widgets.hovered.bg_stroke = Stroke::new(2.0f32, a);
    }
    v
}

/// Spacing and type shared by every theme: compact like an editor, but no
/// control smaller than a comfortable click target.
pub fn style(ctx: &egui::Context) {
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(7.0, 3.0);
        s.spacing.interact_size = egui::vec2(36.0, 22.0);
        s.spacing.indent = 14.0;
        s.spacing.window_margin = Margin::same(10);
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.combo_height = 280.0;
        s.spacing.scroll.bar_width = 8.0;
        s.spacing.scroll.floating = true;
        s.spacing.slider_width = 120.0;
        s.text_styles = [
            (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(15.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();
        s.interaction.tooltip_delay = 0.35;
    });
}

/// Applies the theme when it changed since last time.
pub fn apply(ctx: &egui::Context, theme: u8, accent: [u8; 3], last: &mut Option<(u8, [u8; 3])>) {
    if *last == Some((theme, accent)) {
        return;
    }
    if last.is_none() {
        style(ctx);
    }
    ctx.set_visuals(visuals(theme, accent));
    *last = Some((theme, accent));
}

// ---------------------------------------------------------------------------
// shared widgets
// ---------------------------------------------------------------------------

/// A panel section's title: small, strong, with a line under the row, and
/// room on the right for the section's own buttons.
pub fn section_header(ui: &mut egui::Ui, title: &str, right: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title.to_uppercase()).small().strong().color(ui.visuals().weak_text_color()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), ui.visuals().widgets.noninteractive.bg_stroke);
    ui.add_space(4.0);
}

/// A collapsible panel section (open by default), remembering its state.
pub fn section(ui: &mut egui::Ui, id: &str, title: &str, right: impl FnOnce(&mut egui::Ui), body: impl FnOnce(&mut egui::Ui)) {
    let key = ui.make_persistent_id(("anvil_section", id));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), key, true);
    let open = state.is_open();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let r = ui.add(
            egui::Label::new(RichText::new(format!("{} {}", if open { "⏷" } else { "⏵" }, title.to_uppercase())).small().strong().color(ui.visuals().weak_text_color())).sense(egui::Sense::click()),
        );
        if r.clicked() {
            state.toggle(ui);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), ui.visuals().widgets.noninteractive.bg_stroke);
    ui.add_space(4.0);
    state.store(ui.ctx());
    if open {
        body(ui);
    }
}

/// A tool button: the name on the left, its key on the right, filled with
/// the accent when it's the current tool.
pub fn tool_button(ui: &mut egui::Ui, selected: bool, name: &str, key: Option<&str>, width: f32) -> egui::Response {
    let h = ui.spacing().interact_size.y + 2.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let fill = if selected {
            v.selection.bg_fill
        } else if resp.hovered() {
            v.widgets.hovered.bg_fill
        } else {
            v.widgets.inactive.bg_fill
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), fill);
        if resp.hovered() && !selected {
            p.rect_stroke(rect, CornerRadius::same(3), v.widgets.hovered.bg_stroke, egui::StrokeKind::Inside);
        }
        let text = if selected { v.strong_text_color() } else { v.text_color() };
        let font = TextStyle::Button.resolve(ui.style());
        p.text(rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, name, font, text);
        if let Some(k) = key {
            p.text(rect.right_center() - egui::vec2(7.0, 0.0), egui::Align2::RIGHT_CENTER, k, TextStyle::Small.resolve(ui.style()), if selected { text } else { v.weak_text_color() });
        }
    }
    resp
}

/// A thin notice bar across the window (autosave found, update ready...):
/// an accent stripe on the left, the theme's panel colors, no loud yellow.
pub fn info_bar(ctx: &egui::Context, id: &str, accent: Color32, add: impl FnOnce(&mut egui::Ui)) {
    let fill = ctx.style().visuals.window_fill;
    egui::TopBottomPanel::top(id.to_string()).frame(egui::Frame::NONE.fill(fill).inner_margin(Margin { left: 12, right: 8, top: 4, bottom: 4 })).show(ctx, |ui| {
        let r = ui.max_rect();
        ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(r.left() - 12.0, r.top() - 4.0), egui::pos2(r.left() - 9.0, r.bottom() + 4.0)), CornerRadius::ZERO, accent);
        ui.horizontal(add);
    });
}
