//! What a shader pack's uniforms read of the world each frame.

use melon_render::{PackBiome, PackPlayer, PackWorld};
use melon_settings::options::Config;
use melon_world::fog::FogType;

use super::view::FrameView;
use crate::game::InWorld;
use melon_core::bits::Bits;
use melon_render::PlayerState;
use miraculix::cast::Cast;

impl InWorld {
    /// The frame's [`PackWorld`].
    pub(super) fn pack_world(&self, view: &FrameView, config: &Config) -> PackWorld {
        use melon_world::player::status_effects::BLINDNESS_ID;
        let atmosphere = &view.look.atmosphere;
        let day = &atmosphere.day;
        let eye = self.player.tick_eye().floor().as_ivec3();
        let (block, sky) = self.level.light_at(eye.x, eye.y, eye.z);
        let hands = [
            self.inventory.selected_stack(),
            &self.inventory.slots()[melon_world::inventory::OFFHAND_SLOT],
        ];
        let (min_y, sections) = self.level.height();
        let eye_at = self.player.camera_eye();
        let (end_flash, (x_angle, y_angle)) = self.end_flash(view.partial).unwrap_or_default();
        PackWorld {
            player: self.pack_player(config),
            eye: eye_at,
            look: view.camera.forward(),
            cloud_height: atmosphere.cloud_height,
            bedrock_level: min_y,
            height_limit: sections * 16,
            held_items: hands.map(|s| {
                if s.is_empty() {
                    ""
                } else {
                    s.item.registry_key
                }
            }),
            held_light: hands.map(|s| {
                if s.is_empty() {
                    return 0;
                }
                pumpkin_data::Block::from_item_id(s.item.id)
                    .map_or(0, |b| b.default_state.luminance.min(15))
            }),
            world_time: day.day_time.wrapping_as::<i32>(),
            world_day: day.day.wrapping_as::<i32>(),
            moon_phase: i32::from(day.moon_phase),
            sun_angle: day.sun_angle,
            rain: self.weather.rain,
            thunder: self.weather.thunder,
            sky_color: atmosphere.sky_color,
            eye_in: match view.look.fog_type {
                FogType::Water => 1,
                FogType::Lava => 2,
                FogType::PowderSnow => 3,
                FogType::Atmospheric => 0,
            },
            eye_light: [block, sky],
            night_vision: view
                .lightmap
                .night_vision
                .iter()
                .copied()
                .fold(0.0, f32::max),
            blindness: f32::from(u8::from(self.status_effects.get(BLINDNESS_ID).is_some())),
            darkness: self.darkness_blend(view.partial).unwrap_or(0.0),
            darkness_light: view.lightmap.darkness,
            end_flash,
            end_flash_angles: [x_angle, y_angle],
            screen_brightness: config.gamma.nearest_as::<f32>(),
            hide_gui: self.hud_hidden,
            biome: self.pack_biome(eye),
            // any bolt the level renders.
            lightning: self
                .entities
                .iter()
                .find(|e| e.kind == melon_world::entity::kind::EntityKind::LightningBolt)
                .map(|e| (e.pos(view.partial) - view.camera.position).as_vec3()),
        }
    }

    /// The biome at `eye` (`ClientLevel.getBiome`); plains while its chunk
    /// isn't loaded.
    fn pack_biome(&self, eye: glam::IVec3) -> PackBiome {
        use melon_shaderpack::biomes;
        use melon_world::weather::Precipitation;
        let biomes = &self.level_info.biomes;
        let Some((index, name, biome)) = self
            .level
            .biome(eye.x, eye.y, eye.z)
            .and_then(|i| Some((i, biomes.name(i)?, biomes.biome(i)?)))
        else {
            return PackBiome::default();
        };
        PackBiome {
            id: biomes::id(name, index),
            precipitation: match biome.precipitation() {
                Precipitation::None => biomes::PPT_NONE,
                Precipitation::Rain => biomes::PPT_RAIN,
                Precipitation::Snow => biomes::PPT_SNOW,
            },
            temperature: biome.temperature,
            rainfall: biome.downfall,
            category: biomes::category(|tag| in_biome_tag(name, tag)),
        }
    }

    /// The player's status for a pack.
    fn pack_player(&self, config: &Config) -> PackPlayer {
        use melon_world::game_mode::GameMode;
        let status = &self.status;
        let mode = self.game_mode.current;
        // Health, hunger and air are -1 in creative and spectator mode.
        let survives = !matches!(mode, GameMode::Creative | GameMode::Spectator);
        let fraction = |value: f32, most: f32| {
            if survives {
                [(value / most.max(1.0)).clamp(0.0, 1.0), most]
            } else {
                [-1.0, -1.0]
            }
        };
        let spectator = mode == GameMode::Spectator;
        let invisibility = i32::from(pumpkin_data::effect::StatusEffect::INVISIBILITY.id);
        PackPlayer {
            health: fraction(status.health, status.max_health),
            hunger: fraction(status.food.nearest_as::<f32>(), 20.0),
            air: fraction(status.air.nearest_as::<f32>(), 300.0),
            // The maximum stays in every mode.
            armor: [
                (status.armor.nearest_as::<f32>() / 50.0).clamp(0.0, 1.0),
                50.0,
            ],
            state: Bits::NONE
                .with(PlayerState::Sneaking, self.player.crouching())
                .with(PlayerState::Sprinting, self.player.sprinting())
                .with(PlayerState::Hurt, self.body.hurt > 0)
                .with(
                    PlayerState::Invisible,
                    spectator || self.status_effects.get(invisibility).is_some(),
                )
                .with(PlayerState::Burning, self.effects.on_fire())
                .with(PlayerState::OnGround, self.player.on_ground())
                .with(PlayerState::Spectator, spectator)
                .with(
                    PlayerState::RightHanded,
                    config.main_hand == melon_world::entity::player::Arm::Right,
                ),
            mood: self.mood(),
        }
    }
}

/// Whether biome `name` (`minecraft:swamp`) is in vanilla's biome tag `tag`.
/// Two tags Iris asks for are gone since 26.1 (attributes took their
/// place); their 1.21 members stand in.
fn in_biome_tag(name: &str, tag: &str) -> bool {
    use pumpkin_data::tag::{RegistryKey, get_tag_values};
    let id = name.strip_prefix("minecraft:").unwrap_or(name);
    let has = |tag| {
        get_tag_values(RegistryKey::WorldgenBiome, tag).is_some_and(|names| names.contains(&id))
    };
    match tag {
        "minecraft:has_closer_water_fog" => matches!(id, "swamp" | "mangrove_swamp"),
        "minecraft:plays_underwater_music" => {
            has("minecraft:is_ocean") || has("minecraft:is_river")
        }
        _ => has(tag),
    }
}

#[cfg(test)]
mod biome_tests {
    use super::in_biome_tag;
    use melon_shaderpack::biomes::category;

    /// Vanilla biomes by vanilla's tags, as Iris sorts them.
    #[test]
    fn vanilla_biomes_get_iris_categories() {
        let of = |name: &str| category(|tag| in_biome_tag(name, tag));
        assert_eq!(of("minecraft:the_void"), 0);
        assert_eq!(of("minecraft:taiga"), 1);
        assert_eq!(of("minecraft:snowy_plains"), 7);
        assert_eq!(of("minecraft:jungle"), 3);
        assert_eq!(of("minecraft:badlands"), 4);
        assert_eq!(of("minecraft:plains"), 5);
        assert_eq!(of("minecraft:the_end"), 8);
        assert_eq!(of("minecraft:beach"), 9);
        assert_eq!(of("minecraft:dark_forest"), 10);
        assert_eq!(of("minecraft:deep_ocean"), 11);
        assert_eq!(of("minecraft:desert"), 12);
        assert_eq!(of("minecraft:river"), 13);
        assert_eq!(of("minecraft:swamp"), 14);
        assert_eq!(of("minecraft:mushroom_fields"), 15);
        assert_eq!(of("minecraft:nether_wastes"), 16);
        assert_eq!(of("minecraft:jagged_peaks"), 17);
    }
}
