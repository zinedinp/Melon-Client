//! Translated GLSL to SPIR-V for Vulkan 1.0, through shaderc.

use std::cell::RefCell;

use crate::optifine::translate::Stage;

thread_local! {
    /// One compiler per thread: making one costs more than a small shader.
    static COMPILER: RefCell<Option<shaderc::Compiler>> = const { RefCell::new(None) };
}

/// Compiles `source` (named `name` in messages) as `stage`.
///
/// # Errors
///
/// When there is no shaderc or `source` doesn't compile.
pub fn compile(name: &str, stage: Stage, source: &str) -> anyhow::Result<Vec<u32>> {
    COMPILER.with(|cell| {
        let mut cell = cell.borrow_mut();
        if cell.is_none() {
            *cell = Some(shaderc::Compiler::new()?);
        }
        let Some(compiler) = cell.as_ref() else {
            anyhow::bail!("no shader compiler");
        };
        let mut options = shaderc::CompileOptions::new()?;
        options.set_target_env(
            shaderc::TargetEnv::Vulkan,
            shaderc::EnvVersion::Vulkan1_0 as u32,
        );
        options.set_optimization_level(shaderc::OptimizationLevel::Performance);
        let kind = match stage {
            Stage::Vertex => shaderc::ShaderKind::Vertex,
            Stage::Geometry => shaderc::ShaderKind::Geometry,
            Stage::Fragment => shaderc::ShaderKind::Fragment,
            Stage::Compute => shaderc::ShaderKind::Compute,
        };
        let artifact = compiler
            .compile_into_spirv(source, kind, name, "main", Some(&options))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(artifact.as_binary().to_vec())
    })
}
