//! Headless Vulkan check.

use super::{
    globals, indirect, pipeline, quad_table,
    vk_util::{self, find_depth_format},
};
use ash::vk;
use melon_base::gfx::{api, device, features};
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
        let entry = unsafe { melon_base::gfx::loader::load() }?;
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
        ];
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
            .push_next(&mut messenger_info);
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
        let family = unsafe { instance.get_physical_device_queue_family_properties(physical) }
            .iter()
            .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .expect("graphics queue") as u32;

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
        let depth = find_depth_format(&gpu.instance, gpu.physical).expect("depth format");
        let (layer, queue) = gpu.adopt().expect("layer");
        let color = vk::Format::B8G8R8A8_UNORM;
        let passes = super::context::create_render_passes(&layer, color, depth)
            .expect("scene passes");
        let render_pass = &passes.clear;
        let blur_pass = majestix_vk::Pass::new(&layer, &[majestix_vk::Attachment::cleared(color)], None)
            .expect("blur pass");
        let tex_layout = super::texture::create_set_layout(&layer).expect("texture set layout");
        let layouts = pipeline::world::Layouts {
            table: quad_table::create_layout(&layer).expect("quad table layout"),
            draws: indirect::create_layout(&layer).expect("draw offset layout"),
            globals: layer
                .create_descriptor_set_layout(&globals::BINDINGS)
                .expect("globals layout"),
        };
        let gui_layout = layer
            .create_descriptor_set_layout(&super::gui_uniforms::BINDINGS)
            .expect("gui layout");

        let mut passes_built = Vec::new();
        let mut keep = |pass: pipeline::Pass| passes_built.push(pass);

        keep(pipeline::sky::create(&layer, render_pass, tex_layout).expect("sky"));
        for mode in pipeline::ui::BLENDS {
            keep(
                pipeline::ui::create(
                    &layer,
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
            let shaders = super::pack_shaders::compile_all(&assets).expect("GUI shaders");
            for shader in &shaders {
                let bytes = |words: &[u32]| -> Vec<u8> {
                    words.iter().flat_map(|w| w.to_le_bytes()).collect()
                };
                let (vert, frag) = (bytes(&shader.vert), bytes(&shader.frag));
                let shaders = pipeline::ui::Shaders {
                    vert: &vert,
                    frag: &frag,
                    inputs: Some(&shader.inputs),
                };
                let built =
                    pipeline::ui::create_all(&layer, render_pass, tex_layout, gui_layout, shaders)
                        .expect("pack GUI pipeline");
                built.into_iter().for_each(&mut keep);
            }
        }
        keep(pipeline::blur::create(&layer, &blur_pass, tex_layout).expect("blur x"));
        keep(pipeline::blur::create(&layer, render_pass, tex_layout).expect("blur y"));

        use pipeline::world::{Geometry, Mode};
        let world = |mode, geometry| {
            pipeline::world::create(&layer, render_pass, tex_layout, &layouts, mode, geometry)
        };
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
            keep(world(mode, Geometry::Vertices).expect("world vertices"));
        }
        for mode in [
            Mode::Lines,
            Mode::LinesDepthBias,
            Mode::LinesTranslucent,
            Mode::LinesNoDepthWrite,
        ] {
            keep(world(mode, Geometry::Lines).expect("lines"));
        }
        keep(
            pipeline::world::create(
                &layer,
                &blur_pass,
                tex_layout,
                &layouts,
                Mode::Outline,
                Geometry::Vertices,
            )
            .expect("outline"),
        );
        for mode in [Mode::Solid, Mode::Opaque] {
            keep(world(mode, Geometry::Quads { indirect: false }).expect("terrain quads"));
            keep(world(mode, Geometry::Quads { indirect: true }).expect("terrain indirect"));
        }
        for mode in [Mode::Opaque, Mode::Translucent] {
            keep(world(mode, Geometry::Particles).expect("particles"));
        }
        keep(
            world(Mode::TranslucentTerrain, Geometry::IndirectVertices)
                .expect("translucent terrain indirect"),
        );

        layer.wait_idle().expect("idle after pipelines");
        drop(passes_built);
        drop((passes, blur_pass));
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

/// The post chains of the packs (vanilla's, and `MELON_PACK`'s on top)
#[test]
fn post_chains_pass_validation() {
    use super::post::gpu::Post;
    use super::post::load;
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
        let depth = find_depth_format(&gpu.instance, gpu.physical).expect("depth format");
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let color = vk::Format::B8G8R8A8_UNORM;
        let passes = super::context::create_render_passes(&layer, color, depth).expect("passes");
        let gui_layout = layer
            .create_descriptor_set_layout(&super::gui_uniforms::BINDINGS)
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
    let entry = unsafe { melon_base::gfx::loader::load() }.expect("libvulkan");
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

/// Many small textures share a few memory blocks, and once retired and
/// the device idle, their memory and sets are gone again, with validation on.
#[test]
fn textures_share_blocks_and_retire() {
    use super::texture::{Texture, Uploader, create_set_layout};

    let _serial = serial();
    messages().clear();
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, queue) = gpu.adopt().expect("layer");
        let layout = create_set_layout(&layer).expect("texture set layout");
        let sampler = super::vk_util::create_sampler(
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
        super::texture_update::submit_now(&layer, &queue, &inits).expect("pixels up");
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
    use super::texture::{Uploader, create_set_layout};
    use super::texture_update::{self, PendingUpdate};
    use image::{Rgba, RgbaImage};

    let _serial = serial();
    messages().clear();
    // Reading back needs `TRANSFER_SRC`, which textures don't have: the log
    // is checked before each read and cleared after it.
    let clean = |stage: &str| {
        let mut messages = messages();
        let found = std::mem::take(&mut *messages);
        drop(messages);
        assert!(
            found.is_empty(),
            "Vulkan validation ({stage}):\n{}",
            found.join("\n")
        );
    };
    let forget = || messages().clear();
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, layer_queue) = gpu.adopt().expect("layer");
        let device = &gpu.device;
        let family = gpu.family;
        let queue = device.get_device_queue(family, 0);
        let command_pool = device
            .create_command_pool(
                &vk::CommandPoolCreateInfo::default().queue_family_index(family),
                None,
            )
            .expect("command pool");
        let mem_props = gpu
            .instance
            .get_physical_device_memory_properties(gpu.physical);
        let layout = create_set_layout(&layer).expect("texture set layout");
        let sampler = super::vk_util::create_sampler(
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

        let gradient = RgbaImage::from_fn(4, 4, |x, y| Rgba([x as u8 * 60, y as u8 * 60, 7, 255]));
        let (flat, flat_init) = uploader.image_2d(&gradient).expect("2d");
        let (mipped, mipped_init) = uploader
            .image_2d_mipmapped(
                &RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 4])),
                &[RgbaImage::from_pixel(1, 1, Rgba([9, 8, 7, 6]))],
            )
            .expect("mipmapped");
        let faces: [RgbaImage; 6] =
            std::array::from_fn(|i| RgbaImage::from_pixel(1, 1, Rgba([i as u8 * 40, 0, 0, 255])));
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
        clean("recorded into the frame");

        let read = |image: vk::Image, level: u32, layer: u32, (w, h): (u32, u32)| -> RgbaImage {
            read_back(
                device,
                &mem_props,
                command_pool,
                queue,
                image,
                (level, layer),
                (w, h),
            )
        };
        let mut expected = gradient.clone();
        for x in 1..3 {
            expected.put_pixel(x, 2, Rgba([200, 100, 50, 255]));
        }
        assert_eq!(
            read(flat.image.raw(), 0, 0, (4, 4)),
            expected,
            "pixels plus the rewrite"
        );
        assert_eq!(
            read(mipped.image.raw(), 0, 0, (2, 2)).get_pixel(1, 1),
            &Rgba([1, 2, 3, 4])
        );
        assert_eq!(
            read(mipped.image.raw(), 1, 0, (1, 1)).get_pixel(0, 0),
            &Rgba([9, 8, 7, 6])
        );
        for (layer, face) in faces.iter().enumerate() {
            assert_eq!(
                &read(cube.image.raw(), 0, layer as u32, (1, 1)),
                face,
                "face {layer}"
            );
        }
        forget();

        // Past the budget: all at once, in one submit.
        let (late, late_init) = uploader.image_2d(&gradient).expect("2d");
        texture_update::submit_now(&layer, &layer_queue, &[late_init]).expect("submit now");
        clean("submitted at once");
        assert_eq!(read(late.image.raw(), 0, 0, (4, 4)), gradient);
        forget();

        device.destroy_command_pool(command_pool, None);
        drop(staging);
        drop(frames);
        drop(layer_queue);
        drop(layer);
    }

    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// Runs one empty frame on `frames` with `arena`'s copies in it.
fn mesh_frame<T: numerobis::elem::Pod>(
    frames: &mut majestix_vk::Frames,
    queue: &majestix_vk::Queue,
    arena: &mut super::mesh_arena::MeshArena<T>,
    extra: impl FnOnce(&majestix_vk::Frame<'_>, &mut majestix_vk::Recording<'_>),
) {
    use super::mesh_arena::Uploads;
    let frame = frames.begin().expect("frame");
    arena.prepare(&frame).expect("staging");
    let mut rec = frame.record().expect("record");
    super::mesh_arena::record_all(&frame, &mut rec, &mut [arena as &mut dyn Uploads]);
    extra(&frame, &mut rec);
    let recorded = rec.finish().expect("finish");
    frame.submit(queue, [recorded], &[], &[]).expect("submit");
    arena.submitted();
}

/// Mesh blocks a world left behind go once no frame in flight can draw
/// from them, all but one spare, and their descriptor sets with them;
/// later meshes fill the spare first, then get a new block.
#[test]
fn empty_mesh_blocks_are_released() {
    use super::mesh_arena::{Kind, MeshArena};
    use super::quad_table::{QuadSets, create_layout};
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
        let per_block = (block_bytes / std::mem::size_of::<TerrainQuad>() as u64) as usize;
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
        assert_eq!(arena.buffers().count(), 3);
        assert_eq!(buffer(&arena, halves[0]), buffer(&arena, halves[1]));
        sets.sync(arena.handles()).expect("sets");
        let spare = buffer(&arena, full);

        for id in [full, halves[0], halves[1], oversized, empty] {
            arena.free(id);
        }
        mesh_frame(&mut frames, &queue, &mut arena, |_, _| {});
        assert_eq!(arena.buffers().count(), 3, "the frame freeing them may still draw them");
        for _ in 0..3 {
            mesh_frame(&mut frames, &queue, &mut arena, |_, _| {});
        }
        assert_eq!(arena.buffers().collect::<Vec<_>>(), vec![spare]);
        assert_eq!(arena.usage(), (block_bytes, 0));
        let gone = arena.take_destroyed();
        assert_eq!(gone.len(), 2);
        for &buffer in &gone {
            assert!(sets.get(buffer).is_some());
            sets.forget(buffer);
            assert!(sets.get(buffer).is_none());
        }
        assert!(sets.get(spare).is_some());

        let again = upload(&mut arena, per_block);
        assert_eq!(buffer(&arena, again), spare, "the spare is filled first");
        let more = upload(&mut arena, 4);
        assert_ne!(buffer(&arena, more), spare);
        sets.sync(arena.handles()).expect("sets");
        assert!(sets.get(buffer(&arena, more)).is_some());
        assert_eq!(arena.buffers().count(), 2);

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
    use super::mesh_arena::{Kind, MeshArena};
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
            let mut arena = MeshArena::<TerrainQuad>::new(&layer, &queue, &frames, Kind::Quads, memory)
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
            let (block, first) = arena.block_handle(slot);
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
/// host; leaves it in `SHADER_READ_ONLY_OPTIMAL` again.
unsafe fn read_back(
    device: &ash::Device,
    mem_props: &vk::PhysicalDeviceMemoryProperties,
    command_pool: vk::CommandPool,
    queue: vk::Queue,
    image: vk::Image,
    (level, layer): (u32, u32),
    (width, height): (u32, u32),
) -> image::RgbaImage {
    let size = (width * height * 4) as u64;
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let (buffer, memory) = unsafe {
        super::vk_util::create_buffer(
            device,
            mem_props,
            size,
            vk::BufferUsageFlags::TRANSFER_DST,
            super::Place::READBACK,
        )
    }
    .expect("readback buffer");
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let cmd = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .expect("cmd")[0];
    // SAFETY: `device` is live, and the infos name only its own live handles.
    unsafe { device.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default()) }
        .expect("begin");
    let range = vk::ImageSubresourceRange::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR)
        .base_mip_level(level)
        .level_count(1)
        .base_array_layer(layer)
        .layer_count(1);
    let barrier = |old, new, src, dst| {
        vk::ImageMemoryBarrier::default()
            .old_layout(old)
            .new_layout(new)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(range)
            .src_access_mask(src)
            .dst_access_mask(dst)
    };
    // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
    unsafe {
        device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier(
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                vk::AccessFlags::SHADER_READ,
                vk::AccessFlags::TRANSFER_READ,
            )],
        )
    };
    // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
    unsafe {
        device.cmd_copy_image_to_buffer(
            cmd,
            image,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            buffer,
            &[vk::BufferImageCopy::default()
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: level,
                    base_array_layer: layer,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                })],
        )
    };
    // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
    unsafe {
        device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier(
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::AccessFlags::TRANSFER_READ,
                vk::AccessFlags::empty(),
            )],
        )
    };
    // SAFETY: `device` is live, and the infos name only its own live handles.
    unsafe { device.end_command_buffer(cmd) }.expect("end");
    let cmds = [cmd];
    // SAFETY: the queue, swapchain and sync objects are this device's, used from one thread.
    unsafe {
        device.queue_submit(
            queue,
            &[vk::SubmitInfo::default().command_buffers(&cmds)],
            vk::Fence::null(),
        )
    }
    .expect("submit");
    // SAFETY: the queue, swapchain and sync objects are this device's, used from one thread.
    unsafe { device.queue_wait_idle(queue) }.expect("idle");
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let mapped = unsafe { device.map_memory(memory, 0, size, vk::MemoryMapFlags::empty()) }
        .expect("map") as *const u8;
    // SAFETY: the buffer is `size` bytes, just mapped, and the queue is idle.
    let bytes = unsafe { std::slice::from_raw_parts(mapped, size as usize) }.to_vec();
    // SAFETY: made by this device, and no frame in flight uses it any more.
    unsafe {
        device.unmap_memory(memory);
        device.free_command_buffers(command_pool, &[cmd]);
        device.destroy_buffer(buffer, None);
        vk_util::free_memory(device, memory);
    }
    image::RgbaImage::from_raw(width, height, bytes).expect("pixels")
}

/// a box behind a wall of depth is
/// Odd screen sizes, so the pyramid's last rows count.
#[test]
fn occlusion_culls_what_the_depth_hides() {
    use super::occlusion::Occlusion;

    let _serial = serial();
    messages().clear();
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let (layer, layer_queue) = gpu.adopt().expect("layer");
        let device = &gpu.device;
        let family = gpu
            .instance
            .get_physical_device_queue_family_properties(gpu.physical)
            .iter()
            .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .expect("graphics queue") as u32;
        let queue = device.get_device_queue(family, 0);
        let command_pool = device
            .create_command_pool(
                // Each frame records the one command buffer again.
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )
            .expect("command pool");
        let mem_props = gpu
            .instance
            .get_physical_device_memory_properties(gpu.physical);
        let format = find_depth_format(&gpu.instance, gpu.physical).expect("depth format");
        let aspect = if format == vk::Format::D32_SFLOAT {
            vk::ImageAspectFlags::DEPTH
        } else {
            vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL
        };
        let extent = vk::Extent2D {
            width: 37,
            height: 23,
        };
        let depth = device
            .create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(vk::Extent3D {
                        width: extent.width,
                        height: extent.height,
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(
                        vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                            | vk::ImageUsageFlags::SAMPLED
                            | vk::ImageUsageFlags::TRANSFER_DST,
                    ),
                None,
            )
            .expect("depth image");
        let req = device.get_image_memory_requirements(depth);
        let (depth_memory, _) =
            vk_util::allocate_for(device, &mem_props, req, super::Place::DEVICE)
                .expect("depth memory");
        device
            .bind_image_memory(depth, depth_memory, 0)
            .expect("bind depth");

        let mut occlusion = Occlusion::new(&layer, &mem_props, 1, None).expect("occlusion");
        occlusion
            .resize(device, &mem_props, depth, format, extent)
            .expect("pyramid");

        // Draw 0 far behind the wall, 1 in front of it, 2 never culled.
        let wall = 60.0;
        let bounds: [[f32; 4]; 3] = [
            [-8.0, -8.0, -100.0, f32::from_bits(0)],
            [-8.0, -8.0, -32.0, f32::from_bits(1)],
            [-8.0, -8.0, -100.0, f32::from_bits(indirect::NO_SLOT)],
        ];
        let count = bounds.len() as u32;
        let host = super::Place::READBACK;
        let mapped = |size: u64, usage| {
            let (buffer, memory) =
                super::vk_util::create_buffer(device, &mem_props, size, usage, host).expect("buffer");
            let ptr = device
                .map_memory(memory, 0, size, vk::MemoryMapFlags::empty())
                .expect("map");
            (buffer, memory, ptr.cast::<u32>())
        };
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let (commands, commands_memory, commands_ptr) = mapped(
            u64::from(3 * count * indirect::COMMAND_SIZE),
            storage | vk::BufferUsageFlags::INDIRECT_BUFFER,
        );
        let (bounds_buffer, bounds_memory, bounds_ptr) = mapped(16 * u64::from(count), storage);
        std::ptr::copy_nonoverlapping(bounds.as_ptr(), bounds_ptr.cast(), bounds.len());
        let (keep, keep_memory, _) = mapped(8 * u64::from(count), storage);
        // One run of all three draws.
        let (runs, runs_memory, runs_ptr) = mapped(8, storage);
        std::ptr::copy_nonoverlapping([0u32, count].as_ptr(), runs_ptr, 2);
        let (counts, counts_memory, counts_ptr) = mapped(8, storage);
        let buffers = indirect::CullingBuffers {
            commands,
            bounds: bounds_buffer,
            keep,
            runs,
            counts,
        };

        let projection = melon_world::projection::world_projection(70.0, 37.0 / 23.0, 256.0);
        let wall_clip = projection * glam::Vec4::new(0.0, 0.0, -wall, 1.0);
        let wall_depth = wall_clip.z / wall_clip.w;
        let cmd = device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
            .expect("cmd")[0];
        let range = vk::ImageSubresourceRange {
            aspect_mask: aspect,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };
        // One frame with the depth buffer at `depth_value`: the draws phase 1
        // and phase 2 packed, by their `firstInstance`.
        let mut frame = |depth_value: f32| -> [Vec<u32>; 2] {
            for i in 0..count {
                let words = commands_ptr.add(i as usize * 5);
                // Six indices of a quad, drawn once.
                std::ptr::copy_nonoverlapping([6u32, 1, 0, 0, i].as_ptr(), words, 5);
            }
            occlusion
                .prepare(device, &mem_props, 0, 3, buffers)
                .expect("prepare");
            device
                .begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default())
                .expect("begin");
            let to = |old, new, src, dst| {
                vk::ImageMemoryBarrier::default()
                    .old_layout(old)
                    .new_layout(new)
                    .src_access_mask(src)
                    .dst_access_mask(dst)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(depth)
                    .subresource_range(range)
            };
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to(
                    vk::ImageLayout::UNDEFINED,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::AccessFlags::empty(),
                    vk::AccessFlags::TRANSFER_WRITE,
                )],
            );
            device.cmd_clear_depth_stencil_image(
                cmd,
                depth,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &vk::ClearDepthStencilValue {
                    depth: depth_value,
                    stencil: 0,
                },
                &[range],
            );
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to(
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
                    vk::AccessFlags::TRANSFER_WRITE,
                    vk::AccessFlags::SHADER_READ,
                )],
            );
            occlusion.record_select(device, cmd, 0, (count, 1));
            occlusion.record_cull(device, cmd, 0, (count, 1), &projection);
            device.end_command_buffer(cmd).expect("end");
            let cmds = [cmd];
            device
                .queue_submit(
                    queue,
                    &[vk::SubmitInfo::default().command_buffers(&cmds)],
                    vk::Fence::null(),
                )
                .expect("submit");
            device.queue_wait_idle(queue).expect("idle");
            std::array::from_fn(|phase| {
                let start = (phase + 1) * count as usize;
                (0..*counts_ptr.add(phase))
                    .map(|i| *commands_ptr.add((start + i as usize) * 5 + 4))
                    .collect()
            })
        };
        // Nothing seen yet: phase 1 draws only the never-culled draw, phase
        // 2 the one in front.
        assert_eq!(frame(wall_depth), [vec![2], vec![1]]);
        // Now the one in front comes in phase 1, and isn't drawn again.
        assert_eq!(frame(wall_depth), [vec![1, 2], vec![]]);
        // Without the wall the far one is seen as well; packed in order.
        assert_eq!(frame(0.0), [vec![1, 2], vec![0]]);
        assert_eq!(frame(0.0), [vec![0, 1, 2], vec![]]);

        device.device_wait_idle().expect("idle");
        occlusion.destroy(device);
        for (buffer, memory) in [
            (commands, commands_memory),
            (bounds_buffer, bounds_memory),
            (keep, keep_memory),
            (runs, runs_memory),
            (counts, counts_memory),
        ] {
            device.unmap_memory(memory);
            device.destroy_buffer(buffer, None);
            vk_util::free_memory(device, memory);
        }
        device.destroy_image(depth, None);
        vk_util::free_memory(device, depth_memory);
        device.destroy_command_pool(command_pool, None);
        drop(layer_queue);
        drop(layer);
    }
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:\n{}",
        messages.join("\n")
    );
}

/// `expand.comp` writes, for random records and facing groups, the commands,
/// offsets and bounds the CPU gathers, and takes a record set again.
#[test]
fn expanded_draws_match_the_gathered_ones() {
    use super::SectionDraw;
    use super::expand::{Expand, ExpandBuffers, RECORD_WORDS, layer_draws, tests::expected};
    use super::mesh_arena::QUADS_PER_DRAW;
    use melon_world::terrain::FACINGS;

    let _serial = serial();
    messages().clear();
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let slots = 48u32;
    let mut records: Vec<[u32; RECORD_WORDS]> = (0..slots)
        .map(|slot| {
            let mut words = [0u32; RECORD_WORDS];
            let coord = |r: u64| (r % 20_000) as i32 - 10_000;
            words[0] = (coord(random()) * 16).cast_unsigned();
            words[1] = (-64i32).cast_unsigned();
            words[2] = (coord(random()) * 16).cast_unsigned();
            words[3] = (slot % 24) * 16;
            for layer in 0..2 {
                let at = 4 + layer * (1 + FACINGS);
                words[at] = (random() % 100_000) as u32;
                let mut end = 0;
                for group in 0..FACINGS {
                    end += (random() % 4) as u32;
                    if slot == 7 && group == 3 {
                        // Past what one draw reaches.
                        end += 2 * QUADS_PER_DRAW + 5;
                    }
                    words[at + 1 + group] = end;
                }
            }
            words
        })
        .collect();
    let eye = glam::IVec3::new(123, 70, -456);
    // Five draws gathered on the CPU come first.
    let first = 5u32;
    let entries_for = |records: &[[u32; RECORD_WORDS]], random: &mut dyn FnMut() -> u64| {
        let (mut entries, mut want, mut at) = (Vec::new(), Vec::new(), first);
        for slot in 0..slots {
            for cutout in [false, true] {
                let shown = (random() & 0x7F) as u32;
                let layer = 4 + usize::from(cutout) * (1 + FACINGS);
                let ends: [u32; FACINGS] = records[slot as usize][layer + 1..layer + 1 + FACINGS]
                    .try_into()
                    .expect("ends");
                let (draws, _) = layer_draws(&ends, shown);
                if draws == 0 {
                    continue;
                }
                let draw = SectionDraw::new(slot, cutout, shown, 0, draws as u16);
                want.extend(expected(&records[slot as usize], draw, at, eye));
                entries.push([draw.word, at]);
                at += draws;
            }
        }
        (entries, want, at)
    };
    // SAFETY: a test instance and device of its own; the layer goes before it.
    unsafe {
        use majestix_vk::{Mapped, MemoryUse};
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
            expand.set(slot as u32, *words);
        }
        let frame = |expand: &mut Expand,
                         entries: &mut Mapped<u8>,
                         frames: &mut majestix_vk::Frames,
                         list: &[[u32; 2]]| {
            let frame = frames.begin().expect("frame");
            entries.write_slice(&frame, 0, list);
            expand.prepare(&frame, buffers).expect("prepare");
            let mut rec = frame.record().expect("record");
            expand.record(&frame, &mut rec, (list.len() as u32, eye, true));
            let recorded = rec.finish().expect("finish");
            frame.submit(&queue, [recorded], &[], &[]).expect("submit");
        };
        let check = |frames: &mut majestix_vk::Frames,
                     want: &[(indirect::DrawCommand, [f32; 4], [f32; 4])]| {
            // The next frame of the one slot: the expansion's is done.
            let frame = frames.begin().expect("frame");
            let words = |m: &Mapped<u8>, at: usize, n: usize| -> Vec<u32> {
                m.get(&frame)[at * n * 4..(at + 1) * n * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect()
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
                assert_eq!(words(&commands, at, 5), expected_words, "command {at}");
                assert_eq!(
                    words(&offsets, at, 4),
                    offset.map(f32::to_bits),
                    "offset {at}"
                );
                assert_eq!(words(&bounds, at, 4), bound.map(f32::to_bits), "bounds {at}");
            }
        };
        let (list, want, end) = entries_for(&records, &mut random);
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
        frame(&mut expand, &mut entries, &mut frames, &list);
        check(&mut frames, &want);
        // A record set again lands before the next expansion.
        records[3][4] += 1000;
        records[3][3] = 7 * 16;
        expand.set(3, records[3]);
        let (list, want, _) = entries_for(&records, &mut random);
        frame(&mut expand, &mut entries, &mut frames, &list);
        check(&mut frames, &want);

        layer.wait_idle().expect("idle");
        drop((expand, entries, commands, offsets, bounds));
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

/// The HDR output pass against keinbonus: grey levels of the scene image,
/// some under a half-covering white UI layer, expanded, or (full HDR, in
/// 16-bit float and above 1) rolled off or clipped, coded into HDR10, HLG,
/// scRGB, BT.2020 linear, FreeSync 2 and Display P3 on the GPU and read back,
/// with the SDR image a screenshot takes.
#[test]
fn the_output_pass_codes_as_keinbonus_does() {
    use super::output::{OutputPass, OutputSettings, SCENE_HEADROOM, ToneCurve};
    use keinbonus::hdr::itm::MethodC;
    use keinbonus::transfer::Curve;
    use majestix_vk::{Barriers, ImageBarrier, ImageDesc, Scope};
    use numerobis::vulkan::swapchain::{Encoding, Output, Precision};

    let _serial = serial();
    messages().clear();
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
    assert!(expanded.expansion.is_some(), "Method C for 203 to 1000 cd/m²");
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
    let mut curve = keinbonus::hdr::formats::Hdr10Plus::from_maxrgb(203.0 * 8.0, 300.0, &[]);
    curve.fit_basic_curve(1000.0, super::output::ANCHORS);
    // The sRGB curve, beyond 1 as the shader extends it.
    let decode = |e: f64| {
        if e > 0.040_45 {
            ((e + 0.055) / 1.055).powf(2.4)
        } else {
            e / 12.92
        }
    };
    // What keinbonus says the first channel of grey `enc` becomes, under a
    // white UI layer covering `ui`.
    let expected = |output: Output, settings: &OutputSettings, enc: f64, ui: f64| -> f64 {
        let mut lin = decode(enc);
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
    };
    // SAFETY: a test instance and device of its own; the queue is waited idle before anything is freed.
    unsafe {
        let mut gpu = Gpu::new().expect("Vulkan instance with validation");
        let mem_props = gpu
            .instance
            .get_physical_device_memory_properties(gpu.physical);
        let (layer, queue) = gpu.adopt().expect("majestix-vk device");
        let device = gpu.device.clone();
        let mut frames = majestix_vk::Frames::new(&layer, &queue, 1).expect("frames");
        let mut pass = OutputPass::new(&layer).expect("output pass");
        let extent = vk::Extent2D {
            width: 4,
            height: 4,
        };
        let (ten, float) = (
            vk::Format::A2B10G10R10_UNORM_PACK32,
            vk::Format::R16G16B16A16_SFLOAT,
        );
        let (sdr, hdr) = (vk::Format::B8G8R8A8_UNORM, float);
        let hdr10 = Output::Hdr10(Precision::Bits10);
        // Half covered, as 8 bits store it.
        const HALF: f64 = 128.0 / 255.0;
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
            // Full HDR's scene goes beyond 1, to three times SDR white encoded.
            let scale = if scene_format == hdr { 3.0 } else { 1.0 };
            let target = layer
                .create_image(&ImageDesc::d2(
                    format,
                    extent.width,
                    extent.height,
                    vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
                ))
                .expect("target");
            pass.ensure_pipeline(format, output, None).expect("pipeline");
            pass.make_targets(scene_format, extent, &[target])
                .expect("targets");
            let (scene, ui, sdr_image) = {
                let t = pass.targets.as_ref().expect("made");
                (t.scene, t.ui, t.sdr.as_ref().map(|s| s.0))
            };
            assert_eq!(sdr_image.is_some(), scene_format == hdr, "an SDR image for full HDR");
            let texel = if format == vk::Format::R16G16B16A16_SFLOAT { 8 } else { 4 };
            let size = u64::from(extent.width * extent.height) * texel;
            for v in [0u8, 1, 10, 64, 128, 200, 255] {
                let (buffer, memory) = super::vk_util::create_buffer(
                    &device,
                    &mem_props,
                    size,
                    vk::BufferUsageFlags::TRANSFER_DST,
                    super::Place::READBACK,
                )
                .expect("readback");
                let frame = frames.begin().expect("frame");
                let mut rec = frame.record().expect("record");
                let written = Scope::new(
                    vk::PipelineStageFlags2::CLEAR,
                    vk::AccessFlags2::TRANSFER_WRITE,
                );
                let to_clear = |image| {
                    ImageBarrier::whole(
                        image,
                        Scope::NONE,
                        written,
                        vk::ImageLayout::UNDEFINED,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    )
                };
                rec.barrier(&Barriers {
                    images: &[to_clear(scene), to_clear(ui)],
                    ..Barriers::default()
                });
                // As the scene image stores it.
                let enc = if scene_format == hdr {
                    keinbonus::half::to_f64(keinbonus::half::from_f64(f64::from(v) / 255.0 * scale))
                } else {
                    f64::from(v) / 255.0
                };
                let grey = enc as f32;
                // White, premultiplied.
                let cover = ui_cover as f32;
                for (image, color) in [(scene, [grey, grey, grey, 1.0]), (ui, [cover; 4])] {
                    rec.clear_color_image(
                        image,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        vk::ClearColorValue { float32: color },
                        &[image.whole()],
                    );
                }
                let cleared = |image| {
                    ImageBarrier::whole(
                        image,
                        written,
                        Scope::new(
                            vk::PipelineStageFlags2::FRAGMENT_SHADER,
                            vk::AccessFlags2::SHADER_SAMPLED_READ,
                        ),
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                    )
                };
                rec.barrier(&Barriers {
                    images: &[cleared(scene), cleared(ui)],
                    ..Barriers::default()
                });
                pass.record(
                    &mut rec,
                    (0, target),
                    extent,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                );
                rec.barrier(&Barriers {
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
                    ..Barriers::default()
                });
                device.cmd_copy_image_to_buffer(
                    rec.raw(),
                    target.raw(),
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    buffer,
                    &[vk::BufferImageCopy {
                        image_subresource: vk::ImageSubresourceLayers {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            mip_level: 0,
                            base_array_layer: 0,
                            layer_count: 1,
                        },
                        image_extent: vk::Extent3D {
                            width: extent.width,
                            height: extent.height,
                            depth: 1,
                        },
                        ..Default::default()
                    }],
                );
                // A screenshot: the UI layer laid over the scene image.
                let region = vk::BufferImageCopy {
                    image_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    },
                    image_extent: vk::Extent3D {
                        width: extent.width,
                        height: extent.height,
                        depth: 1,
                    },
                    ..Default::default()
                };
                let merged = (ui_cover > 0.0 || sdr_image.is_some()).then(|| {
                    super::vk_util::create_buffer(
                        &device,
                        &mem_props,
                        u64::from(extent.width * extent.height) * 4,
                        vk::BufferUsageFlags::TRANSFER_DST,
                        super::Place::READBACK,
                    )
                    .expect("merged readback")
                });
                // An HDR screenshot: what the display gets, as scRGB.
                #[cfg(feature = "hdr")]
                let hdr_shot = pass.record_hdr_shot(&mut rec, extent).expect("HDR shot");
                #[cfg(feature = "hdr")]
                let hdr_copy = hdr_shot.as_ref().map(|shot| {
                    let (buffer, memory) = super::vk_util::create_buffer(
                        &device,
                        &mem_props,
                        u64::from(extent.width * extent.height) * 8,
                        vk::BufferUsageFlags::TRANSFER_DST,
                        super::Place::READBACK,
                    )
                    .expect("HDR shot readback");
                    rec.barrier(&Barriers {
                        images: &[ImageBarrier::whole(
                            shot.image,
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
                    device.cmd_copy_image_to_buffer(
                        rec.raw(),
                        shot.image.raw(),
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        buffer,
                        &[region],
                    );
                    (buffer, memory)
                });
                if let Some((merged, _)) = merged {
                    let shot = match sdr_image {
                        Some(image) => {
                            assert!(pass.record_sdr(&mut rec, extent), "full HDR's SDR image");
                            image
                        }
                        None => {
                            pass.record_merge(&mut rec, extent);
                            scene
                        }
                    };
                    rec.barrier(&Barriers {
                        images: &[ImageBarrier::whole(
                            shot,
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
                    device.cmd_copy_image_to_buffer(
                        rec.raw(),
                        shot.raw(),
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        merged,
                        &[region],
                    );
                }
                let recorded = rec.finish().expect("finish");
                frame
                    .submit(&queue, [recorded], &[], &[])
                    .expect("submit");
                layer.wait_idle().expect("idle");
                #[cfg(feature = "hdr")]
                if let (Some(shot), Some((buffer, memory))) = (hdr_shot, hdr_copy) {
                    let ptr = device
                        .map_memory(memory, 0, 8, vk::MemoryMapFlags::empty())
                        .expect("map");
                    let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), 2);
                    let got = keinbonus::half::to_f64(u16::from_le_bytes([bytes[0], bytes[1]]));
                    device.unmap_memory(memory);
                    device.destroy_buffer(buffer, None);
                    vk_util::free_memory(&device, memory);
                    pass.retire_shot(shot);
                    let want = expected(Output::ScRgb, settings, enc, ui_cover);
                    assert!(
                        (got - want).abs() <= (want.abs() * 2e-3).max(1e-4) * 1.01,
                        "{output:?}'s HDR shot of grey {enc}: GPU {got}, keinbonus {want}"
                    );
                }
                if let Some((merged, merged_memory)) = merged {
                    let ptr = device
                        .map_memory(merged_memory, 0, 4, vk::MemoryMapFlags::empty())
                        .expect("map");
                    let blue = *ptr.cast::<u8>();
                    device.unmap_memory(merged_memory);
                    device.destroy_buffer(merged, None);
                    vk_util::free_memory(&device, merged_memory);
                    // The SDR image's blend: the scene, clipped at white,
                    // under white at `ui_cover`.
                    let want = (255.0 * (enc.min(1.0) * (1.0 - ui_cover) + ui_cover)).round();
                    assert!(
                        (f64::from(blue) - want).abs() <= 1.0,
                        "screenshot of grey {enc}: GPU {blue}, SDR {want}"
                    );
                }
                let ptr = device
                    .map_memory(memory, 0, size, vk::MemoryMapFlags::empty())
                    .expect("map");
                let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), 8);
                let (got, step) = match format {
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
                };
                device.unmap_memory(memory);
                device.destroy_buffer(buffer, None);
                vk_util::free_memory(&device, memory);
                let want = expected(output, settings, enc, ui_cover);
                assert!(
                    (got - want).abs() <= step * 1.01,
                    "{output:?} grey {enc} (UI {ui_cover}, expanded {}, tone {:?}): GPU {got}, keinbonus {want}",
                    settings.expansion.is_some(),
                    settings.tone
                );
            }
            pass.release_targets();
            layer.retire(target);
        }
        pass.destroy();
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

/// Full HDR's frame statistics: a 16-bit float scene image of one light,
/// counted on the GPU, read back in the slot's next frame as the HDR10+
/// curve's scene peak.
#[cfg(feature = "hdr")]
#[test]
fn the_frame_statistics_count_the_scene_image() {
    use super::hdr_stats::HdrStats;
    use majestix_vk::{Barriers, ImageBarrier, ImageDesc, Scope, ViewDesc};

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
            let written = Scope::new(
                vk::PipelineStageFlags2::CLEAR,
                vk::AccessFlags2::TRANSFER_WRITE,
            );
            rec.barrier(&Barriers {
                images: &[ImageBarrier::whole(
                    scene,
                    Scope::NONE,
                    written,
                    vk::ImageLayout::UNDEFINED,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                )],
                ..Barriers::default()
            });
            rec.clear_color_image(
                scene,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::ClearColorValue {
                    float32: [2.0, 1.0, 0.5, 1.0],
                },
                &[scene.whole()],
            );
            rec.barrier(&Barriers {
                images: &[ImageBarrier::whole(
                    scene,
                    written,
                    Scope::new(
                        vk::PipelineStageFlags2::COMPUTE_SHADER,
                        vk::AccessFlags2::SHADER_SAMPLED_READ,
                    ),
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                )],
                ..Barriers::default()
            });
            stats.record(&mut rec, &frame, scene, extent, paper_white as f32);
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
        assert!(peak >= nits * 0.99 && peak <= nits * 1.1, "peak {peak}, light {nits}");
        assert!(!curve.bezier_curve_anchors.is_empty(), "above 1000 cd/m²: rolled off");
    }
    let messages = messages();
    assert!(
        messages.is_empty(),
        "Vulkan validation:
{}",
        messages.join("
")
    );
}
