//! The scene's passes over a frame's image, begun, ended and begun again
//! as the post chains, the occlusion culling and the menu blur need, with
//! the usage moves between them.

use super::PassStart;
use majestix_core::Small;
use majestix_core::backend::{
    Backend, Barrier, Device as _, InPass as _, Recording as RecordingOf,
};
use majestix_core::desc::{Access, Load, PassDesc, Store};
use std::cell::Cell;
use std::rc::Rc;

/// Where a scene pass is: between passes, with the recording, or in one.
enum State<'r, 'a: 'r, B: Backend> {
    Out(&'r mut B::Recording<'a>),
    In(B::InPass<'r, 'a>),
    /// Only while moving from one to the other.
    Moving,
}

/// A frame's recording while the scene's passes come and go.
pub(crate) struct ScenePass<'r, 'a: 'r, B: Backend> {
    state: State<'r, 'a, B>,
    /// The open pass's start, for the layouts it leaves.
    open: Option<PassStart>,
    drawn: Drawn<B>,
    /// Set while a pass over the scene is open: its target is multisampled,
    /// and draws take the pipelines made for it.
    multisampled: Option<Rc<Cell<bool>>>,
    /// The swapchain image's index, for the targets.
    pub image_index: usize,
}

/// The frame's image, a colour target between passes too, and its depth
/// buffer; `kept` once a pass left that sampled.
struct Images<B: Backend> {
    color: B::Texture,
    depth: Option<B::Texture>,
    kept: bool,
}

/// What a pass draws into.
enum Drawn<B: Backend> {
    Scene(Box<Images<B>>),
    /// A shader pack's buffers, sampled between passes.
    Pack {
        colors: Vec<B::Texture>,
        depth: Option<B::Texture>,
    },
}

/// What may have touched the frame's image, this frame or the last.
const COLOR_USES: Access = Access::COLOR_WRITE
    .with(Access::COPY_READ)
    .with(Access::COPY_WRITE)
    .with(Access::SAMPLED_READ);
/// The same of its depth buffer.
pub(crate) const DEPTH_USES: Access = Access::DEPTH_WRITE.with(Access::SAMPLED_READ);

fn loads(start: PassStart) -> bool {
    matches!(
        start,
        PassStart::Resume | PassStart::ResumeKeep | PassStart::Over
    )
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
        PassStart::Over => (Load::Keep, Load::DontCare),
    };
    let kept = if keeps(start) {
        Store::Keep
    } else {
        Store::DontCare
    };
    ((color, Store::Keep), (depth, kept))
}

/// Begins `start`'s pass on `target`, one colour and depth.
pub(crate) fn begin<'r, 'a: 'r, B: Backend>(
    rec: &'r mut B::Recording<'a>,
    target: &B::Target,
    start: PassStart,
    clear: [f32; 4],
) -> B::InPass<'r, 'a> {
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
pub(crate) fn prepare<B: Backend>(
    device: &B::Device,
    target: &B::Target,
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
pub(crate) enum Into<'t, B: Backend> {
    /// The scene's target, with the colour a clearing start clears to.
    Scene(&'t B::Target, [f32; 4]),
    /// A shader pack's buffers, in its own pass, which loads them.
    Pack(&'t B::Target),
}

impl<B: Backend> Drawn<B> {
    /// Into a pass, which `loads` what they hold or not.
    fn bring_in(&self, rec: &mut B::Recording<'_>, loads: bool) {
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
                let barriers: Small<Barrier<B>, 2> =
                    Small::collect(std::iter::once(color).chain(depth));
                RecordingOf::barrier(rec, &barriers);
            }
            Self::Pack { colors, depth } => {
                let barriers: Vec<Barrier<B>> = colors
                    .iter()
                    .map(|&c| (c, Access::COLOR_WRITE))
                    .chain(depth.map(|d| (d, Access::DEPTH_WRITE)))
                    .map(|(texture, to)| {
                        if loads {
                            Barrier::texture(texture, Access::SAMPLED_READ, to)
                        } else {
                            Barrier::discard(texture, Access::SAMPLED_READ, to)
                        }
                    })
                    .collect();
                RecordingOf::barrier(rec, &barriers);
            }
        }
    }

    /// Out of a pass, which `keeps` the depth for what samples it or not.
    fn hand_back(&mut self, rec: &mut B::Recording<'_>, keeps: bool) {
        match self {
            Self::Scene(images) => {
                images.kept = keeps;
                if let Some(depth) = images.depth.filter(|_| keeps) {
                    let read = Barrier::texture(depth, Access::DEPTH_WRITE, Access::SAMPLED_READ);
                    RecordingOf::barrier(rec, &[read]);
                }
            }
            Self::Pack { colors, depth } => {
                let barriers: Vec<Barrier<B>> =
                    colors
                        .iter()
                        .map(|&c| Barrier::texture(c, Access::COLOR_WRITE, Access::SAMPLED_READ))
                        .chain(depth.filter(|_| keeps).map(|d| {
                            Barrier::texture(d, Access::DEPTH_WRITE, Access::SAMPLED_READ)
                        }))
                        .collect();
                RecordingOf::barrier(rec, &barriers);
            }
        }
    }
}

impl<'r, 'a: 'r, B: Backend> ScenePass<'r, 'a, B> {
    /// The frame's passes over `color` and `depth`.
    pub(crate) fn new(
        rec: &'r mut B::Recording<'a>,
        color: B::Texture,
        depth: Option<B::Texture>,
        image_index: usize,
    ) -> Self {
        let drawn = Drawn::Scene(Box::new(Images {
            color,
            depth,
            kept: false,
        }));
        Self::over(rec, drawn, image_index)
    }

    /// Passes over a shader pack's buffers, sampled between passes.
    pub(crate) fn pack(
        rec: &'r mut B::Recording<'a>,
        colors: Vec<B::Texture>,
        depth: Option<B::Texture>,
    ) -> Self {
        Self::over(rec, Drawn::Pack { colors, depth }, 0)
    }

    fn over(rec: &'r mut B::Recording<'a>, drawn: Drawn<B>, image_index: usize) -> Self {
        Self {
            state: State::Out(rec),
            open: None,
            drawn,
            multisampled: None,
            image_index,
        }
    }

    /// The same passes over a multisampled scene: `open` is set while one
    /// of them is.
    pub(crate) fn multisampled(mut self, open: Rc<Cell<bool>>) -> Self {
        self.multisampled = Some(open);
        self
    }

    /// Whether the pass that ended last left the scene's depth to be
    /// sampled.
    pub(crate) fn kept(&self) -> bool {
        match &self.drawn {
            Drawn::Scene(images) => self.open.is_none() && images.kept,
            Drawn::Pack { .. } => false,
        }
    }

    /// The recording between passes.
    ///
    /// # Panics
    ///
    /// While a pass is open.
    pub(crate) fn recording(&mut self) -> &mut B::Recording<'a> {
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
    pub(crate) fn in_pass(&mut self) -> &mut B::InPass<'r, 'a> {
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
    pub(crate) fn begin(&mut self, start: PassStart, target: &Into<'_, B>) {
        let State::Out(rec) = std::mem::replace(&mut self.state, State::Moving) else {
            panic!("a pass begun inside a pass");
        };
        self.drawn.bring_in(rec, loads(start));
        self.state = State::In(match target {
            Into::Scene(target, clear) => {
                if let Some(open) = &self.multisampled {
                    open.set(true);
                }
                begin::<B>(rec, target, start, *clear)
            }
            Into::Pack(target) => {
                let (colors, depth) = match &self.drawn {
                    Drawn::Pack { colors, depth } => (colors.len(), depth.is_some()),
                    Drawn::Scene(_) => panic!("a pack's pass over the scene's images"),
                };
                RecordingOf::begin_pass(rec, target, &crate::pack::gbuffers::kept(colors, depth))
            }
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
        if let Some(open) = &self.multisampled {
            open.set(false);
        }
        self.drawn.hand_back(rec, keeps(start));
        self.state = State::Out(rec);
    }

    /// Ends the open pass, if any, and gives the recording back.
    pub(crate) fn finish(mut self) -> &'r mut B::Recording<'a> {
        self.end();
        match std::mem::replace(&mut self.state, State::Moving) {
            State::Out(rec) => rec,
            State::In(_) | State::Moving => unreachable!("ended just above"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_over_the_image_keeps_its_colour_and_wants_no_depth() {
        let (color, depth) = ops(PassStart::Over, [0.0; 4]);
        assert!(matches!(color, (Load::Keep, Store::Keep)));
        assert!(matches!(depth, (Load::DontCare, Store::DontCare)));
        assert!(loads(PassStart::Over) && !keeps(PassStart::Over));
    }
}
