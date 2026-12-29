use std::fs;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FallbackRequest, FontData, FontDefinitions, FontFamily, FontId,
    FontInsert, Stroke, Ui, vec2,
};
use screenshotix::color::Color;
use screenshotix::launch::windows_folder;

pub const YELLOW: Color32 = shade(Color::YELLOW);
pub const YELLOW_HOVERED: Color32 = shade(Color::YELLOW_HOVERED);
pub const BLACK: Color32 = shade(Color::BLACK);
pub const FILM: Color32 = shade(Color::FILM);
pub const RING: Color32 = shade(Color::RING);
pub const ERROR: Color32 = shade(Color::RED);
pub const FADED: Color32 = shade(Color::FADED);
pub const PAPER: Color32 = shade(Color::PAPER);
pub const CELL: Color32 = shade(Color::CELL);
pub const CELL_HOVERED: Color32 = shade(Color::CELL_HOVERED);
pub const OUTLINE: Color32 = shade(Color::TRACK);
pub const MOUNT: Color32 = shade(Color(0x00DD_E5F2));
pub const TITLE_SIZE: f32 = 22.0;
pub const LARGE_SIZE: f32 = 15.0;
pub const TEXT_SIZE: f32 = 14.0;
pub const DETAIL_SIZE: f32 = 13.0;
const INK: Color32 = shade(Color(0x0012_1A28));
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
        soft: FADED,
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
            plate: CELL,
            hovered: CELL_HOVERED,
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
    context.add_font_provider(Arc::new(spare_font));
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
    let usual = fonts.families[&FontFamily::Proportional].clone();
    for (family, file) in [
        (FontFamily::Proportional, "segoeui.ttf"),
        (FontFamily::Name(BOLD.into()), "seguisb.ttf"),
    ] {
        let mut names = usual.clone();
        if let Some(data) = windows_font(file) {
            let data = Arc::new(data);
            fonts.font_data.insert(file.to_owned(), data);
            names.insert(0, file.to_owned());
        }
        fonts.families.insert(family, names);
    }
    fonts
}

fn windows_font(file: &str) -> Option<FontData> {
    let file = windows_folder().join("Fonts").join(file);
    fs::read(file).ok().map(FontData::from_owned)
}

fn spare_font(request: &FallbackRequest<'_>) -> Option<FontInsert> {
    let files: &[&str] = match request.cluster.chars().next()? {
        '\u{0900}'..='\u{0DFF}' => &["Nirmala.ttc", "Nirmala.ttf"],
        '\u{0E00}'..='\u{0EFF}' | '\u{1780}'..='\u{17FF}' => &["LeelawUI.ttf"],
        '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7FF}' => {
            &["malgun.ttf"]
        }
        '\u{2E80}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FF00}'..='\u{FFEF}'
        | '\u{20000}'..='\u{3FFFF}' => &["msyh.ttc"],
        _ => &["seguisym.ttf"],
    };
    files.iter().find_map(|file| {
        let data = windows_font(file)?;
        Some(FontInsert::new(file, data, Vec::new()))
    })
}
