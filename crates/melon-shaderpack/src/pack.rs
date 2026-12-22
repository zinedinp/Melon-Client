//! An opened OptiFine/Iris-format pack: its files, options and the
//! settings its properties files make under chosen option values.

use std::path::Path;

use rustc_hash::FxHashMap;

use crate::blocks::Ids;
use crate::glsl::preprocess::{Defines, Output, preprocess};
use crate::options::{Options, Values};
use crate::properties::Properties;
use crate::source::PackSource;

/// One pack, read once.
pub struct ShaderPack {
    pub source: PackSource,
    pub options: Options,
    /// The shader files and what they include, as written.
    files: FxHashMap<String, String>,
    /// The Iris features it asked for that the renderer has, each defined
    /// as `IRIS_FEATURE_<name>` ([`Self::take_features`]).
    features: Vec<String>,
}

impl ShaderPack {
    /// Opens the shader pack at `path` (folder or zip).
    ///
    /// # Errors
    ///
    /// As [`PackSource::open`].
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let source = PackSource::open(path)?;
        let list = crate::options::shader_files(&source);
        let options = Options::scan(&list);
        Ok(Self {
            source,
            options,
            files: list.into_iter().collect(),
            features: Vec::new(),
        })
    }

    /// Of the features `shaders.properties` asks for under `values`
    /// (`iris.features.required` and `.optional`), those in `supported`
    /// (`CUSTOM_IMAGES`): defined from now on, its properties read again
    /// with them, as Iris reads them.
    ///
    /// # Errors
    ///
    /// When the properties can't be read.
    pub fn take_features(&mut self, supported: &[&str], values: &Values) -> anyhow::Result<()> {
        self.features.clear();
        let Some(props) = self.properties("shaders/shaders.properties", values)? else {
            return Ok(());
        };
        for key in ["iris.features.required", "iris.features.optional"] {
            for name in props.get(key).unwrap_or_default().split_whitespace() {
                let name = name.to_ascii_uppercase();
                if supported.contains(&name.as_str()) && !self.features.contains(&name) {
                    self.features.push(name);
                }
            }
        }
        Ok(())
    }

    /// The loader's macros and the features taken.
    fn base_defines(&self) -> Defines {
        let mut defines = Defines::default();
        crate::macros::standard(&mut defines);
        for name in &self.features {
            defines.flag(&format!("IRIS_FEATURE_{name}"));
        }
        defines
    }

    /// The loader's macros and the options' under `values`.
    #[must_use]
    pub fn defines(&self, values: &Values) -> Defines {
        let mut defines = self.base_defines();
        for (name, value) in self.options.defines(values) {
            defines.set(&name, &value);
        }
        defines
    }

    /// `name` with the options under `values` written into it.
    #[must_use]
    pub fn file(&self, name: &str, values: &Values) -> Option<String> {
        let builtin = crate::optifine::programs::BUILTIN_LINE
            .iter()
            .find(|(n, _)| *n == name);
        let text = match (self.files.get(name), builtin) {
            (Some(text), _) => text.clone(),
            (None, Some((_, text))) => (*text).to_owned(),
            (None, None) => self.source.read_text(name)?,
        };
        Some(self.options.apply(&text, values))
    }

    /// Preprocesses the shader file `name` under `values`. The options are
    /// written into the files that define them, not defined everywhere: a
    /// program may use an option of another as a variable's name.
    pub(crate) fn preprocess(&self, name: &str, values: &Values) -> anyhow::Result<Output> {
        let text = self
            .file(name, values)
            .ok_or_else(|| anyhow::anyhow!("{name} is missing"))?;
        let read = |include: &str| self.file(include, values);
        preprocess(name, &text, &self.base_defines(), &read)
    }

    /// The properties file `name` (`shaders/shaders.properties`) under
    /// `values`, `None` if the pack has none.
    ///
    /// # Errors
    ///
    /// When the file can't be read or parsed.
    pub fn properties(&self, name: &str, values: &Values) -> anyhow::Result<Option<Properties>> {
        let Some(text) = self.source.read_text(name) else {
            return Ok(None);
        };
        Properties::parse(name, &text, &self.defines(values)).map(Some)
    }

    /// The block, entity and item ids under `values`.
    ///
    /// # Errors
    ///
    /// When one of the files can't be read or parsed.
    pub fn ids(&self, values: &Values) -> anyhow::Result<Ids> {
        let blocks = self.properties("shaders/block.properties", values)?;
        let entities = self.properties("shaders/entity.properties", values)?;
        let items = self.properties("shaders/item.properties", values)?;
        Ok(Ids::read(
            blocks.as_ref(),
            entities.as_ref(),
            items.as_ref(),
        ))
    }

    /// The program files (`.vsh .fsh .gsh .csh .tcs .tes`) in `shaders/`
    /// and its dimension folders.
    pub fn programs(&self) -> Vec<&str> {
        const STAGES: [&str; 6] = [".vsh", ".fsh", ".gsh", ".csh", ".tcs", ".tes"];
        let mut names: Vec<&str> = self
            .files
            .keys()
            .map(String::as_str)
            .filter(|name| {
                let rest = name.strip_prefix("shaders/").unwrap_or_default();
                let depth = rest.matches('/').count();
                // A dimension's folder (`world-1/`, or one
                // `dimension.properties` names).
                (depth == 0 || depth == 1) && STAGES.iter().any(|s| rest.ends_with(s))
            })
            .collect();
        names.sort_unstable();
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::tests::{temp_dir, write_zip};

    #[test]
    fn a_pack_preprocesses_with_its_options() {
        let dir = temp_dir("pack");
        let path = dir.join("p.zip");
        write_zip(
            &path,
            &[
                (
                    "shaders/shaders.settings",
                    "#define Quality 2 //[1 2 3]\n#define Fancy\n",
                ),
                (
                    "shaders/final.fsh",
                    "#version 120\n#include \"/shaders.settings\"\n#ifdef Fancy\nfancy();\n#endif\nq = Quality;\n#if MC_VERSION > 12111\nnew();\n#endif\n",
                ),
                ("shaders/world-1/final.fsh", "#version 120\n"),
                ("shaders/lib/x.glsl", "x"),
                (
                    "shaders/shaders.properties",
                    "#ifdef Fancy\nclouds=fancy\n#endif\nprogram.final.enabled=Fancy\n#if Quality == 1\nsun=true\n#else\nsun=false\n#endif\n",
                ),
                ("shaders/entity.properties", "entity.5=minecraft:creeper\n"),
            ],
        );
        let pack = ShaderPack::open(&path).unwrap();
        assert_eq!(
            pack.programs(),
            ["shaders/final.fsh", "shaders/world-1/final.fsh"]
        );
        let mut values = Values::default();
        let out = pack.preprocess("shaders/final.fsh", &values).unwrap();
        assert!(
            out.code.contains("fancy();")
                && out.code.contains("q = 2;")
                && out.code.contains("new();")
        );
        values.insert("Fancy".into(), "false".into());
        values.insert("Quality".into(), "3".into());
        let out = pack.preprocess("shaders/final.fsh", &values).unwrap();
        assert!(!out.code.contains("fancy();") && out.code.contains("q = 3;"));
        let props = pack
            .properties("shaders/shaders.properties", &values)
            .unwrap()
            .unwrap();
        assert_eq!(props.get("clouds"), None);
        assert_eq!(props.get("program.final.enabled"), Some("Fancy"));
        assert_eq!(
            props.get("sun"),
            Some("false"),
            "an option's value in `#if`"
        );
        assert_eq!(pack.ids(&values).unwrap().entities.get("creeper"), Some(&5));
    }

    /// The pack in `MELON_SHADERPACK` (a local test input, never in the
    /// repository): every program of every dimension preprocesses, and
    /// its properties and ids read.
    #[test]
    fn the_local_test_pack_reads() {
        let Some(path) = std::env::var_os("MELON_SHADERPACK") else {
            eprintln!("MELON_SHADERPACK not set: skipped");
            return;
        };
        let pack = ShaderPack::open(Path::new(&path)).unwrap();
        let values = Values::default();
        let mut failed = Vec::new();
        for name in pack.programs() {
            if let Err(e) = pack.preprocess(name, &values) {
                failed.push(format!("{name}: {e:#}"));
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
        let props = pack
            .properties("shaders/shaders.properties", &values)
            .unwrap();
        let ids = pack.ids(&values).unwrap();
        eprintln!(
            "{} programs, {} options, {} properties, {} block states with ids, {} entities, unknown {:?}",
            pack.programs().len(),
            pack.options.len(),
            props.map_or(0, |p| p.iter().count()),
            ids.blocks.len(),
            ids.entities.len(),
            ids.unknown,
        );
    }
}
