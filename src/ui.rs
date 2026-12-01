//! Settings window in the style of Windows 11 Settings: a navigation pane,
//! pages made of setting cards, toggle switches, the system accent colour and
//! Segoe UI / Segoe Fluent Icons.

use crate::config::{
    pretty_code, AccessMode, Binding, Config, Edge, Hotkey, HotkeyCursor, KeyTarget, Macro,
    MacroKey, MirrorInput, Modifier, Role, ScreenRect, ShutdownAction,
    Theme, TransitionMode, HOTKEY_KEYS,
};
use crate::discovery::NearbyPeer;
use crate::monitors::{self, Monitor};
use crate::pairing::Outgoing;
use crate::state::{AppCmd, Shared};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout,
    Margin, Rect, Response, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui,
};
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub static UI_CTX: OnceLock<egui::Context> = OnceLock::new();
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn show() {
    std::thread::spawn(|| {
        for _ in 0..60 {
            if let Some(ctx) = UI_CTX.get() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
}

pub fn request_exit() {
    EXIT_REQUESTED.store(true, Ordering::SeqCst);
    if let Some(ctx) = UI_CTX.get() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
    }
}

pub fn run(shared: Arc<Shared>, start_visible: bool) -> eframe::Result<()> {
    let icon = egui::IconData {
        rgba: crate::icon::render_brand(64),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 720.0])
            .with_min_inner_size([800.0, 560.0])
            .with_title("InSwitch")
            .with_icon(icon)
            .with_visible(start_visible),
        vsync: true,
        ..Default::default()
    };
    eframe::run_native(
        "InSwitch",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, shared)))),
    )
}

// ---------------------------------------------------------------------------
// Icons (Segoe Fluent Icons / Segoe MDL2 Assets code points)
// ---------------------------------------------------------------------------

mod glyph {
    pub const HOME: &str = "\u{E80F}";
    pub const LINK: &str = "\u{E71B}";
    pub const DISPLAY: &str = "\u{E7F4}";
    pub const MOUSE: &str = "\u{E962}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const PASTE: &str = "\u{E77F}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const DOCUMENT: &str = "\u{E8A5}";
    pub const LOCK: &str = "\u{E72E}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const POWER: &str = "\u{E7E8}";
    pub const COPY: &str = "\u{E8C8}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const INFO: &str = "\u{E946}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const ERROR: &str = "\u{E783}";
    pub const CHECK: &str = "\u{E73E}";
    pub const TIMER: &str = "\u{E916}";
    pub const NETWORK: &str = "\u{E968}";
    pub const KEY: &str = "\u{E8D7}";
    pub const FULLSCREEN: &str = "\u{E740}";
    pub const COLOR: &str = "\u{E790}";
    pub const FOLDER: &str = "\u{E838}";
    pub const SYNC: &str = "\u{E895}";
    pub const IMAGE: &str = "\u{EB9F}";
    pub const TEXT: &str = "\u{E8D2}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const PC: &str = "\u{E977}";
    pub const HIDE: &str = "\u{ED1A}";
    pub const VIEW: &str = "\u{E890}";
    pub const LIGHTNING: &str = "\u{E945}";
    pub const RECORD: &str = "\u{E7C8}";
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
struct Palette {
    dark: bool,
    bg: Color32,
    nav_hover: Color32,
    nav_selected: Color32,
    card: Color32,
    card_stroke: Color32,
    canvas: Color32,
    monitor: Color32,
    control: Color32,
    control_hover: Color32,
    control_pressed: Color32,
    control_stroke: Color32,
    text: Color32,
    text2: Color32,
    text3: Color32,
    accent: Color32,
    accent_hover: Color32,
    accent_soft: Color32,
    on_accent: Color32,
    success: Color32,
    success_bg: Color32,
    caution: Color32,
    caution_bg: Color32,
    critical: Color32,
    critical_bg: Color32,
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2]))
}

impl Palette {
    fn new(dark: bool, accent: [u8; 3]) -> Self {
        let rgb = Color32::from_rgb;
        if dark {
            // Windows uses a lighter tint of the accent on dark backgrounds.
            let a = mix(accent, [255, 255, 255], 0.45);
            Self {
                dark,
                bg: rgb(32, 32, 32),
                nav_hover: rgb(42, 42, 42),
                nav_selected: rgb(45, 45, 45),
                card: rgb(43, 43, 43),
                card_stroke: rgb(29, 29, 29),
                canvas: rgb(28, 28, 28),
                monitor: rgb(52, 52, 52),
                control: rgb(55, 55, 55),
                control_hover: rgb(61, 61, 61),
                control_pressed: rgb(50, 50, 50),
                control_stroke: rgb(70, 70, 70),
                text: rgb(255, 255, 255),
                text2: rgb(204, 204, 204),
                text3: rgb(150, 150, 150),
                accent: a,
                accent_hover: mix([a.r(), a.g(), a.b()], [0, 0, 0], 0.1),
                accent_soft: Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 40),
                on_accent: rgb(0, 0, 0),
                success: rgb(108, 203, 95),
                success_bg: rgb(57, 61, 27),
                caution: rgb(252, 225, 0),
                caution_bg: rgb(67, 53, 25),
                critical: rgb(255, 153, 164),
                critical_bg: rgb(68, 39, 38),
            }
        } else {
            let a = Color32::from_rgb(accent[0], accent[1], accent[2]);
            Self {
                dark,
                bg: rgb(243, 243, 243),
                nav_hover: rgb(234, 234, 234),
                nav_selected: rgb(230, 230, 230),
                card: rgb(251, 251, 251),
                card_stroke: rgb(229, 229, 229),
                canvas: rgb(236, 236, 236),
                monitor: rgb(255, 255, 255),
                control: rgb(253, 253, 253),
                control_hover: rgb(246, 246, 246),
                control_pressed: rgb(240, 240, 240),
                control_stroke: rgb(214, 214, 214),
                text: rgb(27, 27, 27),
                text2: rgb(96, 96, 96),
                text3: rgb(138, 138, 138),
                accent: a,
                accent_hover: mix(accent, [255, 255, 255], 0.1),
                accent_soft: Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 30),
                on_accent: rgb(255, 255, 255),
                success: rgb(15, 123, 15),
                success_bg: rgb(223, 246, 221),
                caution: rgb(157, 93, 0),
                caution_bg: rgb(255, 244, 206),
                critical: rgb(196, 43, 28),
                critical_bg: rgb(253, 231, 233),
            }
        }
    }

    fn visuals(&self) -> egui::Visuals {
        let mut v = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let r4 = CornerRadius::same(4);
        v.override_text_color = Some(self.text);
        v.panel_fill = self.bg;
        v.window_fill = self.card;
        v.faint_bg_color = self.card;
        v.extreme_bg_color = self.control;
        v.code_bg_color = self.control;
        v.hyperlink_color = self.accent;
        v.warn_fg_color = self.caution;
        v.error_fg_color = self.critical;
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_stroke = stroke(1.0, self.card_stroke);
        v.selection.bg_fill = self.accent;
        v.selection.stroke = stroke(1.0, self.on_accent);
        v.text_cursor.stroke = stroke(1.5, self.accent);
        v.slider_trailing_fill = true;
        v.striped = false;

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = self.card;
        w.noninteractive.weak_bg_fill = self.card;
        w.noninteractive.bg_stroke = stroke(1.0, self.card_stroke);
        w.noninteractive.fg_stroke = stroke(1.0, self.text);
        w.noninteractive.corner_radius = r4;

        w.inactive.bg_fill = self.control;
        w.inactive.weak_bg_fill = self.control;
        w.inactive.bg_stroke = stroke(1.0, self.control_stroke);
        w.inactive.fg_stroke = stroke(1.0, self.text);
        w.inactive.corner_radius = r4;
        w.inactive.expansion = 0.0;

        w.hovered.bg_fill = self.control_hover;
        w.hovered.weak_bg_fill = self.control_hover;
        w.hovered.bg_stroke = stroke(1.0, self.control_stroke);
        w.hovered.fg_stroke = stroke(1.0, self.text);
        w.hovered.corner_radius = r4;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = self.control_pressed;
        w.active.weak_bg_fill = self.control_pressed;
        w.active.bg_stroke = stroke(1.0, self.accent);
        w.active.fg_stroke = stroke(1.0, self.text2);
        w.active.corner_radius = r4;
        w.active.expansion = 0.0;

        w.open.bg_fill = self.control_hover;
        w.open.weak_bg_fill = self.control_hover;
        w.open.bg_stroke = stroke(1.0, self.accent);
        w.open.fg_stroke = stroke(1.0, self.text);
        w.open.corner_radius = r4;
        v
    }
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let dir =
        std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()))
            .join("Fonts");
    let mut load = |name: &str, files: &[&str]| -> bool {
        for file in files {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                fonts.font_data.insert(
                    name.to_string(),
                    Arc::new(egui::FontData::from_owned(bytes)),
                );
                return true;
            }
        }
        false
    };
    let regular = load("segoe", &["segoeui.ttf"]);
    let semibold = load("segoe-semibold", &["seguisb.ttf", "segoeuib.ttf"]);
    let icons = load("icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);

    let proportional = fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .expect("egui defines a proportional family");
    if regular {
        proportional.insert(0, "segoe".into());
    }
    if icons {
        proportional.push("icons".into());
    }
    let base = proportional.clone();

    let mut semibold_family = Vec::new();
    if semibold {
        semibold_family.push("segoe-semibold".to_string());
    }
    semibold_family.extend(base.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), semibold_family);

    let mut icon_family = Vec::new();
    if icons {
        icon_family.push("icons".to_string());
    }
    icon_family.extend(base.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Name("icons".into()), icon_family);

    ctx.set_fonts(fonts);
}

fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

fn apply_style(ctx: &egui::Context, p: &Palette) {
    ctx.style_mut(|style| {
        use egui::TextStyle;
        style.visuals = p.visuals();
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Heading, FontId::new(20.0, semibold())),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 5.0);
        style.spacing.interact_size = vec2(32.0, 32.0);
        style.spacing.combo_width = 220.0;
        style.spacing.slider_width = 220.0;
        style.spacing.menu_margin = Margin::same(6);
        style.interaction.selectable_labels = false;
    });
}

// ---------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------

fn card_frame(p: &Palette) -> Frame {
    Frame::new()
        .fill(p.card)
        .stroke(stroke(1.0, p.card_stroke))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(16, 12))
}

fn card<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_frame(p)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(title).family(semibold()).size(14.0));
    ui.add_space(2.0);
}

fn icon_label(ui: &mut Ui, glyph: &str, size: f32, color: Color32) {
    ui.label(RichText::new(glyph).font(icon_font(size)).color(color));
}

/// A Windows 11 settings row: icon, title, description and a control on the right.
fn setting_row(
    ui: &mut Ui,
    p: &Palette,
    glyph: &str,
    title: &str,
    description: &str,
    control: impl FnOnce(&mut Ui),
) {
    card(ui, p, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(44.0);
            ui.add_space(2.0);
            icon_label(ui, glyph, 18.0, p.text);
            ui.add_space(12.0);
            let text_width = (ui.available_width() - 300.0).max(160.0);
            ui.allocate_ui_with_layout(vec2(text_width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(title).color(p.text));
                if !description.is_empty() {
                    ui.label(RichText::new(description).size(12.0).color(p.text2));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), control);
        });
    });
}

/// Windows 11 toggle switch with an On/Off caption.
fn toggle(ui: &mut Ui, p: &Palette, on: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(40.0, 20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(response.id, *on);
    let painter = ui.painter();
    let radius = CornerRadius::same(10);
    if *on {
        let fill = if response.hovered() {
            p.accent_hover
        } else {
            p.accent
        };
        painter.rect_filled(rect, radius, fill);
    } else {
        let fill = if response.hovered() {
            p.control_hover
        } else {
            p.control
        };
        painter.rect_filled(rect, radius, fill);
        painter.rect_stroke(rect, radius, stroke(1.0, p.text2), StrokeKind::Inside);
    }
    let knob = if response.is_pointer_button_down_on() {
        7.0
    } else if response.hovered() {
        6.5
    } else {
        5.5
    };
    let x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), t);
    let knob_color = if *on { p.on_accent } else { p.text2 };
    painter.circle_filled(pos2(x, rect.center().y), knob, knob_color);
    response
}

fn toggle_with_caption(ui: &mut Ui, p: &Palette, on: &mut bool) -> Response {
    let response = toggle(ui, p, on);
    ui.add_space(4.0);
    ui.label(RichText::new(if *on { "On" } else { "Off" }).color(p.text));
    response
}

fn accent_button(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(p.on_accent))
            .fill(p.accent)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(4))
            .min_size(vec2(96.0, 32.0)),
    )
}

fn button(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(text).min_size(vec2(0.0, 32.0)))
}

fn icon_button(ui: &mut Ui, p: &Palette, glyph: &str, text: &str) -> Response {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        glyph,
        0.0,
        egui::TextFormat::simple(icon_font(14.0), p.text),
    );
    job.append(
        text,
        8.0,
        egui::TextFormat::simple(FontId::proportional(14.0), p.text),
    );
    ui.add(egui::Button::new(job).min_size(vec2(0.0, 32.0)))
}

enum InfoKind {
    Info,
    Success,
    Caution,
}

fn info_bar(ui: &mut Ui, p: &Palette, kind: InfoKind, title: &str, text: &str) {
    let (bg, fg, glyph) = match kind {
        InfoKind::Info => (p.card, p.accent, glyph::INFO),
        InfoKind::Success => (p.success_bg, p.success, glyph::CHECK),
        InfoKind::Caution => (p.caution_bg, p.caution, glyph::WARNING),
    };
    Frame::new()
        .fill(bg)
        .stroke(stroke(1.0, p.card_stroke))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                icon_label(ui, glyph, 16.0, fg);
                ui.add_space(6.0);
                if !title.is_empty() {
                    ui.label(RichText::new(title).family(semibold()));
                }
                ui.label(text);
            });
        });
}

fn combo<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    value: &mut T,
    options: &[T],
    label: impl Fn(T) -> String,
) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(label(*value))
        .width(220.0)
        .height(320.0)
        .show_ui(ui, |ui| {
            for option in options {
                ui.selectable_value(value, *option, label(*option));
            }
        });
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Connection,
    Layout,
    Transitions,
    Shortcuts,
    Mirror,
    Macros,
    Clipboard,
    General,
    Security,
    Log,
}

/// Debug builds can open on a page (INPUTSWITCH_PAGE=layout) for testing.
fn start_page() -> Page {
    if cfg!(debug_assertions) {
        if let Ok(name) = std::env::var("INPUTSWITCH_PAGE") {
            return match name.as_str() {
                "connection" => Page::Connection,
                "layout" => Page::Layout,
                "transitions" => Page::Transitions,
                "shortcuts" => Page::Shortcuts,
                "mirror" => Page::Mirror,
                "macros" => Page::Macros,
                "clipboard" => Page::Clipboard,
                "general" => Page::General,
                "security" => Page::Security,
                "log" => Page::Log,
                _ => Page::Home,
            };
        }
    }
    Page::Home
}

impl Page {
    const MAIN: [Page; 10] = [
        Page::Home,
        Page::Connection,
        Page::Layout,
        Page::Transitions,
        Page::Shortcuts,
        Page::Mirror,
        Page::Macros,
        Page::Clipboard,
        Page::Security,
        Page::General,
    ];

    fn title(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::Connection => "Connection",
            Page::Layout => "Monitor setup",
            Page::Transitions => "Mouse & transitions",
            Page::Shortcuts => "Shortcuts",
            Page::Mirror => "Mirror input",
            Page::Macros => "Macros & bindings",
            Page::Clipboard => "Clipboard & sync",
            Page::General => "General",
            Page::Security => "Security",
            Page::Log => "Connection log",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Page::Home => glyph::HOME,
            Page::Connection => glyph::NETWORK,
            Page::Layout => glyph::DISPLAY,
            Page::Transitions => glyph::MOUSE,
            Page::Shortcuts => glyph::KEYBOARD,
            Page::Mirror => glyph::COPY,
            Page::Macros => glyph::LIGHTNING,
            Page::Clipboard => glyph::PASTE,
            Page::General => glyph::SETTINGS,
            Page::Security => glyph::SHIELD,
            Page::Log => glyph::DOCUMENT,
        }
    }
}

struct Notice {
    kind: NoticeKind,
    text: String,
    at: Instant,
}

#[derive(Clone, Copy)]
enum NoticeKind {
    Success,
    Info,
}

struct App {
    shared: Arc<Shared>,
    page: Page,
    saved: Config,
    draft: Config,
    port_text: String,
    error: String,
    notice: Option<Notice>,
    monitors: Vec<Monitor>,
    monitors_at: Instant,
    addresses: Vec<String>,
    show_code: bool,
    palette: Palette,
    accent: [u8; 3],
    system_dark: bool,
    theme_checked: Instant,
    window_styled: Option<(bool, Color32)>,
    app_icon: TextureHandle,
    nearby: Vec<NearbyPeer>,
    connect_dialog: Option<ConnectDialog>,
    seen_gen: u64,
    /// Placement of the slave's screens while they are being dragged.
    layout_drag: Option<(f32, f32)>,
    /// InSwitch runs with administrator rights.
    elevated: bool,
    /// When "Shut down" was clicked once and waits for a second click.
    shutdown_confirm: Option<Instant>,
    /// Name or address being typed for the access list, and why it was refused.
    access_input: String,
    access_error: Option<String>,
    show_manual: bool,
    /// A macro is being recorded.
    recording: bool,
}

/// "Connect to …" dialog state.
struct ConnectDialog {
    target: NearbyPeer,
    /// True: this PC's keyboard and mouse control the target.
    i_control: bool,
    /// Where the target PC stands relative to this one.
    side: Edge,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, shared: Arc<Shared>) -> Self {
        let _ = UI_CTX.set(cc.egui_ctx.clone());
        install_fonts(&cc.egui_ctx);
        let cfg = shared.config.read().unwrap().clone();
        let accent = crate::platform::accent_color().unwrap_or(crate::icon::BLUE);
        let system_dark = crate::platform::system_uses_dark();
        let dark = match cfg.theme {
            Theme::System => system_dark,
            Theme::Dark => true,
            Theme::Light => false,
        };
        let palette = Palette::new(dark, accent);
        apply_style(&cc.egui_ctx, &palette);
        let icon = crate::icon::render_brand(32);
        let app_icon = cc.egui_ctx.load_texture(
            "app-icon",
            egui::ColorImage::from_rgba_unmultiplied([32, 32], &icon),
            egui::TextureOptions::LINEAR,
        );
        Self {
            port_text: cfg.listen_port.to_string(),
            saved: cfg.clone(),
            draft: cfg,
            shared,
            page: start_page(),
            error: String::new(),
            notice: None,
            monitors: monitors::list(),
            monitors_at: Instant::now(),
            addresses: if demo_mode() { vec!["192.168.1.20".into()] } else { local_addresses() },
            show_code: false,
            palette,
            accent,
            system_dark,
            theme_checked: Instant::now(),
            window_styled: None,
            app_icon,
            nearby: Vec::new(),
            connect_dialog: None,
            seen_gen: 0,
            layout_drag: None,
            elevated: crate::platform::is_elevated(),
            shutdown_confirm: None,
            access_input: String::new(),
            access_error: None,
            show_manual: false,
            recording: false,
        }
    }

    /// Picks up config changes made outside this window (pairing).
    fn sync_external_config(&mut self) {
        let generation = self.shared.config_gen.load(Ordering::SeqCst);
        if generation != self.seen_gen {
            self.seen_gen = generation;
            let cfg = self.shared.config.read().unwrap().clone();
            if self.dirty() {
                // Keep unsaved edits; take over what changed elsewhere
                // (pairing, the other PC's monitors).
                self.draft.peer_screens = cfg.peer_screens.clone();
                self.draft.paired = cfg.paired.clone();
                if cfg.paired != self.saved.paired {
                    self.draft.role = cfg.role;
                    self.draft.edge = cfg.edge;
                    self.draft.layout_offset = cfg.layout_offset;
                } else if cfg.role == Role::Slave {
                    self.draft.layout_offset = cfg.layout_offset;
                }
                self.saved = cfg;
            } else {
                self.saved = cfg.clone();
                self.draft = cfg;
                self.port_text = self.saved.listen_port.to_string();
                self.error.clear();
            }
        }
    }

    fn forget_pairing(&mut self) {
        let Some(peer) = self.saved.paired.clone() else {
            return;
        };
        let mut cfg = self.saved.clone();
        cfg.paired = None;
        if cfg.role == Role::Slave && cfg.peer_addr().is_none() {
            // An unpaired slave with no manual address has nothing to do.
            cfg.role = Role::Master;
        }
        if let Err(err) = cfg.save(&self.shared.config_path) {
            self.error = format!("Could not save settings: {err:#}");
            return;
        }
        *self.shared.config.write().unwrap() = cfg.clone();
        crate::input::apply_config(&cfg);
        let _ = self.shared.cmd_tx.send(AppCmd::Reload);
        self.saved = cfg.clone();
        self.draft = cfg;
        self.port_text = self.saved.listen_port.to_string();
        self.shared
            .log(format!("Forgot pairing with {}", peer.name));
        self.notify(
            NoticeKind::Info,
            format!(
                "{} is no longer paired. Forget this PC on {} too.",
                peer.name, peer.name
            ),
        );
    }

    fn dirty(&self) -> bool {
        self.draft != self.saved || self.port_text.trim() != self.saved.listen_port.to_string()
    }

    fn notify(&mut self, kind: NoticeKind, text: impl Into<String>) {
        self.notice = Some(Notice {
            kind,
            text: text.into(),
            at: Instant::now(),
        });
    }

    fn update_theme(&mut self, ctx: &egui::Context) {
        if self.theme_checked.elapsed() > Duration::from_secs(2) {
            self.theme_checked = Instant::now();
            self.system_dark = crate::platform::system_uses_dark();
            self.accent = crate::platform::accent_color().unwrap_or(self.accent);
        }
        let dark = match self.draft.theme {
            Theme::System => self.system_dark,
            Theme::Dark => true,
            Theme::Light => false,
        };
        let palette = Palette::new(dark, self.accent);
        if palette != self.palette {
            self.palette = palette;
            apply_style(ctx, &palette);
        }
        let want = (palette.dark, palette.bg);
        if self.window_styled != Some(want) {
            let bg = palette.bg;
            if crate::platform::style_main_window(palette.dark, [bg.r(), bg.g(), bg.b()]) {
                self.window_styled = Some(want);
            }
        }
    }

    fn revert(&mut self) {
        self.draft = self.saved.clone();
        self.port_text = self.saved.listen_port.to_string();
        self.error.clear();
    }

    fn save(&mut self) {
        let port: u16 = match self.port_text.trim().parse() {
            Ok(port) if port >= 1024 => port,
            _ => {
                self.error = "Port must be a number from 1024 to 65535.".into();
                self.page = Page::Connection;
                return;
            }
        };
        let mut cfg = self.draft.clone();
        cfg.listen_port = port;
        cfg.normalise();
        if let Err(err) = cfg.validate() {
            self.error = format!("{err}");
            return;
        }
        if let Err(err) = cfg.save(&self.shared.config_path) {
            self.error = format!("Could not save settings: {err:#}");
            return;
        }
        self.error.clear();
        if cfg.start_with_windows != self.saved.start_with_windows
            || cfg.run_as_admin != self.saved.run_as_admin
        {
            if let Err(err) = crate::platform::set_autostart_mode(
                cfg.start_with_windows,
                cfg.run_as_admin && self.elevated,
            ) {
                self.error = format!("Settings saved, but autostart failed: {err:#}");
            }
        }

        let network_changed = cfg.role != self.saved.role
            || cfg.listen_port != self.saved.listen_port
            || cfg.peer != self.saved.peer
            || cfg.pairing_code != self.saved.pairing_code
            || cfg.allowed_slaves != self.saved.allowed_slaves
            || cfg.access_mode != self.saved.access_mode
            || cfg.access_network != self.saved.access_network
            || cfg.access_mask != self.saved.access_mask
            || cfg.paired != self.saved.paired;

        *self.shared.config.write().unwrap() = cfg.clone();
        crate::input::apply_config(&cfg);
        if cfg.layout_offset != self.saved.layout_offset || cfg.edge != self.saved.edge {
            crate::net::push_layout(&self.shared);
        }
        if network_changed {
            let _ = self.shared.cmd_tx.send(AppCmd::Reload);
        }
        self.saved = cfg.clone();
        self.draft = cfg;
        self.port_text = self.saved.listen_port.to_string();
        self.shared.log("Settings saved");
        self.notify(
            NoticeKind::Success,
            if network_changed {
                "Settings saved. Reconnecting with the new connection settings."
            } else {
                "Settings saved and applied."
            },
        );
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if EXIT_REQUESTED.load(Ordering::SeqCst) || self.shared.exit.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        self.sync_external_config();
        self.nearby = crate::discovery::nearby(&self.shared);
        self.update_theme(ctx);
        if self.monitors_at.elapsed() > Duration::from_secs(5) {
            self.monitors = monitors::list();
            self.monitors_at = Instant::now();
        }
        if let Some(notice) = &self.notice {
            if notice.at.elapsed() > Duration::from_secs(5) {
                self.notice = None;
            }
        }
        let p = self.palette;

        self.nav_pane(ctx, &p);
        if self.dirty() || !self.error.is_empty() {
            self.save_bar(ctx, &p);
        }

        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg).inner_margin(Margin {
                left: 24,
                right: 8,
                top: 14,
                bottom: 0,
            }))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(self.page.title())
                        .family(semibold())
                        .size(28.0)
                        .color(p.text),
                );
                ui.add_space(10.0);
                egui::ScrollArea::vertical()
                    .id_salt(self.page.title())
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width() - 16.0);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        if let Some(notice) = &self.notice {
                            let kind = match notice.kind {
                                NoticeKind::Success => InfoKind::Success,
                                NoticeKind::Info => InfoKind::Info,
                            };
                            let text = notice.text.clone();
                            info_bar(ui, &p, kind, "", &text);
                            ui.add_space(8.0);
                        }
                        if self.recording && self.page != Page::Macros {
                            crate::input::stop_recording();
                            self.recording = false;
                        }
                        self.blocked_app_bar(ui, &p);
                        let locked = self.saved.admin_only_settings && !self.elevated;
                        if locked && self.page != Page::Home && self.page != Page::Log {
                            let mut restart = false;
                            card(ui, &p, |ui| {
                                ui.horizontal(|ui| {
                                    icon_label(ui, glyph::LOCK, 18.0, p.text);
                                    ui.add_space(8.0);
                                    ui.label("Only administrators may change settings.");
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        restart = button(ui, "Restart as administrator").clicked();
                                    });
                                });
                            });
                            ui.add_space(8.0);
                            if restart && !restart_as_admin(&self.shared) {
                                self.error =
                                    "Windows did not allow InSwitch to restart as administrator.".into();
                            }
                        }
                        ui.add_enabled_ui(!locked || self.page == Page::Home || self.page == Page::Log, |ui| match self.page {
                            Page::Home => self.page_home(ui, &p),
                            Page::Connection => self.page_connection(ui, &p),
                            Page::Layout => self.page_layout(ui, &p),
                            Page::Transitions => self.page_transitions(ui, &p),
                            Page::Shortcuts => self.page_shortcuts(ui, &p),
                            Page::Mirror => self.page_mirror(ui, &p),
                            Page::Macros => self.page_macros(ui, &p),
                            Page::Clipboard => self.page_clipboard(ui, &p),
                            Page::General => self.page_general(ui, &p),
                            Page::Security => self.page_security(ui, &p),
                            Page::Log => self.page_log(ui, &p),
                        });
                        ui.add_space(24.0);
                    });
            });

        self.pairing_dialogs(ctx, &p);
        ctx.request_repaint_after(Duration::from_millis(400));
    }
}

// ---------------------------------------------------------------------------
// Chrome: navigation and save bar
// ---------------------------------------------------------------------------

impl App {
    fn nav_pane(&mut self, ctx: &egui::Context, p: &Palette) {
        egui::SidePanel::left("nav")
            .exact_width(260.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(p.bg).inner_margin(Margin {
                left: 8,
                right: 8,
                top: 12,
                bottom: 12,
            }))
            .show(ctx, |ui| {
                // App header with live status.
                let (connected, forwarding, _, _) = self.shared.snapshot_status();
                let enabled = self.shared.enabled.load(Ordering::SeqCst);
                let (dot, state) = status_style(p, connected, forwarding, enabled);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.add(egui::Image::new((self.app_icon.id(), vec2(36.0, 36.0))));
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new("InSwitch").family(semibold()).size(15.0));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("●").size(10.0).color(dot));
                            ui.label(
                                RichText::new(format!("{} · {state}", self.saved.role))
                                    .size(12.0)
                                    .color(p.text2),
                            );
                        });
                    });
                });
                ui.add_space(14.0);

                for page in Page::MAIN {
                    if nav_item(ui, p, page, self.page == page).clicked() {
                        self.page = page;
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    if nav_item(ui, p, Page::Log, self.page == Page::Log).clicked() {
                        self.page = Page::Log;
                    }
                });
            });
    }

    fn save_bar(&mut self, ctx: &egui::Context, p: &Palette) {
        egui::TopBottomPanel::bottom("save")
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(p.card)
                    .stroke(stroke(1.0, p.card_stroke))
                    .inner_margin(Margin::symmetric(24, 12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if !self.error.is_empty() {
                        icon_label(ui, glyph::ERROR, 16.0, p.critical);
                        ui.label(RichText::new(&self.error).color(p.critical));
                    } else {
                        icon_label(ui, glyph::INFO, 16.0, p.accent);
                        ui.label("You have unsaved changes.");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if accent_button(ui, p, "Save").clicked() {
                            self.save();
                        }
                        if self.dirty() && button(ui, "Discard").clicked() {
                            self.revert();
                        }
                        if !self.dirty() && button(ui, "Dismiss").clicked() {
                            self.error.clear();
                        }
                    });
                });
            });
    }
}

fn status_style(
    p: &Palette,
    connected: bool,
    forwarding: bool,
    enabled: bool,
) -> (Color32, &'static str) {
    if forwarding {
        (p.success, "controlling")
    } else if connected {
        (p.accent, "connected")
    } else if enabled {
        (p.caution, "waiting")
    } else {
        (p.text3, "paused")
    }
}

fn nav_item(ui: &mut Ui, p: &Palette, page: Page, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let painter = ui.painter();
    let bg = if selected {
        Some(p.nav_selected)
    } else if response.hovered() {
        Some(p.nav_hover)
    } else {
        None
    };
    if let Some(bg) = bg {
        painter.rect_filled(rect.shrink2(vec2(0.0, 1.0)), CornerRadius::same(4), bg);
    }
    if selected {
        let pill =
            Rect::from_center_size(pos2(rect.left() + 1.5, rect.center().y), vec2(3.0, 16.0));
        painter.rect_filled(pill, CornerRadius::same(2), p.accent);
    }
    painter.text(
        pos2(rect.left() + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        page.glyph(),
        icon_font(16.0),
        p.text,
    );
    painter.text(
        pos2(rect.left() + 46.0, rect.center().y),
        Align2::LEFT_CENTER,
        page.title(),
        FontId::proportional(14.0),
        p.text,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

impl App {
    fn transfer_card(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(t) = self.shared.transfer.lock().unwrap().clone() else {
            return;
        };
        let mut dismiss = false;
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                icon_label(ui, glyph::FOLDER, 18.0, p.text);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 120.0);
                    let title = if let Some(err) = &t.error {
                        format!("Copying {} failed: {err}", t.label)
                    } else if t.finished {
                        format!("Copied {} from {}. Press Ctrl+V to paste.", t.label, t.from)
                    } else {
                        format!("Copying {} from {}", t.label, t.from)
                    };
                    ui.label(RichText::new(title).family(semibold()));
                    let fraction = if t.total == 0 {
                        1.0
                    } else {
                        t.done as f32 / t.total as f32
                    };
                    if !t.finished {
                        ui.add(egui::ProgressBar::new(fraction).desired_height(6.0));
                    }
                    ui.label(
                        RichText::new(format!(
                            "{} of {}",
                            crate::files::human_size(t.done),
                            crate::files::human_size(t.total)
                        ))
                        .size(12.0)
                        .color(p.text2),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if t.finished {
                        if button(ui, "Dismiss").clicked() {
                            dismiss = true;
                        }
                        if let Some(folder) = &t.folder {
                            if button(ui, "Open").clicked() {
                                let _ = std::process::Command::new("explorer").arg(folder).spawn();
                            }
                        }
                    }
                });
            });
        });
        ui.add_space(8.0);
        if dismiss {
            *self.shared.transfer.lock().unwrap() = None;
        }
        if !t.finished {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
    }

    fn page_home(&mut self, ui: &mut Ui, p: &Palette) {
        self.update_banner(ui, p);
        self.transfer_card(ui, p);
        let (connected, forwarding, peer, message) = self.shared.snapshot_status();
        let enabled = self.shared.enabled.load(Ordering::SeqCst);
        let latency = self.shared.latency();
        let role = self.saved.role;
        let (color, _) = status_style(p, connected, forwarding, enabled);
        let headline = if forwarding {
            if role == Role::Master {
                "Controlling the slave"
            } else {
                "Controlled by the master"
            }
        } else if connected {
            "Connected"
        } else if enabled {
            if role == Role::Master {
                "Waiting for the slave"
            } else {
                "Connecting to the master"
            }
        } else {
            "Paused"
        };

        card_frame(p).inner_margin(Margin::same(20)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 32.0, color.gamma_multiply(0.18));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    if forwarding {
                        glyph::MOUSE
                    } else {
                        glyph::LINK
                    },
                    icon_font(26.0),
                    color,
                );
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(headline).family(semibold()).size(22.0));
                    ui.label(RichText::new(&message).color(p.text2));
                    ui.add_space(4.0);
                    let mut details = vec![format!("This PC is the {role}")];
                    if !peer.is_empty() {
                        details.push(format!("Peer {}", demo_text(&peer)));
                    }
                    if let Some(ms) = latency.filter(|_| connected) {
                        details.push(format!("Latency {ms} ms"));
                    }
                    ui.label(
                        RichText::new(details.join("  ·  "))
                            .size(12.0)
                            .color(p.text3),
                    );
                });
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let label = if enabled { "Disconnect" } else { "Connect" };
                if accent_button(ui, p, label).clicked() {
                    self.shared.enabled.store(!enabled, Ordering::SeqCst);
                    let _ = self.shared.cmd_tx.send(AppCmd::Reconnect);
                }
                if icon_button(ui, p, glyph::REFRESH, "Reconnect").clicked() {
                    self.shared.enabled.store(true, Ordering::SeqCst);
                    let _ = self.shared.cmd_tx.send(AppCmd::Reconnect);
                }
                if icon_button(ui, p, glyph::LOCK, "Lock all PCs").clicked() {
                    let _ = self.shared.cmd_tx.send(AppCmd::LockAll);
                }
                let mirroring = crate::input::is_mirroring();
                if role == Role::Master
                    && (connected || mirroring)
                    && icon_button(
                        ui,
                        p,
                        glyph::COPY,
                        if mirroring { "Stop mirroring" } else { "Mirror input" },
                    )
                    .clicked()
                {
                    crate::input::set_mirroring(&self.shared, !mirroring);
                }
                if icon_button(ui, p, glyph::DOCUMENT, "View log").clicked() {
                    self.page = Page::Log;
                }
            });
        });

        let _ = role;
        self.devices_section(ui, p, connected);

        section(ui, "This PC");
        let addresses = if self.addresses.is_empty() {
            "Unknown".to_string()
        } else {
            self.addresses.join(", ")
        };
        setting_row(
            ui,
            p,
            glyph::PC,
            "Network address",
            "Only needed for a manual connection.",
            |ui| {
                ui.label(
                    RichText::new(format!("{addresses}:{}", self.saved.listen_port)).color(p.text2),
                );
            },
        );
        let layout = describe_layout(&self.saved);
        let mut go_layout = false;
        setting_row(ui, p, glyph::DISPLAY, "Monitor setup", &layout, |ui| {
            go_layout = button(ui, "Change").clicked();
        });
        if go_layout {
            self.page = Page::Layout;
        }
        let shortcuts = format!(
            "Emergency release Ctrl + Alt + Esc · To slave: {} · To master: {}",
            self.saved.hotkey_to_slave.label(),
            self.saved.hotkey_to_master.label()
        );
        let mut go_keys = false;
        setting_row(ui, p, glyph::KEYBOARD, "Shortcuts", &shortcuts, |ui| {
            go_keys = button(ui, "Change").clicked();
        });
        if go_keys {
            self.page = Page::Shortcuts;
        }

        section(ui, "Good to know");
        info_bar(
            ui,
            p,
            InfoKind::Caution,
            "",
            "UAC prompts, Ctrl+Alt+Del and the sign-in screen cannot be controlled. Run InSwitch as administrator to control elevated apps.",
        );
    }

    fn page_connection(&mut self, ui: &mut Ui, p: &Palette) {
        let d = &mut self.draft;
        section(ui, "Role");
        setting_row(
            ui,
            p,
            glyph::PC,
            "This PC is the",
            "The master has the keyboard and mouse. The slave is controlled by it.",
            |ui| {
                combo(
                    ui,
                    "role",
                    &mut d.role,
                    &[Role::Master, Role::Slave],
                    |r| match r {
                        Role::Master => "Master (has keyboard and mouse)".into(),
                        Role::Slave => "Slave (is controlled)".into(),
                    },
                );
            },
        );

        if let Some(peer) = d.paired.clone() {
            section(ui, "Paired PC");
            let mut forget = false;
            let online = self.nearby.iter().any(|n| n.id == peer.id);
            setting_row(
                ui,
                p,
                glyph::LINK,
                &peer.name,
                &format!(
                    "{} · Paired with Connect, no code needed",
                    if online {
                        "On the network now"
                    } else {
                        "Not seen on the network"
                    }
                ),
                |ui| {
                    forget = button(ui, "Forget").clicked();
                },
            );
            if forget {
                self.forget_pairing();
                return;
            }
        }

        section(ui, "Manual connection");
        let mut toggle_manual = false;
        setting_row(
            ui,
            p,
            glyph::SETTINGS,
            "Connect with an IP address and code",
            "Only needed when the PCs cannot find each other, for example on different networks or when a firewall blocks discovery.",
            |ui| {
                toggle_manual =
                    button(ui, if self.show_manual { "Hide" } else { "Show" }).clicked();
            },
        );
        if toggle_manual {
            self.show_manual = !self.show_manual;
        }
        if !self.show_manual {
            return;
        }
        let d = &mut self.draft;
        if d.paired.is_some() {
            info_bar(
                ui,
                p,
                InfoKind::Info,
                "",
                "While a PC is paired, its key and announced address are used instead of the settings below.",
            );
        }
        if d.role == Role::Slave {
            setting_row(
                ui,
                p,
                glyph::NETWORK,
                "Master address",
                "IP address or name of the master, optionally with :port.",
                |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut d.peer)
                            .hint_text("192.168.1.20:45873")
                            .desired_width(240.0)
                            .margin(Margin::symmetric(8, 6)),
                    );
                },
            );
        }
        setting_row(
            ui,
            p,
            glyph::LINK,
            "Port",
            "TCP port the master listens on. Use the same port on both PCs.",
            |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.port_text)
                        .desired_width(100.0)
                        .margin(Margin::symmetric(8, 6)),
                );
            },
        );

        section(ui, "Pairing");
        let mut copied = false;
        let mut regenerated = false;
        let show = &mut self.show_code;
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(44.0);
                ui.add_space(2.0);
                icon_label(ui, glyph::KEY, 18.0, p.text);
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label("Pairing code");
                    ui.label(
                        RichText::new("Both PCs must use exactly the same code. It is never sent over the network.")
                            .size(12.0)
                            .color(p.text2),
                    );
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(32.0);
                let shown = if *show {
                    pretty_code(&d.pairing_code)
                } else {
                    "•••• •••• •••• ••••".into()
                };
                ui.label(RichText::new(shown).monospace().size(18.0));
                ui.add_space(12.0);
                let eye = if *show { glyph::HIDE } else { glyph::VIEW };
                if icon_button(ui, p, eye, if *show { "Hide" } else { "Show" }).clicked() {
                    *show = !*show;
                }
                if icon_button(ui, p, glyph::COPY, "Copy").clicked() {
                    ui.ctx().copy_text(d.pairing_code.clone());
                    copied = true;
                }
                if icon_button(ui, p, glyph::REFRESH, "New code").clicked() {
                    d.pairing_code = crate::config::random_code();
                    *show = true;
                    regenerated = true;
                }
            });
            if *show {
                ui.horizontal(|ui| {
                    ui.add_space(32.0);
                    ui.label(RichText::new("Type a code:").color(p.text2));
                    ui.add(
                        egui::TextEdit::singleline(&mut d.pairing_code)
                            .desired_width(280.0)
                            .font(egui::TextStyle::Monospace)
                            .margin(Margin::symmetric(8, 6)),
                    );
                });
            }
        });
        if copied {
            self.notify(NoticeKind::Info, "Pairing code copied to the clipboard.");
        }
        if regenerated {
            self.notify(
                NoticeKind::Info,
                "New code generated. Save, then enter the same code on the other PC.",
            );
        }

        ui.add_space(8.0);
        info_bar(
            ui,
            p,
            InfoKind::Info,
            "",
            "Traffic is encrypted with ChaCha20-Poly1305. If Windows Firewall asks, allow InSwitch on private networks.",
        );
    }

    fn page_layout(&mut self, ui: &mut Ui, p: &Palette) {
        let master = self.draft.role == Role::Master;
        let peer_name = self
            .saved
            .paired
            .as_ref()
            .map(|peer| peer.name.clone())
            .unwrap_or_else(|| {
                if master {
                    "Slave".into()
                } else {
                    "Master".into()
                }
            });
        let mine = local_screens(&self.monitors);
        let peer_known = !self.draft.peer_screens.is_empty();
        let peer = if peer_known {
            self.draft.peer_screens.clone()
        } else {
            crate::layout::placeholder_screen()
        };
        let (m_screens, s_screens) = if master {
            (mine.clone(), peer.clone())
        } else {
            (peer.clone(), mine.clone())
        };
        let offset = current_offset(&self.draft, &m_screens, &s_screens);

        ui.label(
            RichText::new(if master {
                format!(
                    "Drag {peer_name}'s screens to where they stand next to this PC's screens. \
                     The pointer moves between the PCs wherever the screens touch, \
                     just like moving to another monitor."
                )
            } else {
                format!(
                    "How this PC's screens sit next to {peer_name}'s. The pointer moves \
                     between the PCs wherever the screens touch."
                )
            })
            .color(p.text2),
        );
        ui.add_space(8.0);

        let (m_label, s_label) = if master {
            ("This PC".to_string(), peer_name.clone())
        } else {
            (peer_name.clone(), "This PC".to_string())
        };
        let model = CanvasModel {
            master: &m_screens,
            slave: &s_screens,
            offset,
            master_label: &m_label,
            slave_label: &s_label,
            slave_known: if master { peer_known } else { true },
            master_known: if master { true } else { peer_known },
        };
        let mut moved = None;
        card(ui, p, |ui| {
            moved = layout_editor(ui, p, &model, master, &mut self.layout_drag);
        });
        if let Some(new) = moved {
            self.draft.layout_offset = Some([new.0, new.1]);
            self.draft.edge = crate::layout::side_of(&m_screens, &s_screens, new);
        }
        if !peer_known {
            info_bar(
                ui,
                p,
                InfoKind::Info,
                "",
                &format!(
                    "{peer_name}'s real screens appear here once the two PCs have connected. \
                     Until then one screen stands in for them."
                ),
            );
        }

        if master {
            section(ui, "Quick placement");
            let mut place: Option<Edge> = None;
            setting_row(
                ui,
                p,
                glyph::DISPLAY,
                &format!("Put {peer_name}"),
                "Places its screens against that side of this PC's screens. Drag them to fine-tune.",
                |ui| {
                    for (edge, label) in [
                        (Edge::Bottom, "Below"),
                        (Edge::Top, "Above"),
                        (Edge::Right, "Right"),
                        (Edge::Left, "Left"),
                    ] {
                        if ui
                            .add(egui::Button::new(label).selected(self.draft.edge == edge).min_size(vec2(64.0, 32.0)))
                            .clicked()
                        {
                            place = Some(edge);
                        }
                    }
                },
            );
            if let Some(edge) = place {
                let auto = crate::layout::auto_offset(&m_screens, &s_screens, edge, None);
                let snapped = crate::layout::snap(&m_screens, &s_screens, auto, 0);
                self.draft.layout_offset = Some([snapped.0, snapped.1]);
                self.draft.edge = edge;
            }
        } else {
            info_bar(
                ui,
                p,
                InfoKind::Info,
                "",
                &format!(
                    "The arrangement is set on {peer_name}, the PC whose keyboard and mouse are used. \
                     Changes made there are sent to this PC."
                ),
            );
        }

        section(ui, "Monitors");
        let mut refresh = false;
        setting_row(
            ui,
            p,
            glyph::REFRESH,
            "Detect monitors",
            &format!(
                "{} monitor(s) found on this PC. Changes are picked up automatically.",
                self.monitors.len()
            ),
            |ui| {
                refresh = button(ui, "Detect").clicked();
            },
        );
        if refresh {
            self.monitors = monitors::list();
            self.monitors_at = Instant::now();
        }
    }

    fn page_transitions(&mut self, ui: &mut Ui, p: &Palette) {
        let d = &mut self.draft;
        if d.role == Role::Slave {
            info_bar(
                ui,
                p,
                InfoKind::Info,
                "",
                "Transition settings take effect on the master. This PC is a slave, so only the pointer speed below applies.",
            );
        }
        section(ui, "Switching to the slave");
        setting_row(
            ui,
            p,
            glyph::MOUSE,
            "Switch when the pointer reaches the edge",
            "Delay and double tap help avoid switching by accident.",
            |ui| {
                combo(
                    ui,
                    "mode",
                    &mut d.transition_mode,
                    &TransitionMode::ALL,
                    |m| m.label().into(),
                );
            },
        );
        if d.transition_mode == TransitionMode::Delay {
            setting_row(
                ui,
                p,
                glyph::TIMER,
                "Delay",
                "Keep pushing against the edge this long.",
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut d.transition_delay_ms, 50..=1500)
                            .suffix(" ms")
                            .step_by(50.0),
                    );
                },
            );
        }
        setting_row(
            ui,
            p,
            glyph::FULLSCREEN,
            "Corner dead zone",
            "Pixels at each end of the edge that never switch, so screen corners stay usable.",
            |ui| {
                ui.add(egui::Slider::new(&mut d.corner_dead_zone, 0..=300).suffix(" px"));
            },
        );
        setting_row(
            ui,
            p,
            glyph::KEYBOARD,
            "Require a key to be held",
            "Only switch while this key is held down.",
            |ui| {
                combo(
                    ui,
                    "modifier",
                    &mut d.require_modifier,
                    &Modifier::ALL,
                    |m| m.label().into(),
                );
            },
        );
        setting_row(
            ui,
            p,
            glyph::MOUSE,
            "Don't switch while a mouse button is held",
            "Prevents dragging windows or files onto the slave by accident.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.block_while_button_down);
            },
        );
        setting_row(
            ui,
            p,
            glyph::FULLSCREEN,
            "Don't switch during full-screen apps",
            "Games, presentations and other full-screen apps keep the pointer.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.block_when_fullscreen);
            },
        );
        let mut idle_on = d.idle_return_secs > 0;
        setting_row(
            ui,
            p,
            glyph::TIMER,
            "Return to the master when idle",
            "Gives control back to the master after no mouse or keyboard input for a while.",
            |ui| {
                if toggle_with_caption(ui, p, &mut idle_on).changed() {
                    d.idle_return_secs = if idle_on { 60 } else { 0 };
                }
            },
        );
        if d.idle_return_secs > 0 {
            setting_row(
                ui,
                p,
                glyph::TIMER,
                "Idle time",
                "How long without input before returning.",
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut d.idle_return_secs, 5..=1800)
                            .logarithmic(true)
                            .suffix(" s"),
                    );
                },
            );
        }
        setting_row(
            ui,
            p,
            glyph::KEYBOARD,
            "Forward input from other software",
            "Also sends keys and clicks created by apps (remote desktop, macro and accessibility tools) to the slave.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.forward_synthetic);
            },
        );

        section(ui, "Pointer");
        setting_row(
            ui,
            p,
            glyph::MOUSE,
            "Ripple where the pointer arrives",
            "Shows expanding rings so the pointer is easy to find after switching.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.cursor_ripple);
            },
        );
        setting_row(
            ui,
            p,
            glyph::HIDE,
            "Hide the pointer on the PC you switch away from",
            "It comes back when that PC's own mouse moves or control returns.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.hide_cursor_away);
            },
        );
        setting_row(
            ui,
            p,
            glyph::KEYBOARD,
            "Shortcut switch puts the pointer at",
            "Where the slave's pointer appears when a shortcut switches to it.",
            |ui| {
                combo(
                    ui,
                    "hotkey-cursor",
                    &mut d.hotkey_cursor,
                    &HotkeyCursor::ALL,
                    |c| c.label().into(),
                );
            },
        );
        setting_row(
            ui,
            p,
            glyph::SYNC,
            "Remember whether edge switching is on",
            "Keeps the choice made with the edge-switching shortcut after a restart.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.remember_edge_choice);
            },
        );

        section(ui, "When this PC is the slave");
        setting_row(
            ui,
            p,
            glyph::MOUSE,
            "Pointer speed",
            "Speed of the pointer on this PC relative to the master's mouse.",
            |ui| {
                ui.add(
                    egui::Slider::new(&mut d.slave_speed, 25..=400)
                        .suffix(" %")
                        .step_by(5.0),
                );
            },
        );
    }

    fn page_shortcuts(&mut self, ui: &mut Ui, p: &Palette) {
        let d = &mut self.draft;
        section(ui, "Always available");
        setting_row(
            ui,
            p,
            glyph::WARNING,
            "Emergency release",
            "Gives control back to the local PC immediately, on either PC.",
            |ui| {
                key_caps(ui, p, &["Ctrl", "Alt", "Esc"]);
            },
        );
        section(ui, "Switching (master)");
        hotkey_row(
            ui,
            p,
            "hk-slave",
            "Switch to the slave",
            "Jump to the middle of the slave's screen without moving to the edge.",
            &mut d.hotkey_to_slave,
        );
        hotkey_row(
            ui,
            p,
            "hk-master",
            "Return to the master",
            "Take control back and put the pointer in the middle of the master's monitor.",
            &mut d.hotkey_to_master,
        );
        hotkey_row(
            ui,
            p,
            "hk-edges",
            "Turn edge switching on or off",
            "While off, the pointer stays on this PC at the screen edge. Shortcuts still switch.",
            &mut d.hotkey_toggle_edges,
        );
        section(ui, "Controlled PC (master)");
        hotkey_row(
            ui,
            p,
            "hk-lock",
            "Lock",
            "Locks the PC you are controlling: the slave while you control it, otherwise this PC.",
            &mut d.hotkey_lock,
        );
        hotkey_row(
            ui,
            p,
            "hk-taskmgr",
            "Ctrl + Alt + Del on the slave",
            "Windows keeps Ctrl + Alt + Del for itself, so this opens Task Manager on the slave instead.",
            &mut d.hotkey_task_manager,
        );
        ui.add_space(8.0);
        info_bar(
            ui,
            p,
            InfoKind::Info,
            "",
            "Shortcuts need Ctrl, Alt or Win. Pick a combination other apps don't use.",
        );
    }

    fn page_clipboard(&mut self, ui: &mut Ui, p: &Palette) {
        let d = &mut self.draft;
        section(ui, "Clipboard");
        setting_row(
            ui,
            p,
            glyph::PASTE,
            "Share the clipboard",
            "Copy on one PC, paste on the other. Turn this on on both PCs.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.clipboard);
            },
        );
        ui.add_enabled_ui(d.clipboard, |ui| {
            setting_row(ui, p, glyph::TEXT, "Text", "Plain text up to 2 MB.", |ui| {
                toggle_with_caption(ui, p, &mut d.clipboard_text);
            });
            setting_row(
                ui,
                p,
                glyph::IMAGE,
                "Images",
                "Screenshots and pictures, sent as PNG up to 16 MB.",
                |ui| {
                    toggle_with_caption(ui, p, &mut d.clipboard_images);
                },
            );
            setting_row(
                ui,
                p,
                glyph::FOLDER,
                "Files and folders",
                "Copy files in Explorer on one PC, then press Ctrl+V on the other. They are saved in Downloads\\InSwitch. Turn this on on both PCs.",
                |ui| {
                    toggle_with_caption(ui, p, &mut d.clipboard_files);
                },
            );
            ui.add_enabled_ui(d.clipboard_files, |ui| {
                setting_row(
                    ui,
                    p,
                    glyph::DOCUMENT,
                    "Largest copy",
                    "Bigger copies are skipped, so a mistaken copy of a huge folder does not fill the disk.",
                    |ui| {
                        ui.add(
                            egui::DragValue::new(&mut d.file_copy_limit_mb)
                                .range(1..=102_400)
                                .speed(16)
                                .suffix(" MB"),
                        );
                    },
                );
            });
        });
        let folder = crate::files::download_root();
        setting_row(
            ui,
            p,
            glyph::FOLDER,
            "Received files",
            &if demo_mode() {
                r"%USERPROFILE%\Downloads\InSwitch".to_string()
            } else {
                folder.display().to_string()
            },
            |ui| {
                if button(ui, "Open folder").clicked() {
                    let _ = std::fs::create_dir_all(&folder);
                    let _ = std::process::Command::new("explorer").arg(&folder).spawn();
                }
            },
        );

        section(ui, "Sync");
        let shared = self.shared.clone();
        setting_row(
            ui,
            p,
            glyph::SYNC,
            "Lock all PCs now",
            "Locks this PC and asks the connected PC to lock too.",
            |ui| {
                if button(ui, "Lock all").clicked() {
                    let _ = shared.cmd_tx.send(AppCmd::LockAll);
                }
            },
        );
    }

    fn page_general(&mut self, ui: &mut Ui, p: &Palette) {
        let d = &mut self.draft;
        section(ui, "This PC");
        let hint = crate::config::computer_name();
        setting_row(
            ui,
            p,
            glyph::PC,
            "Name",
            "How this PC appears to other PCs on the network.",
            |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut d.device_name)
                        .hint_text(hint)
                        .desired_width(240.0)
                        .margin(Margin::symmetric(8, 6)),
                );
            },
        );
        section(ui, "Startup");
        setting_row(
            ui,
            p,
            glyph::POWER,
            "Start with Windows",
            "Runs InSwitch in the tray when you sign in.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.start_with_windows);
            },
        );
        setting_row(
            ui,
            p,
            glyph::MINIMIZE,
            "Start minimised to the tray",
            "Don't show this window when InSwitch starts.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.start_minimized);
            },
        );
        setting_row(
            ui,
            p,
            glyph::LINK,
            "Connect when InSwitch starts",
            "Off: it starts paused. Connect from Home or the tray icon.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.start_connected);
            },
        );
        section(ui, "Miscellaneous");
        setting_row(
            ui,
            p,
            glyph::PC,
            "Pause while Remote Desktop is used",
            "No switching while this PC is controlled through a Remote Desktop session.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.pause_in_remote_desktop);
            },
        );
        section(ui, "Appearance");
        setting_row(
            ui,
            p,
            glyph::COLOR,
            "App theme",
            "Accent colour follows your Windows settings.",
            |ui| {
                combo(ui, "theme", &mut d.theme, &Theme::ALL, |t| t.label().into());
            },
        );
        section(ui, "Files");
        let path = self.shared.config_path.clone();
        setting_row(
            ui,
            p,
            glyph::FOLDER,
            "Settings folder",
            &path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            |ui| {
                if button(ui, "Open folder").clicked() {
                    if let Some(dir) = path.parent() {
                        let _ = std::process::Command::new("explorer").arg(dir).spawn();
                    }
                }
            },
        );
        self.updates_section(ui, p);
        section(ui, "About");
        setting_row(
            ui,
            p,
            glyph::INFO,
            "InSwitch",
            concat!(
                "Version ",
                env!("CARGO_PKG_VERSION"),
                " · Encrypted keyboard, mouse and clipboard sharing"
            ),
            |_| {},
        );
    }

    fn page_log(&mut self, ui: &mut Ui, p: &Palette) {
        let logs = self.shared.logs_text();
        let mut copied = false;
        ui.horizontal(|ui| {
            if icon_button(ui, p, glyph::COPY, "Copy log").clicked() {
                ui.ctx().copy_text(logs.clone());
                copied = true;
            }
            if icon_button(ui, p, glyph::FOLDER, "Open log file").clicked() {
                let file = self.shared.config_path.with_file_name("inswitch.log");
                let _ = std::process::Command::new("notepad").arg(file).spawn();
            }
        });
        if copied {
            self.notify(NoticeKind::Info, "Log copied to the clipboard.");
        }
        ui.add_space(8.0);
        card(ui, p, |ui| {
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - 20.0).max(300.0))
                .auto_shrink([false, true])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(if logs.is_empty() {
                            "No events yet."
                        } else {
                            &logs
                        })
                        .monospace()
                        .color(p.text2),
                    );
                });
        });
    }
}

fn key_caps(ui: &mut Ui, p: &Palette, keys: &[&str]) {
    // Right-to-left layout: add in reverse so they read left to right.
    for (i, key) in keys.iter().rev().enumerate() {
        if i > 0 {
            ui.label(RichText::new("+").color(p.text3));
        }
        Frame::new()
            .fill(p.control)
            .stroke(stroke(1.0, p.control_stroke))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.label(RichText::new(*key).size(13.0));
            });
    }
}

fn hotkey_row(ui: &mut Ui, p: &Palette, id: &str, title: &str, description: &str, hk: &mut Hotkey) {
    card(ui, p, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(44.0);
            ui.add_space(2.0);
            icon_label(ui, glyph::KEYBOARD, 18.0, p.text);
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(title);
                ui.label(RichText::new(description).size(12.0).color(p.text2));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(hk.label())
                        .family(semibold())
                        .color(if hk.enabled() { p.text } else { p.text3 }),
                );
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(32.0);
            hotkey_editor(ui, p, id, hk);
        });
    });
}

/// Modifier chips, key list and Clear button for one shortcut.
fn hotkey_editor(ui: &mut Ui, p: &Palette, id: &str, hk: &mut Hotkey) {
    {
        {
            for (label, flag) in [
                ("Ctrl", &mut hk.ctrl),
                ("Alt", &mut hk.alt),
                ("Shift", &mut hk.shift),
                ("Win", &mut hk.win),
            ] {
                let chip = egui::Button::new(label)
                    .selected(*flag)
                    .min_size(vec2(56.0, 30.0));
                if ui.add(chip).clicked() {
                    *flag = !*flag;
                }
            }
            ui.label(RichText::new("+").color(p.text3));
            egui::ComboBox::from_id_salt(id)
                .selected_text(crate::config::key_label(hk.key))
                .width(140.0)
                .height(320.0)
                .show_ui(ui, |ui| {
                    for (code, label) in HOTKEY_KEYS {
                        ui.selectable_value(&mut hk.key, *code, *label);
                    }
                });
            if hk.enabled() && button(ui, "Clear").clicked() {
                *hk = Hotkey::default();
            }
        }
    }
}

fn vk_name(vk: u16) -> String {
    match vk {
        0x10 | 0xA0 | 0xA1 => "Shift".into(),
        0x11 | 0xA2 | 0xA3 => "Ctrl".into(),
        0x12 | 0xA4 | 0xA5 => "Alt".into(),
        0x5B | 0x5C => "Win".into(),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        other => crate::config::key_label(other as u32),
    }
}

/// Key presses of a macro, such as "Ctrl C Tab H e l l o".
fn keys_summary(keys: &[MacroKey]) -> String {
    let pressed: Vec<String> = keys.iter().filter(|k| k.down).map(|k| vk_name(k.vk)).collect();
    if pressed.is_empty() {
        return "No keys".into();
    }
    let mut text = String::new();
    for (i, key) in pressed.iter().enumerate() {
        if text.len() > 90 {
            text.push_str(&format!(" … ({} keys)", pressed.len()));
            return text;
        }
        if i > 0 {
            text.push(' ');
        }
        text.push_str(key);
    }
    text
}

fn side_phrase(edge: Edge) -> &'static str {
    match edge {
        Edge::Left => "to the left of",
        Edge::Right => "to the right of",
        Edge::Top => "above",
        Edge::Bottom => "below",
    }
}

fn describe_layout(cfg: &Config) -> String {
    let peer = cfg
        .paired
        .as_ref()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| match cfg.role {
            Role::Master => "The slave".into(),
            Role::Slave => "The master".into(),
        });
    match cfg.role {
        Role::Master => format!("{peer} is {} this PC.", side_phrase(cfg.edge)),
        Role::Slave => format!("This PC is {} {peer}.", side_phrase(cfg.edge)),
    }
}

fn local_screens(monitors: &[Monitor]) -> Vec<ScreenRect> {
    monitors
        .iter()
        .map(|m| ScreenRect {
            left: m.left,
            top: m.top,
            right: m.right,
            bottom: m.bottom,
            primary: m.primary,
        })
        .collect()
}

/// The saved placement, or the automatic one next to the configured side.
fn current_offset(cfg: &Config, master: &[ScreenRect], slave: &[ScreenRect]) -> (i32, i32) {
    match cfg.layout_offset {
        Some([x, y]) => (x, y),
        None => {
            let auto = crate::layout::auto_offset(master, slave, cfg.edge, None);
            crate::layout::snap(master, slave, auto, 0)
        }
    }
}

struct CanvasModel<'a> {
    master: &'a [ScreenRect],
    slave: &'a [ScreenRect],
    offset: (i32, i32),
    master_label: &'a str,
    slave_label: &'a str,
    master_known: bool,
    slave_known: bool,
}

/// Both PCs' screens on one canvas. With `editable`, the slave's screens can
/// be dragged; they snap against the master's. Returns the new placement
/// when a drag ends.
fn layout_editor(
    ui: &mut Ui,
    p: &Palette,
    model: &CanvasModel,
    editable: bool,
    drag: &mut Option<(f32, f32)>,
) -> Option<(i32, i32)> {
    use crate::layout::{bounds, shared_edges, snap};
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 380.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(6), p.canvas);

    let (Some(mb), Some(sb)) = (bounds(model.master), bounds(model.slave)) else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "No monitors detected",
            FontId::proportional(14.0),
            p.text2,
        );
        return None;
    };

    // Both desktops at their saved placement, with a margin. The saved
    // placement only changes when a drag ends, so the view keeps still
    // while dragging.
    let content = bounds(&[mb, sb.moved(model.offset)]).unwrap_or(mb);
    let margin = content.width().max(content.height()) as f32 * 0.14;
    let world = (
        content.left as f32 - margin,
        content.top as f32 - margin,
        content.right as f32 + margin,
        content.bottom as f32 + margin,
    );
    let world_w = world.2 - world.0;
    let world_h = world.3 - world.1;
    let scale = ((rect.width() - 24.0) / world_w).min((rect.height() - 64.0) / world_h);
    let origin = rect.center() - vec2(world_w * scale / 2.0, world_h * scale / 2.0);
    let to_screen = |x: f32, y: f32| origin + vec2((x - world.0) * scale, (y - world.1) * scale);
    let screen_rect = |r: &ScreenRect| {
        Rect::from_min_max(
            to_screen(r.left as f32, r.top as f32),
            to_screen(r.right as f32, r.bottom as f32),
        )
    };
    let magnet = (14.0 / scale) as i32;

    let shown = match drag {
        Some((x, y)) => snap(
            model.master,
            model.slave,
            (x.round() as i32, y.round() as i32),
            magnet,
        ),
        None => model.offset,
    };

    // Dragging the slave's screens.
    let mut result = None;
    if editable {
        let group = screen_rect(&sb.moved(shown));
        let response = ui.interact(group, ui.id().with("slave-screens"), Sense::drag());
        if response.drag_started() {
            *drag = Some((model.offset.0 as f32, model.offset.1 as f32));
        }
        if response.dragged() {
            if let Some((x, y)) = drag.as_mut() {
                let d = response.drag_delta();
                *x += d.x / scale;
                *y += d.y / scale;
            }
        }
        if response.drag_stopped() {
            if let Some((x, y)) = drag.take() {
                let moved_px = vec2(
                    (x - model.offset.0 as f32) * scale,
                    (y - model.offset.1 as f32) * scale,
                )
                .length();
                // A click without movement changes nothing.
                if moved_px > 3.0 {
                    result = Some(snap(
                        model.master,
                        model.slave,
                        (x.round() as i32, y.round() as i32),
                        magnet,
                    ));
                }
            }
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
    }

    // Each group's name goes on the side facing away from the other group.
    let slave_below = sb.moved(shown).center().1 >= mb.center().1;
    let draw_group = |screens: &[ScreenRect],
                      offset: (i32, i32),
                      label: &str,
                      peer: bool,
                      known: bool,
                      label_below: bool| {
        for (i, s) in screens.iter().enumerate() {
            let r = screen_rect(&s.moved(offset)).shrink(1.5);
            let (fill, edge) = if peer {
                (p.accent_soft, stroke(1.5, p.accent))
            } else {
                (p.monitor, stroke(1.0, p.control_stroke))
            };
            painter.rect_filled(r, CornerRadius::same(3), fill);
            painter.rect_stroke(r, CornerRadius::same(3), edge, StrokeKind::Inside);
            let number = if known {
                (i + 1).to_string()
            } else {
                "?".to_string()
            };
            let big = (r.height() * 0.34).clamp(12.0, 34.0);
            painter.text(
                r.center() - vec2(0.0, if r.height() > 60.0 { big * 0.2 } else { 0.0 }),
                Align2::CENTER_CENTER,
                number,
                FontId::new(big, semibold()),
                p.text,
            );
            if r.height() > 60.0 && r.width() > 70.0 && known {
                painter.text(
                    r.center() + vec2(0.0, big * 0.6),
                    Align2::CENTER_CENTER,
                    format!(
                        "{}×{}{}",
                        s.width(),
                        s.height(),
                        if s.primary { " · main" } else { "" }
                    ),
                    FontId::proportional(10.5),
                    p.text2,
                );
            }
        }
        if let Some(b) = bounds(screens) {
            let r = screen_rect(&b.moved(offset));
            let (pos, align) = if label_below {
                (pos2(r.left() + 2.0, r.bottom() + 3.0), Align2::LEFT_TOP)
            } else {
                (pos2(r.left() + 2.0, r.top() - 3.0), Align2::LEFT_BOTTOM)
            };
            painter.text(
                pos,
                align,
                label,
                FontId::new(12.0, semibold()),
                if peer { p.accent } else { p.text2 },
            );
        }
    };
    draw_group(
        model.master,
        (0, 0),
        model.master_label,
        !editable,
        model.master_known,
        !slave_below,
    );
    draw_group(
        model.slave,
        shown,
        model.slave_label,
        editable,
        model.slave_known,
        slave_below,
    );

    // Where the pointer crosses.
    let edges = shared_edges(model.master, model.slave, shown);
    for (a, b) in &edges {
        painter.line_segment(
            [
                to_screen(a.0 as f32, a.1 as f32),
                to_screen(b.0 as f32, b.1 as f32),
            ],
            stroke(4.0, p.success),
        );
    }
    let hint = if edges.is_empty() {
        "The screens don't touch, so the pointer can't cross. Drag them together."
    } else if editable {
        "Green lines show where the pointer crosses. Drag to move the screens."
    } else {
        "Green lines show where the pointer crosses."
    };
    painter.text(
        pos2(rect.left() + 12.0, rect.bottom() - 10.0),
        Align2::LEFT_BOTTOM,
        hint,
        FontId::proportional(11.5),
        if edges.is_empty() {
            p.critical
        } else {
            p.text2
        },
    );
    if drag.is_some() {
        ui.ctx().request_repaint();
    }
    result
}

/// Debug builds with INPUTSWITCH_DEMO set show sample network addresses, for
/// screenshots of two copies running on one PC.
fn demo_mode() -> bool {
    cfg!(debug_assertions) && std::env::var_os("INPUTSWITCH_DEMO").is_some()
}

fn demo_text(text: &str) -> String {
    if demo_mode() {
        let mut out = text.replace("127.0.0.1", "192.168.1.21");
        if let Some(i) = out.find("192.168.1.21:") {
            let end = out[i + 13..].find(|c: char| !c.is_ascii_digit()).map(|e| i + 13 + e).unwrap_or(out.len());
            out.replace_range(i + 13..end, "46901");
        }
        out
    } else {
        text.to_string()
    }
}

fn local_addresses() -> Vec<String> {
    let mut out = Vec::new();
    // Connecting a UDP socket sends nothing; it only picks the outgoing interface.
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                if !addr.ip().is_loopback() {
                    out.push(addr.ip().to_string());
                }
            }
        }
    }
    if out.is_empty() {
        if let Ok(name) = std::env::var("COMPUTERNAME") {
            out.push(name);
        }
    }
    out
}

fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

// ---------------------------------------------------------------------------
// Easy pairing
// ---------------------------------------------------------------------------

impl App {
    /// Paired PC and the PCs found on the network, with a Connect button each.
    fn devices_section(&mut self, ui: &mut Ui, p: &Palette, connected: bool) {
        let own_id = self.saved.device_id.clone();
        if let Some(peer) = self.saved.paired.clone() {
            section(ui, "Paired PC");
            let online = self.nearby.iter().any(|n| n.id == peer.id);
            let relation = if self.saved.role == Role::Master {
                format!("This PC's keyboard and mouse control {}", peer.name)
            } else {
                format!("{} controls this PC", peer.name)
            };
            let status = if connected {
                "connected"
            } else if online {
                "on the network, connecting"
            } else {
                "not found on the network. Is InSwitch running there?"
            };
            let mut forget = false;
            setting_row(
                ui,
                p,
                glyph::LINK,
                &peer.name,
                &format!("{relation} · {status}"),
                |ui| {
                    forget = button(ui, "Forget").clicked();
                },
            );
            if forget {
                self.forget_pairing();
                return;
            }
        }

        if connected {
            // Already connected: no need to keep looking for other PCs.
            return;
        }
        let paired_id = self.saved.paired.as_ref().map(|p| p.id.clone());
        let others: Vec<NearbyPeer> = self
            .nearby
            .iter()
            .filter(|n| paired_id.as_deref() != Some(n.id.as_str()))
            .cloned()
            .collect();
        section(
            ui,
            if paired_id.is_some() {
                "Other PCs on your network"
            } else {
                "Connect to a PC"
            },
        );
        if others.is_empty() {
            card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(44.0);
                    ui.add_space(2.0);
                    ui.add(egui::Spinner::new().size(18.0).color(p.accent));
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label("Looking for PCs running InSwitch…");
                        ui.label(
                            RichText::new(
                                "Start InSwitch on the other PC and it appears here within a few seconds. \
                                 If it doesn't, allow InSwitch through Windows Firewall on private networks on both PCs.",
                            )
                            .size(12.0)
                            .color(p.text2),
                        );
                    });
                });
            });
            return;
        }
        for peer in others {
            let state = if !own_id.is_empty() && peer.paired_with == own_id {
                "Was paired with this PC. Connect to pair again"
            } else if !peer.paired_with.is_empty() {
                "Paired with another PC"
            } else {
                "Ready to connect"
            };
            let mut clicked = false;
            setting_row(
                ui,
                p,
                glyph::PC,
                &peer.name,
                &format!("{} · {} · {state}", peer.ip, peer.role),
                |ui| {
                    clicked = accent_button(ui, p, "Connect").clicked();
                },
            );
            if clicked {
                self.connect_dialog = Some(ConnectDialog {
                    target: peer.clone(),
                    i_control: true,
                    side: Edge::Right,
                });
            }
        }
    }

    fn pairing_dialogs(&mut self, ctx: &egui::Context, p: &Palette) {
        let frame = Frame::new()
            .fill(p.card)
            .stroke(stroke(1.0, p.card_stroke))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(24));
        let backdrop = Color32::from_black_alpha(if p.dark { 150 } else { 90 });

        // Another PC asks to pair with this one.
        let incoming = self
            .shared
            .pairing
            .lock()
            .unwrap()
            .incoming
            .as_ref()
            .map(|i| (i.name.clone(), i.ip, i.verify.clone(), i.other_is_master));
        if let Some((name, ip, verify, other_is_master)) = incoming {
            let mut decision = None;
            egui::Modal::new(egui::Id::new("pair-incoming"))
                .frame(frame)
                .backdrop_color(backdrop)
                .show(ctx, |ui| {
                    ui.set_width(440.0);
                    dialog_title(ui, &format!("Connect to {name}?"));
                    ui.label(
                        RichText::new(if other_is_master {
                            format!("{name} ({ip}) wants to control this PC with its keyboard and mouse.")
                        } else {
                            format!("{name} ({ip}) wants this PC's keyboard and mouse to control it.")
                        })
                        .color(p.text2),
                    );
                    ui.add_space(14.0);
                    verify_block(ui, p, &verify, &name);
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        if accent_button(ui, p, "Accept").clicked() {
                            decision = Some(true);
                        }
                        if button(ui, "Decline").clicked() {
                            decision = Some(false);
                        }
                    });
                });
            if let Some(accept) = decision {
                if let Some(request) = self.shared.pairing.lock().unwrap().incoming.as_ref() {
                    request.answer(accept);
                }
            }
            return;
        }

        // Progress of a pairing started here.
        let outgoing = self.shared.pairing.lock().unwrap().outgoing.clone();
        if let Some(state) = outgoing {
            let mut close = false;
            egui::Modal::new(egui::Id::new("pair-outgoing"))
                .frame(frame)
                .backdrop_color(backdrop)
                .show(ctx, |ui| {
                    ui.set_width(440.0);
                    match &state {
                        Outgoing::Connecting { name } => {
                            dialog_title(ui, &format!("Connecting to {name}"));
                            spinner_line(ui, p, &format!("Contacting {name}…"));
                        }
                        Outgoing::Waiting { name, verify } => {
                            dialog_title(ui, &format!("Accept on {name}"));
                            ui.label(
                                RichText::new(format!(
                                    "A request is showing on {name}. Click Accept there."
                                ))
                                .color(p.text2),
                            );
                            ui.add_space(14.0);
                            verify_block(ui, p, verify, name);
                            ui.add_space(12.0);
                            spinner_line(ui, p, "Waiting for an answer (up to a minute)…");
                        }
                        Outgoing::Done { name, ok, message } => {
                            if *ok {
                                ui.horizontal(|ui| {
                                    icon_label(ui, glyph::CHECK, 22.0, p.success);
                                    dialog_title(ui, &format!("Connected to {name}"));
                                });
                                ui.label(RichText::new(message).color(p.text2));
                                ui.label(
                                    RichText::new(
                                        "The two PCs find and reconnect to each other automatically from now on, even if their IP addresses change.",
                                    )
                                    .color(p.text2),
                                );
                            } else {
                                ui.horizontal(|ui| {
                                    icon_label(ui, glyph::ERROR, 22.0, p.critical);
                                    dialog_title(ui, &format!("Could not connect to {name}"));
                                });
                                ui.label(RichText::new(message).color(p.text2));
                            }
                            ui.add_space(16.0);
                            if accent_button(ui, p, "OK").clicked() {
                                close = true;
                            }
                            return;
                        }
                    }
                    ui.add_space(16.0);
                    if button(ui, "Hide").clicked() {
                        close = true;
                    }
                });
            if close {
                self.shared.pairing.lock().unwrap().outgoing = None;
            }
            return;
        }

        // Choosing how to connect to a PC from the list.
        let mut start = false;
        let mut cancel = false;
        if let Some(dialog) = self.connect_dialog.as_mut() {
            let name = dialog.target.name.clone();
            egui::Modal::new(egui::Id::new("pair-setup"))
                .frame(frame)
                .backdrop_color(backdrop)
                .show(ctx, |ui| {
                    ui.set_width(480.0);
                    dialog_title(ui, &format!("Connect to {name}"));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Which keyboard and mouse do you want to use?")
                            .family(semibold()),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 8.0) / 2.0;
                        if choice_tile(
                            ui,
                            p,
                            dialog.i_control,
                            glyph::KEYBOARD,
                            "This PC's",
                            &format!("This PC controls {name}"),
                            w,
                        )
                        .clicked()
                        {
                            dialog.i_control = true;
                        }
                        if choice_tile(
                            ui,
                            p,
                            !dialog.i_control,
                            glyph::PC,
                            &format!("{name}'s"),
                            &format!("{name} controls this PC"),
                            w,
                        )
                        .clicked()
                        {
                            dialog.i_control = false;
                        }
                    });
                    ui.add_space(14.0);
                    ui.label(RichText::new(format!("Where is {name} placed?")).family(semibold()));
                    ui.label(
                        RichText::new(format!(
                            "The pointer crosses to {name} on that side. You can fine-tune it later in Monitor setup."
                        ))
                        .size(12.0)
                        .color(p.text2),
                    );
                    ui.add_space(6.0);
                    side_picker(ui, p, &mut dialog.side, &name);
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        if accent_button(ui, p, "Connect").clicked() {
                            start = true;
                        }
                        if button(ui, "Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
        }
        if start {
            if let Some(dialog) = self.connect_dialog.take() {
                crate::pairing::connect(
                    self.shared.clone(),
                    dialog.target,
                    dialog.i_control,
                    dialog.side,
                );
            }
        } else if cancel {
            self.connect_dialog = None;
        }
    }
}

fn dialog_title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).family(semibold()).size(20.0));
}

fn spinner_line(ui: &mut Ui, p: &Palette, text: &str) {
    ui.horizontal(|ui| {
        ui.add(egui::Spinner::new().size(16.0).color(p.accent));
        ui.label(RichText::new(text).color(p.text2));
    });
}

/// The six digits both PCs show during pairing.
fn verify_block(ui: &mut Ui, p: &Palette, verify: &str, other: &str) {
    Frame::new()
        .fill(p.canvas)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(verify)
                        .family(semibold())
                        .size(32.0)
                        .color(p.accent),
                );
                ui.label(
                    RichText::new(format!(
                        "{other} shows the same numbers. If they differ, don't continue."
                    ))
                    .size(12.0)
                    .color(p.text2),
                );
            });
        });
}

/// A large selectable option with an icon, title and subtitle.
fn choice_tile(
    ui: &mut Ui,
    p: &Palette,
    selected: bool,
    glyph: &str,
    title: &str,
    subtitle: &str,
    width: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 72.0), Sense::click());
    let painter = ui.painter();
    let fill = if selected {
        p.accent_soft
    } else if response.hovered() {
        p.control_hover
    } else {
        p.control
    };
    painter.rect_filled(rect, CornerRadius::same(6), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        if selected {
            stroke(2.0, p.accent)
        } else {
            stroke(1.0, p.control_stroke)
        },
        StrokeKind::Inside,
    );
    painter.text(
        pos2(rect.left() + 18.0, rect.center().y),
        Align2::LEFT_CENTER,
        glyph,
        icon_font(20.0),
        if selected { p.accent } else { p.text },
    );
    painter.text(
        pos2(rect.left() + 50.0, rect.center().y - 9.0),
        Align2::LEFT_CENTER,
        title,
        FontId::new(14.0, semibold()),
        p.text,
    );
    painter.text(
        pos2(rect.left() + 50.0, rect.center().y + 10.0),
        Align2::LEFT_CENTER,
        subtitle,
        FontId::proportional(12.0),
        p.text2,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Picks where the other PC stands: a cross of tiles around "This PC".
fn side_picker(ui: &mut Ui, p: &Palette, side: &mut Edge, other: &str) {
    let tile = vec2(110.0, 44.0);
    let gap = 6.0;
    let total = vec2(tile.x * 3.0 + gap * 2.0, tile.y * 3.0 + gap * 2.0);
    ui.horizontal(|ui| {
        ui.add_space(((ui.available_width() - total.x) / 2.0).max(0.0));
        let (area, _) = ui.allocate_exact_size(total, Sense::hover());
        let cell = |col: f32, row: f32| {
            Rect::from_min_size(
                area.min + vec2(col * (tile.x + gap), row * (tile.y + gap)),
                tile,
            )
        };
        let centre = cell(1.0, 1.0);
        ui.painter()
            .rect_filled(centre, CornerRadius::same(4), p.monitor);
        ui.painter().rect_stroke(
            centre,
            CornerRadius::same(4),
            stroke(1.0, p.control_stroke),
            StrokeKind::Inside,
        );
        ui.painter().text(
            centre.center(),
            Align2::CENTER_CENTER,
            "This PC",
            FontId::new(13.0, semibold()),
            p.text,
        );
        for (edge, col, row, label) in [
            (Edge::Top, 1.0, 0.0, "Above"),
            (Edge::Left, 0.0, 1.0, "Left"),
            (Edge::Right, 2.0, 1.0, "Right"),
            (Edge::Bottom, 1.0, 2.0, "Below"),
        ] {
            let r = cell(col, row);
            let id = ui.id().with(("side", label));
            let response = ui.interact(r, id, Sense::click());
            let selected = *side == edge;
            let fill = if selected {
                p.accent
            } else if response.hovered() {
                p.control_hover
            } else {
                p.control
            };
            ui.painter().rect_filled(r, CornerRadius::same(4), fill);
            if !selected {
                ui.painter().rect_stroke(
                    r,
                    CornerRadius::same(4),
                    stroke(1.0, p.control_stroke),
                    StrokeKind::Inside,
                );
            }
            let text = if selected {
                other.to_string()
            } else {
                label.to_string()
            };
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(13.0),
                if selected { p.on_accent } else { p.text },
            );
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *side = edge;
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Security
// ---------------------------------------------------------------------------

/// Restarts InSwitch with administrator rights. False when Windows'
/// consent prompt was refused.
fn restart_as_admin(shared: &Shared) -> bool {
    if !crate::platform::relaunch_as_admin() {
        return false;
    }
    shared.log("Restarting as administrator");
    shared.request_exit();
    request_exit();
    crate::force_exit_after(Duration::from_millis(1500));
    true
}

impl App {
    fn page_security(&mut self, ui: &mut Ui, p: &Palette) {
        let elevated = self.elevated;
        let nearby: Vec<String> = self.nearby.iter().map(|n| n.name.clone()).collect();
        let peer_name = self
            .saved
            .paired
            .as_ref()
            .map(|peer| peer.name.clone())
            .unwrap_or_else(|| "the other PC".into());
        let (connected, ..) = self.shared.snapshot_status();

        section(ui, "Access control");
        let access_input = &mut self.access_input;
        let access_error = &mut self.access_error;
        let d = &mut self.draft;
        card(ui, p, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(
                RichText::new(
                    "Which computers may connect to this PC, pair with it and share its keyboard and mouse.",
                )
                .color(p.text2),
            );
            ui.radio_value(
                &mut d.access_mode,
                AccessMode::Anyone,
                "Allow any computer that is paired or knows the pairing code",
            );
            ui.radio_value(
                &mut d.access_mode,
                AccessMode::Listed,
                "Allow only these computers",
            );
            if d.access_mode == AccessMode::Listed {
                let mut entries: Vec<String> = d
                    .allowed_slaves
                    .split([',', ';', ' ', '\n'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect();
                let mut changed = false;
                ui.indent("allowed-list", |ui| {
                    if entries.is_empty() {
                        ui.label(
                            RichText::new("No computers yet. Add one by name or IP address below.")
                                .size(12.0)
                                .color(p.text2),
                        );
                    }
                    let mut remove = None;
                    for (i, entry) in entries.iter().enumerate() {
                        Frame::new()
                            .fill(p.control)
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.set_width(420.0);
                                ui.horizontal(|ui| {
                                    icon_label(ui, glyph::PC, 14.0, p.text2);
                                    ui.label(entry);
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button("Remove").clicked() {
                                            remove = Some(i);
                                        }
                                    });
                                });
                            });
                    }
                    if let Some(i) = remove {
                        entries.remove(i);
                        changed = true;
                    }
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        let edit = ui.add(
                            egui::TextEdit::singleline(access_input)
                                .hint_text("Computer name or IP address")
                                .desired_width(250.0)
                                .margin(Margin::symmetric(8, 6)),
                        );
                        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if button(ui, "Add").clicked() || enter {
                            let item = access_input.trim().to_string();
                            let valid_name = !item.is_empty()
                                && item.chars().all(|c| {
                                    c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'
                                });
                            if item.parse::<std::net::IpAddr>().is_ok() || valid_name {
                                if !entries.iter().any(|e| e.eq_ignore_ascii_case(&item)) {
                                    entries.push(item);
                                    changed = true;
                                }
                                access_input.clear();
                                *access_error = None;
                            } else if !item.is_empty() {
                                *access_error = Some(format!(
                                    "\"{item}\" is not a computer name or IP address."
                                ));
                            }
                        }
                        let addable: Vec<&String> = nearby
                            .iter()
                            .filter(|n| !entries.iter().any(|e| e.eq_ignore_ascii_case(n)))
                            .collect();
                        if !addable.is_empty() {
                            egui::ComboBox::from_id_salt("add-allowed")
                                .selected_text("Add a PC on the network")
                                .width(190.0)
                                .show_ui(ui, |ui| {
                                    for name in addable {
                                        if ui.selectable_label(false, name).clicked() {
                                            entries.push(name.clone());
                                            changed = true;
                                        }
                                    }
                                });
                        }
                    });
                    if let Some(err) = access_error.as_ref() {
                        ui.label(RichText::new(err).size(12.0).color(p.critical));
                    }
                });
                if changed {
                    d.allowed_slaves = entries.join(", ");
                }
            }
            ui.radio_value(
                &mut d.access_mode,
                AccessMode::Subnet,
                "Allow only computers on this network",
            );
            if d.access_mode == AccessMode::Subnet {
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    ui.label("Network");
                    ui.add(
                        egui::TextEdit::singleline(&mut d.access_network)
                            .desired_width(130.0)
                            .margin(Margin::symmetric(8, 6)),
                    );
                    ui.add_space(8.0);
                    ui.label("Mask");
                    ui.add(
                        egui::TextEdit::singleline(&mut d.access_mask)
                            .desired_width(130.0)
                            .margin(Margin::symmetric(8, 6)),
                    );
                    if let Some(ip) = crate::discovery::local_ipv4().first() {
                        if button(ui, "Use this PC's network").clicked() {
                            let o = ip.octets();
                            d.access_network = format!("{}.{}.{}.0", o[0], o[1], o[2]);
                            d.access_mask = "255.255.255.0".into();
                        }
                    }
                });
            }
            ui.radio_value(
                &mut d.access_mode,
                AccessMode::Nobody,
                "No computer can connect",
            );
        });

        section(ui, "Administrator rights");
        setting_row(
            ui,
            p,
            glyph::SHIELD,
            "Run as administrator",
            "Needed to control apps that run as administrator, such as Task Manager or some business software. \
             Windows hides their input from normal apps. Windows asks for permission when InSwitch starts, \
             except when it starts with Windows.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.run_as_admin);
            },
        );
        if elevated {
            info_bar(
                ui,
                p,
                InfoKind::Success,
                "",
                "InSwitch is running as administrator.",
            );
        } else {
            let mut restart = false;
            setting_row(
                ui,
                p,
                glyph::WARNING,
                "InSwitch is running without administrator rights",
                "Saved settings are kept. Unsaved changes are lost.",
                |ui| {
                    restart = button(ui, "Restart as administrator").clicked();
                },
            );
            if restart && !restart_as_admin(&self.shared) {
                self.error =
                    "Windows did not allow InSwitch to restart as administrator.".into();
            }
        }

        section(ui, "Security preferences");
        let d = &mut self.draft;
        setting_row(
            ui,
            p,
            glyph::POWER,
            "If the other PC asks this PC to shut down",
            "The other PC can send a shutdown request from its Security page. Shutting down waits 20 seconds; run shutdown /a to cancel.",
            |ui| {
                combo(
                    ui,
                    "on-shutdown",
                    &mut d.on_remote_shutdown,
                    &ShutdownAction::ALL,
                    |a| a.label().into(),
                );
            },
        );
        setting_row(
            ui,
            p,
            glyph::TIMER,
            "Keep this PC awake while connected",
            "Stops Windows from going to sleep while the PCs are connected. The screen can still turn off.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.keep_awake);
            },
        );
        setting_row(
            ui,
            p,
            glyph::LOCK,
            "Synchronise locking with the other PC",
            "Lock this PC when the other PC uses \"Lock all PCs\".",
            |ui| {
                toggle_with_caption(ui, p, &mut d.sync_lock);
            },
        );
        setting_row(
            ui,
            p,
            glyph::KEY,
            "Only administrators may change settings",
            if elevated {
                "Settings are read-only unless InSwitch runs as administrator."
            } else {
                "Settings are read-only unless InSwitch runs as administrator. After saving this, restart as administrator to make further changes."
            },
            |ui| {
                toggle_with_caption(ui, p, &mut d.admin_only_settings);
            },
        );

        section(ui, "Other PC");
        let confirming = self
            .shutdown_confirm
            .map(|at| at.elapsed() < Duration::from_secs(4))
            .unwrap_or(false);
        let mut clicked = false;
        setting_row(
            ui,
            p,
            glyph::POWER,
            &format!("Shut down {peer_name}"),
            if connected {
                "Asks the other PC to shut down. It follows its own setting above."
            } else {
                "Available while the PCs are connected."
            },
            |ui| {
                ui.add_enabled_ui(connected, |ui| {
                    clicked = button(
                        ui,
                        if confirming {
                            "Click again to confirm"
                        } else {
                            "Shut down"
                        },
                    )
                    .clicked();
                });
            },
        );
        if clicked {
            if confirming {
                self.shutdown_confirm = None;
                if crate::net::request_peer_shutdown(&self.shared) {
                    self.shared.log(format!("Asked {peer_name} to shut down"));
                    self.notify(NoticeKind::Info, format!("Asked {peer_name} to shut down."));
                }
            } else {
                self.shutdown_confirm = Some(Instant::now());
            }
        }
    }

    /// Shown on every page when an app running as administrator blocked
    /// input recently and InSwitch is not elevated.
    fn blocked_app_bar(&mut self, ui: &mut Ui, p: &Palette) {
        if self.elevated {
            return;
        }
        let blocked = self
            .shared
            .blocked_app
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(180))
            .map(|(name, _)| name.clone());
        let Some(name) = blocked else {
            return;
        };
        let mut restart = false;
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                icon_label(ui, glyph::WARNING, 18.0, p.caution);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 200.0);
                    ui.label(RichText::new(format!("{name} blocks the mouse and keyboard")).family(semibold()));
                    ui.label(
                        RichText::new(
                            "It runs as administrator, so Windows hides its input from InSwitch. \
                             Switching and control fail while the pointer is over it.",
                        )
                        .size(12.0)
                        .color(p.text2),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    restart = accent_button(ui, p, "Restart as administrator").clicked();
                });
            });
        });
        ui.add_space(8.0);
        if restart && !restart_as_admin(&self.shared) {
            self.error = "Windows did not allow InSwitch to restart as administrator.".into();
        }
    }
}

// ---------------------------------------------------------------------------
// Mirror input, macros and key bindings
// ---------------------------------------------------------------------------

impl App {
    fn page_mirror(&mut self, ui: &mut Ui, p: &Palette) {
        let (connected, ..) = self.shared.snapshot_status();
        let mirroring = crate::input::is_mirroring();
        let is_master = self.saved.role == Role::Master;
        let peer = self
            .saved
            .paired
            .as_ref()
            .map(|x| x.name.clone())
            .unwrap_or_else(|| "the slave".into());

        section(ui, "Mirror input");
        let mut toggle_now = false;
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(56.0);
                icon_label(ui, glyph::COPY, 20.0, if mirroring { p.accent } else { p.text });
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 190.0);
                    ui.label(
                        RichText::new(if mirroring {
                            format!("Mirroring to {peer}")
                        } else {
                            "Type and click on both PCs at once".to_string()
                        })
                        .family(semibold()),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Everything you do on this PC also happens on {peer}, for example to set up both the same way. \
                             Stop with this button, the mirror shortcut, the tray icon or Ctrl + Alt + Esc."
                        ))
                        .size(12.0)
                        .color(p.text2),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(is_master && (connected || mirroring), |ui| {
                        toggle_now = accent_button(
                            ui,
                            p,
                            if mirroring { "Stop mirroring" } else { "Begin mirroring" },
                        )
                        .clicked();
                    });
                });
            });
        });
        if toggle_now && !crate::input::set_mirroring(&self.shared, !mirroring) {
            self.error = "Mirroring needs a connected slave.".into();
        }
        if !is_master {
            ui.add_space(6.0);
            info_bar(
                ui,
                p,
                InfoKind::Info,
                "",
                "Mirroring is started on the master. This PC follows it automatically and keeps its own keyboard and mouse.",
            );
        } else if !connected {
            ui.add_space(6.0);
            info_bar(ui, p, InfoKind::Info, "", "Connect to the slave to start mirroring.");
        }
        ui.ctx().request_repaint_after(Duration::from_millis(500));

        let d = &mut self.draft;
        section(ui, "Options");
        setting_row(
            ui,
            p,
            glyph::KEYBOARD,
            "Mirrored input",
            "What is copied to the slave.",
            |ui| {
                combo(
                    ui,
                    "mirror-input",
                    &mut d.mirror_input,
                    &MirrorInput::ALL,
                    |m| m.label().into(),
                );
            },
        );
        hotkey_row(
            ui,
            p,
            "hk-mirror",
            "Mirror shortcut",
            "Starts and stops mirroring from anywhere.",
            &mut d.hotkey_mirror,
        );
        setting_row(
            ui,
            p,
            glyph::MOUSE,
            "Pointer movement",
            "Absolute puts the slave's pointer at the same spot on its screen. Relative moves it by the same distance.",
            |ui| {
                combo(ui, "mirror-abs", &mut d.mirror_absolute, &[true, false], |abs| {
                    if abs { "Absolute" } else { "Relative" }.into()
                });
            },
        );
        setting_row(
            ui,
            p,
            glyph::DISPLAY,
            "Only on the slave's main screen",
            "Maps the pointer onto the slave's main screen instead of all its screens.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.mirror_primary_only);
            },
        );
        setting_row(
            ui,
            p,
            glyph::DISPLAY,
            "Only while the pointer is on this PC's main screen",
            "Pointer movement on this PC's other screens is not mirrored.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.mirror_only_on_primary);
            },
        );
        ui.add_enabled_ui(!d.mirror_absolute, |ui| {
            setting_row(
                ui,
                p,
                glyph::SYNC,
                "Match the pointer position when mirroring starts",
                "Relative movement only: first puts the slave's pointer at the matching spot.",
                |ui| {
                    toggle_with_caption(ui, p, &mut d.mirror_sync_cursor);
                },
            );
        });
    }

    fn page_macros(&mut self, ui: &mut Ui, p: &Palette) {
        section(ui, "Macros");
        let recording = self.recording;
        let (mut start, mut stop, mut cancel) = (false, false, false);
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(48.0);
                icon_label(
                    ui,
                    if recording { glyph::RECORD } else { glyph::LIGHTNING },
                    18.0,
                    if recording { p.critical } else { p.text },
                );
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 230.0);
                    if recording {
                        let keys = crate::input::recorded_keys();
                        ui.label(
                            RichText::new("Recording. Type the keys, then click Stop.")
                                .family(semibold()),
                        );
                        ui.label(RichText::new(keys_summary(&keys)).size(12.0).color(p.text2));
                    } else {
                        ui.label("Record keystrokes once, replay them with a shortcut");
                        ui.label(
                            RichText::new(
                                "Keys typed while recording go only into the macro. A macro can type on this PC, the other PC or whichever PC you are controlling.",
                            )
                            .size(12.0)
                            .color(p.text2),
                        );
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if recording {
                        stop = accent_button(ui, p, "Stop").clicked();
                        cancel = button(ui, "Cancel").clicked();
                    } else {
                        start = accent_button(ui, p, "Record new macro").clicked();
                    }
                });
            });
        });
        if start {
            crate::input::start_recording();
            self.recording = true;
        }
        if self.recording {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if stop || cancel {
            let keys = crate::input::stop_recording();
            self.recording = false;
            if stop && !keys.is_empty() {
                let n = self.draft.macros.len() + 1;
                self.draft.macros.push(Macro {
                    name: format!("Macro {n}"),
                    keys,
                    ..Default::default()
                });
            }
        }

        let d = &mut self.draft;
        setting_row(
            ui,
            p,
            glyph::LIGHTNING,
            "Use macros",
            "Turn off to ignore every macro shortcut.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.macros_enabled);
            },
        );
        let mut remove = None;
        for (i, m) in d.macros.iter_mut().enumerate() {
            card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    icon_label(ui, glyph::LIGHTNING, 16.0, p.text2);
                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut m.name)
                            .desired_width(180.0)
                            .margin(Margin::symmetric(8, 5)),
                    );
                    ui.label(RichText::new("types on").color(p.text2));
                    combo(ui, &format!("macro-target-{i}"), &mut m.target, &KeyTarget::ALL, |t| {
                        t.label().into()
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, "Delete").clicked() {
                            remove = Some(i);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.add_space(28.0);
                    ui.label(RichText::new(keys_summary(&m.keys)).size(12.0).color(p.text2));
                });
                ui.horizontal(|ui| {
                    ui.add_space(28.0);
                    ui.label(RichText::new("Shortcut").color(p.text2));
                    hotkey_editor(ui, p, &format!("macro-hk-{i}"), &mut m.hotkey);
                });
            });
        }
        if let Some(i) = remove {
            d.macros.remove(i);
        }

        section(ui, "Key bindings");
        setting_row(
            ui,
            p,
            glyph::KEYBOARD,
            "Use key bindings",
            "A binding turns one key combination into another, on this PC or the other one.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.bindings_enabled);
            },
        );
        let mut remove = None;
        for (i, b) in d.bindings.iter_mut().enumerate() {
            card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    ui.add_sized([96.0, 20.0], egui::Label::new(RichText::new("When pressed").color(p.text2)));
                    hotkey_editor(ui, p, &format!("bind-in-{i}"), &mut b.trigger);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, "Delete").clicked() {
                            remove = Some(i);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.add_sized([96.0, 20.0], egui::Label::new(RichText::new("Send").color(p.text2)));
                    hotkey_editor(ui, p, &format!("bind-out-{i}"), &mut b.output);
                });
                ui.horizontal(|ui| {
                    ui.add_sized([96.0, 20.0], egui::Label::new(RichText::new("To").color(p.text2)));
                    combo(ui, &format!("bind-target-{i}"), &mut b.target, &KeyTarget::ALL, |t| {
                        t.label().into()
                    });
                });
            });
        }
        if let Some(i) = remove {
            d.bindings.remove(i);
        }
        ui.add_space(4.0);
        if button(ui, "Add binding").clicked() {
            d.bindings.push(Binding::default());
        }
        ui.add_space(8.0);
        info_bar(
            ui,
            p,
            InfoKind::Info,
            "",
            "Shortcuts are checked on the PC where the keys are pressed. Ctrl + Alt + Del and Win + L cannot be used.",
        );
    }
}

// ---------------------------------------------------------------------------
// Updates
// ---------------------------------------------------------------------------

impl App {
    /// Home: shown when a newer version is available.
    fn update_banner(&mut self, ui: &mut Ui, p: &Palette) {
        let state = self.shared.update.lock().unwrap().clone();
        let Some((version, tag)) = state.available else {
            return;
        };
        let (mut install, mut notes) = (false, false);
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                icon_label(ui, glyph::SYNC, 18.0, p.accent);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 260.0);
                    ui.label(RichText::new(format!("InSwitch {version} is available")).family(semibold()));
                    ui.label(
                        RichText::new(if state.installing {
                            "Downloading the update…".to_string()
                        } else if let Some(err) = &state.error {
                            format!("Update failed: {err}")
                        } else {
                            "Update both PCs: they must run the same version.".to_string()
                        })
                        .size(12.0)
                        .color(p.text2),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(!state.installing, |ui| {
                        install = accent_button(ui, p, "Install update").clicked();
                    });
                    notes = button(ui, "What's new").clicked();
                });
            });
        });
        ui.add_space(8.0);
        if install {
            crate::update::install(self.shared.clone());
        }
        if notes {
            crate::platform::open_url(&crate::update::release_page(&tag));
        }
        if state.installing {
            ui.ctx().request_repaint_after(Duration::from_millis(300));
        }
    }

    fn updates_section(&mut self, ui: &mut Ui, p: &Palette) {
        section(ui, "Updates");
        if !crate::update::configured() {
            setting_row(
                ui,
                p,
                glyph::SYNC,
                &format!("Version {}", crate::update::current()),
                "This build has no update source.",
                |_| {},
            );
            return;
        }
        let state = self.shared.update.lock().unwrap().clone();
        let status = if state.checking {
            "Checking GitHub for a newer version…".to_string()
        } else if let Some((version, _)) = &state.available {
            format!("Version {version} is available.")
        } else if let Some(err) = &state.error {
            format!("Could not check: {err}")
        } else if state.up_to_date {
            "You have the latest version.".to_string()
        } else {
            "Not checked yet.".to_string()
        };
        let mut check = false;
        let mut install = false;
        setting_row(
            ui,
            p,
            glyph::SYNC,
            &format!("InSwitch {}", crate::update::current()),
            &status,
            |ui| {
                if state.available.is_some() {
                    ui.add_enabled_ui(!state.installing, |ui| {
                        install = accent_button(
                            ui,
                            p,
                            if state.installing { "Downloading…" } else { "Install update" },
                        )
                        .clicked();
                    });
                }
                ui.add_enabled_ui(!state.checking && !state.installing, |ui| {
                    check = button(ui, "Check now").clicked();
                });
            },
        );
        if check {
            crate::update::check_now(self.shared.clone());
        }
        if install {
            crate::update::install(self.shared.clone());
        }
        if state.checking || state.installing {
            ui.ctx().request_repaint_after(Duration::from_millis(300));
        }
        let d = &mut self.draft;
        setting_row(
            ui,
            p,
            glyph::TIMER,
            "Check for updates automatically",
            "Looks for a new release on GitHub every few hours. Installing always asks first.",
            |ui| {
                toggle_with_caption(ui, p, &mut d.check_updates);
            },
        );
        let mut open = false;
        setting_row(
            ui,
            p,
            glyph::LINK,
            "Releases",
            crate::update::REPO_URL,
            |ui| {
                open = button(ui, "Open").clicked();
            },
        );
        if open {
            crate::platform::open_url(&format!("{}/releases", crate::update::REPO_URL));
        }
    }
}
