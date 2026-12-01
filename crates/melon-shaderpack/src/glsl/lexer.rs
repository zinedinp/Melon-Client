//! GLSL preprocessing tokens (GLSL 4.60 §3.3, the C preprocessor's), with
//! comments and spaces kept so the output reads as the source did.

/// What a token is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ident,
    Number,
    Punct,
    /// `//` to the line's end, or `/* */` (which may hold newlines).
    Comment,
    Space,
    /// The end of a logical line.
    Newline,
    /// A quoted string (`#include "..."` only, GLSL has none in code).
    Str,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub text: String,
    /// The physical line it starts on, from 1.
    pub line: u32,
}

impl Token {
    pub fn new(kind: Kind, text: impl Into<String>, line: u32) -> Self {
        Self {
            kind,
            text: text.into(),
            line,
        }
    }

    /// Spaces and comments: nothing to the preprocessor.
    pub(crate) fn is_blank(&self) -> bool {
        matches!(self.kind, Kind::Space | Kind::Comment)
    }

    #[must_use]
    pub fn is(&self, punct: &str) -> bool {
        self.kind == Kind::Punct && self.text == punct
    }
}

/// The punctuators longest first, so the first match is the longest.
const PUNCTS: [&str; 22] = [
    "<<=", ">>=", "##", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "^^", "++", "--", "+=",
    "-=", "*=", "/=", "%=", "&=", "|=", "^=",
];

/// Splits `source` into tokens. A backslash before a newline joins the
/// lines (the newline goes, its line still counts).
pub(crate) fn tokenize(source: &str) -> Vec<Token> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    let mut line = 1;
    // Skips line splices at `at`, counting their lines.
    let splice = |at: &mut usize, line: &mut u32| {
        while chars.get(*at) == Some(&'\\') && chars.get(*at + 1) == Some(&'\n') {
            *at += 2;
            *line += 1;
        }
    };
    while at < chars.len() {
        splice(&mut at, &mut line);
        let Some(&c) = chars.get(at) else {
            break;
        };
        let start_line = line;
        let start = at;
        let kind = if c == '\n' {
            at += 1;
            line += 1;
            Kind::Newline
        } else if c == ' ' || c == '\t' || c == '\u{c}' || c == '\u{b}' {
            while at < chars.len() && matches!(chars[at], ' ' | '\t' | '\u{c}' | '\u{b}') {
                at += 1;
            }
            Kind::Space
        } else if c == '/' && chars.get(at + 1) == Some(&'/') {
            while at < chars.len() && chars[at] != '\n' {
                if chars[at] == '\\' && chars.get(at + 1) == Some(&'\n') {
                    line += 1;
                    at += 1;
                }
                at += 1;
            }
            Kind::Comment
        } else if c == '/' && chars.get(at + 1) == Some(&'*') {
            at += 2;
            while at < chars.len() && !(chars[at] == '*' && chars.get(at + 1) == Some(&'/')) {
                if chars[at] == '\n' {
                    line += 1;
                }
                at += 1;
            }
            at = (at + 2).min(chars.len());
            Kind::Comment
        } else if c.is_ascii_alphabetic() || c == '_' {
            while at < chars.len() && (chars[at].is_ascii_alphanumeric() || chars[at] == '_') {
                at += 1;
            }
            Kind::Ident
        } else if c.is_ascii_digit()
            || (c == '.' && chars.get(at + 1).is_some_and(char::is_ascii_digit))
        {
            let hex = c == '0' && matches!(chars.get(at + 1), Some('x' | 'X'));
            while at < chars.len() {
                let d = chars[at];
                let exponent_sign = !hex
                    && matches!(d, '+' | '-')
                    && matches!(chars.get(at.wrapping_sub(1)), Some('e' | 'E'));
                if d.is_ascii_alphanumeric() || d == '.' || d == '_' || exponent_sign {
                    at += 1;
                } else {
                    break;
                }
            }
            Kind::Number
        } else if c == '"' {
            at += 1;
            while at < chars.len() && chars[at] != '"' && chars[at] != '\n' {
                at += 1;
            }
            if chars.get(at) == Some(&'"') {
                at += 1;
            }
            Kind::Str
        } else if let Some(p) = PUNCTS.iter().find(|p| {
            p.chars()
                .enumerate()
                .all(|(i, pc)| chars.get(at + i) == Some(&pc))
        }) {
            at += p.len();
            Kind::Punct
        } else if "+-*/%<>=!&|^~?:;,.()[]{}#".contains(c) {
            at += 1;
            Kind::Punct
        } else {
            at += 1;
            Kind::Other
        };
        let mut text: String = chars[start..at]
            .iter()
            .collect::<String>()
            .replace("\\\n", "");
        // A line comment written out again must not end in `\`: it would
        // continue onto the line after it (`/// ---- \\\` then code).
        if kind == Kind::Comment && text.starts_with("//") {
            text.truncate(text.trim_end_matches('\\').len());
        }
        out.push(Token::new(kind, text, start_line));
    }
    out
}

/// Tokens back to text.
#[must_use]
pub fn render(tokens: &[Token]) -> String {
    tokens.iter().map(|t| t.text.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<(Kind, String)> {
        tokenize(source)
            .into_iter()
            .map(|t| (t.kind, t.text))
            .collect()
    }

    #[test]
    fn numbers_operators_and_comments() {
        use Kind::*;
        assert_eq!(
            kinds("a<<=1.5e-3f/*x*/ //y"),
            [
                (Ident, "a".into()),
                (Punct, "<<=".into()),
                (Number, "1.5e-3f".into()),
                (Comment, "/*x*/".into()),
                (Space, " ".into()),
                (Comment, "//y".into()),
            ]
        );
    }

    #[test]
    fn spliced_lines_count_but_join() {
        let tokens = tokenize("#define A 1 \\\n + 2\nB");
        let b = tokens.iter().find(|t| t.text == "B").unwrap();
        assert_eq!(b.line, 3);
        assert_eq!(tokens.iter().filter(|t| t.kind == Kind::Newline).count(), 1);
    }

    /// Bliss's `/// ---- \\\` before a blank line: the comment takes the
    /// blank line, and written out again it ends without a `\`.
    #[test]
    fn a_line_comment_ends_without_its_backslashes() {
        let tokens = tokenize("/// x \\\\\\\n\nvec3 wpos;");
        assert_eq!(tokens[0].text, "/// x ");
        assert_eq!(
            render(&tokens).trim_start_matches("/// x ").trim(),
            "vec3 wpos;"
        );
    }

    #[test]
    fn a_block_comment_spans_lines() {
        let tokens = tokenize("/* a\nb */x");
        assert_eq!(tokens[0].kind, Kind::Comment);
        assert_eq!(tokens[1].line, 2);
    }
}
