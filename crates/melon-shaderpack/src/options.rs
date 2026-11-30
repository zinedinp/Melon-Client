//! A pack's options, as its shader files declare them:
//!
//! - `#define NAME VALUE // [A B C] comment`: a value option;
//! - `#define NAME` or `//#define NAME`: a toggle (on, off), counted only
//!   if some file tests it (`#ifdef NAME`, `#ifndef NAME`, `defined NAME`);
//! - `const int NAME = VALUE; // [A B C]` (int, float) and
//!   `const bool NAME = true;`: a constant option.
//!
//! Choices are applied by rewriting those lines, and saved as
//! `NAME=value` lines (the `shaderpacks/<pack>.txt` file).

use rustc_hash::{FxHashMap, FxHashSet};

use crate::source::PackSource;

/// What kind of option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// On or off (`true`, `false`).
    Toggle,
    /// One of `values` in a `#define`.
    Value { values: Vec<String> },
    /// One of `values` in a `const` of type `ty` (`int`, `float`, `bool`).
    Const { ty: String, values: Vec<String> },
}

/// One option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderOption {
    pub name: String,
    /// The value the files have (`true`/`false` for a toggle).
    pub default: String,
    pub kind: Kind,
    /// The text after its values, if any.
    pub comment: Option<String>,
}

impl ShaderOption {
    /// The values to pick from.
    pub fn values(&self) -> Vec<String> {
        match &self.kind {
            Kind::Toggle => vec!["true".into(), "false".into()],
            Kind::Value { values } | Kind::Const { values, .. } => values.clone(),
        }
    }
}

/// Every option of a pack, in the order first declared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    list: Vec<ShaderOption>,
    by_name: FxHashMap<String, usize>,
}

/// The chosen values, by option name (missing ones keep their default).
pub type Values = FxHashMap<String, String>;

impl Options {
    pub fn iter(&self) -> impl Iterator<Item = &ShaderOption> {
        self.list.iter()
    }

    pub fn get(&self, name: &str) -> Option<&ShaderOption> {
        self.by_name.get(name).map(|&at| &self.list[at])
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// `name`'s value under `values`: the chosen one, else its default.
    pub fn value<'a>(&'a self, name: &str, values: &'a Values) -> Option<&'a str> {
        let option = self.get(name)?;
        Some(
            values
                .get(name)
                .map_or(option.default.as_str(), String::as_str),
        )
    }

    fn add(&mut self, option: ShaderOption) {
        if !self.by_name.contains_key(&option.name) {
            self.by_name.insert(option.name.clone(), self.list.len());
            self.list.push(option);
        }
    }

    /// Scans `files` (name, text) for options.
    pub fn scan(files: &[(String, String)]) -> Self {
        let tested = tested_names(files);
        let mut options = Self::default();
        for (_, text) in files {
            for line in code_lines(text) {
                if let Some(option) = parse_line(line, &tested) {
                    options.add(option);
                }
            }
        }
        options
    }

    /// Scans every shader file of `source` and the files they include.
    pub fn scan_pack(source: &PackSource) -> Self {
        Self::scan(&shader_files(source))
    }

    /// `text` with `values` written into its option lines.
    pub fn apply(&self, text: &str, values: &Values) -> String {
        let mut out = String::with_capacity(text.len() + 64);
        let mut in_comment = false;
        for line in text.split_inclusive('\n') {
            let (body, end) = match line.strip_suffix('\n') {
                Some(body) => (body, "\n"),
                None => (line, ""),
            };
            let was_comment = in_comment;
            in_comment = ends_in_comment(body, in_comment);
            let rewritten = (!was_comment).then(|| self.rewrite(body, values)).flatten();
            out.push_str(rewritten.as_deref().unwrap_or(body));
            out.push_str(end);
        }
        out
    }

    /// `line` with its option's chosen value, if it declares one that changed.
    fn rewrite(&self, line: &str, values: &Values) -> Option<String> {
        let parsed = Declaration::parse(line)?;
        let option = self.get(parsed.name)?;
        let chosen = values.get(parsed.name)?;
        match (&option.kind, parsed.form) {
            (
                Kind::Toggle,
                Form::Define {
                    value: None,
                    commented,
                    indent,
                },
            ) => {
                let on = chosen == "true";
                if on == !commented {
                    return None;
                }
                let rest = line[indent..].trim_start_matches('/').trim_start();
                let lead = &line[..indent];
                Some(if on {
                    format!("{lead}{rest}")
                } else {
                    format!("{lead}//{rest}")
                })
            }
            (
                Kind::Value { .. },
                Form::Define {
                    value: Some(span),
                    commented: false,
                    ..
                },
            )
            | (Kind::Const { .. }, Form::Const { value: span }) => {
                Some(format!("{}{chosen}{}", &line[..span.0], &line[span.1..]))
            }
            _ => None,
        }
    }

    /// The macros the options define under `values`: value options and
    /// toggles that are on (constants aren't macros).
    pub fn defines(&self, values: &Values) -> Vec<(String, String)> {
        self.list
            .iter()
            .filter_map(|o| {
                let value = values.get(&o.name).unwrap_or(&o.default);
                match o.kind {
                    Kind::Toggle => (value == "true").then(|| (o.name.clone(), String::new())),
                    Kind::Value { .. } => Some((o.name.clone(), value.clone())),
                    Kind::Const { .. } => None,
                }
            })
            .collect()
    }
}

/// Reads `NAME=value` lines (`#` comments).
pub fn read_values(text: &str) -> Values {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

/// Writes the values that differ from the defaults, sorted.
pub fn write_values(options: &Options, values: &Values) -> String {
    let mut lines: Vec<String> = values
        .iter()
        .filter(|(name, value)| options.get(name).is_none_or(|o| &o.default != *value))
        .map(|(name, value)| format!("{name}={value}\n"))
        .collect();
    lines.sort();
    lines.concat()
}

/// The shader files of a pack (any `.vsh .fsh .gsh .csh .tcs .tes .glsl`)
/// and whatever they include, each read once.
pub fn shader_files(source: &PackSource) -> Vec<(String, String)> {
    const EXTENSIONS: [&str; 8] = [
        ".vsh", ".fsh", ".gsh", ".csh", ".tcs", ".tes", ".glsl", ".inc",
    ];
    let mut queue: Vec<String> = source
        .names()
        .into_iter()
        .filter(|n| n.starts_with("shaders/") && EXTENSIONS.iter().any(|e| n.ends_with(e)))
        .collect();
    let mut seen: FxHashSet<String> = queue.iter().cloned().collect();
    let mut out = Vec::new();
    while let Some(name) = queue.pop() {
        let Some(text) = source.read_text(&name) else {
            continue;
        };
        for include in text.lines().filter_map(include_target) {
            let path = crate::glsl::preprocess::resolve_include(&name, include);
            if seen.insert(path.clone()) {
                queue.push(path);
            }
        }
        out.push((name, text));
    }
    out.sort();
    out
}

/// `#include "x"`'s file name.
fn include_target(line: &str) -> Option<&str> {
    let rest = line
        .trim_start()
        .strip_prefix('#')?
        .trim_start()
        .strip_prefix("include")?;
    let rest = rest.trim_start().strip_prefix('"')?;
    rest.split_once('"').map(|(name, _)| name)
}

/// The names some file tests: `#ifdef`, `#ifndef`, `defined`.
fn tested_names(files: &[(String, String)]) -> FxHashSet<String> {
    let mut out = FxHashSet::default();
    let ident = |s: &str| -> String {
        s.trim_start()
            .trim_start_matches('(')
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect()
    };
    for (_, text) in files {
        for line in text.lines() {
            let t = line.trim_start();
            let Some(directive) = t.strip_prefix('#') else {
                continue;
            };
            let directive = directive.trim_start();
            if let Some(rest) = directive
                .strip_prefix("ifdef")
                .or_else(|| directive.strip_prefix("ifndef"))
            {
                out.insert(ident(rest));
            }
            let mut rest = directive;
            while let Some(at) = rest.find("defined") {
                rest = &rest[at + "defined".len()..];
                out.insert(ident(rest));
            }
        }
    }
    out.remove("");
    out
}

/// The lines of `text` outside block comments.
fn code_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut in_comment = false;
    text.lines().filter(move |line| {
        let was = in_comment;
        in_comment = ends_in_comment(line, in_comment);
        !was
    })
}

/// Whether a block comment is open after `line`, given whether one was before.
fn ends_in_comment(line: &str, mut open: bool) -> bool {
    let bytes = line.as_bytes();
    let mut at = 0;
    while at + 1 < bytes.len() {
        let pair = (bytes[at], bytes[at + 1]);
        if open {
            if pair == (b'*', b'/') {
                open = false;
                at += 2;
                continue;
            }
        } else if pair == (b'/', b'/') {
            break;
        } else if pair == (b'/', b'*') {
            open = true;
            at += 2;
            continue;
        }
        at += 1;
    }
    open
}

/// How an option line reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// `#define`: its value's span in the line, whether it is commented
    /// out, and where the `//` or `#` starts.
    Define {
        value: Option<(usize, usize)>,
        commented: bool,
        indent: usize,
    },
    /// `const`: its value's span.
    Const { value: (usize, usize) },
}

/// One declaration line taken apart.
struct Declaration<'a> {
    name: &'a str,
    form: Form,
    /// The trailing `//` comment, without the slashes.
    comment: Option<&'a str>,
    ty: Option<&'a str>,
}

impl<'a> Declaration<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let indent = line.len() - line.trim_start().len();
        let mut rest = &line[indent..];
        let commented = rest.starts_with("//");
        if commented {
            rest = rest.trim_start_matches('/').trim_start();
        }
        if let Some(after) = rest.strip_prefix('#') {
            let after = after.trim_start().strip_prefix("define")?;
            if !after.starts_with([' ', '\t']) {
                return None;
            }
            let after = after.trim_start();
            let name_len = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            let name = &after[..name_len];
            if name.is_empty() {
                return None;
            }
            let tail = &after[name_len..];
            let (body, comment) = split_comment(tail);
            let value = body.trim();
            let value = if value.is_empty() {
                None
            } else {
                let start = offset(line, value);
                Some((start, start + value.len()))
            };
            return Some(Self {
                name,
                form: Form::Define {
                    value,
                    commented,
                    indent,
                },
                comment,
                ty: None,
            });
        }
        if commented {
            return None;
        }
        let after = rest.strip_prefix("const")?.trim_start();
        let (ty, after) = after.split_once(char::is_whitespace)?;
        if !matches!(ty, "int" | "float" | "bool") {
            return None;
        }
        let (name, after) = after.trim_start().split_once('=')?;
        let name = name.trim();
        let (value, tail) = after.split_once(';')?;
        let value = value.trim();
        let start = offset(line, value);
        Some(Self {
            name,
            form: Form::Const {
                value: (start, start + value.len()),
            },
            comment: split_comment(tail).1,
            ty: Some(ty),
        })
    }
}

/// Where `part`, a slice of `line`, starts in it.
fn offset(line: &str, part: &str) -> usize {
    part.as_ptr() as usize - line.as_ptr() as usize
}

/// `text` before and after its `//`.
fn split_comment(text: &str) -> (&str, Option<&str>) {
    match text.find("//") {
        Some(at) => (&text[..at], Some(text[at + 2..].trim())),
        None => (text, None),
    }
}

/// `[A B C] rest`'s values and the rest.
fn values_list(comment: &str) -> Option<(Vec<String>, Option<String>)> {
    let inner = comment.strip_prefix('[')?;
    let (list, rest) = inner.split_once(']')?;
    let values = list
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let rest = rest.trim();
    Some((values, (!rest.is_empty()).then(|| rest.to_owned())))
}

/// The option `line` declares, if any.
fn parse_line(line: &str, tested: &FxHashSet<String>) -> Option<ShaderOption> {
    let decl = Declaration::parse(line)?;
    let name = decl.name.to_owned();
    match decl.form {
        Form::Define {
            value: Some(span),
            commented: false,
            ..
        } => {
            let (values, comment) = values_list(decl.comment?)?;
            Some(ShaderOption {
                name,
                default: line[span.0..span.1].to_owned(),
                kind: Kind::Value { values },
                comment,
            })
        }
        Form::Define {
            value: None,
            commented,
            ..
        } if tested.contains(decl.name) => Some(ShaderOption {
            name,
            default: (!commented).to_string(),
            kind: Kind::Toggle,
            comment: decl.comment.map(str::to_owned),
        }),
        Form::Const { value: span } => {
            let ty = decl.ty?.to_owned();
            let default = line[span.0..span.1].to_owned();
            let (values, comment) = match decl.comment.and_then(values_list) {
                Some(found) => found,
                None if ty == "bool" => (
                    vec!["true".into(), "false".into()],
                    decl.comment.map(str::to_owned),
                ),
                None => return None,
            };
            Some(ShaderOption {
                name,
                default,
                kind: Kind::Const { ty, values },
                comment,
            })
        }
        Form::Define { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(text: &str) -> Vec<(String, String)> {
        vec![("shaders/a.fsh".to_owned(), text.to_owned())]
    }

    const SOURCE: &str = "\
#define Shadows
//#define Volumetric_Lighting // light shafts
#define Untested
#define Clouds 1 //[0 1 2 3] cloud style
#define NOT_AN_OPTION 4 // no list
const int shadowMapResolution = 3072; //[1024 2048 3072]
const bool shadowHardwareFiltering = true;
/*
const int colortex1Format = RGB8;
#define InComment 1 //[1 2]
*/
#ifdef Shadows
#endif
#if defined(Volumetric_Lighting) || defined Untested
#endif
";

    #[test]
    fn options_are_found_as_the_format_says() {
        let options = Options::scan(&files(SOURCE));
        let names: Vec<_> = options
            .iter()
            .map(|o| (o.name.as_str(), o.default.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("Shadows", "true"),
                ("Volumetric_Lighting", "false"),
                ("Untested", "true"),
                ("Clouds", "1"),
                ("shadowMapResolution", "3072"),
                ("shadowHardwareFiltering", "true"),
            ]
        );
        let clouds = options.get("Clouds").unwrap();
        assert_eq!(clouds.values(), ["0", "1", "2", "3"]);
        assert_eq!(clouds.comment.as_deref(), Some("cloud style"));
        assert_eq!(
            options
                .get("Volumetric_Lighting")
                .unwrap()
                .comment
                .as_deref(),
            Some("light shafts")
        );
    }

    #[test]
    fn a_toggle_needs_a_test() {
        let options = Options::scan(&files("#define Lonely\n"));
        assert!(options.is_empty());
    }

    #[test]
    fn choices_rewrite_the_lines() {
        let options = Options::scan(&files(SOURCE));
        let values: Values = [
            ("Shadows", "false"),
            ("Volumetric_Lighting", "true"),
            ("Clouds", "3"),
            ("shadowMapResolution", "1024"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let out = options.apply(SOURCE, &values);
        assert!(
            out.starts_with("//#define Shadows\n#define Volumetric_Lighting // light shafts\n")
        );
        assert!(out.contains("#define Clouds 3 //[0 1 2 3] cloud style\n"));
        assert!(out.contains("const int shadowMapResolution = 1024; //[1024 2048 3072]\n"));
        assert!(
            out.contains("#define InComment 1 //[1 2]\n"),
            "comments stay as they are"
        );
        let defines = options.defines(&values);
        assert!(defines.contains(&("Volumetric_Lighting".into(), String::new())));
        assert!(defines.contains(&("Clouds".into(), "3".into())));
        assert!(!defines.iter().any(|(n, _)| n == "Shadows"));
    }

    #[test]
    fn values_round_trip_without_defaults() {
        let options = Options::scan(&files(SOURCE));
        let mut values = read_values("# saved\nClouds=2\nShadows = true\n");
        assert_eq!(values.get("Clouds").map(String::as_str), Some("2"));
        values.insert("Untested".into(), "false".into());
        assert_eq!(
            write_values(&options, &values),
            "Clouds=2\nUntested=false\n"
        );
    }
}
