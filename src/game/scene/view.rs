//! The camera and environment a frame is seen with.

use glam::Mat4;
use std::time::Instant;

use crate::game::InWorld;
use crate::game::camera::{self, Camera};
use crate::game::entities::EntityFrame;
use crate::game::environment::FrameEnvironment;
use crate::game::world_resources::WorldResources;
use melon_settings::options::Config;
use melon_settings::options::Toggle;
use melon_shaderpack::ir::Switch;
use melon_shaderpack::ir::Switches;
use melon_world::entity::kind::EntityKind;
use melon_world::fog::FogType;
use melon_world::lightmap::LightmapParams;
use melon_world::player::view_bob;
use miraculix::cast::Cast;

/// `Camera.calculateHudFov`'s start: the hand's own field of view.
const HAND_FOV: f32 = 70.0;

/// How this frame is seen.
pub(in crate::game) struct FrameView {
    pub camera: Camera,
    pub look: FrameEnvironment,
    /// `getGameTimeDeltaPartialTick(true)`.
    pub partial: f32,
    /// The level's partial tick: 1 while it is frozen.
    pub level_partial: f32,
    /// The hand's field of view, narrowed like the camera's.
    pub hand_fov: f32,
    /// Nausea's and the portal's warp.
    pub distortion: Mat4,
    pub lightmap: LightmapParams,
    pub spectator: bool,
}

impl FrameView {
    /// What the entity layer's draws read of the frame.
    pub(crate) fn entity_frame(&self) -> EntityFrame<'_> {
        let look = self.camera.look();
        EntityFrame {
            camera: self.camera.position,
            // `Camera.yRot` / `xRot`, which vanilla's billboards turn to.
            angles: (look.y_rot, look.x_rot),
            partial: self.partial,
            lightmap: &self.lightmap,
        }
    }
}

impl InWorld {
    /// This frame's camera and environment; also hands them to the ears,
    /// nametags, fog and screen effects.
    pub(super) fn frame_view(
        &mut self,
        assets: &WorldResources,
        aspect: f32,
        now: Instant,
        config: &Config,
        (block_gain, pack): (f32, Option<Switches>),
    ) -> FrameView {
        if let Some(nanos) = self.fps.tick(now) {
            self.log_frame_duration(nanos);
        }
        let partial = self.partial_tick();
        let mut camera = self.follow_camera_entity(
            (
                self.camera_mode,
                self.fov_with_effects(f32::from(config.fov), partial),
                camera::far_plane(config.render_distance),
            ),
            (aspect, f32::from(config.fov)),
            partial,
        );
        let wince = self.camera_wince(partial);
        if let Some(wince) = wince {
            camera.bob = wince.bob(config.damage_tilt_strength.nearest_as::<f32>());
        }
        if config.toggles.on(Toggle::BobView) {
            match self.camera_entity() {
                None => camera.bob *= self.player.view_bob(),
                // Only the local player walks: a tracked one's stride stays at 0.
                Some(entity) if entity.kind == EntityKind::Player => {
                    camera.bob *= view_bob(0.0, entity.avatar_bob(partial));
                }
                Some(_) => {}
            }
        }
        self.update_rain_fog(&camera, aspect, partial, now);
        let look = self.environment(&camera, aspect, partial, config);
        let [r, g, b, _] = look.fog.color;
        self.fog.clear_color = [r, g, b, 1.0];
        self.note_sky_light(&look);

        let dying = wince.and_then(|wince| wince.dying);
        let in_fluid = matches!(look.fog_type, FogType::Water | FogType::Lava);
        let effect_scale = config.fov_effect_scale.nearest_as::<f32>();
        let narrowed = |mut fov: f32| {
            if let Some(death_time) = dying {
                fov = camera::dying_fov(fov, death_time, effect_scale);
            }
            if in_fluid {
                fov *= 1.0 + (0.857_142_87 - 1.0) * effect_scale;
            }
            fov
        };
        camera.fov = narrowed(camera.fov);
        self.audio.ears = Some(crate::game::sounds::Ears {
            position: camera.position.to_array(),
            forward: camera.forward().to_array(),
            up: camera.up().to_array(),
        });
        self.name_view = Some(crate::game::nametags::NameView::of(
            &camera,
            aspect,
            self.view_scale(config),
        ));
        self.effects_frame = self.screen_effects(
            assets,
            &look,
            partial,
            // A shader pack's `vignette=false` and `underwaterOverlay=false`.
            (
                config.toggles.on(Toggle::Vignette) && pack.is_none_or(|s| s.on(Switch::Vignette)),
                pack.is_none_or(|s| s.on(Switch::UnderwaterOverlay)),
            ),
            self.camera_mode == camera::CameraMode::FirstPerson,
            config.screen_effect_scale,
        );

        let lightmap = self.lightmap_params(&look, config, partial, block_gain);
        FrameView {
            distortion: self.distortion(partial, config.screen_effect_scale),
            hand_fov: narrowed(HAND_FOV),
            level_partial: self.level_partial_tick(),
            spectator: self.game_mode.current.is_spectator(),
            camera,
            look,
            partial,
            lightmap,
        }
    }
}
