use crate::color::Color;
use crate::geometry::{Area, Point};
use crate::icons::Icon;
use crate::settings::Format;

pub const ICON: f32 = 20.0;
pub const ICON_GAP: f32 = 8.0;
pub const BUTTON_PADDING: f32 = 15.0;
pub const KNOB_RADIUS: f32 = 8.0;
pub const SWATCHES: usize = Color::READY.len();
const EDGE: f32 = 8.0;
const CELL_WIDTH: f32 = 36.0;
const CELL_HEIGHT: f32 = 34.0;
const CELL_GAP: f32 = 3.0;
const CELL_STEP: f32 = CELL_HEIGHT + CELL_GAP;
const UNDER_TOOLS: [Button; 2] = [Button::Palette, Button::Undo];
const FILM_CELLS: usize = Tool::ALL.len() + UNDER_TOOLS.len();
const FILM_PADDING: f32 = 14.0;
const FILM_TOP: f32 = 8.0;
const FILM_HEIGHT: f32 = FILM_TOP + FILM_CELLS as f32 * CELL_STEP - CELL_GAP;
const ACTIONS_HEIGHT: f32 = CELL_HEIGHT + 2.0 * FILM_PADDING;
const LOWEST_SCREEN: f32 = FILM_HEIGHT + ACTIONS_HEIGHT + 2.0 * EDGE;
const FILM_GAP: f32 = 16.0;
const BUTTON_GAP: f32 = 4.0;
const SAVE_END: f32 = 10.0;
const ARROW_WIDTH: f32 = 33.0;
const BADGE_HEIGHT: f32 = 28.0;
const BADGE_PADDING: f32 = 10.0;
const BADGE_INDENT: f32 = 29.0;
const BADGE_GAP: f32 = 7.0;
const PALETTE_WIDTH: f32 = 276.0;
const PALETTE_PADDING: f32 = 14.0;
const PALETTE_GAP: f32 = 12.0;
const PALETTE_INDENT: f32 = 10.0;
const SWATCH_WIDTH: f32 = 32.0;
const SWATCH_HEIGHT: f32 = 28.0;
const SWATCH_GAP: f32 = 9.0;
const SHADES_HEIGHT: f32 = 132.0;
const HUE_HEIGHT: f32 = 14.0;
const FIELD_TITLE: f32 = 20.0;
const FIELD_HEIGHT: f32 = 34.0;
const FIELD_GAP: f32 = 6.0;
const HEX_WIDTH: f32 = 86.0;
const THICKNESS_WIDTH: f32 = 62.0;
const SLIDER_GAP: f32 = 10.0;
const SAMPLE_HEIGHT: f32 = 46.0;
const MENU_WIDTH: f32 = 132.0;
const MENU_ROW: f32 = 36.0;
const MENU_PADDING: f32 = 6.0;
const MENU_GAP: f32 = 6.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Tool {
    Move,
    #[default]
    Arrow,
    Line,
    Pencil,
    Marker,
    Rectangle,
    Oval,
    Text,
    Number,
    Blur,
}

impl Tool {
    pub const ALL: [Self; 10] = [
        Self::Move,
        Self::Arrow,
        Self::Line,
        Self::Pencil,
        Self::Marker,
        Self::Rectangle,
        Self::Oval,
        Self::Text,
        Self::Number,
        Self::Blur,
    ];

    pub const fn icon(self) -> Icon {
        match self {
            Self::Move => Icon::Move,
            Self::Arrow => Icon::Arrow,
            Self::Line => Icon::Line,
            Self::Pencil => Icon::Pencil,
            Self::Marker => Icon::Marker,
            Self::Rectangle => Icon::Rectangle,
            Self::Oval => Icon::Oval,
            Self::Text => Icon::Text,
            Self::Number => Icon::Number,
            Self::Blur => Icon::Blur,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Hex,
    Channel(usize),
    Thickness,
}

impl Field {
    const COLOR: [Self; 4] = [
        Self::Hex,
        Self::Channel(0),
        Self::Channel(1),
        Self::Channel(2),
    ];

    pub const fn longest(self) -> usize {
        match self {
            Self::Hex => 7,
            Self::Channel(_) => 3,
            Self::Thickness => 2,
        }
    }

    pub const fn accepts(self, symbol: char) -> bool {
        match self {
            Self::Hex => symbol == '#' || symbol.is_ascii_hexdigit(),
            Self::Channel(_) | Self::Thickness => symbol.is_ascii_digit(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Tool(Tool),
    Palette,
    Undo,
    Close,
    Print,
    Save,
    Formats,
    Copy,
    Format(Format),
    Swatch(Color),
    Shades,
    Hue,
    Thickness,
    Field(Field),
}

type Buttons = Vec<(Button, Area)>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub area: Area,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct TextWidths {
    pub save: f32,
    pub copy: f32,
    pub size: f32,
}

#[cfg(test)]
pub const WIDTHS: TextWidths = TextWidths {
    save: 72.0,
    copy: 78.0,
    size: 74.0,
};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub area: Area,
    pub sample: Area,
    pub divider: Area,
}

#[derive(Clone, Debug)]
pub struct Panels {
    pub scale: f32,
    pub visible: Area,
    pub badge: Area,
    pub film: Area,
    pub actions: Area,
    pub strip_buttons: Buttons,
    pub palette: Option<Palette>,
    pub menu: Option<Area>,
    pub popup_buttons: Buttons,
}

impl Panels {
    pub fn new(
        selection: &Area,
        screen: &Screen,
        widths: &TextWidths,
        recent_colors: Option<&[Color]>,
        is_menu_open: bool,
    ) -> Self {
        let scale = screen.scale.min(screen.area.height() / LOWEST_SCREEN);
        let selection = selection.scaled(1.0 / scale);
        let visible = screen.area.scaled(1.0 / scale).grown(-EDGE);
        let (film, actions, strip_buttons) = strips(&selection, &visible, widths);
        let mut panels = Self {
            scale,
            visible,
            badge: badge(&selection, &visible, (&film, &actions), widths),
            film,
            actions,
            strip_buttons,
            palette: None,
            menu: None,
            popup_buttons: Vec::new(),
        };
        if let Some(recent_colors) = recent_colors {
            let (palette, buttons) = palette(&film, &visible, recent_colors);
            panels.palette = Some(palette);
            panels.popup_buttons.extend(buttons);
        }
        if let Some(arrow) = panels.area_of(Button::Formats).filter(|_| is_menu_open) {
            let (menu, buttons) = menu(&actions, &arrow, &visible);
            panels.menu = Some(menu);
            panels.popup_buttons.extend(buttons);
        }
        panels
    }

    pub fn button_at(&self, point: Point) -> Option<Button> {
        let spot = self.spot(point);
        let buttons = if self.is_on_popup(spot) {
            &self.popup_buttons
        } else {
            &self.strip_buttons
        };
        buttons
            .iter()
            .find(|(_, area)| area.contains(spot))
            .map(|(button, _)| *button)
    }

    pub fn is_covered(&self, point: Point) -> bool {
        let spot = self.spot(point);
        self.is_on_popup(spot) || self.film.contains(spot) || self.actions.contains(spot)
    }

    pub fn area_of(&self, button: Button) -> Option<Area> {
        self.buttons()
            .find(|(other, _)| *other == button)
            .map(|(_, area)| *area)
    }

    pub fn track_of(&self, button: Button) -> Option<Area> {
        let area = self.area_of(button)?;
        let end = if button == Button::Thickness {
            KNOB_RADIUS
        } else {
            0.0
        };
        Some(Area {
            left: area.left + end,
            right: area.right - end,
            ..area
        })
    }

    pub fn share_at(&self, button: Button, point: Point) -> Option<Point> {
        let track = self.track_of(button)?;
        let way = self.spot(point) - Point::new(track.left, track.bottom);
        Some(Point::new(
            (way.x / track.width()).clamp(0.0, 1.0),
            (-way.y / track.height()).clamp(0.0, 1.0),
        ))
    }

    fn spot(&self, point: Point) -> Point {
        Point::new(point.x / self.scale, point.y / self.scale)
    }

    fn is_on_popup(&self, spot: Point) -> bool {
        let palette = self.palette.map(|palette| palette.area);
        [palette, self.menu]
            .into_iter()
            .flatten()
            .any(|area| area.contains(spot))
    }

    fn buttons(&self) -> impl Iterator<Item = &(Button, Area)> {
        self.popup_buttons.iter().chain(&self.strip_buttons)
    }
}

fn strips(selection: &Area, visible: &Area, widths: &TextWidths) -> (Area, Area, Buttons) {
    let icon_width = BUTTON_PADDING + ICON;
    let actions = [
        (Button::Close, icon_width + BUTTON_PADDING, BUTTON_GAP),
        (Button::Print, icon_width + BUTTON_PADDING, BUTTON_GAP),
        (
            Button::Save,
            icon_width + ICON_GAP + widths.save + SAVE_END,
            0.0,
        ),
        (Button::Formats, ARROW_WIDTH, BUTTON_GAP),
        (
            Button::Copy,
            icon_width + ICON_GAP + widths.copy + BUTTON_PADDING,
            0.0,
        ),
    ];
    let film_width = CELL_WIDTH + 2.0 * FILM_PADDING;
    let actions_width: f32 = actions.iter().map(|(_, width, gap)| width + gap).sum();
    let width = actions_width + 2.0 * FILM_PADDING;
    let whole = Area::sized(
        selection.right + FILM_GAP + film_width - width,
        selection.bottom + FILM_GAP - FILM_HEIGHT,
        width,
        FILM_HEIGHT + ACTIONS_HEIGHT,
    )
    .kept_inside(visible);
    let film = Area {
        left: whole.right - film_width,
        bottom: whole.top + FILM_HEIGHT,
        ..whole
    };
    let row = Area {
        top: film.bottom,
        ..whole
    };

    let mut buttons = Vec::new();
    let cells = Tool::ALL.map(Button::Tool).into_iter().chain(UNDER_TOOLS);
    for (index, button) in cells.enumerate() {
        let top = film.top + FILM_TOP + index as f32 * CELL_STEP;
        let cell = Area::sized(film.left + FILM_PADDING, top, CELL_WIDTH, CELL_HEIGHT);
        buttons.push((button, cell));
    }
    let mut left = row.left + FILM_PADDING;
    for (button, width, gap) in actions {
        let place = Area::sized(left, row.top + FILM_PADDING, width, CELL_HEIGHT);
        buttons.push((button, place));
        left += width + gap;
    }
    (film, row, buttons)
}

fn palette(film: &Area, visible: &Area, recent_colors: &[Color]) -> (Palette, Buttons) {
    let heights = [
        SWATCH_HEIGHT,
        SHADES_HEIGHT,
        HUE_HEIGHT,
        FIELD_TITLE + FIELD_HEIGHT,
        SWATCH_HEIGHT,
        1.0,
        FIELD_TITLE + FIELD_HEIGHT,
        SAMPLE_HEIGHT,
    ];
    let content: f32 = heights.iter().map(|height| height + PALETTE_GAP).sum();
    let height = content - PALETTE_GAP + 2.0 * PALETTE_PADDING;
    let area = Area::sized(
        film.left - PALETTE_INDENT - PALETTE_WIDTH,
        film.bottom - height,
        PALETTE_WIDTH,
        height,
    )
    .kept_inside(visible);
    let inner = area.grown(-PALETTE_PADDING);
    let mut top = inner.top;
    let [ready, shades, hue, numbers, recent, divider, size, sample] = heights.map(|height| {
        let row = Area {
            top,
            bottom: top + height,
            ..inner
        };
        top = row.bottom + PALETTE_GAP;
        row
    });

    let mut buttons = vec![(Button::Shades, shades), (Button::Hue, hue)];
    for (row, colors) in [(ready, &Color::READY[..]), (recent, recent_colors)] {
        for (index, color) in colors.iter().enumerate() {
            let left = row.left + index as f32 * (SWATCH_WIDTH + SWATCH_GAP);
            let swatch = Area::sized(left, row.top, SWATCH_WIDTH, SWATCH_HEIGHT);
            buttons.push((Button::Swatch(*color), swatch));
        }
    }
    let channel_width = (inner.width() - HEX_WIDTH - 3.0 * FIELD_GAP) / 3.0;
    let mut left = inner.left;
    for field in Field::COLOR {
        let width = if field == Field::Hex {
            HEX_WIDTH
        } else {
            channel_width
        };
        let place = Area::sized(left, numbers.top + FIELD_TITLE, width, FIELD_HEIGHT);
        buttons.push((Button::Field(field), place));
        left = place.right + FIELD_GAP;
    }
    let field = Area {
        left: size.right - THICKNESS_WIDTH,
        top: size.top + FIELD_TITLE,
        ..size
    };
    let slider = Area {
        left: size.left,
        right: field.left - SLIDER_GAP,
        ..field
    };
    buttons.push((Button::Thickness, slider));
    buttons.push((Button::Field(Field::Thickness), field));
    let palette = Palette {
        area,
        sample,
        divider,
    };
    (palette, buttons)
}

fn menu(actions: &Area, arrow: &Area, visible: &Area) -> (Area, Buttons) {
    let height = Format::ALL.len() as f32 * MENU_ROW + 2.0 * MENU_PADDING;
    let below = actions.bottom + MENU_GAP;
    let top = if below + height > visible.bottom {
        actions.top - MENU_GAP - height
    } else {
        below
    };
    let area = Area::sized(arrow.right - MENU_WIDTH, top, MENU_WIDTH, height).kept_inside(visible);
    let inner = area.grown(-MENU_PADDING);
    let mut buttons = Vec::new();
    for (index, format) in Format::ALL.into_iter().enumerate() {
        let top = inner.top + index as f32 * MENU_ROW;
        let row = Area::sized(inner.left, top, inner.width(), MENU_ROW);
        buttons.push((Button::Format(format), row));
    }
    (area, buttons)
}

fn badge(
    selection: &Area,
    visible: &Area,
    (film, actions): (&Area, &Area),
    widths: &TextWidths,
) -> Area {
    let above = selection.top - BADGE_GAP - BADGE_HEIGHT;
    let top = if above < visible.top {
        selection.top + BADGE_GAP
    } else {
        above
    };
    let left = selection.left + BADGE_INDENT;
    let width = widths.size + 2.0 * BADGE_PADDING;
    let place = Area::sized(left, top, width, BADGE_HEIGHT).kept_inside(visible);
    if !place.overlaps(film) && !place.overlaps(actions) {
        return place;
    }
    let left = place.left.min(film.left - BADGE_GAP - width);
    let top = place.top.min(actions.top - BADGE_GAP - BADGE_HEIGHT);
    Area::sized(left, top, width, BADGE_HEIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(selection: Area, scale: f32) -> Panels {
        let screen = Screen {
            area: Area::sized(-1920.0, 0.0, 1920.0, 1080.0),
            scale,
        };
        let recent_colors = [Color(0x0012_3456); SWATCHES];
        let panels = Panels::new(&selection, &screen, &WIDTHS, Some(&recent_colors), true);
        for (button, area) in panels.buttons() {
            let kept = area.cut_to(&panels.visible);
            assert_eq!(kept, *area, "{button:?} {selection:?}");
        }
        let badge = panels.badge;
        assert_eq!(badge.cut_to(&panels.visible), badge, "{selection:?}");
        assert!(!badge.overlaps(&panels.film), "{selection:?}");
        assert!(!badge.overlaps(&panels.actions), "{selection:?}");
        let copy = panels.area_of(Button::Copy).unwrap();
        assert!(!copy.overlaps(&panels.film), "{selection:?}");
        panels
    }

    #[test]
    fn panels_stand_next_to_a_small_selection() {
        let panels = check(Area::sized(-1500.0, 200.0, 600.0, 384.0), 1.0);
        assert_eq!(panels.film.left, -884.0);
        assert_eq!(panels.actions.top, 600.0);
        assert_eq!(panels.film.bottom, panels.actions.top);
        assert_eq!(panels.film.right, panels.actions.right);
        assert!(panels.badge.bottom < 200.0);
    }

    #[test]
    fn panels_stay_on_the_screen_with_any_selection() {
        for scale in [1.0, 1.25, 1.5, 2.0, 2.5, 4.0] {
            check(Area::sized(-1920.0, 0.0, 1920.0, 1080.0), scale);
            check(Area::sized(-1920.0, 0.0, 10.0, 10.0), scale);
            check(Area::sized(-12.0, 1068.0, 10.0, 10.0), scale);
            check(Area::sized(-150.0, 700.0, 100.0, 40.0), scale);
            check(Area::sized(-1920.0, 1000.0, 1900.0, 80.0), scale);
        }
    }

    #[test]
    fn open_palette_covers_the_buttons_under_it() {
        let panels = check(Area::sized(-1320.0, 100.0, 600.0, 200.0), 1.0);
        let save = panels.area_of(Button::Save).unwrap();
        let hidden = Point::new(save.center().x, save.top + 3.0);
        assert!(panels.palette.unwrap().area.contains(hidden));
        assert_eq!(panels.button_at(hidden), None);
        assert!(panels.is_covered(hidden));
    }

    #[test]
    fn button_is_found_under_the_cursor_on_a_scaled_screen() {
        let panels = check(Area::sized(-1500.0, 200.0, 600.0, 384.0), 1.5);
        let center = panels.area_of(Button::Undo).unwrap().scaled(1.5).center();
        assert_eq!(panels.button_at(center), Some(Button::Undo));
        assert!(panels.is_covered(center));
    }

    #[test]
    fn knob_stands_under_the_cursor() {
        let panels = check(Area::sized(-1500.0, 200.0, 600.0, 384.0), 1.0);
        let slider = panels.area_of(Button::Thickness).unwrap();
        let share = |x: f32| {
            let point = Point::new(x, slider.center().y);
            panels.share_at(Button::Thickness, point).unwrap().x
        };
        assert_eq!(share(slider.left + KNOB_RADIUS), 0.0);
        assert_eq!(share(slider.center().x), 0.5);
        assert_eq!(share(slider.right - KNOB_RADIUS), 1.0);
    }
}
