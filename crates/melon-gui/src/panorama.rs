//! Rotating cubemap behind the title screen.

use std::time::Duration;

use glam::Mat4;
use image::RgbaImage;

use melon_assets::assets::Assets;
use melon_core::math::angle::{PI, Rotation};
use melon_render::Resources;
use melon_render::{CubeMapId, SceneFrame, Sky};
use miraculix::cast::Cast;

/// `CubeMap.PROJECTION_FOV`.
const FOV_Y_DEGREES: f32 = 85.0;
/// Fixed pitch. Vanilla `GuiRenderer`: `cubeMap.render(10.0F, spin)`.
const PITCH_DEGREES: f32 = 10.0;
/// `Panorama.extractRenderState`: `spin += deltaTicks * panoramaSpeed * 0.1`, at full speed.
const DEGREES_PER_SECOND: f32 = 20.0 * 0.1;

/// Vanilla `CubeMapTexture.SUFFIXES`: files are not in cubemap face order.
const FACE_FILES: [usize; 6] = [1, 3, 5, 4, 0, 2];

const BASE_PATH: &str = "minecraft:gui/title/background/panorama";

pub struct Panorama {
    cubemap: CubeMapId,
    spin_degrees: f32,
}

impl Panorama {
    /// Load `panorama_0..5.png` as a cubemap.
    ///
    /// # Errors
    ///
    /// When a face can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Option<Self>> {
        let mut faces: Vec<RgbaImage> = Vec::with_capacity(6);
        for &file in &FACE_FILES {
            let Ok(image) = assets.image(&format!("{BASE_PATH}_{file}.png")) else {
                return Ok(None);
            };
            if image.width() <= 1 || image.height() <= 1 {
                return Ok(None);
            }
            faces.push(image::imageops::flip_vertical(&image));
        }
        let faces: [RgbaImage; 6] = faces
            .try_into()
            .map_err(|_| anyhow::anyhow!("Panorama: unexpected number of faces"))?;
        Ok(Some(Self {
            cubemap: renderer.load_cubemap(&faces)?,
            spin_degrees: 0.0,
        }))
    }

    /// Frees the cube map.
    pub fn release(self, renderer: &mut dyn Resources) {
        renderer.free_cubemap(self.cubemap);
    }

    /// Spins on by `dt` at `speed` (`Options.panoramaSpeed`, `0..=1`).
    pub fn tick(&mut self, dt: Duration, speed: f64) {
        let turned = dt.as_secs_f32() * DEGREES_PER_SECOND * speed.nearest_as::<f32>();
        self.spin_degrees = (self.spin_degrees + turned).rem_euclid(360.0);
    }

    #[must_use]
    pub fn scene(&self) -> SceneFrame {
        let view = Mat4::rot_x(PI)
            * Mat4::rot_x_deg(PITCH_DEGREES)
            * Mat4::rot_y(-self.spin_degrees.to_radians());
        SceneFrame {
            sky: Some(Sky {
                cubemap: Some(self.cubemap),
                view,
                fov_y_degrees: FOV_Y_DEGREES,
                celestials: Vec::new(),
                occluder: None,
            }),
            world: None,
            entities: Vec::new(),
            particles: Vec::new(),
            clouds: None,
            weather: Vec::new(),
            lines: Vec::new(),
            glint_item: None,
            glint_armor: None,
            glowing: Vec::new(),
            post_effects: Vec::new(),
            shadow: None,
            improved_fog: melon_render::ImprovedFog::Off,
            oit: false,
        }
    }
}
