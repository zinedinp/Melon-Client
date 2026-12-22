//! OpenGL GLSL (the compatibility profile packs are written in) to
//! Vulkan GLSL 450, as GLSL and the GL and Vulkan specifications define
//! both:
//!
//! - loose uniforms go into one std140 block whose layout is the pack's
//!   (every program places a name at the same offset, `layout(offset)`),
//!   samplers get the pack's binding for their name;
//! - `varying` and `attribute` become `in`/`out` with a location per name
//!   for the whole program, so the stages match;
//! - the fixed-function inputs (`gl_Vertex`, `gl_Color`, the matrices,
//!   `gl_Fog`) become globals a prelude fills (`_m_init`), the outputs
//!   (`gl_FrontColor`, `gl_TexCoord[]`, `gl_FragData[]`) varyings and
//!   attachments;
//! - `main` becomes `_m_main`, wrapped in one that runs the prelude, the
//!   globals' initializers, and after it the clip-space depth remap
//!   (`z = (z + w) / 2`: GL's depth in Vulkan's clip volume) or the
//!   alpha test and the copies to the attachments.

use anyhow::{Context as _, anyhow, bail};
use rustc_hash::{FxHashMap, FxHashSet};
use std::fmt::Write as _;

use super::builtins::{self, Implicit};
use super::decl::{Decl, Item, function_name, items};
use super::samplers::{self, Source};
use crate::glsl::lexer::{Kind, Token, render, tokenize};
use crate::glsl::versions;
use miraculix::cast::Cast;

/// A shader stage.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Stage {
    Vertex,
    Geometry,
    Fragment,
    Compute,
}

/// The built-in names to Melon's, the same in every stage.
const RENAMES: [(&str, &str); 48] = [
    ("gl_Vertex", "_m_Vertex"),
    ("gl_Normal", "_m_Normal"),
    ("gl_FogCoord", "_m_FogCoord"),
    ("gl_MultiTexCoord0", "_m_MultiTexCoord0"),
    ("gl_MultiTexCoord1", "_m_MultiTexCoord1"),
    ("gl_MultiTexCoord2", "_m_MultiTexCoord2"),
    ("gl_MultiTexCoord3", "_m_MultiTexCoord3"),
    ("gl_MultiTexCoord4", "_m_MultiTexCoord4"),
    ("gl_MultiTexCoord5", "_m_MultiTexCoord5"),
    ("gl_MultiTexCoord6", "_m_MultiTexCoord6"),
    ("gl_MultiTexCoord7", "_m_MultiTexCoord7"),
    ("gl_FrontColor", "_m_FrontColor"),
    ("gl_BackColor", "_m_BackColor"),
    ("gl_FrontSecondaryColor", "_m_FrontSecondaryColor"),
    ("gl_BackSecondaryColor", "_m_BackColor"),
    ("gl_TexCoord", "_m_TexCoord"),
    ("gl_FogFragCoord", "_m_FogFragCoord"),
    ("gl_ModelViewMatrix", "_m_ModelViewMatrix"),
    ("gl_ProjectionMatrix", "_m_ProjectionMatrix"),
    (
        "gl_ModelViewProjectionMatrix",
        "_m_ModelViewProjectionMatrix",
    ),
    ("gl_TextureMatrix", "_m_TextureMatrix"),
    ("gl_NormalMatrix", "_m_NormalMatrix"),
    ("gl_ModelViewMatrixInverse", "_m_ModelViewMatrixInverse"),
    ("gl_ProjectionMatrixInverse", "_m_ProjectionMatrixInverse"),
    (
        "gl_ModelViewProjectionMatrixInverse",
        "_m_ModelViewProjectionMatrixInverse",
    ),
    ("gl_ModelViewMatrixTranspose", "_m_ModelViewMatrixTranspose"),
    (
        "gl_ProjectionMatrixTranspose",
        "_m_ProjectionMatrixTranspose",
    ),
    (
        "gl_ModelViewMatrixInverseTranspose",
        "_m_ModelViewMatrixInverseTranspose",
    ),
    ("gl_Fog", "_m_Fog"),
    ("gl_FragData", "_m_FragData"),
    ("gl_VertexID", "gl_VertexIndex"),
    ("gl_InstanceID", "gl_InstanceIndex"),
    ("ftransform", "_m_ftransform"),
    ("texture2D", "_m_texture2D"),
    ("texture2DLod", "_m_texture2DLod"),
    ("texture2DGrad", "_m_texture2DGrad"),
    ("texture2DGradARB", "_m_texture2DGrad"),
    ("texture2DGradEXT", "_m_texture2DGrad"),
    ("texture2DLodEXT", "_m_texture2DLod"),
    ("texture2DProj", "_m_texture2DProj"),
    ("texture2DProjLod", "_m_texture2DProjLod"),
    ("texture3D", "_m_texture3D"),
    ("textureCube", "_m_textureCube"),
    ("shadow2D", "_m_shadow2D"),
    ("shadow2DLod", "_m_shadow2DLod"),
    ("shadow2DProj", "_m_shadow2DProj"),
    ("texelFetch2D", "_m_texelFetch2D"),
    ("textureSize2D", "_m_textureSize2D"),
];

/// Attributes a prelude can give (`_m_a_<name>`, a `vec4`).
pub(crate) const ATTRIBUTES: [&str; 5] = [
    "mc_Entity",
    "mc_midTexCoord",
    "at_tangent",
    "at_midBlock",
    "mc_chunkFade",
];

/// Uniforms a draw sets, not the frame: an entity's id and overlay
/// colour, a block entity's id, the bound atlas' size, the item drawn
/// `currentRenderedItemId`. Each is a global the prologue fills
/// from `_m_d_<name>`, which the draw's prelude sets.
pub(crate) const DRAW_UNIFORMS: [&str; 6] = [
    "entityId",
    "blockEntityId",
    "entityColor",
    "renderStage",
    "atlasSize",
    "currentRenderedItemId",
];

/// The formats GLSL's `layout()` names for an image (`r8ui`), as GL's
/// internal formats are named, lowercase.
const IMAGE_FORMATS: [&str; 39] = [
    "rgba32f",
    "rgba16f",
    "rg32f",
    "rg16f",
    "r11f_g11f_b10f",
    "r32f",
    "r16f",
    "rgba16",
    "rgb10_a2",
    "rgba8",
    "rg16",
    "rg8",
    "r16",
    "r8",
    "rgba16_snorm",
    "rgba8_snorm",
    "rg16_snorm",
    "rg8_snorm",
    "r16_snorm",
    "r8_snorm",
    "rgba32i",
    "rgba16i",
    "rgba8i",
    "rg32i",
    "rg16i",
    "rg8i",
    "r32i",
    "r16i",
    "r8i",
    "rgba32ui",
    "rgba16ui",
    "rgb10_a2ui",
    "rgba8ui",
    "rg32ui",
    "rg16ui",
    "rg8ui",
    "r32ui",
    "r16ui",
    "r8ui",
];

/// `format` (`RGBA16F`) as an image's `layout()` names it, if it can.
#[must_use]
pub fn image_format(format: &str) -> Option<&'static str> {
    IMAGE_FORMATS
        .iter()
        .find(|f| f.eq_ignore_ascii_case(format))
        .copied()
}

/// Whether GLSL type `ty` is an image (`image3D`, `uimage2D`).
#[must_use]
pub fn is_image(ty: &str) -> bool {
    ty.starts_with("image") || ty.starts_with("iimage") || ty.starts_with("uimage")
}

/// The words of an image uniform's declaration kept for its emitted one:
/// its memory qualifiers (`writeonly`) and the format it names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageWords {
    pub qualifiers: Vec<String>,
    pub format: Option<&'static str>,
}

/// The varying carrying a vertex's `blockEntityId` to a fragment stage
/// that reads it (a mesh of many block entities has one per vertex).
const BLOCK_ENTITY_VARYING: &str = "_m_v_blockEntityId";

/// One loose uniform.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Uniform {
    pub ty: String,
    pub name: String,
    pub array: Option<u32>,
    /// Its initializer, the value when nothing sets it.
    pub default: Option<String>,
}

/// One varying, as the program passes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Varying {
    pub ty: String,
    pub name: String,
    pub array: Option<u32>,
    pub flat: bool,
}

/// One analysed stage.
#[derive(Clone, Debug)]
pub struct Shader {
    pub stage: Stage,
    /// GLSL before 1.30 (keyword renames apply).
    pub legacy: bool,
    items: Vec<Item>,
    pub uniforms: Vec<Uniform>,
    /// `(type, name)` of each sampler or image.
    pub samplers: Vec<(String, String)>,
    /// Each image's own words, by name.
    pub images: Vec<(String, ImageWords)>,
    pub varyings: Vec<Varying>,
    /// `(type, name)` of each attribute.
    pub attributes: Vec<(String, String)>,
    /// `(type, name)` of each `DRAW_UNIFORMS` one it declares.
    pub draw_uniforms: Vec<(String, String)>,
    /// The loader's names it uses or declares ([`builtins`]).
    pub implicit: Vec<&'static Implicit>,
    /// `(location, type, name)` of `out`s a fragment shader declares itself.
    pub outputs: Vec<(Option<u32>, String, String)>,
    /// `RENDERTARGETS` / `DRAWBUFFERS`: the buffers each output goes to.
    pub draw_buffers: Option<Vec<u32>>,
    /// The highest `gl_FragData[n]` / `gl_TexCoord[n]` written or read,
    /// `None` without; a non-literal index counts as 7.
    frag_data: Option<u32>,
    tex_coord: Option<u32>,
    /// Every identifier the code names (after renames).
    uses: FxHashSet<String>,
}

fn is_opaque(ty: &str) -> bool {
    ty.contains("sampler") || is_image(ty)
}

/// A literal array size.
fn array_len(text: Option<&str>) -> anyhow::Result<Option<u32>> {
    text.map(|t| {
        crate::expr::parse_number(t.trim())
            .filter(|(_, int)| *int)
            .map(|(v, _)| v.saturating_as::<u32>())
            .ok_or_else(|| anyhow!("array size {t:?} isn't a number"))
    })
    .transpose()
}

impl Shader {
    /// Analyses preprocessed `code` of GLSL `version` (`#version`'s text).
    pub(crate) fn analyze(stage: Stage, code: &str, version: Option<&str>) -> anyhow::Result<Self> {
        let number: u32 = version
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse().ok())
            .unwrap_or(110);
        let legacy = number < 130;
        let mut tokens = tokenize(code);
        let draw_buffers = draw_buffers(&tokens);
        rename(
            &mut tokens,
            stage,
            (number, &versions::enabled_extensions(code)),
        );
        let mut shader = Self {
            stage,
            legacy,
            items: Vec::new(),
            uniforms: Vec::new(),
            samplers: Vec::new(),
            images: Vec::new(),
            varyings: Vec::new(),
            attributes: Vec::new(),
            draw_uniforms: Vec::new(),
            implicit: Vec::new(),
            outputs: Vec::new(),
            draw_buffers,
            frag_data: highest_index(&tokens, "_m_FragData"),
            tex_coord: highest_index(&tokens, "_m_TexCoord"),
            uses: FxHashSet::default(),
        };
        for item in items(&tokens) {
            let Item::Declaration(decl_tokens) = &item else {
                shader.items.push(item);
                continue;
            };
            let Some(decl) = Decl::parse(decl_tokens) else {
                shader.items.push(item);
                continue;
            };
            if shader.take(&decl)? {
                continue;
            }
            shader.items.push(item);
        }
        // Names the code uses, its interface's own declarations aside.
        shader.uses = shader
            .items
            .iter()
            .flat_map(Item::tokens)
            .filter(|t| t.kind == Kind::Ident)
            .map(|t| t.text.clone())
            .collect();
        // The loader's names it uses without declaring them, unless it
        // has a variable of its own by the name.
        let declared = declared_names(&tokens);
        for implicit in builtins::in_stage(stage) {
            if shader.uses(implicit.name)
                && !declared.contains(implicit.name)
                && !shader.implicit.contains(&implicit)
            {
                shader.implicit.push(implicit);
            }
        }
        // `gl_Fog` outside a draw comes from these ([`prelude::fullscreen_fragment`]).
        if shader.uses("_m_Fog") {
            for (ty, name) in super::prelude::FOG_UNIFORMS {
                if !shader.uniforms.iter().any(|u| u.name == name) {
                    shader.uniforms.push(Uniform {
                        ty: ty.to_owned(),
                        name: name.to_owned(),
                        array: None,
                        default: None,
                    });
                }
            }
        }
        Ok(shader)
    }

    /// Takes in an interface declaration; whether it was one.
    fn take(&mut self, decl: &Decl) -> anyhow::Result<bool> {
        let fragment = self.stage == Stage::Fragment;
        let implicit = |name: &str| builtins::implicit(name).filter(|i| i.in_stage(self.stage));
        if (decl.has("uniform")
            || decl.has("attribute")
            || (self.stage == Stage::Vertex && decl.has("in")))
            && !decl.vars.is_empty()
            && decl.vars.iter().all(|v| implicit(&v.name).is_some())
        {
            for var in &decl.vars {
                let found = implicit(&var.name).expect("checked above");
                if !self.implicit.contains(&found) {
                    self.implicit.push(found);
                }
            }
            return Ok(true);
        }
        if decl.has("uniform") {
            for var in &decl.vars {
                if is_opaque(&decl.ty) {
                    self.samplers.push((decl.ty.clone(), var.name.clone()));
                    if is_image(&decl.ty) {
                        self.images.push((var.name.clone(), image_words(decl)));
                    }
                } else if DRAW_UNIFORMS.contains(&var.name.as_str()) {
                    self.draw_uniforms.push((decl.ty.clone(), var.name.clone()));
                } else {
                    self.uniforms.push(Uniform {
                        ty: decl.ty.clone(),
                        name: var.name.clone(),
                        array: array_len(var.array.as_deref())?,
                        default: var.init.as_ref().map(|t| render(t)),
                    });
                }
            }
            return Ok(true);
        }
        let is_in = decl.has("in") && !decl.has("out");
        let is_out = decl.has("out") && !decl.has("in");
        if decl.has("attribute") || (self.stage == Stage::Vertex && is_in) {
            for var in &decl.vars {
                self.attributes.push((decl.ty.clone(), var.name.clone()));
            }
            return Ok(true);
        }
        if fragment && is_out {
            let location = decl
                .layout
                .as_deref()
                .and_then(|l| l.split_once('='))
                .and_then(|(_, v)| v.trim().parse().ok());
            for var in &decl.vars {
                self.outputs
                    .push((location, decl.ty.clone(), var.name.clone()));
            }
            return Ok(true);
        }
        if decl.has("varying") || is_in || is_out {
            if decl.ty.is_empty() {
                return Ok(false);
            }
            for var in &decl.vars {
                self.varyings.push(Varying {
                    ty: decl.ty.clone(),
                    name: var.name.clone(),
                    array: array_len(var.array.as_deref())?,
                    flat: decl.has("flat"),
                });
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// The buffers the fragment outputs go to, in output order.
    pub fn targets(&self) -> Vec<u32> {
        if let Some(buffers) = &self.draw_buffers {
            return buffers.clone();
        }
        if !self.outputs.is_empty() {
            let count = self
                .outputs
                .iter()
                .enumerate()
                .map(|(i, (loc, _, name))| output_location(*loc, name, i))
                .max()
                .map_or(0, |m| m + 1);
            return (0..count).collect();
        }
        self.frag_data
            .map_or_else(Vec::new, |max| (0..=max).collect())
    }

    #[must_use]
    pub fn uses(&self, name: &str) -> bool {
        self.uses.contains(name)
    }
}

/// An output's location: its layout's, `outColor<n>`'s, else its order.
/// What of an image declaration's words its emitted one keeps.
fn image_words(decl: &Decl) -> ImageWords {
    const MEMORY: [&str; 5] = ["writeonly", "readonly", "coherent", "volatile", "restrict"];
    ImageWords {
        qualifiers: decl
            .qualifiers
            .iter()
            .filter(|q| MEMORY.contains(&q.as_str()))
            .cloned()
            .collect(),
        format: decl
            .layout
            .as_deref()
            .into_iter()
            .flat_map(|l| l.split(','))
            .find_map(|word| image_format(word.trim())),
    }
}

fn output_location(layout: Option<u32>, name: &str, order: usize) -> u32 {
    layout
        .or_else(|| name.strip_prefix("outColor").and_then(|n| n.parse().ok()))
        .unwrap_or(order.wrapping_as::<u32>())
}

/// The last `/* RENDERTARGETS: 0,1 */` or `/* DRAWBUFFERS:01 */`.
fn draw_buffers(tokens: &[Token]) -> Option<Vec<u32>> {
    let mut found = None;
    for t in tokens.iter().filter(|t| t.kind == Kind::Comment) {
        if let Some(at) = t.text.find("RENDERTARGETS:") {
            let rest = &t.text[at + "RENDERTARGETS:".len()..];
            let list: Vec<u32> = rest
                .trim_start()
                .split(|c: char| !(c.is_ascii_digit() || c == ','))
                .next()
                .unwrap_or_default()
                .split(',')
                .filter_map(|n| n.trim().parse().ok())
                .collect();
            found = Some(list);
        } else if let Some(at) = t.text.find("DRAWBUFFERS:") {
            let rest = &t.text[at + "DRAWBUFFERS:".len()..];
            let list: Vec<u32> = rest
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .filter_map(|c| c.to_digit(10))
                .collect();
            found = Some(list);
        }
    }
    found
}

/// The highest literal index of `name[n]`; 7 for one that isn't literal.
fn highest_index(tokens: &[Token], name: &str) -> Option<u32> {
    let words: Vec<&Token> = tokens
        .iter()
        .filter(|t| !t.is_blank() && t.kind != Kind::Newline)
        .collect();
    let mut max: Option<u32> = None;
    let first = format!("{name}[0]");
    for (i, t) in words.iter().enumerate() {
        // `gl_FragColor`, renamed to `_m_FragData[0]` in one token.
        if t.kind == Kind::Ident && t.text == first {
            max = Some(max.unwrap_or(0));
            continue;
        }
        if t.kind != Kind::Ident || t.text != name {
            continue;
        }
        let index = match (words.get(i + 1), words.get(i + 2), words.get(i + 3)) {
            (Some(open), Some(n), Some(close))
                if open.is("[") && close.is("]") && n.kind == Kind::Number =>
            {
                n.text.parse().unwrap_or(7)
            }
            _ => 7,
        };
        max = Some(max.map_or(index, |m| m.max(index)));
    }
    max
}

/// Renames the built-ins, and the names code of `version` (with its
/// enabled extensions) declares that 4.50 took ([`versions`]).
fn rename(tokens: &mut [Token], stage: Stage, (version, extensions): (u32, &[&str])) {
    let mut map: FxHashMap<&str, &str> = RENAMES.iter().copied().collect();
    let fragment = stage == Stage::Fragment;
    map.insert(
        "gl_Color",
        if fragment {
            "_m_FrontColor"
        } else {
            "_m_Color"
        },
    );
    map.insert(
        "gl_SecondaryColor",
        if fragment {
            "_m_FrontSecondaryColor"
        } else {
            "_m_SecondaryColor"
        },
    );
    let defined = defined_names(tokens);
    let declared = declared_names(tokens);
    let mut owned: FxHashMap<String, String> = FxHashMap::default();
    // A later version's keyword or reserved word the code names something.
    for word in versions::taken_words(version, extensions) {
        if declared.contains(word) || defined.contains(word) {
            owned.insert(word.to_owned(), format!("_m_u_{word}"));
        }
    }
    // A later version's built-in function the code defines itself.
    for name in versions::taken_functions(version) {
        if defined.contains(name) {
            owned.insert(name.to_owned(), format!("_m_u_{name}"));
        }
    }
    let mut in_directive = false;
    let mut line_start = true;
    for t in tokens.iter_mut() {
        match t.kind {
            Kind::Newline => {
                in_directive = false;
                line_start = true;
                continue;
            }
            Kind::Space | Kind::Comment => continue,
            _ => {}
        }
        if line_start && t.is("#") {
            in_directive = true;
        }
        line_start = false;
        if in_directive || t.kind != Kind::Ident {
            continue;
        }
        if t.text == "gl_FragColor" {
            "_m_FragData[0]".clone_into(&mut t.text);
        } else if let Some(new) = owned.get(&t.text) {
            t.text.clone_from(new);
        } else if let Some(new) = map.get(t.text.as_str()) {
            t.text = (*new).to_owned();
        }
    }
    // A variable named as a built-in function (`uniform sampler2D
    // texture`): GL drivers let code still call the function, glslang
    // lets the variable hide it.
    let functions = versions::functions(versions::TARGET);
    for name in &declared {
        if functions.contains(name.as_str()) && !defined.contains(name) {
            rename_uncalled(tokens, name, &format!("_m_u_{name}"));
        }
    }
}

/// Names the code declares as variables, parameters or fields: a word
/// after a type (or a declaration list's comma) and before `;`, `=`, `,`,
/// `[` or `)`.
fn declared_names(tokens: &[Token]) -> FxHashSet<String> {
    const STATEMENTS: [&str; 12] = [
        "return", "else", "case", "default", "do", "if", "while", "for", "switch", "discard",
        "break", "continue",
    ];
    let words: Vec<&Token> = tokens
        .iter()
        .filter(|t| !t.is_blank() && t.kind != Kind::Newline)
        .collect();
    words
        .windows(3)
        .filter_map(|w| {
            let [prev, name, next] = w else {
                return None;
            };
            let after_type = (prev.kind == Kind::Ident
                && !STATEMENTS.contains(&prev.text.as_str()))
                || prev.is(",");
            let ends = [";", "=", ",", "[", ")"].iter().any(|p| next.is(p));
            (name.kind == Kind::Ident && after_type && ends).then(|| name.text.clone())
        })
        .collect()
}

/// Renames `name` to `new` where it isn't called.
fn rename_uncalled(tokens: &mut [Token], name: &str, new: &str) {
    for i in 0..tokens.len() {
        if tokens[i].kind != Kind::Ident || tokens[i].text != name {
            continue;
        }
        let called = tokens[i + 1..]
            .iter()
            .find(|t| !t.is_blank() && t.kind != Kind::Newline)
            .is_some_and(|t| t.is("("));
        if !called {
            new.clone_into(&mut tokens[i].text);
        }
    }
}

/// The names old code defines as functions at the top level.
fn defined_names(tokens: &[Token]) -> FxHashSet<String> {
    items(tokens)
        .iter()
        .filter_map(|item| match item {
            Item::Function(t) => function_name(t).map(str::to_owned),
            _ => None,
        })
        .collect()
}

/// std140's alignment and size of `ty` (one element).
fn std140(ty: &str) -> anyhow::Result<(u32, u32)> {
    let scalar = matches!(ty, "float" | "int" | "uint" | "bool");
    if scalar {
        return Ok((4, 4));
    }
    if let Some(n) = ty
        .strip_prefix("vec")
        .or_else(|| ty.strip_prefix("ivec"))
        .or_else(|| ty.strip_prefix("uvec"))
        .or_else(|| ty.strip_prefix("bvec"))
    {
        return match n {
            "2" => Ok((8, 8)),
            "3" => Ok((16, 12)),
            "4" => Ok((16, 16)),
            _ => bail!("unknown type {ty}"),
        };
    }
    if let Some(dims) = ty.strip_prefix("mat") {
        let columns: u32 = dims
            .split('x')
            .next()
            .and_then(|c| c.parse().ok())
            .ok_or_else(|| anyhow!("unknown type {ty}"))?;
        return Ok((16, columns * 16));
    }
    bail!("type {ty} can't be a loose uniform")
}

/// One uniform's place in the pack's block.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Slot {
    pub uniform: Uniform,
    pub offset: u32,
    /// Bytes it takes (arrays at a 16-byte stride).
    pub size: u32,
}

/// What every program of a pack shares: the uniform block's layout and
/// the samplers' bindings.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Interface {
    pub slots: Vec<Slot>,
    /// The block's size, a multiple of 16.
    pub size: u32,
    /// Binding by sampler name, with its type.
    pub samplers: Vec<(String, String)>,
}

impl Interface {
    /// The layout for `shaders` (all of a pack's stages).
    ///
    /// # Errors
    ///
    /// When two stages give a uniform different types, or a type has no std140 layout.
    pub fn build<'a>(shaders: impl IntoIterator<Item = &'a Shader>) -> anyhow::Result<Self> {
        let mut uniforms: FxHashMap<String, Uniform> = FxHashMap::default();
        let mut samplers: FxHashMap<String, String> = FxHashMap::default();
        for shader in shaders {
            for u in &shader.uniforms {
                match uniforms.get(&u.name) {
                    Some(old) if old.ty != u.ty || old.array != u.array => {
                        bail!("uniform {} is a {} and a {}", u.name, old.ty, u.ty)
                    }
                    Some(_) => {}
                    None => {
                        uniforms.insert(u.name.clone(), u.clone());
                    }
                }
            }
            for (ty, name) in &shader.samplers {
                samplers.entry(name.clone()).or_insert_with(|| ty.clone());
            }
        }
        let mut names: Vec<&String> = uniforms.keys().collect();
        names.sort();
        let mut slots = Vec::new();
        let mut offset = 0u32;
        for name in names {
            let uniform = &uniforms[name];
            let (align, size) = std140(&uniform.ty).with_context(|| format!("uniform {name}"))?;
            let (align, size) = match uniform.array {
                Some(n) => (16, size.div_ceil(16) * 16 * n),
                None => (align, size),
            };
            offset = offset.div_ceil(align) * align;
            slots.push(Slot {
                uniform: uniform.clone(),
                offset,
                size,
            });
            offset += size;
        }
        let mut samplers: Vec<(String, String)> = samplers.into_iter().collect();
        samplers.sort();
        Ok(Self {
            slots,
            size: offset.div_ceil(16).max(1) * 16,
            samplers,
        })
    }

    fn slot(&self, name: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.uniform.name == name)
    }

    /// A sampler's binding.
    #[must_use]
    pub fn binding(&self, name: &str) -> Option<u32> {
        self.samplers
            .iter()
            .position(|(n, _)| n == name)
            .map(Cast::wrapping_as::<u32>)
    }
}

/// The varyings of one program, with their locations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub varyings: Vec<(Varying, u32)>,
    /// The ones the fragment stage never reads: plain globals in every
    /// stage, so no output goes unread.
    pub unread: Vec<String>,
}

impl Link {
    /// The varyings `shaders` pass, by name: built-ins first, the rest sorted.
    ///
    /// # Errors
    ///
    /// When two stages give a varying different types.
    pub fn new(shaders: &[&Shader]) -> anyhow::Result<Self> {
        fn add(all: &mut Vec<Varying>, v: Varying) -> anyhow::Result<()> {
            match all.iter_mut().find(|o| o.name == v.name) {
                Some(old) if old.ty != v.ty => {
                    bail!("varying {} is a {} and a {}", v.name, old.ty, v.ty)
                }
                Some(old) => {
                    old.flat |= v.flat;
                    old.array = old.array.max(v.array);
                }
                None => all.push(v),
            }
            Ok(())
        }
        let mut all: Vec<Varying> = Vec::new();
        let builtin = |ty: &str, name: &str, array: Option<u32>| Varying {
            ty: ty.to_owned(),
            name: name.to_owned(),
            array,
            flat: false,
        };
        for s in shaders {
            for name in ["_m_FrontColor", "_m_FrontSecondaryColor"] {
                if s.uses(name) {
                    add(&mut all, builtin("vec4", name, None))?;
                }
            }
            if s.uses("_m_FogFragCoord") {
                add(&mut all, builtin("float", "_m_FogFragCoord", None))?;
            }
            if let Some(max) = s.tex_coord {
                add(&mut all, builtin("vec4", "_m_TexCoord", Some(max + 1)))?;
            }
            if s.stage == Stage::Fragment && s.draw_uniform("blockEntityId") {
                add(
                    &mut all,
                    Varying {
                        flat: true,
                        ..builtin("int", BLOCK_ENTITY_VARYING, None)
                    },
                )?;
            }
        }
        let builtins = all.len();
        let mut user: Vec<Varying> = shaders.iter().flat_map(|s| s.varyings.clone()).collect();
        user.sort_by(|a, b| a.name.cmp(&b.name));
        for v in user {
            add(&mut all, v)?;
        }
        all[builtins..].sort_by(|a, b| a.name.cmp(&b.name));
        let mut location = 0;
        let mut varyings = Vec::new();
        for v in all {
            let per = if let Some(cols) = v.ty.strip_prefix("mat") {
                cols.split('x')
                    .next()
                    .and_then(|c| c.parse().ok())
                    .unwrap_or(4)
            } else {
                1
            };
            let count = per * v.array.unwrap_or(1);
            varyings.push((v, location));
            location += count;
        }
        let unread = match shaders.iter().find(|s| s.stage == Stage::Fragment) {
            Some(fragment) => varyings
                .iter()
                .filter(|(v, _)| !fragment.uses(&v.name) && v.name != BLOCK_ENTITY_VARYING)
                .map(|(v, _)| v.name.clone())
                .collect(),
            None => Vec::new(),
        };
        Ok(Self { varyings, unread })
    }

    /// The locations they take, together.
    #[must_use]
    pub fn locations(&self) -> u32 {
        self.varyings.last().map_or(0, |(v, at)| {
            at + v.array.unwrap_or(1) * if v.ty.starts_with("mat") { 4 } else { 1 }
        })
    }
}

/// The pipeline's alpha test (`alphaTest.*`): its reference and GL's
/// function (`GL_NEVER` + n), as specialization constants.
const ALPHA_CONSTANTS: &str = "\
layout(constant_id = 0) const float _m_alpha_ref = -1.0;
layout(constant_id = 2) const uint _m_alpha_func = 4u;
bool _m_alpha_passes(float a) {
    switch (_m_alpha_func) {
        case 0u: return false;
        case 1u: return a < _m_alpha_ref;
        case 2u: return a == _m_alpha_ref;
        case 3u: return a <= _m_alpha_ref;
        case 4u: return a > _m_alpha_ref;
        case 5u: return a != _m_alpha_ref;
        case 6u: return a >= _m_alpha_ref;
        default: return true;
    }
}
// `alphaTestRef` (Iris's `iris_currentAlphaTest`): the test's reference,
// 0 without one.
#define _m_alpha_test_ref (_m_alpha_func == 7u ? 0.0 : _m_alpha_ref)
";

/// How a stage is put together.
pub struct Emit<'a> {
    /// The category's prelude: declares Melon's inputs and `void _m_init()`.
    pub prelude: &'a str,
    /// `alphaTest`: discard where `_m_FragData[0].a` fails `func ref`.
    pub alpha_test: Option<(&'a str, f32)>,
    /// Descriptor set of the samplers and of the uniform block.
    pub sampler_set: u32,
    pub uniform_set: u32,
    /// Where the samplers of the draw's own texture (`texture`,
    /// `gtexture`) go, if not with the others: set and binding.
    pub texture: Option<(u32, u32)>,
    /// The buffers of the pass's attachments, in order: an output goes to
    /// its buffer's place here (`None`: its place among the targets).
    pub attachments: Option<&'a [u32]>,
    /// Discards where the first output's alpha isn't above
    /// specialization constant 0 (`-1` unless the pipeline sets it): the
    /// alpha test a draw's pipeline picks.
    pub alpha_constant: bool,
    /// The pack's images' formats by name, for an image declared without one.
    pub image_formats: &'a [(String, &'static str)],
}

impl Emit<'_> {
    /// The attachment the `order`th target, buffer `buffer`, goes to.
    fn location(&self, order: u32, buffer: Option<u32>) -> anyhow::Result<u32> {
        match (self.attachments, buffer) {
            (Some(all), Some(b)) => all
                .iter()
                .position(|&a| a == b)
                .map(Cast::wrapping_as::<u32>)
                .ok_or_else(|| anyhow!("buffer {b} isn't among the pass's attachments")),
            _ => Ok(order),
        }
    }
}

/// The fixed-function globals, in every stage.
const FIXED: &str = "\
vec4 _m_Vertex;
vec4 _m_Color = vec4(1.0);
vec4 _m_SecondaryColor;
vec3 _m_Normal = vec3(0.0, 0.0, 1.0);
float _m_FogCoord;
vec4 _m_MultiTexCoord0;
vec4 _m_MultiTexCoord1;
vec4 _m_MultiTexCoord2;
vec4 _m_MultiTexCoord3;
vec4 _m_MultiTexCoord4;
vec4 _m_MultiTexCoord5;
vec4 _m_MultiTexCoord6;
vec4 _m_MultiTexCoord7;
mat4 _m_ModelViewMatrix = mat4(1.0);
mat4 _m_ProjectionMatrix = mat4(1.0);
mat4 _m_ModelViewProjectionMatrix = mat4(1.0);
mat4 _m_TextureMatrix[8] = mat4[8](mat4(1.0), mat4(1.0), mat4(1.0), mat4(1.0), mat4(1.0), mat4(1.0), mat4(1.0), mat4(1.0));
mat3 _m_NormalMatrix = mat3(1.0);
mat4 _m_ModelViewMatrixInverse = mat4(1.0);
mat4 _m_ProjectionMatrixInverse = mat4(1.0);
mat4 _m_ModelViewProjectionMatrixInverse = mat4(1.0);
#define _m_ModelViewMatrixTranspose transpose(_m_ModelViewMatrix)
#define _m_ProjectionMatrixTranspose transpose(_m_ProjectionMatrix)
#define _m_ModelViewMatrixInverseTranspose transpose(_m_ModelViewMatrixInverse)
struct _m_FogParameters { vec4 color; float density; float start; float end; float scale; };
_m_FogParameters _m_Fog;
vec4 _m_a_mc_Entity = vec4(-1.0, -1.0, 0.0, 0.0);
int _m_d_entityId = -1;
int _m_d_blockEntityId = -1;
vec4 _m_d_entityColor = vec4(0.0);
int _m_d_renderStage = 0;
ivec2 _m_d_atlasSize = ivec2(0);
int _m_d_currentRenderedItemId = 0;
vec4 _m_a_mc_midTexCoord;
vec4 _m_a_at_tangent = vec4(1.0, 0.0, 0.0, 1.0);
vec4 _m_a_at_midBlock;
vec4 _m_a_mc_chunkFade = vec4(1.0);
#define _m_texture2D texture
#define _m_texture2DLod textureLod
#define _m_texture2DGrad textureGrad
#define _m_texture2DProj textureProj
#define _m_texture2DProjLod textureProjLod
#define _m_texture3D texture
#define _m_textureCube texture
#define _m_texelFetch2D texelFetch
#define _m_textureSize2D textureSize
#define _m_ftransform() (_m_ModelViewProjectionMatrix * _m_Vertex)
vec4 _m_shadow2D(sampler2DShadow s, vec3 c) { return vec4(texture(s, c)); }
vec4 _m_shadow2DLod(sampler2DShadow s, vec3 c, float lod) { return vec4(textureLod(s, c, lod)); }
vec4 _m_shadow2DProj(sampler2DShadow s, vec4 c) { return vec4(textureProj(s, c)); }
";

/// `tokens` without the `#line` directives the preprocessor put among
/// them (an initializer running across an `#include`'s end): moved onto
/// one line, a directive would end up mid-line.
fn without_directives(tokens: &[Token]) -> Vec<Token> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        if !tokens[i].is("#") {
            out.push(tokens[i].clone());
            i += 1;
            continue;
        }
        // `#`, `line`, its number, then the file's name if it has one.
        let words: Vec<usize> = (i + 1..tokens.len())
            .filter(|&j| !tokens[j].is_blank())
            .take(3)
            .collect();
        let named =
            |at: Option<&usize>, f: &dyn Fn(&Token) -> bool| at.is_some_and(|&j| f(&tokens[j]));
        if !named(words.first(), &|t| {
            t.kind == Kind::Ident && t.text == "line"
        }) || !named(words.get(1), &|t| t.kind == Kind::Number)
        {
            out.push(tokens[i].clone());
            i += 1;
            continue;
        }
        let end = if named(words.get(2), &|t| t.text.starts_with('"')) {
            words[2]
        } else {
            words[1]
        };
        i = end + 1;
    }
    out
}

/// `value` (a `vec4`) as type `ty`.
fn convert(ty: &str, value: &str) -> String {
    match ty {
        "float" => format!("{value}.x"),
        "int" => format!("int({value}.x)"),
        "vec2" => format!("{value}.xy"),
        "vec3" => format!("{value}.xyz"),
        "ivec2" | "ivec3" | "ivec4" => {
            let swizzle = &"xyzw"[..usize::from(ty.as_bytes()[4] - b'0')];
            format!("{ty}({value}.{swizzle})")
        }
        _ => value.to_owned(),
    }
}

impl Shader {
    /// Whether it declares draw uniform `name` ([`DRAW_UNIFORMS`]).
    pub(crate) fn draw_uniform(&self, name: &str) -> bool {
        self.draw_uniforms.iter().any(|(_, n)| n == name)
    }

    /// The stage as Vulkan GLSL with `interface` and `link`.
    ///
    /// # Errors
    ///
    /// When a sampler has no binding in `interface`.
    pub fn emit(
        &self,
        interface: &Interface,
        link: &Link,
        emit: &Emit<'_>,
    ) -> anyhow::Result<String> {
        let mut out =
            String::from("#version 450\n#extension GL_GOOGLE_cpp_style_line_directive : require\n");
        if self.stage == Stage::Vertex {
            out.push_str("invariant gl_Position;\n");
        }
        out.push_str(FIXED);
        let fragment = self.stage == Stage::Fragment;
        if fragment {
            // Zero where the pack leaves a component unwritten (Bliss writes
            // `colortex7.rgb` and reads its alpha back as a water mask).
            out.push_str("vec4 _m_FragData[8] = vec4[8](vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0));\n");
            // A bias exists in fragment shaders only.
            out.push_str("vec4 _m_shadow2D(sampler2DShadow s, vec3 c, float bias) { return vec4(texture(s, c, bias)); }\n");
        }
        self.emit_resources(&mut out, interface, emit)?;
        // The program's varyings.
        let direction = match self.stage {
            Stage::Vertex => Some("out"),
            Stage::Fragment => Some("in"),
            Stage::Compute => None,
            Stage::Geometry => bail!("geometry shaders aren't supported yet"),
        };
        if let Some(direction) = direction {
            for (v, location) in &link.varyings {
                if link.unread.contains(&v.name) {
                    let array = v.array.map_or_default(|n| format!("[{n}]"));
                    let _ = writeln!(out, "{} {}{array};", v.ty, v.name);
                    continue;
                }
                let flat = if v.flat || v.ty.starts_with('i') || v.ty.starts_with('u') {
                    "flat "
                } else {
                    ""
                };
                let array = v.array.map_or_default(|n| format!("[{n}]"));
                let _ = writeln!(
                    out,
                    "layout(location = {location}) {flat}{direction} {} {}{array};",
                    v.ty, v.name
                );
            }
        }
        // The attachments.
        if fragment {
            let targets = self.targets();
            if self.outputs.is_empty() {
                for (order, &buffer) in targets.iter().enumerate() {
                    let location = emit.location(order.wrapping_as::<u32>(), Some(buffer))?;
                    let _ = writeln!(out, "layout(location = {location}) out vec4 _m_out{order};");
                }
            } else {
                for (i, (layout, ty, name)) in self.outputs.iter().enumerate() {
                    let order = output_location(*layout, name, i);
                    let location = emit.location(order, targets.get(order as usize).copied())?;
                    let _ = writeln!(out, "layout(location = {location}) out {ty} {name};");
                }
            }
            if emit.alpha_constant {
                out.push_str(ALPHA_CONSTANTS);
            }
        }
        if !(fragment && emit.alpha_constant) {
            out.push_str("#define _m_alpha_test_ref 0.1\n");
        }
        // The pack's attributes and draw uniforms, filled from the prelude's.
        for (ty, name) in self.attributes.iter().chain(&self.draw_uniforms) {
            let _ = writeln!(out, "{ty} {name};");
        }
        for implicit in &self.implicit {
            let _ = writeln!(out, "{} {};", implicit.ty, implicit.name);
        }
        out.push_str(emit.prelude);
        out.push('\n');

        let initializers = self.emit_items(&mut out);
        out.push_str("\n#line 1 \"melon\"\n");
        out.push_str(&self.epilogue(&initializers, emit, link));
        Ok(out)
    }

    /// The pack's uniform block at the pack's offsets, and its samplers.
    fn emit_resources(
        &self,
        out: &mut String,
        interface: &Interface,
        emit: &Emit<'_>,
    ) -> anyhow::Result<()> {
        // The pack's uniforms, at the pack's offsets.
        if !self.uniforms.is_empty() {
            let _ = writeln!(
                *out,
                "layout(set = {}, binding = 0, std140) uniform _m_Uniforms {{",
                emit.uniform_set
            );
            let mut mine: Vec<&Slot> = self
                .uniforms
                .iter()
                .filter_map(|u| interface.slot(&u.name))
                .collect();
            mine.sort_by_key(|s| s.offset);
            mine.dedup_by_key(|s| s.offset);
            for slot in mine {
                let array = slot.uniform.array.map_or_default(|n| format!("[{n}]"));
                let _ = writeln!(
                    *out,
                    "    layout(offset = {}) {} {}{array};",
                    slot.offset, slot.uniform.ty, slot.uniform.name
                );
            }
            out.push_str("};\n");
        }
        for (ty, name) in &self.samplers {
            let (set, binding) = match emit.texture {
                Some(texture) if samplers::source(name, false) == Source::Atlas => texture,
                _ => (
                    emit.sampler_set,
                    interface
                        .binding(name)
                        .ok_or_else(|| anyhow!("sampler {name} has no binding"))?,
                ),
            };
            if is_image(ty) {
                let words = self
                    .images
                    .iter()
                    .find(|(n, _)| n == name)
                    .map_or_default(|(_, w)| w.clone());
                let format = words.format.or_else(|| {
                    emit.image_formats
                        .iter()
                        .find(|(n, _)| n == name)
                        .map(|&(_, f)| f)
                });
                let format = format.map_or_default(|f| format!(", {f}"));
                let qualifiers: String =
                    words.qualifiers.iter().fold(String::new(), |mut all, q| {
                        let _ = write!(all, "{q} ");
                        all
                    });
                let _ = writeln!(
                    *out,
                    "layout(set = {set}, binding = {binding}{format}) uniform {qualifiers}{ty} {name};"
                );
                continue;
            }
            let _ = writeln!(
                *out,
                "layout(set = {set}, binding = {binding}) uniform {ty} {name};"
            );
        }
        Ok(())
    }

    /// The pack's code: `main` renamed, globals with an initializer
    /// declared bare. Returns the initializers, for the start of `main`.
    fn emit_items(&self, out: &mut String) -> String {
        let mut initializers = String::new();
        for item in &self.items {
            match item {
                Item::Function(tokens) if function_name(tokens) == Some("main") => {
                    let mut tokens = tokens.clone();
                    if let Some(t) = tokens
                        .iter_mut()
                        .find(|t| t.kind == Kind::Ident && t.text == "main")
                    {
                        "_m_main".clone_into(&mut t.text);
                    }
                    out.push_str(&render(&tokens));
                }
                Item::Declaration(tokens) => match Decl::parse(tokens)
                    .filter(|d| !d.has("const") && d.vars.iter().any(|v| v.init.is_some()))
                {
                    // A global's initializer runs at the start of main:
                    // GLSL 4.50 wants them constant, old code doesn't.
                    Some(decl) => {
                        let qualifiers = decl.qualifiers.join(" ");
                        for var in &decl.vars {
                            let array = var.array.as_ref().map_or_default(|a| format!("[{a}]"));
                            let _ = write!(*out, "{qualifiers} {} {}{array};", decl.ty, var.name);
                            if let Some(init) = &var.init {
                                let _ = writeln!(
                                    initializers,
                                    "    {} = {};",
                                    var.name,
                                    render(&without_directives(init))
                                );
                            }
                        }
                        let newlines = tokens.iter().filter(|t| t.kind == Kind::Newline).count();
                        out.push_str(&"\n".repeat(newlines));
                    }
                    None => out.push_str(&render(tokens)),
                },
                other => out.push_str(&render(other.tokens())),
            }
        }
        initializers
    }

    /// The generated `main` and what it runs around the pack's.
    fn epilogue(&self, initializers: &str, emit: &Emit<'_>, link: &Link) -> String {
        let mut derive = String::new();
        // What the code uses, and what the loader's names it has read.
        let used =
            |name: &str| self.uses(name) || self.implicit.iter().any(|i| i.value.contains(name));
        if used("_m_ModelViewProjectionMatrix")
            || used("_m_ftransform")
            || used("_m_ModelViewProjectionMatrixInverse")
        {
            derive.push_str(
                "    _m_ModelViewProjectionMatrix = _m_ProjectionMatrix * _m_ModelViewMatrix;\n",
            );
        }
        if used("_m_NormalMatrix") {
            derive
                .push_str("    _m_NormalMatrix = transpose(inverse(mat3(_m_ModelViewMatrix)));\n");
        }
        if used("_m_ModelViewMatrixInverse") || used("_m_ModelViewMatrixInverseTranspose") {
            derive.push_str("    _m_ModelViewMatrixInverse = inverse(_m_ModelViewMatrix);\n");
        }
        if used("_m_ProjectionMatrixInverse") {
            derive.push_str("    _m_ProjectionMatrixInverse = inverse(_m_ProjectionMatrix);\n");
        }
        if used("_m_ModelViewProjectionMatrixInverse") {
            derive.push_str("    _m_ModelViewProjectionMatrixInverse = inverse(_m_ModelViewProjectionMatrix);\n");
        }
        for (ty, name) in &self.attributes {
            let value = if ATTRIBUTES.contains(&name.as_str()) {
                convert(ty, &format!("_m_a_{name}"))
            } else {
                format!("{ty}(0)")
            };
            let _ = writeln!(derive, "    {name} = {value};");
        }
        let carried = link
            .varyings
            .iter()
            .any(|(v, _)| v.name == BLOCK_ENTITY_VARYING);
        if carried && self.stage == Stage::Vertex {
            let _ = writeln!(derive, "    {BLOCK_ENTITY_VARYING} = _m_d_blockEntityId;");
        }
        for (ty, name) in &self.draw_uniforms {
            let source = if carried && self.stage == Stage::Fragment && name == "blockEntityId" {
                BLOCK_ENTITY_VARYING.to_owned()
            } else {
                format!("_m_d_{name}")
            };
            let _ = writeln!(derive, "    {name} = {ty}({source});");
        }
        for implicit in &self.implicit {
            let _ = writeln!(derive, "    {} = {};", implicit.name, implicit.value);
        }
        // The pack's own outputs start at zero too.
        if self.stage == Stage::Fragment {
            for (_, ty, name) in &self.outputs {
                let _ = writeln!(derive, "    {name} = {ty}(0);");
            }
        }
        let mut finish = String::new();
        match self.stage {
            Stage::Vertex => {
                // The prelude's last word (the hand's depth), then GL's
                // clip depth to Vulkan's.
                finish.push_str("    _m_finish();\n");
                finish.push_str("    gl_Position.z = (gl_Position.z + gl_Position.w) * 0.5;\n");
            }
            Stage::Fragment => {
                if let Some((func, reference)) = emit.alpha_test {
                    let op = match func {
                        "GREATER" => ">",
                        "GEQUAL" => ">=",
                        "LESS" => "<",
                        "LEQUAL" => "<=",
                        "EQUAL" => "==",
                        "NOTEQUAL" => "!=",
                        "NEVER" => "false &&",
                        _ => "true ||",
                    };
                    let _ = writeln!(
                        finish,
                        "    if (!(_m_FragData[0].a {op} {reference:?})) discard;"
                    );
                }
                if emit.alpha_constant {
                    let alpha = match self.outputs.first() {
                        Some((_, _, name)) => format!("{name}.a"),
                        None => "_m_FragData[0].a".to_owned(),
                    };
                    let _ = writeln!(finish, "    if (!_m_alpha_passes({alpha})) discard;");
                }
                if self.outputs.is_empty() {
                    for location in 0..self.targets().len() {
                        let _ = writeln!(finish, "    _m_out{location} = _m_FragData[{location}];");
                    }
                }
            }
            Stage::Geometry | Stage::Compute => {}
        }
        format!(
            "void _m_globals() {{\n{initializers}}}\nvoid main() {{\n    _m_init();\n{derive}    _m_globals();\n    _m_main();\n{finish}}}\n"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERTEX: &str = "\
uniform mat4 gbufferModelView;
uniform float viewWidth;
attribute vec4 mc_Entity;
varying vec4 color;
varying vec2 texcoord;
float aspect = viewWidth / 2.0;
void main() {
    gl_Position = ftransform();
    color = gl_Color;
    texcoord = (gl_TextureMatrix[0] * gl_MultiTexCoord0).xy;
    gl_FrontColor = gl_Color * mc_Entity.x;
}
";

    const FRAGMENT: &str = "\
uniform sampler2D texture;
uniform sampler2DShadow shadowtex0;
uniform float viewWidth;
varying vec2 texcoord;
varying vec4 color;
/* DRAWBUFFERS:41 */
void main() {
    vec4 c = texture2D(texture, texcoord) * color * gl_Color;
    float s = shadow2D(shadowtex0, vec3(texcoord, 0.5)).r;
    gl_FragData[0] = c * s;
    gl_FragData[1] = vec4(1.0);
}
";

    fn pair() -> (Shader, Shader) {
        (
            Shader::analyze(Stage::Vertex, VERTEX, Some("120")).unwrap(),
            Shader::analyze(Stage::Fragment, FRAGMENT, Some("120")).unwrap(),
        )
    }

    #[test]
    fn the_interface_is_read() {
        let (v, f) = pair();
        assert_eq!(v.uniforms.len(), 2);
        assert_eq!(v.attributes, [("vec4".to_owned(), "mc_Entity".to_owned())]);
        assert_eq!(
            f.samplers[0],
            ("sampler2D".to_owned(), "_m_u_texture".to_owned())
        );
        assert_eq!(f.targets(), [4, 1]);
        let plain = Shader::analyze(
            Stage::Fragment,
            "void main() { gl_FragColor = vec4(1.0); }",
            Some("120"),
        )
        .unwrap();
        assert_eq!(plain.targets(), [0]);
        let interface = Interface::build([&v, &f]).unwrap();
        let offsets: Vec<_> = interface
            .slots
            .iter()
            .map(|s| (s.uniform.name.as_str(), s.offset))
            .collect();
        assert_eq!(offsets, [("gbufferModelView", 0), ("viewWidth", 64)]);
        assert_eq!(interface.size, 80);
        let link = Link::new(&[&v, &f]).unwrap();
        let names: Vec<_> = link
            .varyings
            .iter()
            .map(|(v, at)| (v.name.as_str(), *at))
            .collect();
        assert_eq!(names, [("_m_FrontColor", 0), ("color", 1), ("texcoord", 2)]);
    }

    #[test]
    fn a_varying_the_fragment_stage_never_reads_is_a_global() {
        let v = Shader::analyze(
            Stage::Vertex,
            "varying vec3 unused;
varying vec2 uv;
void main() { unused = vec3(1.0); uv = vec2(0.0); gl_Position = vec4(0.0); }
",
            Some("120"),
        )
        .unwrap();
        let f = Shader::analyze(
            Stage::Fragment,
            "varying vec3 unused;
varying vec2 uv;
void main() { gl_FragColor = vec4(uv, 0.0, 1.0); }
",
            Some("120"),
        )
        .unwrap();
        let interface = Interface::build([&v, &f]).unwrap();
        let link = Link::new(&[&v, &f]).unwrap();
        assert_eq!(link.unread, ["unused"]);
        let emit = Emit {
            prelude: "void _m_init() {}
",
            alpha_test: None,
            sampler_set: 0,
            uniform_set: 1,
            texture: None,
            attachments: None,
            alpha_constant: false,
            image_formats: &[],
        };
        let vs = v.emit(&interface, &link, &emit).unwrap();
        assert!(
            vs.contains(
                "
vec3 unused;
"
            ) && !vs.contains("out vec3 unused")
        );
        assert!(vs.contains("out vec2 uv;"));
        let fs = f.emit(&interface, &link, &emit).unwrap();
        assert!(!fs.contains("in vec3 unused"));
    }

    /// `entityId`, `blockEntityId`, `entityColor` and the item drawn are
    /// the draw's, not the frame's block: globals the prologue fills from
    /// the prelude's, and a fragment stage's `blockEntityId` comes from its
    /// vertex.
    #[test]
    fn draw_uniforms_come_from_the_prelude() {
        let v = Shader::analyze(
            Stage::Vertex,
            "uniform int entityId;
uniform float viewWidth;
void main() { gl_Position = vec4(float(entityId) * viewWidth); }
",
            Some("120"),
        )
        .unwrap();
        let f = Shader::analyze(
            Stage::Fragment,
            "uniform int blockEntityId;
uniform vec4 entityColor;
uniform int currentRenderedItemId;
void main() { gl_FragColor = entityColor * float(blockEntityId + currentRenderedItemId); }
",
            Some("120"),
        )
        .unwrap();
        let interface = Interface::build([&v, &f]).unwrap();
        let names: Vec<&str> = interface
            .slots
            .iter()
            .map(|s| s.uniform.name.as_str())
            .collect();
        assert_eq!(names, ["viewWidth"], "only the frame's in the block");
        let link = Link::new(&[&v, &f]).unwrap();
        let emit = Emit {
            prelude: "void _m_init() {}\n",
            alpha_test: None,
            sampler_set: 0,
            uniform_set: 1,
            texture: None,
            attachments: None,
            alpha_constant: false,
            image_formats: &[],
        };
        let vs = v.emit(&interface, &link, &emit).unwrap();
        assert!(vs.contains("int entityId;\n") && vs.contains("entityId = int(_m_d_entityId);"));
        assert!(vs.contains("flat out int _m_v_blockEntityId;"));
        assert!(vs.contains("_m_v_blockEntityId = _m_d_blockEntityId;"));
        let fs = f.emit(&interface, &link, &emit).unwrap();
        assert!(fs.contains("flat in int _m_v_blockEntityId;"));
        assert!(fs.contains("blockEntityId = int(_m_v_blockEntityId);"));
        assert!(fs.contains("entityColor = vec4(_m_d_entityColor);"));
        assert!(fs.contains("currentRenderedItemId = int(_m_d_currentRenderedItemId);"));
    }

    #[test]
    fn the_stages_emit_vulkan_glsl() {
        let (v, f) = pair();
        let interface = Interface::build([&v, &f]).unwrap();
        let link = Link::new(&[&v, &f]).unwrap();
        let emit = Emit {
            prelude: "void _m_init() {}\n",
            alpha_test: Some(("GREATER", 0.1)),
            sampler_set: 0,
            uniform_set: 1,
            texture: None,
            attachments: None,
            alpha_constant: false,
            image_formats: &[],
        };
        let vs = v.emit(&interface, &link, &emit).unwrap();
        assert!(vs.contains("layout(location = 0) out vec4 _m_FrontColor;"));
        assert!(vs.contains("gl_Position = _m_ftransform();"));
        assert!(
            vs.contains("aspect = viewWidth/2.0;"),
            "initializer moved into main"
        );
        assert!(vs.contains("gl_Position.z = (gl_Position.z + gl_Position.w) * 0.5;"));
        let fs = f.emit(&interface, &link, &emit).unwrap();
        assert!(fs.contains("layout(offset = 64) float viewWidth;"));
        assert!(fs.contains("layout(set = 0, binding = 0) uniform sampler2D _m_u_texture;"));
        assert!(fs.contains("_m_texture2D(_m_u_texture, texcoord) * color * _m_FrontColor"));
        assert!(fs.contains("_m_out1 = _m_FragData[1];"));
        assert!(fs.contains("if (!(_m_FragData[0].a > 0.1)) discard;"));
    }

    /// An image keeps its memory qualifiers and takes its `image.*`
    /// format where it names none.
    #[test]
    fn images_keep_their_words_and_take_their_format() {
        let c = Shader::analyze(
            Stage::Compute,
            "layout(local_size_x = 8) in;\nwriteonly uniform image3D floodfill_img;\nlayout(r8ui) uniform readonly uimage3D voxel_img;\nvoid main() { imageStore(floodfill_img, ivec3(0), vec4(imageLoad(voxel_img, ivec3(0)))); }\n",
            Some("430"),
        )
        .unwrap();
        let interface = Interface::build([&c]).unwrap();
        let link = Link::new(&[&c]).unwrap();
        let formats = [("floodfill_img".to_owned(), "rgba16f")];
        let emit = Emit {
            prelude: "void _m_init() {}\n",
            alpha_test: None,
            sampler_set: 0,
            uniform_set: 1,
            texture: None,
            attachments: None,
            alpha_constant: false,
            image_formats: &formats,
        };
        let cs = c.emit(&interface, &link, &emit).unwrap();
        assert!(cs.contains(
            "layout(set = 0, binding = 0, rgba16f) uniform writeonly image3D floodfill_img;"
        ));
        assert!(
            cs.contains("layout(set = 0, binding = 1, r8ui) uniform readonly uimage3D voxel_img;")
        );
    }

    /// A full-screen pass reading `gl_Fog` gets the frame's fog to fill it
    /// with, and compiles.
    #[test]
    fn a_full_screen_pass_reads_the_frames_fog() {
        let f = Shader::analyze(
            Stage::Fragment,
            "void main() { gl_FragData[0] = vec4(gl_Fog.color.rgb, gl_Fog.end); }\n",
            Some("120"),
        )
        .unwrap();
        let names: Vec<&str> = f.uniforms.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(names, ["_m_fogColor", "_m_fogStart", "_m_fogEnd"]);
        let interface = Interface::build([&f]).unwrap();
        let link = Link::new(&[&f]).unwrap();
        let prelude = super::super::prelude::fullscreen_fragment(true);
        let emit = Emit {
            prelude: &prelude,
            alpha_test: None,
            sampler_set: 0,
            uniform_set: 1,
            texture: None,
            attachments: None,
            alpha_constant: false,
            image_formats: &[],
        };
        let fs = f.emit(&interface, &link, &emit).unwrap();
        crate::compile::compile("fog.fsh", Stage::Fragment, &fs).unwrap();
    }

    /// GLSL 4.00 compatibility code naming its atlas `texture` still calls
    /// the function `texture`.
    #[test]
    fn a_sampler_named_texture_in_new_code_is_renamed_where_not_called() {
        let code = "uniform sampler2D texture;\nin vec2 uv;\n\
                    void main() { gl_FragData[0] = texture(texture, uv) + texture2D(texture, uv); }\n";
        let f = Shader::analyze(Stage::Fragment, code, Some("400 compatibility")).unwrap();
        assert_eq!(
            f.samplers,
            [("sampler2D".to_owned(), "_m_u_texture".to_owned())]
        );
        assert!(f.uses("texture"), "the call stays");
    }

    /// GLSL 1.20 code: the names later versions took that it declares are
    /// renamed; what an extension makes a keyword, and words it uses as
    /// words (a lenient driver's `switch`), stay.
    #[test]
    fn old_code_keeps_its_names_and_its_extensions_words() {
        let code = "#extension GL_EXT_gpu_shader4 : enable\nflat varying vec3 normal;\n\
                    uniform float filter;\nfloat round(float x) { return floor(x + 0.5); }\n\
                    void main() { float sample = round(filter); int i = 0;\n\
                    switch (i) { default: break; }\n gl_FragData[0] = vec4(sample, normal); }\n";
        let f = Shader::analyze(Stage::Fragment, code, Some("120")).unwrap();
        assert!(f.varyings.iter().any(|v| v.name == "normal" && v.flat));
        assert!(f.uniforms.iter().any(|u| u.name == "_m_u_filter"));
        for name in ["_m_u_round", "_m_u_sample", "switch", "default"] {
            assert!(f.uses(name), "{name}");
        }
        assert!(!f.uses("sample") && !f.uses("round"));
    }
}
