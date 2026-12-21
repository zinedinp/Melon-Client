//! `ClientboundCommandsPacket`.

use anyhow::{Result, bail};

use melon_protocol::packet::Reader;
use melon_protocol::reader::initial_capacity;
use miraculix::cast::Cast;
use pumpkin_data::command_registry::{argument_type as arg, suggestion_type};

pub use super::arguments::{Choice, Coordinates, ParseError};

pub(crate) const CB_COMMANDS: i32 = pumpkin_data::packet::clientbound::play::COMMANDS.0;

const KIND_MASK: u8 = 3;
const EXECUTABLE: u8 = 4;
const HAS_REDIRECT: u8 = 8;
const HAS_SUGGESTION_TYPE: u8 = 16;
const RESTRICTED: u8 = 32;
/// `command_argument_type` id of `message`, vanilla's only `SignedArgument`.
const MESSAGE_PARSER: i32 = arg::MESSAGE;

/// A node's custom suggestions (26.4 `command_suggestion_type` registry).
#[derive(Clone, Debug, PartialEq)]
pub enum CustomSuggestion {
    /// `ask_server`: the server completes it.
    AskServer,
    /// `available_sounds`.
    AvailableSounds,
    /// `summonable_entities`.
    SummonableEntities,
    /// `post_effects`.
    PostEffects,
    /// `literal`: a fixed list the client completes from.
    Literal(Box<[Box<str>]>),
}

/// What an argument's parser (`command_argument_type`) means for completing it.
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
    /// `block_pos`, `column_pos`, `vec3` and `vec2`.
    Coordinates(Coordinates),
    /// An argument with a fixed set of names (`team_color`, `operation`, ...).
    Choice(Choice),
    /// `dimension`: one of the server's levels.
    Dimension,
    /// `team`: one of the scoreboard's teams.
    Team,
    /// `time`, with its tick count bounds.
    Time { min: i32, max: i32 },
    /// A parser vanilla suggests nothing for (`brigadier:string`, `message`,
    /// `nbt_path`, ...): no completions, and no asking the server.
    Silent,
    /// `resource_or_tag`, `resource_or_tag_key`, `resource` and the other registry parsers.
    Registry { registry: Box<str>, tags: bool },
    /// `item_stack`, or `item_predicate` with tags and `*`.
    Item { predicate: bool },
    /// Anything else, by its id.
    Other(i32),
}

/// An argument node.
#[derive(Clone, Debug, PartialEq)]
pub struct Argument {
    pub name: Box<str>,
    pub parser: Parser,
    /// The parser's `command_argument_type` id.
    pub parser_id: i32,
    /// Takes the rest of the line (a greedy string or a message).
    pub greedy: bool,
    /// The words it spans otherwise.
    pub words: usize,
    /// The node's custom suggestion provider (`ask_server`, ...).
    pub suggestions: Option<CustomSuggestion>,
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
    /// Needs permissions (`SuggestionBox.RESTRICTED_COMMAND`).
    pub restricted: bool,
    pub children: Vec<usize>,
    pub redirect: Option<usize>,
}

/// `SuggestionBox.CommandCheckResult`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandCheck {
    NoIssues,
    ParseErrors,
    SignatureRequired,
    PermissionsRequired,
}

#[derive(Clone, Debug, Default)]
pub struct CommandTree {
    pub nodes: Vec<Node>,
    pub root: usize,
}

/// `MinMaxBounds.Bounds.createStreamCodec`: a flags byte, then the bounds it says follow.
fn read_bounds<'a, T>(
    r: &mut Reader<'a>,
    read: impl Fn(&mut Reader<'a>) -> Result<T>,
    (min, max): (T, T),
) -> Result<(T, T)> {
    let flags = r.u8()?;
    let min = if flags & 1 != 0 { read(r)? } else { min };
    let max = if flags & 2 != 0 { read(r)? } else { max };
    Ok((min, max))
}

/// Reads a number parser's bounds.
fn read_number_parser(r: &mut Reader, parser: i32) -> Result<Parser> {
    Ok(match parser {
        arg::FLOAT => {
            let (min, max) = read_bounds(r, Reader::f32_be, (-f32::MAX, f32::MAX))?;
            Parser::Float {
                min: f64::from(min),
                max: f64::from(max),
                double: false,
            }
        }
        arg::DOUBLE => {
            let (min, max) = read_bounds(r, Reader::f64_be, (-f64::MAX, f64::MAX))?;
            Parser::Float {
                min,
                max,
                double: true,
            }
        }
        arg::INTEGER => {
            let (min, max) = read_bounds(r, Reader::i32_be, (i32::MIN, i32::MAX))?;
            Parser::Integer {
                min: i64::from(min),
                max: i64::from(max),
                long: false,
            }
        }
        _ => {
            let (min, max) = read_bounds(r, Reader::i64_be, (i64::MIN, i64::MAX))?;
            Parser::Integer {
                min,
                max,
                long: true,
            }
        }
    })
}

/// A parser whose properties hold nothing Melon reads, by its id.
fn plain_parser(parser: i32) -> Parser {
    match parser {
        arg::GAME_PROFILE => Parser::GameProfile,
        arg::BLOCK_POS => Parser::Coordinates(Coordinates::BlockPos),
        arg::COLUMN_POS => Parser::Coordinates(Coordinates::ColumnPos),
        arg::ITEM_STACK => Parser::Item { predicate: false },
        arg::ITEM_PREDICATE => Parser::Item { predicate: true },
        arg::TEAM_COLOR => Parser::Choice(Choice::TeamColor),
        arg::HEX_COLOR => Parser::Choice(Choice::HexColor),
        arg::OPERATION => Parser::Choice(Choice::Operation),
        arg::SCOREBOARD_SLOT => Parser::Choice(Choice::ScoreboardSlot),
        arg::TEAM => Parser::Team,
        arg::ITEM_SLOT => Parser::Choice(Choice::ItemSlot),
        arg::ITEM_SLOTS => Parser::Choice(Choice::ItemSlots),
        arg::ENTITY_ANCHOR => Parser::Choice(Choice::EntityAnchor),
        arg::DIMENSION => Parser::Dimension,
        arg::GAMEMODE => Parser::GameMode,
        arg::TEMPLATE_MIRROR => Parser::Choice(Choice::TemplateMirror),
        arg::TEMPLATE_ROTATION => Parser::Choice(Choice::TemplateRotation),
        arg::HEIGHTMAP => Parser::Choice(Choice::Heightmap),
        arg::SWING_ANIMATION => Parser::Choice(Choice::SwingAnimation),
        // `word` and `quoted_string` (26.4's split of `brigadier:string`),
        // `component`, `style`, the NBT ones, `angle`, `rotation`, `swizzle`,
        // `resource_location`, `function`, the ranges and `uuid`.
        arg::WORD
        | arg::QUOTED_STRING
        | arg::COMPONENT
        | arg::STYLE
        | arg::NBT_COMPOUND_TAG
        | arg::NBT_TAG
        | arg::NBT_PATH
        | arg::ANGLE
        | arg::ROTATION
        | arg::SWIZZLE
        | arg::RESOURCE_LOCATION
        | arg::FUNCTION
        | arg::INT_RANGE
        | arg::FLOAT_RANGE
        | arg::UUID => Parser::Silent,
        _ => Parser::Other(parser),
    }
}

/// Reads an argument's properties (`SerializableArgument.Type.streamCodec`).
fn read_parser(r: &mut Reader, parser: i32) -> Result<(Parser, bool)> {
    let mut greedy = false;
    let kind = match parser {
        arg::BOOL => Parser::Bool,
        arg::FLOAT | arg::DOUBLE | arg::INTEGER | arg::LONG => read_number_parser(r, parser)?,
        arg::GREEDY_STRING | arg::MESSAGE => {
            greedy = true;
            Parser::Silent
        }
        arg::ENTITY => Parser::Entity {
            players_only: r.u8()? & 2 != 0,
        },
        // `score_holder`'s `multiple`; its node brings the suggestions.
        arg::SCORE_HOLDER => {
            r.bool()?;
            Parser::Silent
        }
        // `centerCorrect`.
        arg::VEC3 => {
            r.bool()?;
            Parser::Coordinates(Coordinates::Vec3)
        }
        arg::VEC2 => {
            r.bool()?;
            Parser::Coordinates(Coordinates::Vec2)
        }
        arg::TIME => {
            let (min, max) = read_bounds(r, Reader::i32_be, (i32::MIN, i32::MAX))?;
            Parser::Time { min, max }
        }
        arg::RESOURCE | arg::RESOURCE_OR_TAG | arg::RESOURCE_SELECTOR => Parser::Registry {
            registry: r.string()?.into(),
            tags: parser == arg::RESOURCE_OR_TAG,
        },
        // A `ContextKeySet` registry id.
        arg::LOOT_TABLE
        | arg::LOOT_PREDICATE
        | arg::LOOT_MODIFIER
        | arg::CONTEXT_FLOAT_PROVIDER
        | arg::CONTEXT_INT_PROVIDER
        | arg::SLOT_SOURCE => {
            r.var_int()?;
            Parser::Other(parser)
        }
        // The pattern and an optional error message.
        arg::PATTERN => {
            r.string()?;
            if r.bool()? {
                r.component()?;
            }
            Parser::Silent
        }
        _ => plain_parser(parser),
    };
    Ok((kind, greedy))
}

/// Reads a node's custom suggestions (`SerializableSuggestionTypes.STREAM_CODEC`).
fn read_suggestion(r: &mut Reader) -> Result<CustomSuggestion> {
    Ok(match r.var_int()? {
        suggestion_type::ASK_SERVER => CustomSuggestion::AskServer,
        suggestion_type::AVAILABLE_SOUNDS => CustomSuggestion::AvailableSounds,
        suggestion_type::SUMMONABLE_ENTITIES => CustomSuggestion::SummonableEntities,
        suggestion_type::POST_EFFECTS => CustomSuggestion::PostEffects,
        suggestion_type::LITERAL => {
            let count = r.list_count()?;
            let mut values = Vec::with_capacity(initial_capacity(count));
            for _ in 0..count {
                values.push(r.string()?.into());
            }
            CustomSuggestion::Literal(values.into())
        }
        other => bail!("unknown command suggestion type {other}"),
    })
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
                        Some(read_suggestion(&mut r)?)
                    } else {
                        None
                    };
                    let words = match parser_id {
                        arg::BLOCK_POS | arg::VEC3 => 3,
                        arg::COLUMN_POS | arg::VEC2 | arg::ROTATION => 2,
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
                restricted: flags & RESTRICTED != 0,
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

    /// Whether the server lets the player run the command `name` at all:
    /// the tree it sends holds only those (`Commands.sendCommands`).
    #[must_use]
    pub fn has_command(&self, name: &str) -> bool {
        self.nodes.get(self.root).is_some_and(|root| {
            root.children.iter().any(|&child| {
                matches!(&self.nodes.get(child).map(|n| &n.kind), Some(NodeKind::Literal(l)) if &**l == name)
            })
        })
    }

    /// The commands the player may run, by name.
    #[must_use]
    pub fn root_names(&self) -> Vec<String> {
        let Some(root) = self.nodes.get(self.root) else {
            return Vec::new();
        };
        root.children
            .iter()
            .filter_map(|&child| match &self.nodes.get(child)?.kind {
                NodeKind::Literal(name) => Some(name.to_string()),
                _ => None,
            })
            .collect()
    }

    /// Walks `command` (no slash) down the tree as Brigadier parses it.
    #[must_use]
    pub fn complete(&self, command: &str) -> Completion {
        let words = split_words(command);
        self.complete_from(command, &words, self.root, 0, Vec::new())
    }

    /// `complete` from word `i` at `node`. Like Brigadier's `parseNodes` it tries
    /// every argument that parses and keeps one that reads to the end, so a name
    /// (`tp <destination>`) does not hide `tp <targets> <location>`.
    fn complete_from(
        &self,
        command: &str,
        words: &[(usize, &str)],
        mut node: usize,
        mut i: usize,
        mut spans: Vec<Span>,
    ) -> Completion {
        let last = words.len() - 1;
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
            // A branch that read on beats an argument that failed on the rest
            // (`parseNodes` keeps only the parsed ones as potentials).
            let mut fallback = None;
            let mut short = None;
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
                    let typing = Self::reaching_end(argument, node, start, command, &spans);
                    if !typing.unparsed {
                        return typing;
                    }
                    short.get_or_insert(typing);
                    continue;
                }
                let (end_start, end_word) = words[i + count - 1];
                let end = end_start + end_word.len();
                if let Err(error) = argument.check(start, &command[start..end]) {
                    errors.push(error);
                    continue;
                }
                let mut branch = spans.clone();
                branch.push(Span {
                    range: start..end,
                    kind: SpanKind::Argument,
                });
                let rest = self.complete_from(command, words, c, i + count, branch);
                if !rest.unparsed {
                    return rest;
                }
                // Brigadier's sort: the first potential without exceptions.
                if fallback
                    .as_ref()
                    .is_none_or(|f: &Completion| !f.errors.is_empty() && rest.errors.is_empty())
                {
                    fallback = Some(rest);
                }
            }
            return fallback.or(short).unwrap_or_else(|| {
                spans.push(Span {
                    range: start..command.len(),
                    kind: SpanKind::Unparsed,
                });
                Completion {
                    start,
                    parent: node,
                    spans,
                    unparsed: true,
                    errors,
                    ..Completion::default()
                }
            });
        }
    }

    /// `argument` at `start` of `node`'s children, reaching the end of `command`:
    /// checked as typed, but it keeps its suggestions (`~ ~ ~`) even while incomplete.
    fn reaching_end(
        argument: &Argument,
        node: usize,
        start: usize,
        command: &str,
        spans: &[Span],
    ) -> Completion {
        let error = argument.check(start, &command[start..]).err();
        let mut spans = spans.to_vec();
        spans.push(Span {
            range: start..command.len(),
            kind: if error.is_some() {
                SpanKind::Unparsed
            } else {
                SpanKind::Argument
            },
        });
        Completion {
            start,
            parent: node,
            spans,
            unparsed: error.is_some(),
            errors: error.into_iter().collect(),
            arguments: vec![argument.clone()],
            ..Completion::default()
        }
    }

    /// `SignableCommand.of`: the `message` arguments `command` fills, and their text.
    #[must_use]
    pub fn signable_arguments(&self, command: &str) -> Vec<(Box<str>, String)> {
        let completion = self.complete(command);
        if completion.unparsed {
            return Vec::new();
        }
        // A `message` reads the rest of the line, so it is always the last argument.
        completion
            .arguments
            .iter()
            .find(|argument| argument.parser_id == MESSAGE_PARSER)
            .map(|argument| {
                (
                    argument.name.clone(),
                    command[completion.start..].to_owned(),
                )
            })
            .into_iter()
            .collect()
    }

    /// `SuggestionBox.verifyCommand`: what stands against running `command` (no
    /// slash) without asking the player.
    #[must_use]
    pub fn verify(&self, command: &str) -> CommandCheck {
        let valid = |restricted| {
            self.end_node(command, restricted)
                .is_some_and(|node| self.nodes[node].executable)
        };
        if !valid(true) {
            CommandCheck::ParseErrors
        } else if !self.signable_arguments(command).is_empty() {
            CommandCheck::SignatureRequired
        } else if !valid(false) {
            CommandCheck::PermissionsRequired
        } else {
            CommandCheck::NoIssues
        }
    }

    /// The node the whole of `command` parses to, through `restricted` ones too or not.
    fn end_node(&self, command: &str, restricted: bool) -> Option<usize> {
        let words = split_words(command);
        self.end_node_from(command, &words, self.root, 0, restricted)
    }

    /// `end_node` from word `i` at `node`, trying every argument that parses.
    fn end_node_from(
        &self,
        command: &str,
        words: &[(usize, &str)],
        node: usize,
        i: usize,
        restricted: bool,
    ) -> Option<usize> {
        let Some(&(start, word)) = words.get(i) else {
            return Some(node);
        };
        let usable = |&c: &usize| restricted || !self.nodes[c].restricted;
        let children = self.children(node);
        // `getRelevantNodes`: a literal that fits leaves the arguments out.
        let literal = children
            .iter()
            .copied()
            .find(|&c| matches!(&self.nodes[c].kind, NodeKind::Literal(name) if **name == *word));
        if let Some(c) = literal {
            let c = Some(c).filter(usable)?;
            return self.end_node_from(command, words, c, i + 1, restricted);
        }
        children.iter().copied().filter(usable).find_map(|c| {
            let NodeKind::Argument(argument) = &self.nodes[c].kind else {
                return None;
            };
            let count = if argument.greedy {
                words.len() - i
            } else {
                argument.words
            };
            let &(last, end) = words.get(i + count - 1)?;
            let text = &command[start..last + end.len()];
            if text.is_empty() || argument.check(start, text).is_err() {
                return None;
            }
            self.end_node_from(command, words, c, i + count, restricted)
        })
    }

    /// Where Brigadier stops reading `command` (no slash), in bytes, if something is
    /// left: a part that fits nothing, or a space after the last part
    /// (`ParseResults.getReader`).
    #[must_use]
    pub fn unread_from(&self, command: &str, parse: &Completion) -> Option<usize> {
        if parse.unparsed {
            return parse.spans.last().map(|span| span.range.start);
        }
        // `parseNodes` skips the space before a redirect even with nothing behind it.
        (parse.start > 0 && parse.start == command.len() && !self.redirects(parse.parent))
            .then(|| parse.start - 1)
    }

    /// Whether `node` has a single child: `Suggestions.merge` leaves its answer as it is.
    #[must_use]
    pub fn has_one_child(&self, node: usize) -> bool {
        self.children(node).len() == 1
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
            if parser == arg::INTEGER {
                buf.push(1);
                buf.extend_from_slice(&0i32.to_be_bytes());
            } else if matches!(parser, arg::FLOAT | arg::DOUBLE | arg::LONG) {
                buf.push(0);
            } else if matches!(parser, arg::VEC3 | arg::VEC2) {
                buf.push(1);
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
        node(&mut buf, 2 | 4, &[], Some("count"), Some(arg::INTEGER));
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

    #[test]
    fn unattended_commands_are_verified() {
        let mut buf = Vec::new();
        write_var_int(&mut buf, 6).unwrap();
        node(&mut buf, 0, &[1, 2, 4], None, None);
        node(&mut buf, 1 | EXECUTABLE, &[], Some("seed"), None);
        node(&mut buf, 1 | RESTRICTED, &[3], Some("give"), None);
        node(
            &mut buf,
            2 | EXECUTABLE,
            &[],
            Some("count"),
            Some(arg::INTEGER),
        );
        node(&mut buf, 1, &[5], Some("me"), None);
        node(
            &mut buf,
            2 | EXECUTABLE,
            &[],
            Some("action"),
            Some(arg::MESSAGE),
        );
        write_var_int(&mut buf, 0).unwrap();
        let tree = CommandTree::decode(&buf).unwrap();
        assert_eq!(tree.verify("seed"), CommandCheck::NoIssues);
        assert_eq!(tree.verify("seed x"), CommandCheck::ParseErrors);
        assert_eq!(tree.verify("give"), CommandCheck::ParseErrors);
        assert_eq!(tree.verify("give 3"), CommandCheck::PermissionsRequired);
        assert_eq!(
            tree.verify("me waves a lot"),
            CommandCheck::SignatureRequired
        );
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
        node(&mut buf, 2, &[3], Some("count"), Some(arg::INTEGER));
        buf.push(1 | HAS_REDIRECT);
        write_var_int(&mut buf, 0).unwrap();
        write_var_int(&mut buf, 0).unwrap();
        melon_protocol::packet::write_string(&mut buf, "run").unwrap();
        node(&mut buf, 1, &[5], Some("give"), None);
        node(&mut buf, 2 | 4, &[], Some("count"), Some(arg::INTEGER));
        write_var_int(&mut buf, 0).unwrap();
        CommandTree::decode(&buf).unwrap()
    }

    /// `tp <location>`, `tp <destination>`, `tp <targets> <location> [<rotation>]`
    /// and `tp <targets> <destination>`.
    fn teleport_tree() -> CommandTree {
        let mut buf = Vec::new();
        write_var_int(&mut buf, 8).unwrap();
        node(&mut buf, 0, &[1], None, None);
        node(&mut buf, 1, &[2, 3, 4], Some("tp"), None);
        let x = 2 | EXECUTABLE;
        node(&mut buf, x, &[], Some("location"), Some(arg::VEC3));
        node(&mut buf, x, &[], Some("destination"), Some(arg::ENTITY));
        buf.push(1);
        node(&mut buf, 2, &[5, 7], Some("targets"), Some(arg::ENTITY));
        buf.push(0);
        node(&mut buf, x, &[6], Some("location"), Some(arg::VEC3));
        node(&mut buf, x, &[], Some("rotation"), Some(arg::ROTATION));
        node(&mut buf, x, &[], Some("destination"), Some(arg::ENTITY));
        buf.push(1);
        write_var_int(&mut buf, 0).unwrap();
        CommandTree::decode(&buf).unwrap()
    }

    #[test]
    fn an_argument_that_parses_gives_way_to_one_that_reads_on() {
        let tree = teleport_tree();
        for command in [
            "tp @s 1.50 64.00 -3.25 90.00 0.00",
            "tp @s 1 2 3",
            "tp 1 2 3",
        ] {
            assert!(!tree.complete(command).unparsed, "{command}");
            assert_eq!(tree.verify(command), CommandCheck::NoIssues, "{command}");
        }
        assert!(tree.complete("tp @s 1 2 3 4 5 6").unparsed);
        // Half-typed coordinates: `@s` reads as a destination and the rest is red,
        // without an exception to show, as in vanilla.
        let half = tree.complete("tp @s 1 2");
        assert_eq!(
            kinds(&half)[1..],
            [(3..5, SpanKind::Argument), (6..9, SpanKind::Unparsed)]
        );
        assert_eq!(half.errors, []);
        assert!(!tree.complete("tp 1 2").unparsed);
        assert!(tree.complete("tp @s 1 x 3").unparsed);
        // `x` is no coordinate, so the name before it is a target.
        let after_name = tree.complete("tp Steve 1");
        assert_eq!((after_name.start, after_name.unparsed), (9, false));
        assert_eq!(tree.verify("tp @s @p @a"), CommandCheck::ParseErrors);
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
            cursor: Some(5),
        };
        assert_eq!(error("give -1"), [low]);
        assert_eq!(error("give x 2")[0].key, "parsing.int.expected");
        assert_eq!(error("give 99999999999")[0].key, "parsing.int.invalid");
        let separator = &error("give 5x")[0];
        assert_eq!(
            (separator.key, separator.cursor),
            ("command.expected.separator", Some(6))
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
            ("argument.gamemode.invalid", Some(7))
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
        node(&mut buf, 2 | 4, &[3], Some("pos"), Some(arg::BLOCK_POS));
        node(&mut buf, 2 | 4, &[], Some("yaw"), Some(arg::FLOAT));
        node(&mut buf, 1, &[5], Some("say"), None);
        node(&mut buf, 2 | 4, &[], Some("message"), Some(arg::MESSAGE));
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
        write_var_int(&mut buf, arg::ENTITY).unwrap();
        buf.push(2);
        buf.push(2 | 4);
        write_var_int(&mut buf, 0).unwrap();
        melon_protocol::packet::write_string(&mut buf, "enchantment").unwrap();
        write_var_int(&mut buf, arg::RESOURCE).unwrap();
        melon_protocol::packet::write_string(&mut buf, "minecraft:enchantment").unwrap();
        node(&mut buf, 1, &[5], Some("tp"), None);
        buf.push(2 | 4 | HAS_SUGGESTION_TYPE);
        write_var_int(&mut buf, 0).unwrap();
        melon_protocol::packet::write_string(&mut buf, "target").unwrap();
        write_var_int(&mut buf, arg::ENTITY).unwrap();
        buf.push(1);
        write_var_int(&mut buf, suggestion_type::ASK_SERVER).unwrap();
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
            target.arguments[0].suggestions,
            Some(CustomSuggestion::AskServer)
        );
    }
}
