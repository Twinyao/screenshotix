use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::{env, io};

use eframe::egui::scroll_area::ScrollBarVisibility;
use eframe::egui::style::ScrollStyle;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, Frame, Label, Rect, RichText, ScrollArea, Sense,
    TextureHandle, ThemePreference, Ui, UiBuilder, Vec2, ViewportBuilder, ViewportCommand, pos2,
    vec2,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use screenshotix::installation::{Installation, Shortcuts};
use screenshotix::launch::Launch;
use screenshotix::texts::Texts;
use screenshotix::{autostart, win};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};

use crate::style::{
    self, BLACK, Colors, DETAIL_SIZE, FILM, LARGE_SIZE, TITLE_SIZE, YELLOW, bold, regular,
};
use crate::widgets::{self, Look};
use crate::{background, film, logo};

const LICENSE: &str = include_str!("../LICENSE");
const FILE_MARK: &str = "setup";
const WINDOW_SIZE: Vec2 = vec2(640.0, 470.0);
const BAR_HEIGHT: f32 = 34.0;
const FILM_HEIGHT: f32 = 74.0;
const HOLE_HEIGHT: f32 = 7.0;
const HOLE_MARGIN: f32 = 6.0;
const HOLE_SCALE: f32 = 1.1;
const HOLES_PER_SECOND: f64 = 2.0;
const FRAMES_MARGIN: Vec2 = vec2(14.0, 19.0);
const FRAME_GAP: f32 = 8.0;
const MARGIN: f32 = 28.0;
const FOOTER_HEIGHT: f32 = 72.0;
const LOGO_SIZE: Vec2 = vec2(128.0, 128.0);
const SWITCH: Vec2 = vec2(38.0, 22.0);
const PROGRESS_HEIGHT: f32 = 10.0;
const PROGRESS_SECONDS: f32 = 1.2;
const NEEDED_MEGABYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Start,
    License,
    Folder,
    Installing,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Open(Step),
    Install,
    Cancel,
    Finish,
}

struct Copying {
    percent: Arc<AtomicUsize>,
    is_cancelled: Arc<AtomicBool>,
    result: Receiver<io::Result<()>>,
    is_ready: bool,
}

struct Setup {
    step: Step,
    installation: Installation,
    megabytes: u64,
    logo: Option<TextureHandle>,
    copying: Option<Copying>,
    shortcuts: Shortcuts,
    is_started: bool,
    is_autostart: bool,
    is_rounded: bool,
}

pub fn is_wanted() -> bool {
    env::current_exe().is_ok_and(|program| {
        program
            .file_stem()
            .is_some_and(|name| name.to_string_lossy().to_lowercase().contains(FILE_MARK))
    })
}

pub fn show() -> io::Result<()> {
    let installation = Installation::standard()?;
    let size = env::current_exe()?.metadata()?.len();
    let mut viewport = ViewportBuilder::default()
        .with_inner_size(WINDOW_SIZE)
        .with_resizable(false)
        .with_decorations(false);
    if let Some(icon) = logo::icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        Texts::current().setup.title,
        options,
        Box::new(move |creation| {
            style::dress(&creation.egui_ctx);
            creation.egui_ctx.set_theme(ThemePreference::Dark);
            Ok(Box::new(Setup {
                step: Step::Start,
                installation,
                megabytes: size.div_ceil(NEEDED_MEGABYTES),
                logo: logo::texture(&creation.egui_ctx),
                copying: None,
                shortcuts: Shortcuts {
                    is_in_menu: true,
                    is_on_desktop: true,
                },
                is_started: true,
                is_autostart: true,
                is_rounded: false,
            }))
        }),
    )
    .map_err(|error| io::Error::other(error.to_string()))
}

impl Setup {
    fn show_bar(&self, ui: &mut Ui, area: Rect) -> Option<Action> {
        let soft = Colors::of(ui).soft;
        let bar = ui.interact(area, ui.scope_id().with("bar"), Sense::drag());
        if bar.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        ui.painter().text(
            area.left_center() + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
            Texts::current().setup.title,
            regular(DETAIL_SIZE),
            soft,
        );
        let corner = area.with_min_x(area.right() - 1.3 * BAR_HEIGHT);
        let cross = ui.interact(corner, ui.scope_id().with("cross"), Sense::click());
        let ink = if widgets::is_hot(&cross) {
            ui.painter()
                .rect_filled(corner, 0.0, Colors::of(ui).cell.hovered);
            Colors::of(ui).ink
        } else {
            soft
        };
        let center = corner.center();
        for side in [-1.0, 1.0] {
            let arm = vec2(4.5, 4.5 * side);
            ui.painter()
                .line_segment([center - arm, center + arm], egui::Stroke::new(1.2, ink));
        }
        cross.clicked().then_some(Action::Cancel)
    }

    fn show_film(&self, ui: &Ui, area: Rect) {
        let colors = Colors::of(ui);
        let painter = ui.painter().with_clip_rect(area);
        painter.rect_filled(area, 0.0, FILM);
        let shift = if self.step == Step::Installing {
            (-ui.input(|input| input.time) * HOLES_PER_SECOND).rem_euclid(1.0) as f32
        } else {
            0.0
        };
        for top in [
            area.top() + HOLE_MARGIN,
            area.bottom() - HOLE_MARGIN - HOLE_HEIGHT,
        ] {
            let row = Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), HOLE_HEIGHT));
            film::paint_running_holes(&painter, row, shift, HOLE_SCALE, colors.film.hole);
        }
        let frames = area.shrink2(FRAMES_MARGIN);
        let names = Texts::current().setup.steps;
        let count = names.len() as f32;
        let width = (frames.width() - FRAME_GAP * (count - 1.0)) / count;
        let current = self.step as usize;
        for (index, name) in names.into_iter().enumerate() {
            let left = frames.left() + index as f32 * (width + FRAME_GAP);
            let place = Rect::from_min_size(pos2(left, frames.top()), vec2(width, frames.height()));
            let (plate, ink, font) = match index.cmp(&current) {
                std::cmp::Ordering::Less => (colors.cell.hovered, colors.ink, regular(DETAIL_SIZE)),
                std::cmp::Ordering::Equal => (YELLOW, BLACK, bold(DETAIL_SIZE)),
                std::cmp::Ordering::Greater => {
                    (colors.cell.plate, colors.soft, regular(DETAIL_SIZE))
                }
            };
            painter.rect_filled(place, 5.0, plate);
            painter.text(place.center(), Align2::CENTER_CENTER, name, font, ink);
        }
    }

    fn show_body(&mut self, ui: &mut Ui) {
        let texts = &Texts::current().setup;
        match self.step {
            Step::Start => self.show_start(ui),
            Step::License => {
                ui.spacing_mut().scroll = ScrollStyle::solid();
                title(ui, texts.steps[Step::License as usize]);
                note(ui, texts.license);
                ui.add_space(4.0);
                Frame::new()
                    .fill(FILM)
                    .corner_radius(8.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ScrollArea::vertical()
                            .auto_shrink(false)
                            .scroll_bar_visibility(ScrollBarVisibility::AlwaysVisible)
                            .show(ui, |ui| {
                                let soft = Colors::of(ui).soft;
                                let text = RichText::new(LICENSE).font(regular(DETAIL_SIZE));
                                ui.add(Label::new(text.color(soft)).wrap());
                            });
                    });
            }
            Step::Folder => {
                title(ui, texts.folder_title);
                line(ui, texts.folder);
                ui.add_space(6.0);
                let line_color = Colors::of(ui).line;
                Frame::new()
                    .fill(FILM)
                    .stroke(egui::Stroke::new(1.0, line_color))
                    .corner_radius(8.0)
                    .inner_margin(vec2(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        line(ui, &self.installation.folder().display().to_string());
                    });
                ui.add_space(6.0);
                note(ui, &texts.needed_space(self.megabytes));
                switch_row(ui, texts.add_to_menu, &mut self.shortcuts.is_in_menu);
                switch_row(ui, texts.add_to_desktop, &mut self.shortcuts.is_on_desktop);
                note(ui, texts.press_install);
            }
            Step::Installing => self.show_progress(ui),
            Step::Done => {
                title(ui, texts.done);
                note(ui, texts.where_icon_is);
                ui.add_space(8.0);
                switch_row(ui, texts.start_program, &mut self.is_started);
                switch_row(ui, texts.start_with_windows, &mut self.is_autostart);
            }
        }
    }

    fn show_start(&self, ui: &mut Ui) {
        let texts = &Texts::current().setup;
        let area = ui.max_rect();
        let place = Rect::from_min_size(
            pos2(area.left(), area.center().y - LOGO_SIZE.y / 2.0),
            LOGO_SIZE,
        );
        if let Some(logo) = &self.logo {
            egui::Image::new((logo.id(), LOGO_SIZE)).paint_at(ui, place);
        }
        let words = area
            .with_min_x(place.right() + 26.0)
            .with_min_y(place.top() + 16.0);
        ui.scope_builder(UiBuilder::new().max_rect(words), |ui| {
            title(ui, texts.title);
            line(ui, texts.start);
            note(ui, texts.closes_itself);
        });
    }

    fn show_progress(&self, ui: &mut Ui) {
        let texts = &Texts::current().setup;
        title(ui, texts.installing);
        note(ui, texts.wait);
        ui.add_space(14.0);
        let share = self.shown_share(ui.ctx());
        let size = vec2(ui.available_width(), PROGRESS_HEIGHT);
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let radius = PROGRESS_HEIGHT / 2.0;
        ui.painter().rect_filled(area, radius, FILM);
        let done = area.with_max_x(area.left() + (area.width() * share).max(PROGRESS_HEIGHT));
        ui.painter().rect_filled(done, radius, YELLOW);
        ui.add_space(4.0);
        let (row, _) = ui.allocate_exact_size(vec2(size.x, 20.0), Sense::hover());
        let soft = Colors::of(ui).soft;
        let percent = format!("{:.0}%", share * 100.0);
        for (place, align, text) in [
            (row.left_center(), Align2::LEFT_CENTER, texts.copying),
            (row.right_center(), Align2::RIGHT_CENTER, percent.as_str()),
        ] {
            ui.painter()
                .text(place, align, text, regular(LARGE_SIZE), soft);
        }
    }

    fn shown_share(&self, context: &egui::Context) -> f32 {
        let percent = self
            .copying
            .as_ref()
            .map_or(0, |copying| copying.percent.load(Ordering::Relaxed));
        let id = egui::Id::unique("progress");
        context.animate_value_with_time(id, percent as f32 / 100.0, PROGRESS_SECONDS)
    }

    fn show_buttons(&self, ui: &mut Ui) -> Option<Action> {
        let texts = &Texts::current().setup;
        let next = |title, action| (title, Look::Main, action);
        let other = |title, action| (title, Look::Usual, action);
        let buttons = match self.step {
            Step::Start => vec![
                next(texts.next, Action::Open(Step::License)),
                other(texts.cancel, Action::Cancel),
            ],
            Step::License => vec![
                next(texts.next, Action::Open(Step::Folder)),
                other(texts.back, Action::Open(Step::Start)),
            ],
            Step::Folder => vec![
                next(texts.install, Action::Install),
                other(texts.back, Action::Open(Step::License)),
            ],
            Step::Installing => vec![other(texts.cancel, Action::Cancel)],
            Step::Done => vec![next(texts.finish, Action::Finish)],
        };
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(layout, |ui| {
            buttons
                .into_iter()
                .filter(|(title, look, _)| widgets::button(ui, title, *look).clicked())
                .map(|(_, _, action)| action)
                .last()
        })
        .inner
    }

    fn run(&mut self, action: Action, context: &egui::Context) {
        match action {
            Action::Open(step) => self.step = step,
            Action::Install => self.install(context),
            Action::Cancel => match &self.copying {
                Some(copying) if self.step == Step::Installing => {
                    copying.is_cancelled.store(true, Ordering::Relaxed);
                }
                _ => context.send_viewport_cmd(ViewportCommand::Close),
            },
            Action::Finish => {
                self.finish();
                context.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn install(&mut self, context: &egui::Context) {
        let percent = Arc::new(AtomicUsize::new(0));
        let is_cancelled = Arc::new(AtomicBool::new(false));
        let (progress, flag, window) = (percent.clone(), is_cancelled.clone(), context.clone());
        let shortcuts = self.shortcuts;
        let result = background::run(context, move || {
            Installation::standard()?.install(&env::current_exe()?, shortcuts, |percent| {
                progress.store(percent, Ordering::Relaxed);
                window.request_repaint();
                !flag.load(Ordering::Relaxed)
            })
        });
        self.step = Step::Installing;
        self.copying = Some(Copying {
            percent,
            is_cancelled,
            result,
            is_ready: false,
        });
    }

    fn follow_copying(&mut self, context: &egui::Context) {
        if self.step != Step::Installing {
            return;
        }
        context.request_repaint();
        let share = self.shown_share(context);
        let Some(copying) = &mut self.copying else {
            return;
        };
        match copying.result.try_recv() {
            Ok(Ok(())) => copying.is_ready = true,
            Ok(Err(error)) if error.kind() == io::ErrorKind::Interrupted => {
                context.send_viewport_cmd(ViewportCommand::Close);
            }
            Ok(Err(error)) => {
                win::show_error(&error);
                self.step = Step::Folder;
                return;
            }
            Err(_) => {}
        }
        if copying.is_ready && share >= 1.0 {
            self.step = Step::Done;
        }
    }

    fn finish(&self) {
        let program = self.installation.program();
        if let Err(error) = autostart::set(self.is_autostart, &program) {
            win::show_error(&error.into());
        }
        if !self.is_started {
            return;
        }
        if let Err(error) = Launch::Usual.start_from(&program) {
            win::show_error(&error);
        }
    }

    fn round_corners(&mut self, frame: &eframe::Frame) {
        if self.is_rounded {
            return;
        }
        if let Ok(handle) = frame.window_handle()
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            let window = handle.hwnd.get();
            win::set_attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
            self.is_rounded = true;
        }
    }
}

impl eframe::App for Setup {
    fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        self.round_corners(frame);
        self.follow_copying(context);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let whole = ui.ctx().content_rect();
        ui.painter().rect_filled(whole, 0.0, Colors::of(ui).window);
        let (bar, rest) = whole.split_top_bottom_at_y(whole.top() + BAR_HEIGHT);
        let (strip, rest) = rest.split_top_bottom_at_y(rest.top() + FILM_HEIGHT);
        let (body, footer) = rest.split_top_bottom_at_y(rest.bottom() - FOOTER_HEIGHT);
        let closing = self.show_bar(ui, bar);
        self.show_film(ui, strip);
        let body = body
            .shrink2(vec2(MARGIN, 0.0))
            .with_min_y(body.top() + 22.0);
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| self.show_body(ui));
        let footer = footer.shrink2(vec2(MARGIN, 0.0));
        let pressed = ui
            .scope_builder(UiBuilder::new().max_rect(footer), |ui| {
                self.show_buttons(ui)
            })
            .inner;
        if let Some(action) = pressed.or(closing) {
            self.run(action, ui.ctx());
        }
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(bold(TITLE_SIZE)));
}

fn line(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(regular(LARGE_SIZE)));
}

fn note(ui: &mut Ui, text: &str) {
    let soft = Colors::of(ui).soft;
    ui.label(RichText::new(text).font(regular(LARGE_SIZE)).color(soft));
}

fn switch_row(ui: &mut Ui, text: &str, is_on: &mut bool) {
    let size = vec2(ui.available_width(), 32.0);
    let (row, response) = ui.allocate_exact_size(size, Sense::click());
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        *is_on = !*is_on;
    }
    let colors = Colors::of(ui);
    let track = Align2::LEFT_CENTER.align_size_within_rect(SWITCH, row);
    let share = ui.ctx().animate_bool(ui.scope_id().with(text), *is_on);
    let mix = |off: Color32, on: Color32| off.lerp_to_gamma(on, share);
    let radius = SWITCH.y / 2.0;
    ui.painter()
        .rect_filled(track, radius, mix(colors.switch, YELLOW));
    let center = egui::lerp(track.left() + radius..=track.right() - radius, share);
    ui.painter()
        .circle_filled(pos2(center, row.center().y), 8.0, mix(colors.ink, BLACK));
    ui.painter().text(
        pos2(track.right() + 12.0, row.center().y),
        Align2::LEFT_CENTER,
        text,
        regular(LARGE_SIZE),
        colors.ink,
    );
}
