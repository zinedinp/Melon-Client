//! The scene's passes over a frame's image, begun, ended and begun again
//! as the post chains, the occlusion culling and the menu blur need, with
//! the layout moves majestix-vk's passes leave to the host
//! ([`melon_base::gfx::vulkan::pass`]).

use ash::vk;
use majestix_core::backend::Device as _;
use majestix_core::desc::{Load, PassDesc, Store};
use majestix_vk::{Barriers, Image, ImageBarrier, InPass, Recording, RenderTarget, Target};
use melon_base::gfx::vulkan::pass;
use melon_base::gfx::vulkan::vk_util::PassStart;

/// Where a scene pass is: between passes, with the recording, or in one.
enum State<'r, 'a> {
    Out(&'r mut Recording<'a>),
    In(InPass<'r, 'a>),
    /// Only while moving from one to the other.
    Moving,
}

/// A frame's recording while the scene's passes come and go.
pub(crate) struct ScenePass<'r, 'a> {
    state: State<'r, 'a>,
    /// The open pass's start, for the layouts it leaves.
    open: Option<PassStart>,
    /// The images the pass draws into (the frame's, or a pack's
    /// buffers) and its depth buffer.
    colors: Vec<Image>,
    depth: Option<Image>,
    /// Where `color` rests between passes.
    rest: vk::ImageLayout,
    /// The swapchain image's index, for the targets.
    pub image_index: usize,
}

/// Where the depth rests after a pass that keeps it, for what samples it.
const DEPTH_KEPT: vk::ImageLayout = vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL;

fn loads(start: PassStart) -> bool {
    matches!(start, PassStart::Resume | PassStart::ResumeKeep)
}

fn keeps(start: PassStart) -> bool {
    matches!(start, PassStart::SceneSplit | PassStart::ResumeKeep)
}

/// What a pass starting as `start` does with its colour and depth: colour
/// kept, depth only where something reads it after (a post chain, the
/// culling); `clear` is the colour it clears to, if it does.
pub(crate) fn ops(start: PassStart, clear: [f32; 4]) -> ((Load, Store), (Load, Store)) {
    let (color, depth) = match start {
        PassStart::Clear | PassStart::SceneSplit | PassStart::Picture => (
            Load::ClearColor(clear),
            Load::ClearDepth(crate::frame::DEPTH_CLEAR),
        ),
        PassStart::Overwrite => (Load::DontCare, Load::DontCare),
        PassStart::Resume | PassStart::ResumeKeep => (Load::Keep, Load::Keep),
    };
    let kept = if keeps(start) {
        Store::Keep
    } else {
        Store::DontCare
    };
    ((color, Store::Keep), (depth, kept))
}

/// Begins `start`'s pass on `target`, one colour and depth.
pub(crate) fn begin<'r, 'a>(
    rec: &'r mut Recording<'a>,
    target: &RenderTarget,
    start: PassStart,
    clear: [f32; 4],
) -> InPass<'r, 'a> {
    let (color, depth) = ops(start, clear);
    let desc = PassDesc {
        colors: &[color],
        depth: Some(depth),
    };
    majestix_core::backend::Recording::begin_pass(rec, target, &desc)
}

/// Makes what passes of `starts` on `target` need, so that beginning one
/// allocates nothing.
///
/// # Errors
///
/// Out of memory.
pub(crate) fn prepare(
    device: &majestix_vk::Device,
    target: &RenderTarget,
    starts: &[PassStart],
) -> anyhow::Result<()> {
    for &start in starts {
        let (color, depth) = ops(start, [0.0; 4]);
        device.prepare_pass(
            target,
            &PassDesc {
                colors: &[color],
                depth: Some(depth),
            },
        )?;
    }
    Ok(())
}

/// What a scene pass begins on.
#[derive(Clone, Copy)]
pub(crate) enum Into<'t> {
    /// The scene's target, with the colour a clearing start clears to.
    Scene(&'t RenderTarget, [f32; 4]),
    /// A shader pack's buffers, in its own pass, which loads them.
    Pack(&'t Target),
}

impl<'r, 'a> ScenePass<'r, 'a> {
    pub(crate) fn new(
        rec: &'r mut Recording<'a>,
        (color, rest): (Image, vk::ImageLayout),
        depth: Option<Image>,
        image_index: usize,
    ) -> Self {
        Self::with_colors(rec, (vec![color], rest), depth, image_index)
    }

    /// A pass over several colour images resting in `rest`.
    pub(crate) fn with_colors(
        rec: &'r mut Recording<'a>,
        (colors, rest): (Vec<Image>, vk::ImageLayout),
        depth: Option<Image>,
        image_index: usize,
    ) -> Self {
        Self {
            state: State::Out(rec),
            open: None,
            colors,
            depth,
            rest,
            image_index,
        }
    }

    /// The recording between passes.
    ///
    /// # Panics
    ///
    /// While a pass is open.
    pub(crate) fn recording(&mut self) -> &mut Recording<'a> {
        match &mut self.state {
            State::Out(rec) => rec,
            State::In(_) | State::Moving => panic!("the recording asked for inside a pass"),
        }
    }

    /// The open pass.
    ///
    /// # Panics
    ///
    /// Between passes.
    pub(crate) fn in_pass(&mut self) -> &mut InPass<'r, 'a> {
        match &mut self.state {
            State::In(in_pass) => in_pass,
            State::Out(_) | State::Moving => panic!("a draw recorded between passes"),
        }
    }

    /// Begins `start`'s pass into `target`, bringing the image and depth in from where they rest.
    ///
    /// # Panics
    ///
    /// While a pass is open.
    pub(crate) fn begin(&mut self, start: PassStart, target: Into<'_>) {
        let State::Out(rec) = std::mem::replace(&mut self.state, State::Moving) else {
            panic!("a pass begun inside a pass");
        };
        let undefined = vk::ImageLayout::UNDEFINED;
        let (color_rest, depth_rest) = if loads(start) {
            (self.rest, DEPTH_KEPT)
        } else {
            (undefined, undefined)
        };
        let barriers: Vec<ImageBarrier> = self
            .colors
            .iter()
            .map(|&c| pass::color_in(c, color_rest))
            .chain(self.depth.map(|d| pass::depth_in(d, depth_rest)))
            .collect();
        rec.barrier(&Barriers {
            images: &barriers,
            ..Barriers::default()
        });
        self.state = State::In(match target {
            Into::Scene(target, clear) => begin(rec, target, start, clear),
            Into::Pack(target) => Recording::begin_pass(rec, target, &[]),
        });
        self.open = Some(start);
    }

    /// Ends the open pass, leaving the image where it rests and the depth,
    /// when the pass keeps it, readable; nothing without one.
    pub(crate) fn end(&mut self) {
        let Some(start) = self.open.take() else {
            return;
        };
        let State::In(in_pass) = std::mem::replace(&mut self.state, State::Moving) else {
            unreachable!("a pass is open");
        };
        let rec = in_pass.end();
        let barriers: Vec<ImageBarrier> = self
            .colors
            .iter()
            .map(|&c| pass::color_out(c, self.rest, pass::AFTER))
            .chain(
                self.depth
                    .filter(|_| keeps(start))
                    .map(|d| pass::depth_out(d, DEPTH_KEPT, pass::AFTER)),
            )
            .collect();
        rec.barrier(&Barriers {
            images: &barriers,
            ..Barriers::default()
        });
        self.state = State::Out(rec);
    }

    /// Ends the open pass, if any, and gives the recording back.
    pub(crate) fn finish(mut self) -> &'r mut Recording<'a> {
        self.end();
        match std::mem::replace(&mut self.state, State::Moving) {
            State::Out(rec) => rec,
            State::In(_) | State::Moving => unreachable!("ended just above"),
        }
    }
}
