mod video;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, OnceLock};
use std::thread;

use eframe::egui::{
    self, Event, FullOutput, Key, OutputCommand, Pos2, RawInput, Rect, ThemePreference, Ui,
    UiBuilder, Vec2, ViewportBuilder, ViewportCommand, pos2, vec2,
};
use screenshotix::agent::{self, Request};
use screenshotix::icons::Icon;
use screenshotix::launch::Launch;
use screenshotix::pages::{self, Page};
use screenshotix::settings::{Action, Mode, Settings, Theme};
use screenshotix::texts::Texts;
use screenshotix::{NAME, clipboard, win};
use windows_sys::Win32::Graphics::Dwm::DWMWA_USE_IMMERSIVE_DARK_MODE;

use crate::history::History;
use crate::preferences::Preferences;
use crate::style::{self, Colors};
use crate::{film, widgets, window};
use video::VideoSide;

const WINDOW_SIZE: [f32; 2] = [1010.0, 610.0];
const SMALLEST_SIZE: [f32; 2] = [760.0, 480.0];
const NAVIGATION_WIDTH: f32 = 150.0;
const NAVIGATION_CELL: Vec2 = vec2(110.0, 84.0);
const NAVIGATION_STEP: f32 = NAVIGATION_CELL.y + 5.0;
const CAPTURE_MARGIN: f32 = 28.0;
const CAPTURE_PADDING: Vec2 = vec2(12.0, 18.0);
const CAPTURE_GAP: f32 = 8.0;
const CAPTURE_TOP: f32 = 64.0;
const SIDES_TOP: f32 = 9.0;
const CAPTURE_ROWS: [&[(Mode, Icon)]; 2] = [
    &[(Mode::Region, Icon::Frame), (Mode::Window, Icon::Window)],
    &[
        (Mode::Screen, Icon::Screen),
        (Mode::AllScreens, Icon::AllScreens),
        (Mode::Scrolling, Icon::Scroll),
    ],
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Shot,
    Video,
}

struct MainWindow {
    page: Page,
    side: Side,
    video: VideoSide,
    settings: Settings,
    history: History,
    preferences: Preferences,
    requests: Receiver<pages::Request>,
    title_theme: Option<egui::Theme>,
    was_focused: bool,
    size: Vec2,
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
    let viewport = ViewportBuilder::default()
        .with_inner_size(WINDOW_SIZE)
        .with_min_inner_size(SMALLEST_SIZE);
    let options = eframe::NativeOptions {
        clipboard_shortcuts: false,
        ..window::options(viewport)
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
        let mut window = Self {
            page: Page::Capture,
            side: Side::Shot,
            video: VideoSide::default(),
            history: History::new(context),
            preferences: Preferences::new(context),
            settings,
            requests,
            title_theme: None,
            was_focused: true,
            size: WINDOW_SIZE.into(),
        };
        window.open(page, context);
        window.apply_theme(context);
        window
    }

    fn open(&mut self, page: Page, context: &egui::Context) {
        if self.page == Page::Settings && page != Page::Settings {
            self.preferences.stop_recording();
        }
        self.page = match page {
            Page::Capture | Page::History => page,
            Page::Settings | Page::About | Page::Updates => {
                self.preferences.open(page, context);
                Page::Settings
            }
        };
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
                    self.open(page, context);
                    context.send_viewport_cmd(ViewportCommand::Minimized(false));
                    context.send_viewport_cmd(ViewportCommand::Focus);
                }
                pages::Request::Close => context.send_viewport_cmd(ViewportCommand::Close),
                pages::Request::Reload => self.settings = Settings::load(&Settings::file()),
                pages::Request::Minimize => {
                    context.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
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
        let Some(handle) = window::handle(frame) else {
            return;
        };
        self.title_theme = Some(theme);
        let is_dark = theme == egui::Theme::Dark;
        win::set_attribute(handle, DWMWA_USE_IMMERSIVE_DARK_MODE, is_dark);
    }

    fn restore_lost_size(&mut self, context: &egui::Context) {
        let size = context.input(|input| {
            let viewport = input.viewport();
            let is_usual = viewport.minimized != Some(true) && viewport.maximized != Some(true);
            viewport
                .inner_rect
                .filter(|_| is_usual)
                .map(|area| area.size())
        });
        match size {
            Some(size) if size.x < SMALLEST_SIZE[0] / 2.0 => {
                context.send_viewport_cmd(ViewportCommand::InnerSize(self.size));
            }
            Some(size) => self.size = size,
            None => {}
        }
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
                self.open(page, ui.ctx());
            }
            if page == self.page {
                widgets::paint_ring(ui, cell.expand2(vec2(1.0, 2.0)));
            }
            corner.y += NAVIGATION_STEP;
        }
    }

    fn show_capture(&mut self, ui: &mut Ui, area: Rect) {
        let inner = area.shrink2(vec2(CAPTURE_MARGIN, 0.0));
        self.show_sides(ui, inner.right_top() + vec2(0.0, SIDES_TOP));
        let texts = Texts::current();
        let title = match self.side {
            Side::Shot => texts.what_to_capture,
            Side::Video => texts.video.what_to_record,
        };
        widgets::paint_title(ui, area, CAPTURE_MARGIN, title);
        let strip = Rect::from_min_max(
            pos2(inner.left(), area.top() + CAPTURE_TOP),
            pos2(inner.right(), area.bottom() - 24.0),
        );
        film::paint_strip(ui, strip, Colors::of(ui).film);
        let room = strip.shrink2(CAPTURE_PADDING);
        match self.side {
            Side::Shot => self.show_modes(ui, room),
            Side::Video => self.video.show(ui, room, &mut self.settings),
        }
    }

    fn show_sides(&mut self, ui: &mut Ui, corner: Pos2) {
        let [shot, video] = Texts::current().video.sides;
        let places = [
            (Icon::Picture, shot, widgets::SHOT),
            (Icon::Video, video, widgets::VIDEO),
        ];
        let sides = [Side::Shot, Side::Video];
        if let Some(index) = widgets::sides(ui, corner, places, self.side as usize) {
            self.side = sides[index];
        }
    }

    fn show_modes(&self, ui: &mut Ui, room: Rect) {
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
        let hotkey = self.settings.hotkeys.get(Action::Shoot(mode));
        let hotkey = hotkey.map_or(String::new(), |hotkey| hotkey.to_string());
        let is_clicked = widgets::cell(ui, cell, icon, title, Some(&hotkey)).clicked();
        if is_clicked && agent::send(Request::Shoot(mode)) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
        }
    }
}

impl eframe::App for MainWindow {
    fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        self.answer_requests(context);
        self.read_settings_after_return(context);
        self.follow_theme_in_title_bar(context, frame);
        self.restore_lost_size(context);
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
            _ => self.show_capture(ui, content),
        });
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
