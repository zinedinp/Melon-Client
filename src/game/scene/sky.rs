//! The sky layer: sun, moon and stars, clouds and weather.

use super::view::FrameView;
use crate::game::InWorld;
use crate::game::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_render::{CelestialDraw, CloudDraw, WeatherDraw};
use melon_settings::options::Config;

/// The sky layer's draws.
pub(super) struct SkyLayer {
    pub celestials: Vec<CelestialDraw>,
    pub clouds: Option<CloudDraw>,
    pub weather: Vec<WeatherDraw>,
}

impl InWorld {
    pub(super) fn sky_layer(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        view: &FrameView,
        config: &Config,
        aspect: f32,
    ) -> SkyLayer {
        let camera = &view.camera;
        let celestials = Self::sky_draws(
            assets,
            &view.look,
            camera,
            (renderer.white_texture(), renderer.pack_draws_world()),
        );
        let (clouds, weather) = self.atmosphere_draws(renderer, assets, view, config, aspect);
        SkyLayer {
            celestials,
            clouds,
            weather,
        }
    }
}
