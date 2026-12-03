//! The scene's passes over a frame's image, begun, ended and begun again
//! as the post chains, the occlusion culling and the menu blur need, with
//! the layout moves majestix-vk's passes leave to the host
//! ([`melon_base::gfx::vulkan::pass`]).

use ash::vk;
use majestix_core::Small;
use majestix_core::backend::{Barrier, Device as _, Recording as RecordingOf};
use majestix_core::desc::{Access, Load, PassDesc, Store};
use majestix_vk::{
    Barriers, Image, ImageBarrier, InPass, Recording, RenderTarget, Target, Texture, Vulkan,
};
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
    drawn: Drawn,
    /// The swapchain image's index, for the targets.
    pub image_index: usize,
}

/// The frame's image, a colour target between passes too, and its depth
/// buffer; `kept` once a pass left that sampled.
struct Images {
    color: Texture,
    depth: Option<Texture>,
    kept: bool,
}

/// What a pass draws into.
enum Drawn {
    Scene(Box<Images>),
    /// A shader pack's buffers and where they rest between passes.
    Pack {
        colors: Vec<Image>,
        rest: vk::ImageLayout,
        depth: Option<Image>,
    },
}

/// Where a pack's depth rests after a pass that keeps it, for what samples it.
const DEPTH_KEPT: vk::ImageLayout = vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL;

/// What may have touched the frame's image, this frame or the last.
const COLOR_USES: Access = Access::COLOR_WRITE
    .with(Access::COPY_READ)
    .with(Access::COPY_WRITE)
    .with(Access::SAMPLED_READ);
/// The same of its depth buffer.
const DEPTH_USES: Access = Access::DEPTH_WRITE.with(Access::SAMPLED_READ);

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
    RecordingOf::begin_pass(rec, target, &desc)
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

impl Drawn {
    /// Into a pass, which `loads` what they hold or not.
    fn bring_in(&self, rec: &mut Recording<'_>, loads: bool) {
        match self {
            Self::Scene(images) => {
                let &Images { color, depth, kept } = &**images;
                let color = if loads {
                    Barrier::texture(color, Access::COLOR_WRITE, Access::COLOR_WRITE)
                } else {
                    Barrier::discard(color, COLOR_USES, Access::COLOR_WRITE)
                };
                let depth = depth.map(|d| {
                    if loads && kept {
                        Barrier::texture(d, Access::SAMPLED_READ, Access::DEPTH_WRITE)
                    } else {
                        Barrier::discard(d, DEPTH_USES, Access::DEPTH_WRITE)
                    }
                });
                let barriers: Small<Barrier<Vulkan>, 2> =
                    Small::collect(std::iter::once(color).chain(depth));
                RecordingOf::barrier(rec, &barriers);
            }
            Self::Pack {
                colors,
                rest,
                depth,
            } => {
                let undefined = vk::ImageLayout::UNDEFINED;
                let (color_rest, depth_rest) = if loads {
                    (*rest, DEPTH_KEPT)
                } else {
                    (undefined, undefined)
                };
                let barriers: Vec<ImageBarrier> = colors
                    .iter()
                    .map(|&c| pass::color_in(c, color_rest))
                    .chain(depth.map(|d| pass::depth_in(d, depth_rest)))
                    .collect();
                rec.barrier(&Barriers {
                    images: &barriers,
                    ..Barriers::default()
                });
            }
        }
    }

    /// Out of a pass, which `keeps` the depth for what samples it or not.
    fn hand_back(&mut self, rec: &mut Recording<'_>, keeps: bool) {
        match self {
            Self::Scene(images) => {
                images.kept = keeps;
                if let Some(depth) = images.depth.filter(|_| keeps) {
                    let read = Barrier::texture(depth, Access::DEPTH_WRITE, Access::SAMPLED_READ);
                    RecordingOf::barrier(rec, &[read]);
                }
            }
            Self::Pack {
                colors,
                rest,
                depth,
            } => {
                let barriers: Vec<ImageBarrier> = colors
                    .iter()
                    .map(|&c| pass::color_out(c, *rest, pass::AFTER))
                    .chain(
                        depth
                            .filter(|_| keeps)
                            .map(|d| pass::depth_out(d, DEPTH_KEPT, pass::AFTER)),
                    )
                    .collect();
                rec.barrier(&Barriers {
                    images: &barriers,
                    ..Barriers::default()
                });
            }
        }
    }
}

impl<'r, 'a> ScenePass<'r, 'a> {
    /// The frame's passes over `color` and `depth`.
    pub(crate) fn new(
        rec: &'r mut Recording<'a>,
        color: Texture,
        depth: Option<Texture>,
        image_index: usize,
    ) -> Self {
        let drawn = Drawn::Scene(Box::new(Images {
            color,
            depth,
            kept: false,
        }));
        Self::over(rec, drawn, image_index)
    }

    /// Passes over a shader pack's buffers, resting in `rest`.
    pub(crate) fn pack(
        rec: &'r mut Recording<'a>,
        (colors, rest): (Vec<Image>, vk::ImageLayout),
        depth: Option<Image>,
    ) -> Self {
        let drawn = Drawn::Pack {
            colors,
            rest,
            depth,
        };
        Self::over(rec, drawn, 0)
    }

    fn over(rec: &'r mut Recording<'a>, drawn: Drawn, image_index: usize) -> Self {
        Self {
            state: State::Out(rec),
            open: None,
            drawn,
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

    /// Begins `start`'s pass into `target`, bringing what it draws into in.
    ///
    /// # Panics
    ///
    /// While a pass is open.
    pub(crate) fn begin(&mut self, start: PassStart, target: Into<'_>) {
        let State::Out(rec) = std::mem::replace(&mut self.state, State::Moving) else {
            panic!("a pass begun inside a pass");
        };
        self.drawn.bring_in(rec, loads(start));
        self.state = State::In(match target {
            Into::Scene(target, clear) => begin(rec, target, start, clear),
            Into::Pack(target) => Recording::begin_pass(rec, target, &[]),
        });
        self.open = Some(start);
    }

    /// Ends the open pass, leaving the depth, when the pass keeps it,
    /// readable; nothing without one.
    pub(crate) fn end(&mut self) {
        let Some(start) = self.open.take() else {
            return;
        };
        let State::In(in_pass) = std::mem::replace(&mut self.state, State::Moving) else {
            unreachable!("a pass is open");
        };
        let rec = in_pass.end();
        self.drawn.hand_back(rec, keeps(start));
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
