//! Which shader pack runs (Melon's own options).

/// The shader pack settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderPackSettings {
    /// The pack's file or folder name in `shaderpacks/`, `None` for none.
    pub pack: Option<String>,
    /// Whether packs in Iris's Aperture format may run (experimental).
    pub aperture: bool,
}
