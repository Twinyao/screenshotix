use std::mem;
use std::ops::Deref;
use std::sync::Arc;

use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonQualityVsSpeed, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncH264CABACEnable, CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
    CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode, ICodecAPI, IMFActivate,
    IMFDXGIDeviceManager, IMFMediaEventGenerator, IMFMediaType, IMFRealTimeClientEx, IMFSample,
    IMFShutdown, IMFTransform, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_TRANSFER_FUNCTION,
    MF_MT_VIDEO_CHROMA_SITING, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES,
    MF_MT_VIDEO_PROFILE, MF_MT_YUV_MATRIX, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
    MFCreateDXGIDeviceManager, MFMediaType_Video, MFNominalRange_16_235,
    MFSampleExtension_CleanPoint, MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_MESSAGE_TYPE,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFVideoChromaSubsampling_MPEG2, MFVideoFormat_AV1, MFVideoFormat_H264, MFVideoFormat_HEVC,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, MFVideoPrimaries_BT709, MFVideoTransFunc_709,
    MFVideoTransferMatrix_BT709, eAVEncAV1VProfile_Main_420_8, eAVEncCommonRateControlMode_CBR,
    eAVEncCommonRateControlMode_PeakConstrainedVBR, eAVEncH264VProfile_High,
    eAVEncH265VProfile_Main_420_8,
};
use windows::Win32::System::Variant::VARIANT;
use windows_core::{Error, GUID, HRESULT, Interface, Result};

use super::pool::picture_size;
use crate::recording::gpu::Device;
use crate::recording::media::{bytes_of, empty_sample, media_type, output_of, pair};
use crate::recording::packet::{Packet, Track, VideoFormat};
use crate::recording::plan::Plan;
use crate::recording::priority::WorkQueue;
use crate::recording::timeline::MediaTime;
use crate::settings::video::{Codec, Maker};

const LATE_WORKER: Maker = Maker::Nvidia;

pub(super) struct Transform {
    inner: Activated,
    control: ICodecAPI,
    input: u32,
    output: u32,
    own_output_size: Option<u32>,
    pub is_async: bool,
    _queue: Option<Arc<WorkQueue>>,
}

struct Activated {
    activate: IMFActivate,
    transform: IMFTransform,
    maker: Maker,
}

impl Activated {
    fn new(activate: IMFActivate, maker: Maker) -> Result<Self> {
        let transform = unsafe { activate.ActivateObject() }?;
        Ok(Self {
            activate,
            transform,
            maker,
        })
    }

    fn outlive_late_work(&self) {
        let _ = send(&self.transform, MFT_MESSAGE_SET_D3D_MANAGER, 0);
        mem::forget(self.transform.clone());
    }
}

impl Deref for Activated {
    type Target = IMFTransform;

    fn deref(&self) -> &IMFTransform {
        &self.transform
    }
}

impl Drop for Activated {
    fn drop(&mut self) {
        if self.maker == LATE_WORKER {
            self.outlive_late_work();
        }
        unsafe {
            if let Ok(object) = self.transform.cast::<IMFShutdown>() {
                let _ = object.Shutdown();
            }
            let _ = self.activate.ShutdownObject();
        }
    }
}

impl Transform {
    pub fn open(
        activate: IMFActivate,
        plan: &Plan,
        device: Option<&Device>,
        queue: Option<Arc<WorkQueue>>,
    ) -> Result<Self> {
        let inner = Activated::new(activate, plan.compression.maker)?;
        let is_async = unlock(&inner)?;
        if let Some(queue) = &queue
            && let Ok(client) = inner.cast::<IMFRealTimeClientEx>()
        {
            let _ = unsafe { client.SetWorkQueueEx(queue.number(), 0) };
        }
        if let Some(device) = device {
            let manager = manager_of(device)?;
            send(
                &inner,
                MFT_MESSAGE_SET_D3D_MANAGER,
                manager.as_raw() as usize,
            )?;
        }
        let control: ICodecAPI = inner.cast()?;
        for (key, value) in settings(plan) {
            let _ = unsafe { control.SetValue(&key, &value) };
        }
        let (input, output) = streams(&inner)?;
        unsafe {
            inner.SetOutputType(output, &packet_type(plan)?, 0)?;
            inner.SetInputType(input, &picture_type(&MFVideoFormat_NV12, &plan.format)?, 0)?;
        }
        let details = unsafe { inner.GetOutputStreamInfo(output) }?;
        let provided =
            MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0;
        let is_provided = details.dwFlags & provided as u32 != 0;
        let size = details.cbSize.max(picture_size(&plan.format) as u32);
        send(&inner, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        Ok(Self {
            inner,
            control,
            input,
            output,
            own_output_size: (!is_provided).then_some(size),
            is_async,
            _queue: queue,
        })
    }

    pub fn events(&self) -> Result<IMFMediaEventGenerator> {
        self.inner.cast()
    }

    pub fn start(&self) -> Result<()> {
        send(&self.inner, MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
    }

    pub fn stop(&self) {
        let _ = send(&self.inner, MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
    }

    pub fn drain(&self) -> Result<()> {
        send(&self.inner, MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
        send(&self.inner, MFT_MESSAGE_COMMAND_DRAIN, 0)
    }

    pub fn force_key(&self) {
        let _ = unsafe {
            self.control
                .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1_u32))
        };
    }

    pub fn give(&self, sample: &IMFSample) -> Result<bool> {
        let given = unsafe { self.inner.ProcessInput(self.input, sample, 0) };
        accepted_unless(MF_E_NOTACCEPTING, given)
    }

    pub fn read_packet(&self) -> Result<Option<Packet>> {
        let own = self.own_output_size.map(empty_sample).transpose()?;
        match output_of(&self.inner, self.output, own) {
            Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => unsafe {
                let kind = self.inner.GetOutputAvailableType(self.output, 0)?;
                self.inner.SetOutputType(self.output, &kind, 0)?;
                Ok(None)
            },
            result => result?.map(|sample| packet_of(&sample)).transpose(),
        }
    }

    pub fn read_waiting_packet(&self) -> Result<Option<Packet>> {
        loop {
            match self.read_packet() {
                Ok(None) => {}
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                result => return result,
            }
        }
    }
}

fn accepted_unless(refusal: HRESULT, result: Result<()>) -> Result<bool> {
    match result {
        Err(error) if error.code() == refusal => Ok(false),
        result => result.map(|()| true),
    }
}

fn packet_of(sample: &IMFSample) -> Result<Packet> {
    Ok(Packet {
        track: Track::Video,
        time: MediaTime(unsafe { sample.GetSampleTime() }?),
        is_key: unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint) } == Ok(1),
        bytes: bytes_of(sample)?,
    })
}

fn send(transform: &IMFTransform, message: MFT_MESSAGE_TYPE, detail: usize) -> Result<()> {
    unsafe { transform.ProcessMessage(message, detail) }
}

fn unlock(transform: &IMFTransform) -> Result<bool> {
    let Ok(attributes) = (unsafe { transform.GetAttributes() }) else {
        return Ok(false);
    };
    let is_async = unsafe { attributes.GetUINT32(&MF_TRANSFORM_ASYNC) } == Ok(1);
    if is_async {
        unsafe { attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1) }?;
    }
    Ok(is_async)
}

fn manager_of(device: &Device) -> Result<IMFDXGIDeviceManager> {
    let (mut token, mut manager) = (0, None);
    unsafe { MFCreateDXGIDeviceManager(&raw mut token, &raw mut manager) }?;
    let manager: IMFDXGIDeviceManager = manager.ok_or_else(Error::empty)?;
    unsafe { manager.ResetDevice(&device.graphics, token) }?;
    Ok(manager)
}

fn streams(transform: &IMFTransform) -> Result<(u32, u32)> {
    let (mut input, mut output) = ([0], [0]);
    let named = unsafe { transform.GetStreamIDs(&mut input, &mut output) };
    accepted_unless(E_NOTIMPL, named)?;
    Ok((input[0], output[0]))
}

fn settings(plan: &Plan) -> Vec<(GUID, VARIANT)> {
    let codec = plan.format.codec;
    let mode = rate_mode(plan.compression.maker, codec);
    let mut settings = vec![
        (CODECAPI_AVEncCommonRateControlMode, mode.into()),
        (CODECAPI_AVEncCommonMeanBitRate, plan.mean_bitrate.into()),
        (CODECAPI_AVEncCommonMaxBitRate, plan.peak_bitrate.into()),
        (CODECAPI_AVEncMPVGOPSize, plan.key_frame_distance.into()),
        (CODECAPI_AVEncMPVDefaultBPictureCount, 0_u32.into()),
        (
            CODECAPI_AVEncCommonQualityVsSpeed,
            plan.quality_vs_speed.into(),
        ),
        (CODECAPI_AVLowLatencyMode, false.into()),
    ];
    if codec == Codec::H264 {
        settings.push((CODECAPI_AVEncH264CABACEnable, true.into()));
    }
    settings
}

const fn rate_mode(maker: Maker, codec: Codec) -> u32 {
    let mode = match (maker, codec) {
        (Maker::Processor, Codec::H265) => eAVEncCommonRateControlMode_CBR,
        _ => eAVEncCommonRateControlMode_PeakConstrainedVBR,
    };
    mode.0 as u32
}

pub(super) const fn subtype(codec: Codec) -> GUID {
    match codec {
        Codec::H264 => MFVideoFormat_H264,
        Codec::H265 => MFVideoFormat_HEVC,
        Codec::Av1 => MFVideoFormat_AV1,
    }
}

const fn profile(codec: Codec) -> u32 {
    match codec {
        Codec::H264 => eAVEncH264VProfile_High.0 as u32,
        Codec::H265 => eAVEncH265VProfile_Main_420_8.0 as u32,
        Codec::Av1 => eAVEncAV1VProfile_Main_420_8.0 as u32,
    }
}

fn packet_type(plan: &Plan) -> Result<IMFMediaType> {
    let kind = picture_type(&subtype(plan.format.codec), &plan.format)?;
    unsafe {
        kind.SetUINT32(&MF_MT_AVG_BITRATE, plan.mean_bitrate)?;
        kind.SetUINT32(&MF_MT_VIDEO_PROFILE, profile(plan.format.codec))?;
    }
    Ok(kind)
}

fn picture_type(subtype: &GUID, format: &VideoFormat) -> Result<IMFMediaType> {
    let kind = media_type(&MFMediaType_Video, subtype)?;
    let pairs = [
        (MF_MT_FRAME_SIZE, pair(format.width, format.height)),
        (MF_MT_FRAME_RATE, pair(format.fps, 1)),
        (MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1)),
    ];
    let numbers = [
        (MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0),
        (MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0),
        (MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0),
        (MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0),
        (MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0),
        (MF_MT_VIDEO_CHROMA_SITING, MFVideoChromaSubsampling_MPEG2.0),
    ];
    for (key, value) in pairs {
        unsafe { kind.SetUINT64(&key, value) }?;
    }
    for (key, value) in numbers {
        unsafe { kind.SetUINT32(&key, value as u32) }?;
    }
    Ok(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microsoft_hevc_encoder_gets_the_only_mode_it_knows() {
        let constant = eAVEncCommonRateControlMode_CBR.0 as u32;
        assert_eq!(rate_mode(Maker::Processor, Codec::H265), constant);
        assert_ne!(rate_mode(Maker::Processor, Codec::H264), constant);
        assert_ne!(rate_mode(Maker::Amd, Codec::H265), constant);
    }
}
