//! Recording the 3D scene: sky, world layers, entities. The terrain's
//! draw paths are in [`terrain`].

mod terrain;

use crate::Blending;
use crate::pass::inputs::Input;
use crate::pass::scene::ScenePass;
use crate::pipeline::world::{DrawLight, FogInput, Mode};
use crate::query::Timer as _;
use crate::{
    LineStyle, MeshId, RenderLayer, Renderer, SceneFrame, Sky, SkyKind, WeatherDraw, WorldDraw,
    memory::globals, memory::mesh_arena, pipeline,
};
use glam::{Mat4, Vec3};
use majestix_core::backend::{Commands, InPass as InPassOf};
use majestix_core::desc::{IndexType, Viewport};
use melon_base::gfx::TextureId;
use melon_shaderpack::ir::Switch;
use melon_world::mesh::{LineSegment, WorldVertex};
use melon_world::particle::mesh::ParticleQuad;
use melon_world::projection::world_projection;
use miraculix::cast::Cast;

/// Which layers of the scene a pass draws.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScenePart {
    All,
    World,
    Hand,
    /// A shader pack's gbuffers before the deferred passes (the hand
    /// apart, after `depthtex2` is copied), and after them.
    PackOpaque,
    PackTranslucent,
}

/// The GPU timer's and the profilers' name for `layer`; terrain and
/// translucent terrain are named per mode where they are drawn.
fn layer_label(layer: RenderLayer) -> Option<&'static str> {
    Some(match layer {
        RenderLayer::Sky => "sky",
        RenderLayer::Entities => "entities",
        RenderLayer::Particles => "particles",
        RenderLayer::Shadows => "shadows",
        RenderLayer::Crumbling => "crumbling",
        RenderLayer::WaterMask => "water_mask",
        RenderLayer::Atmosphere => "atmosphere",
        RenderLayer::Border => "world_border",
        RenderLayer::Hand => "hand",
        RenderLayer::Terrain | RenderLayer::Translucent | RenderLayer::OutlineOnly => return None,
    })
}

/// The category a model draws in; `writes_depth`: a blended one writes
/// depth (entities and the hand, not particles).
fn model_mode(entity: &crate::EntityDraw, writes_depth: bool) -> Mode {
    match entity.blend {
        Blending::Overlay => Mode::WorldBorder,
        Blending::Additive if entity.scroll.is_some() => Mode::EnergySwirl,
        _ if entity.scroll.is_some() => Mode::Scrolled,
        Blending::Translucent if writes_depth => Mode::EntityTranslucent,
        Blending::Translucent => Mode::Translucent,
        Blending::Text => Mode::Text,
        Blending::Opaque => Mode::Opaque,
        Blending::Additive => Mode::Lightning,
    }
}

impl ScenePart {
    fn has(self, layer: RenderLayer) -> bool {
        match self {
            Self::All => true,
            Self::World => layer != RenderLayer::Hand,
            Self::Hand => layer == RenderLayer::Hand,
            Self::PackOpaque => matches!(
                layer,
                RenderLayer::Terrain
                    | RenderLayer::Sky
                    | RenderLayer::Entities
                    | RenderLayer::Particles
                    | RenderLayer::Crumbling
                    | RenderLayer::WaterMask
            ),
            // What draws before the deferred passes draws nothing here
            // (`Gbuffers::drawing` says which pass a draw is in).
            Self::PackTranslucent => matches!(
                layer,
                RenderLayer::Entities
                    | RenderLayer::Translucent
                    | RenderLayer::Particles
                    | RenderLayer::Atmosphere
                    | RenderLayer::Border
                    | RenderLayer::Hand
            ),
        }
    }
}

impl<P: crate::Platform> Renderer<P> {
    /// Pass 1.
    pub(crate) fn record_scene(
        &self,
        scene: &SceneFrame,
        part: ScenePart,
        pass: &mut ScenePass<'_, '_, P::B>,
    ) {
        self.recording.forget_all();
        let features = self.recording.features.get();
        let oit = self.oit.active && part.has(RenderLayer::Translucent) && !self.pack_drawing();
        for layer in RenderLayer::ORDER {
            // Improved Transparency draws these layers in its stages
            // (`pass::oit`), at the translucent terrain's place.
            if oit && layer.in_oit() {
                if layer == RenderLayer::Translucent
                    && let Some(world) = &scene.world
                {
                    self.record_oit(scene, world, pass);
                }
                continue;
            }
            if !part.has(layer)
                || (layer == RenderLayer::Shadows
                    && !features.on(crate::frame::world::WorldFeature::BlobShadows))
                // Vanilla 26.4's mask is its own pass, before the scene's
                // (`pass::inputs`); a shader pack's writes depth here.
                || (layer == RenderLayer::WaterMask && !self.pack_drawing())
            {
                continue;
            }
            if let Some(label) = layer_label(layer) {
                self.gpu_timer.counted_pass(pass.in_pass(), label);
            }
            self.recording.layer.set(layer);
            // A pack's hand keeps the depth: its own is scaled toward the
            // middle (`MC_HAND_DEPTH`).
            if layer.clears_depth() && !self.pack_drawing() {
                pass.in_pass().clear_depth(crate::frame::DEPTH_CLEAR);
            }
            self.record_layer(scene, layer, pass);
            if let Some(label) = layer_label(layer) {
                self.gpu_timer.mark_in(pass.in_pass(), label);
            }
        }
        // A layer that had nothing to draw left its counted pass open: it
        // has to end in this render pass.
        self.gpu_timer.close_pass_in(pass.in_pass());
    }

    /// `layer`'s draws into the open pass of `pass`.
    pub(crate) fn record_layer(
        &self,
        scene: &SceneFrame,
        layer: RenderLayer,
        pass: &mut ScenePass<'_, '_, P::B>,
    ) {
        match layer {
            RenderLayer::Sky => {
                if self.inputs.drawn.on(Input::Sky) {
                    self.blit_sky(pass.in_pass());
                } else if let Some(sky) = &scene.sky {
                    self.record_sky(pass.in_pass(), sky, scene.world.as_ref());
                }
            }
            RenderLayer::Terrain | RenderLayer::Translucent => {
                let Some(world) = &scene.world else { return };
                let view_proj = self.world_view_projection(world, layer);
                self.record_terrain(world, layer, view_proj, pass);
                if layer == RenderLayer::Translucent {
                    let fog = self.model_fog(world, layer);
                    self.draw_lines(
                        pass.in_pass(),
                        scene,
                        world,
                        (view_proj, fog),
                        LineStyle::TranslucentAfterTerrain,
                    );
                }
            }
            RenderLayer::Atmosphere => {
                let Some(world) = &scene.world else { return };
                let ip = pass.in_pass();
                let view_proj = self.world_view_projection(world, layer);
                let fog = FogInput::Chunk;
                if self.inputs.drawn.on(Input::Clouds) {
                    // Improved Transparency's stages take them (`pass::oit`).
                    if self.recording.oit.get() != crate::record::OitDraw::Around {
                        self.blit_clouds(ip);
                    }
                } else if let Some(clouds) = &scene.clouds {
                    self.draw_clouds(ip, clouds, world, view_proj);
                }
                for weather in &scene.weather {
                    if self.bind_world_pass(ip, weather.atlas, Mode::Weather) {
                        self.draw_weather(
                            ip,
                            weather,
                            view_proj * world.relative_to(weather.model, weather.origin),
                            &world.light([1.0, 1.0, 1.0, 1.0]).fogged(fog),
                        );
                    }
                }
            }
            RenderLayer::Entities
            | RenderLayer::Particles
            | RenderLayer::Border
            | RenderLayer::Hand => {
                let Some(world) = &scene.world else { return };
                self.record_models(pass.in_pass(), scene, world, layer);
            }
            RenderLayer::WaterMask | RenderLayer::Crumbling | RenderLayer::Shadows => {
                let Some(world) = &scene.world else { return };
                self.record_overlays(pass.in_pass(), scene, world, layer);
            }
            // The outline pass alone draws it.
            RenderLayer::OutlineOnly => {}
        }
    }

    /// The clouds' mesh, seen through `view_proj`.
    pub(crate) fn draw_clouds(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        clouds: &crate::CloudDraw,
        world: &WorldDraw,
        view_proj: Mat4,
    ) {
        if self.bind_world_pass(ip, clouds.draw.atlas, Mode::Clouds) {
            let at = world
                .relative_to(clouds.draw.model, clouds.draw.origin)
                .w_axis
                .truncate();
            self.draw_world_mesh(
                ip,
                clouds.draw.mesh,
                (view_proj, at),
                &world.light(clouds.color).fogged(FogInput::Chunk),
                None,
            );
        }
    }

    /// The entities, particles or hand of `layer`, with their lines.
    pub(crate) fn record_models(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        scene: &SceneFrame,
        world: &WorldDraw,
        layer: RenderLayer,
    ) {
        let view_proj = self.world_view_projection(world, layer);
        // Opaque first, then the blended ones; the see-through
        // models of the world far to near, as vanilla's
        // `TranslucentFeatureRenderPhase` sorts its submits, so
        // a nearer one blends over what lies behind it.
        let eye = world.eye_fraction();
        let mut entities: Vec<(f32, &crate::EntityDraw)> = scene
            .entities
            .iter()
            .filter(|e| e.layer == layer)
            .map(|e| {
                let sorted = layer == RenderLayer::Entities && e.blend == Blending::Translucent;
                let nearness = if sorted {
                    let at = world.relative_to(e.model, e.origin).w_axis.truncate();
                    -at.distance_squared(eye)
                } else {
                    0.0
                };
                (nearness, e)
            })
            .collect();
        entities.sort_by(|a, b| a.1.blend.cmp(&b.1.blend).then(a.0.total_cmp(&b.0)));
        // Vanilla's `ITEM_TRANSLUCENT` and `ENTITY_TRANSLUCENT`
        // write depth: a see-through model stays in front of
        // the water and glass drawn after it, and its glint
        // (depth `EQUAL`) finds it. Particles keep the pipeline
        // that leaves depth alone.
        let writes_depth = layer != RenderLayer::Particles;
        let fog = self.model_fog(world, layer);
        // The opaque gizmo lines go with the solid entities
        // (vanilla's solid phase), before the blended ones.
        let mut lines_drawn = layer != RenderLayer::Entities;
        let mut bound = None;
        for (_, entity) in entities {
            if !lines_drawn && entity.blend != Blending::Opaque {
                lines_drawn = true;
                bound = None;
                for style in [LineStyle::Opaque, LineStyle::OpaqueDepthBias] {
                    self.draw_lines(ip, scene, world, (view_proj, fog), style);
                }
            }
            let mode = model_mode(entity, writes_depth);
            let at = (
                view_proj * world.relative_to(entity.model, entity.origin),
                Vec3::ZERO,
            );
            let light = self.model_light(world, entity, fog);
            // Block entities through `gbuffers_block`: another pipeline.
            let block_entities = entity.pack.block_entity();
            if self.recording.block_entities.replace(block_entities) != block_entities {
                bound = None;
            }
            if self.bind_world_pass_once(ip, entity.atlas, mode, &mut bound) {
                self.draw_world_mesh(ip, entity.mesh, at, &light, None);
            }
            if entity.glint.on() {
                bound = None;
                let glint = if entity.glint.is_armor() {
                    scene.glint_armor
                } else {
                    scene.glint_item
                };
                if let Some(glint) = glint
                    && self.bind_glint_pass(ip, entity.atlas, glint)
                {
                    self.draw_world_mesh(
                        ip,
                        entity.mesh,
                        at,
                        &light.glinted(entity.glint.scale()),
                        None,
                    );
                }
            }
        }
        self.recording.block_entities.set(false);
        if layer == RenderLayer::Particles {
            self.draw_particles(ip, scene, world, (view_proj, fog));
        }
        if !lines_drawn {
            for style in [LineStyle::Opaque, LineStyle::OpaqueDepthBias] {
                self.draw_lines(ip, scene, world, (view_proj, fog), style);
            }
        }
        // A pack's passes draw no blob shadows, whose layer has the
        // blended lines (the block outline): they come with the entities,
        // through `gbuffers_line` before the deferred passes. The outline
        // of a translucent block stays after the translucent terrain.
        if layer == RenderLayer::Entities && self.pack_drawing() {
            for style in [LineStyle::Translucent, LineStyle::TranslucentNoDepthWrite] {
                self.draw_lines(ip, scene, world, (view_proj, fog), style);
            }
        }
        if layer == RenderLayer::Hand {
            self.draw_lines(ip, scene, world, (view_proj, fog), LineStyle::Hud);
        }
    }

    /// `render3dHud`'s lines (the F3 crosshair) over a shader pack's image:
    /// the pack has no program for lines, so vanilla's pipeline draws them
    /// on the depth cleared with the image, as after the hand.
    pub(crate) fn record_hud_lines(&self, ip: &mut crate::PassOf<'_, '_, P>, scene: &SceneFrame) {
        let Some(world) = &scene.world else { return };
        self.recording.forget_all();
        self.recording.layer.set(RenderLayer::Hand);
        let view_proj = self.world_view_projection(world, RenderLayer::Hand);
        self.draw_lines(
            ip,
            scene,
            world,
            (view_proj, FogInput::None),
            LineStyle::Hud,
        );
    }

    /// A model's light: its own or the eye's colour, its alpha, overlay
    /// and scroll; while a pack draws, its ids and light levels.
    fn model_light(
        &self,
        world: &WorldDraw,
        entity: &crate::EntityDraw,
        fog: FogInput,
    ) -> DrawLight {
        let [r, g, b] =
            entity
                .light
                .unwrap_or([world.ambient[0], world.ambient[1], world.ambient[2]]);
        let light = world
            .light([r, g, b, entity.alpha])
            .fogged(fog)
            .overlaid(entity.overlay)
            .scrolled(entity.scroll)
            .identified(self.pack_ids_of(entity.pack));
        let pack_item = self
            .pack
            .as_ref()
            .filter(|p| p.drawing())
            .map_or(0, |p| p.item_of(entity.item));
        let light = DrawLight {
            from_atlas: entity.atlas == world.atlas,
            pack_item,
            ..light
        };
        // A pack reads light levels, not vanilla's colour.
        match entity.pack {
            crate::PackId::Entity { light: levels, .. }
            | crate::PackId::Lit(levels)
            | crate::PackId::Block { light: levels, .. }
                if self.pack_drawing() =>
            {
                light.leveled(levels)
            }
            _ => light,
        }
    }

    /// Half of a pack's shadow pass from the shadow camera's `view`: the
    /// terrain's solid and cutout runs and the opaque entities, or
    /// (`translucent`) the translucent terrain and the blended entities.
    /// Each through the shadow program for it; what has none casts no
    /// shadow.
    pub(crate) fn record_shadow(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        scene: &SceneFrame,
        (world, shadow): (&WorldDraw, &crate::ShadowDraw),
        (view, translucent): (Mat4, bool),
    ) {
        self.recording.forget_all();
        let light = world.light([1.0; 4]);
        let (layer, terrain): (RenderLayer, &[(Mode, &[crate::ChunkDraw])]) = if translucent {
            (
                RenderLayer::Translucent,
                &[(Mode::TranslucentTerrain, &shadow.translucent)],
            )
        } else {
            (
                RenderLayer::Terrain,
                &[
                    (Mode::Solid, &shadow.chunks),
                    (Mode::Opaque, &shadow.cutout),
                ],
            )
        };
        let switches = self
            .pack_switches_drawing()
            .unwrap_or_else(|| melon_shaderpack::ir::Switches::of(&[]));
        let terrain_on = if translucent {
            switches.on(Switch::ShadowTranslucent)
        } else {
            switches.on(Switch::ShadowTerrain)
        };
        self.recording.layer.set(layer);
        if terrain_on {
            for &draws in terrain {
                self.draw_terrain_layer(ip, world, draws, (view, &light), None, true);
            }
        }
        self.recording.layer.set(RenderLayer::Entities);
        let mut bound = None;
        for entity in scene.entities.iter().chain(&shadow.entities).filter(|e| {
            e.layer == RenderLayer::Entities
                && (e.blend != Blending::Opaque) == translucent
                && casts_shadow(e.pack, switches)
        }) {
            let block_entities = entity.pack.block_entity();
            if self.recording.block_entities.replace(block_entities) != block_entities {
                bound = None;
            }
            let mode = model_mode(entity, true);
            if self.bind_world_pass_once(ip, entity.atlas, mode, &mut bound) {
                let light = self.model_light(world, entity, FogInput::None);
                let at = (
                    view * world.relative_to(entity.model, entity.origin),
                    Vec3::ZERO,
                );
                self.draw_world_mesh(ip, entity.mesh, at, &light, None);
            }
        }
        self.recording.block_entities.set(false);
    }

    /// The water mask, the block breaking overlay or the shadows: `layer`'s
    /// entities, each through one pipeline.
    pub(crate) fn record_overlays(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        scene: &SceneFrame,
        world: &WorldDraw,
        layer: RenderLayer,
    ) {
        let view_proj = self.world_view_projection(world, layer);
        let fog = self.model_fog(world, layer);
        let (mode, light) = match layer {
            RenderLayer::WaterMask => (Mode::WaterMask, DrawLight::tint([1.0; 4])),
            RenderLayer::Crumbling => (Mode::Crumbling, DrawLight::tint([1.0; 4])),
            _ => (Mode::Translucent, DrawLight::tint([1.0; 4]).fogged(fog)),
        };
        let mut bound = None;
        for entity in scene.entities.iter().filter(|e| e.layer == layer) {
            if self.bind_world_pass_once(ip, entity.atlas, mode, &mut bound) {
                let mvp = view_proj * world.relative_to(entity.model, entity.origin);
                self.draw_world_mesh(ip, entity.mesh, (mvp, Vec3::ZERO), &light, None);
            }
        }
        if layer == RenderLayer::Shadows {
            // Vanilla's `shapeOutlines`, then `translucentGizmos`.
            for style in [LineStyle::Translucent, LineStyle::TranslucentNoDepthWrite] {
                self.draw_lines(ip, scene, world, (view_proj, fog), style);
            }
        }
    }

    /// How the fog finds the distance of a model drawn in `layer`.
    pub(crate) fn model_fog(&self, world: &WorldDraw, layer: RenderLayer) -> FogInput {
        if layer == RenderLayer::Hand {
            return FogInput::None;
        }
        let fov = world.fov_for(layer);
        let projection = world_projection(fov, self.aspect_ratio(), world.far);
        FogInput::Model(globals::inverse_scale(&projection))
    }

    /// The world camera's `projection * rotation` for `layer`.
    pub(crate) fn world_view_projection(&self, world: &WorldDraw, layer: RenderLayer) -> Mat4 {
        self.jittered(self.world_view_projection_still(world, layer))
    }

    /// [`Self::world_view_projection`] without the frame's jitter.
    pub(crate) fn world_view_projection_still(
        &self,
        world: &WorldDraw,
        layer: RenderLayer,
    ) -> Mat4 {
        let fov = world.fov_for(layer);
        let mut rotation = world.view;
        rotation.w_axis = glam::Vec4::W;
        let distortion = if layer == RenderLayer::Hand {
            Mat4::IDENTITY
        } else {
            world.distortion
        };
        world_projection(fov, self.aspect_ratio(), world.far)
            * world.bob
            * distortion
            * rotation
            * Mat4::from_translation(-world.eye_fraction())
    }

    /// The depth a cleared pixel has: Melon's reversed one, or a pack's 1.
    pub(crate) fn depth_clear(&self) -> f32 {
        if self.pack_drawing() {
            1.0
        } else {
            crate::frame::DEPTH_CLEAR
        }
    }

    /// The title screen's panorama, or the sky's discs and bodies: after the
    /// opaque terrain, only where its depth is still clear.
    pub(crate) fn record_sky(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        sky: &Sky,
        world: Option<&WorldDraw>,
    ) {
        if let Some(cubemap) = sky.cubemap
            && !self.pack_drawing()
            && let Some(texture) = self.memory.textures.cubemaps.get(cubemap.0)
        {
            let projection = glam::camera::rh::proj::vulkan::perspective(
                sky.fov_y_degrees.to_radians(),
                self.aspect_ratio(),
                pipeline::sky::Z_NEAR,
                pipeline::sky::Z_FAR,
            );
            let view_proj = projection * sky.view;
            let push = view_proj.to_cols_array();
            ip.bind_pipeline(self.pipes().sky);
            ip.push_bytes(
                0,
                pipeline::push_constant_bytes(&push, pipeline::sky::PUSH_CONSTANT_SIZE),
            );
            let cube = self.memory.sky_cube.buffer();
            ip.bind_vertex_buffers(0, &[(cube, 0)]);
            self.recording.vertex_buffer.set(Some(cube));
            ip.bind_set(0, &texture.set, &[]);
            ip.draw(
                pipeline::sky::CUBE_VERTICES.len().wrapping_as::<u32>(),
                1,
                0,
                0,
            );
        }

        if sky.celestials.is_empty() && sky.occluder.is_none() {
            return;
        }
        let far = world.map_or(200.0, |w| w.far);
        let view_proj =
            self.jittered(world_projection(sky.fov_y_degrees, self.aspect_ratio(), far) * sky.view);
        // At the cleared depth, so the depth test keeps the sky to where
        // the opaque terrain drawn before it left the depth clear.
        let extent = self.world_extent();
        let viewport = |depth: (f32, f32)| Viewport {
            x: 0.0,
            y: 0.0,
            width: extent.width.nearest_as::<f32>(),
            height: extent.height.nearest_as::<f32>(),
            min_depth: depth.0,
            max_depth: depth.1,
        };
        let clear = self.depth_clear();
        Commands::set_viewport(ip, &viewport((clear, clear)));
        let switches = self.pack_switches_drawing();
        for body in &sky.celestials {
            let shown = switches.is_none_or(|s| match body.part {
                crate::SkyPart::Sun => s.on(Switch::Sun),
                crate::SkyPart::Moon => s.on(Switch::Moon),
                crate::SkyPart::Stars => s.on(Switch::Stars),
                _ => true,
            });
            if shown && self.bind_sky_pass(ip, body.atlas, (body.kind, body.part)) {
                self.draw_world_mesh(
                    ip,
                    body.mesh,
                    (view_proj * body.model, Vec3::ZERO),
                    &DrawLight::tint(body.tint),
                    None,
                );
            }
        }
        // Vanilla 26.4 `SkyRenderer.renderSkyOccluder`: after the sky's
        // bodies, the fog's colour over what lies below the horizon. A
        // shader pack draws its own sky (and Melon's dark disc).
        if let Some(occluder) = &sky.occluder
            && !self.pack_drawing()
        {
            let push = pipeline::sky::occluder_push(view_proj, occluder.color, occluder.angles);
            ip.bind_pipeline(self.pipes().occluder);
            self.recording.forget_pushes();
            ip.push_bytes(
                0,
                pipeline::push_constant_bytes(&push, pipeline::sky::OCCLUDER_PUSH_SIZE),
            );
            ip.draw(3, 1, 0, 0);
        }
        Commands::set_viewport(ip, &viewport((0.0, 1.0)));
    }

    /// The [`LineDraw`](crate::LineDraw)s of `style`, through
    /// `shaders/lines.vert`. Each one's offset is the eye in its mesh's
    /// space: the point the shader pulls its lines toward.
    pub(crate) fn draw_lines(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        scene: &SceneFrame,
        world: &WorldDraw,
        (view_proj, fog): (Mat4, FogInput),
        style: LineStyle,
    ) {
        let mode = match style {
            LineStyle::Opaque | LineStyle::Hud => Mode::Lines,
            LineStyle::OpaqueDepthBias => Mode::LinesDepthBias,
            LineStyle::Translucent | LineStyle::TranslucentAfterTerrain => Mode::LinesTranslucent,
            LineStyle::TranslucentNoDepthWrite => Mode::LinesNoDepthWrite,
        };
        let mut lines = scene
            .lines
            .iter()
            .filter(|line| line.style == style)
            .peekable();
        if lines.peek().is_none() || !self.bind_world_pass(ip, self.white_texture(), mode) {
            return;
        }
        let light = DrawLight::tint([1.0; 4]).fogged(fog);
        for line in lines {
            let Some(slot) = self.memory.line_meshes.slot(line.mesh.0) else {
                continue;
            };
            if slot.count == 0 {
                continue;
            }
            let model = world.relative_to(line.model, line.origin);
            let eye = model.inverse().transform_point3(world.eye_fraction());
            let (buffer, base) = self.memory.line_meshes.location(slot);
            let offset = u64::from(base) * std::mem::size_of::<LineSegment>() as u64;
            self.push_world(ip, view_proj * model, eye, &light);
            ip.bind_vertex_buffers(1, &[(buffer, offset)]);
            // One quad of the shared index buffer per segment.
            ip.draw_indexed(6, slot.count, 0, 0, 0);
        }
    }

    /// The [`ParticleDraw`](crate::ParticleDraw)s, cut out then
    /// blended, through `shaders/particle.vert`.
    fn draw_particles(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        scene: &SceneFrame,
        world: &WorldDraw,
        (view_proj, fog): (Mat4, FogInput),
    ) {
        let light = world.light([1.0; 4]).fogged(fog);
        self.recording
            .stage
            .set(crate::pack::geometry::render_stage(
                RenderLayer::Particles,
                Mode::Opaque,
                false,
            ));
        for (translucent, vanilla) in [false, true].into_iter().zip(self.pipes().particles) {
            // A pack's `gbuffers_particles` (and `_translucent`), each in
            // its own pass.
            let mode = if translucent {
                Mode::Translucent
            } else {
                Mode::Opaque
            };
            let Some(pass) = self.pack_pipeline(
                mode,
                crate::pack::prelude::DrawKind::Particles,
                Some(vanilla),
            ) else {
                continue;
            };
            for draw in scene
                .particles
                .iter()
                .filter(|d| d.translucent == translucent)
            {
                let Some(slot) = self.memory.particle_meshes.slot(draw.mesh.0) else {
                    continue;
                };
                if !self.bind_world_pipeline(ip, draw.atlas, pass) {
                    continue;
                }
                let (buffer, base) = self.memory.particle_meshes.location(slot);
                let mvp = view_proj * world.relative_to(Mat4::IDENTITY, draw.origin);
                self.push_world(ip, mvp, Vec3::ZERO, &light);
                let offset = u64::from(base) * std::mem::size_of::<ParticleQuad>() as u64;
                ip.bind_vertex_buffers(1, &[(buffer, offset)]);
                ip.draw_indexed(6, slot.count, 0, 0, 0);
            }
        }
    }

    /// Binds the world pipeline with `atlas`. `false` if the texture is gone.
    pub(crate) fn bind_world_pass(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        atlas: TextureId,
        mode: Mode,
    ) -> bool {
        let Some(pass) = self.world_pipeline(mode) else {
            return false;
        };
        self.set_stage(mode);
        self.bind_world_pipeline(ip, atlas, pass)
    }

    /// `renderStage` for draws of `mode` in the layer being drawn.
    fn set_stage(&self, mode: Mode) {
        self.recording
            .stage
            .set(crate::pack::geometry::render_stage(
                self.recording.layer.get(),
                mode,
                self.recording.block_entities.get(),
            ));
    }

    /// The switches of the pack whose gbuffers or shadow pass is open.
    pub(crate) fn pack_switches_drawing(&self) -> Option<melon_shaderpack::ir::Switches> {
        self.pack
            .as_ref()
            .filter(|p| p.drawing())
            .and_then(crate::pack::PackGpu::switches)
    }

    /// Whether a shader pack's shadow pass is open.
    pub(crate) fn pack_shadow(&self) -> bool {
        self.pack
            .as_ref()
            .is_some_and(crate::pack::PackGpu::drawing_shadow)
    }

    /// Whether a shader pack's gbuffers pass is open: draws take its
    /// pipelines, and none without one.
    pub(crate) fn pack_drawing(&self) -> bool {
        self.pack
            .as_ref()
            .is_some_and(crate::pack::PackGpu::drawing)
    }

    /// The pipeline for a draw of `mode` as `kind` in the layer being drawn:
    /// the pack's while one draws (`None`: it doesn't draw this), else `vanilla`.
    pub(crate) fn pack_pipeline(
        &self,
        mode: Mode,
        kind: crate::pack::prelude::DrawKind,
        vanilla: Option<crate::PipeOf<P>>,
    ) -> Option<crate::PipeOf<P>> {
        match self.pack.as_ref().filter(|p| p.drawing()) {
            Some(pack) => {
                let block_entities = self.recording.block_entities.get();
                pack.pipeline_for((self.recording.layer.get(), mode, kind, block_entities))
            }
            None => self.oit_pipeline(vanilla),
        }
    }

    /// `vanilla`, or what Improved Transparency draws instead (`pass::oit`):
    /// around its stages only what they don't draw, in one only what it
    /// does, through its pipelines.
    fn oit_pipeline(&self, vanilla: Option<crate::PipeOf<P>>) -> Option<crate::PipeOf<P>> {
        let draw = self.recording.oit.get();
        if draw == crate::record::OitDraw::Off {
            return vanilla;
        }
        let staged = vanilla.and_then(|v| self.pipes().oit.as_ref()?.of(v));
        match (draw, staged) {
            (crate::record::OitDraw::Around, None) => vanilla,
            (crate::record::OitDraw::Stage(stage), Some(staged)) => {
                Some(staged.stages[stage.index()])
            }
            _ => None,
        }
    }

    /// `entityId` and `blockEntityId` for a draw `id` names, while a pack
    /// draws (-1 otherwise).
    fn pack_ids_of(&self, id: crate::PackId) -> [i32; 2] {
        match self.pack.as_ref().filter(|p| p.drawing()) {
            Some(pack) => pack.ids_of(id),
            None => [-1, -1],
        }
    }

    /// The pipeline drawing vertex meshes of category `mode`: where a
    /// shader pack's gbuffers programs take vanilla's place.
    fn world_pipeline(&self, mode: Mode) -> Option<crate::PipeOf<P>> {
        use crate::pack::prelude::DrawKind;
        let kind = match self.recording.layer.get() {
            _ if mode == Mode::Weather => DrawKind::Weather,
            _ if crate::pack::geometry::is_line(mode) => DrawKind::Lines,
            RenderLayer::Hand => DrawKind::Hand,
            RenderLayer::Terrain | RenderLayer::Translucent => DrawKind::Blocks,
            _ => DrawKind::Models,
        };
        self.pack_pipeline(mode, kind, self.vanilla_world_pipeline(mode))
    }

    /// Vanilla's pipeline drawing vertex meshes of category `mode`.
    fn vanilla_world_pipeline(&self, mode: Mode) -> Option<crate::PipeOf<P>> {
        Some(match mode {
            Mode::Solid => self.pipes().solid,
            Mode::Opaque => self.pipes().world,
            Mode::Translucent => self.pipes().translucent,
            Mode::Lightning => self.pipes().lightning,
            Mode::EnergySwirl => self.pipes().energy_swirl,
            Mode::Scrolled => self.pipes().scrolled,
            Mode::WorldBorder => self.pipes().world_border,
            Mode::TranslucentTerrain => self.pipes().translucent_terrain,
            Mode::Text => self.pipes().text,
            Mode::EntityTranslucent => self.pipes().entity_translucent,
            Mode::Clouds => self.pipes().clouds,
            Mode::Weather => self.pipes().weather,
            Mode::Celestial => self.pipes().celestial,
            Mode::SkyDisc => self.pipes().sky_disc,
            Mode::SkyGlow => self.pipes().sky_glow,
            Mode::Crumbling => self.pipes().crumbling,
            Mode::WaterMask => return self.pipes().water_mask,
            Mode::Outline => self.pipes().outline,
            Mode::Lines => self.pipes().lines[0],
            Mode::LinesDepthBias => self.pipes().lines[1],
            Mode::LinesTranslucent => self.pipes().lines[2],
            Mode::LinesNoDepthWrite => self.pipes().lines[3],
            Mode::Glint => return None,
        })
    }

    /// [`Self::bind_world_pass`] unless `bound` says `mode` and `atlas` are
    /// bound already: consecutive draws of one kind bind once.
    fn bind_world_pass_once(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        atlas: TextureId,
        mode: Mode,
        bound: &mut Option<(Mode, TextureId)>,
    ) -> bool {
        if *bound != Some((mode, atlas)) {
            let ok = self.bind_world_pass(ip, atlas, mode);
            *bound = ok.then_some((mode, atlas));
        }
        bound.is_some()
    }

    /// Binds `pass`, built like the world pipeline, with `atlas`. `false` if
    /// the texture is gone.
    fn bind_world_pipeline(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        atlas: TextureId,
        pipeline: crate::PipeOf<P>,
    ) -> bool {
        let Some(texture) = self.memory.textures.list.get(atlas.0) else {
            return false;
        };
        self.bind_textured(ip, pipeline, &[&texture.set]);
        true
    }

    /// Glint overlay.
    pub(crate) fn bind_glint_pass(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        item: TextureId,
        glint: TextureId,
    ) -> bool {
        // Improved Transparency's stages draw no glint.
        if self.pack_drawing() || self.recording.oit.get() != crate::record::OitDraw::Off {
            return false;
        }
        let (Some(item), Some(glint)) = (
            self.memory.textures.list.get(item.0),
            self.memory.textures.list.get(glint.0),
        ) else {
            return false;
        };
        self.bind_textured(ip, self.pipes().glint, &[&item.set, &glint.set]);
        true
    }

    /// Binds `pipeline` with `sets` from set 0, this frame's globals (set 3)
    /// and the shared quad indices.
    fn bind_textured(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        pipeline: crate::PipeOf<P>,
        sets: &[&crate::SetOf<P>],
    ) {
        ip.bind_pipeline(pipeline);
        self.recording.forget_pushes();
        ip.bind_sets(0, sets);
        let globals = self.memory.globals.set(self.frames.current);
        ip.bind_set(3, &globals, &[]);
        // Vanilla's terrain: the frame's own targets it reads.
        if self.reads_inputs(pipeline)
            && let Some(inputs) = self.inputs.set()
        {
            ip.bind_set(5, inputs, &[]);
        }
        // Improved Transparency's stages after the bounds read its targets.
        if let crate::record::OitDraw::Stage(stage) = self.recording.oit.get()
            && stage != crate::pipeline::oit::OitStage::DepthBounds
            && let Some(oit) = self.oit.set()
        {
            ip.bind_set(6, oit, &[]);
        }
        // A pack's pipeline: its program's samplers and the pack's uniforms.
        if let Some([samplers, uniforms]) = self.pack.as_ref().and_then(|p| p.sets_for(pipeline)) {
            ip.bind_sets(5, &[samplers, uniforms]);
        }
        InPassOf::bind_index_buffer(ip, self.memory.meshes.index_buffer(), 0, IndexType::U16);
    }

    /// Binds the terrain quad pipeline for `mode` (solid, cutout or translucent).
    pub(crate) fn bind_terrain_pass(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        atlas: TextureId,
        mode: Mode,
    ) -> bool {
        let (Some(texture), Some(table)) = (
            self.memory.textures.list.get(atlas.0),
            self.memory.quad_table.set(),
        ) else {
            return false;
        };
        let Some(pass) = self.terrain_pipeline(mode) else {
            return false;
        };
        self.set_stage(mode);
        self.bind_textured(ip, pass, &[&texture.set, table]);
        self.recording.quads.set(None);
        true
    }

    /// The pipeline drawing terrain quads of category `mode`: where a
    /// shader pack's terrain programs take vanilla's place.
    fn terrain_pipeline(&self, mode: Mode) -> Option<crate::PipeOf<P>> {
        use crate::pack::prelude::DrawKind;
        // Built as multi-draws when the device has them, as vanilla's; the
        // shadow pass draws its own lists one by one.
        let kind = if self.cull.indirect.is_some() && !self.pack_shadow() {
            DrawKind::TerrainMulti
        } else {
            DrawKind::Terrain
        };
        self.pack_pipeline(mode, kind, self.vanilla_terrain_pipeline(mode))
    }

    /// Vanilla's pipeline drawing terrain quads of category `mode`.
    fn vanilla_terrain_pipeline(&self, mode: Mode) -> Option<crate::PipeOf<P>> {
        Some(match mode {
            Mode::Solid => self.pipes().terrain[0],
            Mode::Opaque => self.pipes().terrain[1],
            Mode::Translucent
            | Mode::Lightning
            | Mode::EnergySwirl
            | Mode::Scrolled
            | Mode::Text
            | Mode::EntityTranslucent
            | Mode::TranslucentTerrain
            | Mode::Clouds
            | Mode::Weather
            | Mode::Celestial
            | Mode::SkyDisc
            | Mode::SkyGlow
            | Mode::Crumbling
            | Mode::WaterMask
            | Mode::Outline
            | Mode::Glint
            | Mode::Lines
            | Mode::LinesDepthBias
            | Mode::LinesTranslucent
            | Mode::LinesNoDepthWrite
            | Mode::WorldBorder => return None,
        })
    }

    /// Binds the pipeline of a sky mesh of `kind` with `atlas` (a pack's
    /// while one draws).
    pub(crate) fn bind_sky_pass(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        atlas: TextureId,
        (kind, part): (SkyKind, crate::SkyPart),
    ) -> bool {
        let mode = match kind {
            SkyKind::Disc => Mode::SkyDisc,
            SkyKind::Glow => Mode::SkyGlow,
            SkyKind::Celestial => Mode::Celestial,
        };
        let bound = self.bind_world_pass(ip, atlas, mode);
        self.recording
            .stage
            .set(crate::pack::geometry::sky_stage(part));
        bound
    }

    /// Draws `vertices` of a mesh (all of it for `None`) with the bound
    /// pipeline, through its layout (a shader pack's while one draws).
    pub(crate) fn draw_world_mesh(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        mesh: MeshId,
        (mvp, offset): (Mat4, Vec3),
        light: &DrawLight,
        vertices: Option<&std::ops::Range<u32>>,
    ) {
        let Some(slot) = self.memory.meshes.slot(mesh.0) else {
            return;
        };
        let vertex_count = slot.count;
        let range = vertices.map_or(0..vertex_count, |r| r.start..r.end.min(vertex_count));
        if range.is_empty() {
            return;
        }
        let (buffer, base) = self.memory.meshes.location(slot);
        self.bind_vertices(ip, buffer);
        if self.pack_drawing() {
            // Models read their quads' corners (set 4) from the base.
            self.recording.base.set(base);
            self.bind_quads(ip, buffer);
        }
        self.push_world(ip, mvp, offset, light);
        let mut quad = range.start / 4;
        let end = range.end / 4;
        while quad < end {
            let n = (end - quad).min(mesh_arena::QUADS_PER_DRAW);
            ip.draw_indexed(n * 6, 1, 0, (base + quad * 4).wrapping_as::<i32>(), 0);
            quad += n;
        }
    }

    /// Rain or snow: the template's streaks once per piece, the pieces read
    /// per instance from binding 1 (see `weather.vert`).
    pub(crate) fn draw_weather(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        weather: &WeatherDraw,
        mvp: Mat4,
        light: &DrawLight,
    ) {
        let (Some(template), Some(pieces)) = (
            self.memory.meshes.slot(weather.template.0),
            self.memory.meshes.slot(weather.pieces.0),
        ) else {
            return;
        };
        let copies = if weather.wraps { 1 } else { 2 };
        let (quads, instances) = (template.count / 4 / copies, pieces.count / 2);
        if quads == 0 || instances == 0 {
            return;
        }
        let (buffer, base) = self.memory.meshes.location(template);
        let (piece_buffer, piece_base) = self.memory.meshes.location(pieces);
        self.bind_vertices(ip, buffer);
        let offset = u64::from(piece_base) * std::mem::size_of::<WorldVertex>() as u64;
        ip.bind_vertex_buffers(1, &[(piece_buffer, offset)]);
        self.push_world(ip, mvp, Vec3::ZERO, light);
        let quads = quads.min(mesh_arena::QUADS_PER_DRAW);
        ip.draw_indexed(quads * 6, instances, 0, base.wrapping_as::<i32>(), 0);
    }

    /// Binds `buffer` as the vertex buffer unless it already is.
    pub(crate) fn bind_vertices(&self, ip: &mut crate::PassOf<'_, '_, P>, buffer: crate::BufOf<P>) {
        if self.recording.vertex_buffer.replace(Some(buffer)) != Some(buffer) {
            ip.bind_vertex_buffers(0, &[(buffer, 0)]);
        }
    }

    /// Pushes what changed of a world draw's constants to the bound pipeline.
    fn push_world(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        mvp: Mat4,
        offset: Vec3,
        light: &DrawLight,
    ) {
        use pipeline::world::{OFFSET_AT, OFFSET_SIZE, VIEW_AT};
        let push = pipeline::world::PushBlock(pipeline::world::push_bytes(&mvp, light));
        if self.recording.push.get() != Some(push) {
            self.recording.push.set(Some(push));
            let bytes = pipeline::push_constant_bytes(&push.0, OFFSET_AT);
            ip.push_bytes(0, bytes);
        }
        let offset = offset.extend(light.overlay);
        if self.recording.offset.get() != Some(offset) {
            self.recording.offset.set(Some(offset));
            let offset = offset.to_array();
            let bytes = pipeline::push_constant_bytes(&offset, OFFSET_SIZE);
            ip.push_bytes(OFFSET_AT, bytes);
        }
        let mut view = light.fog.bytes();
        view[3] = light.glint_scale;
        if self.pack_drawing() {
            // A pack has its own fog and no glint: the fields carry the
            // mesh's base, the draw's ids and its `renderStage`.
            view[0] = self.recording.base.get().nearest_as::<f32>();
            view[1] = light.pack_ids[0];
            view[2] = light.pack_ids[1];
            let atlas = if light.from_atlas {
                pipeline::world::ATLAS_STAGE_FLAG
            } else {
                0
            };
            let item = light.pack_item << pipeline::world::ITEM_STAGE_SHIFT;
            view[3] = (self.recording.stage.get() + atlas + item).nearest_as::<f32>();
        }
        let view = pipeline::world::PushBlock(view);
        if self.recording.view.get() != Some(view) {
            self.recording.view.set(Some(view));
            let bytes = pipeline::push_constant_bytes(&view.0, OFFSET_SIZE);
            ip.push_bytes(VIEW_AT, bytes);
        }
    }
}

/// Whether a pack's shadow pass draws an entity draw known as `pack`, by
/// its switches, as Iris: block entities by `shadowBlockEntities`; the own
/// body by `shadowEntities` or `shadowPlayer`; every other entity, other
/// players among them, by `shadowEntities`.
fn casts_shadow(pack: crate::PackId, switches: melon_shaderpack::ir::Switches) -> bool {
    match pack {
        crate::PackId::BlockEntities | crate::PackId::Block { .. } => {
            switches.on(Switch::ShadowBlockEntities)
        }
        crate::PackId::Entity { own: true, .. } => {
            switches.on(Switch::ShadowEntities) || switches.on(Switch::ShadowPlayer)
        }
        _ => switches.on(Switch::ShadowEntities),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PackId;
    use melon_shaderpack::ir::Switches;

    fn switches(entries: &[(&str, &str)]) -> Switches {
        let entries: Vec<(String, String)> = entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Switches::of(&entries)
    }

    /// Only `shadowPlayer` on: the own body alone; other players, as all
    /// other entities, need `shadowEntities`.
    #[test]
    fn the_shadow_pass_draws_entities_by_the_packs_switches() {
        let player = |own| PackId::Entity {
            kind: "player",
            light: [0; 2],
            own,
        };
        let zombie = PackId::Entity {
            kind: "zombie",
            light: [0; 2],
            own: false,
        };
        let defaults = switches(&[]);
        let head = PackId::Block {
            state: 1,
            light: [0; 2],
        };
        for pack in [
            player(true),
            player(false),
            zombie,
            PackId::BlockEntities,
            head,
        ] {
            assert!(casts_shadow(pack, defaults), "{pack:?}");
        }
        let only_player = switches(&[("shadowEntities", "false"), ("shadowPlayer", "true")]);
        assert!(casts_shadow(player(true), only_player));
        assert!(!casts_shadow(player(false), only_player));
        assert!(!casts_shadow(zombie, only_player));
        let none = switches(&[
            ("shadowEntities", "false"),
            ("shadowBlockEntities", "false"),
        ]);
        assert!(!casts_shadow(player(true), none));
        assert!(!casts_shadow(PackId::BlockEntities, none));
        // A placed head is a block entity, as Iris draws skulls.
        let blocks_only = switches(&[("shadowEntities", "false")]);
        assert!(casts_shadow(head, blocks_only));
        assert!(!casts_shadow(zombie, blocks_only));
    }
}
