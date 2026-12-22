//! A preprocessed shader's top level taken apart: directive lines,
//! declarations (to `;`) and function definitions (to their `}`), and
//! declarations read into qualifiers, type and declared names.

use crate::glsl::lexer::{Kind, Token, render};

/// One top-level piece.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// A `#line` (or other directive) line, newline included.
    Directive(Vec<Token>),
    /// Everything to a top-level `;`.
    Declaration(Vec<Token>),
    /// A function definition, to its closing `}`.
    Function(Vec<Token>),
    /// Blanks, newlines, or a stray `;`.
    Other(Vec<Token>),
}

impl Item {
    #[must_use]
    pub fn tokens(&self) -> &[Token] {
        match self {
            Self::Directive(t) | Self::Declaration(t) | Self::Function(t) | Self::Other(t) => t,
        }
    }
}

/// Splits `tokens` into top-level items.
#[must_use]
pub fn items(tokens: &[Token]) -> Vec<Item> {
    let mut out = Vec::new();
    let mut current: Vec<Token> = Vec::new();
    let mut depth = 0i32;
    let mut line_start = true;
    let mut i = 0;
    while i < tokens.len() {
        let t = &tokens[i];
        if line_start
            && depth == 0
            && t.is("#")
            && current
                .iter()
                .all(|t| t.is_blank() || t.kind == Kind::Newline)
        {
            if !current.is_empty() {
                out.push(Item::Other(std::mem::take(&mut current)));
            }
            let mut line = Vec::new();
            while i < tokens.len() {
                line.push(tokens[i].clone());
                i += 1;
                if line.last().is_some_and(|t| t.kind == Kind::Newline) {
                    break;
                }
            }
            out.push(Item::Directive(line));
            continue;
        }
        if t.kind == Kind::Newline {
            line_start = true;
        } else if !t.is_blank() {
            line_start = false;
        }
        current.push(t.clone());
        i += 1;
        if t.is("{") || t.is("(") || t.is("[") {
            depth += 1;
        } else if t.is("}") || t.is(")") || t.is("]") {
            depth -= 1;
            if depth == 0 && t.is("}") && is_function(&current) {
                out.push(Item::Function(std::mem::take(&mut current)));
            }
        } else if depth == 0 && t.is(";") {
            let item = std::mem::take(&mut current);
            if item
                .iter()
                .filter(|t| !t.is_blank() && t.kind != Kind::Newline)
                .count()
                > 1
            {
                out.push(Item::Declaration(item));
            } else {
                out.push(Item::Other(item));
            }
        }
    }
    if !current.is_empty() {
        out.push(Item::Other(current));
    }
    out
}

/// Whether `tokens` (ending in `}`) are a function: a `)` right before
/// its first `{`.
fn is_function(tokens: &[Token]) -> bool {
    let Some(open) = tokens.iter().position(|t| t.is("{")) else {
        return false;
    };
    tokens[..open]
        .iter()
        .rev()
        .find(|t| !t.is_blank() && t.kind != Kind::Newline)
        .is_some_and(|t| t.is(")"))
}

/// The words that qualify a declaration.
const QUALIFIERS: [&str; 22] = [
    "uniform",
    "attribute",
    "varying",
    "in",
    "out",
    "inout",
    "const",
    "flat",
    "smooth",
    "noperspective",
    "centroid",
    "invariant",
    "highp",
    "mediump",
    "lowp",
    "buffer",
    "shared",
    // An image's memory qualifiers.
    "writeonly",
    "readonly",
    "coherent",
    "volatile",
    "restrict",
];

/// One declared name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Var {
    pub name: String,
    /// What is between its `[]`, if it is an array.
    pub array: Option<String>,
    /// Its initializer's tokens.
    pub init: Option<Vec<Token>>,
}

/// A declaration read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decl {
    pub qualifiers: Vec<String>,
    /// `layout(...)`'s inside.
    pub layout: Option<String>,
    /// Empty for `invariant gl_Position;`.
    pub ty: String,
    pub vars: Vec<Var>,
}

impl Decl {
    pub(crate) fn has(&self, qualifier: &str) -> bool {
        self.qualifiers.iter().any(|q| q == qualifier)
    }

    /// Reads a declaration item; `None` for a struct or block declaration
    /// or anything else this doesn't take apart.
    pub(crate) fn parse(tokens: &[Token]) -> Option<Self> {
        let words: Vec<&Token> = tokens
            .iter()
            .filter(|t| !t.is_blank() && t.kind != Kind::Newline)
            .collect();
        if words.iter().any(|t| t.is("{")) {
            return None;
        }
        let mut at = 0;
        let mut qualifiers = Vec::new();
        let mut layout = None;
        while let Some(t) = words.get(at) {
            if t.kind == Kind::Ident
                && t.text == "layout"
                && words.get(at + 1).is_some_and(|t| t.is("("))
            {
                let close = (at + 2..words.len()).find(|&i| words[i].is(")"))?;
                layout = Some(
                    words[at + 2..close]
                        .iter()
                        .map(|t| t.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                at = close + 1;
            } else if t.kind == Kind::Ident && QUALIFIERS.contains(&t.text.as_str()) {
                qualifiers.push(t.text.clone());
                at += 1;
            } else {
                break;
            }
        }
        let first = words.get(at)?;
        if first.kind != Kind::Ident || first.text == "struct" {
            return None;
        }
        // `invariant gl_Position;`: a name and no type.
        let ty = if words.get(at + 1).is_some_and(|t| t.is(";")) {
            String::new()
        } else {
            at += 1;
            first.text.clone()
        };
        let mut vars = Vec::new();
        loop {
            let name = words.get(at)?;
            if name.kind != Kind::Ident {
                return None;
            }
            at += 1;
            let mut var = Var {
                name: name.text.clone(),
                array: None,
                init: None,
            };
            if words.get(at).is_some_and(|t| t.is("[")) {
                let close = matching(&words, at)?;
                var.array = Some(
                    words[at + 1..close]
                        .iter()
                        .map(|t| t.text.as_str())
                        .collect(),
                );
                at = close + 1;
            }
            if words.get(at).is_some_and(|t| t.is("=")) {
                let start = at + 1;
                let mut depth = 0;
                at = start;
                while let Some(t) = words.get(at) {
                    if t.is("(") || t.is("[") || t.is("{") {
                        depth += 1;
                    } else if t.is(")") || t.is("]") || t.is("}") {
                        depth -= 1;
                    } else if depth == 0 && (t.is(",") || t.is(";")) {
                        break;
                    }
                    at += 1;
                }
                var.init = Some(words[start..at].iter().map(|t| (*t).clone()).collect());
            }
            vars.push(var);
            match words.get(at) {
                Some(t) if t.is(",") => at += 1,
                Some(t) if t.is(";") => break,
                _ => return None,
            }
        }
        Some(Self {
            qualifiers,
            layout,
            ty,
            vars,
        })
    }
}

/// The index of the bracket closing the one at `open`.
fn matching(words: &[&Token], open: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, t) in words.iter().enumerate().skip(open) {
        if t.is("[") || t.is("(") {
            depth += 1;
        } else if t.is("]") || t.is(")") {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// A function item's name.
pub(crate) fn function_name(tokens: &[Token]) -> Option<&str> {
    let open = tokens.iter().position(|t| t.is("("))?;
    tokens[..open]
        .iter()
        .rev()
        .find(|t| t.kind == Kind::Ident)
        .map(|t| t.text.as_str())
}

/// Text of the tokens, as written.
#[must_use]
pub fn text(tokens: &[Token]) -> String {
    render(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::lexer::tokenize;

    #[test]
    fn items_split_at_the_top_level() {
        let code = "#line 1 \"a\"\nuniform float a, b = 2.0;\nstruct S { float x; };\nvec4 f(vec2 p) { if (p.x > 0.) { return vec4(1); } return vec4(0); }\nvoid main() {}\n";
        let items = items(&tokenize(code));
        let kinds: Vec<&str> = items
            .iter()
            .filter(|i| !matches!(i, Item::Other(_)))
            .map(|i| match i {
                Item::Directive(_) => "directive",
                Item::Declaration(_) => "declaration",
                Item::Function(_) => "function",
                Item::Other(_) => "other",
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "directive",
                "declaration",
                "declaration",
                "function",
                "function"
            ]
        );
        let funcs: Vec<_> = items
            .iter()
            .filter_map(|i| match i {
                Item::Function(t) => function_name(t),
                _ => None,
            })
            .collect();
        assert_eq!(funcs, ["f", "main"]);
    }

    #[test]
    fn declarations_read_qualifiers_types_and_names() {
        let tokens = tokenize("flat varying vec2 uv[4], lm;");
        let decl = Decl::parse(&tokens).unwrap();
        assert_eq!(decl.qualifiers, ["flat", "varying"]);
        assert_eq!(decl.ty, "vec2");
        assert_eq!(decl.vars[0].array.as_deref(), Some("4"));
        assert_eq!(decl.vars[1].name, "lm");
        let init =
            Decl::parse(&tokenize("const vec3 c = vec3(1.0, 2.0, f(3, 4)), d = c;")).unwrap();
        assert_eq!(init.vars.len(), 2);
        assert_eq!(
            text(init.vars[0].init.as_ref().unwrap()),
            "vec3(1.0,2.0,f(3,4))"
        );
        let inv = Decl::parse(&tokenize("invariant gl_Position;")).unwrap();
        assert_eq!(
            (inv.ty.as_str(), inv.vars[0].name.as_str()),
            ("", "gl_Position")
        );
        let layout = Decl::parse(&tokenize("layout(location = 2) out vec4 color;")).unwrap();
        assert_eq!(layout.layout.as_deref(), Some("location = 2"));
        assert!(Decl::parse(&tokenize("struct S { float x; };")).is_none());
    }
}
