//! `MeshData.SortState`: what a translucent mesh keeps to sort its quads
//! again once its vertices are on the GPU, each quad's centroid.
//!
//! The centroids are structure of arrays (every x, then every y, then every
//! z) in one exactly sized allocation: 12 bytes a quad where the vertices
//! were 112. The distances and the crossing test run eight quads a
//! register on AVX ([`super::x86::sort_state`]), one at a time otherwise,
//! with the same operations in the same order (no fused multiply-add), so
//! every tier sorts bit for bit alike.

use glam::Vec3;
use melon_core::math::radix;

use crate::mesh::{WorldVertex as Vertex, quad_index_list};
use miraculix::cast::Cast;

/// A translucent mesh's quads as its sorts see them.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct SortState {
    /// `quad_count` x, then as many y, then as many z.
    centroids: Box<[f32]>,
    /// The box around every centroid.
    bounds: (Vec3, Vec3),
    /// The eye ([`crate::terrain::sort_eye`]) of the last sort.
    pub sorted_from: Vec3,
}

/// [`SortState::sort`]'s buffers, kept per thread (the mesher's and the
/// render thread's resorts) so a sort allocates nothing once warm.
#[derive(Default)]
struct Sorting {
    distances: Vec<f32>,
    keys: Vec<u64>,
    scratch: Vec<u64>,
}

thread_local! {
    static SORTING: std::cell::RefCell<Sorting> = std::cell::RefCell::default();
}

/// `MeshData.decodeQuadCentroids`: halfway between the first and third corner.
pub(crate) fn quad_centroid(quad: &[Vertex; 4]) -> Vec3 {
    (Vec3::from_array(quad[0].pos) + Vec3::from_array(quad[2].pos)) * 0.5
}

impl SortState {
    /// The centroids of `vertices`' quads, four vertices each.
    pub fn of(vertices: &[Vertex]) -> Self {
        let (quads, _) = vertices.as_chunks::<4>();
        Self::of_centroids(quads.iter().map(quad_centroid), quads.len())
    }

    /// From `count` centroids.
    pub(crate) fn of_centroids(centroids: impl Iterator<Item = Vec3>, count: usize) -> Self {
        let mut soa = vec![0.0f32; count * 3].into_boxed_slice();
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for (i, c) in centroids.take(count).enumerate() {
            (low, high) = (low.min(c), high.max(c));
            soa[i] = c.x;
            soa[count + i] = c.y;
            soa[2 * count + i] = c.z;
        }
        Self {
            centroids: soa,
            bounds: (low, high),
            sorted_from: Vec3::ZERO,
        }
    }

    #[must_use]
    pub fn quad_count(&self) -> usize {
        self.centroids.len() / 3
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.centroids.is_empty()
    }

    /// Quad `i`'s centroid.
    #[must_use]
    pub fn centroid(&self, i: usize) -> Vec3 {
        let [x, y, z] = self.axes();
        Vec3::new(x[i], y[i], z[i])
    }

    /// Heap bytes it holds.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.centroids)
    }

    /// The x, y and z of every centroid.
    fn axes(&self) -> [&[f32]; 3] {
        let n = self.quad_count();
        let (x, rest) = self.centroids.split_at(n);
        let (y, z) = rest.split_at(n);
        [x, y, z]
    }

    /// `VertexSorting.byDistance`: the quads far to near from `eye`, those
    /// at one distance in the order they were meshed (`IntArrays.mergeSort`
    /// is stable), as the index list [`quad_index_list`] makes, into `out`.
    /// Sorts one `u64` per quad ([`far_first_key`], radix sort for many).
    pub fn sort(&mut self, eye: Vec3, out: &mut Vec<u32>) {
        let vertices = (self.quad_count() * 4).wrapping_as::<u32>();
        self.sorted(eye, |order| quad_index_list(order, vertices, out));
    }

    /// [`Self::sort`]'s order as the quads' indices themselves, `u16`s
    /// two to a word (the first low), for the compact quads' shader to
    /// look each up by its place: a section has fewer than 65536.
    ///
    /// # Panics
    ///
    /// When the section has more than 65536 quads.
    pub fn sort_order(&mut self, eye: Vec3, out: &mut Vec<u32>) {
        assert!(self.quad_count() <= 1 << 16, "a section's quads fit u16");
        self.sorted(eye, |order| {
            out.clear();
            out.reserve(order.len().div_ceil(2));
            while let Some(a) = order.next() {
                let b = order.next().unwrap_or(0);
                out.push(a | b << 16);
            }
        });
    }

    /// The quads far to near from `eye` into `f`.
    fn sorted(&mut self, eye: Vec3, f: impl FnOnce(&mut dyn ExactSizeIterator<Item = u32>)) {
        let n = self.quad_count();
        SORTING.with_borrow_mut(
            |Sorting {
                 distances,
                 keys,
                 scratch,
             }| {
                distances.clear();
                distances.resize(n, 0.0);
                distances_on(kernel(), self.axes(), eye, distances);
                keys.clear();
                keys.extend(
                    distances
                        .iter()
                        .enumerate()
                        .map(|(index, &d)| far_first_key(d, index)),
                );
                radix::sort(keys, scratch);
                f(&mut keys.iter().map(|&key| key.wrapping_as::<u32>()));
            },
        );
        self.sorted_from = eye;
    }

    /// Whether `eye` and [`Self::sorted_from`] sit on opposite sides of any
    /// quad's centroid on some axis (`SortState.isSortedCorrectly`'s test).
    #[must_use]
    pub fn camera_crossed_a_face(&self, eye: Vec3) -> bool {
        let from = self.sorted_from;
        if (from - eye).abs().max_element() < 1e-5 || self.is_empty() {
            return false;
        }
        let (low, high) = self.bounds;
        let (near, far) = (from.min(eye), from.max(eye));
        if (0..3).all(|axis| high[axis] <= near[axis] || low[axis] >= far[axis]) {
            return false;
        }
        crossed_on(kernel(), self.axes(), from, eye)
    }
}

/// `N` floats a step, the operations the kernels need. Implemented by the
/// tiers (`x86/sort_state.rs`, `aarch64/sort_state.rs`) from `miraculix`
/// tokens, so holding one proves the CPU has the instructions; every method
/// inlines into the kernel's loop.
pub(crate) trait Wide: Copy {
    const N: usize;
    type V: Copy;
    fn load(self, src: &[f32]) -> Self::V;
    fn splat(self, v: f32) -> Self::V;
    fn store(self, v: Self::V, dst: &mut [f32]);
    fn add(self, a: Self::V, b: Self::V) -> Self::V;
    fn sub(self, a: Self::V, b: Self::V) -> Self::V;
    fn mul(self, a: Self::V, b: Self::V) -> Self::V;
    /// Whether `a < b` in any lane (NaN in none).
    fn any_lt(self, a: Self::V, b: Self::V) -> bool;
}

/// The kernel [`melon_core::math::simd::tier`] allows (`MELON_SIMD` caps
/// it), decided once: AVX eight lanes (AVX-512 CPUs too), SSE and Neon four.
/// TODO(perf): an AVX-512F kernel, sixteen lanes (`cmplt_f32x16` into a
/// mask register), not written for want of a CPU to test it on.
#[derive(Clone, Copy)]
enum Kernel {
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Sse(super::x86::sort_state::SseWide),
    #[cfg(target_arch = "x86_64")]
    Avx(super::x86::sort_state::AvxWide),
    #[cfg(target_arch = "aarch64")]
    Neon(super::aarch64::sort_state::NeonWide),
}

fn kernel() -> Kernel {
    static KERNEL: std::sync::OnceLock<Kernel> = std::sync::OnceLock::new();
    *KERNEL.get_or_init(|| kernels()[0])
}

/// Every kernel this CPU runs under the cap, widest first, scalar last.
fn kernels() -> Vec<Kernel> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    use melon_core::math::simd::{Tier, tier};
    let mut out = Vec::new();
    #[cfg(target_arch = "x86_64")]
    {
        use super::x86::sort_state::{AvxWide, SseWide};
        if matches!(tier(), Tier::Avx(_) | Tier::Avx512(_))
            && let Some(avx) = AvxWide::new()
        {
            out.push(Kernel::Avx(avx));
        }
        if !matches!(tier(), Tier::Scalar)
            && let Some(sse) = SseWide::new()
        {
            out.push(Kernel::Sse(sse));
        }
    }
    #[cfg(target_arch = "aarch64")]
    if matches!(tier(), Tier::Neon(_))
        && let Some(neon) = super::aarch64::sort_state::NeonWide::new()
    {
        out.push(Kernel::Neon(neon));
    }
    out.push(Kernel::Scalar);
    out
}

/// Every centroid's squared distance from `eye` into `out`.
fn distances_on(kernel: Kernel, axes: [&[f32]; 3], eye: Vec3, out: &mut [f32]) {
    match kernel {
        #[cfg(target_arch = "x86_64")]
        Kernel::Avx(avx) => super::x86::sort_state::distances_avx(avx, axes, eye, out),
        #[cfg(target_arch = "x86_64")]
        Kernel::Sse(sse) => distances_wide(sse, axes, eye, out),
        #[cfg(target_arch = "aarch64")]
        Kernel::Neon(neon) => distances_wide(neon, axes, eye, out),
        Kernel::Scalar => distances_scalar(axes, eye, out, 0),
    }
}

/// [`distances_on`] `W::N` at a time, the rest one at a time.
#[inline]
pub(crate) fn distances_wide<W: Wide>(w: W, [xs, ys, zs]: [&[f32]; 3], eye: Vec3, out: &mut [f32]) {
    let n = W::N;
    let (ex, ey, ez) = (w.splat(eye.x), w.splat(eye.y), w.splat(eye.z));
    let mut i = 0;
    while i + n <= out.len() {
        let dx = w.sub(ex, w.load(&xs[i..i + n]));
        let dy = w.sub(ey, w.load(&ys[i..i + n]));
        let dz = w.sub(ez, w.load(&zs[i..i + n]));
        let dist = w.add(w.mul(dx, dx), w.add(w.mul(dy, dy), w.mul(dz, dz)));
        w.store(dist, &mut out[i..i + n]);
        i += n;
    }
    distances_scalar([xs, ys, zs], eye, out, i);
}

/// [`distances_on`] one at a time, from `at` on.
pub(crate) fn distances_scalar([x, y, z]: [&[f32]; 3], eye: Vec3, out: &mut [f32], at: usize) {
    for (i, d) in out.iter_mut().enumerate().skip(at) {
        *d = distance_squared(eye, Vec3::new(x[i], y[i], z[i]));
    }
}

/// Whether some centroid lies strictly between `from` and `eye` on an axis.
fn crossed_on(kernel: Kernel, axes: [&[f32]; 3], from: Vec3, eye: Vec3) -> bool {
    match kernel {
        #[cfg(target_arch = "x86_64")]
        Kernel::Avx(avx) => super::x86::sort_state::crossed_avx(avx, axes, from, eye),
        #[cfg(target_arch = "x86_64")]
        Kernel::Sse(sse) => crossed_wide(sse, axes, from, eye),
        #[cfg(target_arch = "aarch64")]
        Kernel::Neon(neon) => crossed_wide(neon, axes, from, eye),
        Kernel::Scalar => crossed_scalar(axes, from, eye, 0),
    }
}

/// [`crossed_on`] `W::N` at a time, the rest one at a time.
#[inline]
pub(crate) fn crossed_wide<W: Wide>(w: W, axes: [&[f32]; 3], from: Vec3, eye: Vec3) -> bool {
    let n = W::N;
    let len = axes[0].len();
    let zero = w.splat(0.0);
    for (axis, values) in axes.iter().enumerate() {
        let (at_from, at_eye) = (w.splat(from[axis]), w.splat(eye[axis]));
        let mut i = 0;
        while i + n <= len {
            let c = w.load(&values[i..i + n]);
            if w.any_lt(w.mul(w.sub(at_from, c), w.sub(at_eye, c)), zero) {
                return true;
            }
            i += n;
        }
        if values[i..]
            .iter()
            .any(|&c| (from[axis] - c) * (eye[axis] - c) < 0.0)
        {
            return true;
        }
    }
    false
}

/// [`crossed_on`] one at a time, from quad `at` on.
pub(crate) fn crossed_scalar(axes: [&[f32]; 3], from: Vec3, eye: Vec3, at: usize) -> bool {
    axes.iter().enumerate().any(|(axis, values)| {
        values[at..]
            .iter()
            .any(|&c| (from[axis] - c) * (eye[axis] - c) < 0.0)
    })
}

/// JOML's `Vector3f.distanceSquared`, rounded as it rounds:
/// `dx * dx + (dy * dy + dz * dz)` (its `Math.fma` is a plain multiply and
/// add unless `joml.useMathFma` is set).
pub(crate) fn distance_squared(eye: Vec3, point: Vec3) -> f32 {
    let d = eye - point;
    d.x * d.x + (d.y * d.y + d.z * d.z)
}

/// A quad's place in the far-to-near order, as one integer: the squared
/// distance's bits flipped on top (a non-negative float orders like its
/// bits, and NaN past infinity as `Floats.compare` puts it), the quad's
/// index below, which keeps ties in order.
fn far_first_key(distance: f32, index: usize) -> u64 {
    u64::from(!distance.to_bits()) << 32 | index as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::quads_of_index_list;

    /// Random centroids in a section, some on shared planes so ties and
    /// zero products come up.
    fn random_state(n: usize, seed: u64) -> SortState {
        let mut s = seed;
        let mut next = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        let centroids: Vec<Vec3> = (0..n)
            .map(|_| {
                let r = next();
                let v = |shift: u32| {
                    ((r >> shift) % 33).nearest_as::<f32>() / 2.0
                        + ((r >> 60) & 1).nearest_as::<f32>() * 0.001
                };
                Vec3::new(v(0), v(8), v(16))
            })
            .collect();
        SortState::of_centroids(centroids.into_iter(), n)
    }

    /// Times the sort and the crossing test on 4096 quads.
    /// `cargo test --profile fast --lib sort_speed -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing"]
    fn sort_speed() {
        let mut state = random_state(4096, 7);
        let mut out = Vec::new();
        let (mut sort, mut cross) = (std::time::Duration::MAX, std::time::Duration::MAX);
        let mut crossed = 0u32;
        for step in 0..200u16 {
            let eye = Vec3::new(3.3, 9.1, 12.7) + Vec3::splat(f32::from(step) * 0.01);
            let clock = std::time::Instant::now();
            state.sort_order(eye, &mut out);
            sort = sort.min(clock.elapsed());
            let clock = std::time::Instant::now();
            crossed += u32::from(state.camera_crossed_a_face(eye + Vec3::X));
            cross = cross.min(clock.elapsed());
        }
        println!("sort_order {sort:?}, camera_crossed_a_face {cross:?} ({crossed})");
    }

    #[test]
    fn every_kernel_sorts_and_tests_alike() {
        for n in [0, 1, 7, 8, 9, 31, 300] {
            let state = random_state(n, 0x9e37_79b9 + n as u64);
            let eye = Vec3::new(3.3, 17.25, -1.5);
            let mut scalar = vec![0.0; n];
            distances_on(Kernel::Scalar, state.axes(), eye, &mut scalar);
            for kernel in kernels() {
                let mut chosen = vec![0.0; n];
                distances_on(kernel, state.axes(), eye, &mut chosen);
                assert_eq!(
                    scalar.iter().map(|d| d.to_bits()).collect::<Vec<_>>(),
                    chosen.iter().map(|d| d.to_bits()).collect::<Vec<_>>(),
                    "{n} quads"
                );
                for (from, to) in [
                    (Vec3::new(0.2, 0.2, 0.2), Vec3::new(15.9, 0.3, 0.2)),
                    (Vec3::new(8.0, 8.0, 8.0), Vec3::new(8.0, 8.0, 8.0)),
                    (Vec3::new(-3.0, 5.0, 5.0), Vec3::new(-2.0, 5.0, 5.0)),
                    (Vec3::new(4.0, 4.0, 4.0), Vec3::new(4.0, 4.0, 4.6)),
                ] {
                    assert_eq!(
                        crossed_on(Kernel::Scalar, state.axes(), from, to),
                        crossed_on(kernel, state.axes(), from, to),
                        "{n} quads, {from} to {to}"
                    );
                }
            }
        }
        assert!(
            kernels().len() >= 2 || cfg!(not(any(target_arch = "x86_64", target_arch = "aarch64")))
        );
    }

    #[test]
    fn the_sort_puts_far_quads_first_and_keeps_ties_in_order() {
        let centroids = [
            Vec3::new(0.5, 1.0, 0.5),
            Vec3::new(0.5, 9.0, 0.5),
            Vec3::new(0.5, 1.0, 0.5),
            Vec3::new(0.5, 5.0, 0.5),
        ];
        let mut state = SortState::of_centroids(centroids.into_iter(), 4);
        let mut list = Vec::new();
        state.sort(Vec3::new(0.5, 10.0, 0.5), &mut list);
        assert_eq!(quads_of_index_list(&list, 16), [0, 2, 3, 1]);
        assert_eq!(state.sorted_from, Vec3::new(0.5, 10.0, 0.5));
        assert_eq!(state.heap_bytes(), 4 * 12);
    }

    #[test]
    fn moving_across_a_centroid_needs_a_new_sort() {
        let mut state = SortState::of_centroids([Vec3::new(4.0, 4.0, 4.0)].into_iter(), 1);
        state.sort(Vec3::new(1.0, 1.0, 1.0), &mut Vec::new());
        assert!(!state.camera_crossed_a_face(Vec3::new(2.0, 3.0, 3.9)));
        assert!(state.camera_crossed_a_face(Vec3::new(5.0, 1.0, 1.0)));
        assert!(!state.camera_crossed_a_face(Vec3::new(1.0, 1.0, 1.0)));
    }
}
