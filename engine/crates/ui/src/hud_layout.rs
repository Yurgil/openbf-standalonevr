//! The user's layout of the peripheral Quest HUD.

use crate::menu::MenuInput;
use egui::{Align2, Color32, Rect, RichText, Vec2};
use std::collections::BTreeMap;

pub type Layout = BTreeMap<String, [f32; 3]>;
const DEFAULT: [f32; 3] = [0.0, 0.0, 1.0];
const RANGES: [(f32, f32); 3] = [(-0.8, 0.8), (-0.8, 0.8), (0.5, 1.5)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Map, Feed, Weapons, Health, Energy, Score, Target, ShipSystems, Magazine, Timer,
}

impl Element {
    const ALL: [Self; 10] = [Self::Map, Self::Feed, Self::Weapons, Self::Health, Self::Energy,
        Self::Score, Self::Target, Self::ShipSystems, Self::Magazine, Self::Timer];

    const fn key(self) -> &'static str {
        match self {
            Self::Map => "map", Self::Feed => "feed", Self::Weapons => "weapons",
            Self::Health => "health", Self::Energy => "energy", Self::Score => "score",
            Self::Target => "target", Self::ShipSystems => "ship_systems",
            Self::Magazine => "magazine", Self::Timer => "timer",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Map => "Minimap", Self::Feed => "Event Feed", Self::Weapons => "Weapons",
            Self::Health => "Health", Self::Energy => "Stamina and Jet Fuel", Self::Score => "Team Score",
            Self::Target => "Target Readout", Self::ShipSystems => "Ship Systems",
            Self::Magazine => "Magazine", Self::Timer => "Round Timer",
        }
    }

    pub(crate) fn for_group(name: &str) -> Option<Self> {
        Some(match name {
            "player1map" => Self::Map,
            "player1systemmessages" => Self::Feed,
            "player1weaponinformation" | "player1weapon1overheat" => Self::Weapons,
            "player1healthbar" | "player1vehiclehealthbar" | "player1herobar" => Self::Health,
            "player1energybar" | "player1jetpackbar" => Self::Energy,
            "player1teams" | "player1flags" => Self::Score,
            "player1targethealthbar" | "player1targetnamegroup" | "player1lockoninfo" => Self::Target,
            "player1spaceassaultgroup" => Self::ShipSystems,
            _ => return None,
        })
    }

    fn preview_anchor(self) -> [f32; 2] {
        match self {
            Self::Map => [0.85, 0.17], Self::Feed => [0.22, 0.24], Self::Weapons => [0.17, 0.10],
            Self::Health => [0.17, 0.87], Self::Energy => [0.17, 0.92], Self::Score => [0.50, 0.10],
            Self::Target => [0.75, 0.63], Self::ShipSystems => [0.50, 0.23],
            Self::Magazine => MAGAZINE_ANCHOR, Self::Timer => TIMER_ANCHOR,
        }
    }
}

pub const MAGAZINE_ANCHOR: [f32; 2] = [0.87, 0.86];
pub const TIMER_ANCHOR: [f32; 2] = [0.50, 0.052];

pub fn draw_timer(ctx: &egui::Context, rect: Rect, layout: &Layout, secs: f32) {
    let secs = secs.max(0.0).ceil() as u32;
    preview_label(ctx, rect, layout, Element::Timer, TIMER_ANCHOR, &format!("{}:{:02}", secs / 60, secs % 60));
}

fn values(layout: &Layout, element: Element) -> [f32; 3] {
    let values = layout.get(element.key()).copied().unwrap_or(DEFAULT);
    std::array::from_fn(|i| {
        if values[i].is_finite() { values[i].clamp(RANGES[i].0, RANGES[i].1) } else { DEFAULT[i] }
    })
}

/// Scale around the visible bounds and keep the complete widget inside the canvas.
pub(crate) fn placement(layout: &Layout, element: Element, size: [f32; 2],
    center: [f32; 2], half: [f32; 2]) -> ([f32; 2], f32) {
    let [x, y, scale] = values(layout, element);
    if [x, y, scale] == DEFAULT {
        return (center, 1.0);
    }
    let scale = (0..2).fold(scale, |scale, i| scale.min(0.46 * size[i] / half[i]));
    let offset = [x, y];
    let center = std::array::from_fn(|i| {
        let margin = 0.03 * size[i] + half[i] * scale;
        (center[i] + offset[i] * size[i]).clamp(margin, size[i] - margin)
    });
    (center, scale)
}

pub struct Editor {
    pub layout: Layout,
    row: usize,
    element: usize,
    pub error: Option<String>,
}

impl Editor {
    pub fn new(layout: Layout) -> Self {
        Self { layout, row: 0, element: 0, error: None }
    }

    pub fn element(&self) -> Element {
        Element::ALL[self.element]
    }

    fn change_element(&mut self, step: isize) {
        self.element = (self.element as isize + step).rem_euclid(Element::ALL.len() as isize) as usize;
    }

    fn set_values(&mut self, values: [f32; 3]) {
        let key = self.element().key();
        if values == DEFAULT {
            self.layout.remove(key);
        } else {
            self.layout.insert(key.to_owned(), values);
        }
    }

    pub fn step(&mut self, input: MenuInput) -> bool {
        if input.up != input.down {
            self.row = (self.row as isize + if input.down { 1 } else { -1 }).rem_euclid(7) as usize;
        }
        if input.left != input.right {
            let step = if input.right { 1 } else { -1 };
            match self.row {
                0 => self.change_element(step),
                1..=3 => {
                    let i = self.row - 1;
                    let mut v = values(&self.layout, self.element());
                    v[i] = (((v[i] + step as f32 * 0.02) * 100.0).round() * 0.01)
                        .clamp(RANGES[i].0, RANGES[i].1);
                    self.set_values(v);
                }
                _ => {}
            }
        }
        if input.confirm {
            match self.row {
                0 => self.change_element(1),
                4 => self.set_values(DEFAULT),
                5 => self.layout.clear(),
                _ => {}
            }
        }
        input.back || input.confirm && self.row == 6
    }

    pub fn draw(&mut self, ctx: &egui::Context) -> (Rect, bool) {
        let screen = ctx.content_rect();
        let h = screen.height();
        let width = screen.width() * 0.36;
        let side = (screen.width() - width - 0.14 * h).min(0.84 * h).max(1.0);
        let preview = Rect::from_center_size(
            egui::pos2(screen.right() - (screen.width() - width) * 0.49, screen.center().y),
            Vec2::splat(side),
        );
        let font = |scale| egui::FontId::proportional(h * scale);
        let panel = egui::Area::new(egui::Id::new("vr_hud_layout_editor"))
            .movable(false)
            .fixed_pos(screen.min + Vec2::new(0.04 * h, 0.11 * h))
            .show(ctx, |ui| {
                egui::Frame::new().fill(Color32::from_rgb(19, 27, 38))
                    .inner_margin((0.023 * h) as i8).corner_radius(8.0)
                    .show(ui, |ui| {
                        ui.set_width((width - 0.046 * h).max(1.0));
                        ui.spacing_mut().item_spacing.y = h * 0.014;
                        ui.style_mut().override_font_id = Some(font(0.030));
                        ui.label(RichText::new("VR HUD Layout").font(font(0.042)).strong());
                        ui.horizontal(|ui| {
                            ui.label(if self.row == 0 { "›" } else { " " });
                            if ui.button("◀").clicked() { self.change_element(-1); }
                            ui.label(self.element().title());
                            if ui.button("▶").clicked() { self.change_element(1); }
                        });
                        let mut v = values(&self.layout, self.element()).map(|v| 100.0 * v);
                        let mut changed = false;
                        ui.spacing_mut().slider_width = width * 0.38;
                        for (i, label) in ["Horizontal", "Vertical", "Size"].into_iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(if self.row == i + 1 { "›" } else { " " });
                                let slider = egui::Slider::new(&mut v[i], 100.0 * RANGES[i].0..=100.0 * RANGES[i].1)
                                    .step_by(1.0).suffix("%").text(label);
                                let response = ui.add(slider);
                                if response.changed() { self.row = i + 1; changed = true; }
                            });
                        }
                        if changed { self.set_values(v.map(|v| v * 0.01)); }
                        let mut done = false;
                        for (row, label) in [(4, "Reset Element"), (5, "Reset All"), (6, "Done")] {
                            if ui.selectable_label(self.row == row, label).clicked() {
                                self.row = row;
                                done |= self.step(MenuInput { confirm: true, ..Default::default() });
                            }
                        }
                        ui.label(RichText::new("Stick ↑↓ Select  ·  ←→ Adjust  ·  A Activate  ·  B Done")
                            .font(font(0.020)).color(Color32::LIGHT_GRAY));
                        if let Some(error) = &self.error { ui.colored_label(Color32::LIGHT_RED, error); }
                        done
                    }).inner
            });
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("vr_hud_preview")));
        painter.rect_stroke(preview, 2.0, egui::Stroke::new(1.0_f32, Color32::GRAY), egui::StrokeKind::Inside);
        painter.text(preview.center_top() - Vec2::new(0.0, 0.008 * h), Align2::CENTER_BOTTOM,
            "HUD Preview", font(0.025), Color32::WHITE);
        (preview, panel.inner)
    }

    /// A representative position when the selected item is absent in this battle.
    pub fn draw_sample(&self, ctx: &egui::Context, rect: Rect) {
        let element = self.element();
        preview_label(ctx, rect, &self.layout, element, element.preview_anchor(), element.title());
    }
}

pub fn preview_label(ctx: &egui::Context, rect: Rect, layout: &Layout,
    element: Element, anchor: [f32; 2], text: &str) {
    use crate::typography::{egui_font, egui_units, menu_height, ITEM};
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("vr_hud_values")));
    let relative = menu_height([rect.width(), rect.height()])
        / menu_height([ctx.content_rect().width(), ctx.content_rect().height()]).max(1.0);
    let mut font = egui_font(ctx, &ITEM);
    font.size *= relative;
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE);
    let pad = egui_units(ctx, 3.0) * relative;
    let size = [rect.width(), rect.height()];
    let half = [galley.size().x * 0.5 + 3.0 * pad, galley.size().y * 0.5 + pad];
    let (center, scale) = placement(layout, element, size, [anchor[0] * size[0], anchor[1] * size[1]], half);
    let center = rect.min + Vec2::from(center);
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId { size: font.size * scale, ..font }, Color32::WHITE);
    let bounds = Rect::from_center_size(center, galley.size());
    painter.rect_filled(bounds.expand2(Vec2::new(3.0 * pad, pad) * scale), pad, Color32::from_black_alpha(180));
    painter.galley(bounds.min, galley, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_adjusts_individual_widgets_and_resets_them() {
        let mut editor = Editor::new(Layout::new());
        let input = |down, right, confirm| MenuInput { down, right, confirm, ..Default::default() };
        assert!(!editor.step(input(true, false, false)));
        assert!(!editor.step(input(false, true, false)));
        assert!(!editor.step(input(true, true, false)));
        assert!(!editor.step(input(true, true, false)));
        let [x, y, scale] = values(&editor.layout, Element::Map);
        assert!((x - 0.02).abs() < 1e-5 && (y - 0.02).abs() < 1e-5 && (scale - 1.02).abs() < 1e-5);
        assert_eq!(values(&editor.layout, Element::Feed), DEFAULT);
        editor.step(input(true, false, true));
        assert!(editor.layout.is_empty());
        assert!(!editor.step(input(true, false, true)));
        assert!(editor.step(input(true, false, true)));
    }

    #[test]
    fn widgets_at_the_limits_stay_inside_the_preview_canvas() {
        let mut layout = Layout::new();
        layout.insert("map".into(), [0.8, -0.8, 1.5]);
        let ([x, y], scale) = placement(&layout, Element::Map, [100.0; 2], [80.0, 20.0], [10.0; 2]);
        assert_eq!((x, y, scale), (82.0, 18.0, 1.5));
        let unchanged = placement(&layout, Element::Feed, [100.0; 2], [20.0; 2], [12.0; 2]);
        assert_eq!(unchanged, ([20.0; 2], 1.0));
    }

    #[test]
    fn editor_and_preview_share_the_same_frame() {
        let ctx = egui::Context::default();
        let mut editor = Editor::new(Layout::new());
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1920.0, 1080.0));
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let mut draw = |ctx: &egui::Context| {
            let (preview, done) = editor.draw(ctx);
            assert!(screen.contains_rect(preview) && preview.left() > screen.width() * 0.38);
            assert!(!done);
            editor.draw_sample(ctx, preview);
        };
        let _ = ctx.run(input.clone(), &mut draw);
        let out = ctx.run(input, draw);
        assert!(out.shapes.len() > 8, "the controls and preview render together");
    }
}
