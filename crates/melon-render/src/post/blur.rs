//! The menu background blur (`Screen.extractBlurredBackground`), as
//! vanilla's `post_effect/blur.json` does it: a box blur along x and then
//! along y, three times over, which comes out close to a Gaussian. The
//! frame is copied (or shrunk) into a texture of its own and blurred back
//! and forth between that and a second; the last y axis is drawn into the
//! frame's image in its own pass.

use majestix_core::backend::{
    Backend, Barrier, Commands, Device as _, InPass as _, Recording as _, Resource, View,
};
use majestix_core::desc::{
    Access, Extent, Filter, Format, Load, PassDesc, Region, SamplerDesc, Store, TextureDesc,
    TextureUsage,
};

use crate::SwapchainFlag;
use crate::pipeline::Formats;
use crate::query::Timer as _;
use crate::{Frame, Renderer, pipeline};
use melon_base::gfx::quad::DrawCall;
use miraculix::cast::Cast;

/// What blurring needs besides the frame's image.
pub(crate) struct Blur<B: Backend> {
    /// Given up in [`Self::destroy`], before the device goes.
    own: Option<Own<B>>,
    /// Built for the frame's own pass, which draws the y axis.
    vertical: B::Pipeline,
    /// The renderer's sampler [`Targets::vertical_set`] names.
    vertical_sampler: B::Sampler,
    /// Whether the frame is blurred at half size.
    halve: bool,
    targets: Option<Targets<B>>,
}

/// The pipeline that blurs one texture into the other, along either axis,
/// and what it draws with.
struct Own<B: Backend> {
    device: B::Device,
    between: B::Pipeline,
    sampler: B::Sampler,
}

struct Targets<B: Backend> {
    /// The frame's size they were made for.
    extent: Extent,
    /// Their own: half of it, or all of it without [`Blur::halve`].
    size: Extent,
    /// The frame, shrunk or copied out of its image; each round but the
    /// last blurs it along y back into here.
    copy: B::Texture,
    /// `copy` blurred along x.
    scratch: B::Texture,
    /// Draws into `scratch`.
    target: B::Target,
    /// Draws into `copy`.
    copy_target: B::Target,
    /// Samples `copy` for [`Own::between`].
    copy_set: B::BindSet,
    /// Samples `scratch` for [`Own::between`].
    scratch_set: B::BindSet,
    /// Samples `scratch` for [`Blur::vertical`].
    vertical_set: B::BindSet,
}

impl<B: Backend> Targets<B> {
    /// The frames in flight that sample them keep them until they are done.
    fn retire(self, device: &B::Device) {
        device.retire_target(self.target);
        device.retire_target(self.copy_target);
        device.retire_bind_set(self.copy_set);
        device.retire_bind_set(self.scratch_set);
        device.retire_bind_set(self.vertical_set);
        device.retire_texture(self.copy);
        device.retire_texture(self.scratch);
    }
}

/// What an axis does with the texture it blurs into, all of which it draws.
const AXIS: (Load, Store) = (Load::DontCare, Store::Keep);

/// How often `blur.json` runs the box blur along both axes.
const ROUNDS: usize = 3;

/// The box radius of each round in the targets' texels, widest first, for
/// a blur of `radius` frame pixels (`box_blur.fsh` rounds it). At full
/// size every round has it, as in vanilla. At half size a texel is two
/// pixels wide and half the radius is no whole number, so the rounds get
/// whole radii whose boxes together spread as far as vanilla's three:
/// a box of radius `h` has the variance `h (h + 1) / 3`. A round of
/// radius 0 changes nothing; the first is never one.
fn round_radii(radius: f32, halved: bool) -> [f32; ROUNDS] {
    let radius = radius.round().max(1.0);
    if !halved {
        return [radius; ROUNDS];
    }
    // The sum of `h (h + 1)` the rounds should come to, in half-size texels.
    let wanted = 0.75 * radius * (radius + 1.0);
    let spread = |h: f32| h * (h + 1.0);
    let mut base = 0.0;
    while spread(base + 1.0) * 3.0 <= wanted {
        base += 1.0;
    }
    let mut radii = [base; ROUNDS];
    let mut sum = spread(base) * 3.0;
    for round in &mut radii {
        let widened = sum - spread(base) + spread(base + 1.0);
        if (widened - wanted).abs() >= (sum - wanted).abs() {
            break;
        }
        *round = base + 1.0;
        sum = widened;
    }
    radii[0] = radii[0].max(1.0);
    radii
}

impl<B: Backend> Blur<B> {
    /// The pipelines from `shaders` (`blur.vert`, `blur.frag`): one for
    /// textures of `format`, the last y axis's for the frame's `frame`;
    /// halved where `format` blits linearly.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses.
    pub(crate) fn new(
        device: &B::Device,
        format: Format,
        frame: Formats,
        sampler: B::Sampler,
        shaders: (&B::ShaderCode, &B::ShaderCode),
    ) -> anyhow::Result<Self> {
        let color = Formats {
            color: format,
            depth: None,
            samples: 1,
        };
        let between = pipeline::blur::create::<B>(device, color, shaders)?;
        let vertical = pipeline::blur::create::<B>(device, frame, shaders)?;
        let linear = SamplerDesc {
            mag: Filter::Linear,
            min: Filter::Linear,
            ..SamplerDesc::default()
        };
        Ok(Self {
            own: Some(Own {
                device: device.clone(),
                between,
                sampler: device.create_sampler(&linear)?,
            }),
            vertical,
            vertical_sampler: sampler,
            halve: device.can_blit(format, Filter::Linear),
            targets: None,
        })
    }

    pub(crate) fn destroy(&mut self) {
        self.destroy_targets();
        if let Some(own) = self.own.take() {
            own.device.retire_pipeline(self.vertical);
            own.device.retire_pipeline(own.between);
            own.device.retire_sampler(own.sampler);
        }
    }

    /// Retires the textures and what names them: the frames in flight that
    /// sample them keep them until they are done.
    pub(crate) fn destroy_targets(&mut self) {
        if let (Some(targets), Some(own)) = (self.targets.take(), &self.own) {
            targets.retire(&own.device);
        }
    }

    /// The textures for `extent`, made if the last frame had none or
    /// another size.
    fn ensure_targets(&mut self, format: Format, extent: Extent) -> anyhow::Result<()> {
        if self.targets.as_ref().is_some_and(|t| t.extent == extent) {
            return Ok(());
        }
        self.destroy_targets();
        let own = self
            .own
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the blur was destroyed"))?;
        let device = &own.device;
        let size = if self.halve {
            Extent::new(extent.width.div_ceil(2), extent.height.div_ceil(2))
        } else {
            extent
        };
        let image = |usage| {
            device.create_texture(&TextureDesc::d2(
                format,
                size.width,
                size.height,
                usage | TextureUsage::SAMPLED,
            ))
        };
        let copy = image(TextureUsage::COPY_DST | TextureUsage::COLOR_TARGET)?;
        // The headless check reads the rounds' result back.
        let scratch = image(if cfg!(test) {
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC
        } else {
            TextureUsage::COLOR_TARGET
        })?;
        let target = device.create_target(&[View::whole(scratch)], None)?;
        let copy_target = device.create_target(&[View::whole(copy)], None)?;
        let desc = PassDesc {
            colors: &[AXIS],
            depth: None,
        };
        device.prepare_pass(&target, &desc)?;
        device.prepare_pass(&copy_target, &desc)?;
        let set = |texture, sampler| {
            device.create_bind_set(
                &melon_base::gfx::texture::LAYOUT,
                &[(0, Resource::Sampled { texture, sampler })],
            )
        };
        let copy_set = set(copy, own.sampler)?;
        let scratch_set = set(scratch, own.sampler)?;
        let vertical_set = set(scratch, self.vertical_sampler)?;
        self.targets = Some(Targets {
            extent,
            size,
            copy,
            scratch,
            target,
            copy_target,
            copy_set,
            scratch_set,
            vertical_set,
        });
        Ok(())
    }

    /// The rounds alone, for the headless check: `image` of `format` and
    /// `extent`, last drawn into, blurred by `radius` at half size
    /// (`halve`) or whole, up to the last x axis. The texture that holds
    /// the result, left sampled.
    #[cfg(test)]
    pub(crate) fn record_rounds(
        &mut self,
        rec: &mut B::Recording<'_>,
        image: B::Texture,
        (format, extent): (Format, Extent),
        (radius, halve): (f32, bool),
    ) -> anyhow::Result<B::Texture> {
        self.destroy_targets();
        self.halve = halve;
        self.ensure_targets(format, extent)?;
        let (Some(targets), Some(own)) = (&self.targets, &self.own) else {
            anyhow::bail!("the blur was destroyed");
        };
        copy_frame::<B>(rec, image, targets, extent);
        blur_rounds::<B>(rec, own, targets, round_radii(radius, halve));
        Ok(targets.scratch)
    }
}

impl<P: crate::Platform> Renderer<P> {
    /// Whether this frame can be blurred.
    pub(crate) fn prepare_blur(&mut self) -> bool {
        if !self.swapchain.flags.on(SwapchainFlag::CanCopy) {
            return false;
        }
        let made = self
            .blur
            .ensure_targets(self.swapchain.format, self.swapchain.extent);
        if let Err(e) = &made {
            melon_base::warn!("Blur unavailable: {e:#}");
            self.swapchain.flags.set(SwapchainFlag::CanCopy, false);
        }
        made.is_ok()
    }

    /// Everything after the scene's pass: the frame's `image` blurred
    /// into itself, then the UI drawn over it.
    pub(crate) fn record_blur(
        &self,
        scene_pass: &mut crate::pass::scene::ScenePass<'_, '_, P::B>,
        image: crate::TexOf<P>,
        radius: f32,
        frame: &Frame<'_>,
        late_calls: &[DrawCall],
    ) {
        let (Some(targets), Some(own)) = (&self.blur.targets, &self.blur.own) else {
            return;
        };
        let image_index = scene_pass.image_index;
        let rec = scene_pass.recording();
        self.gpu_timer.pass(rec, "blur");
        let extent = self.swapchain.extent;
        let size = targets.size;
        let halved = size != extent;
        copy_frame::<P::B>(rec, image, targets, extent);
        let radius = blur_rounds::<P::B>(rec, own, targets, round_radii(radius, halved));

        // The last y axis, straight into the frame's image in its own pass.
        let push = [0.0, 1.0 / size.height.nearest_as::<f32>(), radius, 0.0];
        // The label opened outside the pass closes outside it.
        self.gpu_timer.close_pass(scene_pass.recording());
        let start = crate::PassStart::Overwrite;
        let target = self.scene_target(image_index);
        scene_pass.begin(start, &crate::pass::scene::Into::Scene(target, [0.0; 4]));
        let ip = scene_pass.in_pass();
        Self::set_view(ip, extent);
        ip.bind_pipeline(self.blur.vertical);
        ip.bind_set(0, &targets.vertical_set, &[]);
        ip.push_bytes(
            0,
            pipeline::push_constant_bytes(&push, pipeline::blur::PUSH_CONSTANT_SIZE),
        );
        ip.draw(3, 1, 0, 0);
        self.gpu_timer.mark_in(ip, "blur");
        self.gpu_timer.pass_in(ip, "menu");
        self.record_ui(ip, frame, late_calls);
        self.gpu_timer.mark_in(scene_pass.in_pass(), "menu");
        scene_pass.end();
    }

    /// [`Self::record_blur`] with a resource pack's `blur.json`: its chain over the frame's
    /// `image`, then the UI drawn over it.
    pub(crate) fn record_pack_blur(
        &self,
        scene_pass: &mut crate::pass::scene::ScenePass<'_, '_, P::B>,
        image: crate::TexOf<P>,
        frame: &Frame<'_>,
        late_calls: &[DrawCall],
    ) {
        let image_index = scene_pass.image_index;
        self.record_blur_chain(scene_pass.recording(), (image, image_index));
        let target = self.scene_target(image_index);
        scene_pass.begin(
            crate::PassStart::Over,
            &crate::pass::scene::Into::Scene(target, [0.0; 4]),
        );
        let ip = scene_pass.in_pass();
        Self::set_view(ip, self.swapchain.extent);
        self.gpu_timer.counted_pass(ip, "menu");
        self.record_ui(ip, frame, late_calls);
        self.gpu_timer.mark_in(scene_pass.in_pass(), "menu");
        scene_pass.end();
    }
}

/// The frame (`image`) shrunk or copied into `targets.copy`, left sampled;
/// `targets.scratch` made ready to draw into.
fn copy_frame<B: Backend>(
    rec: &mut B::Recording<'_>,
    image: B::Texture,
    targets: &Targets<B>,
    extent: Extent,
) {
    let size = targets.size;
    rec.barrier(&[
        Barrier::texture(image, Access::COLOR_WRITE, Access::COPY_READ),
        Barrier::discard(
            targets.copy,
            Access::COPY_WRITE | Access::SAMPLED_READ,
            Access::COPY_WRITE,
        ),
        Barrier::discard(
            targets.scratch,
            Access::COLOR_WRITE | Access::SAMPLED_READ,
            Access::COLOR_WRITE,
        ),
    ]);
    if size == extent {
        rec.copy_texture(
            image,
            Region::whole(extent),
            targets.copy,
            Region::whole(size),
        );
    } else {
        rec.blit_texture(
            image,
            Region::whole(extent),
            targets.copy,
            Region::whole(size),
            Filter::Linear,
        );
    }
    rec.barrier(&[Barrier::texture(
        targets.copy,
        Access::COPY_WRITE,
        Access::SAMPLED_READ,
    )]);
}

/// Every round's x axis and every round's but the last's y axis, between
/// `targets.copy` and `targets.scratch`: the last x axis's result is left
/// sampled in `scratch`. The radius the last y axis is still to blur with.
fn blur_rounds<B: Backend>(
    rec: &mut B::Recording<'_>,
    own: &Own<B>,
    targets: &Targets<B>,
    radii: [f32; ROUNDS],
) -> f32 {
    let size = targets.size;
    let along_x = |radius| [1.0 / size.width.nearest_as::<f32>(), 0.0, radius, 0.0];
    let along_y = |radius| [0.0, 1.0 / size.height.nearest_as::<f32>(), radius, 0.0];
    // A round of radius 0 would only copy; they come last.
    let rounds = radii.iter().rposition(|&r| r > 0.0).map_or(1, |i| i + 1);
    let (&last, before) = radii[..rounds].split_last().unwrap_or((&radii[0], &[][..]));
    for &radius in before {
        blur_axis::<B>(
            rec,
            own,
            &targets.target,
            &targets.copy_set,
            along_x(radius),
        );
        rec.barrier(&[
            Barrier::texture(targets.scratch, Access::COLOR_WRITE, Access::SAMPLED_READ),
            Barrier::discard(targets.copy, Access::SAMPLED_READ, Access::COLOR_WRITE),
        ]);
        let from = &targets.scratch_set;
        blur_axis::<B>(rec, own, &targets.copy_target, from, along_y(radius));
        rec.barrier(&[
            Barrier::texture(targets.copy, Access::COLOR_WRITE, Access::SAMPLED_READ),
            Barrier::discard(targets.scratch, Access::SAMPLED_READ, Access::COLOR_WRITE),
        ]);
    }
    blur_axis::<B>(rec, own, &targets.target, &targets.copy_set, along_x(last));
    rec.barrier(&[Barrier::texture(
        targets.scratch,
        Access::COLOR_WRITE,
        Access::SAMPLED_READ,
    )]);
    last
}

/// One axis: what `from` samples blurred into all of `target`, by the
/// shader's `push` (the texel step along the axis, then the radius).
fn blur_axis<B: Backend>(
    rec: &mut B::Recording<'_>,
    own: &Own<B>,
    target: &B::Target,
    from: &B::BindSet,
    push: [f32; 4],
) {
    let desc = PassDesc {
        colors: &[AXIS],
        depth: None,
    };
    let mut pass = rec.begin_pass(target, &desc);
    pass.bind_pipeline(own.between);
    pass.bind_set(0, from, &[]);
    pass.push(0, &push);
    pass.draw(3, 1, 0, 0);
    pass.end();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The variance of the three boxes together, in frame pixels.
    fn spread(radii: [f32; ROUNDS], texel: f32) -> f32 {
        radii.iter().map(|h| h * (h + 1.0) / 3.0).sum::<f32>() * texel * texel
    }

    #[test]
    fn at_full_size_every_round_has_the_whole_radius() {
        assert_eq!(round_radii(5.0, false), [5.0; ROUNDS]);
        assert_eq!(round_radii(1.0, false), [1.0; ROUNDS]);
        // `box_blur.fsh` rounds the radius.
        assert_eq!(round_radii(2.6, false), [3.0; ROUNDS]);
    }

    #[test]
    fn at_half_size_the_rounds_spread_as_far_as_the_full_ones() {
        assert_eq!(round_radii(1.0, true), [1.0, 0.0, 0.0]);
        assert_eq!(round_radii(2.0, true), [1.0, 1.0, 0.0]);
        assert_eq!(round_radii(5.0, true), [3.0, 2.0, 2.0]);
        assert_eq!(round_radii(10.0, true), [5.0, 5.0, 4.0]);
        for radius in 1..=10_u8 {
            let radius = f32::from(radius);
            let half = round_radii(radius, true);
            let full = spread(round_radii(radius, false), 1.0);
            // No whole radii come closer than one step of the narrowest round.
            let step = (half[2] + 1.0) * 2.0 / 3.0 * 4.0;
            assert!(
                (spread(half, 2.0) - full).abs() <= step / 2.0,
                "{radius}: {half:?}"
            );
            assert!(
                half[0] >= 1.0 && half.is_sorted_by(|a, b| a >= b),
                "{half:?}"
            );
        }
    }
}
