//! A renderer for 2D interfaces alone (the launcher's): one pass that
//! draws a [`DrawList`], on whichever graphics
//! API the build has and the caller picks.
//!
//! - `ui`: the renderer, generic over majestix's backend traits, made of
//!   [`gfx::ui`](super::ui)'s parts.
//!
//! [`Renderer2d`] picks a backend once, when it is made; each call after
//! goes to it through one `match`, a handful per frame.

mod ui;

pub(crate) use ui::{FRAMES_IN_FLIGHT, Ui2d};

use image::RgbaImage;

use super::quad::DrawList;
use super::{DeviceInfo, TextureId};

/// A graphics API a build can draw with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    Vulkan,
    /// Direct3D 12 from feature level `11_0` up; Windows only.
    DirectX12,
    /// Direct3D 11, likewise.
    DirectX11,
    /// OpenGL 3.3+ or OpenGL ES 3.0+.
    OpenGl,
}

impl Api {
    /// The APIs this build has, in the order [`Renderer2d::new`] tries them.
    pub const BUILT: &'static [Self] = &[
        #[cfg(feature = "vulkan")]
        Self::Vulkan,
        #[cfg(all(windows, feature = "directx12"))]
        Self::DirectX12,
        #[cfg(all(windows, feature = "directx11"))]
        Self::DirectX11,
        #[cfg(feature = "opengl")]
        Self::OpenGl,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Vulkan => "Vulkan",
            Self::DirectX12 => "DirectX 12",
            Self::DirectX11 => "DirectX 11",
            Self::OpenGl => "OpenGL",
        }
    }
}

/// The 2D renderer on one backend.
pub struct Renderer2d {
    inner: Inner,
}

enum Inner {
    #[cfg(feature = "vulkan")]
    Vulkan(Box<super::vulkan::Vulkan2d>),
    #[cfg(all(windows, feature = "directx12"))]
    DirectX12(Box<super::directx::DirectX2d<majestix_dx12::Direct3D12>>),
    #[cfg(all(windows, feature = "directx11"))]
    DirectX11(Box<super::directx::DirectX2d<majestix_dx11::Direct3D11>>),
    #[cfg(feature = "opengl")]
    OpenGl(Box<super::opengl::OpenGl2d>),
}

/// `$body` with `$r` the backend's renderer.
macro_rules! each {
    ($self:expr, $r:ident => $body:expr) => {
        match $self {
            #[cfg(feature = "vulkan")]
            Inner::Vulkan($r) => $body,
            #[cfg(all(windows, feature = "directx12"))]
            Inner::DirectX12($r) => $body,
            #[cfg(all(windows, feature = "directx11"))]
            Inner::DirectX11($r) => $body,
            #[cfg(feature = "opengl")]
            Inner::OpenGl($r) => $body,
        }
    };
}

impl Renderer2d {
    /// The 2D renderer for `window` on the first API of [`Api::BUILT`] that
    /// comes up, with the validation layer (Vulkan, Direct3D) or debug
    /// output (GL) if asked for.
    ///
    /// # Errors
    ///
    /// When no API this build has can draw into the window.
    pub fn new(window: &winit::window::Window, enable_validation: bool) -> anyhow::Result<Self> {
        let mut errors = Vec::new();
        for &api in Api::BUILT {
            match Self::with_api(window, api, enable_validation) {
                Ok(renderer) => return Ok(renderer),
                Err(e) => errors.push(format!("{}: {e:#}", api.name())),
            }
        }
        anyhow::bail!("no graphics API came up ({})", errors.join("; "))
    }

    /// The 2D renderer for `window` on `api`.
    ///
    /// # Errors
    ///
    /// When `api` isn't in this build, or can't draw into the window.
    pub fn with_api(
        window: &winit::window::Window,
        api: Api,
        enable_validation: bool,
    ) -> anyhow::Result<Self> {
        let inner = match api {
            #[cfg(feature = "vulkan")]
            Api::Vulkan => Inner::Vulkan(Box::new(super::vulkan::Vulkan2d::new(
                window,
                enable_validation,
            )?)),
            #[cfg(all(windows, feature = "directx12"))]
            Api::DirectX12 => {
                Inner::DirectX12(Box::new(super::directx::DirectX2d::<
                    majestix_dx12::Direct3D12,
                >::new(window, enable_validation)?))
            }
            #[cfg(all(windows, feature = "directx11"))]
            Api::DirectX11 => {
                Inner::DirectX11(Box::new(super::directx::DirectX2d::<
                    majestix_dx11::Direct3D11,
                >::new(window, enable_validation)?))
            }
            #[cfg(feature = "opengl")]
            Api::OpenGl => Inner::OpenGl(Box::new(super::opengl::OpenGl2d::new(
                window,
                enable_validation,
            )?)),
            #[cfg(not(feature = "vulkan"))]
            Api::Vulkan => anyhow::bail!("Vulkan isn't in this build"),
            #[cfg(not(all(windows, feature = "directx12")))]
            Api::DirectX12 => anyhow::bail!("DirectX 12 isn't in this build"),
            #[cfg(not(all(windows, feature = "directx11")))]
            Api::DirectX11 => anyhow::bail!("DirectX 11 isn't in this build"),
            #[cfg(not(feature = "opengl"))]
            Api::OpenGl => anyhow::bail!("OpenGL isn't in this build"),
        };
        Ok(Self { inner })
    }

    /// The API it draws with.
    #[must_use]
    pub fn api(&self) -> Api {
        match &self.inner {
            #[cfg(feature = "vulkan")]
            Inner::Vulkan(_) => Api::Vulkan,
            #[cfg(all(windows, feature = "directx12"))]
            Inner::DirectX12(_) => Api::DirectX12,
            #[cfg(all(windows, feature = "directx11"))]
            Inner::DirectX11(_) => Api::DirectX11,
            #[cfg(feature = "opengl")]
            Inner::OpenGl(_) => Api::OpenGl,
        }
    }

    /// The GPU it draws with.
    #[must_use]
    pub fn device_info(&self) -> &DeviceInfo {
        each!(&self.inner, r => r.info())
    }

    /// The API's version as its loader or driver tells it: the Vulkan
    /// loader's ("1.4.304"), Direct3D's feature level (`12_2`), or the GL
    /// context's ("4.6", "ES 3.2").
    #[must_use]
    pub fn loader_version(&self) -> String {
        each!(&self.inner, r => r.version())
    }

    /// A 1x1 white texture, for untextured quads.
    #[must_use]
    pub fn white_texture(&self) -> TextureId {
        each!(&self.inner, r => r.ui().white_texture())
    }

    /// A texture sampled without smoothing; it can be drawn from the next frame on.
    ///
    /// # Errors
    ///
    /// When the texture can't be made.
    pub fn load_texture(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        each!(&mut self.inner, r => r.ui_mut().load_texture(rgba))
    }

    /// Frees a texture of [`Self::load_texture`] once the frames that drew
    /// it are done; its id draws white until a new texture takes it.
    pub fn free_texture(&mut self, id: TextureId) {
        each!(&mut self.inner, r => r.ui_mut().free_texture(id));
    }

    /// The window's new size; the next frame makes images for it.
    ///
    /// # Errors
    ///
    /// None today; the `Result` leaves room for a resize that recreates now.
    pub fn resize(&mut self, width: u32, height: u32) -> anyhow::Result<()> {
        each!(&mut self.inner, r => r.resize(width, height));
        Ok(())
    }

    /// Draws `ui`, whose coordinates span `ui_size`, over `clear_color`.
    ///
    /// # Errors
    ///
    /// When recording or presenting the frame fails.
    pub fn render(
        &mut self,
        ui: &DrawList,
        ui_size: (f32, f32),
        clear_color: [f32; 4],
    ) -> anyhow::Result<()> {
        each!(&mut self.inner, r => r.ui_mut().render(ui, ui_size, clear_color))
    }
}
