use super::region::{EXACT_SIZES, Ratio};
use super::sheet::{Chip, Ruler, Sheet, Writer};
use super::{Aim, Button, film};
use crate::recording::plan::{Encoding, Extent};
use crate::settings::video::{Compression, Countdown, Quality, Rate, Size, Video};
use crate::texts::Texts;

pub struct Targets<'a> {
    pub chosen: Aim,
    pub window: &'a str,
    pub screen: Extent,
    pub last_region: Option<Extent>,
}

pub fn targets(ruler: &Ruler<'_>, hovered: Option<Button>, targets: &Targets<'_>) -> Sheet {
    let texts = Texts::current();
    let mut writer = Writer::list(ruler, hovered);
    for (aim, detail) in [
        (Aim::Region, String::new()),
        (Aim::Window, targets.window.to_owned()),
        (Aim::Screen, film::dimensions(targets.screen)),
    ] {
        let name = film::aim_name(aim, texts);
        writer.choice(Button::Aim(aim), aim == targets.chosen, name, &detail);
    }
    if let Some(last) = targets.last_region {
        writer.rule();
        let name = texts.video.same_region;
        writer.choice(Button::SameRegion, false, name, &film::dimensions(last));
    }
    writer.finish_list()
}

pub fn short(encoding: &Encoding<'_>) -> String {
    let size = Texts::current().video.size_name(encoding.video.size);
    format!("{size}, {}", encoding.rate())
}

pub fn quality(ruler: &Ruler<'_>, hovered: Option<Button>, encoding: &Encoding<'_>) -> Sheet {
    let texts = &Texts::current().video;
    let video = encoding.video;
    let mut writer = Writer::list(ruler, hovered);

    writer.caption(texts.size);
    let sizes = Size::ALL.map(|size| (size, texts.size_name(size)));
    let chips = sizes.each_ref().map(|(size, name)| Chip {
        button: Button::Size(*size),
        text: name,
        is_chosen: *size == video.size,
        is_possible: encoding.is_possible(*size),
    });
    writer.chips(3, &chips);

    writer.caption(texts.rate);
    let (current, fastest) = (encoding.rate(), encoding.fastest());
    let rates = Rate::ALL.map(|rate| (rate, rate.frames().to_string()));
    let chips = rates.each_ref().map(|(rate, name)| Chip {
        button: Button::Rate(*rate),
        text: name,
        is_chosen: rate.frames() == current,
        is_possible: rate.frames() <= fastest,
    });
    writer.chips(4, &chips);

    writer.caption(texts.quality);
    let chips = Quality::ALL.map(|quality| Chip {
        button: Button::Quality(quality),
        text: texts.quality_name(quality),
        is_chosen: quality == video.quality,
        is_possible: true,
    });
    writer.chips(2, &chips);
    if video.quality == Quality::Own {
        let share = share_of_bitrate(video.bitrate);
        writer.slider(Button::Bitrate, share, &texts.megabits(video.bitrate));
    }

    if !encoding.offered.is_empty() {
        writer.caption(texts.compression);
        let current = encoding.compression();
        let names: Vec<(Compression, String)> = encoding
            .compressions()
            .into_iter()
            .map(|offer| (offer, texts.compression_name(offer)))
            .collect();
        let chips: Vec<Chip<'_>> = names
            .iter()
            .map(|(offer, name)| Chip {
                button: Button::Compression(*offer),
                text: name,
                is_chosen: Some(*offer) == current,
                is_possible: true,
            })
            .collect();
        writer.chips(2, &chips);
    }

    if let Some(Extent { width, height }) = encoding.output() {
        writer.rule();
        writer.caption(&Texts::current().recording.result(width, height));
    }
    writer.finish_list()
}

pub fn more(ruler: &Ruler<'_>, hovered: Option<Button>, video: &Video) -> Sheet {
    let texts = Texts::current();
    let mut writer = Writer::list(ruler, hovered);
    writer.caption(texts.recording.countdown);
    let names = Countdown::ALL.map(|countdown| {
        let name = match countdown {
            Countdown::None => texts.recording.no_countdown.to_owned(),
            limited => limited.seconds().to_string(),
        };
        (countdown, name)
    });
    let chips = names.each_ref().map(|(countdown, name)| Chip {
        button: Button::Countdown(*countdown),
        text: name,
        is_chosen: *countdown == video.countdown,
        is_possible: true,
    });
    writer.chips(chips.len(), &chips);
    writer.rule();
    writer.switch(Button::Cursor, video.is_cursor_shown, texts.show_cursor);
    writer.finish_list()
}

pub fn sizes(
    ruler: &Ruler<'_>,
    hovered: Option<Button>,
    ratio: Option<Ratio>,
    screen: Extent,
) -> Sheet {
    let texts = &Texts::current().recording;
    let mut writer = Writer::list(ruler, hovered);
    writer.caption(texts.sides);
    let mut names = vec![(None, texts.any_sides.to_owned())];
    names.extend(Ratio::ALL.map(|ratio| {
        let name = format!("{}:{}", ratio.width, ratio.height);
        (Some(ratio), name)
    }));
    let chips: Vec<Chip<'_>> = names
        .iter()
        .map(|(choice, name)| Chip {
            button: Button::Ratio(*choice),
            text: name,
            is_chosen: *choice == ratio,
            is_possible: true,
        })
        .collect();
    writer.chips(chips.len(), &chips);
    writer.caption(texts.exact_size);
    for size in EXACT_SIZES {
        let is_possible = size.width <= screen.width && size.height <= screen.height;
        writer.plain_row(Button::Exact(size), is_possible, &film::dimensions(size));
    }
    writer.finish_list()
}

pub fn share_of_bitrate(megabits: u32) -> f32 {
    let range = Video::HIGHEST_BITRATE - Video::LOWEST_BITRATE;
    (megabits - Video::LOWEST_BITRATE) as f32 / range as f32
}

pub fn bitrate_at(share: f32) -> u32 {
    let range = Video::HIGHEST_BITRATE - Video::LOWEST_BITRATE;
    Video::LOWEST_BITRATE + (share.clamp(0.0, 1.0) * range as f32).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::panel::tests::ruler;
    use crate::settings::video::{Codec, Maker};

    const NVIDIA: Compression = Compression {
        codec: Codec::H264,
        maker: Maker::Nvidia,
    };
    const PROCESSOR: Compression = Compression {
        codec: Codec::H264,
        maker: Maker::Processor,
    };
    const SCREEN: Extent = Extent {
        width: 2560,
        height: 1440,
    };

    fn encoding<'a>(video: &'a Video, offered: &'a [Compression]) -> Encoding<'a> {
        Encoding {
            video,
            offered,
            screen: SCREEN,
            source: Some(SCREEN),
            home: None,
        }
    }

    fn buttons(sheet: &Sheet) -> Vec<Button> {
        sheet.buttons.iter().map(|(button, _)| *button).collect()
    }

    #[test]
    fn sizes_above_the_screen_cannot_be_chosen() {
        let video = Video::default();
        let buttons = buttons(&quality(&ruler, None, &encoding(&video, &[NVIDIA])));
        assert!(!buttons.contains(&Button::Size(Size::Lines2160)));
        assert!(buttons.contains(&Button::Size(Size::Lines1440)));
        assert!(buttons.contains(&Button::Size(Size::Original)));
    }

    #[test]
    fn only_offered_encoders_are_listed() {
        let video = Video::default();
        let listed = |offered: &[Compression]| {
            let sheet = quality(&ruler, None, &encoding(&video, offered));
            buttons(&sheet)
                .into_iter()
                .filter(|button| matches!(button, Button::Compression(_)))
                .count()
        };
        assert_eq!(listed(&[NVIDIA, PROCESSOR]), 2);
        assert_eq!(listed(&[]), 0);
    }

    #[test]
    fn processor_is_not_asked_for_more_than_it_can() {
        let mut video = Video {
            rate: Rate::Fps144,
            compression: Some(PROCESSOR),
            ..Video::default()
        };
        let offered = [NVIDIA, PROCESSOR];
        assert_eq!(short(&encoding(&video, &offered)), "1080p, 60");
        let slow = buttons(&quality(&ruler, None, &encoding(&video, &offered)));
        assert!(!slow.contains(&Button::Rate(Rate::Fps120)));
        video.compression = Some(NVIDIA);
        assert_eq!(short(&encoding(&video, &offered)), "1080p, 144");
        let fast = buttons(&quality(&ruler, None, &encoding(&video, &offered)));
        assert!(fast.contains(&Button::Rate(Rate::Fps240)));
    }

    #[test]
    fn slider_belongs_only_to_the_own_bitrate() {
        let mut video = Video::default();
        let has_slider = |video: &Video| {
            let sheet = quality(&ruler, None, &encoding(video, &[NVIDIA]));
            buttons(&sheet).contains(&Button::Bitrate)
        };
        assert!(!has_slider(&video));
        video.quality = Quality::Own;
        assert!(has_slider(&video));
    }

    #[test]
    fn slider_reaches_every_bitrate() {
        for megabits in Video::LOWEST_BITRATE..=Video::HIGHEST_BITRATE {
            assert_eq!(bitrate_at(share_of_bitrate(megabits)), megabits);
        }
        assert_eq!(bitrate_at(-3.0), 1);
        assert_eq!(bitrate_at(3.0), 150);
    }

    #[test]
    fn exact_sizes_larger_than_the_screen_are_not_offered() {
        let small = Extent {
            width: 1366,
            height: 768,
        };
        let buttons = buttons(&sizes(&ruler, None, None, small));
        let [full, half, _, _, upright] = EXACT_SIZES.map(Button::Exact);
        assert!(buttons.contains(&half));
        assert!(!buttons.contains(&full));
        assert!(!buttons.contains(&upright));
    }

    #[test]
    fn same_region_is_offered_only_after_a_first_one() {
        let count = |last_region| {
            let targets = Targets {
                chosen: Aim::Region,
                window: "",
                screen: SCREEN,
                last_region,
            };
            super::targets(&ruler, None, &targets).buttons.len()
        };
        assert_eq!((count(None), count(Some(SCREEN))), (3, 4));
    }
}
