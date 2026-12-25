use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;

use eframe::egui::{
    Align, Align2, ColorImage, Context, Layout, RichText, Sense, TextureHandle, TextureOptions, Ui,
    UiBuilder, Vec2, vec2,
};
use screenshotix::texts::Texts;
use screenshotix::update::{self, VERSION};
use screenshotix::{NAME, codec, launch, win};

use crate::background;
use crate::style::{Colors, LARGE_SIZE, TITLE_SIZE, bold, regular};
use crate::widgets::{self, Look};

const LOGO: &[u8] = include_bytes!("../assets/screenshotix.ico");
const LARGE_LOGO: u32 = 5;
const LOGO_SIZE: Vec2 = vec2(96.0, 96.0);
const LICENSE: &str = "GPL-3.0";
const AUTHOR: &str = "Twinyao";
const AUTHOR_PAGE: &str = "https://github.com/Twinyao";
const FACT_SIZE: Vec2 = vec2(500.0, 40.0);
const LABEL_WIDTH: f32 = 96.0;

enum Update {
    Unknown,
    Checking(Receiver<io::Result<Option<String>>>),
    Latest,
    Available(String),
    Installing(Installation),
    Failed,
}

struct Installation {
    version: String,
    percent: Arc<AtomicUsize>,
    result: Receiver<io::Result<()>>,
}

pub struct About {
    logo: Option<TextureHandle>,
    update: Update,
}

impl About {
    pub fn new(context: &Context) -> Self {
        let logo = codec::icon(LOGO, LARGE_LOGO).ok().map(|(side, pixels)| {
            let size = [side as usize; 2];
            let image = ColorImage::from_rgba_unmultiplied(size, &pixels);
            context.load_texture("logo", image, TextureOptions::LINEAR)
        });
        Self {
            logo,
            update: Update::Unknown,
        }
    }

    pub fn check_for_updates(&mut self, context: &Context) {
        if !matches!(self.update, Update::Checking(_) | Update::Installing(_)) {
            let answer = background::run(context, update::find_newer_version);
            self.update = Update::Checking(answer);
        }
    }

    fn install(&mut self, version: String, context: &Context) {
        let percent = Arc::new(AtomicUsize::new(0));
        let (progress, window, wanted) = (percent.clone(), context.clone(), version.clone());
        let result = background::run(context, move || {
            update::install(&wanted, |percent| {
                progress.store(percent, Ordering::Relaxed);
                window.request_repaint();
            })
        });
        self.update = Update::Installing(Installation {
            version,
            percent,
            result,
        });
    }

    pub fn show(&mut self, ui: &mut Ui) {
        self.accept_answer();
        self.accept_failure();
        let texts = Texts::current();
        ui.vertical_centered(|ui| {
            ui.add_space(28.0);
            if let Some(logo) = &self.logo {
                ui.image((logo.id(), LOGO_SIZE));
            }
            ui.add_space(8.0);
            ui.label(RichText::new(NAME).font(bold(TITLE_SIZE)));
            ui.add_space(16.0);
            self.show_version(ui);
            fact(ui, texts.license, |ui| {
                ui.label(RichText::new(LICENSE).font(regular(LARGE_SIZE)));
            });
            if fact(ui, texts.author, |ui| widgets::link(ui, AUTHOR).clicked()) {
                open(AUTHOR_PAGE);
            }
        });
    }

    fn show_version(&mut self, ui: &mut Ui) {
        let texts = Texts::current();
        let usual = (texts.check_for_updates, Look::Usual);
        let (status, (title, look)) = match &self.update {
            Update::Unknown => (String::new(), usual),
            Update::Checking(_) => (String::new(), (texts.checking, Look::Usual)),
            Update::Latest => (texts.latest_version.to_owned(), usual),
            Update::Available(version) => (
                format!("{} {version}", texts.new_version),
                (texts.update, Look::Main),
            ),
            Update::Installing(installation) => (
                format!("{}%", installation.percent.load(Ordering::Relaxed)),
                (texts.updating, Look::Usual),
            ),
            Update::Failed => (texts.updates_not_checked.to_owned(), usual),
        };
        let is_clicked = fact(ui, texts.version, |ui| {
            let soft = Colors::of(ui).soft;
            ui.label(RichText::new(VERSION).font(regular(LARGE_SIZE)));
            ui.label(RichText::new(status).color(soft));
            let layout = Layout::right_to_left(Align::Center);
            ui.with_layout(layout, |ui| widgets::button(ui, title, look).clicked())
                .inner
        });
        if !is_clicked {
            return;
        }
        if let Update::Available(version) = &self.update {
            self.install(version.clone(), ui.ctx());
        } else {
            self.check_for_updates(ui.ctx());
        }
    }

    fn accept_answer(&mut self) {
        let Update::Checking(answer) = &self.update else {
            return;
        };
        let Ok(answer) = answer.try_recv() else {
            return;
        };
        self.update = match answer {
            Ok(Some(version)) => Update::Available(version),
            Ok(None) => Update::Latest,
            Err(_) => Update::Failed,
        };
    }

    fn accept_failure(&mut self) {
        let Update::Installing(installation) = &self.update else {
            return;
        };
        if let Ok(Err(error)) = installation.result.try_recv() {
            win::show_error(&error);
            self.update = Update::Available(installation.version.clone());
        }
    }
}

fn fact<T>(ui: &mut Ui, label: &str, add_value: impl FnOnce(&mut Ui) -> T) -> T {
    let (area, _) = ui.allocate_exact_size(FACT_SIZE, Sense::hover());
    ui.painter().text(
        area.left_center(),
        Align2::LEFT_CENTER,
        label,
        regular(LARGE_SIZE),
        Colors::of(ui).soft,
    );
    let builder = UiBuilder::new()
        .max_rect(area.with_min_x(area.left() + LABEL_WIDTH))
        .layout(Layout::left_to_right(Align::Center));
    add_value(&mut ui.new_child(builder))
}

fn open(page: &str) {
    if let Err(error) = launch::open_page(page) {
        win::show_error(&error);
    }
}
