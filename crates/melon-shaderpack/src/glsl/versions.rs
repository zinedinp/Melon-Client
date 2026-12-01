//! What each GLSL version took from the names older code may use: its
//! keywords, its reserved words and its built-in functions, a waterfall
//! from 1.10 to 4.50. From the Khronos specifications, §3.6 "Keywords"
//! and chapter 8 "Built-in Functions" of
//! `registry.khronos.org/OpenGL/specs/gl/GLSLangSpec.<version>.pdf`
//! (1.10 r59, 1.20 r8, 1.30 r10, 1.40 r08, 1.50 r11, 3.30 r6, 4.00 r9,
//! 4.10 r6, 4.20 r11, 4.30 r8, 4.40 r9, 4.50 r7), and the extensions'
//! own specifications.
//!
//! Melon compiles every program as [`TARGET`]: code of an older version
//! keeps its meaning when the names it declares that a later tier took
//! are renamed. An enabled extension that brings a later version's words
//! ahead ([`EXTENSIONS`]) keeps them as words.

use rustc_hash::FxHashSet;

/// The version Melon compiles at.
pub(crate) const TARGET: u32 = 450;

/// What one version changed.
pub struct Tier {
    /// `#version`'s number (`130`).
    pub version: u32,
    pub keywords: &'static [&'static str],
    /// Reserved for future use from this version on.
    pub reserved: &'static [&'static str],
    /// No longer reserved (most became keywords).
    pub unreserved: &'static [&'static str],
    /// Built-in functions it introduced, by name.
    pub functions: &'static [&'static str],
}

/// The tiers, 1.10 first (all of it), each later one what it changed.
/// No version removed a keyword.
#[rustfmt::skip]
pub const TIERS: [Tier; 12] = [
    Tier {
        version: 110,
        keywords: &[
            "attribute", "const", "uniform", "varying", "break", "continue", "do", "for",
            "while", "if", "else", "in", "out", "inout", "float", "int", "void", "bool",
            "true", "false", "discard", "return", "mat2", "mat3", "mat4", "vec2", "vec3",
            "vec4", "ivec2", "ivec3", "ivec4", "bvec2", "bvec3", "bvec4", "sampler1D",
            "sampler2D", "sampler3D", "samplerCube", "sampler1DShadow", "sampler2DShadow",
            "struct",
        ],
        reserved: &[
            "asm", "class", "union", "enum", "typedef", "template", "this", "packed", "goto",
            "switch", "default", "inline", "noinline", "volatile", "public", "static",
            "extern", "external", "interface", "long", "short", "double", "half", "fixed",
            "unsigned", "input", "output", "hvec2", "hvec3", "hvec4", "dvec2", "dvec3",
            "dvec4", "fvec2", "fvec3", "fvec4", "sampler2DRect", "sampler3DRect",
            "sampler2DRectShadow", "sizeof", "cast", "namespace", "using",
        ],
        unreserved: &[],
        functions: &[
            "abs", "acos", "all", "any", "asin", "atan", "ceil", "clamp", "cos", "cross",
            "dFdx", "dFdy", "degrees", "distance", "dot", "equal", "exp", "exp2",
            "faceforward", "floor", "fract", "ftransform", "fwidth", "greaterThan",
            "greaterThanEqual", "inversesqrt", "length", "lessThan", "lessThanEqual", "log",
            "log2", "matrixCompMult", "max", "min", "mix", "mod", "noise1", "noise2",
            "noise3", "noise4", "normalize", "not", "notEqual", "pow", "radians", "reflect",
            "refract", "sign", "sin", "smoothstep", "sqrt", "step", "tan", "texture1D",
            "texture1DProj", "texture1DLod", "texture1DProjLod", "texture2D",
            "texture2DProj", "texture2DLod", "texture2DProjLod", "texture3D",
            "texture3DProj", "texture3DLod", "texture3DProjLod", "textureCube",
            "textureCubeLod", "shadow1D", "shadow1DProj", "shadow1DLod", "shadow1DProjLod",
            "shadow2D", "shadow2DProj", "shadow2DLod", "shadow2DProjLod",
        ],
    },
    Tier {
        version: 120,
        keywords: &[
            "centroid", "invariant", "mat2x2", "mat2x3", "mat2x4", "mat3x2", "mat3x3",
            "mat3x4", "mat4x2", "mat4x3", "mat4x4",
        ],
        reserved: &["lowp", "mediump", "highp", "precision"],
        unreserved: &[],
        functions: &["outerProduct", "transpose"],
    },
    Tier {
        version: 130,
        keywords: &[
            "flat", "smooth", "noperspective", "switch", "case", "default", "uint", "uvec2",
            "uvec3", "uvec4", "lowp", "mediump", "highp", "precision", "samplerCubeShadow",
            "sampler1DArray", "sampler2DArray", "sampler1DArrayShadow",
            "sampler2DArrayShadow", "isampler1D", "isampler2D", "isampler3D",
            "isamplerCube", "isampler1DArray", "isampler2DArray", "usampler1D",
            "usampler2D", "usampler3D", "usamplerCube", "usampler1DArray",
            "usampler2DArray",
        ],
        reserved: &[
            "common", "partition", "active", "superp", "samplerBuffer", "filter",
            "row_major", "image1D", "image2D", "image3D", "imageCube", "image1DArray",
            "image2DArray", "imageBuffer", "iimage1D", "iimage2D", "iimage3D", "iimageCube",
            "iimage1DArray", "iimage2DArray", "iimageBuffer", "uimage1D", "uimage2D",
            "uimage3D", "uimageCube", "uimage1DArray", "uimage2DArray", "uimageBuffer",
            "image1DShadow", "image2DShadow", "image1DArrayShadow", "image2DArrayShadow",
        ],
        unreserved: &["switch", "default", "lowp", "mediump", "highp", "precision"],
        functions: &[
            "sinh", "cosh", "tanh", "asinh", "acosh", "atanh", "trunc", "round", "roundEven",
            "isnan", "isinf", "modf", "texture", "textureProj", "textureLod",
            "textureOffset", "textureProjOffset", "textureLodOffset", "textureProjLod",
            "textureProjLodOffset", "textureGrad", "textureGradOffset", "textureProjGrad",
            "textureProjGradOffset", "texelFetch", "texelFetchOffset", "textureSize",
        ],
    },
    Tier {
        version: 140,
        keywords: &[
            "layout", "sampler2DRect", "sampler2DRectShadow", "isampler2DRect",
            "usampler2DRect", "samplerBuffer", "isamplerBuffer", "usamplerBuffer",
        ],
        reserved: &[],
        unreserved: &["sampler2DRect", "sampler2DRectShadow", "samplerBuffer"],
        functions: &["inverse"],
    },
    Tier {
        version: 150,
        keywords: &[
            "sampler2DMS", "isampler2DMS", "usampler2DMS", "sampler2DMSArray",
            "isampler2DMSArray", "usampler2DMSArray",
        ],
        reserved: &[],
        unreserved: &[],
        functions: &["determinant", "EmitVertex", "EndPrimitive"],
    },
    Tier {
        version: 330,
        keywords: &[],
        reserved: &[],
        unreserved: &[],
        functions: &[
            "floatBitsToInt", "floatBitsToUint", "intBitsToFloat", "uintBitsToFloat",
        ],
    },
    Tier {
        version: 400,
        keywords: &[
            "patch", "sample", "subroutine", "double", "dmat2", "dmat3", "dmat4", "dmat2x2",
            "dmat2x3", "dmat2x4", "dmat3x2", "dmat3x3", "dmat3x4", "dmat4x2", "dmat4x3",
            "dmat4x4", "dvec2", "dvec3", "dvec4", "samplerCubeArray",
            "samplerCubeArrayShadow", "isamplerCubeArray", "usamplerCubeArray",
        ],
        reserved: &[],
        unreserved: &["double", "dvec2", "dvec3", "dvec4"],
        functions: &[
            "fma", "frexp", "ldexp", "uaddCarry", "usubBorrow", "umulExtended",
            "imulExtended", "bitfieldExtract", "bitfieldInsert", "bitfieldReverse",
            "bitCount", "findLSB", "findMSB", "packUnorm2x16", "packUnorm4x8",
            "packSnorm4x8", "unpackUnorm2x16", "unpackUnorm4x8", "unpackSnorm4x8",
            "packDouble2x32", "unpackDouble2x32", "textureGather", "textureGatherOffset",
            "textureGatherOffsets", "textureQueryLod", "interpolateAtCentroid",
            "interpolateAtSample", "interpolateAtOffset", "EmitStreamVertex",
            "EndStreamPrimitive", "barrier",
        ],
    },
    Tier {
        version: 410,
        keywords: &[],
        reserved: &[],
        unreserved: &[],
        functions: &[],
    },
    Tier {
        version: 420,
        keywords: &[
            "coherent", "volatile", "restrict", "readonly", "writeonly", "atomic_uint",
            "image1D", "image2D", "image3D", "image2DRect", "imageCube", "imageBuffer",
            "image1DArray", "image2DArray", "imageCubeArray", "image2DMS", "image2DMSArray",
            "iimage1D", "iimage2D", "iimage3D", "iimage2DRect", "iimageCube",
            "iimageBuffer", "iimage1DArray", "iimage2DArray", "iimageCubeArray",
            "iimage2DMS", "iimage2DMSArray", "uimage1D", "uimage2D", "uimage3D",
            "uimage2DRect", "uimageCube", "uimageBuffer", "uimage1DArray", "uimage2DArray",
            "uimageCubeArray", "uimage2DMS", "uimage2DMSArray",
        ],
        reserved: &["resource"],
        unreserved: &[
            "volatile", "image1D", "image2D", "image3D", "imageCube", "image1DArray",
            "image2DArray", "imageBuffer", "iimage1D", "iimage2D", "iimage3D", "iimageCube",
            "iimage1DArray", "iimage2DArray", "iimageBuffer", "uimage1D", "uimage2D",
            "uimage3D", "uimageCube", "uimage1DArray", "uimage2DArray", "uimageBuffer",
            "image1DShadow", "image2DShadow", "image1DArrayShadow", "image2DArrayShadow",
        ],
        functions: &[
            "atomicCounterIncrement", "atomicCounterDecrement", "atomicCounter",
            "imageLoad", "imageStore", "imageAtomicAdd", "imageAtomicMin", "imageAtomicMax",
            "imageAtomicAnd", "imageAtomicOr", "imageAtomicXor", "imageAtomicExchange",
            "imageAtomicCompSwap", "memoryBarrier", "packSnorm2x16", "unpackSnorm2x16",
            "packHalf2x16", "unpackHalf2x16",
        ],
    },
    Tier {
        version: 430,
        // `precise` is a qualifier from 4.00 on; the keyword list names it
        // from 4.30 ("include existing keyword precise").
        keywords: &["buffer", "shared", "precise"],
        reserved: &[],
        unreserved: &[],
        functions: &[
            "atomicAdd", "atomicMin", "atomicMax", "atomicAnd", "atomicOr", "atomicXor",
            "atomicExchange", "atomicCompSwap", "imageSize", "textureQueryLevels",
            "groupMemoryBarrier", "memoryBarrierAtomicCounter", "memoryBarrierBuffer",
            "memoryBarrierImage", "memoryBarrierShared",
        ],
    },
    Tier {
        version: 440,
        keywords: &[],
        reserved: &[],
        unreserved: &["packed", "row_major"],
        functions: &[],
    },
    Tier {
        version: 450,
        keywords: &[],
        reserved: &[],
        unreserved: &[],
        functions: &[
            "dFdxFine", "dFdyFine", "fwidthFine", "dFdxCoarse", "dFdyCoarse",
            "fwidthCoarse", "textureSamples", "imageSamples",
        ],
    },
];

/// An extension older code enables to use words of a later version.
pub(crate) struct Extension {
    pub name: &'static str,
    pub keywords: &'static [&'static str],
}

/// From the extensions' "Add to section 3.6 Keywords".
#[rustfmt::skip]
pub(crate) const EXTENSIONS: [Extension; 1] = [Extension {
    // `EXT_gpu_shader4.txt`: the keywords, `unsigned` out of the reserved
    // ones, the vector and sampler types.
    name: "GL_EXT_gpu_shader4",
    keywords: &[
        "noperspective", "flat", "centroid", "unsigned", "uvec2", "uvec3", "uvec4",
        "sampler1DArray", "sampler2DArray", "sampler1DArrayShadow", "sampler2DArrayShadow",
        "samplerCubeShadow", "isampler1D", "isampler2D", "isampler3D", "isamplerCube",
        "isampler2DRect", "isampler1DArray", "isampler2DArray", "usampler1D",
        "usampler2D", "usampler3D", "usamplerCube", "usampler2DRect", "usampler1DArray",
        "usampler2DArray", "samplerBuffer", "isamplerBuffer", "usamplerBuffer",
    ],
}];

/// What compiling for Vulkan adds to [`TARGET`]'s keywords
/// (`GL_KHR_vulkan_glsl.txt`, "Add the following keywords to section 3.6"):
/// the separate texture and sampler types, the subpass inputs.
#[rustfmt::skip]
pub(crate) const VULKAN: Extension = Extension {
    name: "GL_KHR_vulkan_glsl",
    keywords: &[
        "texture1D", "texture2D", "texture3D", "textureCube", "texture1DArray",
        "texture2DArray", "textureBuffer", "texture2DMS", "texture2DMSArray",
        "textureCubeArray",
        "itexture1D", "itexture2D", "itexture3D", "itextureCube", "itexture1DArray",
        "itexture2DArray", "itextureBuffer", "itexture2DMS", "itexture2DMSArray",
        "itextureCubeArray",
        "utexture1D", "utexture2D", "utexture3D", "utextureCube", "utexture1DArray",
        "utexture2DArray", "utextureBuffer", "utexture2DMS", "utexture2DMSArray",
        "utextureCubeArray",
        "sampler", "samplerShadow",
        "subpassInput", "isubpassInput", "usubpassInput", "subpassInputMS",
        "isubpassInputMS", "usubpassInputMS",
    ],
};

/// The tiers up to `version` (1.10's for anything older).
fn tiers(version: u32) -> impl Iterator<Item = &'static Tier> {
    let version = version.max(TIERS[0].version);
    TIERS.iter().take_while(move |t| t.version <= version)
}

/// The keywords of `version`.
pub(crate) fn keywords(version: u32) -> FxHashSet<&'static str> {
    tiers(version)
        .flat_map(|t| t.keywords.iter().copied())
        .collect()
}

/// The words `version` reserves for future use.
#[must_use]
pub fn reserved(version: u32) -> FxHashSet<&'static str> {
    let mut set = FxHashSet::default();
    for tier in tiers(version) {
        for word in tier.unreserved {
            set.remove(word);
        }
        set.extend(tier.reserved.iter().copied());
    }
    set
}

/// The built-in functions of `version`, by name.
#[must_use]
pub fn functions(version: u32) -> FxHashSet<&'static str> {
    tiers(version)
        .flat_map(|t| t.functions.iter().copied())
        .collect()
}

/// The words code of `version` may use as names that [`TARGET`] doesn't
/// let it: its keywords and reserved words that aren't keywords of
/// `version` or of an extension in `enabled`. A reserved word of
/// `version` is among them: GL drivers let code use some as names.
pub(crate) fn taken_words(version: u32, enabled: &[&str]) -> FxHashSet<&'static str> {
    let own: FxHashSet<&str> = keywords(version)
        .into_iter()
        .chain(
            EXTENSIONS
                .iter()
                .filter(|e| enabled.contains(&e.name))
                .flat_map(|e| e.keywords.iter().copied()),
        )
        .collect();
    keywords(TARGET)
        .into_iter()
        .chain(reserved(TARGET))
        .chain(VULKAN.keywords.iter().copied())
        .filter(|w| !own.contains(w))
        .collect()
}

/// The built-in functions [`TARGET`] has that `version` hasn't: a
/// function of code of `version` by such a name is its own.
pub(crate) fn taken_functions(version: u32) -> FxHashSet<&'static str> {
    let own = functions(version);
    functions(TARGET)
        .into_iter()
        .filter(|f| !own.contains(f))
        .collect()
}

/// The extensions `code` enables (`#extension <name> : enable`, `require`
/// or `warn`).
pub(crate) fn enabled_extensions(code: &str) -> Vec<&str> {
    code.lines()
        .filter_map(|line| line.trim_start().strip_prefix('#'))
        .filter_map(|rest| rest.trim_start().strip_prefix("extension"))
        .filter_map(|rest| rest.split_once(':'))
        .filter(|(_, behavior)| behavior.trim() != "disable")
        .map(|(name, _)| name.trim())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each version's keywords and reserved words count as §3.6 of its
    /// specification lists them.
    #[test]
    fn the_tiers_count_as_the_specifications_list() {
        let counts = [
            (110, 41, 43),
            (120, 52, 47),
            (130, 83, 73),
            (140, 91, 70),
            (150, 97, 70),
            (330, 97, 70),
            (400, 120, 66),
            (410, 120, 66),
            (420, 159, 41),
            (430, 162, 41),
            (440, 162, 39),
            (450, 162, 39),
        ];
        for (version, kw, res) in counts {
            assert_eq!(keywords(version).len(), kw, "keywords of {version}");
            assert_eq!(reserved(version).len(), res, "reserved words of {version}");
        }
        assert!(TIERS.windows(2).all(|w| w[0].version < w[1].version));
    }

    /// No name is listed twice: a word becomes a keyword once, a function
    /// comes once, and what a tier unreserves was reserved.
    #[test]
    fn every_name_comes_once() {
        let mut keywords = FxHashSet::default();
        let mut functions = FxHashSet::default();
        for (i, tier) in TIERS.iter().enumerate() {
            for word in tier.keywords {
                assert!(keywords.insert(*word), "{word} twice");
            }
            for name in tier.functions {
                assert!(functions.insert(*name), "{name} twice");
            }
            let before = reserved(TIERS[i.saturating_sub(1)].version);
            for word in tier.unreserved {
                assert!(before.contains(word), "{word} wasn't reserved");
            }
        }
    }

    #[test]
    fn old_code_loses_only_what_later_versions_took() {
        let old = taken_words(120, &[]);
        assert!(old.contains("sample") && old.contains("flat") && old.contains("filter"));
        assert!(!old.contains("centroid"), "a keyword of 1.20");
        let shader4 = taken_words(120, &["GL_EXT_gpu_shader4"]);
        assert!(!shader4.contains("flat") && !shader4.contains("unsigned"));
        assert!(taken_words(400, &[]).contains("buffer"));
        assert!(!taken_words(400, &[]).contains("sample"));
        assert!(taken_words(TARGET, &[]).contains("input"), "reserved still");
        assert!(taken_words(TARGET, &[]).contains("sampler"), "Vulkan's");
        assert_eq!(VULKAN.keywords.len(), 38);
        assert!(taken_functions(120).contains("round"));
        assert!(taken_functions(130).contains("fma") && !taken_functions(130).contains("round"));
        assert!(taken_functions(TARGET).is_empty());
        assert_eq!(
            enabled_extensions(
                "#version 120\n#extension GL_EXT_gpu_shader4 : enable\n# extension GL_X : disable\n"
            ),
            ["GL_EXT_gpu_shader4"]
        );
    }
}
