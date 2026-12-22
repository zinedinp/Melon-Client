//! Cloud and weather meshes.

use super::InWorld;
use super::scene::FrameView;
use super::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use glam::Mat4;
use melon_render::{CloudDraw, EntityDraw, MeshId, WeatherDraw};
use melon_settings::options::Config;
use melon_shaderpack::ir::Clouds;
use melon_world::clouds::{self, CloudFrame, CloudStatus};
use melon_world::mesh::WorldVertex;
use melon_world::weather::{self, WeatherQuery};

/// What the clouds and the weather keep between frames.
#[derive(Default)]
pub(super) struct SkyMeshes {
    /// The weather columns around the camera, for what they were made for.
    weather_columns: Option<(weather::PrepareKey, Vec<weather::Prepared>)>,
    cloud_mesh: Option<MeshId>,
    /// `cloud_mesh`'s vertices as last built, the list kept for the next build.
    cloud_vertices: Vec<WorldVertex>,
    /// What `cloud_mesh` was built for.
    cloud_key: Option<clouds::CloudKey>,
    rain_mesh: Option<MeshId>,
    snow_mesh: Option<MeshId>,
}

impl SkyMeshes {
    /// Frees the meshes; the next frame builds them again.
    pub(super) fn clear(&mut self, renderer: &mut ActiveRenderer) {
        for mesh in [
            &mut self.cloud_mesh,
            &mut self.rain_mesh,
            &mut self.snow_mesh,
        ] {
            if let Some(mesh) = mesh.take() {
                renderer.free_mesh(mesh);
            }
        }
        *self = Self::default();
    }
}

impl InWorld {
    /// Cloud boxes, then rain, then snow, matching vanilla's atmosphere pass.
    pub(super) fn atmosphere_draws(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        view: &FrameView,
        config: &Config,
        aspect: f32,
    ) -> (Option<CloudDraw>, Vec<WeatherDraw>) {
        let clouds = self.cloud_draw(renderer, assets, view, config);
        let weather = self.weather_draws(renderer, assets, view, (config, aspect));
        (clouds, weather)
    }

    /// The clouds' boxes, built again when what they show changed.
    fn cloud_draw(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        view: &FrameView,
        config: &Config,
    ) -> Option<CloudDraw> {
        let FrameView {
            camera,
            look,
            partial,
            ..
        } = view;
        let partial = *partial;
        // A shader pack's `clouds=` over the player's setting.
        let status = match renderer.pack_clouds() {
            Some(Clouds::Off) => CloudStatus::Off,
            Some(Clouds::Fast) => CloudStatus::Fast,
            Some(Clouds::Fancy) => CloudStatus::Fancy,
            None => config.clouds,
        };
        let cloud_frame = CloudFrame {
            status,
            color: look.atmosphere.cloud_color,
            bottom_y: look.atmosphere.cloud_height,
            range_chunks: config.cloud_range,
            camera: camera.position,
            game_time: self.clocks.game_time(),
            partial_tick: partial,
        };
        let cloud_key = clouds::key(&assets.weather.clouds, &cloud_frame);
        if cloud_key != self.sky.cloud_key || (cloud_key.is_some() && self.sky.cloud_mesh.is_none())
        {
            let verts = &mut self.sky.cloud_vertices;
            clouds::build_anchored_into(&assets.weather.clouds, cloud_frame, verts);
            replace_mesh(renderer, &mut self.sky.cloud_mesh, verts);
            self.sky.cloud_key = cloud_key;
        }
        let cloud_anchor = {
            let at = clouds::anchor(&assets.weather.clouds, &cloud_frame);
            let block = at.floor();
            (block.as_ivec3(), (at - block).as_vec3())
        };
        self.sky.cloud_mesh.map(|mesh| CloudDraw {
            color: cloud_frame.color,
            draw: EntityDraw {
                item: "",
                pack: melon_render::PackId::None,
                scroll: None,
                alpha: 1.0,
                mesh,
                atlas: renderer.white_texture(),
                model: Mat4::from_translation(cloud_anchor.1),
                origin: cloud_anchor.0,
                layer: melon_render::RenderLayer::Atmosphere,
                blend: melon_render::Blending::Translucent,
                light: None,
                overlay: 0.0,
                glint: melon_render::Glint::None,
            },
        })
    }

    /// The rain's and the snow's pieces around the camera.
    fn weather_draws(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        view: &FrameView,
        (config, aspect): (&Config, f32),
    ) -> Vec<WeatherDraw> {
        let FrameView {
            camera,
            lightmap: lightmap_params,
            partial,
            ..
        } = view;
        let partial = *partial;
        // The weather's quads are relative to the camera: placed from its
        // block, so the floats stay small however far out it is.
        let camera_block = camera.position.floor();
        let model = Mat4::from_translation((camera.position - camera_block).as_vec3());
        let camera_origin = camera_block.as_ivec3();
        let mut weather = Vec::new();
        let intensity = self.weather.rain;
        let radius = i32::from(config.weather_radius);
        if intensity > 0.0 && radius > 0 {
            let level = &self.level;
            let biomes = &self.level_info.biomes;
            let at = camera.position.floor().as_ivec3();
            let key = weather::PrepareKey {
                block: at.to_array(),
                revision: level.revision(),
                radius,
            };
            if self
                .sky
                .weather_columns
                .as_ref()
                .is_none_or(|(k, _)| *k != key)
            {
                let height = |x, z| level.motion_blocking_height(x, z);
                let precipitation = |x, y, z| {
                    level.biome(x, y, z).and_then(|id| biomes.biome(id)).map_or(
                        weather::Precipitation::None,
                        melon_world::biome::Biome::precipitation,
                    )
                };
                let light = |x, y, z| level.light_at(x, y, z);
                let prepared = weather::prepare(&WeatherQuery {
                    intensity,
                    radius,
                    camera: camera.position,
                    game_time: 0,
                    partial_tick: 0.0,
                    height: &height,
                    precipitation: &precipitation,
                    light: &light,
                });
                self.sky.weather_columns = Some((key, prepared));
            }
            let frustum = camera.frustum(aspect);
            let game_time = self.clocks.game_time();
            let columns: Vec<_> = self
                .sky
                .weather_columns
                .iter()
                .flat_map(|(_, prepared)| prepared)
                .map(|p| p.column(game_time, partial))
                .collect();
            let (rain, snow) = weather::pieces(
                &columns,
                camera.position,
                radius,
                intensity,
                lightmap_params,
                |min, max| frustum.sees_box(min, max),
            );
            if let Some(pieces) = replace_mesh(renderer, &mut self.sky.rain_mesh, &rain.vertices) {
                weather.push(WeatherDraw {
                    template: assets.weather.rain_template,
                    pieces,
                    wraps: rain.wraps,
                    atlas: assets.weather.rain,
                    model,
                    origin: camera_origin,
                });
            }
            if let Some(pieces) = replace_mesh(renderer, &mut self.sky.snow_mesh, &snow.vertices) {
                weather.push(WeatherDraw {
                    template: assets.weather.snow_template,
                    pieces,
                    wraps: snow.wraps,
                    atlas: assets.weather.snow,
                    model,
                    origin: camera_origin,
                });
            }
        } else {
            replace_mesh(renderer, &mut self.sky.rain_mesh, &[]);
            replace_mesh(renderer, &mut self.sky.snow_mesh, &[]);
        }
        weather
    }
}

fn replace_mesh(
    renderer: &mut ActiveRenderer,
    slot: &mut Option<MeshId>,
    verts: &[WorldVertex],
) -> Option<MeshId> {
    if let Some(old) = slot.take() {
        renderer.free_mesh(old);
    }
    if verts.is_empty() {
        return None;
    }
    match renderer.upload_mesh(verts) {
        Ok(mesh) => {
            *slot = Some(mesh);
            Some(mesh)
        }
        Err(e) => {
            melon_base::warn!("Atmosphere mesh failed: {e:#}");
            None
        }
    }
}
