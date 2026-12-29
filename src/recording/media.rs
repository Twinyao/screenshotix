use std::mem::ManuallyDrop;
use std::ptr::null_mut;
use std::slice;
use std::sync::OnceLock;

use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaBuffer, IMFMediaType, IMFSample, IMFTransform, MF_MT_MAJOR_TYPE,
    MF_MT_SUBTYPE, MF_VERSION, MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFSTARTUP_LITE, MFStartup, MFT_OUTPUT_DATA_BUFFER,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows_core::{Error, GUID, HRESULT, Interface, PWSTR, Result, init_mta};

static START: OnceLock<HRESULT> = OnceLock::new();

pub fn start() -> Result<()> {
    START
        .get_or_init(|| {
            let started =
                init_mta().and_then(|()| unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) });
            started.map_or_else(|error| error.code(), |()| S_OK)
        })
        .ok()
}

pub fn is_available() -> bool {
    start().is_ok()
}

pub fn describe(error: &Error) -> String {
    let code = error.code().0;
    format!("{} (0x{code:08X})", error.message())
}

pub(crate) struct Movable<T: Interface>(T);

unsafe impl<T: Interface> Send for Movable<T> {}

impl<T: Interface> Movable<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self(value)
    }

    pub(crate) const fn get(&self) -> &T {
        &self.0
    }

    pub(crate) fn into_inner(self) -> T {
        self.0
    }
}

pub(crate) const fn pair(high: u32, low: u32) -> u64 {
    (high as u64) << 32 | low as u64
}

pub(crate) fn attributes(capacity: u32) -> Result<IMFAttributes> {
    let mut attributes = None;
    unsafe { MFCreateAttributes(&raw mut attributes, capacity) }?;
    attributes.ok_or_else(Error::empty)
}

pub(crate) fn media_type(major: &GUID, subtype: &GUID) -> Result<IMFMediaType> {
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
        kind.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        Ok(kind)
    }
}

pub(crate) fn text(attributes: &IMFAttributes, key: &GUID) -> Option<String> {
    let (mut start, mut length) = (PWSTR::null(), 0);
    unsafe {
        attributes
            .GetAllocatedString(key, &raw mut start, &raw mut length)
            .ok()?;
        let text = start.to_string().ok();
        CoTaskMemFree(Some(start.0.cast()));
        text
    }
}

pub(crate) fn blob(attributes: &IMFAttributes, key: &GUID) -> Result<Vec<u8>> {
    unsafe {
        let mut bytes = vec![0; attributes.GetBlobSize(key)? as usize];
        attributes.GetBlob(key, &mut bytes, None)?;
        Ok(bytes)
    }
}

struct Lock<'a> {
    buffer: &'a IMFMediaBuffer,
    start: *mut u8,
    length: usize,
}

impl<'a> Lock<'a> {
    fn new(buffer: &'a IMFMediaBuffer) -> Result<Self> {
        let (mut start, mut length) = (null_mut(), 0);
        unsafe { buffer.Lock(&raw mut start, None, Some(&raw mut length)) }?;
        Ok(Self {
            buffer,
            start,
            length: length as usize,
        })
    }
}

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        let _ = unsafe { self.buffer.Unlock() };
    }
}

pub(crate) fn empty_sample(size: u32) -> Result<IMFSample> {
    unsafe {
        let sample = MFCreateSample()?;
        sample.AddBuffer(&MFCreateMemoryBuffer(size)?)?;
        Ok(sample)
    }
}

pub(crate) fn sample_filled_by(size: usize, fill: impl FnOnce(&mut [u8])) -> Result<IMFSample> {
    let sample = empty_sample(size as u32)?;
    unsafe {
        let buffer = sample.GetBufferByIndex(0)?;
        buffer.SetCurrentLength(size as u32)?;
        let lock = Lock::new(&buffer)?;
        fill(slice::from_raw_parts_mut(lock.start, size));
    }
    Ok(sample)
}

pub(crate) fn bytes_of(sample: &IMFSample) -> Result<Vec<u8>> {
    let buffer = unsafe { sample.ConvertToContiguousBuffer() }?;
    let lock = Lock::new(&buffer)?;
    if lock.length == 0 {
        return Ok(Vec::new());
    }
    Ok(unsafe { slice::from_raw_parts(lock.start, lock.length) }.to_vec())
}

pub(crate) fn output_of(
    transform: &IMFTransform,
    stream: u32,
    sample: Option<IMFSample>,
) -> Result<Option<IMFSample>> {
    let mut places = [MFT_OUTPUT_DATA_BUFFER {
        dwStreamID: stream,
        pSample: ManuallyDrop::new(sample),
        ..Default::default()
    }];
    let mut status = 0;
    let result = unsafe { transform.ProcessOutput(0, &mut places, &raw mut status) };
    let [place] = places;
    drop(ManuallyDrop::into_inner(place.pEvents));
    let sample = ManuallyDrop::into_inner(place.pSample);
    result.map(|()| sample)
}

#[cfg(test)]
mod tests {
    use windows::Win32::Media::MediaFoundation::{
        MF_E_UNSUPPORTED_D3D_TYPE, MF_MT_USER_DATA, MFT_FRIENDLY_NAME_Attribute,
    };
    use windows_core::HSTRING;

    use super::*;

    #[test]
    fn sample_gives_back_only_the_bytes_that_were_written() {
        if !is_available() {
            return;
        }
        let sample = sample_filled_by(5, |bytes| bytes.copy_from_slice(b"frame")).unwrap();
        assert_eq!(bytes_of(&sample).unwrap(), b"frame");
        assert!(bytes_of(&empty_sample(5).unwrap()).unwrap().is_empty());
    }

    #[test]
    fn attributes_are_read_whole_and_missing_ones_are_told() {
        if !is_available() {
            return;
        }
        let list = attributes(2).unwrap();
        unsafe {
            list.SetString(&MFT_FRIENDLY_NAME_Attribute, &HSTRING::from("Кодер"))
                .unwrap();
            list.SetBlob(&MF_MT_USER_DATA, &[1, 2, 3]).unwrap();
        }
        assert_eq!(
            text(&list, &MFT_FRIENDLY_NAME_Attribute).as_deref(),
            Some("Кодер")
        );
        assert_eq!(blob(&list, &MF_MT_USER_DATA).unwrap(), [1, 2, 3]);
        assert_eq!(text(&list, &MF_MT_USER_DATA), None);
        assert!(blob(&list, &MF_MT_SUBTYPE).is_err());
    }

    #[test]
    fn error_is_described_with_its_code() {
        let error = Error::from_hresult(MF_E_UNSUPPORTED_D3D_TYPE);
        assert!(describe(&error).ends_with("(0xC00D6D76)"));
    }
}
