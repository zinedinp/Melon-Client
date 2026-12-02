//! Headless timing of the client's per-chunk and per-frame CPU work on real

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use melon_net::singleplayer::{self, server};
use melon_net::{Identity, Session, WorldEvent};
use melon_world::block_models::BlockModels;
use melon_world::block_tint::TintSettings;
use melon_world::chunk::Chunk;
use melon_world::culling::occlusion::{self, SectionState};
use melon_world::culling::visgraph::VisibilitySet;
use melon_world::fluid::FluidSprites;
use melon_world::terrain::{self, MeshContext, Neighborhood};
use miraculix::cast::Cast;

/// The chunks received, by column.
type Chunks = HashMap<(i32, i32), Chunk>;

fn main() -> anyhow::Result<()> {
    melon_base::platform::drop_cargo_stack();
    let dir = std::env::args().nth(1).expect("save dir");
    let assets = melon_assets::assets::Assets::discover()?;

    let clock = Instant::now();
    let (models, _atlas) = BlockModels::bake(assets.root(), Vec::new(), 16384);
    println!("BlockModels::bake: {:?}", clock.elapsed());
    let fluids = fluid_sprites(&models);
    bake_icons(&assets);
    let (server, mut session) = start_world(dir)?;
    let chunks = receive_chunks(&mut session)?;
    let uniform = block_state_memory(&chunks);

    let plains_tints = tint_settings(&session.info, melon_settings::options::BIOME_BLEND_DEFAULT);
    let context = MeshContext {
        smooth_lighting: true,
        cutout_leaves: true,
        compact_translucent: false,
        models: &models,
        fluids: &fluids,
        min_y: -64,
        cardinal: [1.0; 6],
        tints: &plains_tints,
        pack_blocks: None,
    };
    let (totals, visibility) = mesh_all(&chunks, &context);
    decode_kernels(&chunks, &models, uniform);
    flat_light(&chunks, &context);
    tints(&chunks, &models, &session.info);
    println!(
        "vertices: solid={} cutout={} translucent={} max/chunk={} gpu={:.1} MiB",
        totals.solid,
        totals.cutout,
        totals.translucent,
        totals.max,
        totals.gpu_bytes.nearest_as::<f64>() / (1024.0 * 1024.0)
    );
    quads_by_block(&chunks, &models);
    occlusion_walk(&visibility);

    drop(session);
    drop(server);
    Ok(())
}

/// The fluids' sprites in the baked atlas.
fn fluid_sprites(models: &BlockModels) -> FluidSprites {
    let sprite = |id: &str| models.sprite(id).unwrap_or([0.0; 4]);
    FluidSprites {
        water_still: sprite(FluidSprites::TEXTURES[0]),
        water_flow: sprite(FluidSprites::TEXTURES[1]),
        water_overlay: sprite(FluidSprites::TEXTURES[2]),
        lava_still: sprite(FluidSprites::TEXTURES[3]),
        lava_flow: sprite(FluidSprites::TEXTURES[4]),
    }
}

/// Bakes the first 300 items' icons of the search tab, one at a time.
fn bake_icons(assets: &melon_assets::assets::Assets) {
    let tabs = &*melon_world::creative_tabs::TABS;
    let search = tabs
        .iter()
        .find(|t| t.kind == melon_world::creative_tabs::TabType::Search)
        .unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut icon_times = Vec::new();
    for stack in search
        .items
        .iter()
        .filter(|s| seen.insert(s.item.id))
        .take(300)
    {
        let clock = Instant::now();
        std::hint::black_box(melon_gui::hud::item_icon::bake(
            assets.root(),
            stack.item.registry_key,
        ));
        icon_times.push(clock.elapsed());
    }
    icon_times.sort();
    let sum: Duration = icon_times.iter().sum();
    println!(
        "icon bake: n={} avg={:?} median={:?} max={:?} total={:?}",
        icon_times.len(),
        sum / icon_times.len().wrapping_as::<u32>(),
        icon_times[icon_times.len() / 2],
        icon_times[icon_times.len() - 1],
        sum
    );
}

/// The integrated server on the save in `dir`, and "Perf" joined to it.
fn start_world(dir: String) -> anyhow::Result<(server::IntegratedServer, Session)> {
    let clock = Instant::now();
    let (server, pipe) = server::start(server::Options {
        save_path: dir.into(),
        game_dir: PathBuf::from("."),
        settings: singleplayer::WorldSettings {
            name: "perf".into(),
            seed: "12345".into(),
            ..Default::default()
        },
        view_distance: 8,
        simulation_distance: 8,
        host: melon_net::singleplayer::server::Host {
            uuid: Identity::Offline {
                username: "Perf".into(),
            }
            .uuid(),
            name: "Perf".into(),
            online: false,
        },
    })?;
    let session = melon_net::join_stream(
        pipe,
        &Identity::Offline {
            username: "Perf".into(),
        },
        &melon_net::ClientInfo::default(),
        Box::new(|| {}),
    )?;
    println!("server start + join: {:?}", clock.elapsed());
    Ok((server, session))
}

/// The chunks the server sends within 90 seconds, up to 17 x 17.
fn receive_chunks(session: &mut Session) -> anyhow::Result<Chunks> {
    let clock = Instant::now();
    let mut chunks: Chunks = HashMap::new();
    let mut events = 0usize;
    while clock.elapsed() < Duration::from_secs(90) && chunks.len() < 289 {
        for event in session.poll() {
            events += 1;
            if let WorldEvent::ChunkLoaded(c) = event {
                chunks.insert((c.x, c.z), c);
            }
        }
        if let Some(e) = session.ended() {
            anyhow::bail!("ended: {e}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    println!(
        "received {} chunks ({events} events) in {:?}",
        chunks.len(),
        clock.elapsed()
    );
    Ok(chunks)
}

/// Prints what the block states take; the uniform sections' count.
fn block_state_memory(chunks: &Chunks) -> usize {
    let (mut sections, mut uniform, mut heap) = (0usize, 0usize, 0usize);
    for chunk in chunks.values() {
        for section in &chunk.sections {
            sections += 1;
            uniform += usize::from(section.uniform().is_some());
            heap += section.heap_bytes();
        }
    }
    println!(
        "block states: {sections} sections, {uniform} uniform, {:.1} MiB (flat: {:.1} MiB)",
        heap.nearest_as::<f64>() / 1_048_576.0,
        (sections * 8192).nearest_as::<f64>() / 1_048_576.0
    );
    uniform
}

/// The tints of the joined world's biomes, blended over `blend`.
fn tint_settings(info: &melon_net::JoinInfo, blend: u8) -> TintSettings {
    TintSettings::new(
        &info.biomes,
        melon_world::colormap::ColorMaps::cached(),
        blend,
        std::env::var_os("MELON_PERF_NO_ZOOM")
            .is_none()
            .then_some(info.hashed_seed),
    )
}

/// `chunk` (at `key`) with its eight neighbours that `chunks` has.
fn neighborhood<'a>(chunks: &'a Chunks, key: (i32, i32), chunk: &'a Chunk) -> Neighborhood<'a> {
    let mut neighbors = Neighborhood::alone(chunk);
    for dz in -1..=1 {
        for dx in -1..=1 {
            if (dx, dz) != (0, 0) {
                neighbors.chunks[((dx + 1) + (dz + 1) * 3).wrapping_as::<usize>()] =
                    chunks.get(&(key.0 + dx, key.1 + dz));
            }
        }
    }
    neighbors
}

/// Prints the count, mean, median, slowest and sum of `v`, sorted.
fn stats(name: &str, v: &mut [Duration]) {
    v.sort();
    let sum: Duration = v.iter().sum();
    println!(
        "{name}: n={} avg={:?} median={:?} max={:?} total={:?}",
        v.len(),
        sum / v.len().max(1).wrapping_as::<u32>(),
        v[v.len() / 2],
        v[v.len() - 1],
        sum
    );
}

/// What the meshes of every chunk add up to.
#[derive(Default)]
struct MeshTotals {
    solid: usize,
    cutout: usize,
    translucent: usize,
    /// The most vertices in one chunk.
    max: usize,
    gpu_bytes: usize,
}

/// Meshes every chunk, with its visibility graph and the block entity scan
/// timed apart; the totals and the sections' visibility.
fn mesh_all(
    chunks: &Chunks,
    context: &MeshContext,
) -> (MeshTotals, HashMap<(i32, i32), Vec<VisibilitySet>>) {
    let mut times = Vec::new();
    let mut vis_times = Vec::new();
    let mut scan_times = Vec::new();
    let mut totals = MeshTotals::default();
    let mut visibility: HashMap<(i32, i32), Vec<VisibilitySet>> = HashMap::new();
    for (&key, chunk) in chunks {
        let neighbors = neighborhood(chunks, key, chunk);
        let clock = Instant::now();
        let mesh = terrain::mesh_chunk(&neighbors, context);
        times.push(clock.elapsed());
        let clock = Instant::now();
        let v = terrain::section_visibility(chunk);
        vis_times.push(clock.elapsed());
        visibility.insert(key, v);
        let clock = Instant::now();
        let mut found = 0;
        let kinds = &*melon_world::block_entity::KIND_STATES;
        for section in &chunk.sections {
            for id in section.iter() {
                if kinds.contains(id) {
                    found += 1;
                }
            }
        }
        std::hint::black_box(found);
        scan_times.push(clock.elapsed());
        let [solid, cutout, translucent] = mesh.iter().fold([0; 3], |sum, section| {
            let counts = section.vertex_counts();
            std::array::from_fn(|i| sum[i] + counts[i])
        });
        totals.solid += solid;
        totals.cutout += cutout;
        totals.translucent += translucent;
        totals.max = totals.max.max(solid + cutout + translucent);
        totals.gpu_bytes += mesh
            .iter()
            .map(melon_world::terrain::SectionMesh::bytes)
            .sum::<usize>();
    }
    stats("mesh_chunk", &mut times);
    stats("section_visibility", &mut vis_times);
    stats("ChunkScan (connection thread)", &mut scan_times);
    (totals, visibility)
}

/// The section decode kernels alone, on the byte tier `MELON_SIMD` caps, and
/// the visibility graph alone.
fn decode_kernels(chunks: &Chunks, models: &BlockModels, uniform: usize) {
    let sections: Vec<_> = chunks.values().flat_map(|c| &c.sections).collect();
    let packed: Vec<_> = sections
        .iter()
        .filter(|s| s.packed_bits().is_some())
        .collect();
    let mut by_bits = [0usize; 9];
    for s in &packed {
        by_bits[usize::from(s.packed_bits().unwrap())] += 1;
    }
    let flat = sections.len() - packed.len() - uniform;
    println!(
        "byte tier {}: packed sections by bits 1={} 2={} 4={} 8={}, flat={flat}",
        melon_core::math::simd::byte_tier().name(),
        by_bits[1],
        by_bits[2],
        by_bits[4],
        by_bits[8],
    );
    let reps = 50u32;
    let per = |start: Instant| start.elapsed() / (reps * packed.len().wrapping_as::<u32>());
    let mut blocks = Box::new([0u16; melon_world::section::BLOCKS_PER_SECTION]);
    let clock = Instant::now();
    for _ in 0..reps {
        for s in &packed {
            s.copy_to(&mut blocks);
            std::hint::black_box(&blocks);
        }
    }
    let decode = per(clock);
    let clock = Instant::now();
    for _ in 0..reps {
        for s in &packed {
            std::hint::black_box(s.flag_rows::<3>(|id| {
                let f = models.mesh_flags(id);
                u8::from(f.solid()) | u8::from(f.draws()) << 1 | u8::from(f.buried_hidden()) << 2
            }));
        }
    }
    let rows = per(clock);
    println!("per packed section: copy_to={decode:?} flag_rows::<3>={rows:?}");

    // Where meshing goes: the visibility graph alone.
    let solids: Vec<[u16; 256]> = packed
        .iter()
        .map(|s| s.flag_rows::<1>(|id| u8::from(models.mesh_flags(id).solid()))[0])
        .collect();
    let clock = Instant::now();
    for _ in 0..reps {
        for solid in &solids {
            std::hint::black_box(melon_world::culling::visgraph::compute_rows(solid));
        }
    }
    println!(
        "per packed section: visgraph::compute_rows={:?}",
        per(clock)
    );
}

/// Meshing again with flat light, against the smooth `mesh_chunk`.
fn flat_light(chunks: &Chunks, context: &MeshContext) {
    let flat_context = MeshContext {
        smooth_lighting: false,
        cutout_leaves: true,
        compact_translucent: false,
        ..*context
    };
    let mut flat_times = Vec::new();
    for (&key, chunk) in chunks {
        let neighbors = neighborhood(chunks, key, chunk);
        let clock = Instant::now();
        std::hint::black_box(terrain::mesh_chunk(&neighbors, &flat_context));
        flat_times.push(clock.elapsed());
    }
    stats("mesh_chunk (flat light)", &mut flat_times);
}

/// Tints alone: one sampler per section, one lookup per tinted quad.
fn tints(chunks: &Chunks, models: &BlockModels, info: &melon_net::JoinInfo) {
    let mut tinted = Vec::new();
    for (&key, chunk) in chunks {
        let neighbors = neighborhood(chunks, key, chunk);
        tinted.push((neighbors, tint_lookups(chunk, models)));
    }
    let quads: usize = tinted.iter().flat_map(|c| &c.1).map(Vec::len).sum();
    for blend in [0u8, 2, 7] {
        let settings = tint_settings(info, blend);
        let mut tint_times = Vec::new();
        for (n, by_section) in &tinted {
            let clock = Instant::now();
            for lookups in by_section {
                let mut sampler = settings.sampler(|qx, qy, qz| n.biome_at(qx * 4, qy * 4, qz * 4));
                for &(kind, pos) in lookups {
                    std::hint::black_box(sampler.color(kind, pos));
                }
            }
            tint_times.push(clock.elapsed());
        }
        stats(
            &format!("tints per chunk (blend {blend}, {quads} quads)"),
            &mut tint_times,
        );
    }
}

/// Each section's tinted quads of `chunk`: their tint and block position.
fn tint_lookups(
    chunk: &Chunk,
    models: &BlockModels,
) -> Vec<Vec<(melon_world::block_tint::TintKind, [i32; 3])>> {
    let mut by_section = Vec::new();
    for (s, section) in chunk.sections.iter().enumerate() {
        let mut lookups = Vec::new();
        for i in 0..4096usize {
            let id = section.get(i);
            let (x, y, z) = (
                (i & 15).wrapping_as::<i32>(),
                (i >> 8).wrapping_as::<i32>(),
                ((i >> 4) & 15).wrapping_as::<i32>(),
            );
            let pos = [
                chunk.x * 16 + x,
                -64 + s.wrapping_as::<i32>() * 16 + y,
                chunk.z * 16 + z,
            ];
            models.quads_at(id, pos, |quads| {
                for quad in quads {
                    if quad.tint != melon_world::block_tint::TintKind::None {
                        lookups.push((quad.tint, pos));
                    }
                }
            });
        }
        if !lookups.is_empty() {
            by_section.push(lookups);
        }
    }
    by_section
}

/// The block states with the most quads that aren't culled, and how many
/// quads have no cullface.
fn quads_by_block(chunks: &Chunks, models: &BlockModels) {
    let mut by_block: HashMap<u16, usize> = HashMap::new();
    let mut nocull = 0usize;
    for (&key, chunk) in chunks {
        let neighbors = neighborhood(chunks, key, chunk);
        for (s, section) in chunk.sections.iter().enumerate() {
            for i in 0..4096usize {
                let id = section.get(i);
                let (x, y, z) = (
                    (i & 15).wrapping_as::<i32>(),
                    (i >> 8).wrapping_as::<i32>(),
                    ((i >> 4) & 15).wrapping_as::<i32>(),
                );
                let pos = [
                    chunk.x * 16 + x,
                    s.wrapping_as::<i32>() * 16 + y,
                    chunk.z * 16 + z,
                ];
                models.quads_at(id, pos, |quads| {
                    for quad in quads {
                        let hidden = quad.cullface.is_some_and(|side| {
                            let [dx, dy, dz] = side.step();
                            neighbors
                                .block(s, x + dx, y + dy, z + dz)
                                .is_some_and(melon_world::block::state_flags::is_solid)
                        });
                        if !hidden {
                            *by_block.entry(id).or_default() += 1;
                            if quad.cullface.is_none() {
                                nocull += 1;
                            }
                        }
                    }
                });
            }
        }
    }
    let mut top: Vec<_> = by_block.into_iter().collect();
    top.sort_by_key(|e| std::cmp::Reverse(e.1));
    let total: usize = top.iter().map(|e| e.1).sum();
    println!("quads total={total} without cullface={nocull}");
    for (id, n) in top.iter().take(15) {
        let name = pumpkin_data::BlockStateId::new(*id)
            .map(|s| pumpkin_data::Block::from_state_id(s).name);
        println!(
            "  {:>8} {:5.1}%  state {id} {:?}",
            n,
            (*n).nearest_as::<f64>() * 100.0 / total.nearest_as::<f64>(),
            name
        );
    }
}

/// The occlusion walk over `visibility`, 20 times.
fn occlusion_walk(visibility: &HashMap<(i32, i32), Vec<VisibilitySet>>) {
    let height = 24;
    let mut walk_times = Vec::new();
    for _ in 0..20 {
        let clock = Instant::now();
        let mask = occlusion::walk((0, 4, 0), height, 8, None, |(x, y, z)| {
            match visibility.get(&(x, z)) {
                None => SectionState::Missing,
                Some(v) => SectionState::Loaded(
                    v.get(y.wrapping_as::<usize>())
                        .copied()
                        .unwrap_or(VisibilitySet::ALL),
                ),
            }
        });
        std::hint::black_box(&mask);
        walk_times.push(clock.elapsed());
    }
    stats("occlusion::walk (r=8)", &mut walk_times);
}
