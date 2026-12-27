//! The uniform blocks vanilla's GUI shaders read (`DynamicTransforms`,
//! `Projection`, `Globals`): their std140 layouts and what they hold each
//! frame, whatever API uploads them.

use miraculix::cast::Cast;
use numerobis::elem::Pod;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

/// Each block's binding in set 1, by the name a shader declares it with.
pub const BLOCKS: [&str; 3] = ["DynamicTransforms", "Projection", "Globals"];

/// Room for each block; `minUniformBufferOffsetAlignment` is at most 256.
pub const STRIDE: u64 = 256;

/// `dynamictransforms.glsl`, std140.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DynamicTransforms {
    pub model_view: [f32; 16],
    pub texture: [f32; 16],
    pub color_modulator: [f32; 4],
    /// `vec3 ModelOffset`; its padding (`w`) carries [`glint_millis`] for Melon's GUI glint.
    pub model_offset: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<DynamicTransforms>() == 160);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for DynamicTransforms {}

/// `globals.glsl`, std140.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Globals {
    pub camera_block_pos: [i32; 3],
    pub glint_alpha: f32,
    pub camera_offset: [f32; 3],
    pub game_time: f32,
    pub screen_size: [f32; 2],
    pub menu_blur_radius: i32,
    pub use_rgss: i32,
}

const _: () = assert!(std::mem::size_of::<Globals>() == 48);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for Globals {}

impl Globals {
    /// `GlobalSettingsUniform.update`'s block for a frame.
    pub fn of(frame: &GuiFrame) -> Self {
        let block = frame.camera.map(f64::floor);
        Self {
            camera_block_pos: block.map(Cast::saturating_as::<i32>),
            glint_alpha: glint_strength(),
            camera_offset: [0, 1, 2].map(|i| (block[i] - frame.camera[i]).nearest_as::<f32>()),
            game_time: frame.game_time,
            screen_size: [frame.screen_size.0, frame.screen_size.1],
            menu_blur_radius: menu_blur_radius(),
            use_rgss: 0,
        }
    }
}

pub const IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// What the blocks say this frame.
#[derive(Clone, Copy, Debug)]
pub struct GuiFrame {
    /// The GUI's size in its own coordinates.
    pub gui_size: (f32, f32),
    /// The window's size in pixels.
    pub screen_size: (f32, f32),
    /// `Globals.GameTime`: `((gameTime % 24000) + partialTick) / 24000`, 0 without a level.
    pub game_time: f32,
    /// The camera's position, 0 without a level.
    pub camera: [f64; 3],
}

impl GuiFrame {
    /// A frame without a level.
    #[must_use]
    pub fn without_level(gui_size: (f32, f32), screen_size: (f32, f32)) -> Self {
        Self {
            gui_size,
            screen_size,
            game_time: 0.0,
            camera: [0.0; 3],
        }
    }
}

/// `Options.glintSpeed` and `glintStrength` as `f32` bits, vanilla's defaults until set.
static GLINT_SPEED: AtomicU32 = AtomicU32::new(0.5f32.to_bits());
static GLINT_STRENGTH: AtomicU32 = AtomicU32::new(0.75f32.to_bits());

/// Takes over the glint's options.
pub fn set_glint(speed: f64, strength: f64) {
    GLINT_SPEED.store(speed.nearest_as::<f32>().to_bits(), Ordering::Relaxed);
    GLINT_STRENGTH.store(strength.nearest_as::<f32>().to_bits(), Ordering::Relaxed);
}

/// `GlintAlpha`: `Options.glintStrength`.
pub fn glint_strength() -> f32 {
    f32::from_bits(GLINT_STRENGTH.load(Ordering::Relaxed))
}

/// `Options.menuBackgroundBlurriness`, vanilla's default until set.
static MENU_BLUR_RADIUS: AtomicI32 = AtomicI32::new(5);

/// Takes over the menu blur's radius, for the shaders that read `MenuBlurRadius`.
pub fn set_menu_blur_radius(radius: u8) {
    MENU_BLUR_RADIUS.store(i32::from(radius), Ordering::Relaxed);
}

/// `MenuBlurRadius`: `Options.menuBackgroundBlurriness`.
pub fn menu_blur_radius() -> i32 {
    MENU_BLUR_RADIUS.load(Ordering::Relaxed)
}

/// `Util.getMillis() * glintSpeed * 8` from process start: what scrolls the glint.
pub fn glint_millis() -> f32 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    (START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1000.0
        * f64::from(f32::from_bits(GLINT_SPEED.load(Ordering::Relaxed)))
        * 8.0)
        .nearest_as::<f32>()
}

/// `ProjMat` for GUI coordinates.
#[must_use]
pub fn projection(w: f32, h: f32) -> [f32; 16] {
    [
        2.0 / w,
        0.0,
        0.0,
        0.0,
        0.0,
        2.0 / h,
        0.0,
        0.0,
        0.0,
        0.0,
        -1.0 / 20000.0,
        0.0,
        -1.0,
        -1.0,
        0.5,
        1.0,
    ]
}

/// Binding of the item-glint sampler in set 1: after the three [`BLOCKS`].
pub const GLINT_BINDING: u32 = 3;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_have_their_std140_sizes() {
        assert_eq!(std::mem::size_of::<DynamicTransforms>(), 160);
        assert_eq!(std::mem::size_of::<Globals>(), 48);
    }

    #[test]
    fn the_projection_maps_gui_corners_to_clip_corners() {
        let m = projection(320.0, 240.0);
        let apply = |x: f32, y: f32| [m[0] * x + m[12], m[5] * y + m[13], m[14]];
        assert_eq!(apply(0.0, 0.0), [-1.0, -1.0, 0.5]);
        assert_eq!(apply(320.0, 240.0), [1.0, 1.0, 0.5]);
    }

    #[test]
    fn the_camera_splits_into_its_block_and_the_offset_back_to_it() {
        let frame = GuiFrame {
            gui_size: (1.0, 1.0),
            screen_size: (1.0, 1.0),
            game_time: 0.25,
            camera: [-1.25, 64.5, 3.0],
        };
        let globals = Globals::of(&frame);
        assert_eq!(globals.camera_block_pos, [-2, 64, 3]);
        assert_eq!(globals.camera_offset, [-0.75, -0.5, 0.0]);
        assert_eq!(globals.game_time, 0.25);
    }

    #[test]
    fn the_menu_blur_radius_shaders_see_is_the_one_set() {
        let frame = GuiFrame {
            gui_size: (1.0, 1.0),
            screen_size: (1.0, 1.0),
            game_time: 0.0,
            camera: [0.0; 3],
        };
        let before = menu_blur_radius();
        set_menu_blur_radius(8);
        assert_eq!(Globals::of(&frame).menu_blur_radius, 8);
        set_menu_blur_radius(0);
        assert_eq!(Globals::of(&frame).menu_blur_radius, 0);
        set_menu_blur_radius(before.saturating_as::<u8>());
    }
}
