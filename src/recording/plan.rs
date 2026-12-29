use crate::recording::packet::VideoFormat;
use crate::settings::video::{Codec, Compression, Maker, Quality, Region, Size, Video};

const SMALLEST_SIDE: u32 = Region::SMALLEST_SIDE;
const LARGEST_COMMON_SIDE: u32 = 4096;
const LARGEST_SIDE: u32 = 8192;
const FASTEST_PROCESSOR: u32 = 60;
const MEGABIT: u32 = 1_000_000;
const PEAK_FACTOR: u32 = 2;
const COMMON_PIXELS: f64 = 1920.0 * 1080.0;
const COMMON_FRAMES: f64 = 30.0;
const GROWTH_ABOVE_COMMON: f64 = 1.15;
const GROWTH_BELOW_COMMON: f64 = 0.6;
const GROWTH_WITH_FRAMES: f64 = 0.585;
const H265_SHARE: f64 = 0.65;
const AV1_SHARE: f64 = 0.55;
const CAREFUL_FRAMES: u32 = 60;
const BRISK_FRAMES: u32 = 144;
const CAREFUL: u32 = 50;
const BRISK: u32 = 33;
const FASTEST: u32 = 0;
const BRISK_H264_PIXELS: u64 = 2560 * 1440 * 120;
const LIKELY: Compression = Compression {
    codec: Codec::H264,
    maker: Maker::Nvidia,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub compression: Compression,
    pub format: VideoFormat,
    pub mean_bitrate: u32,
    pub peak_bitrate: u32,
    pub key_frame_distance: u32,
    pub quality_vs_speed: u32,
}

impl Plan {
    pub fn new(source: Extent, video: &Video, compression: Compression) -> Self {
        let output = output_size(source, video.size, largest_side(compression));
        let format = VideoFormat {
            codec: compression.codec,
            width: output.width,
            height: output.height,
            fps: video.rate.frames().min(fastest_rate(compression.maker)),
        };
        let mean_bitrate = mean_bitrate(&format, video.quality, video.bitrate);
        Self {
            compression,
            format,
            mean_bitrate,
            peak_bitrate: mean_bitrate * PEAK_FACTOR,
            key_frame_distance: format.fps,
            quality_vs_speed: quality_vs_speed(&format),
        }
    }

    pub fn attempts(
        source: Extent,
        video: &Video,
        offered: &[Compression],
        home: Option<Maker>,
    ) -> Vec<Self> {
        let mut offered = offered.to_vec();
        offered.sort_by_key(|offer| Some(offer.maker) != home);
        let chosen = video
            .compression
            .filter(|chosen| offered.contains(chosen))
            .or_else(|| best(source, video.size, &offered));
        let common = offered
            .into_iter()
            .filter(|offer| offer.codec == Codec::H264);
        let (processor, hardware): (Vec<_>, Vec<_>) =
            common.partition(|offer| offer.maker == Maker::Processor);
        let mut attempts: Vec<Self> = Vec::new();
        for compression in chosen.into_iter().chain(hardware).chain(processor) {
            if attempts
                .iter()
                .all(|known| known.compression != compression)
            {
                attempts.push(Self::new(source, video, compression));
            }
        }
        attempts
    }
}

#[derive(Clone, Copy)]
pub struct Encoding<'a> {
    pub video: &'a Video,
    pub offered: &'a [Compression],
    pub screen: Extent,
    pub source: Option<Extent>,
    pub home: Option<Maker>,
}

impl Encoding<'_> {
    pub fn compression(&self) -> Option<Compression> {
        let source = self.source.unwrap_or(self.screen);
        let attempts = Plan::attempts(source, self.video, self.offered, self.home);
        attempts.first().map(|plan| plan.compression)
    }

    pub fn compressions(&self) -> Vec<Compression> {
        let mut offered = self.offered.to_vec();
        offered.sort_by_key(|offer| (offer.codec as u8, offer.maker as u8));
        offered
    }

    pub fn fastest(&self) -> u32 {
        self.compression()
            .map_or(u32::MAX, |compression| fastest_rate(compression.maker))
    }

    pub fn rate(&self) -> u32 {
        self.video.rate.frames().min(self.fastest())
    }

    pub fn megabits(&self) -> u32 {
        let mean = f64::from(self.plan(self.screen).mean_bitrate);
        (mean / f64::from(MEGABIT)).round() as u32
    }

    pub fn bytes_per_second(&self) -> u64 {
        let plan = self.plan(self.source.unwrap_or(self.screen));
        u64::from(plan.mean_bitrate) / 8
    }

    pub fn output(&self) -> Option<Extent> {
        let format = self.plan(self.source?).format;
        Some(Extent {
            width: format.width,
            height: format.height,
        })
    }

    pub fn is_possible(&self, size: Size) -> bool {
        size.lines().is_none_or(|lines| lines <= self.screen.height)
    }

    fn plan(&self, source: Extent) -> Plan {
        Plan::new(source, self.video, self.compression().unwrap_or(LIKELY))
    }
}

const fn fastest_rate(maker: Maker) -> u32 {
    match maker {
        Maker::Processor => FASTEST_PROCESSOR,
        Maker::Nvidia | Maker::Amd | Maker::Intel => u32::MAX,
    }
}

pub fn mean_bitrate(format: &VideoFormat, quality: Quality, own_megabits: u32) -> u32 {
    let base = match quality {
        Quality::Low => 2.5,
        Quality::Medium => 4.0,
        Quality::High => 8.0,
        Quality::VeryHigh => 16.0,
        Quality::Highest => 40.0,
        Quality::Own => return megabits(own_megabits.into()),
    };
    let share = match format.codec {
        Codec::H264 => 1.0,
        Codec::H265 => H265_SHARE,
        Codec::Av1 => AV1_SHARE,
    };
    let pixels = f64::from(format.width) * f64::from(format.height) / COMMON_PIXELS;
    let growth = if pixels > 1.0 {
        GROWTH_ABOVE_COMMON
    } else {
        GROWTH_BELOW_COMMON
    };
    let frames = f64::from(format.fps) / COMMON_FRAMES;
    megabits(base * pixels.powf(growth) * frames.powf(GROWTH_WITH_FRAMES) * share)
}

fn megabits(number: f64) -> u32 {
    let allowed = number.clamp(Video::LOWEST_BITRATE.into(), Video::HIGHEST_BITRATE.into());
    (allowed * f64::from(MEGABIT)).round() as u32
}

fn best(source: Extent, size: Size, offered: &[Compression]) -> Option<Compression> {
    offered.iter().copied().min_by_key(|offer| {
        let output = output_size(source, size, largest_side(*offer));
        let is_reduced = output != output_size(source, size, LARGEST_SIDE);
        let codec = match offer.codec {
            Codec::H264 => 0,
            Codec::H265 => 1,
            Codec::Av1 => 2,
        };
        (offer.maker == Maker::Processor, is_reduced, codec)
    })
}

const fn largest_side(compression: Compression) -> u32 {
    match (compression.codec, compression.maker) {
        (Codec::H264, _) | (Codec::H265, Maker::Processor) => LARGEST_COMMON_SIDE,
        (Codec::H265 | Codec::Av1, _) => LARGEST_SIDE,
    }
}

fn output_size(source: Extent, size: Size, largest: u32) -> Extent {
    let (width, height) = (even_part(source.width), even_part(source.height));
    let (shortest, longest) = (width.min(height), width.max(height));
    let share_of = |wanted: u32, length: u32| (f64::from(wanted) / f64::from(length)).min(1.0);
    let wanted = size.lines().map_or(1.0, |lines| share_of(lines, height));
    let share = wanted
        .max(share_of(SMALLEST_SIDE, shortest))
        .min(share_of(largest, longest));
    let scaled = |length: u32| {
        let half = (f64::from(length) * share / 2.0).round() as u32;
        (half * 2).max(SMALLEST_SIDE)
    };
    Extent {
        width: scaled(width),
        height: scaled(height),
    }
}

const fn even_part(length: u32) -> u32 {
    length - length % 2
}

fn quality_vs_speed(format: &VideoFormat) -> u32 {
    let pixels = u64::from(format.width) * u64::from(format.height) * u64::from(format.fps);
    if format.fps <= CAREFUL_FRAMES {
        return CAREFUL;
    }
    if format.fps > BRISK_FRAMES || (format.codec == Codec::H264 && pixels > BRISK_H264_PIXELS) {
        return FASTEST;
    }
    BRISK
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::video::Rate;

    const NVIDIA_H264: Compression = offer(Codec::H264, Maker::Nvidia);
    const NVIDIA_H265: Compression = offer(Codec::H265, Maker::Nvidia);
    const NVIDIA_AV1: Compression = offer(Codec::Av1, Maker::Nvidia);
    const AMD_H264: Compression = offer(Codec::H264, Maker::Amd);
    const PROCESSOR_H264: Compression = offer(Codec::H264, Maker::Processor);
    const PROCESSOR_H265: Compression = offer(Codec::H265, Maker::Processor);

    const fn offer(codec: Codec, maker: Maker) -> Compression {
        Compression { codec, maker }
    }

    const fn extent(width: u32, height: u32) -> Extent {
        Extent { width, height }
    }

    fn video(size: Size, rate: Rate, quality: Quality) -> Video {
        Video {
            size,
            rate,
            quality,
            ..Video::default()
        }
    }

    fn output(source: Extent, size: Size, compression: Compression) -> (u32, u32) {
        let wanted = video(size, Rate::Fps30, Quality::Medium);
        let format = Plan::new(source, &wanted, compression).format;
        (format.width, format.height)
    }

    #[test]
    fn output_follows_the_wanted_lines_and_is_never_enlarged() {
        for (source, size, expected) in [
            (extent(2560, 1440), Size::Original, (2560, 1440)),
            (extent(2560, 1440), Size::Lines2160, (2560, 1440)),
            (extent(2560, 1440), Size::Lines1080, (1920, 1080)),
            (extent(2560, 1440), Size::Lines900, (1600, 900)),
            (extent(2560, 1440), Size::Lines540, (960, 540)),
            (extent(2560, 1440), Size::Lines480, (854, 480)),
            (extent(3440, 1440), Size::Lines1080, (2580, 1080)),
            (extent(1080, 1920), Size::Lines1080, (608, 1080)),
            (extent(1281, 721), Size::Original, (1280, 720)),
            (extent(1281, 721), Size::Lines720, (1280, 720)),
        ] {
            assert_eq!(output(source, size, NVIDIA_H264), expected);
        }
    }

    #[test]
    fn small_or_narrow_areas_keep_every_side_encodable() {
        for (source, size, expected) in [
            (extent(0, 0), Size::Original, (160, 160)),
            (extent(41, 33), Size::Lines360, (160, 160)),
            (extent(400, 1440), Size::Lines360, (160, 576)),
            (extent(2560, 90), Size::Lines360, (2560, 160)),
            (extent(9000, 200), Size::Original, (4096, 160)),
        ] {
            assert_eq!(output(source, size, NVIDIA_H264), expected);
        }
    }

    #[test]
    fn every_output_is_even_and_inside_the_limits() {
        for width in (1..10_000).step_by(97) {
            for height in (1..10_000).step_by(101) {
                for size in Size::ALL {
                    for (compression, largest) in [(NVIDIA_H264, 4096), (NVIDIA_AV1, 8192)] {
                        let (wide, high) = output(extent(width, height), size, compression);
                        assert!(wide % 2 == 0 && high % 2 == 0);
                        assert!((SMALLEST_SIDE..=largest).contains(&wide));
                        assert!((SMALLEST_SIDE..=largest).contains(&high));
                        assert!(wide <= width.max(SMALLEST_SIDE));
                        assert!(high <= height.max(SMALLEST_SIDE));
                    }
                }
            }
        }
    }

    #[test]
    fn too_wide_area_goes_to_a_codec_that_holds_it() {
        let wide = extent(5120, 1440);
        let mut wanted = video(Size::Original, Rate::Fps60, Quality::Medium);
        let offered = [
            NVIDIA_H264,
            NVIDIA_AV1,
            NVIDIA_H265,
            AMD_H264,
            PROCESSOR_H264,
        ];
        let sizes = |attempts: &[Plan]| -> Vec<(Compression, u32, u32)> {
            attempts
                .iter()
                .map(|plan| (plan.compression, plan.format.width, plan.format.height))
                .collect()
        };
        let reduced = [
            (NVIDIA_H264, 4096, 1152),
            (AMD_H264, 4096, 1152),
            (PROCESSOR_H264, 4096, 1152),
        ];
        let attempts = sizes(&Plan::attempts(wide, &wanted, &offered, None));
        assert_eq!(attempts[0], (NVIDIA_H265, 5120, 1440));
        assert_eq!(attempts[1..], reduced);

        wanted.compression = Some(NVIDIA_H264);
        assert_eq!(
            sizes(&Plan::attempts(wide, &wanted, &offered, None)),
            reduced
        );

        wanted.compression = None;
        wanted.size = Size::Lines1080;
        let attempts = Plan::attempts(wide, &wanted, &offered, None);
        assert_eq!(attempts[0].compression, NVIDIA_H264);
        assert_eq!(attempts[0].format.width, 3840);
    }

    #[test]
    fn attempts_begin_with_the_choice_and_end_on_the_processor() {
        let source = extent(1920, 1080);
        let order = |chosen: Option<Compression>, offered: &[Compression]| -> Vec<Compression> {
            let wanted = Video {
                compression: chosen,
                ..Video::default()
            };
            let attempts = Plan::attempts(source, &wanted, offered, None);
            attempts.iter().map(|plan| plan.compression).collect()
        };
        let offered = [PROCESSOR_H264, NVIDIA_AV1, NVIDIA_H264, AMD_H264];
        let common = [NVIDIA_H264, AMD_H264, PROCESSOR_H264];
        assert_eq!(order(None, &offered), common);
        assert_eq!(order(Some(NVIDIA_H265), &offered), common);
        assert_eq!(
            order(Some(NVIDIA_AV1), &offered),
            [NVIDIA_AV1, NVIDIA_H264, AMD_H264, PROCESSOR_H264]
        );
        assert_eq!(
            order(Some(PROCESSOR_H264), &offered),
            [PROCESSOR_H264, NVIDIA_H264, AMD_H264]
        );
        assert_eq!(
            order(None, &[PROCESSOR_H265, PROCESSOR_H264]),
            [PROCESSOR_H264]
        );
        assert_eq!(order(None, &[]), []);
    }

    #[test]
    fn encoders_of_the_card_with_the_screen_come_first() {
        let source = extent(1920, 1080);
        let offered = [NVIDIA_H264, NVIDIA_H265, AMD_H264, PROCESSOR_H264];
        let order = |chosen: Option<Compression>, home| {
            let wanted = Video {
                compression: chosen,
                ..Video::default()
            };
            let attempts = Plan::attempts(source, &wanted, &offered, home);
            attempts
                .iter()
                .map(|plan| plan.compression)
                .collect::<Vec<_>>()
        };
        let at_nvidia = [NVIDIA_H264, AMD_H264, PROCESSOR_H264];
        let at_amd = [AMD_H264, NVIDIA_H264, PROCESSOR_H264];
        assert_eq!(order(None, None), at_nvidia);
        assert_eq!(order(None, Some(Maker::Amd)), at_amd);
        assert_eq!(order(Some(NVIDIA_H264), Some(Maker::Amd)), at_nvidia);
    }

    fn encoding<'a>(video: &'a Video, offered: &'a [Compression]) -> Encoding<'a> {
        Encoding {
            video,
            offered,
            screen: extent(2560, 1440),
            source: None,
            home: None,
        }
    }

    #[test]
    fn best_offer_is_taken_until_the_user_chooses() {
        let mut video = Video::default();
        let offered = [PROCESSOR_H264, AMD_H264];
        let taken = |video: &Video, offered: &[Compression]| encoding(video, offered).compression();
        assert_eq!(taken(&video, &offered), Some(AMD_H264));
        assert_eq!(taken(&video, &[]), None);
        video.compression = Some(PROCESSOR_H264);
        assert_eq!(taken(&video, &offered), Some(PROCESSOR_H264));
        assert_eq!(taken(&video, &[AMD_H264]), Some(AMD_H264));
    }

    #[test]
    fn offers_are_shown_by_codec_and_then_by_maker() {
        let expected = [
            NVIDIA_H264,
            AMD_H264,
            PROCESSOR_H264,
            NVIDIA_H265,
            PROCESSOR_H265,
            NVIDIA_AV1,
        ];
        let by_maker = [0, 3, 5, 1, 2, 4].map(|index| expected[index]);
        let video = Video::default();
        assert_eq!(encoding(&video, &by_maker).compressions(), expected);
    }

    #[test]
    fn rate_is_no_higher_than_the_taken_encoder_gives() {
        let video = Video {
            rate: Rate::Fps144,
            compression: Some(PROCESSOR_H264),
            ..Video::default()
        };
        let slow = [PROCESSOR_H264, AMD_H264];
        let slow = encoding(&video, &slow);
        assert_eq!((slow.rate(), slow.fastest()), (60, 60));
        let fast = encoding(&video, &[AMD_H264]);
        assert_eq!((fast.rate(), fast.fastest()), (144, u32::MAX));
        assert_eq!(encoding(&video, &[]).rate(), 144);
    }

    #[test]
    fn own_bitrate_starts_where_the_chosen_quality_was() {
        let megabits = |video: &Video, offered: &[Compression]| encoding(video, offered).megabits();
        let mut video = Video::default();
        assert_eq!(megabits(&video, &[AMD_H264]), 4);
        assert_eq!(megabits(&video, &[]), 4);
        video.quality = Quality::High;
        assert_eq!(megabits(&video, &[AMD_H264]), 8);
        video.size = Size::Lines360;
        video.rate = Rate::Fps10;
        video.quality = Quality::Low;
        assert_eq!(megabits(&video, &[AMD_H264]), 1);
    }

    #[test]
    fn output_is_known_only_with_a_source() {
        let video = Video::default();
        let mut wanted = encoding(&video, &[]);
        assert_eq!(wanted.output(), None);
        wanted.source = Some(extent(1280, 720));
        assert_eq!(wanted.output(), Some(extent(1280, 720)));
        wanted.source = Some(extent(2560, 1440));
        assert_eq!(wanted.output(), Some(extent(1920, 1080)));
    }

    #[test]
    fn bitrates_are_those_of_the_agreed_table() {
        for (lines, rate, quality, expected) in [
            (Size::Lines2160, Rate::Fps60, Quality::High, 59.1),
            (Size::Lines1440, Rate::Fps144, Quality::High, 38.8),
            (Size::Lines1080, Rate::Fps30, Quality::High, 8.0),
            (Size::Lines1080, Rate::Fps240, Quality::High, 27.0),
            (Size::Lines720, Rate::Fps60, Quality::High, 7.4),
            (Size::Lines360, Rate::Fps10, Quality::High, 1.1),
            (Size::Lines1080, Rate::Fps30, Quality::Low, 2.5),
            (Size::Lines1080, Rate::Fps30, Quality::Medium, 4.0),
            (Size::Lines1080, Rate::Fps30, Quality::VeryHigh, 16.0),
            (Size::Lines1080, Rate::Fps30, Quality::Highest, 40.0),
            (Size::Lines2160, Rate::Fps60, Quality::Highest, 150.0),
            (Size::Lines360, Rate::Fps10, Quality::Low, 1.0),
        ] {
            let wanted = video(lines, rate, quality);
            let plan = Plan::new(extent(3840, 2160), &wanted, NVIDIA_H264);
            let megabits = f64::from(plan.mean_bitrate) / f64::from(MEGABIT);
            assert!((megabits - expected).abs() < 0.06, "{megabits} {expected}");
            assert_eq!(plan.peak_bitrate, 2 * plan.mean_bitrate);
        }
        let wanted = video(Size::Lines1080, Rate::Fps30, Quality::High);
        let mean = |codec| Plan::new(extent(1920, 1080), &wanted, codec).mean_bitrate;
        assert_eq!(mean(NVIDIA_H265), 5_200_000);
        assert_eq!(mean(NVIDIA_AV1), 4_400_000);
    }

    #[test]
    fn bitrate_stays_in_its_limits_after_the_share_of_the_codec() {
        for compression in [NVIDIA_H264, NVIDIA_H265, NVIDIA_AV1] {
            for (size, rate, quality, expected) in [
                (Size::Lines360, Rate::Fps10, Quality::Low, 1),
                (Size::Lines2160, Rate::Fps60, Quality::Highest, 150),
            ] {
                let wanted = video(size, rate, quality);
                let plan = Plan::new(extent(3840, 2160), &wanted, compression);
                assert_eq!(plan.mean_bitrate, expected * MEGABIT);
            }
        }
    }

    #[test]
    fn own_bitrate_is_taken_as_it_is() {
        for (own, expected) in [(0, 1), (1, 1), (47, 47), (150, 150), (900, 150)] {
            let wanted = Video {
                bitrate: own,
                ..video(Size::Lines360, Rate::Fps240, Quality::Own)
            };
            let plan = Plan::new(extent(1920, 1080), &wanted, NVIDIA_AV1);
            assert_eq!(plan.mean_bitrate, expected * MEGABIT);
        }
    }

    #[test]
    fn speed_follows_the_load_and_a_key_frame_comes_every_second() {
        for (compression, size, rate, expected) in [
            (NVIDIA_H264, Size::Lines2160, Rate::Fps60, 50),
            (NVIDIA_H264, Size::Lines1440, Rate::Fps120, 33),
            (NVIDIA_H264, Size::Lines1440, Rate::Fps144, 0),
            (NVIDIA_H264, Size::Lines1080, Rate::Fps144, 33),
            (NVIDIA_H264, Size::Lines2160, Rate::Fps120, 0),
            (NVIDIA_H265, Size::Lines2160, Rate::Fps144, 33),
            (NVIDIA_AV1, Size::Lines360, Rate::Fps240, 0),
        ] {
            let wanted = video(size, rate, Quality::Medium);
            let plan = Plan::new(extent(3840, 2160), &wanted, compression);
            assert_eq!(plan.quality_vs_speed, expected);
            assert_eq!(plan.key_frame_distance, rate.frames());
        }
    }

    #[test]
    fn processor_gets_at_most_sixty_frames() {
        let wanted = video(Size::Lines1080, Rate::Fps144, Quality::Medium);
        let plan = |compression| Plan::new(extent(1920, 1080), &wanted, compression);
        assert_eq!(plan(PROCESSOR_H264).format.fps, 60);
        assert_eq!(plan(PROCESSOR_H264).key_frame_distance, 60);
        assert_eq!(plan(NVIDIA_H264).format.fps, 144);
    }
}
