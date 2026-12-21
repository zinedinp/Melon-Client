//! NBT as text, as F3 + I copies it: `StringTagVisitor` (`Tag.toString`)
//! and `TextComponentTagVisitor` without indentation (`NbtUtils.toPrettyComponent`).

use std::fmt::Write as _;

pub use pumpkin_nbt::compound::NbtCompound;
pub use pumpkin_nbt::tag::NbtTag;

/// `TextComponentTagVisitor`'s limits: deeper than this folds, and longer
/// lists and arrays are cut.
const MAX_DEPTH: usize = 64;
const MAX_LENGTH: usize = 128;
const FOLDED: &str = "<...>";

/// `Float.toString` and `Double.toString`: plain between 10⁻³ and 10⁷,
/// else `1.5E10`; always a fraction.
fn java_float(value: f64, shortest: &str, scientific: &str) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let magnitude = value.abs();
    if magnitude == 0.0 || (1.0e-3..1.0e7).contains(&magnitude) {
        let mut text = shortest.to_owned();
        if !text.contains('.') {
            text.push_str(".0");
        }
        return text;
    }
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((scientific, "0"));
    let dot = if mantissa.contains('.') { "" } else { ".0" };
    format!("{mantissa}{dot}E{exponent}")
}

fn float(value: f32) -> String {
    java_float(f64::from(value), &value.to_string(), &format!("{value:e}"))
}

fn double(value: f64) -> String {
    java_float(value, &value.to_string(), &format!("{value:e}"))
}

/// `StringTag.escapeControlCharacters`.
fn escape_control(c: char) -> Option<String> {
    Some(match c {
        '\u{8}' => "b".to_owned(),
        '\t' => "t".to_owned(),
        '\n' => "n".to_owned(),
        '\u{c}' => "f".to_owned(),
        '\r' => "r".to_owned(),
        c if c < ' ' => format!("x{:02x}", u32::from(c)),
        _ => return None,
    })
}

/// `StringTag.quoteAndEscape`: in the quote the text needs least.
fn quote(text: &str) -> String {
    let mut out = String::new();
    let mut quote = None;
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' | '\'' => {
                let q = *quote.get_or_insert(if c == '"' { '\'' } else { '"' });
                if q == c {
                    out.push('\\');
                }
                out.push(c);
            }
            c => match escape_control(c) {
                Some(escaped) => {
                    out.push('\\');
                    out.push_str(&escaped);
                }
                None => out.push(c),
            },
        }
    }
    let q = quote.unwrap_or('"');
    format!("{q}{out}{q}")
}

/// `StringTagVisitor.UNQUOTED_KEY_MATCH`: `[A-Za-z._]+[A-Za-z0-9._+-]*`.
fn plain_key(key: &str) -> bool {
    let mut chars = key.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '.' || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
        && !key.eq_ignore_ascii_case("true")
        && !key.eq_ignore_ascii_case("false")
}

/// `Tag.toString`: compact, keys sorted.
#[must_use]
pub fn compact(tag: &NbtTag) -> String {
    let mut out = String::new();
    write_compact(&mut out, tag);
    out
}

fn joined<T>(out: &mut String, items: &[T], mut each: impl FnMut(&mut String, &T)) {
    for (i, item) in items.iter().enumerate() {
        if i != 0 {
            out.push(',');
        }
        each(out, item);
    }
}

fn write_compact(out: &mut String, tag: &NbtTag) {
    match tag {
        NbtTag::End => out.push_str("END"),
        NbtTag::Byte(v) => _ = write!(out, "{v}b"),
        NbtTag::Short(v) => _ = write!(out, "{v}s"),
        NbtTag::Int(v) => _ = write!(out, "{v}"),
        NbtTag::Long(v) => _ = write!(out, "{v}L"),
        NbtTag::Float(v) => _ = write!(out, "{}f", float(*v)),
        NbtTag::Double(v) => _ = write!(out, "{}d", double(*v)),
        NbtTag::String(v) => out.push_str(&quote(v)),
        NbtTag::ByteArray(v) => {
            out.push_str("[B;");
            joined(out, v, |out, b| _ = write!(out, "{b}B"));
            out.push(']');
        }
        NbtTag::IntArray(v) => {
            out.push_str("[I;");
            joined(out, v, |out, i| _ = write!(out, "{i}"));
            out.push(']');
        }
        NbtTag::LongArray(v) => {
            out.push_str("[L;");
            joined(out, v, |out, l| _ = write!(out, "{l}L"));
            out.push(']');
        }
        NbtTag::List(v) => {
            out.push('[');
            joined(out, v, write_compact);
            out.push(']');
        }
        NbtTag::Compound(compound) => {
            let mut entries: Vec<_> = compound.child_tags.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            joined(out, &entries, |out, (key, value)| {
                if plain_key(key) {
                    out.push_str(key);
                } else {
                    out.push_str(&quote(key));
                }
                out.push(':');
                write_compact(out, value);
            });
            out.push('}');
        }
    }
}

/// `NbtUtils.toPrettyComponent(...).getString()`: spaced, cut where deep
/// or long, keys as they came.
#[must_use]
pub fn pretty(compound: &NbtCompound) -> String {
    let mut out = String::new();
    write_compound_pretty(&mut out, compound, 0);
    out
}

/// `TextComponentTagVisitor.SIMPLE_VALUE`: `[A-Za-z0-9._+-]+`.
fn simple_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

fn write_array_pretty<T>(out: &mut String, prefix: char, items: &[T], each: impl Fn(&T) -> String) {
    let _ = write!(out, "[{prefix};");
    for (i, item) in items.iter().take(MAX_LENGTH).enumerate() {
        out.push(' ');
        out.push_str(&each(item));
        if i + 1 != items.len() {
            out.push(',');
        }
    }
    if items.len() > MAX_LENGTH {
        out.push_str(FOLDED);
    }
    out.push(']');
}

fn write_pretty(out: &mut String, tag: &NbtTag, depth: usize) {
    match tag {
        NbtTag::End => {}
        NbtTag::Byte(v) => _ = write!(out, "{v}b"),
        NbtTag::Short(v) => _ = write!(out, "{v}s"),
        NbtTag::Int(v) => _ = write!(out, "{v}"),
        NbtTag::Long(v) => _ = write!(out, "{v}L"),
        NbtTag::Float(v) => _ = write!(out, "{}f", float(*v)),
        NbtTag::Double(v) => _ = write!(out, "{}d", double(*v)),
        NbtTag::String(v) => out.push_str(&quote(v)),
        NbtTag::ByteArray(v) => write_array_pretty(out, 'B', v, |b| format!("{b}b")),
        NbtTag::IntArray(v) => write_array_pretty(out, 'I', v, ToString::to_string),
        NbtTag::LongArray(v) => write_array_pretty(out, 'L', v, |l| format!("{l}L")),
        NbtTag::List(v) => write_list_pretty(out, v, depth),
        NbtTag::Compound(compound) => write_compound_pretty(out, compound, depth),
    }
}

/// `shouldWrapListElements`: a short list with anything but numbers.
fn wraps(list: &[NbtTag]) -> bool {
    list.len() < 8
        && list.iter().any(|tag| {
            !matches!(
                tag,
                NbtTag::Byte(_)
                    | NbtTag::Short(_)
                    | NbtTag::Int(_)
                    | NbtTag::Long(_)
                    | NbtTag::Float(_)
                    | NbtTag::Double(_)
            )
        })
}

fn write_list_pretty(out: &mut String, list: &[NbtTag], depth: usize) {
    if list.is_empty() {
        out.push_str("[]");
    } else if depth >= MAX_DEPTH {
        let _ = write!(out, "[{FOLDED}]");
    } else if !wraps(list) {
        out.push('[');
        for (i, tag) in list.iter().enumerate() {
            if i != 0 {
                out.push_str(", ");
            }
            write_pretty(out, tag, depth + 1);
        }
        out.push(']');
    } else {
        out.push('[');
        for (i, tag) in list.iter().take(MAX_LENGTH).enumerate() {
            write_pretty(out, tag, depth + 1);
            if i + 1 != list.len() {
                out.push_str(", ");
            }
        }
        if list.len() > MAX_LENGTH {
            out.push_str(FOLDED);
        }
        out.push(']');
    }
}

fn write_compound_pretty(out: &mut String, compound: &NbtCompound, depth: usize) {
    if compound.is_empty() {
        out.push_str("{}");
        return;
    }
    if depth >= MAX_DEPTH {
        let _ = write!(out, "{{{FOLDED}}}");
        return;
    }
    out.push('{');
    let count = compound.child_tags.len();
    for (i, (key, value)) in compound.child_tags.iter().enumerate() {
        if simple_key(key) {
            out.push_str(key);
        } else {
            out.push_str(&quote(key));
        }
        out.push_str(": ");
        write_pretty(out, value, depth + 1);
        if i + 1 != count {
            out.push_str(", ");
        }
    }
    out.push('}');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_java_writes_them() {
        assert_eq!(float(1.0), "1.0");
        assert_eq!(float(0.5), "0.5");
        assert_eq!(double(1.0e10), "1.0E10");
        assert_eq!(double(1.5e-5), "1.5E-5");
        assert_eq!(double(-0.0), "-0.0");
    }

    #[test]
    fn strings_take_the_quote_they_need_least() {
        assert_eq!(quote("plain"), "\"plain\"");
        assert_eq!(quote("say \"hi\""), "'say \"hi\"'");
        assert_eq!(quote("it's \"x\""), "\"it's \\\"x\\\"\"");
        assert_eq!(quote("a\\b\n"), "\"a\\\\b\\n\"");
    }

    #[test]
    fn compact_sorts_keys_and_quotes_the_odd_ones() {
        let mut compound = NbtCompound::new();
        compound.put_int("b", 1);
        compound.put_string("a key", "x".into());
        compound.put_byte("true", 1);
        compound.put(
            "list",
            NbtTag::List(vec![NbtTag::Short(2), NbtTag::Short(3)]),
        );
        assert_eq!(
            compact(&NbtTag::Compound(compound)),
            "{\"a key\":\"x\",b:1,list:[2s,3s],\"true\":1b}"
        );
    }

    #[test]
    fn pretty_spaces_lists_and_cuts_long_arrays() {
        let mut compound = NbtCompound::new();
        compound.put(
            "Motion",
            NbtTag::List(vec![NbtTag::Double(0.0), NbtTag::Double(1.5)]),
        );
        assert_eq!(pretty(&compound), "{Motion: [0.0d, 1.5d]}");
        let mut long = NbtCompound::new();
        long.put("data", NbtTag::IntArray((0..130).collect()));
        let text = pretty(&long);
        assert!(text.starts_with("{data: [I; 0, 1,"), "{text}");
        assert!(text.ends_with(" 127,<...>]}"), "{text}");
    }
}
