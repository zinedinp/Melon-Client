//! `ClientboundCommandsPacket`.

use anyhow::{Result, bail};

use melon_protocol::packet::Reader;
use melon_protocol::reader::initial_capacity;
use miraculix::cast::Cast;

pub(crate) const CB_COMMANDS: i32 = pumpkin_data::packet::clientbound::play::COMMANDS.0;

const KIND_MASK: u8 = 3;
const EXECUTABLE: u8 = 4;
const HAS_REDIRECT: u8 = 8;
const HAS_SUGGESTION_TYPE: u8 = 16;

/// What an argument's parser (`ArgumentTypeInfos`) means for completing it.
#[derive(Clone, Debug, PartialEq)]
pub enum Parser {
    /// `brigadier:bool`.
    Bool,
    /// `brigadier:integer` and `brigadier:long`, with their bounds.
    Integer { min: i64, max: i64, long: bool },
    /// `brigadier:float` and `brigadier:double`, with their bounds.
    Float { min: f64, max: f64, double: bool },
    /// `entity`, and whether it is limited to players.
    Entity { players_only: bool },
    /// `game_profile`.
    GameProfile,
    /// `gamemode`.
    GameMode,
    /// `resource_or_tag`, `resource_or_tag_key`, `resource` and the other registry parsers.
    Registry { registry: Box<str>, tags: bool },
    /// Anything else, by its id.
    Other(i32),
}

/// An argument node.
#[derive(Clone, Debug, PartialEq)]
pub struct Argument {
    pub name: Box<str>,
    pub parser: Parser,
    /// The parser's `ArgumentTypeInfos` id.
    pub parser_id: i32,
    /// Takes the rest of the line (a greedy string or a message).
    pub greedy: bool,
    /// The words it spans otherwise.
    pub words: usize,
    /// The node's custom suggestion provider (`minecraft:ask_server`, ...).
    pub suggestions: Option<Box<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    Root,
    Literal(Box<str>),
    Argument(Argument),
}

/// How a part of the command parsed (`CommandSuggestions.formatText`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    Literal,
    Argument,
    /// Fits nothing the command tree allows.
    Unparsed,
}

/// A part of the command, in bytes into it (no slash).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub range: std::ops::Range<usize>,
    pub kind: SpanKind,
}

/// A value an argument's parser rejects (`CommandSyntaxException`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// The message's translation key.
    pub key: &'static str,
    pub args: Vec<String>,
    /// Where `getContext` points, in bytes into the command (no slash).
    pub cursor: usize,
}

/// What may complete the last word of a command.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Completion {
    /// Where the word starts, in bytes into the command (no slash).
    pub start: usize,
    /// The node whose children may stand there (`SuggestionContext.parent`).
    pub parent: usize,
    /// How the command parsed, part by part.
    pub spans: Vec<Span>,
    /// Some part fits nothing: the command can't be right.
    pub unparsed: bool,
    /// Why the arguments that could stand at the unparsed part reject it.
    pub errors: Vec<ParseError>,
    /// The literals it may become, sorted.
    pub literals: Vec<String>,
    /// The arguments that may stand there.
    pub arguments: Vec<Argument>,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    /// Runs on its own (`getCommand() != null`): what follows is optional.
    pub executable: bool,
    pub children: Vec<usize>,
    pub redirect: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct CommandTree {
    pub nodes: Vec<Node>,
    pub root: usize,
}

/// Reads an argument's properties (`ArgumentTypeInfo.serializeToNetwork`).
fn read_parser(r: &mut Reader, parser: i32) -> Result<(Parser, bool)> {
    let mut greedy = false;
    let mut kind = Parser::Other(parser);
    match parser {
        0 => kind = Parser::Bool,
        // Float, double, integer and long; the flags say which bounds follow.
        1..=4 => {
            let flags = r.u8()?;
            let mut bound = |present: bool, default: f64| -> Result<f64> {
                if !present {
                    return Ok(default);
                }
                Ok(match parser {
                    1 => f64::from(r.f32_be()?),
                    _ => r.f64_be()?,
                })
            };
            kind = match parser {
                1 | 2 => {
                    let limit = if parser == 1 {
                        f64::from(f32::MAX)
                    } else {
                        f64::MAX
                    };
                    Parser::Float {
                        min: bound(flags & 1 != 0, -limit)?,
                        max: bound(flags & 2 != 0, limit)?,
                        double: parser == 2,
                    }
                }
                3 => {
                    let min = if flags & 1 != 0 {
                        r.i32_be()?
                    } else {
                        i32::MIN
                    };
                    let max = if flags & 2 != 0 {
                        r.i32_be()?
                    } else {
                        i32::MAX
                    };
                    Parser::Integer {
                        min: i64::from(min),
                        max: i64::from(max),
                        long: false,
                    }
                }
                _ => {
                    let min = if flags & 1 != 0 {
                        r.i64_be()?
                    } else {
                        i64::MIN
                    };
                    let max = if flags & 2 != 0 {
                        r.i64_be()?
                    } else {
                        i64::MAX
                    };
                    Parser::Integer {
                        min,
                        max,
                        long: true,
                    }
                }
            };
        }
        5 => greedy = r.var_int()? == 2,
        6 => {
            let flags = r.u8()?;
            kind = Parser::Entity {
                players_only: flags & 2 != 0,
            };
        }
        7 => kind = Parser::GameProfile,
        42 => kind = Parser::GameMode,
        31 => r.skip(1)?,
        43 => r.skip(4)?,
        44..=48 => {
            kind = Parser::Registry {
                registry: r.string()?.into(),
                tags: matches!(parser, 44 | 45),
            };
        }
        20 => greedy = true,
        _ => {}
    }
    Ok((kind, greedy))
}

/// `StringReader.isAllowedInUnquotedString`.
fn unquoted_len(text: &str) -> usize {
    text.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')))
        .unwrap_or(text.len())
}

/// `StringReader.isAllowedNumber`.
fn number_len(text: &str) -> usize {
    text.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-')))
        .unwrap_or(text.len())
}

/// Java's `Float.toString` / `Double.toString` for a value in a message.
fn java_float(value: f64, double: bool) -> String {
    let text = if double {
        format!("{value:?}")
    } else {
        format!("{:?}", value.nearest_as::<f32>())
    };
    let magnitude = value.abs();
    if magnitude == 0.0 || (1.0e-3..1.0e7).contains(&magnitude) {
        return text;
    }
    let scientific = if double {
        format!("{value:e}")
    } else {
        format!("{:e}", value.nearest_as::<f32>())
    };
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let dot = if mantissa.contains('.') { "" } else { ".0" };
    format!("{mantissa}{dot}E{exponent}")
}

/// `readInt`/`readFloat` and the bound checks of a number argument: the bytes read,
/// or the rejecting key (of expected, invalid, too low, too big) with its arguments.
fn check_number<T: PartialOrd>(
    text: &str,
    [expected, invalid, low, big]: [&'static str; 4],
    parse: impl Fn(&str) -> Option<T>,
    (min, max): (T, T),
    show: impl Fn(&T) -> String,
) -> Result<usize, (&'static str, Vec<String>)> {
    let len = number_len(text);
    let number = &text[..len];
    if number.is_empty() {
        return Err((expected, Vec::new()));
    }
    let value = parse(number).ok_or_else(|| (invalid, vec![number.to_owned()]))?;
    if value < min {
        return Err((low, vec![show(&min), show(&value)]));
    }
    if value > max {
        return Err((big, vec![show(&max), show(&value)]));
    }
    Ok(len)
}

impl Argument {
    /// `ArgumentType.parse` and the dispatcher's separator check, for the parsers
    /// the client can judge alone. `text` starts at byte `start` of the command.
    ///
    /// # Errors
    ///
    /// The exception vanilla throws for a value it rejects.
    pub fn check(&self, start: usize, text: &str) -> Result<(), ParseError> {
        let error = |key, args: Vec<String>, at: usize| ParseError {
            key,
            args,
            cursor: start + at,
        };
        if text.starts_with(['"', '\'']) {
            return Ok(());
        }
        let read = match &self.parser {
            Parser::Bool => {
                let len = unquoted_len(text);
                let value = &text[..len];
                if value.is_empty() {
                    return Err(error("parsing.bool.expected", Vec::new(), 0));
                }
                if value != "true" && value != "false" {
                    return Err(error("parsing.bool.invalid", vec![value.into()], 0));
                }
                len
            }
            // `GameModeArgument.parse`: the cursor stays after the name.
            Parser::GameMode => {
                let len = unquoted_len(text);
                let value = &text[..len];
                if !["survival", "creative", "adventure", "spectator"].contains(&value) {
                    return Err(error("argument.gamemode.invalid", vec![value.into()], len));
                }
                len
            }
            &Parser::Integer { min, max, long } => {
                let keys = if long {
                    [
                        "parsing.long.expected",
                        "parsing.long.invalid",
                        "argument.long.low",
                        "argument.long.big",
                    ]
                } else {
                    [
                        "parsing.int.expected",
                        "parsing.int.invalid",
                        "argument.integer.low",
                        "argument.integer.big",
                    ]
                };
                let parse = |number: &str| {
                    if long {
                        number.parse::<i64>().ok()
                    } else {
                        number.parse::<i32>().ok().map(i64::from)
                    }
                };
                check_number(text, keys, parse, (min, max), i64::to_string)
                    .map_err(|(key, args)| error(key, args, 0))?
            }
            &Parser::Float { min, max, double } => {
                let keys = if double {
                    [
                        "parsing.double.expected",
                        "parsing.double.invalid",
                        "argument.double.low",
                        "argument.double.big",
                    ]
                } else {
                    [
                        "parsing.float.expected",
                        "parsing.float.invalid",
                        "argument.float.low",
                        "argument.float.big",
                    ]
                };
                let parse = |number: &str| {
                    if double {
                        number.parse::<f64>().ok()
                    } else {
                        number.parse::<f32>().ok().map(f64::from)
                    }
                };
                let show = |value: &f64| java_float(*value, double);
                check_number(text, keys, parse, (min, max), show)
                    .map_err(|(key, args)| error(key, args, 0))?
            }
            _ => return Ok(()),
        };
        if read < text.len() {
            return Err(error("command.expected.separator", Vec::new(), read));
        }
        Ok(())
    }
}

/// The command's words with their byte offsets.
pub(crate) fn split_words(command: &str) -> Vec<(usize, &str)> {
    let mut words = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in command.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' if depth > 0 || i == start => quote = Some(c),
            '[' | '{' | '(' => depth += 1,
            ']' | '}' | ')' => depth = depth.saturating_sub(1),
            ' ' if depth == 0 => {
                words.push((start, &command[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    words.push((start, &command[start..]));
    words
}

/// `ClientboundCommandsPacket.validateEntries`: every index in range, the
/// redirects and then the children buildable in some order (no cycles).
fn validate(nodes: &[Node]) -> Result<()> {
    let in_range = |i: &usize| *i < nodes.len();
    if !nodes
        .iter()
        .all(|n| n.children.iter().all(in_range) && n.redirect.iter().all(in_range))
    {
        bail!("command node index out of range");
    }
    let built = |n: &Node, left: &[bool]| n.redirect.is_none_or(|r| !left[r]);
    let resolved = |n: &Node, left: &[bool]| n.children.iter().all(|&c| !left[c]);
    for ready in [&built as &dyn Fn(&Node, &[bool]) -> bool, &resolved] {
        let mut left = vec![true; nodes.len()];
        let mut remaining = nodes.len();
        while remaining > 0 {
            let before = remaining;
            for i in 0..nodes.len() {
                if left[i] && ready(&nodes[i], &left) {
                    left[i] = false;
                    remaining -= 1;
                }
            }
            if remaining == before {
                bail!("server sent an impossible command tree");
            }
        }
    }
    Ok(())
}

impl CommandTree {
    /// `ClientboundCommandsPacket`: the command tree.
    ///
    /// # Errors
    ///
    /// When the body is malformed or the tree's links are out of range.
    pub fn decode(body: &[u8]) -> Result<Self> {
        let mut r = Reader::new(body);
        let count = r.list_count()?;
        let mut nodes = Vec::with_capacity(initial_capacity(count));
        for _ in 0..count {
            let flags = r.u8()?;
            let children = (0..r.var_int_array_count()?)
                .map(|_| r.var_int().map(Cast::wrapping_as::<usize>))
                .collect::<Result<Vec<_>>>()?;
            let redirect = if flags & HAS_REDIRECT != 0 {
                Some((r.var_int()?).wrapping_as::<usize>())
            } else {
                None
            };
            let kind = match flags & KIND_MASK {
                0 => NodeKind::Root,
                1 => NodeKind::Literal(r.string()?.into()),
                2 => {
                    let name = r.string()?.into();
                    let parser_id = r.var_int()?;
                    let (parser, greedy) = read_parser(&mut r, parser_id)?;
                    let suggestions = if flags & HAS_SUGGESTION_TYPE != 0 {
                        Some(r.string()?.into())
                    } else {
                        None
                    };
                    let words = match parser {
                        Parser::Other(8 | 10) => 3,
                        Parser::Other(9 | 11 | 29) => 2,
                        _ => 1,
                    };
                    NodeKind::Argument(Argument {
                        name,
                        parser,
                        parser_id,
                        greedy,
                        words,
                        suggestions,
                    })
                }
                _ => bail!("unknown command node kind"),
            };
            nodes.push(Node {
                kind,
                executable: flags & EXECUTABLE != 0,
                children,
                redirect,
            });
        }
        let root = (r.var_int()?).wrapping_as::<usize>();
        if root >= nodes.len() {
            bail!("command root {root} out of range");
        }
        validate(&nodes)?;
        Ok(Self { nodes, root })
    }

    /// Walks `command` (no slash) down the tree as Brigadier parses it.
    #[must_use]
    pub fn complete(&self, command: &str) -> Completion {
        let words = split_words(command);
        let last = words.len() - 1;
        let mut node = self.root;
        let mut spans: Vec<Span> = Vec::new();
        let mut i = 0;
        loop {
            // A redirect (`execute ... run`) starts a new context: only the last
            // one's arguments are coloured (`formatText`'s `getLastChild`).
            if self.redirects(node) {
                for span in &mut spans {
                    if span.kind == SpanKind::Argument {
                        span.kind = SpanKind::Literal;
                    }
                }
            }
            let (start, word) = words[i];
            let children = self.children(node);
            if i == last {
                return self.complete_last(node, start, word, command.len(), spans);
            }
            let literal = children.iter().copied().find(
                |&c| matches!(&self.nodes[c].kind, NodeKind::Literal(name) if **name == *word),
            );
            if let Some(c) = literal {
                spans.push(Span {
                    range: start..start + word.len(),
                    kind: SpanKind::Literal,
                });
                node = c;
                i += 1;
                continue;
            }
            // Each argument in turn, as Brigadier's `parseNodes` tries them.
            let mut errors = Vec::new();
            let mut parsed = None;
            for &c in children {
                let NodeKind::Argument(argument) = &self.nodes[c].kind else {
                    continue;
                };
                let count = if argument.greedy {
                    usize::MAX
                } else {
                    argument.words
                };
                if count > last - i {
                    spans.push(Span {
                        range: start..command.len(),
                        kind: SpanKind::Argument,
                    });
                    return Completion {
                        start,
                        parent: node,
                        spans,
                        arguments: vec![argument.clone()],
                        ..Completion::default()
                    };
                }
                let (end_start, end_word) = words[i + count - 1];
                let end = end_start + end_word.len();
                match argument.check(start, &command[start..end]) {
                    Ok(()) => {
                        parsed = Some((c, count, end));
                        break;
                    }
                    Err(error) => errors.push(error),
                }
            }
            let Some((c, count, end)) = parsed else {
                spans.push(Span {
                    range: start..command.len(),
                    kind: SpanKind::Unparsed,
                });
                return Completion {
                    start,
                    parent: node,
                    spans,
                    unparsed: true,
                    errors,
                    ..Completion::default()
                };
            };
            spans.push(Span {
                range: start..end,
                kind: SpanKind::Argument,
            });
            node = c;
            i += count;
        }
    }

    /// Whether `node` hands on to another's children (`redirect` without its own).
    fn redirects(&self, node: usize) -> bool {
        let node = &self.nodes[node];
        node.redirect.is_some() && node.children.is_empty()
    }

    /// The completion of `word`, the last one, among the children of `node`.
    fn complete_last(
        &self,
        node: usize,
        start: usize,
        word: &str,
        end: usize,
        mut spans: Vec<Span>,
    ) -> Completion {
        let children = self.children(node);
        let exact = children
            .iter()
            .any(|&c| matches!(&self.nodes[c].kind, NodeKind::Literal(name) if **name == *word));
        // `LiteralCommandNode.listSuggestions` ignores case.
        let lower = word.to_lowercase();
        let mut literals: Vec<String> = children
            .iter()
            .filter_map(|&c| match &self.nodes[c].kind {
                NodeKind::Literal(name) if name.to_lowercase().starts_with(&lower) => {
                    Some(name.to_string())
                }
                _ => None,
            })
            .collect();
        literals.sort();
        literals.dedup();
        let arguments: Vec<Argument> = children
            .iter()
            .filter_map(|&c| match &self.nodes[c].kind {
                NodeKind::Argument(argument) => Some(argument.clone()),
                _ => None,
            })
            .collect();
        let mut unparsed = false;
        let mut errors = Vec::new();
        if !word.is_empty() {
            let checks: Vec<_> = arguments.iter().map(|a| a.check(start, word)).collect();
            let kind = if exact {
                SpanKind::Literal
            } else if checks.iter().any(Result::is_ok) {
                SpanKind::Argument
            } else {
                unparsed = true;
                errors = checks.into_iter().filter_map(Result::err).collect();
                SpanKind::Unparsed
            };
            spans.push(Span {
                range: start..end,
                kind,
            });
        }
        Completion {
            start,
            parent: node,
            spans,
            unparsed,
            errors,
            literals,
            arguments,
        }
    }

    /// `CommandNode.getUsageText`.
    fn usage_text(&self, node: usize) -> String {
        match &self.nodes[node].kind {
            NodeKind::Root => String::new(),
            NodeKind::Literal(name) => name.to_string(),
            NodeKind::Argument(argument) => format!("<{}>", argument.name),
        }
    }

    /// Brigadier's private `getSmartUsage(node, source, optional, deep)`.
    fn usage(&self, node: usize, optional: bool, deep: bool) -> String {
        let n = &self.nodes[node];
        let text = self.usage_text(node);
        let this = if optional { format!("[{text}]") } else { text };
        if deep {
            return this;
        }
        if let Some(target) = n.redirect {
            let redirect = if target == self.root {
                "...".to_owned()
            } else {
                format!("-> {}", self.usage_text(target))
            };
            return format!("{this} {redirect}");
        }
        let child_optional = n.executable;
        match n.children.as_slice() {
            [] => this,
            &[child] => {
                let usage = self.usage(child, child_optional, child_optional);
                format!("{this} {usage}")
            }
            children => {
                let mut usages: Vec<String> = Vec::new();
                for &child in children {
                    let usage = self.usage(child, child_optional, true);
                    if !usages.contains(&usage) {
                        usages.push(usage);
                    }
                }
                if let [usage] = usages.as_slice() {
                    let usage = if child_optional {
                        format!("[{usage}]")
                    } else {
                        usage.clone()
                    };
                    return format!("{this} {usage}");
                }
                let (open, close) = if child_optional {
                    ("[", "]")
                } else {
                    ("(", ")")
                };
                let alternatives: Vec<String> =
                    children.iter().map(|&c| self.usage_text(c)).collect();
                format!("{this} {open}{}{close}", alternatives.join("|"))
            }
        }
    }

    /// `CommandSuggestions.fillNodeUsage`.
    #[must_use]
    pub fn smart_usage(&self, node: usize) -> Vec<String> {
        let optional = self.nodes[node].executable;
        self.children(node)
            .iter()
            .filter(|&&c| matches!(self.nodes[c].kind, NodeKind::Argument(_)))
            .map(|&c| self.usage(c, optional, false))
            .collect()
    }

    /// A node's children, following a redirect (`execute ... run`).
    fn children(&self, node: usize) -> &[usize] {
        let node = &self.nodes[node];
        match node.redirect {
            Some(target) if node.children.is_empty() && target < self.nodes.len() => {
                &self.nodes[target].children
            }
            _ => &node.children,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_protocol::varint::write_var_int;

    fn node(
        buf: &mut Vec<u8>,
        flags: u8,
        children: &[i32],
        name: Option<&str>,
        parser: Option<i32>,
    ) {
        buf.push(flags);
        write_var_int(buf, children.len().wrapping_as::<i32>()).unwrap();
        for &c in children {
            write_var_int(buf, c).unwrap();
        }
        if let Some(name) = name {
            melon_protocol::packet::write_string(buf, name).unwrap();
        }
        if let Some(parser) = parser {
            write_var_int(buf, parser).unwrap();
            if parser == 3 {
                buf.push(1);
                buf.extend_from_slice(&0i32.to_be_bytes());
            } else if matches!(parser, 1 | 2 | 4) {
                buf.push(0);
            }
        }
    }

    #[test]
    fn completes_literals_and_knows_arguments() {
        let mut buf = Vec::new();
        write_var_int(&mut buf, 6).unwrap();
        node(&mut buf, 0, &[1, 4], None, None);
        node(&mut buf, 1, &[2, 3], Some("gamemode"), None);
        node(&mut buf, 1 | 4, &[], Some("survival"), None);
        node(&mut buf, 1 | 4, &[], Some("creative"), None);
        node(&mut buf, 1, &[5], Some("give"), None);
        node(&mut buf, 2 | 4, &[], Some("count"), Some(3));
        write_var_int(&mut buf, 0).unwrap();
        let tree = CommandTree::decode(&buf).unwrap();
        let gam = tree.complete("gam");
        assert_eq!((gam.start, gam.literals), (0, vec!["gamemode".to_owned()]));
        let mode = tree.complete("gamemode ");
        assert_eq!(mode.start, 9);
        assert_eq!(mode.literals, ["creative", "survival"]);
        assert_eq!(mode.arguments, [] as [Argument; 0]);
        let count = tree.complete("give 1");
        assert_eq!(count.start, 5);
        assert_eq!(count.arguments.len(), 1);
        assert_eq!(
            count.arguments[0].parser,
            Parser::Integer {
                min: 0,
                max: i64::from(i32::MAX),
                long: false
            }
        );
        assert_eq!(count.arguments[0].suggestions, None);

        let after_give = tree.complete("give ");
        assert_eq!(tree.smart_usage(after_give.parent), ["<count>"]);
        let spans = tree.complete("give 12 x");
        assert!(spans.unparsed);
        assert_eq!(
            spans
                .spans
                .iter()
                .map(|s| (s.range.clone(), s.kind))
                .collect::<Vec<_>>(),
            [
                (0..4, SpanKind::Literal),
                (5..7, SpanKind::Argument),
                (8..9, SpanKind::Unparsed)
            ]
        );
        assert!(tree.complete("gamem").unparsed);
        assert!(!tree.complete("gamemode").unparsed);
    }

    fn kinds(completion: &Completion) -> Vec<(std::ops::Range<usize>, SpanKind)> {
        completion
            .spans
            .iter()
            .map(|s| (s.range.clone(), s.kind))
            .collect()
    }

    /// `execute <count> run` back to the root, and `give <count>` with a count of at least 0.
    fn redirecting_tree() -> CommandTree {
        let mut buf = Vec::new();
        write_var_int(&mut buf, 6).unwrap();
        node(&mut buf, 0, &[1, 4], None, None);
        node(&mut buf, 1, &[2], Some("execute"), None);
        node(&mut buf, 2, &[3], Some("count"), Some(3));
        buf.push(1 | HAS_REDIRECT);
        write_var_int(&mut buf, 0).unwrap();
        write_var_int(&mut buf, 0).unwrap();
        melon_protocol::packet::write_string(&mut buf, "run").unwrap();
        node(&mut buf, 1, &[5], Some("give"), None);
        node(&mut buf, 2 | 4, &[], Some("count"), Some(3));
        write_var_int(&mut buf, 0).unwrap();
        CommandTree::decode(&buf).unwrap()
    }

    #[test]
    fn only_arguments_after_the_last_redirect_are_coloured() {
        let tree = redirecting_tree();
        let run = tree.complete("execute 3 run give 5");
        assert!(!run.unparsed);
        assert_eq!(
            kinds(&run),
            [
                (0..7, SpanKind::Literal),
                (8..9, SpanKind::Literal),
                (10..13, SpanKind::Literal),
                (14..18, SpanKind::Literal),
                (19..20, SpanKind::Argument)
            ]
        );
    }

    #[test]
    fn rejected_values_are_unparsed_with_vanilla_errors() {
        let tree = redirecting_tree();
        let error = |command: &str| {
            let completion = tree.complete(command);
            assert!(completion.unparsed, "{command}");
            assert_eq!(
                completion.spans.last().map(|s| s.kind),
                Some(SpanKind::Unparsed)
            );
            completion.errors
        };
        let low = ParseError {
            key: "argument.integer.low",
            args: vec!["0".into(), "-1".into()],
            cursor: 5,
        };
        assert_eq!(error("give -1"), [low]);
        assert_eq!(error("give x 2")[0].key, "parsing.int.expected");
        assert_eq!(error("give 99999999999")[0].key, "parsing.int.invalid");
        let separator = &error("give 5x")[0];
        assert_eq!(
            (separator.key, separator.cursor),
            ("command.expected.separator", 6)
        );
        assert_eq!(tree.complete("give 5").errors, [] as [ParseError; 0]);
    }

    #[test]
    fn bool_and_gamemode_values_are_checked() {
        let argument = |parser| Argument {
            name: "value".into(),
            parser,
            parser_id: 0,
            greedy: false,
            words: 1,
            suggestions: None,
        };
        let bool = argument(Parser::Bool);
        assert!(bool.check(0, "true").is_ok());
        assert_eq!(
            bool.check(0, "yes").unwrap_err().key,
            "parsing.bool.invalid"
        );
        assert_eq!(bool.check(0, "").unwrap_err().key, "parsing.bool.expected");
        let mode = argument(Parser::GameMode);
        assert!(mode.check(0, "creative").is_ok());
        let invalid = mode.check(4, "fly").unwrap_err();
        assert_eq!(
            (invalid.key, invalid.cursor),
            ("argument.gamemode.invalid", 7)
        );
        let float = argument(Parser::Float {
            min: 0.0,
            max: 1.0,
            double: false,
        });
        let big = float.check(0, "2").unwrap_err();
        assert_eq!(
            (big.key, big.args),
            ("argument.float.big", vec!["1.0".into(), "2.0".into()])
        );
    }

    #[test]
    fn rejects_trees_vanilla_rejects() {
        let tree = |nodes: &[&[i32]]| {
            let mut buf = Vec::new();
            write_var_int(&mut buf, nodes.len().wrapping_as::<i32>()).unwrap();
            node(&mut buf, 0, nodes[0], None, None);
            for children in &nodes[1..] {
                node(&mut buf, 1, children, Some("a"), None);
            }
            write_var_int(&mut buf, 0).unwrap();
            CommandTree::decode(&buf)
        };
        assert!(tree(&[&[1], &[2], &[]]).is_ok());
        assert!(tree(&[&[1], &[3]]).is_err(), "child out of range");
        assert!(tree(&[&[1], &[-1]]).is_err(), "negative child");
        assert!(tree(&[&[1], &[2], &[1]]).is_err(), "cycle");
    }

    #[test]
    fn words_keep_brackets_and_quotes_together() {
        let words = |c| {
            split_words(c)
                .into_iter()
                .map(|(_, w)| w)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            words("tellraw @a {\"text\":\"a b\",\"hover_event\":{\"action\":\"x\"}}"),
            [
                "tellraw",
                "@a",
                "{\"text\":\"a b\",\"hover_event\":{\"action\":\"x\"}}"
            ]
        );
        assert_eq!(
            words("kill @e[type=pig, limit=1] x"),
            ["kill", "@e[type=pig, limit=1]", "x"]
        );
        assert_eq!(
            words("tag @s add \"a b\" c"),
            ["tag", "@s", "add", "\"a b\"", "c"]
        );
        assert_eq!(words("say don't stop"), ["say", "don't", "stop"]);
        assert_eq!(words("give @s stone[a b"), ["give", "@s", "stone[a b"]);
        assert_eq!(words("a "), ["a", ""]);
    }

    #[test]
    fn smart_usage_follows_brigadier() {
        let mut buf = Vec::new();
        write_var_int(&mut buf, 6).unwrap();
        node(&mut buf, 0, &[1, 4], None, None);
        node(&mut buf, 1, &[2], Some("tp"), None);
        node(&mut buf, 2 | 4, &[3], Some("pos"), Some(8));
        node(&mut buf, 2 | 4, &[], Some("yaw"), Some(1));
        node(&mut buf, 1, &[5], Some("say"), None);
        node(&mut buf, 2 | 4, &[], Some("message"), Some(20));
        write_var_int(&mut buf, 0).unwrap();
        let tree = CommandTree::decode(&buf).unwrap();
        assert_eq!(tree.smart_usage(1), ["<pos> [<yaw>]"]);
        let yaw = tree.complete("tp 1 ~ 3 9");
        assert_eq!(yaw.start, 9);
        assert_eq!(yaw.parent, 2);
        assert_eq!(tree.smart_usage(yaw.parent), ["[<yaw>]"]);
        let pos = tree.complete("tp 1 ~");
        assert_eq!((pos.start, pos.parent), (3, 1));
        let message = tree.complete("say hello there");
        assert_eq!(message.start, 4);
        assert!(!message.unparsed);
    }

    #[test]
    fn keeps_what_completing_an_argument_needs() {
        let mut buf = Vec::new();
        write_var_int(&mut buf, 6).unwrap();
        node(&mut buf, 0, &[1, 4], None, None);
        node(&mut buf, 1, &[2], Some("enchant"), None);
        buf.extend([2]);
        write_var_int(&mut buf, 1).unwrap();
        write_var_int(&mut buf, 3).unwrap();
        melon_protocol::packet::write_string(&mut buf, "targets").unwrap();
        write_var_int(&mut buf, 6).unwrap();
        buf.push(2);
        buf.push(2 | 4);
        write_var_int(&mut buf, 0).unwrap();
        melon_protocol::packet::write_string(&mut buf, "enchantment").unwrap();
        write_var_int(&mut buf, 46).unwrap();
        melon_protocol::packet::write_string(&mut buf, "minecraft:enchantment").unwrap();
        node(&mut buf, 1, &[5], Some("tp"), None);
        buf.push(2 | 4 | HAS_SUGGESTION_TYPE);
        write_var_int(&mut buf, 0).unwrap();
        melon_protocol::packet::write_string(&mut buf, "target").unwrap();
        write_var_int(&mut buf, 6).unwrap();
        buf.push(1);
        melon_protocol::packet::write_string(&mut buf, "minecraft:ask_server").unwrap();
        write_var_int(&mut buf, 0).unwrap();
        let tree = CommandTree::decode(&buf).unwrap();

        let targets = tree.complete("enchant @");
        assert_eq!(targets.start, 8);
        assert_eq!(
            targets.arguments[0].parser,
            Parser::Entity { players_only: true }
        );
        let enchantment = tree.complete("enchant @a minecraft:eff");
        assert_eq!(enchantment.start, 11);
        assert_eq!(
            enchantment.arguments[0].parser,
            Parser::Registry {
                registry: "minecraft:enchantment".into(),
                tags: false
            }
        );
        let target = tree.complete("tp St");
        assert_eq!(
            target.arguments[0].suggestions.as_deref(),
            Some("minecraft:ask_server")
        );
    }
}
