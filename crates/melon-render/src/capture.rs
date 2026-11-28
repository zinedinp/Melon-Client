//! A one-off copy of a finished frame to the CPU: the world's `icon.png`

use super::Renderer;
use super::vk_util::Place;
use ash::vk;
use melon_base::gfx::mapped::MappedBuffer;

#[derive(Default)]
pub(super) struct Capture {
    requested: bool,
    /// The copy in flight and its frame slot: read once the slot comes
    /// round again, its frame then done, so nothing waits for the GPU.
    pub(super) pending: Option<(usize, Readback)>,
    image: Option<FrameCapture>,
    /// The same frame as an HDR output showed it.
    #[cfg(feature = "hdr")]
    hdr: Option<HdrCapture>,
}

/// A copied frame as the GPU left it; [`into_rgba`](Self::into_rgba) off
/// the render thread.
#[derive(Debug, Clone)]
pub struct FrameCapture {
    pub width: u32,
    pub height: u32,
    bytes: Vec<u8>,
    bgra: bool,
}

impl From<image::RgbaImage> for FrameCapture {
    fn from(image: image::RgbaImage) -> Self {
        Self {
            width: image.width(),
            height: image.height(),
            bytes: image.into_raw(),
            bgra: false,
        }
    }
}

impl FrameCapture {
    /// The frame, opaque, in RGBA order.
    #[must_use]
    pub fn into_rgba(mut self) -> Option<image::RgbaImage> {
        for pixel in self.bytes.as_chunks_mut::<4>().0 {
            if self.bgra {
                pixel.swap(0, 2);
            }
            pixel[3] = 255;
        }
        image::RgbaImage::from_raw(self.width, self.height, self.bytes)
    }
}

/// A frame as an HDR output showed it (tone mapping, UI and all), for the
/// HDR screenshots.
#[cfg(feature = "hdr")]
#[derive(Debug, Clone)]
pub struct HdrCapture {
    pub width: u32,
    pub height: u32,
    /// scRGB: linear BT.709 half floats, RGBA row by row, little endian, 1.0
    /// at 80 cd/m², below 0 outside BT.709.
    pub scrgb: Vec<u8>,
    /// SDR white, cd/m².
    pub paper_white: f64,
    /// The display the frame was made for.
    pub mastering: keinbonus::hdr::formats::MasteringDisplay,
}

/// The host buffer one frame was copied to.
pub(super) struct Readback {
    buffer: MappedBuffer,
    /// The swapchain's size and byte order when it was copied: a resize may come before the read.
    extent: vk::Extent2D,
    bgra: bool,
    /// The HDR screenshot's copy and its image.
    #[cfg(feature = "hdr")]
    hdr: Option<(MappedBuffer, super::output::HdrShot)>,
}

const COLOR: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

impl Renderer {
    /// Copies the next frame out.
    pub fn request_capture(&mut self) {
        self.capture.requested = true;
    }

    /// The frame [`Self::request_capture`] asked for, once it was read back
    /// (a few frames after it was drawn).
    pub fn take_capture(&mut self) -> Option<FrameCapture> {
        self.capture.image.take()
    }

    /// A capture is asked for or on its way back.
    #[must_use]
    pub fn capture_pending(&self) -> bool {
        self.capture.requested || self.capture.pending.is_some()
    }

    /// The same frame as an HDR output showed it; `None` for an SDR output.
    #[cfg(feature = "hdr")]
    pub fn take_capture_hdr(&mut self) -> Option<HdrCapture> {
        self.capture.hdr.take()
    }

    /// Whether this frame is to be copied.
    pub(super) fn capturing(&mut self) -> bool {
        if !std::mem::take(&mut self.capture.requested) {
            return false;
        }
        self.swapchain.can_copy
            && matches!(
                self.capture_source(0).1,
                vk::Format::B8G8R8A8_UNORM
                    | vk::Format::B8G8R8A8_SRGB
                    | vk::Format::R8G8B8A8_UNORM
                    | vk::Format::R8G8B8A8_SRGB
            )
    }

    /// The image a screenshot copies and its format: a full HDR frame's SDR
    /// image, else the frame's own.
    fn capture_source(&self, image_index: usize) -> (vk::Image, vk::Format) {
        match self.output.targets.as_ref().and_then(|t| t.sdr.as_ref()) {
            Some((image, _, _)) => (image.raw(), super::output::SDR_FORMAT),
            None => (self.main_raw(image_index), self.swapchain.format),
        }
    }

    /// Records the copy of the frame's image (in its resting layout on entry and exit).
    pub(super) unsafe fn record_capture(
        &self,
        cmd: vk::CommandBuffer,
        image_index: usize,
    ) -> Option<Readback> {
        let (image, format) = self.capture_source(image_index);
        // SAFETY: the caller's promise.
        let buffer = unsafe { self.record_copy(cmd, image, 4) }?;
        let bgra = matches!(
            format,
            vk::Format::B8G8R8A8_UNORM | vk::Format::B8G8R8A8_SRGB
        );
        Some(Readback {
            buffer,
            extent: self.swapchain.extent,
            bgra,
            #[cfg(feature = "hdr")]
            hdr: None,
        })
    }

    /// Adds the HDR screenshot's copy to `readback`; the shot's image goes
    /// with the readback.
    #[cfg(feature = "hdr")]
    pub(super) unsafe fn record_hdr_capture(
        &self,
        cmd: vk::CommandBuffer,
        mut readback: Readback,
        shot: super::output::HdrShot,
    ) -> Readback {
        // SAFETY: the caller's promise; the shot rests as an attachment, the frame's resting layout.
        match unsafe { self.record_copy(cmd, shot.image.raw(), 8) } {
            Some(buffer) => readback.hdr = Some((buffer, shot)),
            None => self.output.retire_shot(shot),
        }
        readback
    }

    /// Records the copy of `image` (the frame's size, `texel` bytes a
    /// pixel, in the resting layout on entry and exit) into a host buffer.
    unsafe fn record_copy(
        &self,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        texel: u64,
    ) -> Option<MappedBuffer> {
        let device = &self.device;
        let extent = self.swapchain.extent;
        let size = u64::from(extent.width) * u64::from(extent.height) * texel;
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let buffer = unsafe {
            MappedBuffer::new(
                device,
                &self.mem_props,
                size,
                vk::BufferUsageFlags::TRANSFER_DST,
                Place::READBACK,
            )
        }
        .ok()?;
        let rest = self.swapchain.rest;
        let barrier = |old, new, src, dst| {
            vk::ImageMemoryBarrier::default()
                .image(image)
                .old_layout(old)
                .new_layout(new)
                .src_access_mask(src)
                .dst_access_mask(dst)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .subresource_range(COLOR)
        };
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe {
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier(
                    rest,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                )],
            )
        };
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe {
            device.cmd_copy_image_to_buffer(
                cmd,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                buffer.buffer,
                &[vk::BufferImageCopy {
                    buffer_offset: 0,
                    buffer_row_length: 0,
                    buffer_image_height: 0,
                    image_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    },
                    image_offset: vk::Offset3D::default(),
                    image_extent: vk::Extent3D {
                        width: extent.width,
                        height: extent.height,
                        depth: 1,
                    },
                }],
            )
        };
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe {
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier(
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    rest,
                    vk::AccessFlags::TRANSFER_READ,
                    vk::AccessFlags::empty(),
                )],
            )
        };
        Some(buffer)
    }

    /// Reads the copy once the GPU finished it.
    pub(super) unsafe fn finish_capture(&mut self, readback: Readback) {
        let Readback {
            buffer,
            extent,
            bgra,
            #[cfg(feature = "hdr")]
            hdr,
        } = readback;
        #[cfg(feature = "hdr")]
        {
            self.capture.hdr = hdr.map(|(buffer, shot)| {
                // SAFETY: the copy's frame fence was waited on, so the GPU is done writing.
                let scrgb = unsafe { buffer.read(0, buffer.size()) };
                // SAFETY: made by this device, and no frame in flight uses it any more.
                unsafe { buffer.destroy(&self.device) };
                let capture = HdrCapture {
                    width: extent.width,
                    height: extent.height,
                    scrgb,
                    paper_white: shot.paper_white,
                    mastering: shot.mastering,
                };
                self.output.retire_shot(shot);
                capture
            });
        }
        // SAFETY: the copy's frame fence was waited on, so the GPU is done writing.
        let bytes = unsafe { buffer.read(0, buffer.size()) };
        self.capture.image = Some(FrameCapture {
            width: extent.width,
            height: extent.height,
            bytes,
            bgra,
        });
        // SAFETY: made by this device, and no frame in flight uses it any more.
        unsafe { buffer.destroy(&self.device) };
    }

    /// Frees the copy's buffer, read or not: no frame in flight may still write it.
    pub(super) unsafe fn drop_capture(&self, readback: Option<Readback>) {
        if let Some(readback) = readback {
            // SAFETY: made by this device, and no frame in flight uses it any more.
            unsafe { readback.buffer.destroy(&self.device) };
            #[cfg(feature = "hdr")]
            if let Some((buffer, shot)) = readback.hdr {
                // SAFETY: made by this device, and no frame in flight uses it any more.
                unsafe { buffer.destroy(&self.device) };
                self.output.retire_shot(shot);
            }
        }
    }
}
