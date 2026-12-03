//! A one-off copy of a finished frame to the CPU: the world's `icon.png`

use majestix_core::backend::{
    Backend, Barrier, Device as _, Mapped as _, Recording as RecordingOf, Slot,
};
use majestix_core::desc::{Access, BufferUsage, Extent, Format, Region};
use majestix_vk::{Frame, Recording, Texture, Vulkan};

use crate::Renderer;
use crate::SwapchainFlag;

#[derive(Default)]
pub(crate) struct Capture {
    requested: bool,
    /// The copy in flight and its frame slot: read once the slot comes
    /// round again, its frame then done, so nothing waits for the GPU.
    pub(crate) pending: Option<(usize, Readback<Vulkan>)>,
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

/// The host buffer one frame was copied to, its slot's only: read in that
/// slot's next frame, retired as it drops.
pub(crate) struct Readback<B: Backend = Vulkan> {
    buffer: B::Mapped<u8>,
    /// The swapchain's size and byte order when it was copied: a resize may come before the read.
    extent: Extent,
    bgra: bool,
    /// The HDR screenshot's copy and its image.
    #[cfg(feature = "hdr")]
    hdr: Option<(B::Mapped<u8>, crate::hdr::output::HdrShot)>,
}

impl<P: crate::OnVulkan> Renderer<P> {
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

    /// Whether this frame is to be copied: one copy at a time, so a request
    /// waits for the one still on its way back.
    pub(crate) fn capturing(&mut self) -> bool {
        if self.capture.pending.is_some() || !std::mem::take(&mut self.capture.requested) {
            return false;
        }
        self.swapchain.flags.on(SwapchainFlag::CanCopy)
            && matches!(
                self.capture_format(),
                Some(
                    Format::Bgra8Unorm
                        | Format::Bgra8Srgb
                        | Format::Rgba8Unorm
                        | Format::Rgba8Srgb
                )
            )
    }

    /// The image a screenshot copies, `main` the frame's own: a full HDR
    /// frame's SDR image, else `main`.
    fn capture_source(&self, main: Texture) -> Option<Texture> {
        match self
            .hdr
            .output
            .targets
            .as_ref()
            .and_then(|t| t.sdr.as_ref())
        {
            Some(&(image, view, _)) => Texture::borrowed(image, view),
            None => Some(main),
        }
    }

    /// The format of what [`Self::capture_source`] gives.
    fn capture_format(&self) -> Option<Format> {
        match self
            .hdr
            .output
            .targets
            .as_ref()
            .and_then(|t| t.sdr.as_ref())
        {
            Some(_) => majestix_vk::format::to_desc(crate::hdr::output::SDR_FORMAT),
            None => Some(self.swapchain.format),
        }
    }

    /// Records the copy of the frame's image, `main` the frame's own (a
    /// colour target on entry and exit).
    pub(crate) fn record_capture(
        &self,
        rec: &mut Recording<'_>,
        slot: Slot,
        main: Texture,
    ) -> Option<Readback> {
        let format = self.capture_format()?;
        let buffer = self.record_copy(rec, slot, self.capture_source(main)?, 4)?;
        let bgra = matches!(format, Format::Bgra8Unorm | Format::Bgra8Srgb);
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
    pub(crate) fn record_hdr_capture(
        &self,
        rec: &mut Recording<'_>,
        slot: Slot,
        mut readback: Readback,
        hdr_shot: crate::hdr::output::HdrShot,
    ) -> Readback {
        let image = Texture::borrowed(hdr_shot.image, hdr_shot.view);
        match image.and_then(|image| self.record_copy(rec, slot, image, 8)) {
            Some(buffer) => readback.hdr = Some((buffer, hdr_shot)),
            None => self.hdr.output.retire_shot(hdr_shot),
        }
        readback
    }

    /// Records the copy of `image` (the frame's size, `texel` bytes a
    /// pixel, a colour target on entry and exit) into a host buffer
    /// of `slot`'s.
    fn record_copy(
        &self,
        rec: &mut Recording<'_>,
        slot: Slot,
        image: Texture,
        texel: u64,
    ) -> Option<majestix_vk::Mapped<u8>> {
        let extent = self.swapchain.extent;
        let size = u64::from(extent.width) * u64::from(extent.height) * texel;
        let buffer = self
            .layer
            .device
            .create_readback_for::<u8>(slot, usize::try_from(size).ok()?, BufferUsage::COPY_DST)
            .ok()?;
        RecordingOf::barrier(rec, &[Barrier::texture(
            image,
            Access::COLOR_WRITE,
            Access::COPY_READ,
        )]);
        rec.copy_texture_to_buffer(
            image,
            Region::whole(extent),
            buffer.buffer(),
            majestix_core::backend::Mapped::offset(&buffer, slot),
        );
        RecordingOf::barrier(rec, &[Barrier::texture(
            image,
            Access::COPY_READ,
            Access::COLOR_WRITE,
        )]);
        Some(buffer)
    }

    /// Reads the copy in `frame`, the next of the slot that made it: its
    /// last frame, the copy's, is done.
    pub(crate) fn finish_capture(&mut self, frame: &Frame<'_>, readback: Readback) {
        let Readback {
            mut buffer,
            extent,
            bgra,
            #[cfg(feature = "hdr")]
            hdr,
        } = readback;
        #[cfg(feature = "hdr")]
        {
            self.capture.hdr = hdr.map(|(mut buffer, shot)| {
                let scrgb = buffer.read(frame).to_vec();
                let capture = HdrCapture {
                    width: extent.width,
                    height: extent.height,
                    scrgb,
                    paper_white: shot.paper_white,
                    mastering: shot.mastering,
                };
                self.hdr.output.retire_shot(shot);
                capture
            });
        }
        self.capture.image = Some(FrameCapture {
            width: extent.width,
            height: extent.height,
            bytes: buffer.read(frame).to_vec(),
            bgra,
        });
    }

    /// Lets the copy go unread: its buffers retire as they drop, the HDR
    /// shot's image here. Without HDR, dropping it is all.
    #[cfg(feature = "hdr")]
    pub(crate) fn drop_capture(&self, readback: Option<Readback>) {
        if let Some(Readback {
            hdr: Some((_, shot)),
            ..
        }) = readback
        {
            self.hdr.output.retire_shot(shot);
        }
    }
}
