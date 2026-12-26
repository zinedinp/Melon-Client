//! [`Direct3D`](crate::Direct3D)'s calls that majestix-dx12 and
//! majestix-dx11 spell alike.

/// The part of an `impl Direct3D` that hands each call to `$backend`, the
/// majestix crate of that version.
#[macro_export]
macro_rules! delegate {
    ($backend:ident, $b:ident) => {
        type B = $backend::$b;
        type Timestamps = $backend::Timestamps;
        type Statistics = $backend::Statistics;

        fn counts(counts: &$backend::Statistics) -> Option<Vec<[u64; 3]>> {
            let counts = counts.fetched()?;
            let triple = |c: &$backend::Counts| [c.vertex_shaders, c.drawn, c.fragment_shaders];
            Some(counts.iter().map(triple).collect())
        }

        fn timestamps(device: &$backend::Device, count: u32) -> Option<$backend::Timestamps> {
            $backend::Timestamps::new(device, count).ok()
        }

        fn statistics(device: &$backend::Device, count: u32) -> Option<$backend::Statistics> {
            $backend::Statistics::new(device, count).ok()
        }

        fn mark(rec: &mut $backend::Recording<'_>, mark: $crate::Mark<'_, Self>) {
            $crate::delegate!(@mark rec, mark);
        }

        fn mark_in(pass: &mut $backend::InPass<'_, '_>, mark: $crate::Mark<'_, Self>) {
            $crate::delegate!(@mark pass, mark);
        }

        fn fetch_times(
            rec: &mut $backend::Recording<'_>,
            times: &$backend::Timestamps,
            count: u32,
        ) {
            rec.fetch_timestamps(times, count);
        }

        fn fetch_counts(
            rec: &mut $backend::Recording<'_>,
            counts: &$backend::Statistics,
            count: u32,
        ) {
            rec.fetch_statistics(counts, count);
        }

        fn output(presenter: &$backend::Presenter) -> Option<melon_render::hdr::output::Output> {
            presenter.output()
        }

        fn format(
            presenter: &$backend::Presenter,
        ) -> Option<$crate::majestix_core::desc::Format> {
            presenter.format()
        }

        fn present_mode(
            presenter: &$backend::Presenter,
        ) -> Option<melon_render::output::PresentMode> {
            presenter.present_mode()
        }

        fn set_present_mode(
            presenter: &mut $backend::Presenter,
            mode: Option<melon_render::output::PresentMode>,
        ) {
            presenter.set_present_mode(mode);
        }

        fn display_hdr(presenter: &$backend::Presenter) -> Option<bool> {
            presenter.display_hdr()
        }

        fn set_outputs(
            presenter: &mut $backend::Presenter,
            outputs: &[melon_render::hdr::output::Output],
        ) -> Result<(), String> {
            presenter.set_outputs(outputs).map_err(|e| e.to_string())
        }

        fn set_hdr10(
            presenter: &mut $backend::Presenter,
            hdr: Option<&keinbonus::hdr::formats::Hdr10>,
        ) -> Result<(), String> {
            presenter.set_hdr10(hdr).map_err(|e| e.to_string())
        }

        fn set_hdr10_plus(
            presenter: &mut $backend::Presenter,
            data: &[u8; $crate::HDR10_PLUS_BYTES],
        ) -> Result<(), String> {
            presenter.set_hdr10_plus(data).map_err(|e| e.to_string())
        }
    };
    (@mark $to:ident, $mark:ident) => {{
        use $crate::Mark;
        use $crate::majestix_core::backend::Commands as _;
        match $mark {
            Mark::Time(times, index) => $to.timestamp(times, index),
            Mark::Count(counts, index) => $to.begin_statistics(counts, index),
            Mark::EndCount(counts, index) => $to.end_statistics(counts, index),
            Mark::Label(name) => $to.begin_label(name),
            Mark::EndLabel => $to.end_label(),
        }
    }};
}
