//! The 2D base on OpenGL: a GL 3.3+ (or GLES 3.0+) context on the window
//! through glutin, majestix-gl's device in it, and the UI shaders as GLSL
//! (SPIRV-Cross from the Vulkan SPIR-V, `build.rs`).
//!
//! The context is current on the thread that made it, and stays so while
//! the renderer lives: GL objects are reached only from that thread.

pub mod context;
mod renderer2d;

pub(crate) use renderer2d::OpenGl2d;
