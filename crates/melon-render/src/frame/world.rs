//! A frame's world stage: the level drawn into the main image, vanilla's
//! post chains between its parts (the outline's before the hand, the
//! requested ones after it). The pass is left open for the UI.
//!
//! This is the stage a shader pack replaces: its own targets and passes,
//! then one compose into the main image. The stages around it run the
//! same for both: before it `submit`'s uploads, the terrain's expansion
//! and culling; after it the UI, the menu blur, the HDR output and the
//! captures. What of vanilla's world a frame keeps is [`WorldFeatures`],
//! decided once in [`Renderer::world_features`]. While a pack loads, the
//! frame kept before it (`freeze.rs`) stands in for the world.

use majestix_core::backend::Backend;
use std::time::{Duration, Instant};

use crate::pass::PassStart;
use melon_core::bits::{Bit, Bits};

use crate::SwapchainFlag;
use crate::pass::scene::{Into, ScenePass};
use crate::post::record::OUTLINE_CHAIN;
use crate::query::Timer as _;
use crate::record::scene::ScenePart;
use crate::{Frame, Renderer};

melon_core::bits! {
    /// A part of vanilla's world drawing a frame may run; a shader pack does
    /// the others itself, or goes without.
    pub(crate) enum WorldFeature {
        /// The glowing entities' outline chain (`entity_outline.json`).
        OutlineChain,
        /// The chains the server or the spectated entity ask for.
        EffectChains,
        /// The terrain's GPU occlusion culling (its depth pyramid reads Melon's
        /// reversed depth).
        Occlusion,
        /// Full HDR's light groups on the world's colours.
        LightGains,
        /// The round shadows under entities.
        BlobShadows,
    }
}

/// The parts of vanilla's world a frame runs.
pub(crate) type WorldFeatures = Bits<WorldFeature>;

/// Everything: no shader pack.
pub(crate) fn vanilla_features() -> WorldFeatures {
    Bits::of(WorldFeature::ALL)
}

/// The post chains a frame runs on the level, in order.
pub(crate) struct Chains {
    pub names: Vec<String>,
    /// The outline's chain is among them.
    pub outlined: bool,
    /// Others are.
    pub effects: bool,
}

/// What the world stage draws into.
#[derive(Clone, Copy)]
pub(crate) struct WorldTarget<B: Backend> {
    /// The frame's main image (the swapchain's, or the HDR scene image).
    pub main: B::Texture,
    /// The swapchain image's index, for the targets made per image.
    pub index: usize,
    pub depth: Option<B::Texture>,
}

impl<P: crate::Platform> Renderer<P> {
    /// What of vanilla's world this frame draws. A shader pack's world has
    /// none: its own light and shadows, no vanilla chains (the glow outline
    /// comes with the entities' programs), and no occlusion yet (its pyramid
    /// reads reversed depth).
    pub(crate) fn world_features(&self) -> WorldFeatures {
        if self.pack_world().is_some() {
            Bits::NONE
        } else {
            vanilla_features()
        }
    }

    /// The shader pack drawing the world, if one does.
    pub(crate) fn pack_world(&self) -> Option<&crate::pack::PackGpu<P::B>> {
        self.pack.as_ref().filter(|p| p.draws_world())
    }

    /// The chains `frame` runs under `features`, noted as running (and as
    /// applied, for the debug screen).
    pub(crate) fn world_chains(&mut self, frame: &Frame<'_>, features: WorldFeatures) -> Chains {
        let names: Vec<String> = frame
            .scene
            .map_or_default(|scene| self.post_chains(scene))
            .into_iter()
            .filter(|c| {
                if c == OUTLINE_CHAIN {
                    features.on(WorldFeature::OutlineChain)
                } else {
                    features.on(WorldFeature::EffectChains)
                }
            })
            .collect();
        self.post.running(&names);
        if frame.scene.is_some_and(|scene| scene.world.is_some()) {
            self.frames.applied_post_effects.clear();
            self.frames
                .applied_post_effects
                .extend(names.iter().filter(|c| *c != OUTLINE_CHAIN).cloned());
        }
        Chains {
            outlined: names.iter().any(|c| c == OUTLINE_CHAIN),
            effects: names.iter().any(|c| c != OUTLINE_CHAIN),
            names,
        }
    }

    /// A shader pack's world: its passes before the gbuffers, the gbuffers
    /// drawn before the deferred passes (the hand after `depthtex2` is
    /// copied), `depthtex1`, the deferred passes, the gbuffers after
    /// them, composite and final. The compose's set for its last image.
    fn record_pack_world(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        scene: &crate::SceneFrame,
        fog: [f32; 4],
    ) -> Option<crate::SetOf<P>> {
        use crate::pack::gbuffers::{OPAQUE, TRANSLUCENT};
        let pack = self.pack.as_ref()?;
        let frame = pack.begin_frame(rec, self.frames.current, fog)?;
        self.record_pack_shadow(rec, pack, &frame, scene);
        pack.after_shadow(rec, &frame);
        for (phase, parts) in [
            (OPAQUE, &[ScenePart::PackOpaque, ScenePart::Hand][..]),
            (TRANSLUCENT, &[ScenePart::PackTranslucent][..]),
        ] {
            let Some((target, colors, depth)) = pack.gbuffers_target(&frame, phase) else {
                if phase == OPAQUE {
                    pack.copy_depth(rec, 0, 2);
                    pack.after_opaque(rec, &frame);
                }
                continue;
            };
            pack.snapshot(rec, &frame, phase);
            pack.set_drawing(Some((&frame, phase)));
            {
                let mut pass = ScenePass::<P::B>::pack(rec, colors.to_vec(), Some(depth));
                for &part in parts {
                    if part == ScenePart::Hand {
                        // `depthtex2`: the depth without the hand.
                        pack.copy_depth(pass.recording(), 0, 2);
                    }
                    pass.begin(PassStart::ResumeKeep, &Into::Pack(target));
                    self.set_full_view(pass.in_pass());
                    self.record_scene(scene, part, &mut pass);
                    pass.end();
                }
                pass.finish();
            }
            pack.set_drawing(None);
            if phase == OPAQUE {
                pack.after_opaque(rec, &frame);
            }
        }
        pack.end_frame(rec, &frame)
    }

    /// A pack's shadow pass: the shadow maps cleared, the terrain's solid
    /// and cutout runs and the opaque entities, `shadowtex1` copied, then
    /// the translucent terrain and entities; through the shadow programs
    /// from the shadow camera. Nothing without shadow programs.
    fn record_pack_shadow(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        pack: &crate::pack::PackGpu<P::B>,
        frame: &crate::pack::PackFrame,
        scene: &crate::SceneFrame,
    ) {
        let (Some(shadow), Some(world)) = (&scene.shadow, &scene.world) else {
            return;
        };
        let (Some(((target, colors, depth), extent)), Some(view)) = (
            pack.shadow_target(frame),
            pack.shadow_view(world.eye_fraction()),
        ) else {
            return;
        };
        self.gpu_timer.pass(rec, "shadow");
        pack.clear_shadow(rec);
        pack.set_drawing(Some((frame, crate::pack::gbuffers::SHADOW)));
        {
            let mut pass = ScenePass::<P::B>::pack(rec, colors.to_vec(), Some(depth));
            for translucent in [false, true] {
                if translucent {
                    pack.copy_shadow_depth(pass.recording());
                }
                pass.begin(PassStart::ResumeKeep, &Into::Pack(target));
                Self::set_view(pass.in_pass(), extent);
                self.record_shadow(pass.in_pass(), scene, (world, shadow), (view, translucent));
                pass.end();
            }
            pass.finish();
        }
        pack.set_drawing(None);
        self.gpu_timer.mark(rec, "shadow");
    }

    /// Begins the scene pass over `target` and draws the world into it with
    /// `chains`; `occluding` is whether culling reads the depth phase 1
    /// leaves. `recorded` gets the time the level's draws took.
    pub(crate) fn record_world<'r, 'a>(
        &self,
        rec: &'r mut crate::RecOf<'a, P>,
        frame: &Frame<'_>,
        target: &WorldTarget<P::B>,
        (chains, occluding): (&Chains, bool),
        recorded: &mut Duration,
    ) -> ScenePass<'r, 'a, P::B> {
        let index = target.index;
        let world = frame.scene.is_some_and(|scene| scene.world.is_some());
        // The kept frame, or the pack's last image, laid over a cleared pass.
        let over = match (self.frozen(), self.pack_world(), frame.scene) {
            (Some(set), _, _) => Some((set, false)),
            (None, Some(_), Some(scene)) if world => {
                let started = Instant::now();
                let set = self.record_pack_world(rec, scene, frame.clear_color);
                *recorded = started.elapsed();
                set.map(|set| (set, true))
            }
            _ => None,
        };
        // The water mask, Improved Fog's sky and the clouds, each in a pass
        // of its own, before the scene's (none while a pack or a kept
        // frame shows).
        if over.is_none()
            && let Some(scene) = frame.scene
        {
            self.record_inputs(rec, scene);
        }
        let mut scene_pass = ScenePass::new(rec, target.main, target.depth, index);
        if self.recording.aa.get() && self.aa.multisampled() {
            scene_pass = scene_pass.multisampled(self.recording.multisampled.clone());
        }
        let into = Into::Scene(self.scene_target(index), frame.clear_color);
        if let Some((set, flip)) = over {
            scene_pass.begin(PassStart::Clear, &into);
            self.set_full_view(scene_pass.in_pass());
            self.draw_image(scene_pass.in_pass(), &set, flip);
            // The pack's image: the lines it can't draw on top.
            if flip && let Some(scene) = frame.scene {
                self.record_hud_lines(scene_pass.in_pass(), scene);
            }
            return scene_pass;
        }
        let split =
            !chains.names.is_empty() && self.swapchain.flags.on(SwapchainFlag::DepthSampled);
        // Culling reads the depth phase 1 leaves, as a post chain does;
        // Improved Transparency's stages test it in passes of their own.
        // Temporal anti-aliasing reads the depth the world leaves, and
        // draws the hand itself.
        let hand_after = self.hand_after_aa();
        let again = if hand_after {
            PassStart::ResumeKeep
        } else {
            PassStart::Resume
        };
        let start = if split || occluding || self.oit.active || hand_after {
            PassStart::SceneSplit
        } else {
            PassStart::Clear
        };
        scene_pass.begin(start, &into);
        self.set_full_view(scene_pass.in_pass());

        // `GameRenderer.render`: the level (the outline's chain in it), the hand, the outline's
        // blit, then the requested chains. The hand clears the depth those chains read.
        // TODO(parity): vanilla draws the hand into a depth of its own when chains follow and
        // merges it in (`integrate3DHudDepth`), so they see the level's depth too.
        let resume = |scene_pass: &mut ScenePass<'_, '_, P::B>, start| {
            scene_pass.begin(start, &Into::Scene(self.scene_target(index), [0.0; 4]));
            self.set_full_view(scene_pass.in_pass());
        };
        let Some(scene) = frame.scene else {
            return scene_pass;
        };
        let main = (target.main, index);
        let part = if (split && chains.outlined) || hand_after {
            ScenePart::World
        } else {
            ScenePart::All
        };
        let started = Instant::now();
        self.record_scene(scene, part, &mut scene_pass);
        *recorded = started.elapsed();
        if split && chains.outlined {
            scene_pass.end();
            self.record_outline_post(scene_pass.recording(), main, scene);
            // Keeps the depth for the chains that follow.
            resume(
                &mut scene_pass,
                if chains.effects {
                    PassStart::ResumeKeep
                } else {
                    again
                },
            );
            if !hand_after {
                self.record_scene(scene, ScenePart::Hand, &mut scene_pass);
            }
            self.record_outline_blit(scene_pass.in_pass(), &chains.names);
        }
        if split && chains.effects {
            scene_pass.end();
            self.record_effect_chains(scene_pass.recording(), main, &chains.names);
            resume(&mut scene_pass, again);
        }
        if world && self.freezing() {
            scene_pass.end();
            self.record_freeze(scene_pass.recording(), target.main);
            resume(&mut scene_pass, again);
        }
        scene_pass
    }
}
