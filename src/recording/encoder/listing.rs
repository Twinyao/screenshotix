use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::mpsc::channel;
use std::time::{Duration, SystemTime};
use std::{fs, io};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::ERROR_TIMEOUT;
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_NOT_FOUND;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, MFMediaType_Video, MFT_CATEGORY_VIDEO_DECODER, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_ENUM_HARDWARE_VENDOR_ID_Attribute,
    MFT_FRIENDLY_NAME_Attribute, MFT_REGISTER_TYPE_INFO, MFTEnum2, MFTEnumEx, MFVideoFormat_NV12,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows_core::{GUID, Result};

use super::transform::subtype;
use super::worker::Job;
use super::{Encoder, START_LIMIT};
use crate::recording::gpu::{Adapter, Device, adapters};
use crate::recording::media::{self, attributes, text};
use crate::recording::packet::VideoFormat;
use crate::recording::plan::Plan;
use crate::settings::video::{Codec, Compression, Maker};
use crate::{NAME, files};

const FILE_NAME: &str = "encoders.json";
const CODECS: [Codec; 3] = [Codec::H264, Codec::H265, Codec::Av1];
const TRIAL_WIDTH: u32 = 1920;
const TRIAL_HEIGHT: u32 = 1080;
const TRIAL_FPS: u32 = 60;
const TRIAL_BITRATE: u32 = 12_000_000;
const TRIAL_QUALITY: u32 = 50;
const HOPELESS_LIMIT: Duration = Duration::from_hours(7 * 24);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub compression: Compression,
    pub name: String,
    version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Outcome {
    Works,
    Unfinished,
    Hopeless,
}

#[derive(Serialize, Deserialize)]
struct Trial {
    offer: Offer,
    outcome: Outcome,
    noted: SystemTime,
}

impl Trial {
    fn is_recent(&self) -> bool {
        self.noted.elapsed().is_ok_and(|age| age < HOPELESS_LIMIT)
    }
}

struct Memory<'a> {
    file: &'a Path,
    trials: Vec<Trial>,
}

impl<'a> Memory<'a> {
    fn read(file: &'a Path) -> Self {
        let trials = fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { file, trials }
    }

    fn is_working(&mut self, offer: &Offer, trial: impl FnOnce() -> Result<()>) -> bool {
        let known = self.trials.iter().find(|trial| trial.offer == *offer);
        let suspicion = match known {
            None => Outcome::Unfinished,
            Some(trial) if trial.outcome == Outcome::Works => return true,
            Some(trial) if trial.outcome == Outcome::Hopeless && trial.is_recent() => return false,
            Some(_) => Outcome::Hopeless,
        };
        self.note(offer, Some(suspicion));
        let outcome = match trial() {
            Ok(()) => Some(Outcome::Works),
            Err(error) if error.code() == ERROR_TIMEOUT.to_hresult() => Some(suspicion),
            Err(_) => None,
        };
        self.note(offer, outcome);
        outcome == Some(Outcome::Works)
    }

    fn note(&mut self, offer: &Offer, outcome: Option<Outcome>) {
        self.trials
            .retain(|trial| trial.offer.compression != offer.compression);
        self.trials.extend(outcome.map(|outcome| Trial {
            offer: offer.clone(),
            outcome,
            noted: SystemTime::now(),
        }));
        let _ = self.save();
    }

    fn save(&self) -> io::Result<()> {
        if let Some(folder) = self.file.parent() {
            fs::create_dir_all(folder)?;
        }
        let bytes = serde_json::to_vec_pretty(&self.trials)?;
        files::replace(self.file, &bytes, |_| Ok(()))
    }
}

pub fn offers_file() -> io::Result<PathBuf> {
    let data = dirs::data_local_dir().ok_or(io::ErrorKind::NotFound)?;
    Ok(data.join(NAME).join(FILE_NAME))
}

pub fn offers(file: &Path) -> Result<Vec<Offer>> {
    media::start()?;
    let adapters = adapters()?;
    let mut memory = Memory::read(file);
    let mut offers = Vec::new();
    for (offer, adapter) in promises(&adapters) {
        if memory.is_working(&offer, || try_out(&offer, adapter, &adapters)) {
            offers.push(offer);
        }
    }
    Ok(offers)
}

fn promises(adapters: &[Adapter]) -> Vec<(Offer, Option<&Adapter>)> {
    let codecs = CODECS.map(|codec| has_decoder(codec).then_some(codec));
    let places = adapters
        .iter()
        .filter_map(|adapter| Some((adapter.maker?, Some(adapter))))
        .chain([(Maker::Processor, None)]);
    let mut promises: Vec<(Offer, Option<&Adapter>)> = Vec::new();
    for (maker, adapter) in places {
        for codec in codecs.into_iter().flatten() {
            let compression = Compression { codec, maker };
            let is_known = promises
                .iter()
                .any(|(offer, _)| offer.compression == compression);
            if is_known {
                continue;
            }
            if let Some(candidate) = candidate(adapter, codec) {
                let offer = Offer {
                    compression,
                    name: candidate.name,
                    version: version_of(adapter),
                };
                promises.push((offer, adapter));
            }
        }
    }
    promises
}

fn version_of(adapter: Option<&Adapter>) -> String {
    let own = env!("CARGO_PKG_VERSION");
    adapter.map_or_else(
        || own.to_owned(),
        |adapter| format!("{own}, {}", adapter.driver),
    )
}

fn try_out(offer: &Offer, adapter: Option<&Adapter>, adapters: &[Adapter]) -> Result<()> {
    let adapter = adapter.or(adapters.first()).ok_or(DXGI_ERROR_NOT_FOUND)?;
    let device = Device::new(adapter)?;
    let plan = Plan {
        compression: offer.compression,
        format: VideoFormat {
            codec: offer.compression.codec,
            width: TRIAL_WIDTH,
            height: TRIAL_HEIGHT,
            fps: TRIAL_FPS,
        },
        mean_bitrate: TRIAL_BITRATE,
        peak_bitrate: 2 * TRIAL_BITRATE,
        key_frame_distance: TRIAL_FPS,
        quality_vs_speed: TRIAL_QUALITY,
    };
    let is_through_memory = offer.compression.maker == Maker::Processor;
    let job = Job::new(plan, is_through_memory, &device, adapters);
    Encoder::open(job, channel().0, START_LIMIT)?.finish(START_LIMIT)
}

pub(super) struct Candidate {
    pub activate: IMFActivate,
    pub name: String,
}

impl Candidate {
    fn new(activate: IMFActivate) -> Self {
        Self {
            name: text(&activate, &MFT_FRIENDLY_NAME_Attribute).unwrap_or_default(),
            activate,
        }
    }
}

pub(super) fn candidate(adapter: Option<&Adapter>, codec: Codec) -> Option<Candidate> {
    let found = match adapter {
        Some(adapter) => hardware_encoder(adapter, codec),
        None => processor_encoder(codec),
    };
    found.ok().flatten().map(Candidate::new)
}

fn processor_encoder(codec: Codec) -> Result<Option<IMFActivate>> {
    let input = video(MFVideoFormat_NV12);
    let output = video(subtype(codec));
    let (mut start, mut count) = (null_mut(), 0);
    let found = unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            software(),
            Some(&raw const input),
            Some(&raw const output),
            &raw mut start,
            &raw mut count,
        )?;
        taken(start, count)
    };
    Ok(found.into_iter().next())
}

fn hardware_encoder(adapter: &Adapter, codec: Codec) -> Result<Option<IMFActivate>> {
    let input = video(MFVideoFormat_NV12);
    let output = video(subtype(codec));
    let (mut start, mut count) = (null_mut(), 0);
    let place = place_of(adapter);
    let vendor = format!("VEN_{:04X}", adapter.vendor);
    let wanted = attributes(1)?;
    let found = unsafe {
        wanted.SetBlob(&MFT_ENUM_ADAPTER_LUID, &place)?;
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&raw const input),
            Some(&raw const output),
            &wanted,
            &raw mut start,
            &raw mut count,
        )?;
        taken(start, count)
    };
    let own = found.into_iter().find(|activate| {
        text(activate, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute)
            .is_some_and(|text| text.to_uppercase().contains(&vendor))
    });
    if let Some(activate) = &own {
        unsafe { activate.SetBlob(&MFT_ENUM_ADAPTER_LUID, &place) }?;
    }
    Ok(own)
}

fn has_decoder(codec: Codec) -> bool {
    let input = video(subtype(codec));
    let (mut start, mut count) = (null_mut(), 0);
    let result = unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            software(),
            Some(&raw const input),
            None,
            &raw mut start,
            &raw mut count,
        )
    };
    result.is_ok() && !unsafe { taken(start, count) }.is_empty()
}

unsafe fn taken(start: *mut Option<IMFActivate>, count: u32) -> Vec<IMFActivate> {
    unsafe {
        let found = (0..count as usize).filter_map(|index| start.add(index).read());
        let found = found.collect();
        CoTaskMemFree(Some(start.cast()));
        found
    }
}

fn software() -> MFT_ENUM_FLAG {
    MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER
}

const fn video(subtype: GUID) -> MFT_REGISTER_TYPE_INFO {
    MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype,
    }
}

fn place_of(adapter: &Adapter) -> [u8; 8] {
    let place = u64::from(adapter.luid.HighPart as u32) << 32 | u64::from(adapter.luid.LowPart);
    place.to_le_bytes()
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::time::Instant;

    use windows::Win32::Foundation::E_FAIL;

    use super::super::tests::test_turn;
    use super::*;

    fn offer(codec: Codec, version: &str) -> Offer {
        Offer {
            compression: Compression {
                codec,
                maker: Maker::Nvidia,
            },
            name: "Encoder".to_owned(),
            version: version.to_owned(),
        }
    }

    fn is_working(file: &Path, offer: &Offer, result: Result<()>) -> bool {
        Memory::read(file).is_working(offer, || result)
    }

    fn is_untried(file: &Path, offer: &Offer) -> bool {
        let mut is_untried = false;
        Memory::read(file).is_working(offer, || {
            is_untried = true;
            Err(E_FAIL.into())
        });
        is_untried
    }

    #[test]
    fn encoder_that_hangs_twice_is_left_alone_but_not_with_a_new_driver() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(FILE_NAME);
        let hanging = offer(Codec::H265, "1");
        let working = offer(Codec::H264, "1");
        let hang = || Err(ERROR_TIMEOUT.to_hresult().into());
        assert!(is_working(&file, &working, Ok(())));
        assert!(!is_working(&file, &hanging, hang()));
        assert!(!is_working(&file, &hanging, hang()));
        assert!(!is_working(&file, &hanging, Ok(())));
        assert!(!is_untried(&file, &hanging));
        assert!(!is_untried(&file, &working));
        assert!(is_working(&file, &offer(Codec::H265, "2"), Ok(())));
        assert!(!is_untried(&file, &offer(Codec::H265, "2")));
    }

    #[test]
    fn hopeless_encoder_gets_one_chance_a_week() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(FILE_NAME);
        let hopeless = offer(Codec::H264, "1");
        let hang = || Err(ERROR_TIMEOUT.to_hresult().into());
        let wait_a_week = || {
            let mut memory = Memory::read(&file);
            memory.trials[0].noted -= HOPELESS_LIMIT;
            memory.save().unwrap();
        };
        for _ in 0..2 {
            assert!(!is_working(&file, &hopeless, hang()));
        }
        wait_a_week();
        assert!(!is_working(&file, &hopeless, hang()));
        assert!(!is_working(&file, &hopeless, Ok(())));
        wait_a_week();
        assert!(is_working(&file, &hopeless, Ok(())));
        assert!(!is_untried(&file, &hopeless));
    }

    #[test]
    fn encoder_that_was_only_slow_once_is_offered_the_next_time() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(FILE_NAME);
        let slow = offer(Codec::H264, "1");
        let hang = Err(ERROR_TIMEOUT.to_hresult().into());
        assert!(!is_working(&file, &slow, hang));
        assert!(is_working(&file, &slow, Ok(())));
        assert!(!is_untried(&file, &slow));
    }

    #[test]
    fn encoder_that_refuses_is_asked_again() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(FILE_NAME);
        let busy = offer(Codec::H264, "1");
        for _ in 0..3 {
            assert!(!is_working(&file, &busy, Err(E_FAIL.into())));
        }
        assert!(is_working(&file, &busy, Ok(())));
    }

    #[test]
    fn encoder_that_ends_the_program_gets_only_one_more_chance() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(FILE_NAME);
        let deadly = offer(Codec::Av1, "1");
        let end_in_trial = || {
            let mut memory = Memory::read(&file);
            let trial = || -> Result<()> { panic!("trial") };
            catch_unwind(AssertUnwindSafe(|| memory.is_working(&deadly, trial))).is_err()
        };
        assert!(end_in_trial());
        assert!(end_in_trial());
        assert!(!end_in_trial());

        fs::remove_file(&file).unwrap();
        assert!(end_in_trial());
        assert!(is_working(&file, &deadly, Ok(())));
        assert!(!is_untried(&file, &deadly));
    }

    #[test]
    fn offers_are_proven_once_and_then_remembered() {
        let _turn = test_turn();
        if !media::is_available() {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("memory").join(FILE_NAME);
        let proven = offers(&file).unwrap();
        let makers = proven.iter().map(|offer| offer.compression.maker);
        assert!(makers.into_iter().any(|maker| maker == Maker::Processor));
        for (index, offer) in proven.iter().enumerate() {
            let same = |other: &Offer| other.compression == offer.compression;
            assert_eq!(proven.iter().position(same), Some(index));
        }
        let start = Instant::now();
        assert_eq!(offers(&file).unwrap(), proven);
        assert!(start.elapsed() < Duration::from_secs(1));
        fs::write(&file, "damaged").unwrap();
        assert!(Memory::read(&file).trials.is_empty());
    }
}
