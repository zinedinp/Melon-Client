//! What the F3 entries need from the running game.

use pumpkin_data::tag::{self, RegistryKey, Taggable};
use pumpkin_data::{Block, BlockStateId};

use crate::game::level_meshes::LevelMeshes;
use crate::game::{DebugFrame, InWorld};
use melon_gui::hud::debug::DebugExtras;
use melon_gui::hud::debug_entries::Entry;
use melon_gui::hud::debug_layout::{FALSE_RED, Fact, GridCell, NamedFact, SectionGrid, TRUE_GREEN};
use melon_world::clouds::CloudStatus;
use melon_world::culling::Culler;
use melon_world::level::Level;
use melon_world::lightmap::LightmapParams;
use miraculix::cast::Cast;

/// A block state as `BlockState.toString` says it: its id and properties.
pub(crate) fn describe_state(state: u16) -> (String, Vec<(String, String)>) {
    let Some(id) = BlockStateId::new(state) else {
        return ("minecraft:air".to_owned(), Vec::new());
    };
    let block = Block::from_state_id(id);
    let properties = block.properties(id).map_or_default(|p| {
        p.to_props()
            .into_iter()
            .map(|prop| (prop.key_str().to_owned(), prop.value_str().to_owned()))
            .collect()
    });
    (format!("minecraft:{}", block.name), properties)
}

/// `ClipboardCommand` of F3+I for a block: the `/setblock` that makes it.
pub(crate) fn setblock_command(pos: [i32; 3], state: u16) -> String {
    let (name, properties) = describe_state(state);
    let properties = if properties.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = properties.iter().map(|(k, v)| format!("{k}={v}")).collect();
        format!("[{}]", list.join(","))
    };
    format!(
        "/setblock {} {} {} {name}{properties}",
        pos[0], pos[1], pos[2]
    )
}

/// `DebugEntryLookingAtState`: where, what, and a fact per property, a
/// `true` green and a `false` red.
fn state_facts(
    [x, y, z]: [i32; 3],
    name: String,
    properties: Vec<(String, String)>,
) -> Vec<NamedFact> {
    let mut facts = vec![
        (
            "Coordinates".to_owned(),
            Fact::of(x).text(", ").value(y).text(", ").value(z),
        ),
        ("Type".to_owned(), Fact::of(name)),
    ];
    facts.extend(properties.into_iter().map(|(key, value)| {
        let fact = match value.as_str() {
            "true" => Fact::new().colored("true", TRUE_GREEN),
            "false" => Fact::new().colored("false", FALSE_RED),
            _ => Fact::of(value),
        };
        (key, fact)
    }));
    facts
}

/// `DebugEntryLookingAt.addTagEntries`: `#namespace:path` of each tag of
/// `key` that holds `id` as bound (mods' changes too), sorted.
fn tags_of(key: RegistryKey, id: u16) -> Vec<String> {
    pumpkin_data::extra::tags::of(key, id)
        .into_iter()
        .map(|name| {
            if name.contains(':') {
                format!("#{name}")
            } else {
                format!("#minecraft:{name}")
            }
        })
        .collect()
}

/// A block state's fluid as vanilla names it (`minecraft:water`,
/// `minecraft:lava` or `minecraft:empty`), its properties, and its registry
/// id for the tags. 26.4 has no `flowing_*` fluids: a fluid state carries
/// `level` (1-8) and `source` instead.
fn describe_fluid(state: u16) -> (String, Vec<(String, String)>, u16) {
    let Some(fluid) = melon_world::fluid::fluid_of(state) else {
        return ("minecraft:empty".to_owned(), Vec::new(), 0);
    };
    let (name, id) = match fluid.kind {
        melon_world::fluid::FluidKind::Water => ("water", pumpkin_data::fluid::Fluid::WATER.id),
        melon_world::fluid::FluidKind::Lava => ("lava", pumpkin_data::fluid::Fluid::LAVA.id),
    };
    let source = fluid.amount == 8 && !fluid.falling;
    (
        format!("minecraft:{name}"),
        vec![
            ("level".to_owned(), fluid.amount.to_string()),
            ("source".to_owned(), source.to_string()),
        ],
        id,
    )
}

/// The client's `WORLD_SURFACE`, `MOTION_BLOCKING` and
/// `MOTION_BLOCKING_NO_LEAVES`: one above the top block of each kind in
/// the column, the bottom where there is none.
fn client_heightmaps(level: &Level, x: i32, z: i32) -> [i32; 3] {
    let (min_y, sections) = level.height();
    let top = min_y + sections * 16;
    let height = |matches: &dyn Fn(u16) -> bool| {
        (min_y..top)
            .rev()
            .find(|&y| matches(level.block_state(x, y, z).unwrap_or(0)))
            .map_or(min_y, |y| y + 1)
    };
    let block = |id: u16| Block::from_state_id(BlockStateId::new_or_air(id));
    let fluid = |id: u16| melon_world::fluid::fluid_of(id).is_some();
    [
        height(&|id| !block(id).default_state.is_air()),
        height(&|id| {
            block(id).has_tag(&tag::Block::MINECRAFT_BLOCKS_MOTION_IN_HEIGHTMAP) || fluid(id)
        }),
        height(&|id| {
            block(id).has_tag(&tag::Block::MINECRAFT_BLOCKS_MOTION_IN_HEIGHTMAP_NO_LEAVES)
                || fluid(id)
        }),
    ]
}

/// `DebugEntryHeightmap`: a fact per `Heightmap.Types`, the client's
/// value where the server sends it (both when they differ), else the
/// server's. Pumpkin keeps only the three it sends, not the worldgen
/// ones nor the ocean floor: those stay blank, as on a remote server.
fn heightmap_facts(client: [i32; 3], server: Option<[i32; 3]>) -> Vec<NamedFact> {
    const TYPES: [(&str, Option<usize>); 6] = [
        ("(WG) Surface", None),
        ("Surface", Some(0)),
        ("(WG) Ocean Floor", None),
        ("Ocean Floor", None),
        ("Motion", Some(1)),
        ("Motion (w/o Leaves)", Some(2)),
    ];
    TYPES
        .iter()
        .map(|&(name, index)| {
            let fact = match index {
                None => Fact::new(),
                Some(i) => match server {
                    Some(server) if server[i] != client[i] => Fact::of(client[i])
                        .text(" (client), ")
                        .value(server[i])
                        .text(" (server)"),
                    _ => Fact::of(client[i]),
                },
            };
            (name.to_owned(), fact)
        })
        .collect()
}

/// `DebugEntryLightmapTexture`'s texture worked out on the CPU: ARGB,
/// `[sky][block]`.
fn lightmap_texels(params: &LightmapParams) -> Box<[u32; 256]> {
    let channel = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round().saturating_as::<u32>();
    let mut texels = Box::new([0; 256]);
    for (i, texel) in texels.iter_mut().enumerate() {
        let (sky, block) = ((i / 16).wrapping_as::<u8>(), (i % 16).wrapping_as::<u8>());
        let [r, g, b] = melon_world::lightmap::sample(block, sky, params);
        *texel = 0xFF00_0000 | (channel(r) << 16) | (channel(g) << 8) | channel(b);
    }
    texels
}

/// `DebugEntryChunkSectionStatus.extract`'s columns `radius` chunks
/// around `center`: green with a mesh to draw, yellow waiting for one, red
/// not loaded, black otherwise (Melon's chunks come lit: never pink);
/// outlined when a section of it was seen this frame.
pub(in crate::game) fn section_grid(
    level: &Level,
    meshes: &LevelMeshes,
    culler: &Culler<'_>,
    ((cx, cz), radius): ((i32, i32), i32),
) -> SectionGrid {
    let (min_y, _) = level.height();
    let radius = radius.max(0);
    let mut cells = Vec::with_capacity((2 * radius + 1).pow(2).wrapping_as::<usize>());
    for z in cz - radius..=cz + radius {
        for x in cx - radius..=cx + radius {
            let filled = meshes.filled_sections((x, z));
            let color = if filled != 0 {
                SectionGrid::MESHED
            } else if level.column_pending((x, z)) {
                SectionGrid::PENDING
            } else if matches!(
                level.section_state((x, 0, z)),
                melon_world::culling::occlusion::SectionState::Missing
            ) {
                SectionGrid::MISSING
            } else {
                SectionGrid::EMPTY
            };
            let mut reached = culler.reached_of((x, z), filled);
            let mut visible = false;
            while reached != 0 && !visible {
                let y = reached.trailing_zeros().wrapping_as::<i32>();
                reached &= reached - 1;
                let min = glam::DVec3::new(
                    f64::from(x * 16),
                    f64::from(min_y + y * 16),
                    f64::from(z * 16),
                );
                visible = culler.sees_box(min, min + glam::DVec3::splat(16.0));
            }
            cells.push(GridCell { color, visible });
        }
    }
    SectionGrid {
        radius: radius.wrapping_as::<u32>(),
        cells,
    }
}

/// What F3's entries keep from frame to frame.
#[derive(Default)]
pub(in crate::game) struct DebugState {
    /// `DebugEntryChunkGeneration`'s facts and the block they are for.
    chunk_generation: std::cell::RefCell<Option<([i32; 3], Vec<NamedFact>)>>,
    /// The last frame's lightmap, for `DebugEntryLightmapTexture`.
    pub(in crate::game) lightmap: Option<LightmapParams>,
    /// The last frame's chunk columns, for `DebugEntryChunkSectionStatus`,
    /// made only while it shows.
    pub(in crate::game) section_grid: Option<SectionGrid>,
}

/// `TickRateManager`'s state as `DebugEntryTps` says it.
fn run_status(settings: &melon_world::level_settings::LevelSettings) -> Option<&'static str> {
    if settings.frozen && settings.frozen_steps > 0 {
        Some("frozen - stepping")
    } else if settings.frozen {
        Some("frozen")
    } else {
        None
    }
}

impl InWorld {
    /// What the crosshair is on: the block, the fluid, the entity.
    fn targeted_extras(&self, on: &impl Fn(Entry) -> bool, extras: &mut DebugExtras) {
        // `cameraEntity.pick(20.0, 0.0F, fluids)`: further than the reach.
        let eye = self.player.tick_eye();
        let reach = eye + self.player.forward_vector().as_dvec3() * 20.0;
        if (on(Entry::LookingAtBlockState) || on(Entry::LookingAtBlockTags))
            && let Some(hit) = melon_world::pick::clip_blocks(&self.level, eye, reach)
        {
            let [x, y, z] = hit.pos;
            let state = self.level.block_state(x, y, z).unwrap_or(0);
            if on(Entry::LookingAtBlockState) {
                let (name, properties) = describe_state(state);
                extras.block = state_facts(hit.pos, name, properties);
            }
            if on(Entry::LookingAtBlockTags) {
                let block = Block::from_state_id(BlockStateId::new_or_air(state));
                extras.block_tags = tags_of(RegistryKey::Block, block.registry_id());
            }
        }
        if (on(Entry::LookingAtFluidState) || on(Entry::LookingAtFluidTags))
            && let Some(hit) = melon_world::pick::clip_blocks_and_fluids(&self.level, eye, reach)
        {
            let [x, y, z] = hit.pos;
            let state = self.level.block_state(x, y, z).unwrap_or(0);
            let (name, properties, id) = describe_fluid(state);
            if on(Entry::LookingAtFluidState) {
                extras.fluid = state_facts(hit.pos, name, properties);
            }
            if on(Entry::LookingAtFluidTags) {
                extras.fluid_tags = tags_of(RegistryKey::Fluid, id);
            }
        }
        if let Some(entity) = self.hit_entity().and_then(|hit| self.entities.get(hit.id)) {
            if on(Entry::LookingAtEntity) {
                let pos = entity.pos(1.0);
                extras.entity = vec![
                    (
                        "Coordinates".to_owned(),
                        Fact::of(format!("{:.2}", pos.x))
                            .text(", ")
                            .value(format!("{:.2}", pos.y))
                            .text(", ")
                            .value(format!("{:.2}", pos.z)),
                    ),
                    (
                        "Type".to_owned(),
                        Fact::of(format!("minecraft:{}", entity.ty.resource_name)),
                    ),
                ];
            }
            if on(Entry::LookingAtEntityTags) {
                extras.entity_tags = tags_of(RegistryKey::EntityType, entity.ty.id);
            }
        }
    }

    /// What is read from the integrated server's world, around block `[bx, by, bz]`.
    fn server_extras(
        &self,
        on: &impl Fn(Entry) -> bool,
        extras: &mut DebugExtras,
        [bx, by, bz]: [i32; 3],
    ) {
        let server = if on(Entry::Heightmap)
            || on(Entry::LocalDifficulty)
            || on(Entry::EntitySpawnCounts)
            || on(Entry::ChunkGenerationStats)
            || on(Entry::ChunkSourceStats)
        {
            self.server_world()
        } else {
            None
        };
        if on(Entry::Heightmap) && self.level.block_state(bx, by, bz).is_some() {
            // The server's heightmaps: Pumpkin's, in singleplayer.
            let server = server
                .as_ref()
                .and_then(|world| super::server::server_heightmaps(world, bx, bz));
            extras.heightmaps = heightmap_facts(client_heightmaps(&self.level, bx, bz), server);
        }
        let Some(world) = &server else { return };
        let at = self.player.pos().to_array();
        if on(Entry::LocalDifficulty) {
            extras.local_difficulty = super::server::local_difficulty(world, at);
        }
        if on(Entry::EntitySpawnCounts) {
            extras.spawn_counts = super::server::spawn_counts(world);
        }
        if on(Entry::ChunkSourceStats) {
            extras.chunk_source.push((
                "Server Chunks".to_owned(),
                Fact::of(world.level.loaded_chunk_count()).value(" loaded"),
            ));
        }
        if on(Entry::ChunkGenerationStats) {
            // `DebugEntryChunkGeneration`: sampled again only when the
            // feet move to another block.
            let pos = [bx, by, bz];
            let mut cache = self.debug_state.chunk_generation.borrow_mut();
            if cache.as_ref().is_none_or(|(at, _)| *at != pos) {
                *cache = Some((pos, super::server::chunk_generation(world, pos)));
            }
            if let Some((_, facts)) = cache.as_ref() {
                extras.chunk_generation.clone_from(facts);
            }
        }
    }

    /// `DebugEntryTps`.
    fn tps_facts(&self) -> Vec<NamedFact> {
        let (sent, received) = self.subsystems.packets();
        let settings = &self.level_settings;
        let mut server = if self.is_integrated() {
            let fact = Fact::of("Integrated");
            match self.server_mspt() {
                Some(mspt) => fact
                    .text(" @ ")
                    .value(format!("{mspt:.1}"))
                    .text("/")
                    .value(format!("{:.1}", 1000.0 / settings.tick_rate))
                    .text(" ms"),
                None => fact,
            }
        } else {
            let brand = self.registries.brand.as_deref().unwrap_or("unknown");
            Fact::new().text("\"").value(brand).text("\"")
        };
        if let Some(status) = run_status(settings) {
            server = server.text(" (").value(status).text(")");
        }
        vec![
            ("Server".to_owned(), server),
            (
                "Packets".to_owned(),
                Fact::of(format!("{sent:.0}"))
                    .text(" tx, ")
                    .value(format!("{received:.0}"))
                    .text(" rx"),
            ),
        ]
    }

    /// `DebugEntrySimplePerformanceImpactors`. Melon has no texture
    /// filtering option: no `Filtering`. Its anti-aliasing stands there
    /// the same way, the method and then its level if it has one.
    fn impactor_facts(config: &melon_settings::options::Config) -> Vec<NamedFact> {
        let on_off = |on: bool| if on { "On" } else { "Off" };
        vec![
            (
                "OIT".to_owned(),
                Fact::of(on_off(
                    config.toggles.on(melon_settings::options::Toggle::Oit),
                )),
            ),
            (
                "Clouds".to_owned(),
                Fact::of(match config.clouds {
                    CloudStatus::Off => "Off",
                    CloudStatus::Fast => "Fast",
                    CloudStatus::Fancy => "Fancy",
                }),
            ),
            ("Biome Blend".to_owned(), Fact::of(config.biome_blend)),
            ("Anti-aliasing".to_owned(), {
                let method = Fact::of(config.anti_aliasing.debug_name());
                if config.anti_aliasing.levels().is_empty() {
                    method
                } else {
                    method
                        .text(" ")
                        .value(config.anti_aliasing_level.count())
                        .text("x")
                }
            }),
            // Melon's terrain is drawn with multi-draw-indirect always.
            ("Multi-draw".to_owned(), Fact::of(on_off(true))),
        ]
    }

    /// `DebugEntryChunkSourceStats`'s client side: the chunks against what
    /// `ClientChunkCache` would hold for the server's view distance, and
    /// the entities.
    fn client_chunk_facts(&self, frame: &DebugFrame<'_>) -> Vec<NamedFact> {
        let distance = self
            .level_settings
            .server_view_distance
            .unwrap_or(i32::from(frame.config.render_distance));
        // `ClientChunkCache.calculateStorageRange`.
        let side = (distance.max(2) + 3) * 2 + 1;
        vec![
            (
                "Client Chunks".to_owned(),
                Fact::of(self.level.chunk_count())
                    .text(" loaded (")
                    .value(side * side)
                    .text(" max)"),
            ),
            ("Client Entities".to_owned(), Fact::of(self.entities.len())),
        ]
    }

    /// What the F3 entries take from the game, each worked out only when its
    /// entry is on.
    pub(in crate::game) fn debug_extras(&self, frame: &DebugFrame<'_>) -> DebugExtras {
        let entries = self.debug.entries();
        let on = |entry: Entry| entries.is_enabled(entry);
        let mut extras = DebugExtras::default();
        if on(Entry::Tps) {
            extras.tps = self.tps_facts();
        }
        if on(Entry::SimplePerformanceImpactors) {
            extras.impactors = Self::impactor_facts(frame.config);
        }
        if on(Entry::ChunkSourceStats) {
            extras.chunk_source = self.client_chunk_facts(frame);
        }

        let feet = self.player.pos();
        let (bx, by, bz) = (
            feet.x.floor().saturating_as::<i32>(),
            feet.y.floor().saturating_as::<i32>(),
            feet.z.floor().saturating_as::<i32>(),
        );
        if on(Entry::PlayerSpeed) {
            extras.speed = Some(
                Fact::of(format!("{:.3}", self.player.velocity().length())).text(" blocks/tick"),
            );
        }
        self.targeted_extras(&on, &mut extras);
        if on(Entry::Biome)
            && let Some(biome) = self.level.biome(bx, by, bz)
        {
            extras.biome = Some(
                self.level_info
                    .biomes
                    .name(biome)
                    .map_or_else(|| format!("[unregistered {biome}]"), str::to_owned),
            );
        }
        if on(Entry::LightLevels) {
            let (block, sky) = self.level.light_at(bx, by, bz);
            extras.light = Some(
                Fact::of(block.max(sky))
                    .text(" (")
                    .value(sky)
                    .text(" sky, ")
                    .value(block)
                    .text(" block)"),
            );
        }
        if on(Entry::LightmapTexture) {
            extras.lightmap = self.debug_state.lightmap.as_ref().map(lightmap_texels);
        }
        if on(Entry::ChunkSectionStatus) {
            extras
                .section_grid
                .clone_from(&self.debug_state.section_grid);
        }
        self.server_extras(&on, &mut extras, [bx, by, bz]);
        if on(Entry::SoundMood) {
            let [used, streaming] = self.audio.channels;
            extras.sound_mood = vec![
                (
                    "Sounds".to_owned(),
                    Fact::of(used)
                        .text("/")
                        .value(melon_audio::stats::STATIC_CHANNELS)
                        .text(" static + ")
                        .value(streaming)
                        .text("/")
                        .value(melon_audio::stats::STREAMING_CHANNELS)
                        .text(" streaming"),
                ),
                (
                    "Mood".to_owned(),
                    Fact::of(format!("{:.2}", self.mood() * 100.0)).text("%"),
                ),
            ];
        }
        if on(Entry::SoundCache) {
            // Whole MiB, rounded up.
            let (buffers, bytes) = self.audio.cache;
            extras.sound_cache = Some(
                Fact::of(buffers)
                    .text(" buffers, ")
                    .value(bytes.div_ceil(1024 * 1024))
                    .text(" MiB"),
            );
        }
        extras
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn fluids_read_as_vanilla_names_them() {
        let water = Block::WATER.default_state.id.as_u16();
        assert_eq!(
            describe_fluid(water),
            (
                "minecraft:water".to_owned(),
                pairs(&[("level", "8"), ("source", "true")]),
                1
            )
        );
        let (name, properties, id) = describe_fluid(water + 3);
        assert_eq!((name.as_str(), id), ("minecraft:water", 1));
        assert_eq!(properties, pairs(&[("level", "5"), ("source", "false")]));
        let stone = Block::STONE.default_state.id.as_u16();
        assert_eq!(describe_fluid(stone).0, "minecraft:empty");
        let tags = tags_of(RegistryKey::Fluid, 1);
        assert!(tags.contains(&"#minecraft:water".to_owned()), "{tags:?}");
        assert_eq!(
            tags_of(RegistryKey::Fluid, 0),
            [] as [std::string::String; 0]
        );
    }

    #[test]
    fn booleans_are_green_and_red_and_tags_sorted() {
        let facts = state_facts(
            [1, -2, 3],
            "minecraft:furnace".to_owned(),
            pairs(&[("lit", "true"), ("open", "false"), ("facing", "north")]),
        );
        let names: Vec<&str> = facts.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Coordinates", "Type", "lit", "open", "facing"]);
        assert_eq!(facts[0].1.plain(), "1, -2, 3");
        assert_eq!(facts[1].1, Fact::of("minecraft:furnace"));
        assert_eq!(facts[2].1, Fact::new().colored("true", TRUE_GREEN));
        assert_eq!(facts[3].1, Fact::new().colored("false", FALSE_RED));
        assert_eq!(facts[4].1, Fact::of("north"));
        let tags = tags_of(RegistryKey::Block, Block::OAK_LOG.registry_id());
        assert!(tags.contains(&"#minecraft:logs".to_owned()), "{tags:?}");
        assert!(tags.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn a_state_reads_as_its_id_and_properties() {
        let (name, properties) = describe_state(Block::STONE.default_state.id.as_u16());
        assert_eq!(name, "minecraft:stone");
        assert_eq!(properties, []);
        let furnace = Block::FURNACE.default_state.id.as_u16();
        let (name, properties) = describe_state(furnace);
        assert_eq!(name, "minecraft:furnace");
        assert!(
            properties.iter().any(|(k, _)| k == "facing"),
            "{properties:?}"
        );
    }

    #[test]
    fn a_setblock_command_names_the_properties() {
        let command = setblock_command([1, 64, -2], Block::FURNACE.default_state.id.as_u16());
        assert!(
            command.starts_with("/setblock 1 64 -2 minecraft:furnace["),
            "{command}"
        );
        assert!(command.contains("facing=north"), "{command}");
        assert_eq!(
            setblock_command([0, 0, 0], Block::STONE.default_state.id.as_u16()),
            "/setblock 0 0 0 minecraft:stone"
        );
    }

    #[test]
    fn heightmaps_show_the_server_where_it_differs() {
        let facts: Vec<(String, String)> = heightmap_facts([70, 68, 64], Some([70, 69, 64]))
            .into_iter()
            .map(|(name, fact)| (name, fact.plain()))
            .collect();
        assert_eq!(
            facts,
            pairs(&[
                ("(WG) Surface", ""),
                ("Surface", "70"),
                ("(WG) Ocean Floor", ""),
                ("Ocean Floor", ""),
                ("Motion", "68 (client), 69 (server)"),
                ("Motion (w/o Leaves)", "64"),
            ])
        );
        assert_eq!(heightmap_facts([1, 2, 3], None)[4].1.plain(), "2");
    }

    #[test]
    fn the_lightmap_is_brightest_with_full_light() {
        let texels = lightmap_texels(&LightmapParams::overworld([1.0; 3], 0.0));
        let brightness = |t: u32| (t >> 16 & 0xFF) + (t >> 8 & 0xFF) + (t & 0xFF);
        // `[sky][block]`.
        assert!(brightness(texels[255]) > brightness(texels[0]));
        assert!(
            brightness(texels[15 * 16]) > brightness(texels[0]),
            "sky 15"
        );
        assert!(brightness(texels[15]) > brightness(texels[0]), "block 15");
        assert!(texels.iter().all(|t| t >> 24 == 0xFF));
    }
}
