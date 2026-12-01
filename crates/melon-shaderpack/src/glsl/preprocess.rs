//! The GLSL preprocessor (GLSL 4.60 §3.3): macros, conditionals and the
//! packs' `#include`. Its output is plain GLSL with `#line` marks (the
//! `GL_GOOGLE_cpp_style_line_directive` form, file names quoted) so
//! compile errors point into the pack's files; comments in active code
//! stay, as packs keep directives (`/* RENDERTARGETS: 0,1 */`) in them.

use anyhow::{Context as _, bail};
use rustc_hash::FxHashMap;
use std::fmt::Write as _;

use super::lexer::{Kind, Token, render, tokenize};

/// How deep includes may nest.
const MAX_DEPTH: usize = 32;

/// One macro.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Macro {
    /// `Some` for a function-like macro.
    params: Option<Vec<String>>,
    body: Vec<Token>,
}

/// The macros in force.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Defines(FxHashMap<String, Macro>);

impl Defines {
    /// `#define name value`.
    pub fn set(&mut self, name: &str, value: &str) {
        let body = tokenize(value)
            .into_iter()
            .filter(|t| t.kind != Kind::Newline)
            .collect();
        self.0.insert(
            name.to_owned(),
            Macro {
                params: None,
                body: trim(body),
            },
        );
    }

    /// `#define name` with no value.
    pub fn flag(&mut self, name: &str) {
        self.set(name, "");
    }

    pub fn remove(&mut self, name: &str) {
        self.0.remove(name);
    }

    pub(crate) fn is_defined(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// An object-like macro's value as text.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<String> {
        let m = self.0.get(name)?;
        m.params.is_none().then(|| render(&m.body))
    }
}

/// A preprocessed file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// The code, without `#version` and `#extension`.
    pub code: String,
    /// What followed `#version` (`120`, `330 compatibility`).
    pub version: Option<String>,
    /// What followed each `#extension`.
    pub extensions: Vec<String>,
    /// Every file read, the first one first.
    pub files: Vec<String>,
    /// The macros in force at the end.
    pub defines: Defines,
}

/// Reads a pack file by its name below the pack root (`shaders/lib/a.glsl`).
pub type Read<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Preprocesses `file` (a name below the pack root) with `defines` set.
pub(crate) fn preprocess(
    file: &str,
    source: &str,
    defines: &Defines,
    read: Read<'_>,
) -> anyhow::Result<Output> {
    run(file, source, defines, read, true)
}

/// Only the conditionals and definitions, the text left unexpanded: for
/// properties files, whose values name options the macros would replace.
pub(crate) fn preprocess_conditions(
    file: &str,
    source: &str,
    defines: &Defines,
) -> anyhow::Result<Output> {
    run(file, source, defines, &|_| None, false)
}

fn run(
    file: &str,
    source: &str,
    defines: &Defines,
    read: Read<'_>,
    expand_text: bool,
) -> anyhow::Result<Output> {
    let mut state = State {
        expand_text,
        defines: defines.clone(),
        read,
        out: String::new(),
        out_file: String::new(),
        out_line: 0,
        version: None,
        extensions: Vec::new(),
        files: vec![file.to_owned()],
        depth: 0,
    };
    state.run(file, source)?;
    Ok(Output {
        code: state.out,
        version: state.version,
        extensions: state.extensions,
        files: state.files,
        defines: state.defines,
    })
}

/// `#include "name"` from `file`: `/x` is below `shaders/`, others beside `file`.
pub(crate) fn resolve_include(file: &str, name: &str) -> String {
    if let Some(rooted) = name.strip_prefix('/') {
        return format!("shaders/{rooted}");
    }
    let dir = file.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// Where an `#if` level is in its branches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Branch {
    /// No branch taken yet.
    Waiting,
    /// In the branch taken.
    Active,
    /// Past the branch taken.
    Done,
}

/// One `#if` level.
#[derive(Clone, Copy, Debug)]
struct Cond {
    /// Whether the level around it is active.
    outer: bool,
    branch: Branch,
    after_else: bool,
}

impl Cond {
    /// An `#if` whose condition is `value`, inside a level that is `outer`.
    fn new(outer: bool, value: bool) -> Self {
        Self {
            outer,
            branch: if value {
                Branch::Active
            } else {
                Branch::Waiting
            },
            after_else: false,
        }
    }

    fn active(self) -> bool {
        self.branch == Branch::Active
    }

    /// Whether an `#elif` here may still be taken.
    fn waiting(self) -> bool {
        self.outer && self.branch == Branch::Waiting && !self.after_else
    }

    /// An `#elif` whose condition is `value`.
    fn elif(&mut self, value: bool) {
        self.branch = match (self.branch, value) {
            (Branch::Waiting, true) => Branch::Active,
            (Branch::Waiting, false) => Branch::Waiting,
            _ => Branch::Done,
        };
    }

    /// The `#else`: taken when nothing was.
    fn enter_else(&mut self) {
        self.branch = if self.outer && self.branch == Branch::Waiting {
            Branch::Active
        } else {
            Branch::Done
        };
        self.after_else = true;
    }
}

struct State<'a> {
    /// Whether macros expand outside directives.
    expand_text: bool,
    defines: Defines,
    read: Read<'a>,
    out: String,
    out_file: String,
    /// The source line the next output line stands for.
    out_line: u32,
    version: Option<String>,
    extensions: Vec<String>,
    files: Vec<String>,
    depth: usize,
}

impl State<'_> {
    fn run(&mut self, file: &str, source: &str) -> anyhow::Result<()> {
        let tokens = tokenize(source);
        let mut conds: Vec<Cond> = Vec::new();
        for line in tokens.split(|t| t.kind == Kind::Newline) {
            let active = conds.last().is_none_or(|c| c.active());
            let Some(first) = line.iter().position(|t| !t.is_blank()) else {
                // A line of comments only: kept where active, packs'
                // directives live in comments.
                if active && let Some(comment) = line.iter().find(|t| t.kind == Kind::Comment) {
                    self.emit(file, comment.line, render(line).trim());
                }
                continue;
            };
            let number = line[first].line;
            if !line[first].is("#") {
                if active {
                    let code = if self.expand_text {
                        render(&self.expand(line, &mut Vec::new(), number))
                    } else {
                        render(line)
                    };
                    self.emit(file, number, &code);
                }
                continue;
            }
            let rest = &line[first + 1..];
            let at = rest.iter().position(|t| !t.is_blank());
            let name = at.map_or("", |at| rest[at].text.as_str());
            let args = at.map_or(&[][..], |at| &rest[at + 1..]);
            let place = || format!("{file}:{number}");
            match name {
                "if" | "ifdef" | "ifndef" => {
                    let value = active
                        && match name {
                            "if" => self.eval(args, number).with_context(place)?,
                            "ifdef" => self.defines.is_defined(&first_ident(args)),
                            _ => !self.defines.is_defined(&first_ident(args)),
                        };
                    conds.push(Cond::new(active, value));
                }
                "elif" => {
                    let Some(cond) = conds.last().copied() else {
                        bail!("{}: #elif without #if", place());
                    };
                    let value = cond.waiting() && self.eval(args, number).with_context(place)?;
                    if let Some(last) = conds.last_mut() {
                        last.elif(value);
                    }
                }
                "else" => {
                    let Some(cond) = conds.last_mut() else {
                        bail!("{}: #else without #if", place());
                    };
                    cond.enter_else();
                }
                "endif" => {
                    if conds.pop().is_none() {
                        bail!("{}: #endif without #if", place());
                    }
                }
                _ if !active => {}
                "define" => self.define(args).with_context(place)?,
                "undef" => self.defines.remove(&first_ident(args)),
                "include" => self.include(file, args, &place())?,
                "version" => {
                    if self.version.is_none() {
                        self.version = Some(render(args).trim().to_owned());
                    }
                }
                "extension" => self.extensions.push(render(args).trim().to_owned()),
                "error" => bail!("{}: #error {}", place(), render(args).trim()),
                _ => {}
            }
        }
        if !conds.is_empty() {
            bail!("{file}: #if without #endif");
        }
        Ok(())
    }

    /// `#include` in `file` (at `place`): the file `args` names, run in place.
    fn include(&mut self, file: &str, args: &[Token], place: &str) -> anyhow::Result<()> {
        let Some(quoted) = args.iter().find(|t| t.kind == Kind::Str) else {
            bail!("{place}: #include without a file");
        };
        let name = quoted.text.trim_matches('"');
        let path = resolve_include(file, name);
        if self.depth >= MAX_DEPTH {
            bail!("{place}: includes nest deeper than {MAX_DEPTH}");
        }
        let Some(text) = (self.read)(&path) else {
            bail!("{place}: can't include {path}");
        };
        if !self.files.contains(&path) {
            self.files.push(path.clone());
        }
        self.depth += 1;
        self.run(&path, &text)?;
        self.depth -= 1;
        Ok(())
    }

    /// Writes one line of `text` from `file`'s line `number`.
    fn emit(&mut self, file: &str, number: u32, text: &str) {
        if file != self.out_file || number != self.out_line {
            let gap = number.wrapping_sub(self.out_line);
            if file == self.out_file && number > self.out_line && gap <= 4 {
                for _ in 0..gap {
                    self.out.push('\n');
                }
            } else {
                let _ = writeln!(self.out, "#line {number} \"{file}\"");
            }
            file.clone_into(&mut self.out_file);
        }
        self.out.push_str(text);
        self.out.push('\n');
        let inner = u32::try_from(text.matches('\n').count()).unwrap_or(0);
        self.out_line = number + inner + 1;
    }

    fn define(&mut self, args: &[Token]) -> anyhow::Result<()> {
        let Some(at) = args.iter().position(|t| !t.is_blank()) else {
            bail!("#define without a name");
        };
        let name = &args[at];
        if name.kind != Kind::Ident {
            bail!("#define of {:?}", name.text);
        }
        let mut rest = &args[at + 1..];
        let params = if rest.first().is_some_and(|t| t.is("(")) {
            let close = rest
                .iter()
                .position(|t| t.is(")"))
                .ok_or_else(|| anyhow::anyhow!("#define {}( without )", name.text))?;
            let params = rest[1..close]
                .iter()
                .filter(|t| t.kind == Kind::Ident)
                .map(|t| t.text.clone())
                .collect();
            rest = &rest[close + 1..];
            Some(params)
        } else {
            None
        };
        let body = rest
            .iter()
            .map(|t| {
                if t.kind == Kind::Comment {
                    Token::new(Kind::Space, " ", t.line)
                } else {
                    t.clone()
                }
            })
            .collect();
        self.defines.0.insert(
            name.text.clone(),
            Macro {
                params,
                body: trim(body),
            },
        );
        Ok(())
    }

    /// `#if`'s expression: `defined` first, then macros, the rest 0.
    fn eval(&self, args: &[Token], line: u32) -> anyhow::Result<bool> {
        let mut resolved = Vec::new();
        let mut i = 0;
        while i < args.len() {
            let t = &args[i];
            if t.kind == Kind::Ident && t.text == "defined" {
                let mut j = i + 1;
                skip_blank(args, &mut j);
                let paren = args.get(j).is_some_and(|t| t.is("("));
                if paren {
                    j += 1;
                    skip_blank(args, &mut j);
                }
                let name = args.get(j).map_or("", |t| t.text.as_str());
                j += 1;
                if paren {
                    skip_blank(args, &mut j);
                    j += 1;
                }
                let value = if self.defines.is_defined(name) {
                    "1"
                } else {
                    "0"
                };
                resolved.push(Token::new(Kind::Number, value, t.line));
                i = j;
            } else {
                resolved.push(t.clone());
                i += 1;
            }
        }
        let expanded = self.expand(&resolved, &mut Vec::new(), line);
        let tokens: Vec<Token> = expanded.into_iter().filter(|t| !t.is_blank()).collect();
        let mut parser = crate::expr::IfParser::new(&tokens);
        let value = parser.parse()?;
        Ok(value != 0.0)
    }

    /// Expands the macros in `tokens`; `disabled` are those being expanded.
    fn expand(&self, tokens: &[Token], disabled: &mut Vec<String>, line: u32) -> Vec<Token> {
        let mut out = Vec::with_capacity(tokens.len());
        let mut i = 0;
        while i < tokens.len() {
            let t = &tokens[i];
            if t.kind != Kind::Ident || disabled.contains(&t.text) {
                out.push(t.clone());
                i += 1;
                continue;
            }
            if t.text == "__LINE__" {
                out.push(Token::new(Kind::Number, line.to_string(), t.line));
                i += 1;
                continue;
            }
            let Some(m) = self.defines.0.get(&t.text) else {
                out.push(t.clone());
                i += 1;
                continue;
            };
            let Some(params) = &m.params else {
                disabled.push(t.text.clone());
                out.extend(self.expand(&paste(&m.body), disabled, line));
                disabled.pop();
                i += 1;
                continue;
            };
            let mut j = i + 1;
            skip_blank(tokens, &mut j);
            let Some((args, end)) = tokens
                .get(j)
                .filter(|open| open.is("("))
                .and_then(|_| call_args(tokens, j))
            else {
                out.push(t.clone());
                i += 1;
                continue;
            };
            let args: Vec<Vec<Token>> =
                if params.is_empty() && args.iter().all(|a| a.iter().all(Token::is_blank)) {
                    Vec::new()
                } else {
                    args
                };
            let expanded: Vec<Vec<Token>> = args
                .iter()
                .map(|a| self.expand(a, disabled, line))
                .collect();
            let body = substitute(&m.body, params, &args, &expanded);
            disabled.push(t.text.clone());
            out.extend(self.expand(&paste(&body), disabled, line));
            disabled.pop();
            i = end + 1;
        }
        out
    }
}

fn skip_blank(tokens: &[Token], at: &mut usize) {
    while tokens.get(*at).is_some_and(Token::is_blank) {
        *at += 1;
    }
}

/// The first identifier's name (`#ifdef NAME`).
fn first_ident(tokens: &[Token]) -> String {
    tokens
        .iter()
        .find(|t| t.kind == Kind::Ident)
        .map_or_default(|t| t.text.clone())
}

/// Without blanks at either end.
fn trim(mut tokens: Vec<Token>) -> Vec<Token> {
    while tokens.last().is_some_and(Token::is_blank) {
        tokens.pop();
    }
    let lead = tokens.iter().take_while(|t| t.is_blank()).count();
    tokens.drain(..lead);
    tokens
}

/// A call's arguments from the `(` at `open`, and the index of its `)`.
fn call_args(tokens: &[Token], open: usize) -> Option<(Vec<Vec<Token>>, usize)> {
    let mut depth = 0;
    let mut args = vec![Vec::new()];
    for (at, t) in tokens.iter().enumerate().skip(open) {
        if t.is("(") {
            depth += 1;
            if depth == 1 {
                continue;
            }
        } else if t.is(")") {
            depth -= 1;
            if depth == 0 {
                return Some((args.into_iter().map(trim).collect(), at));
            }
        } else if t.is(",") && depth == 1 {
            args.push(Vec::new());
            continue;
        }
        args.last_mut().expect("never empty").push(t.clone());
    }
    None
}

/// The body with each parameter replaced: by the argument as written next
/// to `##`, by the expanded argument elsewhere.
fn substitute(
    body: &[Token],
    params: &[String],
    raw: &[Vec<Token>],
    expanded: &[Vec<Token>],
) -> Vec<Token> {
    let near_paste = |at: usize| {
        let before = body[..at].iter().rev().find(|t| !t.is_blank());
        let after = body[at + 1..].iter().find(|t| !t.is_blank());
        before.is_some_and(|t| t.is("##")) || after.is_some_and(|t| t.is("##"))
    };
    let mut out = Vec::new();
    for (at, t) in body.iter().enumerate() {
        let param = (t.kind == Kind::Ident)
            .then(|| params.iter().position(|p| *p == t.text))
            .flatten();
        match param {
            Some(p) => {
                let source = if near_paste(at) { raw } else { expanded };
                out.extend(source.get(p).cloned().unwrap_or_default());
            }
            None => out.push(t.clone()),
        }
    }
    out
}

/// Joins the tokens around each `##`.
fn paste(tokens: &[Token]) -> Vec<Token> {
    if !tokens.iter().any(|t| t.is("##")) {
        return tokens.to_vec();
    }
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].is("##") {
            while out.last().is_some_and(Token::is_blank) {
                out.pop();
            }
            let left = out.pop().map_or_default(|t| t.text);
            let mut j = i + 1;
            skip_blank(tokens, &mut j);
            let right = tokens.get(j).map_or_default(|t| t.text.as_str());
            let line = tokens[i].line;
            out.extend(
                tokenize(&format!("{left}{right}"))
                    .into_iter()
                    .map(|t| Token::new(t.kind, t.text, line)),
            );
            i = j + 1;
        } else {
            out.push(tokens[i].clone());
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(source: &str, files: &[(&str, &str)]) -> Output {
        let files: Vec<(String, String)> = files
            .iter()
            .map(|(n, t)| ((*n).to_owned(), (*t).to_owned()))
            .collect();
        let read = move |name: &str| {
            files
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, t)| t.clone())
        };
        preprocess("shaders/main.fsh", source, &Defines::default(), &read).unwrap()
    }

    fn code(out: &Output) -> Vec<String> {
        out.code
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with("#line"))
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn conditionals_pick_one_branch() {
        let out = run(
            "#version 120\n#define A 2\n#if A > 1 && !defined(B)\nyes\n#elif 1\nno\n#else\nno\n#endif\n#ifdef B\nno\n#endif",
            &[],
        );
        assert_eq!(code(&out), ["yes"]);
        assert_eq!(out.version.as_deref(), Some("120"));
    }

    #[test]
    fn macros_expand_with_arguments_and_pasting() {
        let out = run(
            "#define SQ(x) ((x) * (x))\n#define CAT(a, b) a ## b\n#define N 3\nfloat v = SQ(N + 1); int CAT(col, 4);",
            &[],
        );
        assert_eq!(code(&out), ["float v = ((3 + 1) * (3 + 1)); int col4;"]);
    }

    #[test]
    fn a_macro_doesnt_expand_itself() {
        let out = run("#define x x + 1\nx", &[]);
        assert_eq!(code(&out), ["x + 1"]);
    }

    #[test]
    fn includes_read_from_the_root_or_beside_the_file() {
        let out = run(
            "#include \"/lib/a.glsl\"\nmain",
            &[
                ("shaders/lib/a.glsl", "#include \"b.glsl\"\nfrom_a"),
                ("shaders/lib/b.glsl", "from_b"),
            ],
        );
        assert_eq!(code(&out), ["from_b", "from_a", "main"]);
        assert_eq!(
            out.files,
            [
                "shaders/main.fsh",
                "shaders/lib/a.glsl",
                "shaders/lib/b.glsl"
            ]
        );
        assert!(out.code.contains("#line 1 \"shaders/lib/b.glsl\""));
        assert!(out.code.contains("#line 2 \"shaders/main.fsh\""));
    }

    #[test]
    fn active_comments_stay_inactive_ones_go() {
        let out = run(
            "/* DRAWBUFFERS:04 */\n#if 0\n/* RENDERTARGETS: 1 */\n#endif",
            &[],
        );
        assert_eq!(code(&out), ["/* DRAWBUFFERS:04 */"]);
    }

    #[test]
    fn line_numbers_survive_skipped_blocks() {
        let out = run("a\n#if 0\nx\nx\nx\nx\nx\n#endif\nb", &[]);
        assert!(
            out.code.contains("#line 9 \"shaders/main.fsh\"\nb"),
            "{}",
            out.code
        );
    }

    #[test]
    fn errors_name_the_file_and_line() {
        let read = |_: &str| None;
        let err = preprocess(
            "shaders/x.fsh",
            "\n#error broken",
            &Defines::default(),
            &read,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "shaders/x.fsh:2: #error broken");
        assert!(preprocess("shaders/x.fsh", "#if 1", &Defines::default(), &read).is_err());
        assert!(
            preprocess(
                "shaders/x.fsh",
                "#include \"missing.glsl\"",
                &Defines::default(),
                &read
            )
            .is_err()
        );
    }

    #[test]
    fn includes_resolve_paths() {
        assert_eq!(
            resolve_include("shaders/world1/a.fsh", "/lib/x.glsl"),
            "shaders/lib/x.glsl"
        );
        assert_eq!(
            resolve_include("shaders/world1/a.fsh", "../lib/x.glsl"),
            "shaders/lib/x.glsl"
        );
        assert_eq!(resolve_include("shaders/a.fsh", "x.glsl"), "shaders/x.glsl");
    }
}
