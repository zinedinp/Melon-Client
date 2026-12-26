//! What the renderer's two Direct3D platforms (`melon-render-dx12`,
//! `melon-render-dx11`) share, over [`Direct3D`]:
//!
//! - [`screen`]: the swap chain's outputs and HDR metadata through DXGI.
//! - [`timer`]: GPU time and shading per pass.
//! - [`pack`]: the packs' SPIR-V as DXIL or DXBC, kept on disk.
//!
//! Empty on other systems than Windows.

#![cfg(windows)]

mod delegate;
pub mod pack;
pub mod screen;
pub mod timer;

pub use majestix_core;

use keinbonus::hdr::formats::Hdr10;
use majestix_core::backend::Backend;
use majestix_core::desc::Format;
use melon_render::hdr::output::Output;
use melon_render::output::PresentMode;

/// What HDR10+'s metadata takes at most (`DXGI_HDR_METADATA_HDR10PLUS`).
pub const HDR10_PLUS_BYTES: usize = 72;

type Device<D> = <<D as Direct3D>::B as Backend>::Device;
type Presenter<D> = <<D as Direct3D>::B as Backend>::Presenter;

/// What the timer records, in and outside a pass alike.
pub enum Mark<'a, D: Direct3D> {
    /// The time once the work so far is done, into a slot.
    Time(&'a D::Timestamps, u32),
    /// Starts and ends counting the shading into a slot.
    Count(&'a D::Statistics, u32),
    EndCount(&'a D::Statistics, u32),
    /// Names the work from here on for GPU profilers (PIX).
    Label(&'static str),
    EndLabel,
}

/// One of the versions, where the traits of majestix-core don't reach.
/// [`delegate!`] fills in what both backends spell alike.
pub trait Direct3D: Sized + 'static {
    type B: Backend;
    type Timestamps;
    type Statistics;

    /// Logs what the debug layer said since the last call.
    fn log_messages(device: &Device<Self>);

    /// Nanoseconds per tick of [`ticks`](Self::ticks); `None` where the
    /// device tells no times.
    fn period(device: &Device<Self>) -> Option<f64>;
    /// The times last fetched, once they are there.
    fn ticks(times: &Self::Timestamps) -> Option<Vec<u64>>;
    /// Vertex shader runs, triangles drawn and fragment shader runs of each
    /// slot last fetched, once they are there.
    fn counts(counts: &Self::Statistics) -> Option<Vec<[u64; 3]>>;

    /// `None` when out of memory, as [`statistics`](Self::statistics).
    fn timestamps(device: &Device<Self>, count: u32) -> Option<Self::Timestamps>;
    fn statistics(device: &Device<Self>, count: u32) -> Option<Self::Statistics>;
    fn mark(rec: &mut <Self::B as Backend>::Recording<'_>, mark: Mark<'_, Self>);
    fn mark_in(pass: &mut <Self::B as Backend>::InPass<'_, '_>, mark: Mark<'_, Self>);
    /// Has the first `count` slots written this frame read back.
    fn fetch_times(
        rec: &mut <Self::B as Backend>::Recording<'_>,
        times: &Self::Timestamps,
        count: u32,
    );
    fn fetch_counts(
        rec: &mut <Self::B as Backend>::Recording<'_>,
        counts: &Self::Statistics,
        count: u32,
    );

    fn output(presenter: &Presenter<Self>) -> Option<Output>;
    fn format(presenter: &Presenter<Self>) -> Option<Format>;
    fn present_mode(presenter: &Presenter<Self>) -> Option<PresentMode>;
    fn set_present_mode(presenter: &mut Presenter<Self>, mode: Option<PresentMode>);
    /// Whether Windows shows the window's monitor in HDR now.
    fn display_hdr(presenter: &Presenter<Self>) -> Option<bool>;

    /// # Errors
    ///
    /// Without an output DXGI has a colour space for.
    fn set_outputs(presenter: &mut Presenter<Self>, outputs: &[Output]) -> Result<(), String>;

    /// # Errors
    ///
    /// When Windows refuses it.
    fn set_hdr10(presenter: &mut Presenter<Self>, hdr: Option<&Hdr10>) -> Result<(), String>;

    /// # Errors
    ///
    /// Before the first image, or when Windows refuses it.
    fn set_hdr10_plus(
        presenter: &mut Presenter<Self>,
        data: &[u8; HDR10_PLUS_BYTES],
    ) -> Result<(), String>;
}
