//! Headless Vulkan check.

use crate::{cull::indirect, pipeline};
use ash::vk;
use majestix_core::desc::{Memory, TextureUsage};
use majestix_vk::Vulkan as Vk;
use melon_base::gfx::vulkan::api;
use melon_base::gfx::vulkan::check::{
    Gpu, assert_clean, assert_clean_at, host_read, messages, serial, validated_instance,
};
use miraculix::cast::Cast;
use numerobis::vulkan::ApiVersion;

/// The depth format by Vulkan's name: numerobis's first candidate shaders
/// can also sample, else the first the device attaches.
fn find_depth_format(device: &majestix_vk::Device) -> anyhow::Result<vk::Format> {
    use numerobis::vulkan::format::{self, Depth};
    let optimal = |raw: u32| {
        let format = vk::Format::from_raw(raw.wrapping_as::<i32>());
        device
            .format_properties(format)
            .optimal_tiling_features
            .as_raw()
    };
    let sampled = Depth {
        stencil: false,
        sampled: true,
    };
    format::depth(sampled, optimal)
        .or_else(|| format::depth(Depth::default(), optimal))
        .map(|raw| vk::Format::from_raw(raw.wrapping_as::<i32>()))
        .ok_or_else(|| anyhow::anyhow!("no supported depth buffer format"))
}

/// Melon's shaders as SPIR-V, as this crate's build compiled them for the
/// tests.
mod spirv {
    use crate::shaders::Shader;

    /// `shader`'s SPIR-V.
    pub(super) fn code(
        _: &majestix_vk::Device,
        shader: Shader,
    ) -> &'static majestix_vk::Spirv<'static> {
        crate::by_shader!(
            shader,
            majestix_vk::Spirv<'static>,
            melon_base::built_shader
        )
    }
}

/// A sampler taking the nearest texel, clamped to the edge.
fn nearest_sampler(layer: &majestix_vk::Device) -> majestix_vk::Sampler {
    melon_base::gfx::vulkan::create_sampler(
        layer,
        vk::Filter::NEAREST,
        false,
        vk::SamplerAddressMode::CLAMP_TO_EDGE,
    )
    .expect("sampler")
}

/// `bytes` as little-endian `u32`s.
fn le_words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

/// The viewport and scissor over all of `extent`.
fn full_view(ip: &mut majestix_vk::InPass<'_, '_>, extent: vk::Extent2D) {
    ip.set_viewport(
        0,
        &[vk::Viewport {
            x: 0.0,
            y: 0.0,
            width: extent.width.nearest_as::<f32>(),
            height: extent.height.nearest_as::<f32>(),
            min_depth: 0.0,
            max_depth: 1.0,
        }],
    );
    ip.set_scissor(
        0,
        &[vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        }],
    );
}

/// A compute pipeline of `spirv` over one set of `bindings`, with `push`
/// bytes of push constants (none at 0): its set layout, layout and pipeline.
fn compute_pipeline(
    layer: &majestix_vk::Device,
    bindings: &[vk::DescriptorType],
    push: u32,
    spirv: &majestix_vk::Spirv<'_>,
) -> (
    majestix_vk::DescriptorSetLayout,
    majestix_vk::PipelineLayout,
    majestix_vk::Pipeline,
) {
    let bindings: Vec<majestix_vk::Binding> = (0..)
        .zip(bindings)
        .map(|(binding, &ty)| majestix_vk::Binding {
            binding,
            ty,
            count: 1,
            stages: vk::ShaderStageFlags::COMPUTE,
        })
        .collect();
    let set_layout = layer
        .create_descriptor_set_layout(&bindings)
        .expect("layout");
    let range = [vk::PushConstantRange {
        stage_flags: vk::ShaderStageFlags::COMPUTE,
        offset: 0,
        size: push,
    }];
    let ranges: &[vk::PushConstantRange] = if push == 0 { &[] } else { &range };
    let pipeline_layout = layer
        .create_pipeline_layout(&[set_layout], ranges)
        .expect("pipeline layout");
    let module = layer.create_shader(spirv).expect("module");
    let pipeline = layer
        .create_compute_pipeline(pipeline_layout, majestix_vk::Shader::main(module), None)
        .expect("pipeline");
    (set_layout, pipeline_layout, pipeline)
}

#[test]
fn validation_layers_accept_every_pipeline() {
    every_pipeline_passes_validation(None);
}

/// The same on a Vulkan 1.0 instance: the shaders' SPIR-V and the device's
/// bare 1.0 features are valid there too.
#[test]
fn validation_layers_accept_every_pipeline_on_vulkan_1_0() {
    every_pipeline_passes_validation(Some(ApiVersion::V1_0));
}

fn every_pipeline_passes_validation(version: Option<ApiVersion>) {
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::at(version).expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    let depth = find_depth_format(&layer).expect("depth format");
    let color = vk::Format::B8G8R8A8_UNORM;
    let scene = melon_base::gfx::vulkan::pipeline::formats(color, Some(depth)).expect("formats");
    let flat = melon_base::gfx::vulkan::pipeline::formats(color, None).expect("formats");
    let mut passes_built = screen_pipelines(&layer, scene, flat);
    passes_built.extend(world_pipelines(&layer, scene, flat));
    ui_pipelines(&layer, scene);

    layer.wait_idle().expect("idle after pipelines");
    drop(passes_built);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// The sky's, the sky occluder's, the blits' and the blur's pipelines.
fn screen_pipelines(
    layer: &majestix_vk::Device,
    scene: pipeline::Formats,
    flat: pipeline::Formats,
) -> Vec<majestix_vk::Pipeline> {
    use crate::shaders::Shader;
    let blur = (
        spirv::code(layer, Shader::BlurVert),
        spirv::code(layer, Shader::BlurFrag),
    );
    vec![
        pipeline::sky::create::<majestix_vk::Vulkan>(layer, scene, spirv::code).expect("sky"),
        pipeline::sky::create_occluder::<majestix_vk::Vulkan>(layer, scene, spirv::code)
            .expect("sky occluder"),
        pipeline::blit::create::<majestix_vk::Vulkan>(
            layer,
            scene,
            pipeline::blit::Blit::Sky,
            spirv::code,
        )
        .expect("blit sky"),
        pipeline::blit::create::<majestix_vk::Vulkan>(
            layer,
            scene,
            pipeline::blit::Blit::Clouds,
            spirv::code,
        )
        .expect("blit clouds"),
        pipeline::blur::create::<majestix_vk::Vulkan>(layer, flat, blur).expect("blur x"),
        pipeline::blur::create::<majestix_vk::Vulkan>(layer, scene, blur).expect("blur y"),
    ]
}

/// The UI's pipelines, with the packs' GUI shaders where the assets are.
fn ui_pipelines(layer: &majestix_vk::Device, scene: pipeline::Formats) {
    use melon_base::gfx::ui::{Shaders, UiPipelines};
    let mut ui = UiPipelines::<majestix_vk::Vulkan>::new(layer, scene).expect("ui");
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    if assets.join("minecraft/shaders/core/text.vsh").is_file() {
        let shaders =
            crate::post::pack_shaders::compile_all(&assets, crate::post::shader::vulkan_build)
                .expect("GUI shaders");
        for shader in &shaders {
            let shaders = Shaders {
                vert: &*shader.vert,
                frag: &*shader.frag,
                inputs: Some(&shader.inputs),
            };
            ui.set_pack(layer, scene, shader.program, &shaders)
                .expect("pack GUI pipeline");
        }
    }
    ui.retire(layer);
}

/// The world's pipelines: each mode in the geometries it draws.
fn world_pipelines(
    layer: &majestix_vk::Device,
    scene: pipeline::Formats,
    flat: pipeline::Formats,
) -> Vec<majestix_vk::Pipeline> {
    use pipeline::world::{Geometry, Mode};
    let world = |mode, geometry| {
        pipeline::world::create::<majestix_vk::Vulkan>(layer, scene, (mode, geometry), spirv::code)
    };
    let mut built = Vec::new();
    for mode in [
        Mode::Solid,
        Mode::Opaque,
        Mode::Translucent,
        Mode::Lightning,
        Mode::EnergySwirl,
        Mode::Scrolled,
        Mode::WorldBorder,
        Mode::Text,
        Mode::EntityTranslucent,
        Mode::TranslucentTerrain,
        Mode::Clouds,
        Mode::Weather,
        Mode::Celestial,
        Mode::SkyDisc,
        Mode::SkyGlow,
        Mode::Crumbling,
    ] {
        built.push(world(mode, Geometry::Vertices).expect("world vertices"));
    }
    // Into the water mask's own R32F target, without depth.
    let mask = melon_base::gfx::vulkan::pipeline::formats(vk::Format::R32_SFLOAT, None)
        .expect("mask formats");
    built.push(
        pipeline::world::create::<majestix_vk::Vulkan>(
            layer,
            mask,
            (Mode::WaterMask, Geometry::Vertices),
            spirv::code,
        )
        .expect("water mask"),
    );
    for mode in [
        Mode::Lines,
        Mode::LinesDepthBias,
        Mode::LinesTranslucent,
        Mode::LinesNoDepthWrite,
    ] {
        built.push(world(mode, Geometry::Lines).expect("lines"));
    }
    built.push(
        pipeline::world::create::<majestix_vk::Vulkan>(
            layer,
            flat,
            (Mode::Outline, Geometry::Vertices),
            spirv::code,
        )
        .expect("outline"),
    );
    for mode in [Mode::Solid, Mode::Opaque] {
        built.push(world(mode, Geometry::Quads { indirect: false }).expect("terrain quads"));
        built.push(world(mode, Geometry::Quads { indirect: true }).expect("terrain indirect"));
    }
    for mode in [Mode::Opaque, Mode::Translucent] {
        built.push(world(mode, Geometry::Particles).expect("particles"));
    }
    built.push(
        world(Mode::TranslucentTerrain, Geometry::IndirectVertices)
            .expect("translucent terrain indirect"),
    );
    built.push(world(Mode::TranslucentTerrain, Geometry::Compact).expect("compact translucent"));
    built
}

/// The post chains of the packs (vanilla's, and `MELON_PACK`'s on top)
#[test]
fn post_chains_pass_validation() {
    use crate::post::gpu::Post;
    use crate::post::load;
    use melon_assets::assets::packs::{self, Pack, ResourceStack};
    use std::path::Path;

    let Some(root) = melon_assets::assets::test_root() else {
        eprintln!("no assets (MELON_ASSETS), test skipped");
        return;
    };
    let _serial = serial();
    messages().clear();
    if let Some(pack) = std::env::var_os("MELON_PACK") {
        let pack = Pack::open("test".into(), "test".into(), Path::new(&pack)).expect("pack");
        packs::activate(ResourceStack {
            packs: vec![std::sync::Arc::new(pack)],
            vanilla_at: 0,
        });
    }
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let depth = find_depth_format(&layer).expect("depth format");
    let scene = melon_base::gfx::vulkan::pipeline::formats(vk::Format::B8G8R8A8_UNORM, Some(depth))
        .expect("formats");
    let mut post = Post::<majestix_vk::Vulkan>::new(&layer, scene.color).expect("post");

    let (chains, blit) = load::load(&root, crate::post::shader::vulkan_build);
    assert!(!chains.is_empty(), "no chains in {}", root.display());
    let (failed, pixels) = post.set_chains(chains);
    assert!(failed.is_empty(), "chains failed: {failed:?}");
    melon_base::gfx::vulkan::texture_update::submit_now(&layer, &queue, &pixels).expect("textures");
    post.set_blit(scene, blit.as_ref()).expect("blit");
    let extent = majestix_core::desc::Extent::new(640, 360);
    let depth_image = majestix_core::backend::Device::create_texture(
        &layer,
        &majestix_core::desc::TextureDesc::d2(
            scene.depth.expect("a depth format"),
            extent.width,
            extent.height,
            TextureUsage::DEPTH_TARGET | TextureUsage::SAMPLED,
        ),
    )
    .expect("depth");
    post.resize(extent, &[], Some(depth_image)).expect("resize");
    post.resize(extent, &[], Some(depth_image))
        .expect("resize again");

    post.destroy();
    majestix_core::backend::Device::retire_texture(&layer, depth_image);
    layer.wait_idle().expect("idle");
    drop(queue);
    drop(layer);
    packs::activate(ResourceStack::default());
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

#[test]
fn khronos_validation_layer_is_on_the_loader_path() {
    let found = validated_instance(api::ceiling());
    assert!(
        found.is_ok(),
        "VK_LAYER_KHRONOS_validation not visible to the loader (VK_LAYER_PATH={:?})",
        std::env::var_os("VK_LAYER_PATH")
    );
}

/// The tests' synchronization validation is on: two writes to a buffer
/// without a barrier between them are a hazard it reports.
#[test]
fn synchronization_validation_sees_a_missing_barrier() {
    use majestix_vk::{BufferDesc, MemoryUse};
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let buffer = layer
        .create_buffer(&BufferDesc::new(
            256,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryUse::Device,
        ))
        .expect("buffer");
    let frame = frames.begin().expect("frame");
    let mut rec = frame.record().expect("record");
    rec.fill_buffer(buffer, 0, 256, 1);
    rec.fill_buffer(buffer, 0, 256, 2);
    let recorded = rec.finish().expect("finish");
    frame.submit(&queue, [recorded], &[], &[]).expect("submit");
    layer.wait_idle().expect("idle");
    layer.retire(buffer);
    layer.wait_idle().expect("idle");
    drop(frames);
    drop(queue);
    drop(layer);
    let mut messages = messages();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("WRITE_AFTER_WRITE hazard")),
        "no hazard reported:\n{}",
        messages.join("\n")
    );
    messages.clear();
}

/// The menu blur's rounds on a white square: what comes out is as bright
/// in all, spread evenly to both sides and far wider than one box, at
/// full and at half size, with validation on.
#[test]
fn the_menu_blur_spreads_evenly_and_keeps_the_brightness() {
    use crate::post::blur::Blur;
    use crate::shaders::Shader;
    use image::{Rgba, RgbaImage};
    use majestix_core::backend::Barrier;
    use majestix_core::desc::{Access, Extent, Format};
    use melon_base::gfx::vulkan::texture::Uploader;
    use melon_base::gfx::vulkan::texture_update;

    const SIZE: u32 = 64;
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    let uploader = Uploader {
        device: &layer,
        sampler: nearest_sampler(&layer),
        // The blur copies out of a frame it was drawn into.
        usage: TextureUsage::COPY_SRC | TextureUsage::COLOR_TARGET,
    };
    let square = 28..36;
    let dot = RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let lit = square.contains(&x) && square.contains(&y);
        Rgba([if lit { 255 } else { 0 }, 0, 0, 255])
    });
    let format = Format::Rgba8Unorm;
    let formats = pipeline::Formats {
        color: format,
        depth: None,
        samples: 1,
    };
    let shaders = (
        spirv::code(&layer, Shader::BlurVert),
        spirv::code(&layer, Shader::BlurFrag),
    );
    let mut blur =
        Blur::<Vk>::new(&layer, format, formats, nearest_sampler(&layer), shaders).expect("blur");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let lit = |pixels: &RgbaImage| pixels.pixels().map(|p| u32::from(p.0[0])).sum::<u32>();

    for halve in [false, true] {
        let (frame_image, init) = uploader.image_2d(&dot).expect("2d");
        texture_update::submit_now(&layer, &queue, &[init]).expect("upload");
        let frame = frames.begin().expect("frame");
        let mut rec = frame.record().expect("record");
        majestix_core::backend::Recording::barrier(
            &mut rec,
            &[Barrier::<Vk>::texture(
                frame_image.texture,
                Access::SAMPLED_READ,
                Access::COLOR_WRITE,
            )],
        );
        let extent = Extent::new(SIZE, SIZE);
        let blurred = blur
            .record_rounds(
                &mut rec,
                frame_image.texture,
                (format, extent),
                (4.0, halve),
            )
            .expect("rounds");
        let recorded = rec.finish().expect("finish");
        frame.submit(&queue, [recorded], &[], &[]).expect("submit");
        layer.wait_idle().expect("idle");
        assert_clean_at(if halve {
            "at half size"
        } else {
            "at full size"
        });

        let size = if halve { SIZE / 2 } else { SIZE };
        let pixels = read_back(
            &layer,
            (&mut frames, &queue),
            blurred.image(),
            (0, 0),
            (size, size),
        );
        // As bright in all as the square, but for each pass's rounding.
        let texel = (SIZE / size).pow(2);
        let (before, after) = (lit(&dot), lit(&pixels) * texel);
        assert!(
            before.abs_diff(after) * 20 < before,
            "halve {halve}: {before} became {after}"
        );
        // The same to the left as to the right, and to the top as to the bottom.
        for (x, y, pixel) in pixels.enumerate_pixels() {
            let across = pixels.get_pixel(size - 1 - x, y).0[0];
            let down = pixels.get_pixel(x, size - 1 - y).0[0];
            let red = pixel.0[0];
            assert!(
                red.abs_diff(across) <= 2 && red.abs_diff(down) <= 2,
                "halve {halve}: ({x}, {y}) is {red}, mirrored {across} and {down}"
            );
        }
        // One box of radius 4 reaches 4 pixels past the square and ends
        // hard; three reach 12 and fade out.
        let row = size / 2;
        let at = |x: u32| pixels.get_pixel(x * size / SIZE, row).0[0];
        // The square is narrower than the blur: its middle dims, and stays the brightest.
        let middle = at(31);
        assert!(
            (60..200).contains(&middle),
            "halve {halve}: the middle is {middle}"
        );
        assert!(
            at(27) < middle,
            "halve {halve}: the edge outshines the middle"
        );
        assert!(at(20) > 0, "halve {halve}: nothing 8 pixels out");
        assert!(at(20) < at(24) && at(24) < at(27), "halve {halve}: no fade");
        assert_eq!(at(10), 0, "halve {halve}: light 18 pixels out");
    }

    blur.destroy();
    layer.wait_idle().expect("idle");
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// Many small textures share a few memory blocks, and once retired and
/// the device idle, their memory and sets are gone again, with validation on.
#[test]
fn textures_share_blocks_and_retire() {
    use melon_base::gfx::vulkan::texture::{Texture, Uploader};

    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    let sampler = melon_base::gfx::vulkan::create_sampler(
        &layer,
        vk::Filter::NEAREST,
        false,
        vk::SamplerAddressMode::CLAMP_TO_EDGE,
    )
    .expect("sampler");
    let uploader = Uploader {
        device: &layer,
        sampler,
        usage: TextureUsage::NONE,
    };
    let pixel = image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
    // The device keeps its staging chunk once an upload made it: count
    // from there.
    let (warm, init) = uploader.image_2d(&pixel).expect("upload");
    melon_base::gfx::vulkan::texture_update::submit_now(&layer, &queue, &[init]).expect("pixel up");
    warm.retire(&layer);
    layer.wait_idle().expect("idle");
    let before = layer.allocations().live();
    let (textures, inits): (Vec<Texture>, Vec<_>) = (0..600)
        .map(|_| uploader.image_2d(&pixel).expect("upload"))
        .unzip();
    melon_base::gfx::vulkan::texture_update::submit_now(&layer, &queue, &inits).expect("pixels up");
    let live = layer.allocations().live() - before;
    assert!(live <= 4, "600 textures in {live} allocations");
    for tex in &textures {
        tex.retire(&layer);
    }
    layer.wait_idle().expect("idle");
    assert_eq!(layer.allocations().live(), before, "their memory went");
    assert!(textures.iter().all(|t| !layer.is_live(&t.set)));
    drop(queue);
    drop(layer);

    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// New textures' pixels recorded into a frame's command buffer (with an
/// atlas-style rewrite after them), and the batched upload past the
/// budget, read back texel for texel, with validation on.
#[test]
fn queued_texture_uploads_land_without_waiting() {
    use image::{Rgba, RgbaImage};
    use melon_base::gfx::vulkan::texture::Uploader;
    use melon_base::gfx::vulkan::texture_update::{self, PendingUpdate};

    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, layer_queue) = gpu.device().expect("layer");
    let uploader = Uploader {
        device: &layer,
        sampler: nearest_sampler(&layer),
        // Read back below.
        usage: TextureUsage::COPY_SRC,
    };

    let gradient = RgbaImage::from_fn(4, 4, |x, y| {
        Rgba([
            x.wrapping_as::<u8>() * 60,
            y.wrapping_as::<u8>() * 60,
            7,
            255,
        ])
    });
    let (flat, flat_init) = uploader.image_2d(&gradient).expect("2d");
    let (mipped, mipped_init) = uploader
        .image_2d_mipmapped(
            &RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 4])),
            &[RgbaImage::from_pixel(1, 1, Rgba([9, 8, 7, 6]))],
        )
        .expect("mipmapped");
    let faces: [RgbaImage; 6] = std::array::from_fn(|i| {
        RgbaImage::from_pixel(1, 1, Rgba([i.wrapping_as::<u8>() * 40, 0, 0, 255]))
    });
    let (cube, cube_init) = uploader.cubemap(&faces).expect("cubemap");
    let patch = RgbaImage::from_pixel(2, 1, Rgba([200, 100, 50, 255]));
    let updates = [PendingUpdate {
        texture: flat.texture,
        level: 0,
        x: 1,
        y: 2,
        pixels: patch,
    }];
    let inits = [flat_init, mipped_init, cube_init];

    // The frame: `prepare`, then `record` into its command buffer.
    let mut frames = majestix_vk::Frames::new(&layer, &layer_queue, 2).expect("frames");
    let mut staging = majestix_vk::Staging::new(&layer, &frames, 1 << 20, 64 * 1024);
    let frame = frames.begin().expect("frame");
    texture_update::prepare(&mut staging, &frame, &inits, &updates).expect("prepare");
    let mut rec = frame.record().expect("record");
    texture_update::record(&layer, &mut staging, &frame, &mut rec, &inits, &updates);
    let recorded = rec.finish().expect("finish");
    frame
        .submit(&layer_queue, [recorded], &[], &[])
        .expect("submit");
    layer.wait_idle().expect("idle");
    assert_clean_at("recorded into the frame");

    let mut read = |image, level: u32, array_layer: u32, (w, h): (u32, u32)| -> RgbaImage {
        read_back(
            &layer,
            (&mut frames, &layer_queue),
            image,
            (level, array_layer),
            (w, h),
        )
    };
    let mut expected = gradient.clone();
    for x in 1..3 {
        expected.put_pixel(x, 2, Rgba([200, 100, 50, 255]));
    }
    assert_eq!(
        read(flat.texture.image(), 0, 0, (4, 4)),
        expected,
        "pixels plus the rewrite"
    );
    assert_eq!(
        read(mipped.texture.image(), 0, 0, (2, 2)).get_pixel(1, 1),
        &Rgba([1, 2, 3, 4])
    );
    assert_eq!(
        read(mipped.texture.image(), 1, 0, (1, 1)).get_pixel(0, 0),
        &Rgba([9, 8, 7, 6])
    );
    for (layer, face) in faces.iter().enumerate() {
        assert_eq!(
            &read(cube.texture.image(), 0, layer.wrapping_as::<u32>(), (1, 1)),
            face,
            "face {layer}"
        );
    }

    // Past the budget: all at once, in one submit.
    let (late, late_init) = uploader.image_2d(&gradient).expect("2d");
    texture_update::submit_now(&layer, &layer_queue, &[late_init]).expect("submit now");
    assert_clean_at("submitted at once");
    assert_eq!(read(late.texture.image(), 0, 0, (4, 4)), gradient);

    drop(staging);
    drop(frames);
    drop(layer_queue);
    drop(layer);
    assert_clean();
}

/// Runs one empty frame on `frames` with `arena`'s copies in it.
fn mesh_frame<T: numerobis::elem::Pod>(
    frames: &mut majestix_vk::Frames,
    queue: &majestix_vk::Queue,
    arena: &mut crate::memory::mesh_arena::MeshArena<T, Vk>,
    extra: impl FnOnce(&majestix_vk::Frame<'_>, &mut majestix_vk::Recording<'_>),
) {
    use melon_base::gfx::uploads::{Uploads, record_all};
    let frame = frames.begin().expect("frame");
    arena.prepare(&frame).expect("staging");
    let mut rec = frame.record().expect("record");
    record_all(
        &frame,
        &mut rec,
        &mut [Some(arena as &mut dyn Uploads<majestix_vk::Vulkan>)],
    );
    extra(&frame, &mut rec);
    let recorded = rec.finish().expect("finish");
    frame.submit(queue, [recorded], &[], &[]).expect("submit");
    arena.submitted();
}

/// An arena starts with a small block and doubles: each new block as big
/// as the live ones together, up to the usual size.
#[test]
fn mesh_arenas_grow_from_a_small_block() {
    use crate::memory::mesh_arena::{Kind, MeshArena};

    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    let frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let mut arena = MeshArena::<u32, Vk>::new(&layer, &frames, Kind::Indices, Memory::DeviceMapped)
        .expect("arena");
    let min = 1usize << 18;
    let words = vec![0u32; 4 * min];
    let total = |arena: &MeshArena<u32, Vk>| arena.usage().0.wrapping_as::<usize>() / 4;
    arena.upload(&words[..1]).expect("upload");
    assert_eq!(total(&arena), min, "the first block is small");
    arena.upload(&words[..min - 1]).expect("upload");
    assert_eq!(total(&arena), min, "it fills first");
    arena.upload(&words[..1]).expect("upload");
    assert_eq!(total(&arena), 2 * min);
    arena.upload(&words[..min]).expect("upload");
    assert_eq!(total(&arena), 4 * min, "as big as the live ones");
    arena.upload(&words[..4 * min]).expect("upload");
    assert_eq!(total(&arena), 8 * min, "doubled again");
    assert!(arena.block_bytes() >= 64 << 20);

    layer.wait_idle().expect("idle");
    drop(arena);
    drop(frames);
    drop(queue);
    drop(layer);
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:
{}",
        messages.join(
            "
"
        )
    );
}

/// Mesh blocks a world left behind go once no frame in flight can draw
/// from them, all but one spare, and their descriptor sets with them;
/// later meshes fill the spare first, then get a new block.
#[test]
fn empty_mesh_blocks_are_released() {
    use crate::memory::mesh_arena::{Kind, MeshArena};
    use crate::memory::quad_table::QuadSets;
    use melon_world::mesh::TerrainQuad;

    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let mut arena =
        MeshArena::<TerrainQuad, Vk>::new(&layer, &frames, Kind::Quads, Memory::DeviceMapped)
            .expect("arena");
    let mut sets = QuadSets::<majestix_vk::Vulkan>::new(&layer);
    let block_bytes = arena.block_bytes();
    let per_block =
        (block_bytes / std::mem::size_of::<TerrainQuad>() as u64).wrapping_as::<usize>();
    let quads = vec![TerrainQuad([0; 5]); per_block + 4];
    let upload = |arena: &mut MeshArena<TerrainQuad, Vk>, n: usize| {
        arena.upload(&quads[..n]).expect("mesh upload")
    };
    let buffer =
        |arena: &MeshArena<TerrainQuad, Vk>, id: usize| arena.location(arena.slot(id).unwrap()).0;

    let full = upload(&mut arena, per_block);
    let halves = [
        upload(&mut arena, per_block / 2),
        upload(&mut arena, per_block / 2),
    ];
    let oversized = upload(&mut arena, per_block + 4);
    let empty = upload(&mut arena, 0);
    assert_eq!(arena.slot(empty).map(|s| s.count), None, "nothing to draw");
    assert_eq!(arena.handles().count(), 3);
    assert_eq!(buffer(&arena, halves[0]), buffer(&arena, halves[1]));
    sets.sync(crate::memory::quad_table::Owner::Quads, arena.handles())
        .expect("sets");
    let spare = buffer(&arena, full);

    for id in [full, halves[0], halves[1], oversized, empty] {
        arena.free(id);
    }
    mesh_frame(&mut frames, &queue, &mut arena, |_, _| {});
    assert_eq!(
        arena.handles().count(),
        3,
        "the frame freeing them may still draw them"
    );
    for _ in 0..3 {
        mesh_frame(&mut frames, &queue, &mut arena, |_, _| {});
    }
    assert_eq!(arena.handles().collect::<Vec<_>>(), vec![spare]);
    assert_eq!(arena.usage(), (block_bytes, 0));
    assert_eq!(sets.len(), 3);
    sets.sync(crate::memory::quad_table::Owner::Quads, arena.handles())
        .expect("sets");
    assert_eq!(sets.len(), 1, "the gone blocks' sets went stale with them");
    assert!(sets.get(spare).is_some());

    let again = upload(&mut arena, per_block);
    assert_eq!(buffer(&arena, again), spare, "the spare is filled first");
    let more = upload(&mut arena, 4);
    assert_ne!(buffer(&arena, more), spare);
    sets.sync(crate::memory::quad_table::Owner::Quads, arena.handles())
        .expect("sets");
    assert!(sets.get(buffer(&arena, more)).is_some());
    assert_eq!(arena.handles().count(), 2);

    layer.wait_idle().expect("idle");
    drop(sets);
    drop(arena);
    drop(frames);
    drop(queue);
    drop(layer);
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// A mesh written straight into a mapped block and one copied there from
/// staging both read back from the GPU as uploaded; the written one goes to
/// VRAM the CPU maps where the device has it.
#[test]
fn written_and_copied_meshes_land() {
    use crate::memory::mesh_arena::{Kind, MeshArena};
    use majestix_vk::{Barriers, Mapped, MemoryBarrier, MemoryUse, Scope};
    use melon_world::mesh::TerrainQuad;
    use numerobis::elem::as_bytes;

    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    let mapped_vram = layer.memory().types.iter().any(|t| {
        t.has(
            (vk::MemoryPropertyFlags::DEVICE_LOCAL
                | vk::MemoryPropertyFlags::HOST_VISIBLE
                | vk::MemoryPropertyFlags::HOST_COHERENT)
                .as_raw(),
        )
    });
    let quads: Vec<TerrainQuad> = (0..1000u32)
        .map(|i| TerrainQuad([i, i * 3, i ^ 0xABCD, 7, !i]))
        .collect();
    let size = std::mem::size_of_val(quads.as_slice());
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    for direct in [true, false] {
        let memory = if direct {
            Memory::DeviceMapped
        } else {
            Memory::Device
        };
        let mut arena =
            MeshArena::<TerrainQuad, Vk>::new(&layer, &frames, Kind::Quads, memory).expect("arena");
        // Not at the block's start, so the offset counts.
        arena.upload(&quads[..3]).expect("upload");
        let id = arena.upload(&quads).expect("upload");
        let slot = arena.slot(id).expect("a mesh");
        assert_eq!(
            arena.written_directly(slot),
            direct && mapped_vram,
            "direct {direct}"
        );
        let (block, first) = arena.location(slot);
        let readback = Mapped::<u8>::new(
            &layer,
            &frames,
            size,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryUse::Readback,
        )
        .expect("readback buffer");
        let mut copied_in = None;
        mesh_frame(&mut frames, &queue, &mut arena, |frame, rec| {
            let scope = |access| Scope::new(vk::PipelineStageFlags2::COPY, access);
            rec.barrier(&Barriers {
                memory: &[MemoryBarrier {
                    src: scope(vk::AccessFlags2::TRANSFER_WRITE),
                    dst: scope(vk::AccessFlags2::TRANSFER_READ),
                }],
                ..Barriers::default()
            });
            rec.copy_buffer(
                block,
                readback.buffer(),
                &[vk::BufferCopy {
                    src_offset: u64::from(first) * std::mem::size_of::<TerrainQuad>() as u64,
                    dst_offset: readback.offset(frame.slot()),
                    size: size as u64,
                }],
            );
            copied_in = Some(frame.slot());
        });
        // The copy's slot comes round again: its frame is done.
        mesh_frame(&mut frames, &queue, &mut arena, |_, _| {});
        let frame = frames.begin().expect("frame");
        assert_eq!(Some(frame.slot()), copied_in);
        assert!(
            readback.get(&frame) == as_bytes(&quads),
            "direct {direct}: mesh differs"
        );
        drop(frame);
    }
    layer.wait_idle().expect("idle");
    drop(frames);
    drop(queue);
    drop(layer);
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// One level and layer of a sampled `R8G8B8A8` image, copied back to the
/// host; leaves it in `SHADER_READ_ONLY_OPTIMAL` again. The image needs
/// `TRANSFER_SRC`.
fn read_back(
    layer: &majestix_vk::Device,
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    image: majestix_vk::Image,
    (level, array_layer): (u32, u32),
    (width, height): (u32, u32),
) -> image::RgbaImage {
    use majestix_vk::{Barriers, ImageBarrier, Mapped, MemoryBarrier, MemoryUse, Scope};
    let frame = frames.begin().expect("frame");
    let slot = frame.slot();
    let readback = Mapped::<u8>::for_slot(
        layer,
        slot,
        (width * height * 4) as usize,
        vk::BufferUsageFlags::TRANSFER_DST,
        MemoryUse::Readback,
    )
    .expect("readback buffer");
    let range = vk::ImageSubresourceRange::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR)
        .base_mip_level(level)
        .level_count(1)
        .base_array_layer(array_layer)
        .layer_count(1);
    let transition = |src, dst, old, new| ImageBarrier {
        range: Some(range),
        ..ImageBarrier::whole(image, src, dst, old, new)
    };
    let sampled = Scope::new(
        vk::PipelineStageFlags2::ALL_COMMANDS,
        vk::AccessFlags2::SHADER_READ,
    );
    let read = Scope::new(
        vk::PipelineStageFlags2::COPY,
        vk::AccessFlags2::TRANSFER_READ,
    );
    let (shader, source) = (
        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    );
    let mut rec = frame.record().expect("record");
    rec.barrier(&Barriers {
        images: &[transition(sampled, read, shader, source)],
        ..Barriers::default()
    });
    let region = vk::BufferImageCopy::default()
        .buffer_offset(readback.offset(slot))
        .image_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: level,
            base_array_layer: array_layer,
            layer_count: 1,
        })
        .image_extent(vk::Extent3D {
            width,
            height,
            depth: 1,
        });
    rec.copy_image_to_buffer(image, source, readback.buffer(), &[region]);
    let after = Scope::new(
        vk::PipelineStageFlags2::ALL_COMMANDS,
        vk::AccessFlags2::NONE,
    );
    rec.barrier(&Barriers {
        memory: &[MemoryBarrier {
            src: Scope::new(
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_WRITE,
            ),
            dst: Scope::new(vk::PipelineStageFlags2::HOST, vk::AccessFlags2::HOST_READ),
        }],
        images: &[transition(read, after, source, shader)],
        ..Barriers::default()
    });
    let recorded = rec.finish().expect("finish");
    frame.submit(queue, [recorded], &[], &[]).expect("submit");
    // The slot's next frame: the copy is done.
    let bytes = loop {
        let next = frames.begin().expect("frame");
        if next.slot() == slot {
            break readback.get(&next).to_vec();
        }
    };
    image::RgbaImage::from_raw(width, height, bytes).expect("pixels")
}

/// The culling skips a box behind a wall of depth and draws it once the
/// wall is gone. Odd screen sizes, so the pyramid's last rows count.
#[test]
fn occlusion_culls_what_the_depth_hides() {
    use crate::cull::occlusion::Occlusion;
    use majestix_vk::ImageDesc;

    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    // One slot: each frame begins once the one before is done.
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 1).expect("frames");
    let slot = frames.slots().next().expect("a slot");
    let format = find_depth_format(&layer).expect("depth format");
    let aspect = if format == vk::Format::D32_SFLOAT {
        vk::ImageAspectFlags::DEPTH
    } else {
        vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL
    };
    let extent = vk::Extent2D {
        width: 37,
        height: 23,
    };
    let depth = layer
        .create_image(&ImageDesc::d2(
            format,
            extent.width,
            extent.height,
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_DST,
        ))
        .expect("depth image");
    // The pyramid samples the depth alone.
    let depth_only = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::DEPTH,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let view = layer
        .create_image_view(&majestix_vk::ViewDesc {
            range: Some(depth_only),
            ..majestix_vk::ViewDesc::d2(depth)
        })
        .expect("depth view");
    let texture = majestix_vk::Texture::borrowed(depth, view).expect("a named depth format");
    let mut occlusion = Occlusion::new(
        &layer,
        1,
        &crate::cull::occlusion::Shaders::of(&layer, spirv::code),
    )
    .expect("occlusion");
    let screen = majestix_core::desc::Extent {
        width: extent.width,
        height: extent.height,
        depth: 1,
    };
    occlusion.resize(texture, screen).expect("pyramid");

    // Draw 0 far behind the wall, 1 in front of it, 2 never culled.
    let wall = 60.0;
    let bounds: [[f32; 4]; 3] = [
        [-8.0, -8.0, -100.0, f32::from_bits(0)],
        [-8.0, -8.0, -32.0, f32::from_bits(1)],
        [-8.0, -8.0, -100.0, f32::from_bits(indirect::NO_SLOT)],
    ];
    let mut buffers = CullBuffers::new(&layer, slot, bounds.len().wrapping_as::<u32>());

    let projection = melon_world::projection::world_projection(70.0, 37.0 / 23.0, 256.0);
    let wall_clip = projection * glam::Vec4::new(0.0, 0.0, -wall, 1.0);
    let wall_depth = wall_clip.z / wall_clip.w;
    let range = vk::ImageSubresourceRange {
        aspect_mask: aspect,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let mut frame = |depth_value: f32| {
        cull_frame(
            (&mut frames, &queue),
            (&mut occlusion, &mut buffers),
            (depth, range),
            (&bounds, &projection),
            depth_value,
        )
    };
    // Nothing seen yet: phase 1 draws only the never-culled draw, phase
    // 2 the one in front.
    assert_eq!(frame(wall_depth), [vec![2], vec![1]]);
    // Now the one in front comes in phase 1, and isn't drawn again.
    assert_eq!(frame(wall_depth), [vec![1, 2], vec![]]);
    // Without the wall the far one is seen as well; packed in order.
    assert_eq!(frame(0.0), [vec![1, 2], vec![0]]);
    assert_eq!(frame(0.0), [vec![0, 1, 2], vec![]]);

    layer.wait_idle().expect("idle");
    drop((occlusion, buffers));
    layer.retire(view);
    layer.retire(depth);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// The occlusion test's buffers, in its one slot.
struct CullBuffers {
    commands: majestix_vk::Mapped<u8>,
    bounds: majestix_vk::Mapped<u8>,
    keep: majestix_vk::Mapped<u8>,
    runs: majestix_vk::Mapped<u8>,
    counts: majestix_vk::Mapped<u8>,
}

impl CullBuffers {
    /// Room for `count` draws, in one run.
    fn new(layer: &majestix_vk::Device, slot: majestix_vk::Slot, count: u32) -> Self {
        let mapped = |size: u32, usage| {
            majestix_vk::Mapped::<u8>::for_slot(
                layer,
                slot,
                size as usize,
                vk::BufferUsageFlags::STORAGE_BUFFER | usage,
                majestix_vk::MemoryUse::Readback,
            )
            .expect("buffer")
        };
        let none = vk::BufferUsageFlags::empty();
        Self {
            commands: mapped(
                3 * count * indirect::COMMAND_SIZE,
                vk::BufferUsageFlags::INDIRECT_BUFFER,
            ),
            bounds: mapped(16 * count, none),
            keep: mapped(8 * count, none),
            runs: mapped(8, none),
            counts: mapped(8, none),
        }
    }

    fn culling(&self) -> indirect::CullingBuffers<Vk> {
        indirect::CullingBuffers {
            commands: self.commands.buffer(),
            bounds: self.bounds.buffer(),
            keep: self.keep.buffer(),
            runs: self.runs.buffer(),
            counts: self.counts.buffer(),
        }
    }
}

/// One frame of the culling with the depth buffer at `depth_value`: the
/// draws phase 1 and phase 2 packed, by their `firstInstance`.
fn cull_frame(
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    (occlusion, buffers): (&mut crate::cull::occlusion::Occlusion<Vk>, &mut CullBuffers),
    (depth, range): (majestix_vk::Image, vk::ImageSubresourceRange),
    (bounds, projection): (&[[f32; 4]], &glam::Mat4),
    depth_value: f32,
) -> [Vec<u32>; 2] {
    let count = bounds.len().wrapping_as::<u32>();
    let gpu_frame = frames.begin().expect("frame");
    for i in 0..count {
        // Six indices of a quad, drawn once.
        let at = (i * indirect::COMMAND_SIZE) as usize;
        buffers
            .commands
            .write_slice(&gpu_frame, at, &[6u32, 1, 0, 0, i]);
    }
    buffers.bounds.write_slice(&gpu_frame, 0, bounds);
    buffers.runs.write_slice(&gpu_frame, 0, &[0u32, count]);
    occlusion
        .prepare(0, count, buffers.culling())
        .expect("prepare");
    let mut rec = gpu_frame.record().expect("record");
    clear_depth(&mut rec, (depth, range), depth_value);
    occlusion.record_select(&mut rec, 0, (count, 1));
    occlusion.record_cull(&mut rec, 0, (count, 1), projection);
    let recorded = rec.finish().expect("finish");
    gpu_frame
        .submit(queue, [recorded], &[], &[])
        .expect("submit");
    // The next frame of the one slot: the culling's is done.
    let gpu_frame = frames.begin().expect("frame");
    let command_words = le_words(buffers.commands.get(&gpu_frame));
    let count_words = le_words(buffers.counts.get(&gpu_frame));
    std::array::from_fn(|phase| {
        let start = (phase + 1) * count as usize;
        (0..count_words[phase] as usize)
            .map(|i| command_words[(start + i) * 5 + 4])
            .collect()
    })
}

/// `depth` cleared to `value`, then left to be sampled, as a scene pass
/// that keeps it leaves it.
fn clear_depth(
    rec: &mut majestix_vk::Recording<'_>,
    (depth, range): (majestix_vk::Image, vk::ImageSubresourceRange),
    value: f32,
) {
    use majestix_vk::{Barriers, ImageBarrier, Scope};
    let clear = |access| Scope::new(vk::PipelineStageFlags2::ALL_TRANSFER, access);
    let transfer_dst = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
    rec.barrier(&Barriers {
        images: &[ImageBarrier::whole(
            depth,
            Scope::NONE,
            clear(vk::AccessFlags2::TRANSFER_WRITE),
            vk::ImageLayout::UNDEFINED,
            transfer_dst,
        )],
        ..Barriers::default()
    });
    rec.clear_depth_stencil_image(
        depth,
        transfer_dst,
        vk::ClearDepthStencilValue {
            depth: value,
            stencil: 0,
        },
        &[range],
    );
    rec.barrier(&Barriers {
        images: &[ImageBarrier::whole(
            depth,
            clear(vk::AccessFlags2::TRANSFER_WRITE),
            Scope::new(
                vk::PipelineStageFlags2::COMPUTE_SHADER,
                vk::AccessFlags2::SHADER_READ,
            ),
            transfer_dst,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        )],
        ..Barriers::default()
    });
}

/// `expand.comp` writes, for random records and facing groups, the commands,
/// offsets and bounds the CPU gathers, and takes a record set again.
#[test]
fn expanded_draws_match_the_gathered_ones() {
    use crate::cull::expand::{Expand, ExpandBuffers};
    use crate::memory::mesh_arena::QUADS_PER_DRAW;
    use majestix_vk::{Mapped, MemoryUse};

    let _serial = serial();
    messages().clear();
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut records = random_records(&mut seed, 48);
    let eye = glam::IVec3::new(123, 70, -456);
    // Five draws gathered on the CPU come first.
    let first = 5u32;
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    // One slot: each frame begins once the one before is done.
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 1).expect("frames");
    let slot = frames.slots().next().expect("a slot");
    let capacity = 4096usize;
    let mapped = |size: usize| {
        Mapped::<u8>::for_slot(
            &layer,
            slot,
            size,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            MemoryUse::Readback,
        )
        .expect("buffer")
    };
    let mut entries = mapped(capacity * 8);
    let commands = mapped(capacity * indirect::COMMAND_SIZE as usize);
    let offsets = mapped(capacity * 16);
    let bounds = mapped(capacity * 16);
    let buffers = ExpandBuffers {
        entries: Some(entries.buffer()),
        commands: Some(commands.buffer()),
        offsets: Some(offsets.buffer()),
        bounds: Some(bounds.buffer()),
    };
    let mut expand = Expand::new(
        &layer,
        &frames,
        spirv::code(&layer, crate::shaders::Shader::ExpandComp),
    )
    .expect("expand");
    for (slot, words) in records.iter().enumerate() {
        expand.set(slot.wrapping_as::<u32>(), *words);
    }
    let outputs = (&commands, &offsets, &bounds);
    let (list, want, end) = expand_entries(&records, &mut seed, (first, eye));
    assert!(
        want.len() > 60 && (end as usize) < capacity,
        "{} draws",
        want.len()
    );
    assert!(
        want.iter()
            .any(|(c, ..)| c.index_count == QUADS_PER_DRAW * 6),
        "a layer cut into draws"
    );
    expand_frame(
        (&mut frames, &queue),
        (&mut expand, &mut entries),
        buffers,
        &list,
        eye,
    );
    check_expanded(&mut frames, outputs, &want, first);
    // A record set again lands before the next expansion.
    records[3][4] += 1000;
    records[3][3] = 7 * 16;
    expand.set(3, records[3]);
    let (list, want, _) = expand_entries(&records, &mut seed, (first, eye));
    expand_frame(
        (&mut frames, &queue),
        (&mut expand, &mut entries),
        buffers,
        &list,
        eye,
    );
    check_expanded(&mut frames, outputs, &want, first);

    layer.wait_idle().expect("idle");
    drop((expand, entries, commands, offsets, bounds));
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// The next number of the xorshift at `seed`.
fn xorshift(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// Random section records for `slots` slots; slot 7 has a group past what
/// one draw reaches.
fn random_records(seed: &mut u64, slots: u32) -> Vec<[u32; crate::cull::expand::RECORD_WORDS]> {
    use crate::cull::expand::RECORD_WORDS;
    use crate::memory::mesh_arena::QUADS_PER_DRAW;
    use melon_world::terrain::FACINGS;
    (0..slots)
        .map(|slot| {
            let mut words = [0u32; RECORD_WORDS];
            let coord = |r: u64| (r % 20_000) as i32 - 10_000;
            words[0] = (coord(xorshift(seed)) * 16).cast_unsigned();
            words[1] = (-64i32).cast_unsigned();
            words[2] = (coord(xorshift(seed)) * 16).cast_unsigned();
            words[3] = (slot % 24) * 16;
            for layer in 0..2 {
                let at = 4 + layer * (1 + FACINGS);
                words[at] = (xorshift(seed) % 100_000) as u32;
                let mut end = 0;
                for group in 0..FACINGS {
                    end += (xorshift(seed) % 4) as u32;
                    if slot == 7 && group == 3 {
                        // Past what one draw reaches.
                        end += 2 * QUADS_PER_DRAW + 5;
                    }
                    words[at + 1 + group] = end;
                }
            }
            words
        })
        .collect()
}

/// The expected command, offset and bounds of an expanded draw.
type ExpandedDraw = (indirect::DrawCommand, [f32; 4], [f32; 4]);

/// Random facing groups shown of every record's two layers, from draw
/// `first` on: the entries, what the CPU gathers for them, and the end.
fn expand_entries(
    records: &[[u32; crate::cull::expand::RECORD_WORDS]],
    seed: &mut u64,
    (first, eye): (u32, glam::IVec3),
) -> (Vec<[u32; 2]>, Vec<ExpandedDraw>, u32) {
    use crate::SectionDraw;
    use crate::cull::expand::{layer_draws, tests::expected};
    use melon_world::terrain::FACINGS;
    let (mut entries, mut want, mut at) = (Vec::new(), Vec::new(), first);
    for slot in 0..records.len().wrapping_as::<u32>() {
        for cutout in [false, true] {
            let shown = (xorshift(seed) & 0x7F) as u32;
            let layer = 4 + usize::from(cutout) * (1 + FACINGS);
            let ends: [u32; FACINGS] = records[slot as usize][layer + 1..layer + 1 + FACINGS]
                .try_into()
                .expect("ends");
            let (draws, _) = layer_draws(&ends, shown);
            if draws == 0 {
                continue;
            }
            let draw = SectionDraw::new(slot, cutout, shown, 0, draws.wrapping_as::<u16>());
            want.extend(expected(&records[slot as usize], draw, at, eye));
            entries.push([draw.word, at]);
            at += draws;
        }
    }
    (entries, want, at)
}

/// One frame of `expand` over the entries `list`.
fn expand_frame(
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    (expand, entries): (
        &mut crate::cull::expand::Expand<Vk>,
        &mut majestix_vk::Mapped<u8>,
    ),
    buffers: crate::cull::expand::ExpandBuffers<Vk>,
    list: &[[u32; 2]],
    eye: glam::IVec3,
) {
    let frame = frames.begin().expect("frame");
    entries.write_slice(&frame, 0, list);
    expand.prepare(&frame, buffers).expect("prepare");
    let mut rec = frame.record().expect("record");
    expand.record(
        &frame,
        &mut rec,
        (list.len().wrapping_as::<u32>(), eye, true),
    );
    let recorded = rec.finish().expect("finish");
    frame.submit(queue, [recorded], &[], &[]).expect("submit");
}

/// The expansion's commands, offsets and bounds from draw `first` on, as `want` has them.
fn check_expanded(
    frames: &mut majestix_vk::Frames,
    (commands, offsets, bounds): (
        &majestix_vk::Mapped<u8>,
        &majestix_vk::Mapped<u8>,
        &majestix_vk::Mapped<u8>,
    ),
    want: &[ExpandedDraw],
    first: u32,
) {
    // The next frame of the one slot: the expansion's is done.
    let frame = frames.begin().expect("frame");
    let words = |m: &majestix_vk::Mapped<u8>, at: usize, n: usize| -> Vec<u32> {
        le_words(&m.get(&frame)[at * n * 4..(at + 1) * n * 4])
    };
    for (i, (command, offset, bound)) in want.iter().enumerate() {
        let at = first as usize + i;
        let expected_words = [
            command.index_count,
            command.instance_count,
            command.first_index,
            command.vertex_offset.cast_unsigned(),
            command.first_instance,
        ];
        assert_eq!(words(commands, at, 5), expected_words, "command {at}");
        assert_eq!(
            words(offsets, at, 4),
            offset.map(f32::to_bits),
            "offset {at}"
        );
        assert_eq!(words(bounds, at, 4), bound.map(f32::to_bits), "bounds {at}");
    }
}

/// The HDR output pass against keinbonus: grey levels of the scene image,
/// some under a half-covering white UI layer, expanded, or (full HDR, in
/// 16-bit float and above 1) rolled off or clipped, coded into HDR10, HLG,
/// scRGB, BT.2020 linear, `FreeSync` 2 and Display P3 on the GPU and read back,
/// with the SDR image a screenshot takes.
/// Water and translucent blocks in many shapes, lit unevenly: flowing
/// slopes, a fall, overlays against glass and leaves, ice above, a section
/// boundary. `(x, y, z, state)`, y over two sections.
pub(crate) fn translucent_scene() -> Vec<(usize, usize, usize, u16)> {
    use pumpkin_data::Block;
    let water = |level: usize| Block::WATER.states[level].id.as_u16();
    let id = |block: &Block| block.default_state.id.as_u16();
    let mut scene = Vec::new();
    for x in 3..6 {
        for z in 3..6 {
            scene.push((x, 4, z, water(0)));
        }
    }
    scene.push((8, 4, 8, water(0)));
    scene.push((8, 5, 8, id(&Block::ICE)));
    for (i, x) in (9..15).enumerate() {
        scene.push((x, 4, 8, water(i + 1)));
        scene.push((x, 4, 9, water((i + 2).min(7))));
    }
    scene.push((8, 4, 9, id(&Block::GLASS)));
    scene.push((7, 4, 8, id(&Block::OAK_LEAVES)));
    scene.push((2, 5, 2, water(0)));
    for y in 6..10 {
        scene.push((2, y, 2, water(8)));
    }
    scene.extend([
        (5, 15, 12, water(0)),
        (5, 16, 12, water(0)),
        (6, 15, 12, water(3)),
        (6, 16, 13, id(&Block::RED_STAINED_GLASS)),
        (1, 1, 1, id(&Block::GLASS)),
        (2, 1, 1, id(&Block::ICE)),
        (3, 1, 1, id(&Block::BLUE_STAINED_GLASS_PANE)),
        (4, 1, 1, id(&Block::SLIME_BLOCK)),
        (5, 1, 1, id(&Block::HONEY_BLOCK)),
    ]);
    scene
}

/// `translucent_quad.glsl` makes of every compact quad the vertices the
/// vertex path meshes, bit for bit: read back from `translucent_check.comp`,
/// which includes it as `translucent.vert` does, for a scene meshed both
/// ways (the nether's face shading, so the cardinal factors count).
#[test]
fn compact_translucent_quads_expand_on_the_gpu_as_meshed() {
    use melon_world::block_models::BlockModels;
    use melon_world::dimension::CardinalLight;

    let root = melon_assets::assets::default_root();
    if !root.join("minecraft/blockstates/stone.json").exists() {
        return;
    }
    let _serial = serial();
    messages().clear();
    let (models, _) = BlockModels::bake(&root, Vec::new(), 16384);
    let fluids = fluid_sprites(&models);
    let cardinal = CardinalLight::Nether.relative();
    let (expected, quads) = translucent_meshes(&models, &fluids, cardinal);
    assert_eq!(expected.len(), quads.len() * 4);
    assert!(quads.len() > 100 && quads.iter().any(|q| !q.is_fluid()));

    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 1).expect("frames");
    let words = translucent_check(
        &layer,
        (&mut frames, &queue),
        (&models, &fluids, cardinal),
        &quads,
        expected.len(),
    );
    for (i, v) in expected.iter().enumerate() {
        let got = &words[i * 8..i * 8 + 7];
        let want = [
            v.pos[0].to_bits(),
            v.pos[1].to_bits(),
            v.pos[2].to_bits(),
            v.uv[0].to_bits(),
            v.uv[1].to_bits(),
            u32::from_le_bytes(v.color),
            u32::from(v.light[0]) | u32::from(v.light[1]) << 8,
        ];
        assert_eq!(got, want, "vertex {i} of quad {:?}", quads[i / 4]);
    }

    layer.wait_idle().expect("idle");
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// The fluids' sprites in `models`' atlas.
fn fluid_sprites(
    models: &melon_world::block_models::BlockModels,
) -> melon_world::fluid::FluidSprites {
    use melon_world::fluid::FluidSprites;
    let sprite = |id: &str| models.sprite(id).unwrap_or([0.0; 4]);
    FluidSprites {
        water_still: sprite(FluidSprites::TEXTURES[0]),
        water_flow: sprite(FluidSprites::TEXTURES[1]),
        water_overlay: sprite(FluidSprites::TEXTURES[2]),
        lava_still: sprite(FluidSprites::TEXTURES[3]),
        lava_flow: sprite(FluidSprites::TEXTURES[4]),
    }
}

/// [`translucent_scene`] meshed both ways under `cardinal` shading: the
/// vertex path's translucent vertices, and the compact quads.
fn translucent_meshes(
    models: &melon_world::block_models::BlockModels,
    fluids: &melon_world::fluid::FluidSprites,
    cardinal: [f32; 6],
) -> (
    Vec<melon_world::mesh::WorldVertex>,
    Vec<melon_world::translucent_quad::TranslucentQuad>,
) {
    use melon_world::block_tint::TintSettings;
    use melon_world::chunk::{Chunk, ChunkLight, Section};
    use melon_world::dimension::Height;
    use melon_world::terrain::{self, MeshContext, Neighborhood};
    let mut sections: Vec<Section> = (0..2).map(|_| Section::empty()).collect();
    for (x, y, z, state) in translucent_scene() {
        sections[y / 16].set(Section::index(x, y % 16, z), state);
    }
    let mut light = ChunkLight::new(Height::OVERWORLD);
    let base = Height::OVERWORLD.light_min_y() + 16;
    for y in 0..32 {
        for z in 0..16 {
            for x in 0..16 {
                light.set_layer(false, x, base + y, z, ((x + y) % 16).wrapping_as::<u8>());
                light.set_layer(true, x, base + y, z, ((z + 3 * y) % 16).wrapping_as::<u8>());
            }
        }
    }
    let chunk = Chunk::new(0, 0, sections).with_light(light);
    let neighborhood = Neighborhood::alone(&chunk);
    let tints = TintSettings::plains();
    let mesh = |compact| {
        terrain::mesh_chunk(
            &neighborhood,
            &MeshContext {
                models,
                fluids,
                min_y: 0,
                smooth_lighting: true,
                cutout_leaves: true,
                cardinal,
                tints: &tints,
                pack_blocks: None,
                compact_translucent: compact,
            },
        )
    };
    let (plain, compact) = (mesh(false), mesh(true));
    let expected = plain
        .iter()
        .flat_map(|s| s.translucent.vertices.iter().copied())
        .collect();
    let quads = compact
        .iter()
        .flat_map(|s| s.translucent.quads.iter().copied())
        .collect();
    (expected, quads)
}

/// `translucent_check.comp` run over `quads`: the words of the `vertices`
/// it makes, eight each.
fn translucent_check(
    layer: &majestix_vk::Device,
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    (models, fluids, cardinal): (
        &melon_world::block_models::BlockModels,
        &melon_world::fluid::FluidSprites,
        [f32; 6],
    ),
    quads: &[melon_world::translucent_quad::TranslucentQuad],
    vertices: usize,
) -> Vec<u32> {
    use majestix_vk::{BufferDesc, Descriptor, Mapped, MemoryUse, Scope, Write};
    let slot = frames.slots().next().expect("a slot");
    let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
    let init = |bytes: &[u8]| {
        layer
            .create_buffer_init(
                queue,
                &BufferDesc::new(bytes.len() as u64, storage, MemoryUse::Device),
                bytes,
            )
            .expect("buffer")
    };
    let table: Vec<crate::QuadCorner> = models.quad_corners().iter().map(|&v| v.into()).collect();
    let uvs: Vec<[f32; 2]> = models.quad_corners().iter().map(|v| v.uv).collect();
    let tables = crate::memory::compact::Tables::new(fluids);
    let buffers = [
        init(numerobis::elem::as_bytes(&table)),
        init(numerobis::elem::as_bytes(&uvs)),
        init(numerobis::elem::as_bytes(std::slice::from_ref(&tables))),
        init(numerobis::elem::as_bytes(quads)),
    ];
    let results = Mapped::<u8>::for_slot(layer, slot, vertices * 32, storage, MemoryUse::Readback)
        .expect("results");
    let (set_layout, pipeline_layout, pipeline) = compute_pipeline(
        layer,
        &[vk::DescriptorType::STORAGE_BUFFER; 5],
        48,
        &melon_base::built_shader!("translucent_check.comp"),
    );
    let writes: Vec<Write> = (0..)
        .zip(buffers.iter().copied().chain([results.buffer()]))
        .map(|(binding, buffer)| Write::new(binding, Descriptor::buffer(buffer)))
        .collect();
    let set = layer
        .create_descriptor_set(set_layout, &writes)
        .expect("set");
    let [down, up, north, south, west, east] = cardinal;
    let mut push = [0u32; 12];
    for (word, value) in push
        .iter_mut()
        .zip([down, up, north, south, west, east, 1.0, 1.0])
    {
        *word = value.to_bits();
    }
    push[8] = quads.len().wrapping_as::<u32>();

    let frame = frames.begin().expect("frame");
    let mut rec = frame.record().expect("record");
    rec.bind_compute_pipeline(pipeline);
    rec.bind_descriptor_sets(
        vk::PipelineBindPoint::COMPUTE,
        pipeline_layout,
        0,
        &[set],
        &[],
    );
    rec.push_constants(pipeline_layout, vk::ShaderStageFlags::COMPUTE, 0, &push);
    rec.dispatch((vertices.wrapping_as::<u32>()).div_ceil(64), 1, 1);
    host_read(
        &mut rec,
        Scope::new(
            vk::PipelineStageFlags2::COMPUTE_SHADER,
            vk::AccessFlags2::SHADER_WRITE,
        ),
    );
    let recorded = rec.finish().expect("finish");
    frame.submit(queue, [recorded], &[], &[]).expect("submit");
    // The next frame of the one slot: the dispatch is done.
    let frame = frames.begin().expect("frame");
    let words = le_words(results.get(&frame));
    drop(frame);
    layer.wait_idle().expect("idle");
    drop(results);
    words
}

/// `translucent.vert`'s `unorm` table holds what `R8G8B8A8_UNORM` converts
/// each byte to, bit for bit: the colour the vertex path's input reads.
#[test]
fn the_unorm_table_converts_as_the_format_does() {
    use majestix_vk::{Descriptor, ImageDesc, Mapped, MemoryUse, ViewDesc, Write};

    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("layer");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 1).expect("frames");
    let slot = frames.slots().next().expect("a slot");
    let image = layer
        .create_image(&ImageDesc::d2(
            vk::Format::R8G8B8A8_UNORM,
            256,
            1,
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
        ))
        .expect("image");
    let bytes: Vec<u8> = (0..=255u8).flat_map(|c| [c; 4]).collect();
    let region = vk::BufferImageCopy {
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        image_offset: vk::Offset3D::default(),
        image_extent: vk::Extent3D {
            width: 256,
            height: 1,
            depth: 1,
        },
    };
    let read = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
    layer
        .upload_image(&queue, image, &bytes, &[region], read)
        .expect("upload");
    let view = layer.create_image_view(&ViewDesc::d2(image)).expect("view");
    let sampler = nearest_sampler(&layer);
    let results = Mapped::<u8>::for_slot(
        &layer,
        slot,
        256 * 4,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        MemoryUse::Readback,
    )
    .expect("results");
    let (set_layout, pipeline_layout, pipeline) = compute_pipeline(
        &layer,
        &[
            vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            vk::DescriptorType::STORAGE_BUFFER,
        ],
        0,
        &melon_base::built_shader!("unorm_check.comp"),
    );
    let set = layer
        .create_descriptor_set(
            set_layout,
            &[
                Write::new(0, Descriptor::sampled(view, sampler)),
                Write::new(1, Descriptor::buffer(results.buffer())),
            ],
        )
        .expect("set");
    let frame = frames.begin().expect("frame");
    let mut rec = frame.record().expect("record");
    rec.bind_compute_pipeline(pipeline);
    rec.bind_descriptor_sets(
        vk::PipelineBindPoint::COMPUTE,
        pipeline_layout,
        0,
        &[set],
        &[],
    );
    rec.dispatch(4, 1, 1);
    let recorded = rec.finish().expect("finish");
    frame.submit(&queue, [recorded], &[], &[]).expect("submit");
    let frame = frames.begin().expect("frame");
    let table = crate::memory::compact::Tables::new(&melon_world::fluid::FluidSprites {
        water_still: [0.0; 4],
        water_flow: [0.0; 4],
        water_overlay: [0.0; 4],
        lava_still: [0.0; 4],
        lava_flow: [0.0; 4],
    });
    let got = le_words(results.get(&frame));
    let want: Vec<u32> = table.unorm.iter().map(|f| f.to_bits()).collect();
    assert_eq!(got, want);
    drop(frame);
    layer.wait_idle().expect("idle");
    drop(results);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// Writes a small pack's files into a folder of its own and compiles it.
/// The preludes with the features of the device the tests make (`GAME`'s).
fn pack_geometry() -> melon_shaderpack::load::Geometry<'static> {
    melon_shaderpack::load::Geometry {
        features: &["CUSTOM_IMAGES", "COMPUTE_SHADERS"],
        ..crate::pack::prelude::geometry()
    }
}

fn test_pack(name: &str, files: &[(&str, &str)]) -> melon_shaderpack::ir::CompiledPack {
    let dir = std::env::temp_dir().join(format!("melon-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        std::fs::write(path, text).expect("file");
    }
    let mut pack = melon_shaderpack::pack::ShaderPack::open(&dir).expect("pack");
    let progress = melon_shaderpack::load::Progress::default();
    let compiled = melon_shaderpack::load::compile(
        &mut pack,
        &std::collections::HashMap::default(),
        &pack_geometry(),
        &progress,
    )
    .expect("compiled");
    let _ = std::fs::remove_dir_all(&dir);
    compiled
}

/// A pack with shadow programs builds a shadow pipeline for every kind the
/// shadow pass draws, the compact translucent quads (water) among them,
/// with no validation message; vertex kinds it never draws get none.
#[test]
fn a_packs_shadow_pass_has_a_pipeline_for_compact_water() {
    use crate::RenderLayer as L;
    use crate::pack::prelude::DrawKind as K;
    use crate::pipeline::world::Mode as M;
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    let compiled = test_pack(
        "pack-shadow-compact",
        &[
            (
                "shaders/shadow.vsh",
                "#version 120\nattribute vec4 mc_Entity;\nvarying float water;\nvoid main() { gl_Position = ftransform(); water = float(mc_Entity.x == 8.0); }\n",
            ),
            (
                "shaders/shadow.fsh",
                "#version 120\nvarying float water;\nvoid main() { gl_FragData[0] = vec4(water); }\n",
            ),
            ("shaders/final.vsh", VERTEX),
            (
                "shaders/final.fsh",
                "#version 120\nuniform sampler2D colortex0;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = texture2D(colortex0, texcoord); }\n",
            ),
        ],
    );
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let extent = vk::Extent2D {
        width: 64,
        height: 48,
    };
    let pack = built_pack((&pack_setup(&layer, &frames), &queue), compiled, extent);
    let water = (L::Translucent, M::TranslucentTerrain, K::Compact, false);
    assert!(pack.shadow_pipeline_for(water).is_some(), "compact water");
    let blocks = (L::Translucent, M::TranslucentTerrain, K::Blocks, false);
    assert!(
        pack.shadow_pipeline_for(blocks).is_some(),
        "translucent blocks"
    );
    let multi = (L::Translucent, M::TranslucentTerrain, K::BlocksMulti, false);
    assert!(
        pack.shadow_pipeline_for(multi).is_none(),
        "the camera's multi-draws"
    );

    layer.wait_idle().expect("idle");
    drop(pack);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// A pack reading the 1.17+ matrices in its fragment stages (the camera's
/// and the shadow pass's) and `alphaTestRef` under an `alphaTest` other
/// than `GREATER` gets its pipelines, its fragment specialized, under
/// validation.
#[test]
fn a_packs_fragment_stages_read_the_matrices() {
    use crate::RenderLayer as L;
    use crate::pack::prelude::DrawKind as K;
    use crate::pipeline::world::Mode as M;
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    const MATRICES: &str = "#version 150\nuniform mat4 modelViewMatrix;\nuniform mat4 projectionMatrix;\nuniform float alphaTestRef;\nout vec4 color;\nvoid main() { color = projectionMatrix * modelViewMatrix * vec4(gl_FragCoord.xy, alphaTestRef, 1.0); }\n";
    let compiled = test_pack(
        "pack-fragment-matrices",
        &[
            (
                "shaders/shaders.properties",
                "alphaTest.gbuffers_terrain=LESS 0.5\nalphaTest.shadow=off\n",
            ),
            ("shaders/gbuffers_terrain.vsh", VERTEX),
            ("shaders/gbuffers_terrain.fsh", MATRICES),
            ("shaders/shadow.vsh", VERTEX),
            ("shaders/shadow.fsh", MATRICES),
            ("shaders/final.vsh", VERTEX),
            (
                "shaders/final.fsh",
                "#version 120\nuniform sampler2D colortex0;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = texture2D(colortex0, texcoord); }\n",
            ),
        ],
    );
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let extent = vk::Extent2D {
        width: 64,
        height: 48,
    };
    let pack = built_pack((&pack_setup(&layer, &frames), &queue), compiled, extent);
    let solid = (L::Terrain, M::Solid, K::Terrain, false);
    assert!(pack.shadow_pipeline_for(solid).is_some(), "the shadow pass");

    layer.wait_idle().expect("idle");
    drop(pack);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// `size.buffer.colortex4=0.5 0.5`: the composite writing it draws half
/// the screen's pixels, and `final` reads it stretched over the screen.
#[test]
fn a_packs_sized_buffer_draws_at_its_size() {
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    let compiled = test_pack(
        "pack-sized-buffer",
        &[
            (
                "shaders/shaders.properties",
                "size.buffer.colortex4=0.5 0.5\n",
            ),
            ("shaders/composite.vsh", VERTEX),
            (
                "shaders/composite.fsh",
                "#version 120\n/* DRAWBUFFERS:4 */\nvoid main() { gl_FragData[0] = vec4(gl_FragCoord.x / 32.0, 0.0, 0.0, 1.0); }\n",
            ),
            ("shaders/final.vsh", VERTEX),
            (
                "shaders/final.fsh",
                "#version 120\nuniform sampler2D colortex4;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = vec4(texture2D(colortex4, texcoord).r, 0.0, 0.0, 1.0); }\n",
            ),
        ],
    );
    let (width, height) = (64u32, 48u32);
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let extent = vk::Extent2D { width, height };
    let mut pack = built_pack((&pack_setup(&layer, &frames), &queue), compiled, extent);
    let out = ComposeTarget::new(&layer, extent);
    let frame = frames.begin().expect("frame");
    pack.prepare(&frame, None, (1.0, &[[0; 4]; 64]));
    let mut rec = frame.record().expect("record");
    let set = pack
        .record(&mut rec, frame.slot().index() as usize, [0.0; 4])
        .expect("the compose's set");
    out.record(&mut rec, set);
    let recorded = rec.finish().expect("finish");
    frame.submit(&queue, [recorded], &[], &[]).expect("submit");
    let pixels = read_back(
        &layer,
        (&mut frames, &queue),
        out.image,
        (0, 0),
        (width, height),
    );
    // The screen's middle reads the half-size buffer's texel 16: 16.5 / 32.
    let red = f32::from(pixels.get_pixel(width / 2, height / 2).0[0]);
    assert!(
        (red - 0.516 * 255.0).abs() <= 6.0,
        "{red}: not drawn at half the size"
    );

    pack.destroy();
    let main_pass = out.retire(&layer);
    layer.wait_idle().expect("idle");
    drop(main_pass);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// `shadowcolor0Mipmap`: the map gets its mips after the shadow pass and
/// reads through the mipmapped sampler, under validation.
#[test]
fn a_packs_shadow_colour_gets_its_mips() {
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    let compiled = test_pack(
        "pack-shadow-mips",
        &[
            ("shaders/shadow.vsh", VERTEX),
            (
                "shaders/shadow.fsh",
                "#version 120\nconst bool shadowcolor0Mipmap = true;\nvoid main() { gl_FragData[0] = vec4(1.0); }\n",
            ),
            ("shaders/final.vsh", VERTEX),
            (
                "shaders/final.fsh",
                "#version 120\nconst bool shadowcolor0Mipmap = true;\nuniform sampler2D shadowcolor0;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = texture2DLod(shadowcolor0, texcoord, 20.0); }\n",
            ),
        ],
    );
    assert!(compiled.settings.shadowcolor_mipmap[0]);
    let (width, height) = (64u32, 48u32);
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let extent = vk::Extent2D { width, height };
    let mut pack = built_pack((&pack_setup(&layer, &frames), &queue), compiled, extent);
    let out = ComposeTarget::new(&layer, extent);
    for _ in 0..2 {
        let frame = frames.begin().expect("frame");
        pack.prepare(&frame, None, (1.0, &[[0; 4]; 64]));
        let mut rec = frame.record().expect("record");
        let set = pack
            .record(&mut rec, frame.slot().index() as usize, [0.0; 4])
            .expect("the compose's set");
        out.record(&mut rec, set);
        let recorded = rec.finish().expect("finish");
        frame.submit(&queue, [recorded], &[], &[]).expect("submit");
    }
    let maps = pack.shadow_colour_mipmapped(0);
    assert_eq!(maps, Some(true), "shadowcolor0 made with mips");

    pack.destroy();
    let main_pass = out.retire(&layer);
    layer.wait_idle().expect("idle");
    drop(main_pass);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// A pack reading its shadow maps every way the format has (`sampler2D`
/// linear and nearest, a filtering `sampler2DShadow`, shadowcolor nearest)
/// gets its sets made, under validation.
#[test]
fn a_pack_reads_its_shadow_maps_linear_or_nearest() {
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    for nearest in [false, true] {
        let constants = if nearest {
            "const bool shadowtex0Nearest = true;\nconst bool shadowcolor0Nearest = true;\n"
        } else {
            ""
        };
        let composite = format!(
            "#version 120\n{constants}const bool shadowHardwareFiltering1 = true;\nuniform sampler2D shadowtex0;\nuniform sampler2DShadow shadowtex1;\nuniform sampler2D shadowcolor0;\nvarying vec2 texcoord;\nvoid main() {{ gl_FragData[0] = vec4(texture2D(shadowtex0, texcoord).r, shadow2D(shadowtex1, vec3(texcoord, 0.5)).r, texture2D(shadowcolor0, texcoord).r, 1.0); }}\n"
        );
        let compiled = test_pack(
            "pack-shadow-reads",
            &[
                ("shaders/shadow.vsh", VERTEX),
                (
                    "shaders/shadow.fsh",
                    "#version 120\nvoid main() { gl_FragData[0] = vec4(1.0); }\n",
                ),
                ("shaders/composite.vsh", VERTEX),
                ("shaders/composite.fsh", &composite),
                ("shaders/final.vsh", VERTEX),
                (
                    "shaders/final.fsh",
                    "#version 120\nuniform sampler2D colortex0;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = texture2D(colortex0, texcoord); }\n",
                ),
            ],
        );
        assert_eq!(compiled.settings.shadowtex_nearest[0], nearest);
        let _serial = serial();
        messages().clear();
        let gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.device().expect("majestix-vk device");
        let frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
        let extent = vk::Extent2D {
            width: 64,
            height: 48,
        };
        let pack = built_pack((&pack_setup(&layer, &frames), &queue), compiled, extent);
        layer.wait_idle().expect("idle");
        drop(pack);
        drop(frames);
        drop(queue);
        drop(layer);
        assert_clean();
    }
}

/// `extent` as majestix-core names it.
fn neutral(extent: vk::Extent2D) -> majestix_core::desc::Extent {
    majestix_core::desc::Extent::new(extent.width, extent.height)
}

/// What a pack test makes its [`crate::pack::PackGpu`] with.
fn pack_setup<'a>(
    layer: &'a majestix_vk::Device,
    frames: &'a majestix_vk::Frames,
) -> crate::pack::Setup<'a, Vk> {
    let depth = find_depth_format(layer).expect("depth format");
    crate::pack::Setup {
        device: layer,
        frames,
        depth_format: majestix_vk::format::to_desc(depth).expect("a neutral depth format"),
        max_samplers: 16,
        max_attachments: 8,
        independent_blend: true,
        code: crate::pack::spirv,
    }
}

/// `compiled` on the GPU, its textures uploaded on `queue`.
fn new_pack(
    setup: &crate::pack::Setup<'_, Vk>,
    compiled: melon_shaderpack::ir::CompiledPack,
    queue: &majestix_vk::Queue,
) -> crate::pack::PackGpu<Vk> {
    let (pack, inits) =
        crate::pack::PackGpu::new(setup, std::sync::Arc::new(compiled)).expect("pack");
    melon_base::gfx::vulkan::texture_update::submit_now(setup.device, queue, &inits)
        .expect("the pack's textures");
    pack
}

/// `compiled` on the GPU with every pipeline built, sized to `extent`, in
/// the overworld.
fn built_pack(
    (setup, queue): (&crate::pack::Setup<'_, Vk>, &majestix_vk::Queue),
    compiled: melon_shaderpack::ir::CompiledPack,
    extent: vk::Extent2D,
) -> crate::pack::PackGpu<Vk> {
    let mut pack = new_pack(setup, compiled, queue);
    while !pack
        .build(std::time::Duration::from_secs(1))
        .expect("pipelines")
    {}
    pack.resize(neutral(extent)).expect("resize");
    pack.set_dimension("minecraft:overworld");
    pack
}

/// A frame's image, and the pass composing a pack's last image into it.
struct ComposeTarget {
    pass: majestix_vk::Pass,
    compose: majestix_vk::Pipeline,
    image: majestix_vk::Image,
    view: majestix_vk::ImageView,
    target: majestix_vk::Target,
    extent: vk::Extent2D,
}

impl ComposeTarget {
    fn new(layer: &majestix_vk::Device, extent: vk::Extent2D) -> Self {
        use majestix_vk::{Attachment, ImageDesc, Target, ViewDesc};
        let color = vk::Format::R8G8B8A8_UNORM;
        let pass =
            majestix_vk::Pass::new(layer, &[Attachment::cleared(color)], None).expect("pass");
        let compose = crate::pipeline::compose::create::<majestix_vk::Vulkan>(
            layer,
            melon_base::gfx::vulkan::pipeline::formats(color, None).expect("formats"),
            spirv::code,
        )
        .expect("compose");
        let image = layer
            .create_image(&ImageDesc::d2(
                color,
                extent.width,
                extent.height,
                vk::ImageUsageFlags::COLOR_ATTACHMENT
                    | vk::ImageUsageFlags::SAMPLED
                    | vk::ImageUsageFlags::TRANSFER_SRC,
            ))
            .expect("main");
        let view = layer.create_image_view(&ViewDesc::d2(image)).expect("view");
        let target = Target::new(&pass, &[view], None).expect("target");
        Self {
            pass,
            compose,
            image,
            view,
            target,
            extent,
        }
    }

    /// The pack's last image (`set`) composed into the image, left sampled.
    fn record(&self, rec: &mut majestix_vk::Recording<'_>, set: majestix_vk::DescriptorSet) {
        use majestix_vk::{Barriers, ImageBarrier, Scope};
        let attachment = Scope::new(
            vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
            vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
        );
        let sampled = Scope::new(
            vk::PipelineStageFlags2::ALL_COMMANDS,
            vk::AccessFlags2::SHADER_READ,
        );
        rec.barrier(&Barriers {
            images: &[ImageBarrier::whole(
                self.image,
                sampled,
                attachment,
                vk::ImageLayout::UNDEFINED,
                vk::ImageLayout::ATTACHMENT_OPTIMAL,
            )],
            ..Barriers::default()
        });
        {
            let clear = [vk::ClearValue {
                color: vk::ClearColorValue { float32: [0.0; 4] },
            }];
            let mut ip = rec.begin_pass(&self.target, &clear);
            full_view(&mut ip, self.extent);
            ip.bind_pipeline(self.compose);
            majestix_core::backend::Commands::bind_set(&mut ip, 0, &set, &[]);
            majestix_core::backend::Commands::push(&mut ip, 0, &[1.0f32]);
            ip.draw(3, 1, 0, 0);
        }
        rec.barrier(&Barriers {
            images: &[ImageBarrier::whole(
                self.image,
                attachment,
                sampled,
                vk::ImageLayout::ATTACHMENT_OPTIMAL,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            )],
            ..Barriers::default()
        });
    }

    /// Retires all but the pass, which the caller drops once the device is idle.
    fn retire(self, layer: &majestix_vk::Device) -> majestix_vk::Pass {
        layer.retire(self.compose);
        drop(self.target);
        layer.retire(self.view);
        layer.retire(self.image);
        self.pass
    }
}

/// Melon's world draw, empty: the projection a pack's prelude undoes.
fn test_world_draw() -> crate::WorldDraw {
    crate::WorldDraw {
        chunks: Vec::new(),
        cutout: Vec::new(),
        translucent: Vec::new(),
        sections: Vec::new(),
        atlas: melon_base::gfx::TextureId(0),
        view: glam::Mat4::IDENTITY,
        eye: glam::DVec3::new(0.0, 64.0, 0.0),
        game_time: 0.0,
        fov_y_degrees: 70.0,
        hand_fov_y_degrees: 70.0,
        far: 256.0,
        ambient: [1.0; 3],
        lightmap: melon_world::lightmap::LightmapParams::overworld([1.0; 3], 0.5),
        fog: melon_world::fog::FogData::NONE,
        cardinal: [1.0; 6],
        distortion: glam::Mat4::IDENTITY,
        bob: glam::Mat4::IDENTITY,
        section_slots: 0,
        pack: crate::PackWorld::default(),
    }
}

/// A quad's six indices.
fn quad_indices(layer: &majestix_vk::Device, queue: &majestix_vk::Queue) -> majestix_vk::Buffer {
    layer
        .create_buffer_init(
            queue,
            &majestix_vk::BufferDesc::new(
                12,
                vk::BufferUsageFlags::INDEX_BUFFER,
                majestix_vk::MemoryUse::Device,
            ),
            &[0u16, 1, 2, 0, 2, 3],
        )
        .expect("indices")
}

/// A red model quad in front of the eye, its lower edge on the horizon.
fn model_quad(layer: &majestix_vk::Device, queue: &majestix_vk::Queue) -> majestix_vk::Buffer {
    use majestix_vk::{BufferDesc, MemoryUse};
    use melon_world::mesh::WorldVertex;
    let vertex = |x: f32, y: f32| WorldVertex {
        pos: [x, y, -2.0],
        uv: [0.0, 0.0],
        color: [255, 0, 0, 255],
        light: [240, 240],
        face: 0,
        block_id: 0,
    };
    let quad = [
        vertex(-1.0, 0.0),
        vertex(1.0, 0.0),
        vertex(1.0, 1.0),
        vertex(-1.0, 1.0),
    ];
    layer
        .create_buffer_init(
            queue,
            &BufferDesc::new(
                std::mem::size_of_val(&quad) as u64,
                vk::BufferUsageFlags::VERTEX_BUFFER | vk::BufferUsageFlags::STORAGE_BUFFER,
                MemoryUse::Device,
            ),
            &quad,
        )
        .expect("vertices")
}

/// A red particle in front of the eye, its lower edge on the horizon.
fn particle_quad(layer: &majestix_vk::Device, queue: &majestix_vk::Queue) -> majestix_vk::Buffer {
    use majestix_vk::{BufferDesc, MemoryUse};
    use melon_world::particle::mesh::ParticleQuad;
    let mut quad = [ParticleQuad::new(
        [0.0, 0.5, -2.0],
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [240, 240],
    )];
    let mut scratch = Vec::new();
    // Right, then up: half the quad's width and height.
    ParticleQuad::encode_axes(&mut quad, &[1.0, 0.0, 0.0, 0.0, 0.5, 0.0], &mut scratch);
    layer
        .create_buffer_init(
            queue,
            &BufferDesc::new(
                std::mem::size_of_val(&quad) as u64,
                vk::BufferUsageFlags::VERTEX_BUFFER,
                MemoryUse::Device,
            ),
            &quad,
        )
        .expect("particles")
}

/// A test quad drawn through a pack's gbuffers program.
struct PackQuad {
    /// The program's slot: layer, mode, kind, block entities.
    program: (
        crate::RenderLayer,
        pipeline::world::Mode,
        crate::pack::prelude::DrawKind,
        bool,
    ),
    /// What the pack has to draw it with.
    expect: &'static str,
    /// Its vertices, and the binding they go to.
    vertices: (majestix_vk::Buffer, u32),
    /// The model prelude's vertex set (set 4), for models.
    vertex_set: Option<majestix_vk::DescriptorSet>,
    /// Melon's globals (set 3), for lines: the screen's size.
    globals: Option<majestix_vk::DescriptorSet>,
    indices: majestix_vk::Buffer,
}

/// One frame: `quad` through the pack's gbuffers, the pack's frame around
/// it, and the compose into `out`.
fn draw_pack_quad(
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    pack: &mut crate::pack::PackGpu<Vk>,
    (world, view_proj): (&crate::WorldDraw, glam::Mat4),
    quad: &PackQuad,
    out: &ComposeTarget,
) {
    use crate::PassStart;
    use crate::pack::gbuffers::OPAQUE;
    use majestix_core::backend::Commands;
    let aspect = out.extent.width.nearest_as::<f32>() / out.extent.height.nearest_as::<f32>();
    let frame = frames.begin().expect("frame");
    let slot = frame.slot().index() as usize;
    pack.prepare(&frame, Some(world), (aspect, &[[0; 4]; 64]));
    let mut rec = frame.record().expect("record");
    let pf = pack
        .begin_frame(&mut rec, slot, [0.0, 0.0, 1.0, 1.0])
        .expect("a frame");
    let (gtarget, colors, gdepth) = pack.gbuffers_target(&pf, OPAQUE).expect("a target");
    pack.set_drawing(Some((&pf, OPAQUE)));
    {
        let mut scene = crate::pass::scene::ScenePass::<majestix_vk::Vulkan>::pack(
            &mut rec,
            colors.to_vec(),
            Some(gdepth),
        );
        scene.begin(
            PassStart::ResumeKeep,
            &crate::pass::scene::Into::Pack(gtarget),
        );
        let ip = scene.in_pass();
        full_view(ip, out.extent);
        let pipeline = pack.pipeline_for(quad.program).expect(quad.expect);
        ip.bind_pipeline(pipeline);
        if let Some(set) = quad.vertex_set {
            Commands::bind_set(ip, 4, &set, &[]);
        }
        if let Some(set) = quad.globals {
            Commands::bind_set(ip, 3, &set, &[]);
        }
        let sets = pack.sets_for(pipeline).expect("sets 5 and 6");
        Commands::bind_sets(ip, 5, &sets);
        let mut push = view_proj.to_cols_array().to_vec();
        push.extend([1.0, 1.0, 1.0, 1.0]); // ambient
        push.extend([0.0; 4]); // params
        push.extend([0.0; 4]); // offset
        push.extend([0.0; 4]); // view: the base vertex 0
        Commands::push(ip, 0, &push);
        let (vertices, binding) = quad.vertices;
        ip.bind_vertex_buffers(binding, &[(vertices, 0)]);
        ip.bind_index_buffer(quad.indices, 0, vk::IndexType::UINT16);
        ip.draw_indexed(6, 1, 0, 0, 0);
        scene.finish();
    }
    pack.set_drawing(None);
    pack.after_opaque(&mut rec, &pf);
    let set = pack.end_frame(&mut rec, &pf).expect("the compose's set");
    out.record(&mut rec, set);
    let recorded = rec.finish().expect("finish");
    frame.submit(queue, [recorded], &[], &[]).expect("submit");
}

/// The quad from y 0 to 1 at z -2 shows `what` (red) where Melon's
/// projection puts it, and below it gcolor's clear, the fog's.
fn assert_quad_lands(pixels: &image::RgbaImage, view_proj: glam::Mat4, what: &str) {
    let (width, height) = pixels.dimensions();
    let on_screen = |x: f32, y: f32| {
        let clip = view_proj * glam::Vec4::new(x, y, -2.0, 1.0);
        let ndc = clip.truncate() / clip.w;
        (
            f32::midpoint(ndc.x, 1.0) * width.nearest_as::<f32>(),
            f32::midpoint(ndc.y, 1.0) * height.nearest_as::<f32>(),
        )
    };
    let (_, top) = on_screen(0.0, 1.0);
    let (_, bottom) = on_screen(0.0, 0.0);
    assert!(top < bottom, "Melon's projection: y up is a smaller row");
    let inside = pixels
        .get_pixel(width / 2, f32::midpoint(top, bottom).saturating_as::<u32>())
        .0;
    assert_eq!(inside, [255, 0, 0, 255], "{what}");
    let below = pixels
        .get_pixel(
            width / 2,
            (bottom.saturating_as::<u32>() + 3).min(height - 1),
        )
        .0;
    assert_eq!(below, [0, 0, 255, 255], "gcolor's clear, the fog's");
}

/// A pack's full-screen passes against GL's conventions: rows bottom
/// first and the compose turning them upright, `gl_FragCoord` agreeing
/// with the texture coordinates, a pass reading what the one before it
/// wrote (the ping-pong), a buffer kept from frame to frame (`Clear`
/// off, its one flip a frame alternating the frames' starts), mips made
/// before the pass that wants them, and `viewWidth`.
#[test]
fn a_pack_runs_as_gl_lays_its_images_out() {
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    let compiled = test_pack(
        "pack-gpu",
        &[
            ("shaders/composite.vsh", VERTEX),
            ("shaders/composite1.vsh", VERTEX),
            ("shaders/composite2.vsh", VERTEX),
            ("shaders/final.vsh", VERTEX),
            (
                "shaders/composite.fsh",
                "#version 120\nuniform float viewHeight;\nvarying vec2 texcoord;\n/* DRAWBUFFERS:13 */\nvoid main() {\n    gl_FragData[0] = vec4(texcoord.y, gl_FragCoord.y / viewHeight, 0.0, 1.0);\n    float checker = mod(floor(gl_FragCoord.x) + floor(gl_FragCoord.y), 2.0);\n    gl_FragData[1] = vec4(vec3(checker), 1.0);\n}\n",
            ),
            (
                "shaders/composite1.fsh",
                "#version 120\nconst bool colortex3MipmapEnabled = true;\nuniform sampler2D colortex1;\nuniform sampler2D colortex3;\nvarying vec2 texcoord;\n/* DRAWBUFFERS:1 */\nvoid main() {\n    vec4 c = texture2D(colortex1, texcoord);\n    float mip = texture2DLod(colortex3, vec2(0.5), 20.0).r;\n    gl_FragData[0] = vec4(c.x, (c.y + mip) * 0.5, 0.0, 1.0);\n}\n",
            ),
            (
                "shaders/composite2.fsh",
                "#version 120\nconst bool colortex2Clear = false;\nuniform sampler2D colortex2;\nuniform float viewWidth;\nvarying vec2 texcoord;\n/* DRAWBUFFERS:2 */\nvoid main() {\n    gl_FragData[0] = texture2D(colortex2, texcoord) + vec4(0.25 * step(63.5, viewWidth));\n}\n",
            ),
            (
                "shaders/final.fsh",
                "#version 120\nuniform sampler2D colortex1;\nuniform sampler2D colortex2;\nvarying vec2 texcoord;\nvoid main() {\n    vec4 c = texture2D(colortex1, texcoord);\n    gl_FragColor = vec4(c.x, c.y, texture2D(colortex2, texcoord).r, 1.0);\n}\n",
            ),
        ],
    );
    let (width, height) = (64u32, 48u32);
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let setup = pack_setup(&layer, &frames);
    let mut pack = new_pack(&setup, compiled, &queue);
    let mut steps = 0;
    while !pack.build(std::time::Duration::ZERO).expect("pipelines") {
        steps += 1;
    }
    assert_eq!(
        steps + 1,
        pack.built().1,
        "one pipeline a step at no budget"
    );
    let extent = vk::Extent2D { width, height };
    pack.resize(neutral(extent)).expect("resize");

    // The frame's image, and a pass like the scene's to compose into.
    let out = ComposeTarget::new(&layer, extent);
    for _ in 0..3 {
        let frame = frames.begin().expect("frame");
        pack.prepare(&frame, None, (1.0, &[[0; 4]; 64]));
        let mut rec = frame.record().expect("record");
        let set = pack
            .record(&mut rec, frame.slot().index() as usize, [0.0; 4])
            .expect("the compose's set");
        out.record(&mut rec, set);
        let recorded = rec.finish().expect("finish");
        frame.submit(&queue, [recorded], &[], &[]).expect("submit");
    }
    let pixels = read_back(
        &layer,
        (&mut frames, &queue),
        out.image,
        (0, 0),
        (width, height),
    );

    let near = |got: u8, want: f32, what: &str, row: u32| {
        let want = (want * 255.0).round();
        assert!(
            (f32::from(got) - want).abs() <= 3.0,
            "{what} at row {row}: {got}, not {want}"
        );
    };
    for row in [0, 1, height / 2, height - 1] {
        let p = pixels.get_pixel(width / 2, row).0;
        // The composed image's top row is GL's last.
        let gl_row = (height - 1 - row).nearest_as::<f32>();
        let v = (gl_row + 0.5) / height.nearest_as::<f32>();
        near(p[0], v, "the texture coordinate", row);
        near(
            p[1],
            f32::midpoint(v, 0.5),
            "gl_FragCoord with the mips' average",
            row,
        );
        near(p[2], 0.75, "three frames kept", row);
    }

    pack.destroy();
    let main_pass = out.retire(&layer);
    layer.wait_idle().expect("idle");
    drop(main_pass);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// The pack in `MELON_SHADERPACK` (local only): its full-screen passes
/// build and run a few frames in every dimension, the layer silent.
#[test]
fn the_local_test_pack_runs_its_passes() {
    let Some(path) = std::env::var_os("MELON_SHADERPACK") else {
        eprintln!("MELON_SHADERPACK not set: skipped");
        return;
    };
    let mut pack =
        melon_shaderpack::pack::ShaderPack::open(std::path::Path::new(&path)).expect("pack");
    let progress = melon_shaderpack::load::Progress::default();
    let compiled = melon_shaderpack::load::compile(
        &mut pack,
        &std::collections::HashMap::default(),
        &pack_geometry(),
        &progress,
    )
    .expect("compiled");
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let setup = pack_setup(&layer, &frames);
    let started = std::time::Instant::now();
    let mut pack = new_pack(&setup, compiled, &queue);
    let mut steps = 0;
    while !pack.build(std::time::Duration::ZERO).expect("pipelines") {
        steps += 1;
    }
    assert_eq!(
        steps + 1,
        pack.built().1,
        "one pipeline a step at no budget"
    );
    pack.resize(neutral(vk::Extent2D {
        width: 1280,
        height: 720,
    }))
    .expect("resize");
    eprintln!("built in {:?}", started.elapsed());
    // The vanilla three and one a datapack adds.
    for id in [
        "minecraft:overworld",
        "minecraft:the_nether",
        "minecraft:the_end",
        "mod:moon",
    ] {
        pack.set_dimension(id);
        for _ in 0..3 {
            let frame = frames.begin().expect("frame");
            pack.prepare(&frame, None, (1.0, &[[0; 4]; 64]));
            let mut rec = frame.record().expect("record");
            pack.record(
                &mut rec,
                frame.slot().index() as usize,
                [0.5, 0.6, 0.9, 1.0],
            )
            .expect("the compose's set");
            let recorded = rec.finish().expect("finish");
            frame.submit(&queue, [recorded], &[], &[]).expect("submit");
        }
    }
    layer.wait_idle().expect("idle");
    pack.destroy();
    layer.wait_idle().expect("idle");
    drop(frames);
    drop(queue);
    drop(layer);
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// A model drawn through a pack's `gbuffers_entities` as the renderer
/// draws one: Melon's vertices and push constants, the pack's program
/// rebuilding the modelview from them and projecting with GL's matrix,
/// into the gbuffers pass, then `final` and the compose. The quad lands
/// where Melon's own projection puts it, front faces kept, upright.
#[test]
fn a_model_draws_through_a_packs_gbuffers_where_vanilla_puts_it() {
    use crate::RenderLayer;
    use crate::pack::prelude::DrawKind;
    use crate::pipeline::world::Mode;
    use majestix_vk::{Descriptor, Write};
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    let compiled = test_pack(
        "pack-model",
        &[
            (
                "shaders/gbuffers_entities.vsh",
                "#version 120\nvarying vec4 color;\nvoid main() { gl_Position = ftransform(); color = gl_Color; }\n",
            ),
            (
                "shaders/gbuffers_entities.fsh",
                "#version 120\nvarying vec4 color;\nvoid main() { gl_FragData[0] = color; }\n",
            ),
            ("shaders/final.vsh", VERTEX),
            (
                "shaders/final.fsh",
                "#version 120\nuniform sampler2D colortex0;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = texture2D(colortex0, texcoord); }\n",
            ),
        ],
    );
    let extent = vk::Extent2D {
        width: 64,
        height: 48,
    };
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let mut pack = built_pack((&pack_setup(&layer, &frames), &queue), compiled, extent);
    assert!(pack.draws_world());

    let vertices = model_quad(&layer, &queue);
    let indices = quad_indices(&layer, &queue);
    let table_layout = layer
        .set_layout(&crate::memory::quad_table::LAYOUT)
        .expect("layout");
    let vertex_set = layer
        .create_descriptor_set(table_layout, &[Write::new(0, Descriptor::buffer(vertices))])
        .expect("set");

    let world = test_world_draw();
    let aspect = extent.width.nearest_as::<f32>() / extent.height.nearest_as::<f32>();
    let view_proj = melon_world::projection::world_projection(70.0, aspect, 256.0);
    let out = ComposeTarget::new(&layer, extent);
    let model = PackQuad {
        program: (RenderLayer::Entities, Mode::Opaque, DrawKind::Models, false),
        expect: "gbuffers_entities draws opaque entities",
        vertices: (vertices, 0),
        vertex_set: Some(vertex_set),
        globals: None,
        indices,
    };
    draw_pack_quad(
        (&mut frames, &queue),
        &mut pack,
        (&world, view_proj),
        &model,
        &out,
    );
    let pixels = read_back(
        &layer,
        (&mut frames, &queue),
        out.image,
        (0, 0),
        (extent.width, extent.height),
    );
    // Where Melon's projection puts the quad: above the middle row.
    assert_quad_lands(&pixels, view_proj, "the quad, its front kept");

    pack.destroy();
    let main_pass = out.retire(&layer);
    layer.retire(vertex_set);
    layer.retire(table_layout);
    layer.retire(vertices);
    layer.retire(indices);
    layer.wait_idle().expect("idle");
    drop(main_pass);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// A gbuffers program reading a buffer its pass draws into (Sildur's
/// water and colortex4) reads it as the pass found it: before the pass,
/// what `deferred` wrote is copied to the other image of the pair, the
/// one the program reads.
#[test]
fn the_water_reads_what_deferred_left_in_the_buffer_it_draws_over() {
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    let compiled = test_pack(
        "pack-snapshot",
        &[
            ("shaders/deferred.vsh", VERTEX),
            (
                "shaders/deferred.fsh",
                "#version 120\n/* DRAWBUFFERS:4 */\nvoid main() { gl_FragData[0] = vec4(0.0, 1.0, 0.0, 1.0); }\n",
            ),
            ("shaders/gbuffers_water.vsh", VERTEX),
            (
                "shaders/gbuffers_water.fsh",
                "#version 120\nuniform sampler2D colortex4;\nvarying vec2 texcoord;\n/* DRAWBUFFERS:4 */\nvoid main() { gl_FragData[0] = texture2D(colortex4, texcoord) * 0.5; }\n",
            ),
            ("shaders/final.vsh", VERTEX),
            (
                "shaders/final.fsh",
                "#version 120\nuniform sampler2D colortex4;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = texture2D(colortex4, texcoord); }\n",
            ),
        ],
    );
    let (width, height) = (32u32, 16u32);
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let setup = pack_setup(&layer, &frames);
    let mut pack = new_pack(&setup, compiled, &queue);
    while !pack
        .build(std::time::Duration::from_secs(1))
        .expect("pipelines")
    {}
    pack.resize(neutral(vk::Extent2D { width, height }))
        .expect("resize");
    pack.set_dimension("minecraft:overworld");
    let copies = pack.snapshot_copies(crate::pack::gbuffers::TRANSLUCENT);
    assert!(!copies.is_empty(), "the water's colortex4 is copied");
    assert!(copies.iter().all(|(drawn, read)| drawn != read));
    // Two frames: each start of the ping-pong once.
    for _ in 0..2 {
        let frame = frames.begin().expect("frame");
        let mut rec = frame.record().expect("record");
        pack.record(&mut rec, frame.slot().index() as usize, [0.0; 4])
            .expect("the compose's set");
        let recorded = rec.finish().expect("finish");
        frame.submit(&queue, [recorded], &[], &[]).expect("submit");
    }
    layer.wait_idle().expect("idle");
    for (_, read) in copies {
        let pixels = read_back(
            &layer,
            (&mut frames, &queue),
            read.image(),
            (0, 0),
            (width, height),
        );
        assert_eq!(
            pixels.get_pixel(width / 2, height / 2).0,
            [0, 255, 0, 255],
            "deferred's green, copied for the water to read"
        );
    }
    pack.destroy();
    layer.wait_idle().expect("idle");
    drop(frames);
    drop(queue);
    drop(layer);
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// A particle drawn through a pack's `gbuffers_particles` as the
/// renderer draws one: a `ParticleQuad` an instance at binding 1, its
/// corners made by the pack's prelude. It lands where Melon's projection
/// puts it, front kept, upright.
#[test]
fn a_particle_draws_through_a_packs_gbuffers_where_vanilla_puts_it() {
    use crate::RenderLayer;
    use crate::pack::prelude::DrawKind;
    use crate::pipeline::world::Mode;
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    let compiled = test_pack(
        "pack-particle",
        &[
            (
                "shaders/gbuffers_particles.vsh",
                "#version 120\nvarying vec4 color;\nvoid main() { gl_Position = ftransform(); color = gl_Color; }\n",
            ),
            (
                "shaders/gbuffers_particles.fsh",
                "#version 120\nvarying vec4 color;\nvoid main() { gl_FragData[0] = color; }\n",
            ),
            ("shaders/final.vsh", VERTEX),
            (
                "shaders/final.fsh",
                "#version 120\nuniform sampler2D colortex0;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = texture2D(colortex0, texcoord); }\n",
            ),
        ],
    );
    let extent = vk::Extent2D {
        width: 64,
        height: 48,
    };
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let mut pack = built_pack((&pack_setup(&layer, &frames), &queue), compiled, extent);
    assert!(pack.draws_world());

    let vertices = particle_quad(&layer, &queue);
    let indices = quad_indices(&layer, &queue);

    let world = test_world_draw();
    let aspect = extent.width.nearest_as::<f32>() / extent.height.nearest_as::<f32>();
    let view_proj = melon_world::projection::world_projection(70.0, aspect, 256.0);
    let out = ComposeTarget::new(&layer, extent);
    let particle = PackQuad {
        program: (
            RenderLayer::Particles,
            Mode::Opaque,
            DrawKind::Particles,
            false,
        ),
        expect: "gbuffers_particles draws opaque particles",
        vertices: (vertices, 1),
        vertex_set: None,
        globals: None,
        indices,
    };
    draw_pack_quad(
        (&mut frames, &queue),
        &mut pack,
        (&world, view_proj),
        &particle,
        &out,
    );
    let pixels = read_back(
        &layer,
        (&mut frames, &queue),
        out.image,
        (0, 0),
        (extent.width, extent.height),
    );
    // Where Melon's projection puts the quad: above the middle row.
    assert_quad_lands(&pixels, view_proj, "the particle, its front kept");

    pack.destroy();
    let main_pass = out.retire(&layer);
    layer.retire(vertices);
    layer.retire(indices);
    layer.wait_idle().expect("idle");
    drop(main_pass);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// A red line `width` pixels wide across the view at height `y`, depth `z`.
fn red_line(
    layer: &majestix_vk::Device,
    queue: &majestix_vk::Queue,
    (y, z, width): (f32, f32, f32),
) -> majestix_vk::Buffer {
    use majestix_vk::{BufferDesc, MemoryUse};
    use melon_world::mesh::LineSegment;
    let style = LineSegment::style([1.0, 0.0, 0.0, 1.0], width);
    let line = LineSegment::line(
        glam::Vec3::new(-1.5, y, z),
        glam::Vec3::new(1.5, y, z),
        style,
    )
    .expect("a line");
    layer
        .create_buffer_init(
            queue,
            &BufferDesc::new(
                std::mem::size_of::<LineSegment>() as u64,
                vk::BufferUsageFlags::VERTEX_BUFFER,
                MemoryUse::Device,
            ),
            &[line],
        )
        .expect("the line")
}

/// Melon's globals (set 3) for a frame of `extent`, its buffer and layout.
fn globals_set(
    layer: &majestix_vk::Device,
    queue: &majestix_vk::Queue,
    extent: vk::Extent2D,
) -> (
    majestix_vk::Buffer,
    majestix_vk::DescriptorSetLayout,
    majestix_vk::DescriptorSet,
) {
    use majestix_vk::{BufferDesc, Descriptor, MemoryUse, Write};
    let mut globals = crate::memory::globals::Globals::plain();
    globals.screen = [
        extent.width.nearest_as::<f32>(),
        extent.height.nearest_as::<f32>(),
        0.0,
        0.0,
    ];
    let buffer = layer
        .create_buffer_init(
            queue,
            &BufferDesc::new(
                std::mem::size_of_val(&globals) as u64,
                vk::BufferUsageFlags::UNIFORM_BUFFER,
                MemoryUse::Device,
            ),
            &[globals],
        )
        .expect("globals");
    let set_layout = layer
        .set_layout(&crate::memory::globals::LAYOUT)
        .expect("layout");
    let set = layer
        .create_descriptor_set(set_layout, &[Write::new(0, Descriptor::buffer(buffer))])
        .expect("set");
    (buffer, set_layout, set)
}

/// A line through a pack's `gbuffers_line` (here its fallback
/// `gbuffers_basic`): the pack places its ends, the prelude widens it on
/// screen to its width in pixels. It lands where Melon's projection puts
/// it, as thick as it says.
#[test]
fn a_line_draws_through_a_packs_gbuffers_line_at_its_width() {
    draws_a_line("pack-line", "gbuffers_basic");
}

/// A pack without `gbuffers_line` and `gbuffers_basic` draws its lines
/// through Melon's own program, as Iris through its.
#[test]
fn a_line_draws_through_melons_program_where_the_pack_has_none() {
    draws_a_line("pack-line-builtin", "gbuffers_terrain");
}

/// A red line of 6 pixels drawn through a pack whose one gbuffers program
/// is `program`, where its width puts it.
fn draws_a_line(name: &str, program: &str) {
    use crate::RenderLayer;
    use crate::pack::prelude::DrawKind;
    use crate::pipeline::world::Mode;
    const VERTEX: &str = "#version 120\nvarying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
    let (vsh, fsh) = (
        format!("shaders/{program}.vsh"),
        format!("shaders/{program}.fsh"),
    );
    let compiled = test_pack(
        name,
        &[
            (
                &vsh,
                "#version 120\nvarying vec4 color;\nvoid main() { gl_Position = ftransform(); color = gl_Color; }\n",
            ),
            (
                &fsh,
                "#version 120\nvarying vec4 color;\nvoid main() { gl_FragData[0] = color; }\n",
            ),
            ("shaders/final.vsh", VERTEX),
            (
                "shaders/final.fsh",
                "#version 120\nuniform sampler2D colortex0;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = texture2D(colortex0, texcoord); }\n",
            ),
        ],
    );
    let extent = vk::Extent2D {
        width: 64,
        height: 48,
    };
    let _serial = serial();
    messages().clear();
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
    let mut pack = built_pack((&pack_setup(&layer, &frames), &queue), compiled, extent);
    assert!(pack.draws_world());

    let (y, z, width) = (0.5, -2.0, 6.0);
    let vertices = red_line(&layer, &queue, (y, z, width));
    let (globals_buffer, globals_layout, globals_set) = globals_set(&layer, &queue, extent);
    let indices = quad_indices(&layer, &queue);

    let world = test_world_draw();
    let aspect = extent.width.nearest_as::<f32>() / extent.height.nearest_as::<f32>();
    let view_proj = melon_world::projection::world_projection(70.0, aspect, 256.0);
    let out = ComposeTarget::new(&layer, extent);
    let quad = PackQuad {
        program: (RenderLayer::Entities, Mode::Lines, DrawKind::Lines, false),
        expect: "a program draws lines",
        vertices: (vertices, 1),
        vertex_set: None,
        globals: Some(globals_set),
        indices,
    };
    draw_pack_quad(
        (&mut frames, &queue),
        &mut pack,
        (&world, view_proj),
        &quad,
        &out,
    );
    let pixels = read_back(
        &layer,
        (&mut frames, &queue),
        out.image,
        (0, 0),
        (extent.width, extent.height),
    );
    let clip = view_proj * glam::Vec4::new(0.0, y, z, 1.0);
    let row = f32::midpoint(clip.y / clip.w, 1.0) * extent.height.nearest_as::<f32>();
    let row = row.saturating_as::<u32>();
    let at = |dy: i32| {
        let r = row.saturating_add_signed(dy).min(extent.height - 1);
        pixels.get_pixel(extent.width / 2, r).0
    };
    let (red, clear) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    for dy in [-2, 0, 2] {
        assert_eq!(at(dy), red, "on the line, {dy} rows off");
    }
    for dy in [-5, 5] {
        assert_eq!(at(dy), clear, "beside its {width} pixels, {dy} rows off");
    }

    pack.destroy();
    let main_pass = out.retire(&layer);
    layer.retire(globals_set);
    layer.retire(globals_layout);
    layer.retire(globals_buffer);
    layer.retire(vertices);
    layer.retire(indices);
    layer.wait_idle().expect("idle");
    drop(main_pass);
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}
