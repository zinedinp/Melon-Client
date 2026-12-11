//! `if` and `enabled_if`: `a`, `!a`, `a OP b` with `== != < <= > >=`,
//! joined by `&&` and `||` (`&&` binds tighter, no parentheses). An operand
//! is a source, a number, `true`/`false` or a quoted text (`'text'`).

use super::sources::SourceValue;
use std::borrow::Cow;
use std::cmp::Ordering;

/// A comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Op {
    fn holds(self, ordering: Option<Ordering>) -> bool {
        match self {
            Self::Eq => ordering == Some(Ordering::Equal),
            Self::Ne => ordering != Some(Ordering::Equal),
            Self::Lt => ordering == Some(Ordering::Less),
            Self::Le => matches!(ordering, Some(Ordering::Less | Ordering::Equal)),
            Self::Gt => ordering == Some(Ordering::Greater),
            Self::Ge => matches!(ordering, Some(Ordering::Greater | Ordering::Equal)),
        }
    }
}

/// One side of a comparison.
#[derive(Clone, Debug, PartialEq)]
enum Operand {
    Source(String),
    Number(f64),
    Bool(bool),
    Text(String),
}

/// One test.
#[derive(Clone, Debug, PartialEq)]
enum Atom {
    /// `a` or, negated, `!a`.
    Truthy { operand: Operand, negated: bool },
    Compare {
        left: Operand,
        op: Op,
        right: Operand,
    },
}

/// A parsed condition: any of the groups holds when all its atoms hold.
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    any: Vec<Vec<Atom>>,
}

/// What an operand stands for.
#[derive(Clone, Debug, PartialEq)]
enum Resolved {
    Number(f64),
    Bool(bool),
    Text(String),
}

impl Resolved {
    fn truthy(&self) -> bool {
        match self {
            Self::Number(n) => *n != 0.0,
            Self::Bool(b) => *b,
            Self::Text(text) => !text.is_empty(),
        }
    }

    fn number(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Self::Text(text) => text.trim().parse().ok(),
        }
    }

    fn text(&self) -> Cow<'_, str> {
        match self {
            Self::Number(n) => Cow::Owned(format_number(*n)),
            Self::Bool(b) => Cow::Borrowed(if *b { "true" } else { "false" }),
            Self::Text(text) => Cow::Borrowed(text.as_str()),
        }
    }
}

/// `3` rather than `3.0`.
fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{n:.0}")
    } else {
        n.to_string()
    }
}

/// Numbers compare numerically, a bool with a number or bool as 1/0;
/// otherwise both as text.
fn compare(left: &Resolved, right: &Resolved) -> Option<Ordering> {
    let numeric = |a: &Resolved, b: &Resolved| {
        matches!(a, Resolved::Number(_) | Resolved::Bool(_)) && b.number().is_some()
    };
    if numeric(left, right) || numeric(right, left) {
        return left.number()?.partial_cmp(&right.number()?);
    }
    Some(left.text().cmp(&right.text()))
}

impl Condition {
    /// Parses `text`.
    ///
    /// # Errors
    ///
    /// When `text` is no condition, saying why.
    pub fn parse(text: &str) -> Result<Self, String> {
        let tokens = tokenize(text)?;
        let mut any = Vec::new();
        for group in tokens.split(|t| *t == Token::Or) {
            let mut all = Vec::new();
            for atom in group.split(|t| *t == Token::And) {
                all.push(parse_atom(atom)?);
            }
            any.push(all);
        }
        Ok(Self { any })
    }

    /// Whether it holds, reading sources with `get`. A missing source is
    /// false: `a` fails, `!a` holds and any comparison with it fails. With
    /// `missing_holds`, any test naming a missing source holds instead.
    pub fn eval<'a>(
        &self,
        get: &dyn Fn(&str) -> Option<Cow<'a, SourceValue>>,
        missing_holds: bool,
    ) -> bool {
        self.any
            .iter()
            .any(|all| all.iter().all(|atom| eval_atom(atom, get, missing_holds)))
    }

    /// The sources it names.
    pub fn sources(&self) -> impl Iterator<Item = &str> {
        self.any.iter().flatten().flat_map(|atom| {
            let (a, b) = match atom {
                Atom::Truthy { operand, .. } => (Some(operand), None),
                Atom::Compare { left, right, .. } => (Some(left), Some(right)),
            };
            [a, b].into_iter().flatten().filter_map(|o| match o {
                Operand::Source(key) => Some(key.as_str()),
                _ => None,
            })
        })
    }
}

fn eval_atom<'a>(
    atom: &Atom,
    get: &dyn Fn(&str) -> Option<Cow<'a, SourceValue>>,
    missing_holds: bool,
) -> bool {
    match atom {
        Atom::Truthy { operand, negated } => match resolve(operand, get) {
            Some(value) => value.truthy() != *negated,
            None => missing_holds || *negated,
        },
        Atom::Compare { left, op, right } => match (resolve(left, get), resolve(right, get)) {
            (Some(l), Some(r)) => op.holds(compare(&l, &r)),
            _ => missing_holds,
        },
    }
}

fn resolve<'a>(
    operand: &Operand,
    get: &dyn Fn(&str) -> Option<Cow<'a, SourceValue>>,
) -> Option<Resolved> {
    Some(match operand {
        Operand::Number(n) => Resolved::Number(*n),
        Operand::Bool(b) => Resolved::Bool(*b),
        Operand::Text(text) => Resolved::Text(text.clone()),
        Operand::Source(key) => {
            let value = get(key)?;
            from_source(value.as_ref())
        }
    })
}

fn from_source(value: &SourceValue) -> Resolved {
    use serde_json::Value;
    match value {
        SourceValue::Json(Value::Bool(b)) => Resolved::Bool(*b),
        SourceValue::Json(Value::Number(n)) => {
            n.as_f64().map_or(Resolved::Bool(false), Resolved::Number)
        }
        SourceValue::Json(Value::String(text)) => Resolved::Text(text.clone()),
        SourceValue::Json(Value::Null) => Resolved::Bool(false),
        SourceValue::Json(other) => Resolved::Text(other.to_string()),
        SourceValue::Component(component) => Resolved::Text(component.plain_text()),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Operand(Operand),
    Op(Op),
    Not,
    And,
    Or,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    let peek = |i: usize| chars.get(i).copied();
    while let Some(c) = peek(i) {
        let next = peek(i + 1);
        let (token, len) = match (c, next) {
            _ if c.is_whitespace() => {
                i += 1;
                continue;
            }
            ('&', Some('&')) => (Token::And, 2),
            ('|', Some('|')) => (Token::Or, 2),
            ('=', Some('=')) => (Token::Op(Op::Eq), 2),
            ('!', Some('=')) => (Token::Op(Op::Ne), 2),
            ('<', Some('=')) => (Token::Op(Op::Le), 2),
            ('>', Some('=')) => (Token::Op(Op::Ge), 2),
            ('<', _) => (Token::Op(Op::Lt), 1),
            ('>', _) => (Token::Op(Op::Gt), 1),
            ('!', _) => (Token::Not, 1),
            ('\'' | '"', _) => {
                let end = chars[i + 1..]
                    .iter()
                    .position(|&q| q == c)
                    .ok_or_else(|| format!("unclosed text in `{text}`"))?;
                let quoted: String = chars[i + 1..i + 1 + end].iter().collect();
                (Token::Operand(Operand::Text(quoted)), end + 2)
            }
            _ if c.is_ascii_digit()
                || (matches!(c, '-' | '+' | '.')
                    && next.is_some_and(|n| n.is_ascii_digit() || n == '.')) =>
            {
                let len = 1 + chars[i + 1..]
                    .iter()
                    .take_while(|&&d| d.is_ascii_alphanumeric() || d == '.')
                    .count();
                let word: String = chars[i..i + len].iter().collect();
                let number = word
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| format!("`{word}` is no number in `{text}`"))?;
                (Token::Operand(Operand::Number(number)), len)
            }
            _ if is_name_char(c) => {
                let len = chars[i..].iter().take_while(|&&d| is_name_char(d)).count();
                let word: String = chars[i..i + len].iter().collect();
                let operand = match word.as_str() {
                    "true" => Operand::Bool(true),
                    "false" => Operand::Bool(false),
                    _ => Operand::Source(word),
                };
                (Token::Operand(operand), len)
            }
            _ => return Err(format!("unexpected `{c}` in `{text}`")),
        };
        tokens.push(token);
        i += len;
    }
    if tokens.is_empty() {
        return Err("empty condition".to_owned());
    }
    Ok(tokens)
}

/// Letters, digits and `_ . : / # -`, as source and option names have them.
fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '/' | '#' | '-')
}

fn parse_atom(tokens: &[Token]) -> Result<Atom, String> {
    match tokens {
        [Token::Operand(operand)] => Ok(Atom::Truthy {
            operand: operand.clone(),
            negated: false,
        }),
        [Token::Not, Token::Operand(operand)] => Ok(Atom::Truthy {
            operand: operand.clone(),
            negated: true,
        }),
        [Token::Operand(left), Token::Op(op), Token::Operand(right)] => Ok(Atom::Compare {
            left: left.clone(),
            op: *op,
            right: right.clone(),
        }),
        [] => Err("a test is missing next to `&&` or `||`".to_owned()),
        _ => Err(format!("`{}` is no test", describe(tokens))),
    }
}

fn describe(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| match token {
            Token::Operand(Operand::Source(key)) => key.clone(),
            Token::Operand(Operand::Number(n)) => format_number(*n),
            Token::Operand(Operand::Bool(b)) => b.to_string(),
            Token::Operand(Operand::Text(text)) => format!("'{text}'"),
            Token::Op(op) => match op {
                Op::Eq => "==",
                Op::Ne => "!=",
                Op::Lt => "<",
                Op::Le => "<=",
                Op::Gt => ">",
                Op::Ge => ">=",
            }
            .to_owned(),
            Token::Not => "!".to_owned(),
            Token::And => "&&".to_owned(),
            Token::Or => "||".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::sources::Sources;
    use melon_protocol::component::Component;

    fn sources() -> Sources {
        let mut sources = Sources::default();
        sources.set("block.age", 3);
        sources.set("block.age.max", 7);
        sources.set("block.facing", "north");
        sources.set("harvest.ok", false);
        sources.set("fluid.source", true);
        sources.set("entity.health", 4.5);
        sources.set_component("target.name", Component::text("Bob"));
        sources
    }

    fn holds(text: &str) -> bool {
        sources().check(text)
    }

    #[test]
    fn bare_and_negated_sources() {
        assert!(holds("block.age"));
        assert!(!holds("!block.age"));
        assert!(!holds("harvest.ok"));
        assert!(holds("!harvest.ok"));
        assert!(!holds("missing"));
        assert!(holds("!missing"));
        assert!(holds("  fluid.source "));
    }

    #[test]
    fn comparisons_by_kind() {
        assert!(holds("block.age == 3"));
        assert!(holds("block.age != 4"));
        assert!(holds("block.age < block.age.max"));
        assert!(holds("block.age <= 3 && block.age >= 3"));
        assert!(!holds("block.age > 3"));
        assert!(holds("entity.health > 4"));
        assert!(holds("block.age > -1.5"));
        assert!(holds("block.facing == 'north'"));
        assert!(holds("block.facing != \"south\""));
        assert!(holds("block.facing < 'south'"));
        assert!(holds("harvest.ok == false"));
        assert!(holds("fluid.source == true"));
        assert!(holds("target.name == 'Bob'"));
        assert!(holds("'a b && c' == 'a b && c'"));
        // A comparison with a missing source fails, `!=` too.
        assert!(!holds("missing == 1"));
        assert!(!holds("missing != 1"));
        assert!(!holds("block.age == missing"));
    }

    #[test]
    fn and_binds_tighter_than_or() {
        assert!(holds("harvest.ok && block.age || fluid.source"));
        assert!(!holds("harvest.ok && block.age || !fluid.source"));
        assert!(holds("fluid.source || harvest.ok && missing"));
        assert!(holds("block.age == 3&&fluid.source"));
    }

    #[test]
    fn missing_holds_for_options() {
        let condition = Condition::parse("unknown && !other && x == 2").unwrap();
        assert!(condition.eval(&|_| None, true));
        assert!(!condition.eval(&|_| None, false));
        assert_eq!(
            condition.sources().collect::<Vec<_>>(),
            ["unknown", "other", "x"]
        );
    }

    #[test]
    fn bad_conditions_say_why() {
        for bad in [
            "",
            "a &&",
            "|| a",
            "a ==",
            "== a",
            "a == b == c",
            "!a == 1",
            "a 'b'",
            "'open",
            "a = 1",
            "a & b",
            "1x == 2",
        ] {
            assert!(Condition::parse(bad).is_err(), "{bad}");
            assert!(!holds(bad), "{bad}");
        }
    }
}
