//! The sky layer: sun, moon and stars, clouds and weather.

use super::view::FrameView;
use crate::game::InWorld;
use crate::game::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_render::{CelestialDraw, CloudDraw, SkyOccluder, WeatherDraw};
use melon_settings::options::Config;

/// The sky layer's draws.
pub(super) struct SkyLayer {
    pub celestials: Vec<CelestialDraw>,
    /// Vanilla 26.4's sky occluder, drawn after the celestials.
    pub occluder: Option<SkyOccluder>,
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
        let pack = renderer.pack_draws_world();
        let celestials =
            Self::sky_draws(assets, &view.look, camera, (renderer.white_texture(), pack));
        let min_y = self.level_info.dimension_type.height.min_y;
        let occluder = Self::sky_occluder(&view.look, (self.player.eye().y, min_y), pack);
        let (clouds, weather) = self.atmosphere_draws(renderer, assets, view, config, aspect);
        SkyLayer {
            celestials,
            occluder,
            clouds,
            weather,
        }
    }
}
