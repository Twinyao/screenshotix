use std::path::Path;
use std::sync::Arc;
use std::{env, fs};

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Ui, vec2,
};
use screenshotix::color::Color;

pub const YELLOW: Color32 = shade(Color::YELLOW);
pub const YELLOW_HOVERED: Color32 = shade(Color::YELLOW_HOVERED);
pub const BLACK: Color32 = shade(Color::BLACK);
pub const FILM: Color32 = shade(Color::FILM);
pub const RING: Color32 = shade(Color::RING);
pub const ERROR: Color32 = shade(Color::RED);
pub const OUTLINE: Color32 = shade(Color::TRACK);
pub const MOUNT: Color32 = shade(Color(0x00DD_E5F2));
pub const TITLE_SIZE: f32 = 22.0;
pub const LARGE_SIZE: f32 = 15.0;
pub const TEXT_SIZE: f32 = 14.0;
pub const DETAIL_SIZE: f32 = 13.0;
const INK: Color32 = shade(Color(0x0012_1A28));
const PAPER: Color32 = shade(Color::PAPER);
const BOLD: &str = "bold";

#[derive(Clone, Copy)]
pub struct Film {
    pub top: Color32,
    pub bottom: Color32,
    pub hole: Color32,
}

#[derive(Clone, Copy)]
pub struct Cell {
    pub plate: Color32,
    pub hovered: Color32,
    pub ink: Color32,
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub window: Color32,
    pub panel: Color32,
    pub ink: Color32,
    pub soft: Color32,
    pub line: Color32,
    pub plate: Color32,
    pub switch: Color32,
    pub link: Color32,
    pub strip: Film,
    pub film: Film,
    pub cell: Cell,
}

const LIGHT_STRIP: Film = Film {
    top: shade(Color(0x0035_66B0)),
    bottom: shade(Color(0x0025_4C89)),
    hole: shade(Color(0x00EA_F2FF)),
};
const DARK_STRIP: Film = Film {
    top: shade(Color(0x002F_4E82)),
    bottom: shade(Color(0x0021_3A64)),
    hole: shade(Color(0x00D6_E3F8)),
};

impl Colors {
    const LIGHT: Self = Self {
        window: Color32::WHITE,
        panel: shade(Color(0x00F2_F5FA)),
        ink: INK,
        soft: shade(Color(0x0052_617C)),
        line: shade(Color(0x00DA_E2EF)),
        plate: shade(Color(0x00E6_ECF6)),
        switch: shade(Color(0x00A9_B7CF)),
        link: LIGHT_STRIP.bottom,
        strip: LIGHT_STRIP,
        film: LIGHT_STRIP,
        cell: Cell {
            plate: Color32::WHITE,
            hovered: shade(Color(0x00FF_EABE)),
            ink: INK,
        },
    };
    const DARK: Self = Self {
        window: shade(Color::DARK),
        panel: shade(Color(0x000F_1520)),
        ink: PAPER,
        soft: shade(Color::FADED),
        line: shade(Color::TABLE),
        plate: shade(Color(0x0022_2D42)),
        switch: shade(Color::TRACK),
        link: YELLOW,
        strip: DARK_STRIP,
        film: Film {
            top: FILM,
            bottom: FILM,
            hole: shade(Color::HOLE),
        },
        cell: Cell {
            plate: shade(Color::CELL),
            hovered: shade(Color::CELL_HOVERED),
            ink: PAPER,
        },
    };

    pub fn of(ui: &Ui) -> Self {
        if ui.visuals().dark_mode {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn dress(context: &egui::Context) {
    context.set_fonts(fonts());
    context.options_mut(|options| {
        options.quit_shortcuts.clear();
        options.zoom_with_keyboard = false;
    });
    for (theme, colors) in [
        (egui::Theme::Light, Colors::LIGHT),
        (egui::Theme::Dark, Colors::DARK),
    ] {
        context.style_mut_of(theme, |style| {
            style.interaction.selectable_labels = false;
            style.spacing.item_spacing = vec2(8.0, 6.0);
            style.spacing.button_padding = vec2(12.0, 8.0);
            style.spacing.interact_size.y = 36.0;
            style.spacing.combo_width = 190.0;
            for font in style.text_styles.values_mut() {
                font.size = TEXT_SIZE;
            }
            let visuals = &mut style.visuals;
            visuals.panel_fill = colors.window;
            visuals.window_fill = colors.window;
            visuals.extreme_bg_color = colors.panel;
            visuals.window_stroke = Stroke::new(1.0, colors.line);
            visuals.selection.bg_fill = YELLOW;
            visuals.selection.stroke = Stroke::new(1.0, BLACK);
            visuals.text_cursor.stroke.color = colors.ink;
            let widgets = &mut visuals.widgets;
            for widget in [
                &mut widgets.noninteractive,
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
                &mut widgets.open,
            ] {
                widget.corner_radius = CornerRadius::same(8);
                widget.fg_stroke = Stroke::new(1.0, colors.ink);
                widget.bg_stroke = Stroke::new(1.0, colors.line);
                widget.weak_bg_fill = colors.plate;
                widget.bg_fill = colors.plate;
                widget.expansion = 0.0;
            }
            widgets.inactive.weak_bg_fill = colors.panel;
        });
    }
}

const fn shade(color: Color) -> Color32 {
    let [red, green, blue] = color.channels();
    Color32::from_rgb(red, green, blue)
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let folder = env::var_os("WINDIR").map(|windows| Path::new(&windows).join("Fonts"));
    let usual = fonts.families[&FontFamily::Proportional].clone();
    for (family, file) in [
        (FontFamily::Proportional, "segoeui.ttf"),
        (FontFamily::Name(BOLD.into()), "seguisb.ttf"),
    ] {
        let mut names = usual.clone();
        let bytes = folder
            .as_ref()
            .and_then(|folder| fs::read(folder.join(file)).ok());
        if let Some(bytes) = bytes {
            let data = Arc::new(FontData::from_owned(bytes));
            fonts.font_data.insert(file.to_owned(), data);
            names.insert(0, file.to_owned());
        }
        fonts.families.insert(family, names);
    }
    fonts
}
