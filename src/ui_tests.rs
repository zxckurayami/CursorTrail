use super::*;
use eframe::App;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempSettings(PathBuf);
impl Drop for TempSettings {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn shared(settings: Settings) -> Arc<Mutex<Shared>> {
    Arc::new(Mutex::new(Shared {
        settings,
        revision: 0,
        quit: false,
        open_settings: false,
        error: None,
        renderer_status: "Test renderer".into(),
        ui_context: None,
        ui_hwnd: 0,
        updates: Default::default(),
    }))
}

fn app(ctx: &egui::Context, settings: Settings) -> (SettingsApp, TempSettings) {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "cursor-trail-ui-test-{}-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut app = SettingsApp::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        shared(settings),
        path.clone(),
    );
    app.visible = true;
    app.backdrop_pending = 0;
    (app, TempSettings(path))
}

fn frame(
    ctx: &egui::Context,
    app: &mut SettingsApp,
    time: f64,
    size: Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(time),
            events,
            ..Default::default()
        },
        |ctx| app.update(ctx, &mut eframe::Frame::_new_kittest()),
    )
}

fn preview_rect(output: &egui::FullOutput, dark: bool) -> Rect {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == Palette::new(dark).preview => Some(rect.rect),
            _ => None,
        })
        .expect("preview background")
}

fn text_position(output: &egui::FullOutput, text: &str) -> Pos2 {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(shape) if shape.galley.job.text == text => {
                Some(shape.pos + shape.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing text: {text}"))
}

fn pointer(pos: Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn switching_tabs_preserves_drafts_and_keeps_preview_geometry_stable() {
    for language in ["ru", "en", "zh", "ja"] {
        for dark in [false, true] {
            for size in [Vec2::new(700.0, 560.0), Vec2::new(1040.0, 760.0)] {
                let ctx = egui::Context::default();
                let settings = Settings {
                    language: language.into(),
                    theme_mode: if dark { "dark" } else { "light" }.into(),
                    dark_theme_enabled: dark,
                    ..Default::default()
                };
                let (mut app, _temp) = app(&ctx, settings);
                app.draft.gradient_colors[0] = "#12".into();
                app.profile_name = "Unsaved profile name".into();
                let baseline = app.baseline.clone();
                let output = frame(&ctx, &mut app, 0.0, size, vec![]);
                let preview = preview_rect(&output, dark);
                for (index, page) in [Page::Effects, Page::Profiles, Page::Settings, Page::Line]
                    .into_iter()
                    .enumerate()
                {
                    let time = 0.01 + index as f64 * 0.03;
                    app.page = page;
                    app.tabs.select(page, time, true);
                    let output = frame(&ctx, &mut app, time, size, vec![]);
                    assert_eq!(preview_rect(&output, dark), preview);
                    assert_eq!(app.draft.gradient_colors[0], "#12");
                    assert_eq!(app.profile_name, "Unsaved profile name");
                    assert_eq!(app.baseline, baseline);
                    assert_eq!(app.shared.lock().unwrap().revision, 0);
                    for primitive in ctx.tessellate(output.shapes, output.pixels_per_point) {
                        assert!(primitive.clip_rect.is_finite());
                        if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                            assert!(mesh.vertices.iter().all(|vertex| vertex.pos.is_finite()));
                        }
                    }
                }
                let output = frame(&ctx, &mut app, 0.5, size, vec![]);
                assert_eq!(preview_rect(&output, dark), preview);
                assert_eq!(app.tabs.frame(0.5, true).page.key(), "line");
            }
        }
    }
}

#[test]
fn outgoing_profile_name_cannot_save_with_enter() {
    let ctx = egui::Context::default();
    let (mut app, _temp) = app(&ctx, Settings::default());
    app.page = Page::Profiles;
    app.tabs = TabTransition::new(Page::Profiles);
    app.profile_name = "Outgoing draft must stay unsaved".into();
    let size = Vec2::new(1040.0, 760.0);
    let output = frame(&ctx, &mut app, 0.0, size, vec![]);
    let position = text_position(&output, &app.profile_name);
    frame(&ctx, &mut app, 0.01, size, pointer(position, true));
    frame(&ctx, &mut app, 0.02, size, pointer(position, false));
    assert!(ctx.memory(|memory| memory.focused().is_some()));
    app.page = Page::Effects;
    app.tabs.select(Page::Effects, 0.03, true);
    frame(
        &ctx,
        &mut app,
        0.031,
        size,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(!app.draft.profiles.contains_key(&app.profile_name));
}

#[test]
fn each_tab_retains_its_scroll_position_after_real_sidebar_clicks() {
    let ctx = egui::Context::default();
    let (mut app, _temp) = app(&ctx, Settings::default());
    app.draft.gradient_colors = vec!["#3399ff".into(); 32];
    let size = Vec2::new(700.0, 560.0);
    let card_top = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == Palette::new(false).card => {
                    Some(rect.rect.top())
                }
                _ => None,
            })
            .expect("first card")
    };
    let initial = frame(&ctx, &mut app, 0.0, size, vec![]);
    let initial_top = card_top(&initial);
    frame(
        &ctx,
        &mut app,
        0.01,
        size,
        vec![
            egui::Event::PointerMoved(Pos2::new(400.0, 350.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -100.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    for index in 1..30 {
        frame(&ctx, &mut app, 0.01 + index as f64 / 60.0, size, vec![]);
    }
    let scrolled = frame(&ctx, &mut app, 0.6, size, vec![]);
    let scrolled_top = card_top(&scrolled);
    assert!(scrolled_top < initial_top - 50.0);
    let effects = text_position(&scrolled, &tr(&app.draft.language, "effects"));
    frame(&ctx, &mut app, 0.61, size, pointer(effects, true));
    frame(&ctx, &mut app, 0.62, size, pointer(effects, false));
    let effects = frame(&ctx, &mut app, 1.2, size, vec![]);
    assert!(app.page == Page::Effects);
    assert!((card_top(&effects) - initial_top).abs() <= 1.0);
    let line = text_position(&effects, &tr(&app.draft.language, "line"));
    frame(&ctx, &mut app, 1.21, size, pointer(line, true));
    frame(&ctx, &mut app, 1.22, size, pointer(line, false));
    let restored = frame(&ctx, &mut app, 1.8, size, vec![]);
    assert!(app.page == Page::Line);
    assert!((card_top(&restored) - scrolled_top).abs() <= 1.0);
}

#[test]
fn moving_incoming_controls_accept_input_only_after_becoming_visible() {
    let ctx = egui::Context::default();
    let (mut app, _temp) = app(&ctx, Settings::default());
    let size = Vec2::new(1040.0, 760.0);
    frame(&ctx, &mut app, 0.0, size, vec![]);
    app.page = Page::Effects;
    app.tabs.select(Page::Effects, 0.01, true);
    let thumb = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) if (circle.radius - 9.0).abs() < 0.01 => {
                    Some(circle.center)
                }
                _ => None,
            })
            .expect("glow toggle thumb")
    };
    let hidden = frame(&ctx, &mut app, 0.03, size, vec![]);
    let position = thumb(&hidden);
    frame(&ctx, &mut app, 0.031, size, pointer(position, true));
    frame(&ctx, &mut app, 0.032, size, pointer(position, false));
    assert!(!app.draft.glow_enabled);
    let visible = frame(&ctx, &mut app, 0.2, size, vec![]);
    let position = thumb(&visible);
    frame(&ctx, &mut app, 0.201, size, pointer(position, true));
    frame(&ctx, &mut app, 0.202, size, pointer(position, false));
    assert!(app.draft.glow_enabled);
    assert!(!app.draft.outline_enabled);
}

#[test]
fn disabled_effect_fields_remain_visually_dimmed_after_a_transition() {
    let ctx = egui::Context::default();
    let (mut app, _temp) = app(&ctx, Settings::default());
    app.page = Page::Effects;
    app.tabs.select(Page::Effects, 0.0, true);
    let size = Vec2::new(1040.0, 760.0);
    let opacity = |output: &egui::FullOutput| {
        let shapes = output.shapes.iter().filter(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "#00ffff")
        }).cloned().collect();
        ctx.tessellate(shapes, output.pixels_per_point)
            .into_iter()
            .filter_map(|primitive| {
                if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                    mesh.vertices.iter().map(|vertex| vertex.color.a()).max()
                } else {
                    None
                }
            })
            .max()
            .expect("glow text mesh") as f32
    };
    let disabled = frame(&ctx, &mut app, 0.5, size, vec![]);
    app.draft.glow_enabled = true;
    let enabled = frame(&ctx, &mut app, 0.6, size, vec![]);
    assert!(opacity(&disabled) < opacity(&enabled) * 0.75);
}

#[derive(Clone, Copy)]
struct CaptureCase {
    name: &'static str,
    language: &'static str,
    dark: bool,
    size: [f32; 2],
    from: Page,
    to: Page,
    sample: f64,
}

const CAPTURES: &[CaptureCase] = &[
    CaptureCase {
        name: "settings-dark-line",
        language: "ru",
        dark: true,
        size: [1040.0, 760.0],
        from: Page::Line,
        to: Page::Line,
        sample: 0.3,
    },
    CaptureCase {
        name: "settings-dark-tab-035ms",
        language: "ru",
        dark: true,
        size: [1040.0, 760.0],
        from: Page::Line,
        to: Page::Effects,
        sample: 0.035,
    },
    CaptureCase {
        name: "settings-dark-tab-120ms",
        language: "ru",
        dark: true,
        size: [1040.0, 760.0],
        from: Page::Line,
        to: Page::Effects,
        sample: 0.12,
    },
    CaptureCase {
        name: "settings-dark-effects",
        language: "ru",
        dark: true,
        size: [1040.0, 760.0],
        from: Page::Line,
        to: Page::Effects,
        sample: 0.5,
    },
    CaptureCase {
        name: "settings-light-preferences",
        language: "en",
        dark: false,
        size: [1040.0, 760.0],
        from: Page::Settings,
        to: Page::Settings,
        sample: 0.3,
    },
    CaptureCase {
        name: "settings-light-minimum",
        language: "en",
        dark: false,
        size: [700.0, 560.0],
        from: Page::Settings,
        to: Page::Settings,
        sample: 0.3,
    },
    CaptureCase {
        name: "settings-updates-chinese",
        language: "zh",
        dark: true,
        size: [1040.0, 760.0],
        from: Page::Settings,
        to: Page::Settings,
        sample: 0.5,
    },
    CaptureCase {
        name: "settings-updates-japanese",
        language: "ja",
        dark: false,
        size: [1040.0, 760.0],
        from: Page::Settings,
        to: Page::Settings,
        sample: 0.5,
    },
    CaptureCase {
        name: "settings-ja-minimum",
        language: "ja",
        dark: true,
        size: [700.0, 560.0],
        from: Page::Profiles,
        to: Page::Profiles,
        sample: 0.3,
    },
];

struct NativeCapture {
    app: SettingsApp,
    _temp: TempSettings,
    index: usize,
    settled: usize,
    requested: bool,
    started: Instant,
    completed: Arc<Mutex<usize>>,
}

impl eframe::App for NativeCapture {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.app.clear_color(visuals)
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        for event in ctx.input(|input| input.events.clone()) {
            if let egui::Event::Screenshot {
                user_data, image, ..
            } = event
            {
                let name = user_data
                    .data
                    .as_ref()
                    .unwrap()
                    .downcast_ref::<String>()
                    .unwrap();
                assert_eq!(name, CAPTURES[self.index].name);
                assert!(image.width() >= 700 && image.height() >= 560);
                let bytes: Vec<u8> = image
                    .pixels
                    .iter()
                    .flat_map(|pixel| pixel.to_array())
                    .collect();
                image::save_buffer(
                    PathBuf::from("build/qa").join(format!("{name}.png")),
                    &bytes,
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                *self.completed.lock().unwrap() += 1;
                self.index += 1;
                self.settled = 0;
                self.requested = false;
            }
        }
        if self.index == CAPTURES.len() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        assert!(
            self.started.elapsed() < Duration::from_secs(30),
            "Native screenshot capture timed out"
        );
        let case = CAPTURES[self.index];
        if self.settled == 0 {
            self.app.draft.language = case.language.into();
            self.app.draft.theme_mode = if case.dark { "dark" } else { "light" }.into();
            self.app.draft.dark_theme_enabled = case.dark;
            self.app.page = case.to;
            ctx.clear_animations();
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(case.size.into()));
        }
        // Freeze only our transition, leaving egui's monotonic input clock intact.
        // Altering InputState::time would corrupt sidebar and scroll-bar animation dt.
        let now = ctx.input(|input| input.time);
        self.app.tabs = TabTransition::new(case.from);
        self.app.tabs.select(case.to, now - case.sample, true);
        self.app.update(ctx, frame);
        if (ctx.content_rect().size() - Vec2::from(case.size)).length() <= 1.0 {
            self.settled += 1;
        }
        if self.settled >= 5 && !self.requested && self.app.theme_transition.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                case.name.to_owned(),
            )));
            self.requested = true;
        }
        ctx.request_repaint();
    }
}

/// Own application window only: no Explorer or other application is automated.
#[test]
#[ignore = "requires an interactive Windows desktop and OpenGL"]
fn native_settings_render_themes_sizes_and_tab_transition_frames() {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    std::fs::create_dir_all("build/qa").unwrap();
    let completed = Arc::new(Mutex::new(0));
    let count = completed.clone();
    eframe::run_native(
        "Cursor Trail UI verification",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Cursor Trail UI verification")
                .with_inner_size([1040.0, 760.0])
                .with_min_inner_size([700.0, 560.0])
                .with_decorations(false)
                .with_transparent(true),
            renderer: eframe::Renderer::Glow,
            centered: true,
            persist_window: false,
            run_and_return: true,
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |cc| {
            let (_, temp) = app(&cc.egui_ctx, Settings::default());
            let mut app = SettingsApp::new(cc, shared(Settings::default()), temp.0.clone());
            app.visible = true;
            Ok(Box::new(NativeCapture {
                app,
                _temp: temp,
                index: 0,
                settled: 0,
                requested: false,
                started: Instant::now(),
                completed: count,
            }))
        }),
    )
    .unwrap();
    assert_eq!(*completed.lock().unwrap(), CAPTURES.len());
}
