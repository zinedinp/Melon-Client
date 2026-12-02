//! Headless Vulkan check.

use crate::{
    cull::indirect, memory::globals, memory::quad_table, pipeline, vk_util::find_depth_format,
};
use ash::vk;
use melon_base::gfx::vulkan::{api, device, features};
use miraculix::cast::Cast;
use numerobis::vulkan::ApiVersion;
use std::ffi::{CStr, CString};
use std::path::PathBuf;
use std::sync::Mutex;

static MESSAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Held by each test on the device for its whole run: [`MESSAGES`] is one
/// log for all of them.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn messages() -> std::sync::MutexGuard<'static, Vec<String>> {
    MESSAGES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn local_layer_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.vulkan/validation")
}

fn ensure_layer_search_path() {
    if std::env::var_os("VK_LAYER_PATH").is_some() {
        return;
    }
    let dir = local_layer_dir();
    if dir.join("VkLayer_khronos_validation.json").is_file() {
        // SAFETY: test-only, before the first Vulkan instance; on Unix another test reading the environment then could race (Windows serializes it).
        unsafe {
            std::env::set_var("VK_LAYER_PATH", dir);
        }
    }
}

unsafe extern "system" fn collect_messages(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _types: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT,
    _user_data: *mut std::ffi::c_void,
) -> vk::Bool32 {
    let wanted = vk::DebugUtilsMessageSeverityFlagsEXT::WARNING
        | vk::DebugUtilsMessageSeverityFlagsEXT::ERROR;
    if !severity.intersects(wanted) {
        return vk::FALSE;
    }
    // SAFETY: Vulkan's fixed-size name arrays are NUL-terminated.
    let message = unsafe { CStr::from_ptr((*data).p_message) }.to_string_lossy();
    messages().push(message.into_owned());
    vk::FALSE
}

struct Gpu {
    _entry: ash::Entry,
    instance: ash::Instance,
    debug: ash::ext::debug_utils::Instance,
    messenger: vk::DebugUtilsMessengerEXT,
    physical: vk::PhysicalDevice,
    device: ash::Device,
    /// What `device` was made from, for [`Self::adopt`].
    plan: numerobis::vulkan::Plan,
    family: u32,
    /// The layer owns `device` now, and destroys it.
    adopted: bool,
}

impl Gpu {
    /// At the version the game picks.
    unsafe fn new() -> anyhow::Result<Self> {
        // SAFETY: a test instance and device of its own; nothing else uses them.
        unsafe { Self::at(None) }
    }

    /// At `version` instead, if given: `1.0` checks the floor every path has.
    unsafe fn at(version: Option<ApiVersion>) -> anyhow::Result<Self> {
        ensure_layer_search_path();
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let entry = unsafe { melon_base::gfx::vulkan::loader::load() }?;
        let layer = c"VK_LAYER_KHRONOS_validation";
        // SAFETY: `instance` is live, and the physical device and surface are its own.
        let found = unsafe { entry.enumerate_instance_layer_properties() }?
            .iter()
            // SAFETY: Vulkan's fixed-size name arrays are NUL-terminated.
            .any(|l| unsafe { CStr::from_ptr(l.layer_name.as_ptr()) } == layer);
        anyhow::ensure!(
            found,
            "VK_LAYER_KHRONOS_validation missing. Install vulkan-validation-layers, \
             or put the Khronos layer in .vulkan/validation (VkLayer_khronos_validation.json), \
             or set VK_LAYER_PATH. See https://github.com/KhronosGroup/Vulkan-ValidationLayers"
        );

        let api = version.unwrap_or_else(|| api::instance_version(&entry));
        let app_name = c"Melon";
        let app_info = vk::ApplicationInfo::default()
            .application_name(app_name)
            .application_version(0)
            .engine_name(app_name)
            .engine_version(0)
            .api_version(api.raw());
        let layers = [layer.as_ptr()];
        let extensions = [
            ash::ext::debug_utils::NAME.as_ptr(),
            ash::khr::surface::NAME.as_ptr(),
            c"VK_EXT_layer_settings".as_ptr(),
        ];
        // Synchronization validation too: hazards between commands and
        // submissions.
        let on = 1u32.to_ne_bytes();
        let mut sync = vk::LayerSettingEXT::default()
            .layer_name(layer)
            .setting_name(c"validate_sync")
            .ty(vk::LayerSettingTypeEXT::BOOL32)
            .values(&on);
        // ash counts the bytes; a BOOL32 setting has one value.
        sync.value_count = 1;
        let sync = [sync];
        let mut settings = vk::LayerSettingsCreateInfoEXT::default().settings(&sync);
        let mut messenger_info = vk::DebugUtilsMessengerCreateInfoEXT::default()
            .message_severity(
                vk::DebugUtilsMessageSeverityFlagsEXT::WARNING
                    | vk::DebugUtilsMessageSeverityFlagsEXT::ERROR,
            )
            .message_type(
                vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                    | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                    | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
            )
            .pfn_user_callback(Some(collect_messages));
        let instance_info = vk::InstanceCreateInfo::default()
            .application_info(&app_info)
            .enabled_layer_names(&layers)
            .enabled_extension_names(&extensions)
            .push_next(&mut messenger_info)
            .push_next(&mut settings);
        // SAFETY: `instance` is live, and the physical device and surface are its own.
        let instance = unsafe { entry.create_instance(&instance_info, None) }?;
        let debug = ash::ext::debug_utils::Instance::new(&entry, &instance);
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let messenger = unsafe { debug.create_debug_utils_messenger(&messenger_info, None) }?;

        // SAFETY: `instance` is live, and the physical device and surface are its own.
        let physical = unsafe { instance.enumerate_physical_devices() }?
            .into_iter()
            .find(|&pd| {
                // SAFETY: `instance` is live, and the physical device and surface are its own.
                unsafe { instance.get_physical_device_queue_family_properties(pd) }
                    .iter()
                    .any(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            })
            .ok_or_else(|| anyhow::anyhow!("no graphics GPU found"))?;
        // SAFETY: `instance` is live, and the physical device and surface are its own.
        let family = (unsafe { instance.get_physical_device_queue_family_properties(physical) }
            .iter()
            .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .expect("graphics queue"))
        .wrapping_as::<u32>();

        let priorities = [1.0f32];
        let queue_info = vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&priorities);
        let queues = [queue_info];
        // The game's features, so the layer checks the chain it builds.
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let features = unsafe { features::probe(&instance, physical, api, &[], features::GAME) };
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let device = unsafe { device::create_with(&instance, physical, &queues, &features) }?;

        Ok(Self {
            _entry: entry,
            instance,
            debug,
            messenger,
            physical,
            device,
            plan: features.plan.clone(),
            family,
            adopted: false,
        })
    }

    /// majestix-vk's device over this one, and its queue: dropped before `self`, it destroys
    /// the device.
    unsafe fn adopt(&mut self) -> anyhow::Result<(majestix_vk::Device, majestix_vk::Queue)> {
        // SAFETY: made from `plan` on `physical` with one queue of `family`; the instance
        // outlives the layer (the caller drops it first).
        let layer = unsafe {
            majestix_vk::Device::adopt(
                &self.instance,
                self.physical,
                self.device.clone(),
                self.plan.clone(),
                &[(self.family, 1)],
            )
        }?;
        self.adopted = true;
        let queue = layer.queue(self.family, 0)?;
        Ok((layer, queue))
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: the test's own device, waited idle before it is destroyed.
        unsafe {
            if !self.adopted {
                self.device.device_wait_idle().ok();
                self.device.destroy_device(None);
            }
            self.debug
                .destroy_debug_utils_messenger(self.messenger, None);
            self.instance.destroy_instance(None);
        }
    }
}

/// Fails the test on anything the validation layer logged.
fn assert_clean() {
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// Fails on what the layer logged since the last check at `stage`, and forgets it.
fn assert_clean_at(stage: &str) {
    let mut messages = messages();
    let found = std::mem::take(&mut *messages);
    drop(messages);
    assert!(
        found.is_empty(),
        "Vulkan validation ({stage}):\n{}",
        found.join("\n")
    );
}

/// A sampler taking the nearest texel, clamped to the edge.
fn nearest_sampler(layer: &majestix_vk::Device) -> majestix_vk::Sampler {
    crate::vk_util::create_sampler(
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

/// Makes what `src` wrote visible to the host.
fn host_read(rec: &mut majestix_vk::Recording<'_>, src: majestix_vk::Scope) {
    rec.barrier(&majestix_vk::Barriers {
        memory: &[majestix_vk::MemoryBarrier {
            src,
            dst: majestix_vk::Scope::new(
                vk::PipelineStageFlags2::HOST,
                vk::AccessFlags2::HOST_READ,
            ),
        }],
        ..majestix_vk::Barriers::default()
    });
}

/// Clears each image to its colour from whatever it held, then hands them
/// all to `reader` in `layout`.
fn clear_images(
    rec: &mut majestix_vk::Recording<'_>,
    images: &[(majestix_vk::Image, [f32; 4])],
    (reader, layout): (majestix_vk::Scope, vk::ImageLayout),
) {
    use majestix_vk::{Barriers, ImageBarrier, Scope};
    let written = Scope::new(
        vk::PipelineStageFlags2::CLEAR,
        vk::AccessFlags2::TRANSFER_WRITE,
    );
    let dst = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
    let to_clear: Vec<ImageBarrier> = images
        .iter()
        .map(|&(image, _)| {
            ImageBarrier::whole(image, Scope::NONE, written, vk::ImageLayout::UNDEFINED, dst)
        })
        .collect();
    rec.barrier(&Barriers {
        images: &to_clear,
        ..Barriers::default()
    });
    for &(image, color) in images {
        rec.clear_color_image(
            image,
            dst,
            vk::ClearColorValue { float32: color },
            &[image.whole()],
        );
    }
    let cleared: Vec<ImageBarrier> = images
        .iter()
        .map(|&(image, _)| ImageBarrier::whole(image, written, reader, dst, layout))
        .collect();
    rec.barrier(&Barriers {
        images: &cleared,
        ..Barriers::default()
    });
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
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::at(version).expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
        let depth = find_depth_format(&layer).expect("depth format");
        let color = vk::Format::B8G8R8A8_UNORM;
        let passes =
            crate::setup::create_render_passes(&layer, color, depth).expect("scene passes");
        let blur_pass =
            majestix_vk::Pass::new(&layer, &[majestix_vk::Attachment::cleared(color)], None)
                .expect("blur pass");
        let tex_layout = crate::texture::create_set_layout(&layer).expect("texture set layout");
        let layouts = pipeline::world::Layouts {
            table: quad_table::create_layout(&layer).expect("quad table layout"),
            draws: indirect::create_layout(&layer).expect("draw offset layout"),
            globals: layer
                .create_descriptor_set_layout(&globals::BINDINGS)
                .expect("globals layout"),
            compact: crate::memory::compact::create_layouts(&layer).expect("compact layouts"),
        };
        let gui_layout = layer
            .create_descriptor_set_layout(&crate::gui_uniforms::BINDINGS)
            .expect("gui layout");

        let mut passes_built = screen_pipelines(
            &layer,
            (&passes.clear, &blur_pass),
            (tex_layout, gui_layout),
        );
        passes_built.extend(world_pipelines(
            &layer,
            (&passes.clear, &blur_pass),
            tex_layout,
            &layouts,
        ));

        layer.wait_idle().expect("idle after pipelines");
        drop(passes_built);
        drop((passes, blur_pass));
        drop(queue);
        drop(layer);
    }
    assert_clean();
}

/// The sky's, the UI's (the packs' GUI shaders too, where the assets are)
/// and the blur's pipelines.
fn screen_pipelines(
    layer: &majestix_vk::Device,
    (render_pass, blur_pass): (&majestix_vk::Pass, &majestix_vk::Pass),
    (tex_layout, gui_layout): (
        majestix_vk::DescriptorSetLayout,
        majestix_vk::DescriptorSetLayout,
    ),
) -> Vec<pipeline::Pass> {
    let mut built = vec![pipeline::sky::create(layer, render_pass, tex_layout).expect("sky")];
    for mode in pipeline::ui::BLENDS {
        built.push(
            pipeline::ui::create(
                layer,
                render_pass,
                tex_layout,
                gui_layout,
                mode,
                pipeline::ui::BUILT_IN,
            )
            .expect("ui"),
        );
    }
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    if assets.join("minecraft/shaders/core/text.vsh").is_file() {
        let shaders = crate::post::pack_shaders::compile_all(&assets).expect("GUI shaders");
        for shader in &shaders {
            let shaders = pipeline::ui::Shaders {
                vert: &shader.vert,
                frag: &shader.frag,
                inputs: Some(&shader.inputs),
            };
            built.extend(
                pipeline::ui::create_all(layer, render_pass, tex_layout, gui_layout, shaders)
                    .expect("pack GUI pipeline"),
            );
        }
    }
    built.push(pipeline::blur::create(layer, blur_pass, tex_layout).expect("blur x"));
    built.push(pipeline::blur::create(layer, render_pass, tex_layout).expect("blur y"));
    built
}

/// The world's pipelines: each mode in the geometries it draws.
fn world_pipelines(
    layer: &majestix_vk::Device,
    (render_pass, blur_pass): (&majestix_vk::Pass, &majestix_vk::Pass),
    tex_layout: majestix_vk::DescriptorSetLayout,
    layouts: &pipeline::world::Layouts,
) -> Vec<pipeline::Pass> {
    use pipeline::world::{Geometry, Mode};
    let world = |mode, geometry| {
        pipeline::world::create(layer, render_pass, tex_layout, layouts, mode, geometry)
    };
    let mut built = Vec::new();
    for mode in [
        Mode::Solid,
        Mode::Opaque,
        Mode::Translucent,
        Mode::Lightning,
        Mode::EnergySwirl,
        Mode::Scrolled,
        Mode::Text,
        Mode::EntityTranslucent,
        Mode::TranslucentTerrain,
        Mode::Clouds,
        Mode::Weather,
        Mode::Celestial,
        Mode::SkyDisc,
        Mode::SkyGlow,
        Mode::Crumbling,
        Mode::WaterMask,
    ] {
        built.push(world(mode, Geometry::Vertices).expect("world vertices"));
    }
    for mode in [
        Mode::Lines,
        Mode::LinesDepthBias,
        Mode::LinesTranslucent,
        Mode::LinesNoDepthWrite,
    ] {
        built.push(world(mode, Geometry::Lines).expect("lines"));
    }
    built.push(
        pipeline::world::create(
            layer,
            blur_pass,
            tex_layout,
            layouts,
            Mode::Outline,
            Geometry::Vertices,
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
        });
    }
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let depth = find_depth_format(&layer).expect("depth format");
        let color = vk::Format::B8G8R8A8_UNORM;
        let passes = crate::setup::create_render_passes(&layer, color, depth).expect("passes");
        let gui_layout = layer
            .create_descriptor_set_layout(&crate::gui_uniforms::BINDINGS)
            .expect("gui layout");
        let mut post = Post::new(&layer, &queue, color).expect("post");

        let (chains, blit) = load::load(&root);
        assert!(!chains.is_empty(), "no chains in {}", root.display());
        let failed = post.set_chains(gui_layout, chains);
        assert!(failed.is_empty(), "chains failed: {failed:?}");
        post.set_blit(&passes.clear, blit.as_ref()).expect("blit");
        let (width, height) = (640, 360);
        let depth_image = layer
            .create_image(&majestix_vk::ImageDesc::d2(
                depth,
                width,
                height,
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            ))
            .expect("depth");
        let extent = vk::Extent2D { width, height };
        post.resize(extent, &[], Some(depth_image)).expect("resize");
        post.resize(extent, &[], Some(depth_image))
            .expect("resize again");

        post.destroy();
        layer.retire(depth_image);
        layer.retire(gui_layout);
        layer.wait_idle().expect("idle");
        drop(passes);
        drop(queue);
        drop(layer);
    }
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
    ensure_layer_search_path();
    // SAFETY: `entry` holds the loaded Vulkan loader.
    let entry = unsafe { melon_base::gfx::vulkan::loader::load() }.expect("libvulkan");
    let layer = CString::new("VK_LAYER_KHRONOS_validation").unwrap();
    // SAFETY: `entry` holds the loaded Vulkan loader.
    let found = unsafe {
        entry
            .enumerate_instance_layer_properties()
            .expect("instance layers")
            .iter()
            .any(|l| CStr::from_ptr(l.layer_name.as_ptr()) == layer.as_c_str())
    };
    assert!(
        found,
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
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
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
    }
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

/// Many small textures share a few memory blocks, and once retired and
/// the device idle, their memory and sets are gone again, with validation on.
#[test]
fn textures_share_blocks_and_retire() {
    use crate::texture::{Texture, Uploader, create_set_layout};

    let _serial = serial();
    messages().clear();
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
        let layout = create_set_layout(&layer).expect("texture set layout");
        let sampler = crate::vk_util::create_sampler(
            &layer,
            vk::Filter::NEAREST,
            false,
            vk::SamplerAddressMode::CLAMP_TO_EDGE,
        )
        .expect("sampler");
        let uploader = Uploader {
            device: &layer,
            layout,
            sampler,
        };
        let before = layer.allocations().live();
        let pixel = image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
        let (textures, inits): (Vec<Texture>, Vec<_>) = (0..600)
            .map(|_| uploader.image_2d(&pixel).expect("upload"))
            .unzip();
        crate::texture_update::submit_now(&layer, &queue, &inits).expect("pixels up");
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
    }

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
    use crate::texture::{Uploader, create_set_layout};
    use crate::texture_update::{self, PendingUpdate};
    use image::{Rgba, RgbaImage};

    let _serial = serial();
    messages().clear();
    // Reading back needs `TRANSFER_SRC`, which textures don't have: the log
    // is checked before each read and cleared after it.
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, layer_queue) = gpu.adopt().expect("layer");
        let uploader = Uploader {
            device: &layer,
            layout: create_set_layout(&layer).expect("texture set layout"),
            sampler: nearest_sampler(&layer),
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
            image: flat.image,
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
            read(flat.image, 0, 0, (4, 4)),
            expected,
            "pixels plus the rewrite"
        );
        assert_eq!(
            read(mipped.image, 0, 0, (2, 2)).get_pixel(1, 1),
            &Rgba([1, 2, 3, 4])
        );
        assert_eq!(
            read(mipped.image, 1, 0, (1, 1)).get_pixel(0, 0),
            &Rgba([9, 8, 7, 6])
        );
        for (layer, face) in faces.iter().enumerate() {
            assert_eq!(
                &read(cube.image, 0, layer.wrapping_as::<u32>(), (1, 1)),
                face,
                "face {layer}"
            );
        }
        messages().clear();

        // Past the budget: all at once, in one submit.
        let (late, late_init) = uploader.image_2d(&gradient).expect("2d");
        texture_update::submit_now(&layer, &layer_queue, &[late_init]).expect("submit now");
        assert_clean_at("submitted at once");
        assert_eq!(read(late.image, 0, 0, (4, 4)), gradient);
        messages().clear();

        drop(staging);
        drop(frames);
        drop(layer_queue);
        drop(layer);
    }
    assert_clean();
}

/// Runs one empty frame on `frames` with `arena`'s copies in it.
fn mesh_frame<T: numerobis::elem::Pod>(
    frames: &mut majestix_vk::Frames,
    queue: &majestix_vk::Queue,
    arena: &mut crate::memory::mesh_arena::MeshArena<T>,
    extra: impl FnOnce(&majestix_vk::Frame<'_>, &mut majestix_vk::Recording<'_>),
) {
    use crate::memory::mesh_arena::Uploads;
    let frame = frames.begin().expect("frame");
    arena.prepare(&frame).expect("staging");
    let mut rec = frame.record().expect("record");
    crate::memory::mesh_arena::record_all(&frame, &mut rec, &mut [arena as &mut dyn Uploads]);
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
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
        let frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
        let mut arena = MeshArena::<u32>::new(
            &layer,
            &queue,
            &frames,
            Kind::Indices,
            majestix_vk::MemoryUse::DeviceMapped,
        )
        .expect("arena");
        let min = 1usize << 18;
        let words = vec![0u32; 4 * min];
        let total = |arena: &MeshArena<u32>| arena.usage().0.wrapping_as::<usize>() / 4;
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
    }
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
    use crate::memory::quad_table::{QuadSets, create_layout};
    use melon_world::mesh::TerrainQuad;

    let _serial = serial();
    messages().clear();
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
        let mut arena = MeshArena::<TerrainQuad>::new(
            &layer,
            &queue,
            &frames,
            Kind::Quads,
            majestix_vk::MemoryUse::DeviceMapped,
        )
        .expect("arena");
        let layout = create_layout(&layer).expect("quad set layout");
        let mut sets = QuadSets::new(&layer, layout);
        let block_bytes = arena.block_bytes();
        let per_block =
            (block_bytes / std::mem::size_of::<TerrainQuad>() as u64).wrapping_as::<usize>();
        let quads = vec![TerrainQuad([0; 5]); per_block + 4];
        let upload = |arena: &mut MeshArena<TerrainQuad>, n: usize| {
            arena.upload(&quads[..n]).expect("mesh upload")
        };
        let buffer =
            |arena: &MeshArena<TerrainQuad>, id: usize| arena.location(arena.slot(id).unwrap()).0;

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
        sets.sync(arena.handles()).expect("sets");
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
        sets.sync(arena.handles()).expect("sets");
        assert_eq!(sets.len(), 1, "the gone blocks' sets went stale with them");
        assert!(sets.get(spare).is_some());

        let again = upload(&mut arena, per_block);
        assert_eq!(buffer(&arena, again), spare, "the spare is filled first");
        let more = upload(&mut arena, 4);
        assert_ne!(buffer(&arena, more), spare);
        sets.sync(arena.handles()).expect("sets");
        assert!(sets.get(buffer(&arena, more)).is_some());
        assert_eq!(arena.handles().count(), 2);

        layer.wait_idle().expect("idle");
        drop(sets);
        drop(arena);
        drop(frames);
        drop(queue);
        drop(layer);
    }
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
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
        let mem_props = gpu
            .instance
            .get_physical_device_memory_properties(gpu.physical);
        let mapped_vram = mem_props.memory_types[..mem_props.memory_type_count as usize]
            .iter()
            .any(|t| {
                t.property_flags.contains(
                    vk::MemoryPropertyFlags::DEVICE_LOCAL
                        | vk::MemoryPropertyFlags::HOST_VISIBLE
                        | vk::MemoryPropertyFlags::HOST_COHERENT,
                )
            });
        let quads: Vec<TerrainQuad> = (0..1000u32)
            .map(|i| TerrainQuad([i, i * 3, i ^ 0xABCD, 7, !i]))
            .collect();
        let size = std::mem::size_of_val(quads.as_slice());
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
        for direct in [true, false] {
            let memory = if direct {
                MemoryUse::DeviceMapped
            } else {
                MemoryUse::Device
            };
            let mut arena =
                MeshArena::<TerrainQuad>::new(&layer, &queue, &frames, Kind::Quads, memory)
                    .expect("arena");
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
    }
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// One level and layer of a sampled `R8G8B8A8` image, copied back to the
/// host; leaves it in `SHADER_READ_ONLY_OPTIMAL` again. The copy itself is
/// raw: textures lack `TRANSFER_SRC`, which majestix checks.
unsafe fn read_back(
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
    // SAFETY: a live image in `source` and a live buffer of its size, both this device's.
    unsafe {
        layer.raw().cmd_copy_image_to_buffer(
            rec.raw(),
            image.raw(),
            source,
            readback.buffer().raw(),
            &[region],
        );
    }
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
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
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
        let mut occlusion = Occlusion::new(&layer, 1).expect("occlusion");
        occlusion.resize(depth, extent).expect("pyramid");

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
        layer.retire(depth);
        drop(frames);
        drop(queue);
        drop(layer);
    }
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

    fn culling(&self) -> indirect::CullingBuffers {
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
    (occlusion, buffers): (&mut crate::cull::occlusion::Occlusion, &mut CullBuffers),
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

/// `depth` cleared to `value`, then left for the compute shaders to read.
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
            vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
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
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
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
        let mut expand = Expand::new(&layer, &frames).expect("expand");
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
    }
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
        &mut crate::cull::expand::Expand,
        &mut majestix_vk::Mapped<u8>,
    ),
    buffers: crate::cull::expand::ExpandBuffers,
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
#[test]
fn the_output_pass_codes_as_keinbonus_does() {
    // Half covered, as 8 bits store it.
    const HALF: f64 = 128.0 / 255.0;
    use crate::hdr::output::{OutputPass, ToneCurve};
    use numerobis::vulkan::swapchain::{Encoding, Output, Precision};

    let _serial = serial();
    messages().clear();
    let [plain, expanded, rolled, clipped, dynamic, to_display] = output_settings();
    let mut curve = keinbonus::hdr::formats::Hdr10Plus::from_maxrgb(203.0 * 8.0, 300.0, &[]);
    curve.fit_basic_curve(1000.0, crate::hdr::output::ANCHORS);
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 1).expect("frames");
        let mut pass = OutputPass::new(&layer).expect("output pass");
        let (ten, float) = (
            vk::Format::A2B10G10R10_UNORM_PACK32,
            vk::Format::R16G16B16A16_SFLOAT,
        );
        let (sdr, hdr) = (vk::Format::B8G8R8A8_UNORM, float);
        let hdr10 = Output::Hdr10(Precision::Bits10);
        let cases = [
            (hdr10, ten, &plain, 0.0, sdr),
            (hdr10, ten, &plain, HALF, sdr),
            (hdr10, ten, &expanded, 0.0, sdr),
            (Output::Hlg(Precision::Bits10), ten, &plain, 0.0, sdr),
            (Output::ScRgb, float, &plain, 0.0, sdr),
            (Output::ScRgb, float, &plain, HALF, sdr),
            (Output::ScRgb, float, &expanded, 0.0, sdr),
            (Output::Bt2020Linear, float, &plain, 0.0, sdr),
            (
                Output::DisplayNative,
                vk::Format::A2R10G10B10_UNORM_PACK32,
                &plain,
                0.0,
                sdr,
            ),
            (
                Output::DisplayP3(Encoding::Unorm),
                vk::Format::R8G8B8A8_UNORM,
                &plain,
                0.0,
                sdr,
            ),
            (hdr10, ten, &rolled, 0.0, hdr),
            (hdr10, ten, &rolled, HALF, hdr),
            (hdr10, ten, &clipped, 0.0, hdr),
            (Output::ScRgb, float, &rolled, 0.0, hdr),
            (hdr10, ten, &dynamic, 0.0, hdr),
            (hdr10, ten, &to_display, 0.0, hdr),
        ];
        for (output, format, settings, ui_cover, scene_format) in cases {
            pass.settings = settings.clone();
            pass.dynamic = (settings.tone == Some(ToneCurve::Hdr10Plus)).then(|| curve.clone());
            let case = OutputCase {
                output,
                format,
                settings,
                ui_cover,
                scene_format,
            };
            check_output_case(&layer, (&mut frames, &queue), &mut pass, &case, &curve);
        }
        pass.destroy();
        layer.wait_idle().expect("idle");
        drop(frames);
        drop(queue);
        drop(layer);
    }
    assert_clean();
}

/// The output test's settings: plain, expanded, rolled off, clipped, HDR10+,
/// and HDR10+ to the display.
fn output_settings() -> [crate::hdr::output::OutputSettings; 6] {
    use crate::hdr::output::{OutputSettings, SCENE_HEADROOM, ToneCurve};
    use keinbonus::hdr::itm::MethodC;
    let plain = OutputSettings {
        paper_white: 203.0,
        peak: 1000.0,
        ..OutputSettings::default()
    };
    // Strong expansion: SDR white to the peak, from 70 % SDR.
    let expanded = OutputSettings {
        expansion: MethodC::derive(1.0, 100.0 * 0.7f64.powf(2.4), 1000.0 * 100.0 / 203.0, 100.0),
        ..plain.clone()
    };
    assert!(
        expanded.expansion.is_some(),
        "Method C for 203 to 1000 cd/m²"
    );
    let rolled = OutputSettings {
        tone: Some(ToneCurve::Bt2390 {
            source_peak: 203.0 * SCENE_HEADROOM,
        }),
        ..plain.clone()
    };
    let clipped = OutputSettings {
        tone: Some(ToneCurve::Clip(1000.0)),
        ..plain.clone()
    };
    // HDR10+ for a scene up to eight times the paper white.
    let dynamic = OutputSettings {
        tone: Some(ToneCurve::Hdr10Plus),
        ..plain.clone()
    };
    // HDR10+ to the display: the scene clipped at its peak, the curve
    // the display's to apply.
    let to_display = OutputSettings {
        tone: Some(ToneCurve::Hdr10PlusDisplay {
            source_peak: 203.0 * SCENE_HEADROOM,
        }),
        ..plain.clone()
    };
    [plain, expanded, rolled, clipped, dynamic, to_display]
}

/// What keinbonus says the first channel of grey `enc` becomes in `output`
/// under `settings` (`curve` for HDR10+), under a white UI layer covering `ui`.
fn expected_code(
    curve: &keinbonus::hdr::formats::Hdr10Plus,
    output: numerobis::vulkan::swapchain::Output,
    settings: &crate::hdr::output::OutputSettings,
    enc: f64,
    ui: f64,
) -> f64 {
    use crate::hdr::output::ToneCurve;
    use keinbonus::transfer::Curve;
    use numerobis::vulkan::swapchain::Output;
    // The sRGB curve, beyond 1 as the shader extends it.
    let mut lin = if enc > 0.040_45 {
        ((enc + 0.055) / 1.055).powf(2.4)
    } else {
        enc / 12.92
    };
    if let Some(c) = &settings.expansion
        && lin * 100.0 >= c.sdr_inflection
    {
        lin = c.inverse_tone_map(lin * 100.0) * c.k1 / 100.0;
    }
    lin = match settings.tone {
        Some(ToneCurve::Bt2390 { source_peak }) => {
            let eetf = keinbonus::hdr::Eetf::new(0.0, source_peak, 0.0, settings.peak);
            eetf.apply_nits([lin * settings.paper_white; 3])[0] / settings.paper_white
        }
        Some(ToneCurve::Clip(nits) | ToneCurve::Hdr10PlusDisplay { source_peak: nits }) => {
            lin.min(nits / settings.paper_white)
        }
        // Grey: max(R, G, B) is the light itself.
        Some(ToneCurve::Hdr10Plus) => {
            let x = (lin * settings.paper_white / curve.scene_peak()).min(1.0);
            curve.tone_curve(x) * settings.peak / settings.paper_white
        }
        None => lin,
    };
    if ui > 0.0 {
        lin = Curve::Srgb.decode(Curve::Srgb.encode(lin) * (1.0 - ui) + ui);
    }
    let nits = lin * settings.paper_white;
    match output {
        Output::Hdr10(_) => Curve::Pq.encode(nits / 10_000.0),
        Output::Hlg(_) => {
            let scene = keinbonus::hdr::hlg_inverse_ootf(
                [nits; 3],
                settings.peak,
                [0.2627, 0.6780, 0.0593],
            );
            Curve::Hlg.encode(scene[0])
        }
        Output::ScRgb | Output::Bt2020Linear => nits / 80.0,
        Output::DisplayNative => (nits / settings.peak).clamp(0.0, 1.0).powf(1.0 / 2.2),
        _ => Curve::Srgb.encode(lin),
    }
}

/// One case of the output test: the output, its swapchain format, the
/// settings, how much of the UI layer covers, and the scene's format.
struct OutputCase<'a> {
    output: numerobis::vulkan::swapchain::Output,
    format: vk::Format,
    settings: &'a crate::hdr::output::OutputSettings,
    ui_cover: f64,
    scene_format: vk::Format,
}

impl OutputCase<'_> {
    /// Full HDR: the scene in 16-bit float.
    fn full_hdr(&self) -> bool {
        self.scene_format == vk::Format::R16G16B16A16_SFLOAT
    }
}

/// The output test's images: the swapchain's, the scene's, the UI layer's
/// and full HDR's SDR one.
struct OutputImages {
    target: majestix_vk::Image,
    scene: majestix_vk::Image,
    ui: majestix_vk::Image,
    sdr: Option<majestix_vk::Image>,
}

/// The output test's images are 4 × 4.
const OUTPUT_EXTENT: vk::Extent2D = vk::Extent2D {
    width: 4,
    height: 4,
};

/// `case`'s target made, every grey level coded and checked, the target gone.
fn check_output_case(
    layer: &majestix_vk::Device,
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    pass: &mut crate::hdr::output::OutputPass,
    case: &OutputCase<'_>,
    curve: &keinbonus::hdr::formats::Hdr10Plus,
) {
    let extent = OUTPUT_EXTENT;
    let target = layer
        .create_image(&majestix_vk::ImageDesc::d2(
            case.format,
            extent.width,
            extent.height,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
        ))
        .expect("target");
    pass.ensure_pipeline(case.format, case.output, None)
        .expect("pipeline");
    pass.make_targets(case.scene_format, extent, &[target])
        .expect("targets");
    let images = {
        let t = pass.targets.as_ref().expect("made");
        OutputImages {
            target,
            scene: t.scene,
            ui: t.ui,
            sdr: t.sdr.as_ref().map(|s| s.0),
        }
    };
    assert_eq!(
        images.sdr.is_some(),
        case.full_hdr(),
        "an SDR image for full HDR"
    );
    for v in [0u8, 1, 10, 64, 128, 200, 255] {
        check_output_level(layer, (frames, queue), pass, (case, &images), (v, curve));
    }
    pass.release_targets();
    layer.retire(target);
}

/// Grey `v` through the output pass: the frame, the screenshots, all read
/// back and checked against keinbonus.
fn check_output_level(
    layer: &majestix_vk::Device,
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    pass: &mut crate::hdr::output::OutputPass,
    (case, images): (&OutputCase<'_>, &OutputImages),
    (v, curve): (u8, &keinbonus::hdr::formats::Hdr10Plus),
) {
    use majestix_vk::Scope;
    let extent = OUTPUT_EXTENT;
    let slot = frames.slots().next().expect("a slot");
    let readback = |len: u32| {
        majestix_vk::Mapped::<u8>::for_slot(
            layer,
            slot,
            len as usize,
            vk::BufferUsageFlags::TRANSFER_DST,
            majestix_vk::MemoryUse::Readback,
        )
        .expect("readback")
    };
    let texel = if case.format == vk::Format::R16G16B16A16_SFLOAT {
        8
    } else {
        4
    };
    let pixels = extent.width * extent.height;
    let copied = readback(pixels * texel);
    let frame = frames.begin().expect("frame");
    let mut rec = frame.record().expect("record");
    let enc = record_coded(&mut rec, pass, (case, images), v, (&copied, slot));
    // A screenshot: the UI layer laid over the scene image.
    let merged = (case.ui_cover > 0.0 || images.sdr.is_some()).then(|| readback(pixels * 4));
    // An HDR screenshot: what the display gets, as scRGB.
    #[cfg(feature = "hdr")]
    let hdr_shot = pass.record_hdr_shot(&mut rec, extent).expect("HDR shot");
    #[cfg(feature = "hdr")]
    let hdr_copy = hdr_shot.as_ref().map(|taken| {
        let copy = readback(pixels * 8);
        copy_attachment(&mut rec, taken.image, (&copy, slot));
        copy
    });
    if let Some(merged) = &merged {
        let merged_image = if let Some(image) = images.sdr {
            assert!(pass.record_sdr(&mut rec, extent), "full HDR's SDR image");
            image
        } else {
            pass.record_merge(&mut rec, extent);
            images.scene
        };
        copy_attachment(&mut rec, merged_image, (merged, slot));
    }
    host_read(
        &mut rec,
        Scope::new(
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_WRITE,
        ),
    );
    let recorded = rec.finish().expect("finish");
    frame.submit(queue, [recorded], &[], &[]).expect("submit");
    // The one slot's next frame: the copies are done.
    let done = frames.begin().expect("frame");
    let (output, settings, ui_cover) = (case.output, case.settings, case.ui_cover);
    #[cfg(feature = "hdr")]
    if let (Some(taken), Some(copy)) = (hdr_shot, hdr_copy) {
        let bytes = copy.get(&done);
        let got = keinbonus::half::to_f64(u16::from_le_bytes([bytes[0], bytes[1]]));
        pass.retire_shot(taken);
        let want = expected_code(
            curve,
            numerobis::vulkan::swapchain::Output::ScRgb,
            settings,
            enc,
            ui_cover,
        );
        assert!(
            (got - want).abs() <= (want.abs() * 2e-3).max(1e-4) * 1.01,
            "{output:?}'s HDR shot of grey {enc}: GPU {got}, keinbonus {want}"
        );
    }
    if let Some(merged) = &merged {
        let blue = merged.get(&done)[0];
        // The SDR image's blend: the scene, clipped at white,
        // under white at `ui_cover`.
        let want = (255.0 * (enc.min(1.0) * (1.0 - ui_cover) + ui_cover)).round();
        assert!(
            (f64::from(blue) - want).abs() <= 1.0,
            "screenshot of grey {enc}: GPU {blue}, SDR {want}"
        );
    }
    let (got, step) = read_code(copied.get(&done), case.format);
    drop(done);
    let want = expected_code(curve, output, settings, enc, ui_cover);
    assert!(
        (got - want).abs() <= step * 1.01,
        "{output:?} grey {enc} (UI {ui_cover}, expanded {}, tone {:?}): GPU {got}, keinbonus {want}",
        settings.expansion.is_some(),
        settings.tone
    );
}

/// Grey `v` on the scene image under the case's UI layer, through the output
/// pass into the target and copied into `copied`; the grey as the scene stores it.
fn record_coded(
    rec: &mut majestix_vk::Recording<'_>,
    pass: &crate::hdr::output::OutputPass,
    (case, images): (&OutputCase<'_>, &OutputImages),
    v: u8,
    (copied, slot): (&majestix_vk::Mapped<u8>, majestix_vk::Slot),
) -> f64 {
    use majestix_vk::Scope;
    // As the scene image stores it; full HDR's goes beyond 1, to three
    // times SDR white encoded.
    let enc = if case.full_hdr() {
        keinbonus::half::to_f64(keinbonus::half::from_f64(f64::from(v) / 255.0 * 3.0))
    } else {
        f64::from(v) / 255.0
    };
    let grey = enc.nearest_as::<f32>();
    // White, premultiplied.
    let cover = case.ui_cover.nearest_as::<f32>();
    let sampled = Scope::new(
        vk::PipelineStageFlags2::FRAGMENT_SHADER,
        vk::AccessFlags2::SHADER_SAMPLED_READ,
    );
    clear_images(
        rec,
        &[
            (images.scene, [grey, grey, grey, 1.0]),
            (images.ui, [cover; 4]),
        ],
        (sampled, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
    );
    pass.record(
        rec,
        (0, images.target),
        OUTPUT_EXTENT,
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    );
    rec.barrier(&majestix_vk::Barriers {
        memory: &[majestix_vk::MemoryBarrier {
            src: Scope::new(
                vk::PipelineStageFlags2::ALL_COMMANDS,
                vk::AccessFlags2::MEMORY_WRITE,
            ),
            dst: Scope::new(
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_READ,
            ),
        }],
        ..majestix_vk::Barriers::default()
    });
    rec.copy_image_to_buffer(
        images.target,
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        copied.buffer(),
        &[output_region(copied, slot)],
    );
    enc
}

/// The whole of an output test image into `into`'s part of `slot`.
fn output_region(into: &majestix_vk::Mapped<u8>, slot: majestix_vk::Slot) -> vk::BufferImageCopy {
    vk::BufferImageCopy {
        buffer_offset: into.offset(slot),
        image_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        image_extent: vk::Extent3D {
            width: OUTPUT_EXTENT.width,
            height: OUTPUT_EXTENT.height,
            depth: 1,
        },
        ..Default::default()
    }
}

/// An output test attachment, just drawn, copied into `into`'s part of `slot`.
fn copy_attachment(
    rec: &mut majestix_vk::Recording<'_>,
    image: majestix_vk::Image,
    (into, slot): (&majestix_vk::Mapped<u8>, majestix_vk::Slot),
) {
    use majestix_vk::{Barriers, ImageBarrier, Scope};
    rec.barrier(&Barriers {
        images: &[ImageBarrier::whole(
            image,
            Scope::new(
                vk::PipelineStageFlags2::ALL_COMMANDS,
                vk::AccessFlags2::MEMORY_WRITE,
            ),
            Scope::new(
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_READ,
            ),
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        )],
        ..Barriers::default()
    });
    rec.copy_image_to_buffer(
        image,
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        into.buffer(),
        &[output_region(into, slot)],
    );
}

/// The first channel of the first texel of `bytes` in `format`, and the
/// step its code has there.
fn read_code(bytes: &[u8], format: vk::Format) -> (f64, f64) {
    match format {
        vk::Format::A2B10G10R10_UNORM_PACK32 | vk::Format::A2R10G10B10_UNORM_PACK32 => {
            let word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            (f64::from(word & 0x3FF) / 1023.0, 1.0 / 1023.0)
        }
        vk::Format::R16G16B16A16_SFLOAT => {
            let half = u16::from_le_bytes([bytes[0], bytes[1]]);
            let value = keinbonus::half::to_f64(half);
            (value, (value.abs() * 2e-3).max(1e-4))
        }
        _ => (f64::from(bytes[0]) / 255.0, 1.0 / 255.0),
    }
}

/// Full HDR's frame statistics: a 16-bit float scene image of one light,
/// counted on the GPU, read back in the slot's next frame as the HDR10+
/// curve's scene peak.
#[cfg(feature = "hdr")]
#[test]
fn the_frame_statistics_count_the_scene_image() {
    use crate::hdr::stats::HdrStats;
    use majestix_vk::{ImageDesc, Scope, ViewDesc};

    let _serial = serial();
    messages().clear();
    // Encoded 2: (2.055 / 1.055)^2.4 times a 203 cd/m² paper white.
    let paper_white = 203.0;
    let nits = ((2.0f64 + 0.055) / 1.055).powf(2.4) * paper_white;
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 1).expect("frames");
        let mut stats = HdrStats::new(&layer, &frames).expect("statistics");
        let extent = vk::Extent2D {
            width: 16,
            height: 16,
        };
        let scene = layer
            .create_image(&ImageDesc::d2(
                vk::Format::R16G16B16A16_SFLOAT,
                extent.width,
                extent.height,
                vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            ))
            .expect("scene");
        let view = layer.create_image_view(&ViewDesc::d2(scene)).expect("view");
        stats.bind(view).expect("sets");
        let mut curve = None;
        for _ in 0..2 {
            let frame = frames.begin().expect("frame");
            curve = stats.read(&frame, 1000.0);
            let mut rec = frame.record().expect("record");
            clear_images(
                &mut rec,
                &[(scene, [2.0, 1.0, 0.5, 1.0])],
                (
                    Scope::new(
                        vk::PipelineStageFlags2::COMPUTE_SHADER,
                        vk::AccessFlags2::SHADER_SAMPLED_READ,
                    ),
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                ),
            );
            stats.record(
                &mut rec,
                &frame,
                scene,
                extent,
                paper_white.nearest_as::<f32>(),
            );
            let recorded = rec.finish().expect("finish");
            frame.submit(&queue, [recorded], &[], &[]).expect("submit");
        }
        layer.wait_idle().expect("idle");
        let frame = frames.begin().expect("frame");
        let last = stats.read(&frame, 1000.0);
        drop(frame);
        layer.wait_idle().expect("idle");
        stats.destroy();
        layer.retire(view);
        layer.retire(scene);
        layer.wait_idle().expect("idle");
        drop(frames);
        drop(queue);
        drop(layer);
        let curve = last.or(curve).expect("counted");
        // Within the PQ step holding it (1/128 of PQ, under 8 % of the light there).
        let peak = curve.scene_peak();
        assert!(
            peak >= nits * 0.99 && peak <= nits * 1.1,
            "peak {peak}, light {nits}"
        );
        assert!(
            !curve.bezier_curve_anchors.is_empty(),
            "above 1000 cd/m²: rolled off"
        );
    }
    assert_clean();
}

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

    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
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
    }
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
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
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
    }
    assert_clean();
}

/// Writes a small pack's files into a folder of its own and compiles it.
fn test_pack(name: &str, files: &[(&str, &str)]) -> melon_shaderpack::ir::CompiledPack {
    let dir = std::env::temp_dir().join(format!("melon-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        std::fs::write(path, text).expect("file");
    }
    let pack = melon_shaderpack::pack::ShaderPack::open(&dir).expect("pack");
    let progress = melon_shaderpack::load::Progress::default();
    let compiled = melon_shaderpack::load::compile(
        &pack,
        &std::collections::HashMap::default(),
        &crate::pack::prelude::geometry(),
        &progress,
    )
    .expect("compiled");
    let _ = std::fs::remove_dir_all(&dir);
    compiled
}

/// What a pack test makes its [`crate::pack::PackGpu`] with.
fn pack_setup<'a>(
    layer: &'a majestix_vk::Device,
    queue: &'a majestix_vk::Queue,
    frames: &'a majestix_vk::Frames,
    compose_layout: majestix_vk::DescriptorSetLayout,
) -> crate::pack::Setup<'a> {
    crate::pack::Setup {
        device: layer,
        queue,
        frames,
        depth_format: find_depth_format(layer).expect("depth format"),
        compose_layout,
        max_samplers: 16,
        max_attachments: 8,
        independent_blend: true,
        cache: None,
    }
}

/// `compiled` on the GPU with every pipeline built, sized to `extent`, in
/// the overworld.
fn built_pack(
    setup: &crate::pack::Setup<'_>,
    compiled: melon_shaderpack::ir::CompiledPack,
    extent: vk::Extent2D,
) -> crate::pack::PackGpu {
    let mut pack = crate::pack::PackGpu::new(setup, std::sync::Arc::new(compiled)).expect("pack");
    while !pack
        .build(std::time::Duration::from_secs(1))
        .expect("pipelines")
    {}
    pack.resize(extent).expect("resize");
    pack.set_dimension("minecraft:overworld");
    pack
}

/// A frame's image, and the pass composing a pack's last image into it.
struct ComposeTarget {
    pass: majestix_vk::Pass,
    compose: pipeline::Pass,
    image: majestix_vk::Image,
    view: majestix_vk::ImageView,
    target: majestix_vk::Target,
    extent: vk::Extent2D,
}

impl ComposeTarget {
    fn new(
        layer: &majestix_vk::Device,
        texture_layout: majestix_vk::DescriptorSetLayout,
        extent: vk::Extent2D,
    ) -> Self {
        use majestix_vk::{Attachment, ImageDesc, Target, ViewDesc};
        let color = vk::Format::R8G8B8A8_UNORM;
        let pass =
            majestix_vk::Pass::new(layer, &[Attachment::cleared(color)], None).expect("pass");
        let compose =
            crate::pipeline::compose::create(layer, &pass, texture_layout).expect("compose");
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
            ip.bind_pipeline(self.compose.pipeline);
            ip.bind_descriptor_sets(
                vk::PipelineBindPoint::GRAPHICS,
                self.compose.layout,
                0,
                &[set],
                &[],
            );
            ip.push_constants(
                self.compose.layout,
                vk::ShaderStageFlags::FRAGMENT,
                0,
                &[1.0f32],
            );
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
        self.compose.retire(layer);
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
    indices: majestix_vk::Buffer,
}

/// One frame: `quad` through the pack's gbuffers, the pack's frame around
/// it, and the compose into `out`.
fn draw_pack_quad(
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    pack: &mut crate::pack::PackGpu,
    (world, view_proj): (&crate::WorldDraw, glam::Mat4),
    quad: &PackQuad,
    out: &ComposeTarget,
) {
    use crate::pack::gbuffers::OPAQUE;
    use melon_base::gfx::vulkan::vk_util::PassStart;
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
        let readable = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
        let mut scene = crate::pass::scene::ScenePass::with_colors(
            &mut rec,
            (colors.to_vec(), readable),
            Some(gdepth),
            0,
        );
        scene.begin(PassStart::ResumeKeep, gtarget, &[]);
        let ip = scene.in_pass();
        full_view(ip, out.extent);
        let pipeline = pack.pipeline_for(quad.program).expect(quad.expect);
        ip.bind_pipeline(pipeline.pipeline);
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        if let Some(set) = quad.vertex_set {
            ip.bind_descriptor_sets(graphics, pipeline.layout, 4, &[set], &[]);
        }
        let sets = pack.sets_for(pipeline.layout).expect("sets 5 and 6");
        ip.bind_descriptor_sets(graphics, pipeline.layout, 5, &sets, &[]);
        let mut push = view_proj.to_cols_array().to_vec();
        push.extend([1.0, 1.0, 1.0, 1.0]); // ambient
        push.extend([0.0; 4]); // params
        push.extend([0.0; 4]); // offset
        push.extend([0.0; 4]); // view: the base vertex 0
        ip.push_constants(pipeline.layout, pipeline::world::PUSH_STAGES, 0, &push);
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
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
        let texture_layout = melon_base::gfx::vulkan::texture::create_set_layout(&layer).expect("layout");
        let setup = pack_setup(&layer, &queue, &frames, texture_layout);
        let mut pack =
            crate::pack::PackGpu::new(&setup, std::sync::Arc::new(compiled)).expect("pack");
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
        pack.resize(extent).expect("resize");

        // The frame's image, and a pass like the scene's to compose into.
        let out = ComposeTarget::new(&layer, texture_layout, extent);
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
        layer.retire(texture_layout);
        layer.wait_idle().expect("idle");
        drop(main_pass);
        drop(frames);
        drop(queue);
        drop(layer);
    }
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
    let pack = melon_shaderpack::pack::ShaderPack::open(std::path::Path::new(&path)).expect("pack");
    let progress = melon_shaderpack::load::Progress::default();
    let compiled = melon_shaderpack::load::compile(
        &pack,
        &std::collections::HashMap::default(),
        &crate::pack::prelude::geometry(),
        &progress,
    )
    .expect("compiled");
    let _serial = serial();
    messages().clear();
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
        let depth = find_depth_format(&layer).expect("depth format");
        let texture_layout = melon_base::gfx::vulkan::texture::create_set_layout(&layer).expect("layout");
        let setup = crate::pack::Setup {
            device: &layer,
            queue: &queue,
            frames: &frames,
            depth_format: depth,
            compose_layout: texture_layout,
            max_samplers: 16,
            max_attachments: 8,
            independent_blend: true,
            cache: None,
        };
        let started = std::time::Instant::now();
        let mut pack =
            crate::pack::PackGpu::new(&setup, std::sync::Arc::new(compiled)).expect("pack");
        let mut steps = 0;
        while !pack.build(std::time::Duration::ZERO).expect("pipelines") {
            steps += 1;
        }
        assert_eq!(
            steps + 1,
            pack.built().1,
            "one pipeline a step at no budget"
        );
        pack.resize(vk::Extent2D {
            width: 1280,
            height: 720,
        })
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
        layer.retire(texture_layout);
        layer.wait_idle().expect("idle");
        drop(frames);
        drop(queue);
        drop(layer);
    }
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
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
        let texture_layout = melon_base::gfx::vulkan::texture::create_set_layout(&layer).expect("layout");
        let mut pack = built_pack(
            &pack_setup(&layer, &queue, &frames, texture_layout),
            compiled,
            extent,
        );
        assert!(pack.draws_world());

        let vertices = model_quad(&layer, &queue);
        let indices = quad_indices(&layer, &queue);
        let table_layout = crate::memory::quad_table::create_layout(&layer).expect("layout");
        let vertex_set = layer
            .create_descriptor_set(table_layout, &[Write::new(0, Descriptor::buffer(vertices))])
            .expect("set");

        let world = test_world_draw();
        let aspect = extent.width.nearest_as::<f32>() / extent.height.nearest_as::<f32>();
        let view_proj = melon_world::projection::world_projection(70.0, aspect, 256.0);
        let out = ComposeTarget::new(&layer, texture_layout, extent);
        let model = PackQuad {
            program: (RenderLayer::Entities, Mode::Opaque, DrawKind::Models, false),
            expect: "gbuffers_entities draws opaque entities",
            vertices: (vertices, 0),
            vertex_set: Some(vertex_set),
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
        layer.retire(texture_layout);
        layer.wait_idle().expect("idle");
        drop(main_pass);
        drop(frames);
        drop(queue);
        drop(layer);
    }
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
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
        let depth = find_depth_format(&layer).expect("depth format");
        let texture_layout = melon_base::gfx::vulkan::texture::create_set_layout(&layer).expect("layout");
        let setup = crate::pack::Setup {
            device: &layer,
            queue: &queue,
            frames: &frames,
            depth_format: depth,
            compose_layout: texture_layout,
            max_samplers: 16,
            max_attachments: 8,
            independent_blend: true,
            cache: None,
        };
        let mut pack =
            crate::pack::PackGpu::new(&setup, std::sync::Arc::new(compiled)).expect("pack");
        while !pack
            .build(std::time::Duration::from_secs(1))
            .expect("pipelines")
        {}
        pack.resize(vk::Extent2D { width, height }).expect("resize");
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
            let pixels = read_back(&layer, (&mut frames, &queue), read, (0, 0), (width, height));
            assert_eq!(
                pixels.get_pixel(width / 2, height / 2).0,
                [0, 255, 0, 255],
                "deferred's green, copied for the water to read"
            );
        }
        pack.destroy();
        layer.retire(texture_layout);
        layer.wait_idle().expect("idle");
        drop(frames);
        drop(queue);
        drop(layer);
    }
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
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 2).expect("frames");
        let texture_layout = melon_base::gfx::vulkan::texture::create_set_layout(&layer).expect("layout");
        let mut pack = built_pack(
            &pack_setup(&layer, &queue, &frames, texture_layout),
            compiled,
            extent,
        );
        assert!(pack.draws_world());

        let vertices = particle_quad(&layer, &queue);
        let indices = quad_indices(&layer, &queue);

        let world = test_world_draw();
        let aspect = extent.width.nearest_as::<f32>() / extent.height.nearest_as::<f32>();
        let view_proj = melon_world::projection::world_projection(70.0, aspect, 256.0);
        let out = ComposeTarget::new(&layer, texture_layout, extent);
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
        layer.retire(texture_layout);
        layer.wait_idle().expect("idle");
        drop(main_pass);
        drop(frames);
        drop(queue);
        drop(layer);
    }
    assert_clean();
}
