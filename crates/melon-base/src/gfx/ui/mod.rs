//! The UI's quads on any backend, shared by the launcher's
//! [`Renderer2d`](super::Renderer2d) and the client's renderer:
//!
//! - [`shaders`]: the UI shaders, as each backend takes them.
//! - [`pipelines`]: one per blend mode, the glint's, and a resource pack's.
//! - [`vertices`]: the frame's vertices and the quads' indices.
//! - [`uniforms`]: vanilla's GUI uniform blocks and the item glint.
//! - [`record`](mod@record): a [`DrawList`](super::quad::DrawList)'s calls into a pass.

pub mod pipelines;
pub mod record;
pub mod shaders;
pub mod uniforms;
pub mod vertices;

pub use pipelines::{Shaders, UiPipelines};
pub use record::{Target, fitting, record};
pub use shaders::{UiShader, UiShaders};
pub use uniforms::GuiUniforms;
pub use vertices::{Bound, UiVertices, VERTEX_CAPACITY};
