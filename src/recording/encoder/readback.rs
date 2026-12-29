use std::collections::VecDeque;
use std::slice;

use windows::Win32::Graphics::Direct3D11::{
    D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, ID3D11DeviceContext,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::Media::MediaFoundation::IMFSample;
use windows_core::Result;

use super::pool::{Canvas, picture_size};
use super::worker::Picture;
use crate::recording::gpu::Device;
use crate::recording::media::sample_filled_by;
use crate::recording::packet::VideoFormat;

const SLOTS: usize = 4;

pub(super) struct Readback {
    context: ID3D11DeviceContext,
    format: VideoFormat,
    free: Vec<ID3D11Texture2D>,
    busy: VecDeque<Picture<ID3D11Texture2D>>,
}

impl Readback {
    pub fn new(device: &Device, format: &VideoFormat) -> Result<Self> {
        let free = (0..SLOTS)
            .map(|_| device.create_readable_picture(format.width, format.height))
            .collect::<Result<_>>()?;
        Ok(Self {
            context: device.context.clone(),
            format: *format,
            free,
            busy: VecDeque::new(),
        })
    }

    pub fn is_busy(&self) -> bool {
        !self.busy.is_empty()
    }

    pub fn copy_from(&mut self, waiting: &mut VecDeque<Picture<Canvas>>) {
        while !waiting.is_empty()
            && let Some(copy) = self.free.pop()
            && let Some(picture) = waiting.pop_front()
        {
            unsafe {
                self.context.CopyResource(&copy, picture.content.texture());
                self.context.Flush();
            }
            self.busy.push_back(picture.with(copy));
        }
    }

    pub fn collect(&mut self) -> Result<Option<Picture<IMFSample>>> {
        let Some(oldest) = self.busy.front() else {
            return Ok(None);
        };
        let Some(sample) = self.read(&oldest.content)? else {
            return Ok(None);
        };
        Ok(self.busy.pop_front().map(|picture| {
            self.free.push(picture.content.clone());
            picture.with(sample)
        }))
    }

    fn read(&self, texture: &ID3D11Texture2D) -> Result<Option<IMFSample>> {
        let mut view = D3D11_MAPPED_SUBRESOURCE::default();
        let mapped = unsafe {
            self.context.Map(
                texture,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&raw mut view),
            )
        };
        if mapped
            .as_ref()
            .is_err_and(|error| error.code() == DXGI_ERROR_WAS_STILL_DRAWING)
        {
            return Ok(None);
        }
        mapped?;
        let sample = sample_filled_by(picture_size(&self.format), |bytes| {
            let rows = bytes.chunks_exact_mut(self.format.width as usize);
            for (index, row) in rows.enumerate() {
                let start = unsafe { view.pData.cast::<u8>().add(index * view.RowPitch as usize) };
                row.copy_from_slice(unsafe { slice::from_raw_parts(start, row.len()) });
            }
        });
        unsafe { self.context.Unmap(texture, 0) };
        sample.map(Some)
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, Instant};

    use super::super::pool::Pool;
    use super::*;
    use crate::recording::gpu::adapters;
    use crate::recording::media::{self, bytes_of};
    use crate::recording::timeline::MediaTime;
    use crate::settings::video::Codec;

    #[test]
    fn pictures_leave_the_adapter_unchanged_and_in_order() {
        if !media::is_available() {
            return;
        }
        let format = VideoFormat {
            codec: Codec::H264,
            width: 202,
            height: 162,
            fps: 60,
        };
        for adapter in adapters().unwrap() {
            let device = Device::new(&adapter).unwrap();
            let pool = Pool::new(&device, &format, None).unwrap();
            let mut readback = Readback::new(&device, &format).unwrap();
            let pictures: Vec<Vec<u8>> = (0..6_usize)
                .map(|start| {
                    (0..picture_size(&format))
                        .map(|index| ((index + start) % 251) as u8)
                        .collect()
                })
                .collect();
            let mut waiting: VecDeque<Picture<Canvas>> = pictures
                .iter()
                .zip(0..)
                .map(|(picture, index)| {
                    let content = pool.take().unwrap();
                    unsafe {
                        device.context.UpdateSubresource(
                            content.texture(),
                            0,
                            None,
                            picture.as_ptr().cast(),
                            format.width,
                            0,
                        );
                    }
                    Picture {
                        content,
                        time: MediaTime(index),
                        is_key: index == 2,
                    }
                })
                .collect();
            let end = Instant::now() + Duration::from_secs(5);
            let mut read = Vec::new();
            while read.len() < pictures.len() && Instant::now() < end {
                readback.copy_from(&mut waiting);
                match readback.collect().unwrap() {
                    Some(picture) => read.push(picture),
                    None => thread::sleep(Duration::from_millis(1)),
                }
            }
            assert!(!readback.is_busy());
            for (index, picture) in read.iter().enumerate() {
                assert_eq!(picture.time, MediaTime(index as i64));
                assert_eq!(picture.is_key, index == 2);
                assert!(bytes_of(&picture.content).unwrap() == pictures[index]);
            }
            assert_eq!(read.len(), pictures.len());
        }
    }
}
