//! Names a loader gives programs whether or not they declare them: the
//! 1.17+ "core" attributes and uniforms of `OptiFine`'s `shaders.txt`
//! ("Attributes", the 1.17+ uniforms), which Iris lets compatibility
//! code use too. Each is a global Melon fills from the prelude's own, in
//! place of the pack's declaration.

use super::translate::Stage;

/// One such name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Implicit {
    pub name: &'static str,
    pub ty: &'static str,
    /// A vertex attribute (`in`), else a uniform of every stage.
    pub attribute: bool,
    /// What fills it: an expression of the prelude's globals.
    pub value: &'static str,
}

impl Implicit {
    /// Whether a `stage` program has it.
    pub(crate) fn in_stage(&self, stage: Stage) -> bool {
        !self.attribute || stage == Stage::Vertex
    }
}

const fn attribute(name: &'static str, ty: &'static str, value: &'static str) -> Implicit {
    Implicit {
        name,
        ty,
        attribute: true,
        value,
    }
}

const fn uniform(name: &'static str, ty: &'static str, value: &'static str) -> Implicit {
    Implicit {
        name,
        ty,
        attribute: false,
        value,
    }
}

/// The names, as `shaders.txt` lists them.
pub(crate) const IMPLICIT: [Implicit; 16] = [
    // Melon's positions are the model's whole: the offset is none.
    attribute("vaPosition", "vec3", "_m_Vertex.xyz"),
    attribute("vaColor", "vec4", "_m_Color"),
    attribute("vaUV0", "vec2", "_m_MultiTexCoord0.xy"),
    // `OverlayTexture.NO_OVERLAY`: the draw's hurt and flash colour is
    // `entityColor`'s.
    attribute("vaUV1", "ivec2", "ivec2(0, 10)"),
    attribute("vaUV2", "ivec2", "ivec2(_m_MultiTexCoord1.xy)"),
    attribute("vaNormal", "vec3", "_m_Normal"),
    uniform("modelViewMatrix", "mat4", "_m_ModelViewMatrix"),
    uniform(
        "modelViewMatrixInverse",
        "mat4",
        "_m_ModelViewMatrixInverse",
    ),
    uniform("projectionMatrix", "mat4", "_m_ProjectionMatrix"),
    uniform(
        "projectionMatrixInverse",
        "mat4",
        "_m_ProjectionMatrixInverse",
    ),
    uniform("textureMatrix", "mat4", "_m_TextureMatrix[0]"),
    uniform("normalMatrix", "mat3", "_m_NormalMatrix"),
    uniform("modelOffset", "vec3", "vec3(0.0)"),
    uniform("chunkOffset", "vec3", "vec3(0.0)"),
    uniform("colorModulator", "vec4", "vec4(1.0)"),
    // The pipeline's alpha test reference (0.1 outside the gbuffers).
    uniform("alphaTestRef", "float", "_m_alpha_test_ref"),
];

/// The implicit name `name`, if it is one.
#[must_use]
pub fn implicit(name: &str) -> Option<&'static Implicit> {
    IMPLICIT.iter().find(|i| i.name == name)
}

/// The implicit names a `stage` program has.
pub(crate) fn in_stage(stage: Stage) -> impl Iterator<Item = &'static Implicit> {
    IMPLICIT.iter().filter(move |i| i.in_stage(stage))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_attributes_are_the_vertex_stages() {
        for (i, a) in IMPLICIT.iter().enumerate() {
            assert!(
                IMPLICIT[i + 1..].iter().all(|b| b.name != a.name),
                "{}",
                a.name
            );
        }
        assert!(implicit("vaPosition").is_some_and(|i| i.attribute));
        assert!(in_stage(Stage::Fragment).all(|i| !i.attribute));
        assert!(in_stage(Stage::Fragment).any(|i| i.name == "projectionMatrix"));
    }
}
