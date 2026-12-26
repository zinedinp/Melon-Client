// What Melon's shader builds for both Direct3D versions share (`dxil.rs`,
// `dxbc.rs`): majestix-hlsl's input from the SPIR-V in `OUT_DIR`, and
// several translations at a time. Included after `spirv.rs`, from a crate
// that builds on majestix-hlsl with `cli`.

/// `<out_dir>/<build's name>.spv`'s words, and its stage.
fn spirv_of(out_dir: &str, build: &Build) -> (Vec<u32>, majestix_hlsl::Stage) {
    let stage = match build.stage {
        "vertex" => majestix_hlsl::Stage::Vertex,
        "fragment" => majestix_hlsl::Stage::Fragment,
        _ => majestix_hlsl::Stage::Compute,
    };
    let spv = std::fs::read(format!("{out_dir}/{}.spv", build.out)).expect("the SPIR-V just compiled");
    let words = spv
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&w| u32::from_le_bytes(w))
        .collect();
    (words, stage)
}

/// `translate` for each of `builds`, several at a time: the compilers take
/// their while.
fn translate_all(builds: &[&Build], translate: impl Fn(&Build) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(8) {
            scope.spawn(|| {
                while let Some(build) =
                    builds.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    translate(build);
                }
            });
        }
    });
}
