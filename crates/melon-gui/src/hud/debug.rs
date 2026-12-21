//! The F3 debug overlay (vanilla `client/gui/components/DebugScreenOverlay`
//! and the `DebugEntry*` classes): each entry that is on (see
//! [`super::debug_entries`]) adds, in `Identifier` order, its lines and
//! `name: value` facts to the groups of [`super::debug_layout`], which fill
//! two columns as 26.4 lays them out.

use std::cell::{Cell, RefCell};

use super::debug_charts::{ChartPaint, DebugCharts};
use super::debug_entries::{DebugEntries, Entry};
use super::debug_layout::{
    Columns, Custom, Displayer, FALSE_RED, Fact, NamedFact, Paint, SectionGrid, groups,
};
use crate::text::font::Font;
use melon_base::gfx::DeviceInfo;
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::DrawList;
use melon_core::math::{section_coord, section_relative, wrap_degrees};

/// Everything the entries read off the running game, gathered only for
/// the entries that are on.
pub struct DebugContext<'a> {
    pub entries: &'a DebugEntries,
    /// `Minecraft.getFps()`: whole frames in the last second, not `1 / dt`.
    pub fps: u32,
    /// The framerate limit in force (`None`: unlimited).
    pub framerate_limit: Option<u32>,
    /// The swapchain's present mode, e.g. `fifo`.
    pub present_mode: &'static str,
    /// `VideoMode.refreshRateLabel` of the window's monitor.
    pub refresh_rate: Option<String>,
    /// Feet position (`Entity.getX/getY/getZ`), not the eye.
    pub position: glam::DVec3,
    pub yaw_degrees: f32,
    pub pitch_degrees: f32,
    /// `Window.getWidth()`/`getHeight()`, i.e. physical pixels.
    pub framebuffer: (u32, u32),
    /// `Window.getScreenWidth/Height` (logical) and `getPixelDensity`.
    pub window: (u32, u32, f64),
    pub device: &'a DeviceInfo,
    /// `Level.dimension().identifier()`, e.g. `minecraft:overworld`.
    pub dimension: &'a str,
    pub render: RenderStats,
    pub mesh: melon_world::level::MeshStats,
    /// Bytes of GPU mesh memory allocated and in use.
    pub mesh_memory: (u64, u64),
    /// `LevelExtractor.lastViewDistance`: the render distance in force.
    pub view_distance: u32,
    /// `ClientLevel.getServerSimulationDistance`, once the server said.
    pub simulation_distance: Option<i32>,
    /// The frame in short: CPU, GPU, the largest phases and passes, the waits.
    pub profile: Vec<String>,
    /// Every CPU phase (the game's `FrameProfiler::lines`).
    pub profile_detail: Vec<String>,
    /// The GPU's time per pass ([`melon_render::Renderer::gpu_profile`]).
    pub gpu_profile: Vec<String>,
    /// `Minecraft.getGpuUtilization`: the GPU's busy share of a frame, in
    /// percent; `None` without GPU timings.
    pub gpu_utilization: Option<f64>,
    /// The connection, sound, server and CPU per thread.
    pub subsystems: Vec<String>,
    /// Overworld day count and ticks into the day (`DebugEntryDayCount`).
    pub day: i64,
    pub day_time: i64,
    pub extras: DebugExtras,
    /// What F3's charts read.
    pub charts: super::debug_charts::ChartContext,
}

/// What the game works out itself, one field per entry; each is left
/// empty when its entry is off.
#[derive(Default)]
pub struct DebugExtras {
    /// `DebugEntryTps`: the server and the packets.
    pub tps: Vec<NamedFact>,
    /// `DebugEntrySimplePerformanceImpactors`.
    pub impactors: Vec<NamedFact>,
    /// `DebugEntryPlayerSpeed`.
    pub speed: Option<Fact>,
    /// `DebugEntryBiome`: the biome's id.
    pub biome: Option<String>,
    /// `DebugEntryLight`.
    pub light: Option<Fact>,
    /// `DebugEntryLightmapTexture`: ARGB, `[sky][block]`.
    pub lightmap: Option<Box<[u32; 256]>>,
    /// `DebugEntryChunkSourceStats`.
    pub chunk_source: Vec<NamedFact>,
    /// `DebugEntryChunkSectionStatus`.
    pub section_grid: Option<SectionGrid>,
    /// `DebugEntryHeightmap`: a fact per heightmap.
    pub heightmaps: Vec<NamedFact>,
    /// `DebugEntryLookingAt`: the block's state and tags, the fluid's.
    pub block: Vec<NamedFact>,
    pub block_tags: Vec<String>,
    pub fluid: Vec<NamedFact>,
    pub fluid_tags: Vec<String>,
    /// `DebugEntryLookingAtEntity` and its tags.
    pub entity: Vec<NamedFact>,
    pub entity_tags: Vec<String>,
    /// `DebugEntrySoundMood`: the channels and the mood.
    pub sound_mood: Vec<NamedFact>,
    /// `DebugEntrySoundCache`.
    pub sound_cache: Option<Fact>,
    /// The integrated server's: `DebugEntryLocalDifficulty`,
    /// `DebugEntrySpawnCounts`, `DebugEntryChunkGeneration`.
    pub local_difficulty: Option<Fact>,
    pub spawn_counts: Vec<NamedFact>,
    pub chunk_generation: Vec<NamedFact>,
    /// `DebugEntryPostEffects`: the chains the last frame ran.
    pub post_effects: Vec<String>,
}

/// What the culling let through this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct RenderStats {
    /// Non-empty 16³ sections drawn and meshed, like vanilla's `C:`.
    pub sections_drawn: usize,
    pub sections_total: usize,
    /// Terrain vertices and draw calls (Melon's own).
    pub vertices_drawn: usize,
    pub terrain_draws: usize,
    pub entities_drawn: usize,
    pub entities_total: usize,
    /// Live particles drawn and drawing nothing (emitters).
    pub particles: (usize, usize),
}

/// Each entry that is on, in `Identifier` order, then the help.
fn collect(context: &DebugContext<'_>, charts: (bool, bool, bool)) -> Displayer {
    let mut displayer = Displayer::default();
    for entry in context.entries.enabled() {
        add_entry(&mut displayer, entry, context);
    }
    let entries = context.entries;
    finish(
        &mut displayer,
        entries.overlay_visible().then(|| Help {
            charts,
            lightmap: entries.is_enabled(Entry::LightmapTexture),
            local_server: context.charts.local_server,
        }),
    );
    displayer
}

/// What F3's help says is shown.
struct Help {
    /// The profiler, FPS and network charts asked for.
    charts: (bool, bool, bool),
    lightmap: bool,
    local_server: bool,
}

/// The miscellaneous group last, then, with F3 open, the help: which
/// charts show, and how to choose the entries. Melon's debug keys are not
/// rebound.
fn finish(displayer: &mut Displayer, help: Option<Help>) {
    displayer.misc_last();
    let Some(help) = help else {
        return;
    };
    let chart = |key: u8, name: &str, on: bool| {
        format!(
            "[F3+{key}] {name} {}",
            if on { "visible" } else { "hidden" }
        )
    };
    let (profiler, fps, network) = help.charts;
    let (fps_name, network_name) = if help.local_server {
        ("fps + tps", "Ping")
    } else {
        ("fps", "Bandwidth + Ping")
    };
    displayer.lines(
        groups::HELP,
        [
            format!(
                "Debug charts: {}; {};",
                chart(1, "Profiler", profiler),
                chart(2, fps_name, fps)
            ),
            format!(
                "{}; {}",
                chart(3, network_name, network),
                chart(4, "Lightmap", help.lightmap)
            ),
            "To edit: press [F3+F6]".to_owned(),
        ],
    );
}

fn named(name: &str, fact: Fact) -> NamedFact {
    (name.to_owned(), fact)
}

#[allow(clippy::too_many_lines, reason = "one arm per entry")]
fn add_entry(displayer: &mut Displayer, entry: Entry, context: &DebugContext<'_>) {
    let extras = &context.extras;
    let render = &context.render;
    match entry {
        Entry::GameVersion => displayer.priority(game_version()),
        Entry::Fps => displayer.priority(fps_line(context)),
        Entry::Tps => displayer.facts(groups::MISC, extras.tps.iter().cloned()),
        Entry::Memory => displayer.facts(groups::MEMORY, memory(context)),
        Entry::DetailedMemory => displayer.facts(groups::MEMORY, detailed_memory()),
        Entry::SystemSpecs => system_specs(displayer, context),
        Entry::LookingAtBlockState => {
            displayer.facts(groups::LOOKING_AT_BLOCK, extras.block.iter().cloned());
        }
        Entry::LookingAtBlockTags => {
            displayer.lines(groups::LOOKING_AT_BLOCK, extras.block_tags.iter().cloned());
        }
        Entry::LookingAtFluidState => {
            displayer.facts(groups::LOOKING_AT_FLUID, extras.fluid.iter().cloned());
        }
        Entry::LookingAtFluidTags => {
            displayer.lines(groups::LOOKING_AT_FLUID, extras.fluid_tags.iter().cloned());
        }
        Entry::LookingAtEntity => {
            displayer.facts(groups::LOOKING_AT_ENTITY, extras.entity.iter().cloned());
        }
        Entry::LookingAtEntityTags => {
            displayer.lines(
                groups::LOOKING_AT_ENTITY,
                extras.entity_tags.iter().cloned(),
            );
        }
        // `LevelExtractor.sectionStatistics`. Melon culls always; it has no
        // pool of section buffers, but meshes on worker threads.
        Entry::ChunkRenderStats => {
            let group = groups::CHUNK_RENDERING;
            displayer.fact(
                group,
                "Chunk Sections",
                Fact::of(render.sections_drawn)
                    .text(" / ")
                    .value(render.sections_total),
            );
            displayer.fact(group, "View Distance", Fact::of(context.view_distance));
            displayer.fact(group, "Queued", Fact::of(context.mesh.waiting));
            displayer.fact(group, "Building", Fact::of(context.mesh.in_flight));
        }
        Entry::ChunkSectionStatus => {
            if let Some(grid) = &extras.section_grid {
                displayer.custom(groups::CHUNK_RENDERING, Custom::SectionGrid(grid.clone()));
            }
        }
        Entry::TerrainDraws => {
            let group = groups::CHUNK_RENDERING;
            displayer.fact(
                group,
                "Vertices",
                Fact::of(render.vertices_drawn / 1000).text("k"),
            );
            displayer.fact(group, "Draws", Fact::of(render.terrain_draws));
        }
        Entry::EntityRenderStats => {
            displayer.fact(
                groups::MISC,
                "Entities",
                Fact::of(render.entities_drawn)
                    .text(" / ")
                    .value(render.entities_total),
            );
            if let Some(distance) = context.simulation_distance {
                displayer.fact(groups::MISC, "Simulation Distance", Fact::of(distance));
            }
        }
        Entry::ParticleRenderStats => {
            let (drawn, hidden) = render.particles;
            displayer.fact(
                groups::PERFORMANCE_IMPACTORS,
                "Particles",
                Fact::of(drawn + hidden),
            );
        }
        Entry::ChunkSourceStats => {
            displayer.facts(
                groups::PERFORMANCE_IMPACTORS,
                extras.chunk_source.iter().cloned(),
            );
        }
        Entry::PlayerPosition => displayer.facts(
            groups::POSITION,
            position(
                context.position,
                (context.yaw_degrees, context.pitch_degrees),
                context.dimension,
            ),
        ),
        Entry::PlayerSectionPosition => {
            let pos = context.position.floor().as_ivec3();
            displayer.fact(
                groups::POSITION,
                "Section-Relative",
                Fact::of(format!(
                    "{:02} {:02} {:02}",
                    section_relative(pos.x),
                    section_relative(pos.y),
                    section_relative(pos.z)
                )),
            );
        }
        Entry::PlayerSpeed => {
            if let Some(speed) = &extras.speed {
                displayer.fact(groups::POSITION, "Speed", speed.clone());
            }
        }
        Entry::Biome => {
            if let Some(biome) = &extras.biome {
                displayer.fact(groups::POSITION, "Biome", Fact::of(biome));
            }
        }
        Entry::LightLevels => {
            if let Some(light) = &extras.light {
                displayer.fact(groups::MISC, "Light", light.clone());
            }
        }
        Entry::LightmapTexture => {
            if let Some(texels) = &extras.lightmap {
                displayer.custom(groups::LIGHT, Custom::Lightmap(texels.clone()));
            }
        }
        Entry::Heightmap => displayer.facts(groups::HEIGHTMAP, extras.heightmaps.iter().cloned()),
        Entry::DayCount => displayer.fact(groups::MISC, "Day", Fact::of(context.day)),
        Entry::LocalTime => displayer.fact(groups::MISC, "Local Time", Fact::of(context.day_time)),
        Entry::SoundMood => displayer.facts(groups::MISC, extras.sound_mood.iter().cloned()),
        Entry::SoundCache => {
            if let Some(cache) = &extras.sound_cache {
                displayer.fact(groups::MISC, "Sound Cache", cache.clone());
            }
        }
        Entry::GpuUtilization => {
            if let Some(percent) = context.gpu_utilization {
                let fact = if percent > 100.0 {
                    Fact::new().colored("100%", FALSE_RED)
                } else {
                    Fact::of(percent.round()).text("%")
                };
                displayer.fact(groups::MISC, "GPU Utilization", fact);
            }
        }
        Entry::SimplePerformanceImpactors => {
            displayer.facts(
                groups::PERFORMANCE_IMPACTORS,
                extras.impactors.iter().cloned(),
            );
        }
        Entry::FrameProfile => displayer.lines(groups::FRAME, context.profile.iter().cloned()),
        Entry::FrameProfileDetail => {
            displayer.lines(groups::CPU_PHASES, context.profile_detail.iter().cloned());
        }
        Entry::GpuPasses => {
            displayer.lines(groups::GPU_PASSES, context.gpu_profile.iter().cloned());
        }
        Entry::Subsystems => {
            displayer.lines(groups::SUBSYSTEMS, context.subsystems.iter().cloned());
        }
        Entry::ChunkGenerationStats => {
            displayer.facts(
                groups::CHUNK_GENERATION,
                extras.chunk_generation.iter().cloned(),
            );
        }
        Entry::LocalDifficulty => {
            if let Some(difficulty) = &extras.local_difficulty {
                displayer.fact(groups::MISC, "Local Difficulty", difficulty.clone());
            }
        }
        Entry::EntitySpawnCounts => {
            displayer.facts(groups::SPAWN_COUNTS, extras.spawn_counts.iter().cloned());
        }
        Entry::PostEffects => {
            if !extras.post_effects.is_empty() {
                displayer.fact(
                    groups::MISC,
                    "Post Effects",
                    Fact::of(extras.post_effects.join(", ")),
                );
            }
        }
        // Drawn into the world, or nothing Melon has.
        Entry::EntityHitboxes
        | Entry::ChunkBorders
        | Entry::ThreeDimensionalCrosshair
        | Entry::ChunkSectionPaths
        | Entry::ChunkSectionOctree
        | Entry::VisualizeWaterLevels
        | Entry::VisualizeHeightmap
        | Entry::VisualizeCollisionBoxes
        | Entry::VisualizeEntitySupportingBlocks
        | Entry::VisualizeBlockLightLevels
        | Entry::VisualizeSkyLightLevels
        | Entry::VisualizeSolidFaces
        | Entry::VisualizeChunksOnServer
        | Entry::VisualizeSkyLightSections
        | Entry::ChunkSectionVisibility
        | Entry::ChunkLoadStatus
        | Entry::EnvironmentAttribute
        | Entry::VisualizeEnvironmentAttribute => {}
    }
}

/// `DebugEntryVersion`: `Minecraft <version> (<launched>/<brand>)`.
fn game_version() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let minecraft = version.split_once("+mc").map_or("?", |(_, mc)| mc);
    format!("Minecraft {minecraft} (melon {version}/melon)")
}

/// `DebugEntryFps`: `%d fps T: %s%s @%sHz` - the framerate limit (`inf`
/// without one), the present mode and the monitor's refresh rate.
fn fps_line(context: &DebugContext<'_>) -> String {
    let limit = context
        .framerate_limit
        .map_or_else(|| "inf".to_owned(), |l| l.to_string());
    let mode = if context.present_mode.is_empty() {
        String::new()
    } else {
        format!(" ({})", context.present_mode)
    };
    let rate = context.refresh_rate.as_deref().unwrap_or("0");
    format!("{} fps T: {limit}{mode} @{rate}Hz", context.fps)
}

/// `VideoMode.refreshRateLabel`: whole hertz, else two decimals.
#[must_use]
pub fn refresh_rate_label(millihertz: u32) -> String {
    if millihertz.is_multiple_of(1000) {
        (millihertz / 1000).to_string()
    } else {
        format!("{:.2}", f64::from(millihertz) / 1000.0)
    }
}

/// `DebugEntryPosition`. Melon's server forces no chunks it would tell
/// of: no `Forced Chunks`.
fn position(pos: glam::DVec3, (yaw, pitch): (f32, f32), dimension: &str) -> Vec<NamedFact> {
    let (bx, by, bz) = (
        pos.x.floor().saturating_as::<i32>(),
        pos.y.floor().saturating_as::<i32>(),
        pos.z.floor().saturating_as::<i32>(),
    );
    let (cx, cz) = (section_coord(bx), section_coord(bz));
    let (direction, towards) = facing(yaw);
    vec![
        named(
            "XYZ",
            Fact::of(format!("{:.3}", pos.x))
                .text(" / ")
                .value(format!("{:.5}", pos.y))
                .text(" / ")
                .value(format!("{:.3}", pos.z)),
        ),
        named(
            "Block",
            Fact::of(bx).text(" ").value(by).text(" ").value(bz),
        ),
        named(
            "Chunk",
            Fact::of(cx)
                .text(" ")
                .value(section_coord(by))
                .text(" ")
                .value(cz)
                .text(" [")
                .value(cx & 31)
                .text(" ")
                .value(cz & 31)
                .text(" in ")
                .value(format!("r.{}.{}.mca", cx >> 5, cz >> 5))
                .text("]"),
        ),
        named(
            "Facing",
            Fact::of(direction)
                .text(" (")
                .value(towards)
                .text(") (")
                .value(format!("{:.1}", wrap_degrees(yaw)))
                .text(" / ")
                .value(format!("{:.1}", wrap_degrees(pitch)))
                .text(")"),
        ),
        named("Dimension", Fact::of(dimension)),
    ]
}

/// MiB, rounded down.
fn mib(bytes: u64) -> u64 {
    bytes / 1024 / 1024
}

/// `DebugEntryMemory`, in a Rust process's terms: what it holds in RAM,
/// the heap of the game and of the integrated server, and the GPU's mesh
/// memory.
fn memory(context: &DebugContext<'_>) -> Vec<NamedFact> {
    let (allocated, used) = context.mesh_memory;
    let mut facts = vec![named(
        "Used",
        match resident_set_bytes() {
            Some(bytes) => Fact::of(format!("{:03}", mib(bytes))).text("MiB (RSS)"),
            None => Fact::of("unknown"),
        },
    )];
    if let Some(heap) = melon_base::heap::usage() {
        facts.push(named("Heap", heap_fact(heap)));
    }
    facts.push(named(
        "Meshes",
        Fact::of(mib(used))
            .text("/")
            .value(mib(allocated))
            .text("MiB (GPU)"),
    ));
    facts
}

/// The heap the game and the integrated server hold; the server's is 0
/// on a remote server.
fn heap_fact(heap: melon_base::heap::HeapUse) -> Fact {
    Fact::of(format!("{:03}", mib(heap.client)))
        .text("MiB Melon, ")
        .value(format!("{:03}", mib(heap.server)))
        .text("MiB Pumpkin")
}

/// `DebugEntryDetailedMemory`'s JVM heap and non-heap pools, in a Rust
/// process's terms: what it holds in RAM now and at most, the private
/// memory it committed (the allocator's heap), and of what it holds, how
/// much is its own (anonymous) and how much mapped files (code, libraries).
fn detailed_memory() -> Vec<NamedFact> {
    let Some(m) = melon_base::platform::memory_details() else {
        return vec![named("Process", Fact::of("unknown"))];
    };
    let at = |bytes: u64| format!("{:03}", mib(bytes));
    let mut process = Fact::new()
        .text("u=")
        .value(at(m.resident))
        .text("MiB p=")
        .value(at(m.peak_resident))
        .text("MiB c=")
        .value(at(m.committed))
        .text("MiB");
    if let Some(reserved) = m.reserved {
        process = process.text(" r=").value(at(reserved)).text("MiB");
    }
    let mut facts = vec![named("Process", process)];
    if let (Some(anonymous), Some(file)) = (m.anonymous, m.file) {
        facts.push(named(
            "Resident",
            Fact::new()
                .text("anon=")
                .value(at(anonymous))
                .text("MiB file=")
                .value(at(file))
                .text("MiB swap=")
                .value(at(m.swapped.unwrap_or(0)))
                .text("MiB"),
        ));
    }
    facts
}

/// `DebugEntrySystemSpecs`: Rust in place of Java.
fn system_specs(displayer: &mut Displayer, context: &DebugContext<'_>) {
    let group = groups::SYSTEM_SPECS;
    let device = context.device;
    let (width, height, density) = context.window;
    displayer.fact(group, "Rust", Fact::of(env!("MELON_RUSTC")));
    displayer.fact(group, "CPU", Fact::of(cpu_name()));
    displayer.fact(
        group,
        "Display",
        Fact::of(context.framebuffer.0)
            .text("x")
            .value(context.framebuffer.1)
            .text(" (")
            .value(&device.vendor)
            .text(")"),
    );
    displayer.fact(
        group,
        "Window",
        Fact::of(width)
            .text("x")
            .value(height)
            .text(" (")
            .value(format!("{density:.2}"))
            .text("x pixel density)"),
    );
    displayer.lines(
        group,
        [
            format!("{}{}", device.name, device.type_suffix),
            format!("{} {}", device.backend, device.driver),
        ],
    );
}

/// Toggled by F3 (`DebugScreenEntryList.toggleDebugOverlay`), holding which
/// entries are on: shared with the F3 + F6 screen, as vanilla's
/// `Minecraft.debugEntries` is one for the game.
#[derive(Default)]
pub struct DebugOverlay {
    entries: SharedEntries,
    /// `leftColumn`, `rightColumn`: which group went where last frame.
    columns: RefCell<Columns>,
    /// `lastDebugEntriesVersion`.
    version: Cell<Option<u64>>,
    charts: DebugCharts,
}

/// The entries the overlay and its options screen both see.
pub(crate) type SharedEntries = std::rc::Rc<std::cell::RefCell<DebugEntries>>;

impl DebugOverlay {
    #[must_use]
    pub fn new(entries: DebugEntries) -> Self {
        Self {
            entries: std::rc::Rc::new(std::cell::RefCell::new(entries)),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn entries(&self) -> std::cell::Ref<'_, DebugEntries> {
        self.entries.borrow()
    }

    #[must_use]
    pub fn entries_mut(&self) -> std::cell::RefMut<'_, DebugEntries> {
        self.entries.borrow_mut()
    }

    /// For the F3 + F6 screen.
    #[must_use]
    pub fn shared(&self) -> SharedEntries {
        std::rc::Rc::clone(&self.entries)
    }

    #[must_use]
    pub fn charts(&self) -> &DebugCharts {
        &self.charts
    }

    pub fn charts_mut(&mut self) -> &mut DebugCharts {
        &mut self.charts
    }

    /// F3 + 1: `toggleProfilerChart`, opening F3 for it.
    pub fn toggle_profiler_chart(&mut self) {
        let open = self.charts.toggle_profiler(self.visible());
        self.open_if(open);
    }

    /// F3 + 2: `toggleFpsCharts`.
    pub fn toggle_fps_charts(&mut self) {
        let open = self.charts.toggle_fps(self.visible());
        self.open_if(open);
    }

    /// F3 + 3: `toggleNetworkCharts`.
    pub fn toggle_network_charts(&mut self) {
        let open = self.charts.toggle_network(self.visible());
        self.open_if(open);
    }

    fn open_if(&mut self, open: bool) {
        if open {
            self.set_visible(true);
        }
    }

    /// `showProfilerChart`, `showFpsCharts`, `showNetworkCharts`: asked
    /// for, and F3 open.
    #[must_use]
    pub fn shown_charts(&self) -> (bool, bool, bool) {
        let open = self.visible();
        let (profiler, fps, network) = self.charts.asked();
        (open && profiler, open && fps, open && network)
    }

    pub fn toggle(&mut self) {
        self.entries.borrow_mut().toggle_overlay();
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.entries.borrow_mut().set_overlay_visible(visible);
    }

    /// F3 is open.
    #[must_use]
    pub fn visible(&self) -> bool {
        self.entries.borrow().overlay_visible()
    }

    /// `DebugScreenOverlay.showDebugScreen`: F3 is open or an entry is
    /// always on, and the HUD is not hidden (unless a screen is open).
    #[must_use]
    pub fn shown(&self, hud_hidden: bool, screen_open: bool) -> bool {
        self.entries.borrow().shows_anything() && (!hud_hidden || screen_open)
    }

    /// `clearColumnCache`: for the frames it is not drawn.
    pub fn forget_columns(&self) {
        self.columns.borrow_mut().clear();
    }

    /// `extractRenderState` on a GUI screen `width` × `height`: the groups
    /// laid out in their columns, then drawn.
    /// TODO(perf): ~5% of the render thread while F3 is open (the bench
    /// shows it): every line laid out anew each frame. Lay out only the lines
    /// whose text changed.
    #[allow(clippy::too_many_arguments, reason = "the GUI's drawing kit")]
    pub fn draw(
        &self,
        draw_list: &mut DrawList,
        font: &Font,
        font_textures: &[TextureId],
        white: TextureId,
        context: &DebugContext<'_>,
        (width, height): (f32, f32),
    ) {
        let mut columns = self.columns.borrow_mut();
        let version = context.entries.version();
        if self.version.replace(Some(version)) != Some(version) {
            columns.clear();
        }
        let placed = columns.layout(collect(context, self.charts.asked()), height);
        Paint {
            draw_list,
            font,
            font_textures,
            white,
        }
        .draw(&placed, width);
        if context.entries.overlay_visible() {
            let mut paint = ChartPaint {
                draw_list,
                font,
                font_textures,
                white,
            };
            self.charts
                .draw(&mut paint, &context.charts, (width, height));
        }
    }
}

/// `Entity.getDirection()` (the horizontal facing yaw rounds to) plus
/// `DebugEntryPosition`'s words for it.
fn facing(yaw_degrees: f32) -> (&'static str, &'static str) {
    match ((yaw_degrees / 90.0 + 0.5).floor().saturating_as::<i32>()) & 3 {
        0 => ("south", "Towards positive Z"),
        1 => ("west", "Towards negative X"),
        2 => ("north", "Towards negative Z"),
        _ => ("east", "Towards positive X"),
    }
}

use melon_base::platform::resident_set_bytes;
use miraculix::cast::Cast;

/// `GLX._getCpuInfo()`'s equivalent. Read once, like vanilla: the overlay
/// asks every frame.
fn cpu_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| melon_base::platform::cpu_name().unwrap_or_else(|| "unknown".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_rates_read_as_vanilla_writes_them() {
        assert_eq!(refresh_rate_label(144_000), "144");
        assert_eq!(refresh_rate_label(59_940), "59.94");
    }

    #[test]
    fn the_heap_fact_names_both_sides() {
        let heap = melon_base::heap::HeapUse {
            client: 412 << 20,
            server: 37 << 20,
        };
        assert_eq!(heap_fact(heap).plain(), "412MiB Melon, 037MiB Pumpkin");
    }

    #[test]
    fn the_position_reads_as_vanilla_writes_it() {
        let facts: Vec<(String, String)> = position(
            glam::DVec3::new(-0.5, 64.0, 17.25),
            (0.0, 0.0),
            "minecraft:overworld",
        )
        .into_iter()
        .map(|(name, fact)| (name, fact.plain()))
        .collect();
        let expect = [
            ("XYZ", "-0.500 / 64.00000 / 17.250"),
            ("Block", "-1 64 17"),
            ("Chunk", "-1 4 1 [31 1 in r.-1.0.mca]"),
            ("Facing", "south (Towards positive Z) (0.0 / 0.0)"),
            ("Dimension", "minecraft:overworld"),
        ];
        assert_eq!(facts.len(), expect.len());
        for ((name, fact), (want_name, want)) in facts.iter().zip(expect) {
            assert_eq!((name.as_str(), fact.as_str()), (want_name, want));
        }
    }

    #[test]
    fn the_help_comes_after_the_rest() {
        let mut displayer = Displayer::default();
        displayer.fact(groups::MISC, "Day", Fact::of(1));
        displayer.line(groups::FRAME, "frame");
        let help = Help {
            charts: (false, true, false),
            lightmap: false,
            local_server: true,
        };
        finish(&mut displayer, Some(help));
        assert_eq!(displayer.group_ids(), ["melon:frame", "misc", "help"]);
        let mut shut = Displayer::default();
        finish(&mut shut, None);
        assert_eq!(shut.group_ids(), [] as [&str; 0]);
    }
}
