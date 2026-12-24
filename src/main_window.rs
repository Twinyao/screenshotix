use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, OnceLock};
use std::thread;

use eframe::egui::{
    self, ColorImage, Event, FullOutput, IconData, Id, Key, Modal, OutputCommand, RawInput, Rect,
    RichText, TextureHandle, TextureOptions, ThemePreference, Ui, UiBuilder, Vec2, ViewportBuilder,
    ViewportCommand, pos2, vec2,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use screenshotix::agent::{self, Request};
use screenshotix::icons::Icon;
use screenshotix::launch::{self, Launch};
use screenshotix::pages::{self, Page};
use screenshotix::settings::{Mode, Settings, Theme};
use screenshotix::texts::Texts;
use screenshotix::{NAME, clipboard, codec, win};
use windows_sys::Win32::Graphics::Dwm::DWMWA_USE_IMMERSIVE_DARK_MODE;

use crate::history::History;
use crate::preferences::Preferences;
use crate::style::{self, Colors, TITLE_SIZE, bold};
use crate::{film, widgets};

const LOGO: &[u8] = include_bytes!("../assets/screenshotix.ico");
const SMALL_LOGO: u32 = 4;
const LARGE_LOGO: u32 = 5;
const LICENSE: &str = "GPL-3.0";
const AUTHOR: &str = "Twinyao";
const AUTHOR_PAGE: &str = "https://github.com/Twinyao";
const WINDOW_SIZE: [f32; 2] = [1010.0, 610.0];
const SMALLEST_SIZE: [f32; 2] = [760.0, 480.0];
const NAVIGATION_WIDTH: f32 = 150.0;
const NAVIGATION_CELL: Vec2 = vec2(110.0, 84.0);
const NAVIGATION_STEP: f32 = NAVIGATION_CELL.y + 5.0;
const CAPTURE_MARGIN: f32 = 28.0;
const CAPTURE_PADDING: Vec2 = vec2(12.0, 18.0);
const CAPTURE_GAP: f32 = 8.0;
const CAPTURE_ROWS: [&[(Mode, Icon)]; 2] = [
    &[(Mode::Region, Icon::Frame), (Mode::Window, Icon::Window)],
    &[
        (Mode::Screen, Icon::Screen),
        (Mode::AllScreens, Icon::AllScreens),
        (Mode::Scrolling, Icon::Scroll),
    ],
];

struct MainWindow {
    page: Page,
    is_about_open: bool,
    settings: Settings,
    history: History,
    preferences: Preferences,
    logo: Option<TextureHandle>,
    requests: Receiver<pages::Request>,
    title_theme: Option<egui::Theme>,
    was_focused: bool,
}

pub fn show(page: Page) -> eframe::Result {
    if pages::send(pages::Request::Open(page)) {
        return Ok(());
    }
    let (sender, requests) = channel();
    let context = Arc::new(OnceLock::<egui::Context>::new());
    let ready = context.clone();
    pages::listen(move |request| {
        let _ = sender.send(request);
        if let Some(context) = ready.get() {
            context.request_repaint();
        }
    });
    let mut viewport = ViewportBuilder::default()
        .with_inner_size(WINDOW_SIZE)
        .with_min_inner_size(SMALLEST_SIZE);
    if let Ok((side, rgba)) = codec::icon(LOGO, SMALL_LOGO) {
        viewport = viewport.with_icon(IconData {
            rgba,
            width: side,
            height: side,
        });
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        clipboard_shortcuts: false,
        ..Default::default()
    };
    eframe::run_native(
        NAME,
        options,
        Box::new(move |creation| {
            let window = MainWindow::new(&creation.egui_ctx, page, requests);
            let _ = context.set(creation.egui_ctx.clone());
            Ok(Box::new(window))
        }),
    )
}

impl MainWindow {
    fn new(context: &egui::Context, page: Page, requests: Receiver<pages::Request>) -> Self {
        style::dress(context);
        start_agent_if_missing();
        let settings = Settings::load(&Settings::file());
        let logo = codec::icon(LOGO, LARGE_LOGO).ok().map(|(side, pixels)| {
            let size = [side as usize; 2];
            let image = ColorImage::from_rgba_unmultiplied(size, &pixels);
            context.load_texture("logo", image, TextureOptions::LINEAR)
        });
        let mut window = Self {
            page: Page::Capture,
            is_about_open: false,
            history: History::new(context),
            preferences: Preferences::new(),
            settings,
            logo,
            requests,
            title_theme: None,
            was_focused: true,
        };
        window.open(page);
        window.apply_theme(context);
        window
    }

    fn open(&mut self, page: Page) {
        self.is_about_open = page == Page::About;
        if page == Page::About || page == self.page {
            return;
        }
        if self.page == Page::Settings {
            self.preferences.stop_recording();
        }
        self.page = page;
    }

    fn apply_theme(&self, context: &egui::Context) {
        context.set_theme(match self.settings.theme {
            Theme::System => ThemePreference::System,
            Theme::Light => ThemePreference::Light,
            Theme::Dark => ThemePreference::Dark,
        });
    }

    fn answer_requests(&mut self, context: &egui::Context) {
        while let Ok(request) = self.requests.try_recv() {
            match request {
                pages::Request::Open(page) => {
                    self.open(page);
                    context.send_viewport_cmd(ViewportCommand::Minimized(false));
                    context.send_viewport_cmd(ViewportCommand::Focus);
                }
                pages::Request::Close => context.send_viewport_cmd(ViewportCommand::Close),
            }
        }
    }

    fn read_settings_after_return(&mut self, context: &egui::Context) {
        let is_focused = context.input(|input| input.viewport().focused != Some(false));
        if is_focused && !self.was_focused {
            self.settings = Settings::load(&Settings::file());
            self.title_theme = None;
        }
        self.was_focused = is_focused;
    }

    fn follow_theme_in_title_bar(&mut self, context: &egui::Context, frame: &eframe::Frame) {
        let theme = context.theme();
        if self.title_theme == Some(theme) {
            return;
        }
        let Ok(handle) = frame.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        self.title_theme = Some(theme);
        repaint_title_bar(handle.hwnd.get(), theme == egui::Theme::Dark);
    }

    fn show_navigation(&mut self, ui: &mut Ui, area: Rect) {
        let texts = Texts::current();
        film::paint_vertical(ui, area);
        let mut corner = area.min + vec2(20.0, 12.0);
        for (page, icon, title) in [
            (Page::Capture, Icon::Frame, texts.capture),
            (Page::History, Icon::Film, texts.history),
            (Page::Settings, Icon::Gear, texts.settings),
        ] {
            let cell = Rect::from_min_size(corner, NAVIGATION_CELL);
            if widgets::cell(ui, cell, icon, title, None).clicked() {
                self.open(page);
            }
            if page == self.page {
                widgets::paint_ring(ui, cell.expand2(vec2(1.0, 2.0)));
            }
            corner.y += NAVIGATION_STEP;
        }
    }

    fn show_capture(&self, ui: &mut Ui, area: Rect) {
        let title = Texts::current().what_to_capture;
        widgets::paint_title(ui, area, CAPTURE_MARGIN, title);
        let inner = area.shrink2(vec2(CAPTURE_MARGIN, 0.0));
        let strip = Rect::from_min_max(
            pos2(inner.left(), area.top() + 58.0),
            pos2(inner.right(), area.bottom() - 24.0),
        );
        film::paint_strip(ui, strip, Colors::of(ui).film);
        let room = strip.shrink2(CAPTURE_PADDING);
        let height = share_of(room.height(), CAPTURE_ROWS.len());
        let mut corner = room.min;
        for row in CAPTURE_ROWS {
            let size = vec2(share_of(room.width(), row.len()), height);
            for (mode, icon) in row {
                let cell = Rect::from_min_size(corner, size);
                self.show_mode(ui, cell, *mode, *icon);
                corner.x += size.x + CAPTURE_GAP;
            }
            corner = pos2(room.left(), corner.y + height + CAPTURE_GAP);
        }
    }

    fn show_mode(&self, ui: &mut Ui, cell: Rect, mode: Mode, icon: Icon) {
        let title = Texts::current().modes[mode as usize];
        let hotkey = self.settings.hotkeys.get(mode).to_string();
        let is_clicked = widgets::cell(ui, cell, icon, title, Some(&hotkey)).clicked();
        if is_clicked && agent::send(Request::Shoot(mode)) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
        }
    }

    fn show_about(&mut self, ui: &Ui) {
        let frame = egui::Frame::popup(ui.style())
            .inner_margin(28.0)
            .corner_radius(12.0);
        let modal = Modal::new(Id::unique("about"))
            .frame(frame)
            .show(ui.ctx(), |ui| {
                ui.vertical_centered(|ui| {
                    ui.set_width(220.0);
                    if let Some(logo) = &self.logo {
                        ui.image((logo.id(), vec2(96.0, 96.0)));
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(NAME).font(bold(TITLE_SIZE)));
                    let version = env!("CARGO_PKG_VERSION");
                    let texts = Texts::current();
                    let text = format!("{} {version} · {LICENSE}", texts.version);
                    ui.label(RichText::new(text).color(Colors::of(ui).soft));
                    if widgets::link(ui, texts.author, AUTHOR).clicked()
                        && let Err(error) = launch::open_page(AUTHOR_PAGE)
                    {
                        win::show_error(&error);
                    }
                });
            });
        self.is_about_open = !modal.should_close();
    }
}

impl eframe::App for MainWindow {
    fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        self.answer_requests(context);
        self.read_settings_after_return(context);
        self.follow_theme_in_title_bar(context, frame);
        self.preferences
            .run_pending_steps(context, &mut self.settings);
        self.apply_theme(context);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let whole = ui.ctx().content_rect();
        ui.painter().rect_filled(whole, 0.0, Colors::of(ui).window);
        let edge = whole.left() + NAVIGATION_WIDTH;
        let (navigation, content) = whole.split_left_right_at_x(edge);
        self.show_navigation(ui, navigation);
        ui.scope_builder(UiBuilder::new().max_rect(content), |ui| match self.page {
            Page::History => self.history.show(ui, content, &self.settings.folder),
            Page::Settings => self.preferences.show(ui, content, &mut self.settings),
            Page::Capture | Page::About => self.show_capture(ui, content),
        });
        if self.is_about_open {
            self.show_about(ui);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.preferences.is_busy() {
            agent::send(Request::Reload);
        }
    }

    fn raw_input_hook(&mut self, _context: &egui::Context, input: &mut RawInput) {
        for event in &mut input.events {
            if let Some(command) = clipboard_command(event, clipboard::read_text) {
                *event = command;
            }
        }
    }

    fn output_hook(&mut self, _context: &egui::Context, output: &mut FullOutput) {
        for command in &output.platform_output.commands {
            if let OutputCommand::CopyText(text) = command
                && let Err(error) = clipboard::write_text(text)
            {
                win::show_error(&error);
            }
        }
    }
}

fn clipboard_command(event: &Event, read_text: impl FnOnce() -> Option<String>) -> Option<Event> {
    let Event::Key {
        key,
        modifiers,
        pressed: true,
        ..
    } = event
    else {
        return None;
    };
    match (key, modifiers.command_only(), modifiers.shift_only()) {
        (Key::C | Key::Insert, true, _) => Some(Event::Copy),
        (Key::X, true, _) | (Key::Delete, _, true) => Some(Event::Cut),
        (Key::V, true, _) | (Key::Insert, _, true) => read_text().map(Event::Paste),
        _ => None,
    }
}

fn repaint_title_bar(window: isize, is_dark: bool) {
    for value in [!is_dark, is_dark] {
        win::set_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, value);
    }
}

fn start_agent_if_missing() {
    if !agent::is_running() {
        thread::spawn(|| Launch::Background.start());
    }
}

fn share_of(room: f32, count: usize) -> f32 {
    (room + CAPTURE_GAP) / count as f32 - CAPTURE_GAP
}

#[cfg(test)]
mod tests {
    use eframe::egui::Modifiers;

    use super::*;

    fn command(key: Key, modifiers: Modifiers, pressed: bool, text: Option<&str>) -> Option<Event> {
        let event = Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        clipboard_command(&event, || text.map(str::to_owned))
    }

    #[test]
    fn usual_keys_copy_cut_and_paste() {
        let (ctrl, shift) = (Modifiers::COMMAND | Modifiers::CTRL, Modifiers::SHIFT);
        let paste = || Some(Event::Paste("text".to_owned()));
        for (key, modifiers, expected) in [
            (Key::C, ctrl, Some(Event::Copy)),
            (Key::X, ctrl, Some(Event::Cut)),
            (Key::V, ctrl, paste()),
            (Key::Insert, ctrl, Some(Event::Copy)),
            (Key::Delete, shift, Some(Event::Cut)),
            (Key::Insert, shift, paste()),
            (Key::V, ctrl | Modifiers::ALT, None),
            (Key::V, Modifiers::NONE, None),
            (Key::Delete, Modifiers::NONE, None),
        ] {
            assert_eq!(command(key, modifiers, true, Some("text")), expected);
        }
        assert_eq!(command(Key::V, ctrl, false, Some("text")), None);
        assert_eq!(command(Key::V, ctrl, true, None), None);
    }
}
