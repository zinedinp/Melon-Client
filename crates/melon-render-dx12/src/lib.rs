//! The Melon renderer on Direct3D 12: [`DxPlatform`] brings the device up
//! through DXGI and majestix-dx12 and hands it to
//! [`melon_render::Renderer`]. The shaders are DXIL from Melon's SPIR-V
//! (`build.rs`).
//!
//! Feature level `11_0` is enough; what a newer driver does faster is
//! majestix-dx12's to take; what Direct3D 11 does as well is
//! `melon-render-dxgi`'s. Of the renderer's paths all are drawn, down to
//! the terrain expanded and culled on the GPU, the HDR output and the
//! packs' shaders.
//!
//! Empty on other systems than Windows.

#![cfg(windows)]

mod cache;
mod dxil;

use std::sync::Arc;

use majestix_core::backend::Device as _;
use majestix_core::desc::{Constant, Format, Memory};
use majestix_dx12::numerobis::directx::modern::Capability;
use majestix_dx12::numerobis::directx::modern::dxgi::SegmentGroup;
use majestix_dx12::numerobis::present::{Encoding, Output};
use majestix_dx12::{Device, Dxil, Error};
use majestix_hlsl::Model;
use melon_assets::assets::shaders;
use melon_base::gfx::directx::dx12;
use melon_base::gfx::switches::{self, Off};
use melon_base::gfx::texture_update::{self, PendingInit};
use melon_render::platform::{Limits, PackStage, Started};
use melon_render::post::shader::{PackShader, PackSource};
use melon_render::{MAX_FRAMES_IN_FLIGHT, Platform};
use melon_render_dxgi::Direct3D;
use melon_render_dxgi::pack::{self, Code, SpirvSource};
use melon_render_dxgi::screen::{self, DxScreen};
use melon_render_dxgi::timer::DxTimer;
use miraculix::cast::Cast;

/// Direct3D 12, for [`melon_render::Renderer`].
pub enum DxPlatform {}

/// The way to the window on Direct3D 12.
pub type HdrOutput = screen::HdrOutput<DxPlatform>;

impl Direct3D for DxPlatform {
    melon_render_dxgi::delegate!(majestix_dx12, Direct3D12);

    fn log_messages(device: &Device) {
        dx12::log_messages(device);
    }

    fn period(device: &Device) -> Option<f64> {
        let frequency = device.timestamp_frequency().ok().filter(|&f| f > 0)?;
        Some(1e9 / frequency.nearest_as::<f64>())
    }

    fn ticks(times: &majestix_dx12::Timestamps) -> Option<Vec<u64>> {
        times.fetched()
    }
}

/// A pack's stage, translated once its pipeline's constants are known.
struct PackCode(SpirvSource);

impl majestix_dx12::Source for PackCode {
    fn build(
        &self,
        constants: &[(u32, Constant)],
        model: Model,
    ) -> Result<Vec<u8>, majestix_hlsl::Error> {
        self.0.build(constants, Code::Dxil(model))
    }
}

/// What the device can do, as far as the renderer asks.
fn limits(device: &Device) -> Limits {
    /// Samplers a stage reads with binding tier 1, and past it.
    const SAMPLERS: [u32; 2] = [16, 128];
    let tier2 = device.plan().has(Capability::BindingTier2);
    Limits {
        max_texture_side: device.max_texture_side(),
        max_stage_samplers: SAMPLERS[usize::from(tier2)],
        max_color_attachments: 8,
        independent_blend: true,
    }
}

/// Where meshes go: straight into VRAM where the CPU maps it (resizable
/// BAR, unified memory) unless switched off.
fn mesh_memory(device: &Device) -> Memory {
    let plan = device.plan();
    let mapped = plan.has(Capability::GpuUploadHeap) || plan.has(Capability::Uma);
    if mapped && !switches::get().is_off(Off::DirectUpload) {
        melon_base::info!("directx: meshes are written straight into GPU memory");
        Memory::DeviceMapped
    } else {
        Memory::Device
    }
}

/// Whether one of `e`'s causes is a majestix-dx12 error that `is`.
fn caused_by(e: &anyhow::Error, is: impl Fn(&Error) -> bool) -> bool {
    e.chain()
        .any(|cause| cause.downcast_ref::<Error>().is_some_and(&is))
}

impl Platform for DxPlatform {
    type B = majestix_dx12::Direct3D12;
    type Output = HdrOutput;
    type Timer = DxTimer<Self>;
    type Kept = ();
    /// The HDR output pass codes it for the window.
    const HDR_SCENE: bool = true;

    unsafe fn bring_up(
        window: &winit::window::Window,
        validation: bool,
    ) -> anyhow::Result<Started<Self>> {
        let made = dx12::create(validation)?;
        let frames = MAX_FRAMES_IN_FLIGHT.wrapping_as::<u32>();
        // SAFETY: the caller's window, which outlives the renderer; no other
        // presenter is made for it.
        let (frames, presenter) =
            unsafe { dx12::present_to(&made, window, frames, &[Output::Sdr(Encoding::Unorm)]) }?;
        let device = made.device;
        cache::open(&device);
        Ok(Started {
            // Float depth, for the reversed depth's precision as on Vulkan.
            depth_format: Format::D32Sfloat,
            surface_format: presenter
                .format()
                .ok_or_else(|| anyhow::anyhow!("a swap chain format majestix-core doesn't name"))?,
            limits: limits(&device),
            info: made.info,
            mesh_memory: mesh_memory(&device),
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

    fn shader(device: &Device, shader: melon_render::shaders::Shader) -> &'static Dxil {
        dxil::code(device, shader)
    }

    /// Translated once its pipeline's constants are known.
    fn pack_shader(words: &[u32]) -> anyhow::Result<Box<Dxil>> {
        let source = SpirvSource::new(words.to_vec())
            .ok_or_else(|| anyhow::anyhow!("no SPIR-V of a pack's stage"))?;
        Ok(Box::new(Dxil::from_source(Arc::new(PackCode(source)))))
    }

    const TRANSLATES_PACKS: bool = true;

    fn translate_ahead(device: &Device, stages: Vec<PackStage>) {
        pack::translate_ahead(stages, Code::Dxil(device.source_model()));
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
        let source = SpirvSource::new(words)
            .ok_or_else(|| anyhow::anyhow!("no SPIR-V of a pack's stage"))?;
        source.build(&[], Code::Dxil(Model::FLOOR))?;
        let code = Box::new(Dxil::from_source(Arc::new(PackCode(source))));
        Ok(PackShader { code, inputs })
    }

    fn vram(device: &Device) -> Option<(u64, u64)> {
        let memory = device.adapter().video_memory(SegmentGroup::Local)?;
        Some((memory.current_usage, memory.budget))
    }

    fn close((): &mut (), device: &Device) {
        cache::save(device);
        dx12::log_messages(device);
    }

    fn device_lost(e: &anyhow::Error) -> bool {
        caused_by(e, |e| *e == Error::DeviceLost)
    }

    fn out_of_memory(e: &anyhow::Error) -> bool {
        caused_by(e, |e| {
            matches!(
                e,
                Error::OutOfMemory | Error::OverBudget | Error::Descriptors(_)
            )
        })
    }
}
