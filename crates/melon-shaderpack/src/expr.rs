//! Expressions: `#if`'s (C's integer expressions, floats tolerated) and
//! shaders.properties' (`program.<name>.enabled`, `uniform.<type>.<name>`,
//! `variable.*`): numbers, vectors, operators and the documented functions.

use anyhow::{anyhow, bail};

use crate::glsl::lexer::{Kind, Token};
use miraculix::cast::Cast;

/// `x == y` as Java's `==` on doubles: NaN equals nothing, -0 equals 0.
fn same(x: f64, y: f64) -> bool {
    x.partial_cmp(&y) == Some(std::cmp::Ordering::Equal)
}

/// Binary operators by binding power, loosest first.
const BINARY: [(&str, u8); 18] = [
    ("||", 1),
    ("&&", 2),
    ("|", 3),
    ("^", 4),
    ("&", 5),
    ("==", 6),
    ("!=", 6),
    ("<", 7),
    (">", 7),
    ("<=", 7),
    (">=", 7),
    ("<<", 8),
    (">>", 8),
    ("+", 9),
    ("-", 9),
    ("*", 10),
    ("/", 10),
    ("%", 10),
];

fn binding(op: &str) -> Option<u8> {
    BINARY.iter().find(|(o, _)| *o == op).map(|(_, p)| *p)
}

/// A number and whether it is an integer (C's division and shifts).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Num {
    value: f64,
    int: bool,
}

impl Num {
    fn int(value: f64) -> Self {
        Self { value, int: true }
    }
}

/// Parses a GLSL number literal: decimal, hex, octal, floats with suffixes.
pub(crate) fn parse_number(text: &str) -> Option<(f64, bool)> {
    let lower = text.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix("0x") {
        let digits = hex.trim_end_matches('u');
        return i64::from_str_radix(digits, 16)
            .ok()
            .map(|v| (v.nearest_as::<f64>(), true));
    }
    let is_float = lower.contains('.') || lower.contains('e') || lower.ends_with('f');
    let digits = lower.trim_end_matches(['u', 'f', 'l']);
    if is_float {
        return digits.parse::<f64>().ok().map(|v| (v, false));
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return i64::from_str_radix(digits, 8)
            .ok()
            .map(|v| (v.nearest_as::<f64>(), true));
    }
    digits
        .parse::<i64>()
        .ok()
        .map(|v| (v.nearest_as::<f64>(), true))
}

/// `#if`'s expression over preprocessed tokens: names left are 0.
pub(crate) struct IfParser<'a> {
    tokens: &'a [Token],
    at: usize,
}

impl<'a> IfParser<'a> {
    pub(crate) fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, at: 0 }
    }

    pub(crate) fn parse(&mut self) -> anyhow::Result<f64> {
        let value = self.ternary()?;
        if let Some(t) = self.tokens.get(self.at) {
            bail!("unexpected {:?} in #if", t.text);
        }
        Ok(value.value)
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn ternary(&mut self) -> anyhow::Result<Num> {
        let cond = self.binary(0)?;
        if self.peek().is_some_and(|t| t.is("?")) {
            self.at += 1;
            let yes = self.ternary()?;
            if !self.peek().is_some_and(|t| t.is(":")) {
                bail!("? without : in #if");
            }
            self.at += 1;
            let no = self.ternary()?;
            return Ok(if cond.value == 0.0 { no } else { yes });
        }
        Ok(cond)
    }

    fn binary(&mut self, min: u8) -> anyhow::Result<Num> {
        let mut left = self.unary()?;
        while let Some(t) = self.peek() {
            let Some(power) = (t.kind == Kind::Punct).then(|| binding(&t.text)).flatten() else {
                break;
            };
            if power <= min {
                break;
            }
            let op = t.text.clone();
            self.at += 1;
            let right = self.binary(power)?;
            left = apply(&op, left, right)?;
        }
        Ok(left)
    }

    fn unary(&mut self) -> anyhow::Result<Num> {
        let Some(t) = self.peek().cloned() else {
            bail!("#if ends too early");
        };
        self.at += 1;
        match (t.kind, t.text.as_str()) {
            (Kind::Punct, "!") => {
                let v = self.unary()?;
                Ok(Num::int(f64::from(v.value == 0.0)))
            }
            (Kind::Punct, "-") => self.unary().map(|v| Num {
                value: -v.value,
                ..v
            }),
            (Kind::Punct, "+") => self.unary(),
            (Kind::Punct, "~") => self
                .unary()
                .map(|v| Num::int((!(v.value.saturating_as::<i64>())).nearest_as::<f64>())),
            (Kind::Punct, "(") => {
                let v = self.ternary()?;
                if !self.peek().is_some_and(|t| t.is(")")) {
                    bail!("( without ) in #if");
                }
                self.at += 1;
                Ok(v)
            }
            (Kind::Number, text) => parse_number(text)
                .map(|(value, int)| Num { value, int })
                .ok_or_else(|| anyhow!("bad number {text:?} in #if")),
            (Kind::Ident, "true") => Ok(Num::int(1.0)),
            (Kind::Ident, _) => Ok(Num::int(0.0)),
            _ => bail!("unexpected {:?} in #if", t.text),
        }
    }
}

fn apply(op: &str, a: Num, b: Num) -> anyhow::Result<Num> {
    let int = a.int && b.int;
    let (x, y) = (a.value, b.value);
    let bool_of = |v: bool| Num::int(f64::from(v));
    let ints = |f: fn(i64, i64) -> i64| {
        Num::int(f(x.saturating_as::<i64>(), y.saturating_as::<i64>()).nearest_as::<f64>())
    };
    Ok(match op {
        "||" => bool_of(x != 0.0 || y != 0.0),
        "&&" => bool_of(x != 0.0 && y != 0.0),
        "|" => ints(|a, b| a | b),
        "^" => ints(|a, b| a ^ b),
        "&" => ints(|a, b| a & b),
        "==" => bool_of(same(x, y)),
        "!=" => bool_of(!same(x, y)),
        "<" => bool_of(x < y),
        ">" => bool_of(x > y),
        "<=" => bool_of(x <= y),
        ">=" => bool_of(x >= y),
        "<<" => ints(|a, b| a.wrapping_shl(b.wrapping_as::<u32>())),
        ">>" => ints(|a, b| a.wrapping_shr(b.wrapping_as::<u32>())),
        "+" => Num { value: x + y, int },
        "-" => Num { value: x - y, int },
        "*" => Num { value: x * y, int },
        "/" | "%" if y == 0.0 => bail!("division by zero in #if"),
        "/" if int => ints(|a, b| a / b),
        "/" => Num { value: x / y, int },
        "%" if int => ints(|a, b| a % b),
        "%" => Num { value: x % y, int },
        _ => bail!("unknown operator {op}"),
    })
}

/// A shaders.properties expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    Var(String),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    /// `index` numbers each call, for state that lives per call (`smooth`).
    Call {
        name: String,
        args: Vec<Expr>,
        index: usize,
    },
    /// `.x`, `.1`, `.r`: one component.
    Member(Box<Expr>, usize),
}

impl Expr {
    /// How many calls it makes: their `index`es run `0..calls`.
    pub fn calls(&self) -> usize {
        match self {
            Self::Num(_) | Self::Var(_) => 0,
            Self::Not(e) | Self::Neg(e) | Self::Member(e, _) => e.calls(),
            Self::Binary(_, a, b) => a.calls() + b.calls(),
            Self::Call { args, .. } => 1 + args.iter().map(Self::calls).sum::<usize>(),
        }
    }
}

/// What an expression gives: a number (`true` is 1) or a vector; a
/// `mat4` is its 16 components, column by column.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Scalar(f64),
    Vector(Vec<f64>),
}

impl Value {
    #[must_use]
    pub fn scalar(&self) -> f64 {
        match self {
            Self::Scalar(v) => *v,
            Self::Vector(v) => v.first().copied().unwrap_or(0.0),
        }
    }

    pub(crate) fn truthy(&self) -> bool {
        self.scalar() != 0.0
    }
}

/// What an expression reads from outside.
pub trait Env {
    /// A name's value: a uniform, a variable or an option.
    fn var(&mut self, name: &str) -> Option<Value>;

    /// `smooth`'s state for call `index`: `value` eased with the half
    /// lives `up` and `down` (seconds). Without state, `value` itself.
    fn smooth(&mut self, _index: usize, value: f64, _up: f64, _down: f64) -> f64 {
        value
    }

    /// `random()`: `0..1`.
    fn random(&mut self) -> f64 {
        0.5
    }
}

/// Parses `text`.
///
/// # Errors
///
/// When `text` isn't an expression.
pub fn parse(text: &str) -> anyhow::Result<Expr> {
    let tokens = lex(text)?;
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
        calls: 0,
    };
    let expr = parser.binary(0)?;
    if let Some(t) = tokens.get(parser.at) {
        bail!("unexpected {t:?} in {text:?}");
    }
    Ok(expr)
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Name(String),
    Op(String),
}

fn lex(text: &str) -> anyhow::Result<Vec<Tok>> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if c.is_whitespace() {
            at += 1;
        } else if c.is_ascii_digit()
            || (c == '.'
                && chars.get(at + 1).is_some_and(char::is_ascii_digit)
                && !after_value(out.last()))
        {
            let start = at;
            // A component (`m.3.0`) is digits alone: its dot is the next one's.
            let component = matches!(out.last(), Some(Tok::Op(o)) if o == ".");
            while at < chars.len()
                && (chars[at].is_ascii_digit() || (chars[at] == '.' && !component))
            {
                at += 1;
            }
            let word: String = chars[start..at].iter().collect();
            out.push(Tok::Num(
                word.parse().map_err(|_| anyhow!("bad number {word:?}"))?,
            ));
        } else if c.is_alphabetic() || c == '_' {
            let start = at;
            while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_') {
                at += 1;
            }
            out.push(Tok::Name(chars[start..at].iter().collect()));
        } else {
            let two: String = chars[at..(at + 2).min(chars.len())].iter().collect();
            let op = if ["&&", "||", "==", "!=", "<=", ">="].contains(&two.as_str()) {
                two
            } else if "+-*/%!<>(),.".contains(c) {
                c.to_string()
            } else {
                bail!("unexpected {c:?} in {text:?}");
            };
            at += op.len();
            out.push(Tok::Op(op));
        }
    }
    Ok(out)
}

/// Whether `last` ends a value, so a `.` after it reads a component.
fn after_value(last: Option<&Tok>) -> bool {
    match last {
        Some(Tok::Name(_) | Tok::Num(_)) => true,
        Some(Tok::Op(o)) => o == ")",
        None => false,
    }
}

struct Parser<'a> {
    tokens: &'a [Tok],
    at: usize,
    calls: usize,
}

impl Parser<'_> {
    fn op(&self, op: &str) -> bool {
        matches!(self.tokens.get(self.at), Some(Tok::Op(o)) if o == op)
    }

    fn binary(&mut self, min: u8) -> anyhow::Result<Expr> {
        let mut left = self.unary()?;
        while let Some(Tok::Op(op)) = self.tokens.get(self.at) {
            let Some(power) = binding(op) else {
                break;
            };
            if power <= min {
                break;
            }
            let op = op.clone();
            self.at += 1;
            let right = self.binary(power)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> anyhow::Result<Expr> {
        if self.op("!") {
            self.at += 1;
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        if self.op("-") {
            self.at += 1;
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        let mut expr = self.primary()?;
        while self.op(".") {
            self.at += 1;
            let index = match self.tokens.get(self.at) {
                Some(Tok::Name(n)) => component(n),
                Some(Tok::Num(n)) => Some((*n).saturating_as::<usize>()),
                _ => None,
            }
            .ok_or_else(|| anyhow!("bad component"))?;
            self.at += 1;
            expr = Expr::Member(Box::new(expr), index);
        }
        Ok(expr)
    }

    fn primary(&mut self) -> anyhow::Result<Expr> {
        let Some(t) = self.tokens.get(self.at).cloned() else {
            bail!("expression ends too early");
        };
        self.at += 1;
        match t {
            Tok::Num(v) => Ok(Expr::Num(v)),
            Tok::Name(name) if self.op("(") => {
                self.at += 1;
                let mut args = Vec::new();
                if !self.op(")") {
                    loop {
                        args.push(self.binary(0)?);
                        if self.op(",") {
                            self.at += 1;
                        } else {
                            break;
                        }
                    }
                }
                if !self.op(")") {
                    bail!("{name}( without )");
                }
                self.at += 1;
                let index = self.calls;
                self.calls += 1;
                Ok(Expr::Call { name, args, index })
            }
            Tok::Name(name) => Ok(match name.as_str() {
                "true" => Expr::Num(1.0),
                "false" => Expr::Num(0.0),
                "pi" => Expr::Num(std::f64::consts::PI),
                _ => Expr::Var(name),
            }),
            Tok::Op(o) if o == "(" => {
                let inner = self.binary(0)?;
                if !self.op(")") {
                    bail!("( without )");
                }
                self.at += 1;
                Ok(inner)
            }
            Tok::Op(o) => bail!("unexpected {o:?}"),
        }
    }
}

/// `x y z w`, `r g b a` and `s t p q` as indices.
fn component(name: &str) -> Option<usize> {
    match name {
        "x" | "r" | "s" => Some(0),
        "y" | "g" | "t" => Some(1),
        "z" | "b" | "p" => Some(2),
        "w" | "a" | "q" => Some(3),
        _ => None,
    }
}

/// Evaluates `expr`; unknown names are an error.
///
/// # Errors
///
/// On an unknown name, a missing component or mismatched vector sizes.
pub fn eval(expr: &Expr, env: &mut dyn Env) -> anyhow::Result<Value> {
    use Value::Scalar;
    Ok(match expr {
        Expr::Num(v) => Scalar(*v),
        Expr::Var(name) => env
            .var(name)
            .ok_or_else(|| anyhow!("unknown name {name}"))?,
        Expr::Not(e) => Scalar(f64::from(!eval(e, env)?.truthy())),
        Expr::Neg(e) => match eval(e, env)? {
            Scalar(v) => Scalar(-v),
            Value::Vector(v) => Value::Vector(v.into_iter().map(|c| -c).collect()),
        },
        Expr::Member(e, index) => match eval(e, env)? {
            // `matrix.<column>.<row>`, as GLSL's `m[c][r]`.
            Value::Vector(v) if v.len() == 16 => Value::Vector(
                v.get(4 * index..4 * index + 4)
                    .ok_or_else(|| anyhow!("no column {index}"))?
                    .to_vec(),
            ),
            Value::Vector(v) => Scalar(
                *v.get(*index)
                    .ok_or_else(|| anyhow!("no component {index}"))?,
            ),
            Scalar(v) if *index == 0 => Scalar(v),
            Scalar(_) => bail!("a number has no component {index}"),
        },
        Expr::Binary(op, a, b) => {
            if op == "&&" {
                return Ok(Scalar(f64::from(
                    eval(a, env)?.truthy() && eval(b, env)?.truthy(),
                )));
            }
            if op == "||" {
                return Ok(Scalar(f64::from(
                    eval(a, env)?.truthy() || eval(b, env)?.truthy(),
                )));
            }
            let (x, y) = (eval(a, env)?, eval(b, env)?);
            match (x, y) {
                (Scalar(x), Scalar(y)) => Scalar(binary(op, x, y)?),
                (Value::Vector(x), Value::Vector(y)) if x.len() == y.len() => Value::Vector(
                    x.iter()
                        .zip(&y)
                        .map(|(a, b)| binary(op, *a, *b))
                        .collect::<anyhow::Result<_>>()?,
                ),
                (Value::Vector(x), Scalar(y)) => Value::Vector(
                    x.iter()
                        .map(|a| binary(op, *a, y))
                        .collect::<anyhow::Result<_>>()?,
                ),
                (Scalar(x), Value::Vector(y)) => Value::Vector(
                    y.iter()
                        .map(|b| binary(op, x, *b))
                        .collect::<anyhow::Result<_>>()?,
                ),
                _ => bail!("vectors of different sizes"),
            }
        }
        Expr::Call { name, args, index } => call(name, args, *index, env)?,
    })
}

fn binary(op: &str, x: f64, y: f64) -> anyhow::Result<f64> {
    Ok(match op {
        "+" => x + y,
        "-" => x - y,
        "*" => x * y,
        "/" => x / y,
        "%" => x % y,
        "<" => f64::from(x < y),
        ">" => f64::from(x > y),
        "<=" => f64::from(x <= y),
        ">=" => f64::from(x >= y),
        "==" => f64::from(same(x, y)),
        "!=" => f64::from(!same(x, y)),
        _ => bail!("operator {op} isn't for numbers here"),
    })
}

/// `if(c1, v1, c2, v2, ..., else)`: only the branch taken is evaluated.
fn call_if(args: &[Expr], env: &mut dyn Env) -> anyhow::Result<Value> {
    let mut at = 0;
    while at + 1 < args.len() {
        if eval(&args[at], env)?.truthy() {
            return eval(&args[at + 1], env);
        }
        at += 2;
    }
    match args.get(at) {
        Some(otherwise) => eval(otherwise, env),
        None => Ok(Value::Scalar(0.0)),
    }
}

/// `vec2`/`vec3`/`vec4` of `values`: their components in order, one
/// scalar alone filling every component, the rest zero.
fn vector(name: &str, values: &[Value]) -> Value {
    let n = usize::from(name.as_bytes()[3] - b'0');
    let mut out: Vec<f64> = values
        .iter()
        .flat_map(|v| match v {
            Value::Scalar(x) => vec![*x],
            Value::Vector(c) => c.clone(),
        })
        .collect();
    if out.len() == 1 {
        out = vec![out[0]; n];
    }
    out.resize(n, 0.0);
    Value::Vector(out)
}

fn call(name: &str, args: &[Expr], index: usize, env: &mut dyn Env) -> anyhow::Result<Value> {
    use Value::Scalar;
    if name == "if" {
        return call_if(args, env);
    }
    let values: Vec<Value> = args
        .iter()
        .map(|a| eval(a, env))
        .collect::<anyhow::Result<_>>()?;
    let s: Vec<f64> = values.iter().map(Value::scalar).collect();
    let arg = |i: usize| {
        s.get(i)
            .copied()
            .ok_or_else(|| anyhow!("{name} needs {} arguments", i + 1))
    };
    let one = |f: fn(f64) -> f64| -> anyhow::Result<Value> { Ok(Scalar(f(arg(0)?))) };
    match name {
        "vec2" | "vec3" | "vec4" => Ok(vector(name, &values)),
        "sin" => one(f64::sin),
        "cos" => one(f64::cos),
        "tan" => one(f64::tan),
        "asin" => one(f64::asin),
        "acos" => one(f64::acos),
        "atan" => one(f64::atan),
        "torad" => one(f64::to_radians),
        "todeg" => one(f64::to_degrees),
        "exp" => one(f64::exp),
        "exp2" => one(f64::exp2),
        "exp10" => one(|x| 10f64.powf(x)),
        "log" => one(f64::ln),
        "log2" => one(f64::log2),
        "log10" => one(f64::log10),
        "sqrt" => one(f64::sqrt),
        "abs" => one(f64::abs),
        "sign" => one(|x| if x == 0.0 { 0.0 } else { x.signum() }),
        "floor" => one(f64::floor),
        "ceil" => one(f64::ceil),
        "frac" => one(|x| x - x.floor()),
        "atan2" => Ok(Scalar(arg(0)?.atan2(arg(1)?))),
        "pow" => Ok(Scalar(arg(0)?.powf(arg(1)?))),
        "fmod" => Ok(Scalar(arg(0)?.rem_euclid(arg(1)?))),
        "min" => Ok(Scalar(s.iter().copied().fold(f64::INFINITY, f64::min))),
        "max" => Ok(Scalar(s.iter().copied().fold(f64::NEG_INFINITY, f64::max))),
        "clamp" => Ok(Scalar(arg(0)?.max(arg(1)?).min(arg(2)?))),
        "mix" => {
            let (a, b, t) = (arg(0)?, arg(1)?, arg(2)?);
            Ok(Scalar(a + (b - a) * t))
        }
        "edge" => Ok(Scalar(f64::from(arg(1)? >= arg(0)?))),
        "between" => {
            let x = arg(0)?;
            Ok(Scalar(f64::from(arg(1)? <= x && x <= arg(2)?)))
        }
        "equals" => {
            let eps = s.get(2).copied().unwrap_or(0.0);
            Ok(Scalar(f64::from((arg(0)? - arg(1)?).abs() <= eps)))
        }
        "in" => {
            let x = arg(0)?;
            Ok(Scalar(f64::from(s[1..].contains(&x))))
        }
        "random" => Ok(Scalar(env.random())),
        "randomInt" => {
            let (lo, hi) = (arg(0)?, arg(1)?);
            Ok(Scalar(
                (lo + env.random() * (hi - lo + 1.0)).floor().min(hi),
            ))
        }
        // `smooth([id,] value, [up, [down]])`, the id only naming the state.
        "smooth" => {
            let (value, rest) = if args.len() == 4 {
                (s[1], &s[2..])
            } else {
                (arg(0)?, &s[1..])
            };
            let up = rest.first().copied().unwrap_or(1.0);
            let down = rest.get(1).copied().unwrap_or(up);
            Ok(Scalar(env.smooth(index, value, up, down)))
        }
        _ => bail!("unknown function {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::lexer::tokenize;

    fn if_value(text: &str) -> f64 {
        let tokens: Vec<_> = tokenize(text)
            .into_iter()
            .filter(|t| !t.is_blank())
            .collect();
        IfParser::new(&tokens).parse().unwrap()
    }

    #[test]
    fn if_expressions_follow_c() {
        assert_eq!(if_value("1 + 2 * 3 == 7 && !0"), 1.0);
        assert_eq!(if_value("7 / 2"), 3.0);
        assert_eq!(if_value("1 << 4 | 1"), 17.0);
        assert_eq!(if_value("0 ? 1 : 2"), 2.0);
        assert_eq!(if_value("UNDEFINED_NAME == 0"), 1.0);
        assert_eq!(if_value("0.5 > 0.25"), 1.0);
        assert_eq!(if_value("0x10 + 010"), 24.0);
    }

    struct Vars;
    impl Env for Vars {
        fn var(&mut self, name: &str) -> Option<Value> {
            match name {
                "frameCounter" => Some(Value::Scalar(13.0)),
                "Shadows" => Some(Value::Scalar(0.0)),
                "Volumetric_Lighting" => Some(Value::Scalar(1.0)),
                "sunPosition" => Some(Value::Vector(vec![1.0, 2.0, 3.0])),
                "translation" => Some(Value::Vector(
                    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0]
                        .into_iter()
                        .chain([0.0, 0.0, 1.0, 0.0, 7.0, 8.0, 9.0, 1.0])
                        .collect(),
                )),
                _ => None,
            }
        }
    }

    fn value(text: &str) -> Value {
        eval(&parse(text).unwrap(), &mut Vars).unwrap()
    }

    #[test]
    fn properties_expressions() {
        assert_eq!(value("fmod(frameCounter, 8)"), Value::Scalar(5.0));
        assert_eq!(value("Shadows || Volumetric_Lighting"), Value::Scalar(1.0));
        assert_eq!(value("!Shadows && true"), Value::Scalar(1.0));
        assert_eq!(value("sunPosition.y * 2"), Value::Scalar(4.0));
        assert_eq!(value("vec3(1, 2, 3).z"), Value::Scalar(3.0));
        assert_eq!(
            value("if(frameCounter > 20, 1, frameCounter > 10, 2, 3)"),
            Value::Scalar(2.0)
        );
        assert_eq!(value("clamp(5, 0, 1) + max(1, 2, 3)"), Value::Scalar(4.0));
        assert_eq!(value("in(frameCounter, 1, 13, 20)"), Value::Scalar(1.0));
        assert!(eval(&parse("nope + 1").unwrap(), &mut Vars).is_err());
    }

    /// `matrix.<column>.<row>`: a translation's x is column 3, row 0.
    #[test]
    fn matrices_read_by_column_then_row() {
        assert_eq!(value("translation.3.0"), Value::Scalar(7.0));
        assert_eq!(
            value("translation.3.2 + translation.1.1"),
            Value::Scalar(10.0)
        );
    }

    /// Calls are numbered in their expression, for `smooth`'s state.
    #[test]
    fn calls_count_nested_ones() {
        assert_eq!(parse("smooth(if(a, 1, 0), 1) + b").unwrap().calls(), 2);
        assert_eq!(parse("a.x * 2").unwrap().calls(), 0);
    }
}
