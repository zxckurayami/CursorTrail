use crate::{
    Shared,
    engine::{Color, DrawCommand, Engine, Point},
    settings::Settings,
    ui_motion::{AnimationPreference, TabTransition},
};
use eframe::egui::{
    self, Align, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout,
    Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

#[cfg(test)]
#[path = "ui_tests.rs"]
mod tests;
#[path = "update_ui.rs"]
mod update_ui;
pub(crate) use update_ui::UpdatePanel;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Line,
    Effects,
    Profiles,
    Settings,
}
impl Page {
    fn key(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Effects => "effects",
            Self::Profiles => "profiles",
            Self::Settings => "settings_tab",
        }
    }
}
#[derive(Clone, Copy)]
struct Palette {
    canvas: Color32,
    sidebar: Color32,
    card: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    preview: Color32,
    field: Color32,
}
impl Palette {
    fn blended(t: f32) -> Self {
        let a = Self::new(false);
        let b = Self::new(true);
        let mix = |a: Color32, b: Color32| a.lerp_to_gamma(b, t);
        // Hide the native material's binary light/dark switch under a smooth
        // opaque midpoint, then restore the original glass on either side.
        let cover = 1.0 - (1.0 - 4.0 * t * (1.0 - t)).powi(2);
        let surface = |a, b| {
            let color = mix(a, b);
            if cover <= 0.0 {
                return color;
            }
            let [r, g, b, alpha] = color.to_srgba_unmultiplied();
            rgba(
                r,
                g,
                b,
                (alpha as f32 + (255 - alpha) as f32 * cover).round() as u8,
            )
        };
        Self {
            canvas: surface(a.canvas, b.canvas),
            sidebar: surface(a.sidebar, b.sidebar),
            card: mix(a.card, b.card),
            border: mix(a.border, b.border),
            text: mix(a.text, b.text),
            muted: mix(a.muted, b.muted),
            accent: mix(a.accent, b.accent),
            preview: mix(a.preview, b.preview),
            field: mix(a.field, b.field),
        }
    }

    fn new(dark: bool) -> Self {
        if dark {
            Self {
                canvas: rgba(25, 27, 30, 155),
                sidebar: rgba(20, 22, 25, 195),
                card: rgba(45, 47, 51, 175),
                border: Color32::from_white_alpha(24),
                text: Color32::from_rgb(241, 242, 244),
                muted: Color32::from_rgb(178, 183, 193),
                accent: Color32::from_rgb(133, 207, 238),
                preview: rgba(16, 18, 21, 195),
                field: rgba(23, 26, 30, 200),
            }
        } else {
            Self {
                canvas: rgba(247, 248, 250, 160),
                sidebar: rgba(239, 241, 245, 195),
                card: rgba(255, 255, 255, 175),
                border: Color32::from_black_alpha(22),
                text: Color32::from_rgb(28, 33, 40),
                muted: Color32::from_rgb(78, 86, 99),
                accent: Color32::from_rgb(20, 105, 151),
                preview: rgba(235, 239, 245, 195),
                field: rgba(241, 244, 248, 225),
            }
        }
    }
}
fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}
fn logo_size(scale: f32) -> u32 {
    let required = (32.0 * scale).round() as u32;
    [32, 40, 48, 56, 64, 72, 80, 96, 128, 192, 256]
        .into_iter()
        .find(|&n| n >= required)
        .unwrap_or(256)
}
fn logo_bytes(size: u32) -> &'static [u8] {
    match size {
        32 => include_bytes!("../assets/icons/32.png"),
        40 => include_bytes!("../assets/icons/40.png"),
        48 => include_bytes!("../assets/icons/48.png"),
        56 => include_bytes!("../assets/icons/56.png"),
        64 => include_bytes!("../assets/icons/64.png"),
        72 => include_bytes!("../assets/icons/72.png"),
        80 => include_bytes!("../assets/icons/80.png"),
        96 => include_bytes!("../assets/icons/96.png"),
        128 => include_bytes!("../assets/icons/128.png"),
        192 => include_bytes!("../assets/icons/192.png"),
        _ => include_bytes!("../assets/icons/256.png"),
    }
}

pub struct SettingsApp {
    shared: Arc<Mutex<Shared>>,
    path: PathBuf,
    draft: Settings,
    baseline: String,
    page: Page,
    tabs: TabTransition<Page>,
    animations: AnimationPreference,
    hwnd: isize,
    dark: bool,
    theme_blend: f32,
    theme_transition: Option<(f64, f32)>,
    backdrop_dark: bool,
    visible: bool,
    logo: Option<egui::TextureHandle>,
    flower: egui::TextureHandle,
    preview: Engine,
    commands: Vec<DrawCommand>,
    motion: crate::preview_motion::PreviewMotion,
    logo_pixels: u32,
    last_preview: Instant,
    profile_name: String,
    selected: Option<String>,
    delete_dialog: bool,
    autostart: bool,
    notice: Option<(String, bool, Instant)>,
    backdrop_pending: u8,
}
impl SettingsApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shared: Arc<Mutex<Shared>>,
        path: PathBuf,
    ) -> Self {
        install_fonts(&cc.egui_ctx);
        let mut draft = shared.lock().unwrap().settings.clone();
        if draft.theme_mode == "manual" {
            draft.theme_mode = if draft.dark_theme_enabled {
                "dark"
            } else {
                "light"
            }
            .into();
        }
        let dark = resolved_dark(&draft);
        draft.dark_theme_enabled = dark;
        let hwnd = cc
            .window_handle()
            .ok()
            .and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
                _ => None,
            })
            .unwrap_or_default();
        {
            let mut state = shared.lock().unwrap();
            state.ui_context = Some(cc.egui_ctx.clone());
            state.ui_hwnd = hwnd;
        }
        if hwnd != 0 {
            let _ = crate::platform::apply_backdrop(hwnd, dark);
        }
        let logo_pixels = logo_size(cc.egui_ctx.pixels_per_point());
        let logo = image::load_from_memory(logo_bytes(logo_pixels))
            .ok()
            .map(|i| {
                let i = i.into_rgba8();
                cc.egui_ctx.load_texture(
                    "logo",
                    egui::ColorImage::from_rgba_unmultiplied(
                        [i.width() as usize, i.height() as usize],
                        i.as_raw(),
                    ),
                    egui::TextureOptions::LINEAR,
                )
            });
        let now = Instant::now();
        let flower_image = image::load_from_memory(include_bytes!("../assets/sakura.png"))
            .expect("embedded sakura")
            .into_rgba8();
        let flower = cc.egui_ctx.load_texture(
            "sakura",
            egui::ColorImage::from_rgba_unmultiplied(
                [
                    flower_image.width() as usize,
                    flower_image.height() as usize,
                ],
                flower_image.as_raw(),
            ),
            egui::TextureOptions::LINEAR,
        );
        let app = Self {
            baseline: serialize(&draft),
            profile_name: draft.selected_profile.clone().unwrap_or_default(),
            selected: draft.selected_profile.clone(),
            draft,
            shared,
            path,
            page: Page::Line,
            tabs: TabTransition::new(Page::Line),
            animations: AnimationPreference::default(),
            hwnd,
            dark,
            theme_blend: if dark { 1.0 } else { 0.0 },
            theme_transition: None,
            backdrop_dark: dark,
            visible: std::env::args().any(|a| a == "--settings"),
            logo,
            flower,
            preview: Engine::new(),
            commands: Vec::with_capacity(4096),
            motion: Default::default(),
            logo_pixels,
            last_preview: now,
            delete_dialog: false,
            autostart: crate::platform::is_autostart_enabled(),
            notice: None,
            backdrop_pending: 2,
        };
        app.style(&cc.egui_ctx);
        app
    }
    fn style(&self, ctx: &egui::Context) {
        let t = self.theme_blend;
        let p = Palette::blended(t);
        let mut style = (*ctx.style()).clone();
        style.visuals = blended_visuals(t);
        style.visuals.override_text_color = Some(p.text);
        style.visuals.panel_fill = Color32::TRANSPARENT;
        style.visuals.window_fill =
            Color32::from_rgb(247, 248, 250).lerp_to_gamma(Color32::from_rgb(30, 32, 37), t);
        style.visuals.window_stroke = Stroke::new(1.0, p.border);
        style.visuals.selection.bg_fill = p.accent.gamma_multiply(0.25);
        style.visuals.selection.stroke = Stroke::new(1.0, p.accent);
        style.visuals.extreme_bg_color = p.field;
        style.visuals.widgets.inactive.bg_fill = p.field;
        style.visuals.widgets.inactive.weak_bg_fill = p.field;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
        style.visuals.widgets.hovered.bg_fill = p.card;
        style.visuals.widgets.hovered.weak_bg_fill = p.card;
        style.visuals.widgets.active.bg_fill = p.card;
        style.visuals.widgets.active.weak_bg_fill = p.card;
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.5, p.accent);
        style.visuals.widgets.active.bg_stroke = Stroke::new(2.0, p.accent);
        for widget in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
            &mut style.visuals.widgets.open,
            &mut style.visuals.widgets.noninteractive,
        ] {
            widget.corner_radius = egui::CornerRadius::same(12);
            widget.fg_stroke = Stroke::new(1.0, p.text);
        }
        style.visuals.window_corner_radius = egui::CornerRadius::same(20);
        style.visuals.menu_corner_radius = egui::CornerRadius::same(16);
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 8.0);
        style.spacing.interact_size = Vec2::new(36.0, 34.0);
        style.spacing.slider_width = 200.0;
        style.spacing.slider_rail_height = 4.0;
        style.visuals.slider_trailing_fill = true;
        style.animation_time = 0.14;
        for (text, size) in [
            (egui::TextStyle::Body, 15.0),
            (egui::TextStyle::Button, 15.0),
            (egui::TextStyle::Small, 12.0),
            (egui::TextStyle::Heading, 24.0),
        ] {
            style.text_styles.insert(text, FontId::proportional(size));
        }
        ctx.set_style(style);
    }
    fn notice(&mut self, text: String, error: bool) {
        self.notice = Some((text, error, Instant::now()));
    }
    fn apply(&mut self) {
        self.tabs.finish();
        // The legacy Profiles Apply action loads the selected saved tuple.
        if self.page == Page::Profiles {
            let Some(name) = self.selected.clone() else {
                return;
            };
            if let Err(error) = self.draft.load_profile(&name) {
                self.notice(error.to_string(), true);
                return;
            }
        }
        // Incomplete hexadecimal edits remain visible, rather than silently changing a color.
        if self
            .draft
            .gradient_colors
            .iter()
            .chain([&self.draft.glow_color, &self.draft.outline_color])
            .any(|c| crate::engine::parse_hex(c).is_none())
        {
            self.notice(tr(&self.draft.language, "invalid_color"), true);
            return;
        }
        if self.draft.theme_mode == "manual" {
            self.draft.theme_mode = if self.draft.dark_theme_enabled {
                "dark"
            } else {
                "light"
            }
            .into();
        }
        self.draft.validate();
        // Applying edits on the other tabs also updates the selected profile.
        if self.page != Page::Profiles
            && let Some(name) = self.selected.clone()
            && self.draft.profiles.contains_key(&name)
            && let Err(error) = self.draft.save_profile(&name)
        {
            self.notice(error.to_string(), true);
            return;
        }
        match self.draft.save(&self.path) {
            Ok(()) => {
                let mut state = self.shared.lock().unwrap();
                state.settings = self.draft.clone();
                state.revision = state.revision.wrapping_add(1);
                drop(state);
                self.baseline = serialize(&self.draft);
                self.notice(tr(&self.draft.language, "applied"), false);
            }
            Err(e) => self.notice(e.to_string(), true),
        }
    }
    fn hide(&mut self, ctx: &egui::Context) {
        self.visible = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    fn titlebar(&mut self, ctx: &egui::Context, p: Palette) {
        egui::TopBottomPanel::top("title")
            .exact_height(44.0)
            .frame(
                Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(Margin::symmetric(16, 6)),
            )
            .show(ctx, |ui| {
                let drag = ui.interact(
                    Rect::from_min_max(
                        ui.max_rect().min,
                        ui.max_rect().max - Vec2::new(140.0, 0.0),
                    ),
                    ui.id().with("drag"),
                    Sense::click_and_drag(),
                );
                if drag.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag.double_clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(
                        !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
                    ));
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Cursor Trail").size(13.0).color(p.muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new("×")
                                    .frame(false)
                                    .min_size(Vec2::new(36.0, 30.0)),
                            )
                            .on_hover_text(tr(&self.draft.language, "close_hint"))
                            .clicked()
                        {
                            self.hide(ctx);
                        }
                        if ui
                            .add(
                                egui::Button::new("□")
                                    .frame(false)
                                    .min_size(Vec2::new(36.0, 30.0)),
                            )
                            .on_hover_text(tr(&self.draft.language, "maximize"))
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(
                                !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
                            ));
                        }
                        if ui
                            .add(
                                egui::Button::new("−")
                                    .frame(false)
                                    .min_size(Vec2::new(36.0, 30.0)),
                            )
                            .on_hover_text(tr(&self.draft.language, "minimize"))
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    });
                });
            });
    }
    fn sidebar(&mut self, ctx: &egui::Context, p: Palette) {
        let animate = self.animations.enabled();
        egui::SidePanel::left("sidebar")
            .exact_width(188.0)
            .resizable(false)
            .frame(Frame::new().fill(p.sidebar).inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if let Some(logo) = &self.logo {
                        ui.add(egui::Image::new((logo.id(), Vec2::splat(32.0))));
                    }
                    ui.label(RichText::new("Cursor Trail").size(17.0).strong());
                });
                ui.add_space(32.0);
                for page in [Page::Line, Page::Effects, Page::Profiles, Page::Settings] {
                    let selected = self.page == page;
                    let selection = ctx.animate_bool_with_time_and_easing(
                        egui::Id::new(("tab-selection", page.key())),
                        selected,
                        if animate { 0.2 } else { 0.0 },
                        |t| crate::ui_motion::ease(t as f64),
                    );
                    let label = tr(&self.draft.language, page.key());
                    let (rect, response) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            selected,
                            &label,
                        )
                    });
                    if selection > 0.0 || response.hovered() || response.has_focus() {
                        ui.painter().rect_filled(
                            rect,
                            12.0,
                            if selection > 0.0 {
                                p.accent.gamma_multiply(0.14 * selection)
                            } else {
                                p.card
                            },
                        );
                    }
                    if response.has_focus() {
                        ui.painter().rect_stroke(
                            rect,
                            12.0,
                            Stroke::new(1.5, p.accent),
                            StrokeKind::Inside,
                        );
                    }
                    if selection > 0.0 {
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                rect.min + Vec2::new(0.0, 12.0),
                                Vec2::new(3.0, 20.0),
                            ),
                            2.0,
                            p.accent.gamma_multiply(selection),
                        );
                    }
                    icon(
                        ui.painter(),
                        rect.min + Vec2::new(24.0, 22.0),
                        page,
                        if selected { p.text } else { p.muted },
                    );
                    ui.painter().text(
                        rect.min + Vec2::new(46.0, 22.0),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(15.0),
                        if selected { p.text } else { p.muted },
                    );
                    if response.clicked() {
                        self.page = page;
                        self.tabs.select(page, ctx.input(|i| i.time), animate);
                    }
                    response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    ui.add_space(4.0);
                }
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.label(
                        RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                            .small()
                            .color(p.muted),
                    );
                    ui.label(RichText::new("by zxckurayami").small().color(p.muted));
                });
            });
    }
    fn footer(&mut self, ctx: &egui::Context, p: Palette) {
        egui::TopBottomPanel::bottom("footer")
            .exact_height(64.0)
            .frame(
                Frame::new()
                    .fill(p.canvas)
                    .inner_margin(Margin::symmetric(24, 12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let status = if let Some((t, error, at)) = &self.notice {
                        if *error || at.elapsed() < Duration::from_secs(8) {
                            Some((t.clone(), *error))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let (text, error) = status.unwrap_or_else(|| {
                        (
                            tr(
                                &self.draft.language,
                                if serialize(&self.draft) != self.baseline {
                                    "unsaved"
                                } else {
                                    "up_to_date"
                                },
                            ),
                            false,
                        )
                    });
                    let available = (ui.available_width() - 155.0).max(80.0);
                    ui.add_sized(
                        [available, 36.0],
                        egui::Label::new(RichText::new(&text).size(12.0).color(if error {
                            Color32::from_rgb(230, 117, 117)
                        } else {
                            p.muted
                        }))
                        .truncate(),
                    )
                    .on_hover_text(text);
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(tr(&self.draft.language, "apply")).color(
                                    Color32::WHITE.lerp_to_gamma(
                                        Color32::from_rgb(20, 29, 43),
                                        self.theme_blend,
                                    ),
                                ),
                            )
                            .fill(p.accent)
                            .corner_radius(12)
                            .min_size(Vec2::new(136.0, 36.0)),
                        )
                        .clicked()
                    {
                        self.apply();
                    }
                });
            });
    }
    fn preview(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: Palette) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr(&self.draft.language, "preview")).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(tr(&self.draft.language, "preview_hint"))
                        .small()
                        .color(p.muted),
                );
            });
        });
        let height = if ui.available_height() < 360.0 {
            100.0
        } else {
            112.0
        };
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        ui.painter().rect_filled(rect, 20.0, p.preview);
        ui.painter()
            .rect_stroke(rect, 20.0, Stroke::new(1.0, p.border), StrokeKind::Inside);
        // The inner clip keeps even wide glow and Sakura out of rounded corners.
        let painter = ui.painter_at(rect.shrink(8.0));
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_preview)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_preview = now;
        let (local, resized) = self.motion.advance(rect.size(), dt);
        if resized {
            self.preview = Engine::new();
        }
        self.preview.tick(
            Point {
                x: local.x,
                y: local.y,
            },
            dt,
            &self.draft,
        );
        self.preview.draw_commands(&self.draft, &mut self.commands);
        for c in &self.commands {
            match c {
                DrawCommand::Line {
                    from,
                    to,
                    width,
                    color,
                } => {
                    let a = rect.min + Vec2::new(from.x, from.y);
                    let b = rect.min + Vec2::new(to.x, to.y);
                    let color = egui_color(*color);
                    painter.line_segment([a, b], Stroke::new(*width, color));
                    painter.circle_filled(a, *width * 0.5, color);
                }
                DrawCommand::Rect {
                    center,
                    size,
                    color,
                } => {
                    painter.rect_filled(
                        Rect::from_center_size(
                            rect.min + Vec2::new(center.x, center.y),
                            Vec2::splat(*size),
                        ),
                        0.0,
                        egui_color(*color),
                    );
                }
                DrawCommand::Flower {
                    center,
                    size,
                    rotation,
                    color,
                } => {
                    let p = rect.min + Vec2::new(center.x, center.y);
                    let mut mesh = egui::Mesh::with_texture(self.flower.id());
                    mesh.add_rect_with_uv(
                        Rect::from_center_size(p, Vec2::splat(*size)),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::from_white_alpha((color.a * 255.0) as u8),
                    );
                    let (sin, cos) = rotation.sin_cos();
                    for vertex in &mut mesh.vertices {
                        let v = vertex.pos - p;
                        vertex.pos = p + Vec2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos);
                    }
                    painter.add(egui::Shape::mesh(mesh));
                }
            }
        }
        painter.circle_filled(rect.min + local, 2.5, p.text);
        ui.add_space(12.0);
        ctx.request_repaint_after(Duration::from_millis(16));
    }
    fn line(&mut self, ui: &mut egui::Ui, p: Palette) {
        let lang = self.draft.language.clone();
        card(ui, p, |ui| {
            row(ui, &tr(&lang, "trail_length"), |ui| {
                slider(ui, &mut self.draft.trail_length, 1..=512, "", p);
            });
            row(ui, &tr(&lang, "trail_width"), |ui| {
                slider(ui, &mut self.draft.trail_width, 0.5..=128.0, " px", p);
            });
            row(ui, &tr(&lang, "opacity"), |ui| {
                slider(ui, &mut self.draft.alpha, 0..=255, "", p);
            });
            toggle(
                ui,
                &mut self.draft.fade_enabled,
                &tr(&lang, "smooth_fade"),
                p,
            );
        });
        ui.add_space(8.0);
        card(ui, p, |ui| {
            ui.label(RichText::new(tr(&lang, "gradient")).strong());
            let count = self.draft.gradient_colors.len();
            let mut action = None;
            for (i, c) in self.draft.gradient_colors.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{}", i + 1)).small().color(p.muted));
                    color_editor(ui, c);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(count > 1, egui::Button::new("×"))
                            .on_hover_text(tr(&lang, "remove_color"))
                            .clicked()
                        {
                            action = Some((i, 0));
                        }
                        if ui
                            .add_enabled(i + 1 < count, egui::Button::new("↓"))
                            .on_hover_text(tr(&lang, "move_down"))
                            .clicked()
                        {
                            action = Some((i, 1));
                        }
                        if ui
                            .add_enabled(i > 0, egui::Button::new("↑"))
                            .on_hover_text(tr(&lang, "move_up"))
                            .clicked()
                        {
                            action = Some((i, -1));
                        }
                    });
                });
            }
            if let Some((i, d)) = action {
                match d {
                    -1 => self.draft.gradient_colors.swap(i, i - 1),
                    1 => self.draft.gradient_colors.swap(i, i + 1),
                    _ => {
                        self.draft.gradient_colors.remove(i);
                    }
                }
            }
            if ui
                .add_enabled(count < 64, egui::Button::new(tr(&lang, "add_color")))
                .clicked()
            {
                self.draft.gradient_colors.push("#ffffff".into());
            }
        });
    }
    fn effects(&mut self, ui: &mut egui::Ui, p: Palette) {
        let lang = self.draft.language.clone();
        card(ui, p, |ui| {
            toggle(ui, &mut self.draft.glow_enabled, &tr(&lang, "glow"), p);
            ui.add_enabled_ui(self.draft.glow_enabled, |ui| {
                ui.horizontal(|ui| {
                    color_editor(ui, &mut self.draft.glow_color);
                });
            });
            ui.separator();
            toggle(
                ui,
                &mut self.draft.outline_enabled,
                &tr(&lang, "outline"),
                p,
            );
            ui.add_enabled_ui(self.draft.outline_enabled, |ui| {
                ui.horizontal(|ui| {
                    color_editor(ui, &mut self.draft.outline_color);
                });
            });
        });
        ui.add_space(8.0);
        card(ui, p, |ui| {
            toggle(
                ui,
                &mut self.draft.rgb_trail_enabled,
                &tr(&lang, "rgb_trail"),
                p,
            );
            toggle(
                ui,
                &mut self.draft.sakura_trail_enabled,
                &tr(&lang, "sakura_trail"),
                p,
            );
            toggle(
                ui,
                &mut self.draft.pixel_trail_enabled,
                &tr(&lang, "pixel_trail"),
                p,
            );
        });
    }
    fn profiles(&mut self, ui: &mut egui::Ui, p: Palette) {
        let lang = self.draft.language.clone();
        card(ui, p, |ui| {
            let names: Vec<_> = self.draft.profiles.keys().cloned().collect();
            if names.is_empty() {
                ui.label(tr(&lang, "(no_profiles)"));
            }
            for n in names {
                if ui
                    .add_sized(
                        [ui.available_width(), 36.0],
                        egui::Button::selectable(self.selected.as_ref() == Some(&n), &n),
                    )
                    .clicked()
                {
                    self.selected = Some(n.clone());
                    self.profile_name = n;
                }
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.selected.is_some(),
                        egui::Button::new(tr(&lang, "load_profile")),
                    )
                    .clicked()
                    && let Some(n) = self.selected.clone()
                {
                    match self.draft.load_profile(&n) {
                        Ok(()) => self.notice(tr(&lang, "profile_loaded"), false),
                        Err(e) => self.notice(e.to_string(), true),
                    }
                }
                if ui
                    .add_enabled(
                        self.selected.is_some(),
                        egui::Button::new(tr(&lang, "delete_profile")),
                    )
                    .clicked()
                {
                    self.delete_dialog = true;
                }
            });
        });
        ui.add_space(8.0);
        card(ui, p, |ui| {
            ui.label(tr(&lang, "profile_name"));
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.profile_name)
                    .margin(Vec2::new(12.0, 8.0))
                    .desired_width(f32::INFINITY)
                    .char_limit(128),
            );
            let enter =
                ui.is_enabled() && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui
                .add_enabled(
                    !self.profile_name.trim().is_empty(),
                    egui::Button::new(tr(&lang, "save_profile")),
                )
                .clicked()
                || enter
            {
                let n = self.profile_name.trim().to_owned();
                match self.draft.save_profile(&n) {
                    Ok(()) => {
                        self.selected = Some(n);
                        self.persist_profiles();
                    }
                    Err(e) => self.notice(e.to_string(), true),
                }
            }
        });
    }
    fn persist_profiles(&mut self) {
        let result = (|| -> anyhow::Result<()> {
            let mut state = self.shared.lock().unwrap();
            let mut current = state.settings.clone();
            current.profiles = self.draft.profiles.clone();
            current.selected_profile = self.draft.selected_profile.clone();
            current.save(&self.path)?;
            state.settings.profiles = current.profiles;
            state.settings.selected_profile = current.selected_profile;
            Ok(())
        })();
        match result {
            Ok(()) => self.notice(tr(&self.draft.language, "profile_saved"), false),
            Err(e) => self.notice(e.to_string(), true),
        }
    }
    fn settings(&mut self, ui: &mut egui::Ui, p: Palette) {
        let lang = self.draft.language.clone();
        card(ui, p, |ui| {
            row(ui, &tr(&lang, "language"), |ui| {
                egui::ComboBox::from_id_salt("language")
                    .width(160.0)
                    .selected_text(language_name(&self.draft.language))
                    .show_ui(ui, |ui| {
                        for (code, label) in [
                            ("ru", "Русский"),
                            ("en", "English"),
                            ("zh", "简体中文"),
                            ("ja", "日本語"),
                        ] {
                            ui.selectable_value(&mut self.draft.language, code.into(), label);
                        }
                    });
            });
            row(ui, &tr(&lang, "theme"), |ui| {
                egui::ComboBox::from_id_salt("theme")
                    .width(160.0)
                    .selected_text(tr(&lang, &self.draft.theme_mode))
                    .show_ui(ui, |ui| {
                        for mode in ["system", "light", "dark"] {
                            ui.selectable_value(
                                &mut self.draft.theme_mode,
                                mode.into(),
                                tr(&lang, mode),
                            );
                        }
                    });
            });
        });
        ui.add_space(8.0);
        let dirty = serialize(&self.draft) != self.baseline;
        self.shared
            .lock()
            .unwrap()
            .updates
            .show(ui, p, &lang, dirty);
        ui.add_space(8.0);
        card(ui, p, |ui| {
            let before = self.autostart;
            if toggle(ui, &mut self.autostart, &tr(&lang, "autostart"), p).changed()
                && let Err(e) = crate::platform::set_autostart(self.autostart)
            {
                self.autostart = before;
                self.notice(e.to_string(), true);
            }
            ui.label(RichText::new(tr(&lang, "tray_hint")).small().color(p.muted));
        });
    }
    fn confirm_delete(&mut self, ctx: &egui::Context) {
        if !self.delete_dialog {
            return;
        }
        let lang = self.draft.language.clone();
        let name = self.selected.clone().unwrap_or_default();
        let mut delete = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::new("delete_profile")).show(ctx, |ui| {
            ui.set_min_width(300.0);
            ui.heading(tr(&lang, "delete_profile"));
            ui.label(format!("«{name}»?"));
            ui.horizontal(|ui| {
                delete = ui.button(tr(&lang, "delete_profile")).clicked();
                cancel = ui.button(tr(&lang, "cancel")).clicked();
            });
        });
        if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.delete_dialog = false;
        }
        if delete {
            self.delete_dialog = false;
            match self.draft.delete_profile(&name) {
                Ok(()) => {
                    self.selected = None;
                    self.profile_name.clear();
                    self.persist_profiles();
                }
                Err(e) => self.notice(e.to_string(), true),
            }
        }
    }
}
impl eframe::App for SettingsApp {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let (quit, open, error) = {
            let mut s = self.shared.lock().unwrap();
            s.poll_updates();
            let o = s.open_settings;
            s.open_settings = false;
            (s.quit, o, s.error.take())
        };
        if quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if let Some(e) = error {
            self.notice(e, true);
        }
        if open {
            self.backdrop_pending = 2;
            self.visible = true;
            self.last_preview = Instant::now();
            self.autostart = crate::platform::is_autostart_enabled();
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.hide(ctx);
        }
        ctx.request_repaint_after(Duration::from_millis(150));
        if !self.visible {
            return;
        }
        if self.draft.theme_mode == "manual" {
            self.draft.theme_mode = if self.draft.dark_theme_enabled {
                "dark"
            } else {
                "light"
            }
            .into();
        }
        let dark = resolved_dark(&self.draft);
        let now = ctx.input(|input| input.time);
        let animate = self.animations.enabled();
        if self.dark != dark {
            self.dark = dark;
            self.draft.dark_theme_enabled = dark;
            self.theme_transition = Some((now, self.theme_blend));
        }
        let target = if dark { 1.0 } else { 0.0 };
        let blend = match self.theme_transition {
            Some((started, from)) if animate && now < started + 0.64 => {
                ctx.request_repaint();
                let eased = crate::ui_motion::ease((now - started) / 0.64);
                from + (target - from) * eased
            }
            _ => {
                self.theme_transition = None;
                target
            }
        };
        if self.theme_blend != blend {
            self.theme_blend = blend;
            self.style(ctx);
        }
        let backdrop_dark = blend >= 0.5;
        if self.backdrop_dark != backdrop_dark {
            self.backdrop_dark = backdrop_dark;
            if self.hwnd != 0 {
                let _ = crate::platform::apply_backdrop(self.hwnd, backdrop_dark);
            }
            self.backdrop_pending = 0;
        }
        let p = Palette::blended(blend);
        let pixels = logo_size(ctx.pixels_per_point());
        if pixels != self.logo_pixels {
            self.logo_pixels = pixels;
            let i = image::load_from_memory(logo_bytes(pixels))
                .expect("embedded logo")
                .into_rgba8();
            self.logo = Some(ctx.load_texture(
                "logo",
                egui::ColorImage::from_rgba_unmultiplied(
                    [i.width() as usize, i.height() as usize],
                    i.as_raw(),
                ),
                egui::TextureOptions::LINEAR,
            ));
            crate::platform::set_window_icons(self.hwnd);
        }
        self.titlebar(ctx, p);
        self.footer(ctx, p);
        self.sidebar(ctx, p);
        let tab = self.tabs.frame(now, animate);
        if tab.active {
            ctx.request_repaint();
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.canvas)
                    .inner_margin(Margin::symmetric(24, 16)),
            )
            .show(ctx, |ui| {
                ui.scope(|ui| {
                    ui.set_opacity(tab.opacity);
                    ui.heading(tr(&self.draft.language, tab.page.key()));
                });
                ui.add_space(8.0);
                self.preview(ui, ctx, p);
                let viewport = ui.available_rect_before_wrap();
                // Move paint and hitboxes together, clipping to a stable viewport.
                // The preview is outside this child, so it advances only once per frame.
                let mut content = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("tab-content")
                        .max_rect(viewport.translate(Vec2::new(0.0, tab.offset_y))),
                );
                content.set_clip_rect(viewport.intersect(ui.clip_rect()));
                if !tab.interactive {
                    content.disable();
                }
                // Replace disable()'s page-wide dimming, while preserving the
                // normal disabled appearance of individual settings controls.
                content.set_opacity(tab.opacity);
                egui::ScrollArea::vertical()
                    .id_salt(tab.page.key())
                    .auto_shrink([false, false])
                    .show(&mut content, |ui| {
                        match tab.page {
                            Page::Line => self.line(ui, p),
                            Page::Effects => self.effects(ui, p),
                            Page::Profiles => self.profiles(ui, p),
                            Page::Settings => self.settings(ui, p),
                        }
                        ui.add_space(8.0);
                    });
            });
        self.confirm_delete(ctx);
        if self.shared.lock().unwrap().updates.is_launching() {
            egui::Modal::new(egui::Id::new("restart-for-update")).show(ctx, |ui| {
                ui.heading(tr(&self.draft.language, "update_restarting"));
            });
        }
        if self.backdrop_pending > 0 {
            self.backdrop_pending -= 1;
            if self.backdrop_pending == 0 {
                let _ = crate::platform::apply_backdrop(self.hwnd, self.backdrop_dark);
            }
            ctx.request_repaint();
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.apply();
        }
        // Frameless native resizing, including corner handles.
        if !ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            let rect = ctx.content_rect();
            let corner = Rect::from_min_max(rect.max - Vec2::splat(24.0), rect.max);
            let id = egui::Id::new("resize");
            egui::Area::new(id).fixed_pos(corner.min).show(ctx, |ui| {
                let (_, r) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::drag());
                if r.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                }
                if r.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(
                        egui::ResizeDirection::SouthEast,
                    ));
                }
            });
        }
    }
}
fn serialize(s: &Settings) -> String {
    let mut snapshot = serde_json::to_value(s).unwrap_or_default();
    if s.theme_mode == "system"
        && let Some(fields) = snapshot.as_object_mut()
    {
        fields.remove("dark_theme_enabled");
    }
    snapshot.to_string()
}

fn blended_visuals(t: f32) -> egui::Visuals {
    let light = egui::Visuals::light();
    let dark = egui::Visuals::dark();
    let mut visuals = if t < 0.5 { light.clone() } else { dark.clone() };
    let mix = |a: Color32, b: Color32| a.lerp_to_gamma(b, t);
    visuals.hyperlink_color = mix(light.hyperlink_color, dark.hyperlink_color);
    visuals.faint_bg_color = mix(light.faint_bg_color, dark.faint_bg_color);
    visuals.code_bg_color = mix(light.code_bg_color, dark.code_bg_color);
    visuals.warn_fg_color = mix(light.warn_fg_color, dark.warn_fg_color);
    visuals.error_fg_color = mix(light.error_fg_color, dark.error_fg_color);
    visuals.window_shadow.color = mix(light.window_shadow.color, dark.window_shadow.color);
    visuals.popup_shadow.color = mix(light.popup_shadow.color, dark.popup_shadow.color);
    visuals.text_cursor.stroke.color = mix(
        light.text_cursor.stroke.color,
        dark.text_cursor.stroke.color,
    );
    for (out, a, b) in [
        (
            &mut visuals.widgets.noninteractive,
            light.widgets.noninteractive,
            dark.widgets.noninteractive,
        ),
        (
            &mut visuals.widgets.inactive,
            light.widgets.inactive,
            dark.widgets.inactive,
        ),
        (
            &mut visuals.widgets.hovered,
            light.widgets.hovered,
            dark.widgets.hovered,
        ),
        (
            &mut visuals.widgets.active,
            light.widgets.active,
            dark.widgets.active,
        ),
        (
            &mut visuals.widgets.open,
            light.widgets.open,
            dark.widgets.open,
        ),
    ] {
        out.bg_fill = mix(a.bg_fill, b.bg_fill);
        out.weak_bg_fill = mix(a.weak_bg_fill, b.weak_bg_fill);
        out.bg_stroke.color = mix(a.bg_stroke.color, b.bg_stroke.color);
        out.fg_stroke.color = mix(a.fg_stroke.color, b.fg_stroke.color);
    }
    visuals
}
fn resolved_dark(s: &Settings) -> bool {
    match s.theme_mode.as_str() {
        "light" => false,
        "dark" => true,
        "system" => crate::platform::system_dark(),
        _ => s.dark_theme_enabled,
    }
}
fn card(ui: &mut egui::Ui, p: Palette, f: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(20)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            f(ui);
        });
}
fn row(ui: &mut egui::Ui, label: &str, f: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let w = (ui.available_width() * 0.36).clamp(110.0, 220.0);
        ui.allocate_ui_with_layout(
            Vec2::new(w, 32.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_width(w);
                ui.label(label);
            },
        );
        f(ui);
    });
}
fn toggle(ui: &mut egui::Ui, value: &mut bool, label: &str, p: Palette) -> egui::Response {
    let (rect, mut response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, label)
    });
    let t = ui.ctx().animate_bool_responsive(response.id, *value);
    let track = Rect::from_center_size(
        Pos2::new(rect.right() - 22.0, rect.center().y),
        Vec2::new(44.0, 24.0),
    );
    let painter = ui.painter();
    painter.text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(15.0),
        p.text,
    );
    painter.rect_filled(
        track,
        12.0,
        if *value {
            p.accent
        } else {
            p.muted.gamma_multiply(0.28)
        },
    );
    painter.circle_filled(
        Pos2::new(track.left() + 12.0 + t * 20.0, track.center().y),
        9.0,
        Color32::WHITE,
    );
    if response.has_focus() {
        painter.rect_stroke(
            track.expand(3.0),
            15.0,
            Stroke::new(1.5, p.accent),
            StrokeKind::Inside,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
fn slider<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    suffix: &str,
    p: Palette,
) {
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.y = 24.0;
            ui.spacing_mut().slider_width = (ui.available_width() - 92.0).max(88.0);
            let visuals = ui.visuals_mut();
            // Keep egui's keyboard, drag and accessibility behavior; paint the same
            // quiet rail and white thumb in both themes.
            for widget in [
                &mut visuals.widgets.inactive,
                &mut visuals.widgets.hovered,
                &mut visuals.widgets.active,
            ] {
                widget.bg_fill = Color32::TRANSPARENT;
                widget.fg_stroke = Stroke::NONE;
            }
            visuals.selection.bg_fill = Color32::TRANSPARENT;
            ui.add(
                egui::Slider::new(value, range.clone())
                    .show_value(false)
                    .handle_shape(egui::style::HandleShape::Circle),
            )
        })
        .inner;
    let rect = response.rect;
    let radius = rect.height() / 2.5;
    let left = rect.left() + radius;
    let right = rect.right() - radius;
    let t = ((value.to_f64() - range.start().to_f64())
        / (range.end().to_f64() - range.start().to_f64()))
    .clamp(0.0, 1.0) as f32;
    let center = Pos2::new(egui::lerp(left..=right, t), rect.center().y);
    let rail = Rect::from_min_max(
        Pos2::new(left, center.y - 2.0),
        Pos2::new(right, center.y + 2.0),
    );
    ui.painter()
        .rect_filled(rail, 2.0, p.muted.gamma_multiply(0.25));
    ui.painter().rect_filled(
        Rect::from_min_max(rail.min, Pos2::new(center.x, rail.bottom())),
        2.0,
        p.accent,
    );
    ui.painter().circle(
        center,
        radius,
        Color32::from_rgb(250, 251, 252),
        Stroke::new(1.0, p.border),
    );
    if response.has_focus() {
        ui.painter()
            .circle_stroke(center, radius + 3.0, Stroke::new(1.5, p.accent));
    }
    ui.add_sized(
        [76.0, 32.0],
        egui::DragValue::new(value).range(range).suffix(suffix),
    );
}
fn color_editor(ui: &mut egui::Ui, value: &mut String) {
    let mut rgb = crate::engine::parse_hex(value)
        .map(|c| {
            [
                (c.r * 255.0) as u8,
                (c.g * 255.0) as u8,
                (c.b * 255.0) as u8,
            ]
        })
        .unwrap_or([128, 128, 128]);
    let mut color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let response = ui.add(
        egui::Button::new("")
            .fill(color)
            .corner_radius(10)
            .min_size(Vec2::splat(34.0)),
    );
    response.widget_info(|| egui::WidgetInfo::new(egui::WidgetType::ColorButton));
    let mut changed = false;
    egui::Popup::menu(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            changed = egui::color_picker::color_picker_color32(
                ui,
                &mut color,
                egui::color_picker::Alpha::Opaque,
            );
        });
    if changed {
        rgb = [color.r(), color.g(), color.b()];
        *value = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
    }
    let invalid = crate::engine::parse_hex(value).is_none();
    ui.scope(|ui| {
        if invalid {
            ui.visuals_mut().override_text_color = Some(Color32::from_rgb(229, 120, 120));
        }
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(86.0)
                .margin(Vec2::new(12.0, 7.0))
                .char_limit(7),
        );
    });
}
fn egui_color(c: Color) -> Color32 {
    rgba(
        (c.r * 255.0) as u8,
        (c.g * 255.0) as u8,
        (c.b * 255.0) as u8,
        (c.a * 255.0) as u8,
    )
}
fn icon(p: &egui::Painter, c: Pos2, page: Page, color: Color32) {
    let s = Stroke::new(1.6, color);
    match page {
        Page::Line => {
            p.add(egui::Shape::line(
                vec![
                    c + Vec2::new(-8.0, 4.0),
                    c + Vec2::new(-3.0, -3.0),
                    c + Vec2::new(2.0, 3.0),
                    c + Vec2::new(8.0, -5.0),
                ],
                s,
            ));
        }
        Page::Effects => {
            for i in 0..4 {
                let d = Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4) * 8.0;
                p.line_segment([c - d, c + d], s);
            }
        }
        Page::Profiles => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::new(15.0, 17.0)),
                3.0,
                s,
                StrokeKind::Inside,
            );
            for y in [-3.0, 2.0] {
                p.line_segment([c + Vec2::new(-4.0, y), c + Vec2::new(4.0, y)], s);
            }
        }
        Page::Settings => {
            p.circle_stroke(c, 6.0, s);
            p.circle_stroke(c, 2.0, s);
            for i in 0..8 {
                let d = Vec2::angled(i as f32 * std::f32::consts::TAU / 8.0);
                p.line_segment([c + d * 6.0, c + d * 9.0], s);
            }
        }
    }
}
fn install_fonts(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let root = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    for (name, candidates) in [
        ("interface", &["segoeui.ttf"][..]),
        ("cjk", &["msyh.ttc", "YuGothR.ttc", "meiryo.ttc"][..]),
    ] {
        for file in candidates {
            if let Ok(bytes) = std::fs::read(root.join("Fonts").join(file)) {
                f.font_data
                    .insert(name.into(), Arc::new(FontData::from_owned(bytes)));
                let family = f.families.entry(FontFamily::Proportional).or_default();
                if name == "interface" {
                    family.insert(0, name.into());
                } else {
                    family.push(name.into());
                }
                break;
            }
        }
    }
    ctx.set_fonts(f);
}
fn language_name(lang: &str) -> &str {
    match lang {
        "ru" => "Русский",
        "zh" => "简体中文",
        "ja" => "日本語",
        _ => "English",
    }
}
fn tr(lang: &str, key: &str) -> String {
    static EXISTING: OnceLock<serde_json::Value> = OnceLock::new();
    let json = EXISTING
        .get_or_init(|| serde_json::from_str(include_str!("../localization.json")).unwrap());
    if let Some(s) = json[lang][key].as_str() {
        return s.into();
    }
    let words: &[(&str, [&str; 4])] = &[
        (
            "preview",
            [
                "Предпросмотр",
                "Live preview",
                "实时预览",
                "ライブプレビュー",
            ],
        ),
        (
            "preview_hint",
            [
                "Изменения видны сразу",
                "Changes appear instantly",
                "即时预览更改",
                "変更をすぐにプレビュー",
            ],
        ),
        (
            "opacity",
            ["Непрозрачность", "Opacity", "不透明度", "不透明度"],
        ),
        (
            "applied",
            [
                "Настройки применены",
                "Settings applied",
                "设置已应用",
                "設定を適用しました",
            ],
        ),
        (
            "unsaved",
            [
                "Есть неприменённые изменения",
                "Unapplied changes",
                "有未应用的更改",
                "未適用の変更があります",
            ],
        ),
        (
            "up_to_date",
            [
                "Все изменения применены",
                "All changes applied",
                "所有更改均已应用",
                "すべての変更を適用済み",
            ],
        ),
        (
            "invalid_color",
            [
                "Введите цвет в формате #RRGGBB",
                "Enter a color as #RRGGBB",
                "请输入 #RRGGBB 格式的颜色",
                "#RRGGBB 形式で色を入力してください",
            ],
        ),
        (
            "add_color",
            ["Добавить цвет", "Add color", "添加颜色", "色を追加"],
        ),
        (
            "remove_color",
            ["Удалить цвет", "Remove color", "删除颜色", "色を削除"],
        ),
        (
            "move_up",
            ["Переместить выше", "Move earlier", "上移", "上に移動"],
        ),
        (
            "move_down",
            ["Переместить ниже", "Move later", "下移", "下に移動"],
        ),
        (
            "profile_loaded",
            [
                "Профиль загружен. Нажмите «Применить»",
                "Profile loaded. Apply to use it",
                "配置已加载，请应用更改",
                "読み込みました。「適用」で反映します",
            ],
        ),
        (
            "profile_saved",
            [
                "Профиль сохранён",
                "Profile saved",
                "配置已保存",
                "保存しました",
            ],
        ),
        (
            "system",
            [
                "Как в Windows",
                "Follow Windows",
                "跟随 Windows",
                "Windows に合わせる",
            ],
        ),
        ("light", ["Светлая", "Light", "浅色", "ライト"]),
        ("dark", ["Тёмная", "Dark", "深色", "ダーク"]),
        ("cancel", ["Отмена", "Cancel", "取消", "キャンセル"]),
        (
            "tray_hint",
            [
                "Закрытие окна оставляет след работать. Настройки доступны в трее.",
                "Closing this window keeps the trail running. Reopen settings from the system tray.",
                "关闭此窗口后轨迹仍会运行，可从系统托盘打开设置。",
                "閉じても軌跡は動作します。設定はトレイから開けます。",
            ],
        ),
        (
            "close_hint",
            [
                "Свернуть в трей",
                "Close to system tray",
                "关闭到托盘",
                "トレイに閉じる",
            ],
        ),
        (
            "maximize",
            [
                "Развернуть / восстановить",
                "Maximize / restore",
                "最大化 / 还原",
                "最大化 / 元に戻す",
            ],
        ),
        ("minimize", ["Свернуть", "Minimize", "最小化", "最小化"]),
        ("version", ["Версия", "Version", "版本", "バージョン"]),
    ];
    let i = match lang {
        "en" => 1,
        "zh" => 2,
        "ja" => 3,
        _ => 0,
    };
    words
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v[i])
        .unwrap_or(key)
        .into()
}
