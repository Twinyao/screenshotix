use std::sync::mpsc::Receiver;

use eframe::egui::{
    Align, Align2, Color32, Context, Frame, Layout, Margin, Popup, PopupCloseBehavior, Rect,
    RectAlign, ScrollArea, Sense, Slider, SliderClamping, Stroke, Ui, UiBuilder, Vec2, pos2, vec2,
};
use screenshotix::agent::{self, Request};
use screenshotix::icons::Icon;
use screenshotix::recording::Subject;
use screenshotix::recording::capture::displays;
use screenshotix::recording::encoder::{offers, offers_file};
use screenshotix::recording::media;
use screenshotix::recording::plan::{Encoding, Extent};
use screenshotix::settings::video::{Compression, Quality, Rate, Size, Video};
use screenshotix::settings::{Action, Settings};
use screenshotix::texts::Texts;
use screenshotix::win;
use windows_core::Result;

use super::{CAPTURE_GAP, share_of};
use crate::background;
use crate::style::{Colors, DETAIL_SIZE, ERROR, FADED, FILM, OUTLINE, bold, regular};
use crate::widgets::{self, Look};

const CARD_HEIGHT: f32 = 128.0;
const CARD_PADDING: f32 = 14.0;
const CARD_LINE: f32 = 24.0;
const CARD_ICON: f32 = 20.0;
const SAME_HEIGHT: f32 = 42.0;
const SAME_GAP: f32 = 6.0;
const LIST_WIDTH: f32 = 292.0;
const LIST_MARGIN: i8 = 9;
const LIST_GAP: f32 = 12.0;
const LIST_EDGE: f32 = 32.0;
const LABEL_HEIGHT: f32 = 25.0;
const CHIP_HEIGHT: f32 = 27.0;
const CHIP_GAP: f32 = 4.0;
const SLIDER_HEIGHT: f32 = 32.0;
const NUMBER_WIDTH: f32 = 84.0;

type Offered = Result<Vec<Compression>>;

#[derive(Default)]
pub struct VideoSide {
    search: Option<Receiver<Offered>>,
    offered: Option<Offered>,
}

struct Choice<'a> {
    encoding: Encoding<'a>,
    offered: Option<&'a Offered>,
}

struct Chip<T> {
    value: T,
    title: String,
    is_chosen: bool,
    is_possible: bool,
}

impl<'a> Choice<'a> {
    fn new(video: &'a Video, screen: Extent, offered: Option<&'a Offered>) -> Self {
        let known = match offered {
            None => video.compression.as_slice(),
            Some(Ok(offered)) => offered,
            Some(Err(_)) => &[],
        };
        let encoding = Encoding {
            video,
            offered: known,
            screen,
            source: None,
            home: None,
        };
        Self { encoding, offered }
    }

    fn sizes(&self) -> Vec<Chip<Size>> {
        let texts = &Texts::current().video;
        let chip = |size: Size| Chip {
            value: size,
            title: texts.size_name(size),
            is_chosen: size == self.encoding.video.size,
            is_possible: self.encoding.is_possible(size),
        };
        Size::ALL.map(chip).into()
    }

    fn rates(&self) -> Vec<Chip<Rate>> {
        let (current, fastest) = (self.encoding.rate(), self.encoding.fastest());
        let chip = |rate: Rate| Chip {
            value: rate,
            title: rate.frames().to_string(),
            is_chosen: rate.frames() == current,
            is_possible: rate.frames() <= fastest,
        };
        Rate::ALL.map(chip).into()
    }

    fn compressions(&self) -> Vec<Chip<Compression>> {
        if self.offered.is_none() {
            return Vec::new();
        }
        let texts = &Texts::current().video;
        let chosen = self.encoding.compression();
        let chip = |compression: Compression| Chip {
            value: compression,
            title: texts.compression_name(compression),
            is_chosen: Some(compression) == chosen,
            is_possible: true,
        };
        self.encoding.compressions().into_iter().map(chip).collect()
    }

    fn quality(&self) -> String {
        let texts = &Texts::current().video;
        match self.encoding.video.quality {
            Quality::Own => texts.megabits(self.encoding.video.bitrate),
            quality => texts.quality_name(quality).to_owned(),
        }
    }
}

impl VideoSide {
    pub fn show(&mut self, ui: &mut Ui, room: Rect, settings: &mut Settings) {
        self.look_for_encoders(ui.ctx());
        let edge = room.bottom() - CARD_HEIGHT;
        let (top, card) = room.split_top_bottom_at_y(edge);
        show_subjects(ui, top.with_max_y(top.bottom() - CAPTURE_GAP), settings);
        let video = settings.video.clone();
        let choice = Choice::new(&video, tallest_screen(), self.offered.as_ref());
        show_quality(ui, card, &choice, settings);
    }

    fn look_for_encoders(&mut self, context: &Context) {
        let search = self.search.get_or_insert_with(|| {
            background::run(context, || {
                let offers = offers(&offers_file()?)?;
                Ok(offers.iter().map(|offer| offer.compression).collect())
            })
        });
        if let Ok(offered) = search.try_recv() {
            self.offered = Some(offered);
        }
    }
}

fn tallest_screen() -> Extent {
    let screens = displays().into_iter().map(|display| Extent {
        width: display.bounds.width.unsigned_abs(),
        height: display.bounds.height.unsigned_abs(),
    });
    screens
        .max_by_key(|screen| (screen.height, screen.width))
        .unwrap_or(Extent {
            width: 0,
            height: 0,
        })
}

fn show_subjects(ui: &mut Ui, room: Rect, settings: &Settings) {
    let texts = &Texts::current().video;
    let hotkey = |action| {
        let hotkey = settings.hotkeys.get(action);
        hotkey.map_or(String::new(), |hotkey| hotkey.to_string())
    };
    let width = share_of(room.width(), 3);
    for (index, (subject, icon, title, detail)) in (0_u8..).zip([
        (
            Subject::Region,
            Icon::Frame,
            texts.record_region,
            hotkey(Action::Record),
        ),
        (
            Subject::Window,
            Icon::Window,
            texts.record_window,
            texts.window_way.to_owned(),
        ),
        (
            Subject::Screen,
            Icon::Screen,
            texts.record_screen,
            texts.screen_way.to_owned(),
        ),
    ]) {
        let left = room.left() + f32::from(index) * (width + CAPTURE_GAP);
        let column = Rect::from_min_size(pos2(left, room.top()), vec2(width, room.height()));
        let (tile, same) = if subject == Subject::Region {
            let edge = column.bottom() - SAME_HEIGHT;
            let (tile, same) = column.split_top_bottom_at_y(edge);
            (tile.with_max_y(edge - SAME_GAP), Some(same))
        } else {
            (column, None)
        };
        if widgets::video_cell(ui, tile, icon, title, &detail).clicked() {
            agent::send(Request::Record(subject));
        }
        let has_region = settings.video.last_region.is_some();
        if same.is_some_and(|area| {
            widgets::row_cell(ui, area, Icon::Again, texts.same_region, has_region).clicked()
        }) {
            agent::send(Request::Record(Subject::Same));
        }
    }
}

fn show_quality(ui: &mut Ui, area: Rect, choice: &Choice<'_>, settings: &mut Settings) {
    let texts = &Texts::current().video;
    let colors = Colors::of(ui);
    ui.painter().rect_filled(area, 5.0, colors.cell.plate);
    let inner = area.shrink(CARD_PADDING);
    let line = |index: u8| {
        let shift = CARD_LINE * (f32::from(index) + 0.5);
        pos2(inner.left(), inner.top() + shift)
    };
    widgets::paint_signed(
        ui,
        line(0),
        Icon::Film,
        CARD_ICON,
        texts.quality,
        colors.cell.ink,
    );
    let size = texts.size_name(choice.encoding.video.size);
    let (compression, ink) = match (choice.encoding.compression(), choice.offered) {
        (Some(compression), _) => (texts.compression_name(compression), colors.soft),
        (None, None) => (Texts::current().checking.to_owned(), colors.soft),
        (None, Some(Err(_))) if media::is_available() => (texts.search_failed.to_owned(), ERROR),
        (None, Some(_)) => (texts.no_compression.to_owned(), ERROR),
    };
    for (index, text, ink) in [
        (
            1,
            format!("{size}, {}", texts.frames(choice.encoding.rate())),
            colors.soft,
        ),
        (2, choice.quality(), colors.soft),
        (3, compression, ink),
    ] {
        ui.painter().text(
            line(index),
            Align2::LEFT_CENTER,
            text,
            regular(DETAIL_SIZE),
            ink,
        );
    }
    let layout = Layout::right_to_left(Align::Max);
    let place = UiBuilder::new().max_rect(inner).layout(layout);
    let button = widgets::button(&mut ui.new_child(place), texts.choose, Look::Usual);
    let frame = Frame::new()
        .fill(FILM)
        .stroke(Stroke::new(1.0, OUTLINE))
        .corner_radius(8.0)
        .inner_margin(Margin::same(LIST_MARGIN));
    Popup::from_toggle_button_response(&button)
        .align(RectAlign::LEFT_END)
        .align_alternatives(&[])
        .gap(LIST_GAP)
        .width(LIST_WIDTH)
        .frame(frame)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_max_height(ui.ctx().content_rect().height() - LIST_EDGE);
            ScrollArea::vertical().show(ui, |ui| show_list(ui, choice, settings));
        });
}

fn show_list(ui: &mut Ui, choice: &Choice<'_>, settings: &mut Settings) {
    let texts = &Texts::current().video;
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    ui.spacing_mut().interact_size.y = CHIP_HEIGHT;
    let video = choice.encoding.video;
    let size = chips(ui, texts.size, 3, &choice.sizes());
    let rate = chips(ui, texts.rate, 4, &choice.rates());
    let qualities = Quality::ALL.map(|quality| Chip {
        value: quality,
        title: texts.quality_name(quality).to_owned(),
        is_chosen: quality == video.quality,
        is_possible: true,
    });
    let quality = chips(ui, texts.quality, 2, &qualities);
    if video.quality == Quality::Own {
        show_bitrate(ui, settings);
    }
    let compressions = choice.compressions();
    let compression = if compressions.is_empty() {
        None
    } else {
        chips(ui, texts.compression, 2, &compressions)
    };
    if let Some(size) = size {
        change(settings, |video| video.size = size);
    }
    if let Some(rate) = rate {
        change(settings, |video| video.rate = rate);
    }
    if let Some(quality) = quality.filter(|quality| *quality != video.quality) {
        let megabits = choice.encoding.megabits();
        change(settings, |video| {
            video.quality = quality;
            if quality == Quality::Own {
                video.bitrate = megabits;
            }
        });
    }
    if compression.is_some() {
        change(settings, |video| video.compression = compression);
    }
}

fn change(settings: &mut Settings, change: impl FnOnce(&mut Video)) {
    match Settings::update(&Settings::file(), |settings| change(&mut settings.video)) {
        Ok(changed) => *settings = changed,
        Err(error) => win::show_error(&error),
    }
}

fn chips<T: Copy>(ui: &mut Ui, label: &str, columns: usize, chips: &[Chip<T>]) -> Option<T> {
    let width = ui.available_width();
    let (area, _) = ui.allocate_exact_size(vec2(width, LABEL_HEIGHT), Sense::hover());
    ui.painter().text(
        area.left_center(),
        Align2::LEFT_CENTER,
        label,
        regular(DETAIL_SIZE),
        FADED,
    );
    let size = vec2((width + CHIP_GAP) / columns as f32 - CHIP_GAP, CHIP_HEIGHT);
    let mut clicked = None;
    for row in chips.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = CHIP_GAP;
            for chip in row {
                let response =
                    widgets::chip(ui, size, &chip.title, chip.is_chosen, chip.is_possible);
                if response.clicked() {
                    clicked = Some(chip.value);
                }
            }
        });
        ui.add_space(CHIP_GAP);
    }
    clicked
}

fn show_bitrate(ui: &mut Ui, settings: &mut Settings) {
    let width = ui.available_width();
    ui.allocate_ui(vec2(width, SLIDER_HEIGHT), |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().slider_width = width - NUMBER_WIDTH;
            let bitrate = &mut settings.video.bitrate;
            let slider = Slider::new(bitrate, Video::LOWEST_BITRATE..=Video::HIGHEST_BITRATE)
                .show_value(false)
                .trailing_fill(true)
                .clamping(SliderClamping::Always);
            let response = ui.add(slider);
            let number = Texts::current().video.megabits(settings.video.bitrate);
            let end = ui.max_rect().right_center();
            ui.painter().text(
                end,
                Align2::RIGHT_CENTER,
                number,
                bold(DETAIL_SIZE),
                Color32::WHITE,
            );
            let is_set = response.drag_stopped() || response.changed() && !response.dragged();
            if is_set {
                let bitrate = settings.video.bitrate;
                change(settings, |video| video.bitrate = bitrate);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use screenshotix::settings::video::{Codec, Maker};
    use windows_core::Error;

    use super::*;

    const SCREEN: Extent = Extent {
        width: 2560,
        height: 1440,
    };
    const AMD: Compression = Compression {
        codec: Codec::H264,
        maker: Maker::Amd,
    };
    const PROCESSOR: Compression = Compression {
        codec: Codec::H264,
        maker: Maker::Processor,
    };

    fn video(compression: Compression) -> Video {
        Video {
            compression: Some(compression),
            ..Video::default()
        }
    }

    #[test]
    fn saved_encoder_is_shown_but_not_offered_during_the_search() {
        let video = video(PROCESSOR);
        let choice = Choice::new(&video, SCREEN, None);
        assert_eq!(choice.encoding.compression(), Some(PROCESSOR));
        assert!(choice.compressions().is_empty());
    }

    #[test]
    fn chosen_encoder_is_marked_among_the_offered_ones() {
        let video = video(PROCESSOR);
        let offered = Ok(vec![PROCESSOR, AMD]);
        let chips = Choice::new(&video, SCREEN, Some(&offered)).compressions();
        let marks: Vec<_> = chips
            .iter()
            .map(|chip| (chip.value, chip.is_chosen))
            .collect();
        assert_eq!(marks, [(AMD, false), (PROCESSOR, true)]);
    }

    #[test]
    fn fault_of_the_search_leaves_nothing_to_choose() {
        let (video, fault) = (video(AMD), Err(Error::empty()));
        let choice = Choice::new(&video, SCREEN, Some(&fault));
        assert_eq!(choice.encoding.compression(), None);
        assert!(choice.compressions().is_empty());
    }

    #[test]
    fn processor_offers_no_more_frames_than_it_can_give() {
        let video = Video {
            rate: Rate::Fps144,
            ..video(PROCESSOR)
        };
        let offered = Ok(vec![PROCESSOR, AMD]);
        for chip in Choice::new(&video, SCREEN, Some(&offered)).rates() {
            assert_eq!(chip.is_possible, chip.value.frames() <= 60);
            assert_eq!(chip.is_chosen, chip.value == Rate::Fps60);
        }
        let offered = Ok(vec![AMD]);
        let fast = Choice::new(&video, SCREEN, Some(&offered)).rates();
        assert!(fast.iter().all(|chip| chip.is_possible));
    }

    #[test]
    fn sizes_above_the_screen_cannot_be_chosen() {
        let video = Video::default();
        for chip in Choice::new(&video, SCREEN, None).sizes() {
            assert_eq!(chip.is_possible, chip.value != Size::Lines2160);
            assert_eq!(chip.is_chosen, chip.value == Size::Lines1080);
        }
    }
}
