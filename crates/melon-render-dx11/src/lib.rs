//! The Melon renderer on Direct3D 11, for GPUs with neither Vulkan nor
//! Direct3D 12: [`DxPlatform`] brings the device up through DXGI and
//! majestix-dx11 and hands it to [`melon_render::Renderer`]. The shaders are
//! shader model 5.0 from Melon's SPIR-V (`build.rs`); what Direct3D 12 does
//! as well is `melon-render-dxgi`'s.
//!
//! Direct3D 11 has no multi-draw: the terrain is drawn section by section,
//! neither expanded nor culled on the GPU.
//!
//! Empty on other systems than Windows.

#![cfg(windows)]

use std::sync::Arc;

use majestix_core::desc::{Constant, Format, Memory};
use majestix_dx11::numerobis::directx::modern::dxgi::SegmentGroup;
use majestix_dx11::numerobis::present::{Encoding, Output};
use majestix_dx11::{Device, Dxbc, Error, Timestamps};
use majestix_hlsl::flat::Flat;
use melon_assets::assets::shaders;
use melon_base::gfx::directx::dx11;
use melon_base::gfx::texture_update::{self, PendingInit};
use melon_render::platform::{Limits, PackStage, Started};
use melon_render::post::shader::{PackShader, PackSource};
use melon_render::{MAX_FRAMES_IN_FLIGHT, Platform};
use melon_render_dxgi::Direct3D;
use melon_render_dxgi::pack::{self, Code, SpirvSource};
use melon_render_dxgi::screen::{self, DxScreen};
use melon_render_dxgi::timer::DxTimer;
use miraculix::cast::Cast;

/// Direct3D 11, for [`melon_render::Renderer`].
pub enum DxPlatform {}

/// The way to the window on Direct3D 11.
pub type HdrOutput = screen::HdrOutput<DxPlatform>;

impl Direct3D for DxPlatform {
    melon_render_dxgi::delegate!(majestix_dx11, Direct3D11);

    fn log_messages(device: &Device) {
        dx11::log_messages(device);
    }

    /// [`ticks`](Self::ticks) are nanoseconds: the frequency is only told
    /// with the times.
    fn period(_: &Device) -> Option<f64> {
        Some(1.0)
    }

    fn ticks(times: &Timestamps) -> Option<Vec<u64>> {
        let times = times.fetched()?;
        let frequency = u128::from(times.frequency.max(1));
        let nanos = |&t: &u64| (u128::from(t) * 1_000_000_000 / frequency).wrapping_as::<u64>();
        Some(times.ticks.iter().map(nanos).collect())
    }
}

/// A pack's stage, translated once its pipeline's constants are known.
struct PackCode(SpirvSource);

impl majestix_dx11::Source for PackCode {
    fn build(&self, constants: &[(u32, Constant)]) -> majestix_hlsl::Result<Flat> {
        Flat::open(&self.0.build(constants, Code::Dxbc)?)
    }
}

/// `words`' stage; an error when it is none that packs have.
fn pack_stage(words: Vec<u32>) -> anyhow::Result<SpirvSource> {
    SpirvSource::new(words).ok_or_else(|| anyhow::anyhow!("no SPIR-V of a pack's stage"))
}

/// Whether one of `e`'s causes is a majestix-dx11 error that `is`.
fn caused_by(e: &anyhow::Error, is: impl Fn(&Error) -> bool) -> bool {
    e.chain()
        .any(|cause| cause.downcast_ref::<Error>().is_some_and(&is))
}

impl Platform for DxPlatform {
    type B = majestix_dx11::Direct3D11;
    type Output = HdrOutput;
    type Timer = DxTimer<Self>;
    type Kept = ();
    /// The HDR output pass codes it for the window.
    const HDR_SCENE: bool = true;

    unsafe fn bring_up(
        window: &winit::window::Window,
        validation: bool,
    ) -> anyhow::Result<Started<Self>> {
        let made = dx11::create(validation)?;
        let frames = MAX_FRAMES_IN_FLIGHT.wrapping_as::<u32>();
        // SAFETY: the caller's window, which outlives the renderer; no other
        // presenter is made for it.
        let (frames, presenter) =
            unsafe { dx11::present_to(&made, window, frames, &[Output::Sdr(Encoding::Unorm)]) }?;
        let device = made.device;
        Ok(Started {
            // Float depth, for the reversed depth's precision as on Vulkan.
            depth_format: Format::D32Sfloat,
            surface_format: presenter
                .format()
                .ok_or_else(|| anyhow::anyhow!("a swap chain format majestix-core doesn't name"))?,
            limits: Limits {
                max_texture_side: majestix_core::backend::Device::max_texture_side(&device),
                // `D3D11_COMMONSHADER_SAMPLER_SLOT_COUNT`.
                max_stage_samplers: 16,
                max_color_attachments: 8,
                independent_blend: true,
            },
            info: made.info,
            // Direct3D 11 maps no VRAM for good.
            mesh_memory: Memory::Device,
            timer: DxTimer::new(&device, MAX_FRAMES_IN_FLIGHT),
            device,
            frames,
            presenter,
            kept: (),
        })
    }

    fn output(
        started: &mut Started<Self>,
        _: &winit::window::Window,
        hdr_scene: bool,
    ) -> anyhow::Result<HdrOutput> {
        let screen = DxScreen::new(&started.device);
        HdrOutput::new(started, screen, screen::surface(hdr_scene))
    }

    fn upload_now((): &(), device: &Device, inits: &[PendingInit<Self::B>]) -> anyhow::Result<()> {
        texture_update::submit_now(device, inits)
    }

    fn shader(_: &Device, shader: melon_render::shaders::Shader) -> &'static Dxbc {
        melon_render::by_shader!(shader, Dxbc, melon_base::built_dxbc)
    }

    /// Translated once its pipeline's constants are known.
    fn pack_shader(words: &[u32]) -> anyhow::Result<Box<Dxbc>> {
        let source = pack_stage(words.to_vec())?;
        Ok(Box::new(Dxbc::from_source(Arc::new(PackCode(source)))))
    }

    const TRANSLATES_PACKS: bool = true;

    fn translate_ahead(_: &Device, stages: Vec<PackStage>) {
        pack::translate_ahead(stages, Code::Dxbc);
    }

    /// Translated at once: a shader that doesn't translate falls back as
    /// one that doesn't compile.
    fn pack_source(src: &PackSource<'_>) -> anyhow::Result<PackShader<Self::B>> {
        let words = shaders::compile(
            src.assets_root,
            src.name,
            src.stage,
            src.source,
            src.defines,
            src.interface,
        )?;
        let inputs = shaders::input_locations(&words);
        let source = pack_stage(words)?;
        source.build(&[], Code::Dxbc)?;
        let code = Box::new(Dxbc::from_source(Arc::new(PackCode(source))));
        Ok(PackShader { code, inputs })
    }

    fn vram(device: &Device) -> Option<(u64, u64)> {
        let memory = device.adapter().video_memory(SegmentGroup::Local)?;
        Some((memory.current_usage, memory.budget))
    }

    fn close((): &mut (), device: &Device) {
        dx11::log_messages(device);
    }

    fn device_lost(e: &anyhow::Error) -> bool {
        caused_by(e, |e| *e == Error::DeviceLost)
    }

    fn out_of_memory(e: &anyhow::Error) -> bool {
        caused_by(e, |e| *e == Error::OutOfMemory)
    }
}
