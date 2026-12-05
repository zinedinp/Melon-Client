//! `CommandSuggestions`.

use super::{
    ARGUMENT_COLORS, ChatInput, ChatSettings, CommandTree, Known, Lang, OverlayAction,
    OverlayContext, SELECTOR_LEVEL, SUGGESTION_LINES, Source, SpanKind, StyledText, Suggestions,
    TextStyle, colors, command_suggestions,
};
use melon_settings::options::ChatToggle;
use miraculix::cast::Cast;

/// One completion and its tooltip.
type Match = (String, Option<StyledText>);

/// What completing a command draws on.
pub(super) struct Completer<'a> {
    pub(super) tree: &'a CommandTree,
    pub(super) source: Source<'a>,
    pub(super) lang: &'a Lang,
}

impl<'a> Completer<'a> {
    /// What the world knows for completing, with the chat's custom words.
    pub(super) fn known(ctx: &OverlayContext) -> Known {
        let mut known = (ctx.known)();
        known.custom = ctx.chat.custom_completions().cloned().collect();
        known
    }

    /// Copies the shared parts out of `ctx`, leaving it free to change.
    pub(super) fn new(ctx: &OverlayContext<'a>, known: &'a Known) -> Self {
        Self {
            tree: ctx.commands,
            source: Source {
                registries: ctx.registries,
                known,
                selectors: ctx.permission_level >= SELECTOR_LEVEL,
            },
            lang: ctx.lang,
        }
    }
}

/// The completion list above the input (`CommandSuggestions.SuggestionsList`).
pub(super) struct SuggestionList {
    /// The input as it was when the list came, which each pick rewrites.
    pub(super) original: String,
    /// The replaced range of `original`, in characters.
    pub(super) start: usize,
    pub(super) length: usize,
    pub(super) matches: Vec<Match>,
    pub(super) selected: usize,
    pub(super) offset: usize,
    /// `tabCycles`: Tab moves on once one suggestion was taken.
    pub(super) cycled: bool,
    /// `lastMouse`: hovering selects only when the mouse moved.
    pub(super) last_mouse: (f32, f32),
}

impl SuggestionList {
    /// `Suggestion.apply(originalContents)` for match `index`.
    fn apply(&self, index: usize) -> String {
        let original: Vec<char> = self.original.chars().collect();
        let start = self.start.min(original.len());
        let end = (self.start + self.length).min(original.len());
        let mut value: String = original[..start].iter().collect();
        value.push_str(&self.matches[index].0);
        value.extend(&original[end..]);
        value
    }
}

/// Local completions waiting for the server's, to be merged with them.
pub(super) struct Pending {
    /// Each with the character it starts at.
    matches: Vec<(usize, Match)>,
}

/// `Suggestions.merge`: every match widened to start where the first starts.
fn merge(value: &str, found: Vec<(usize, Match)>) -> Option<(usize, Vec<Match>)> {
    let start = found.iter().map(|(at, _)| *at).min()?;
    let chars: Vec<char> = value.chars().collect();
    let matches = found
        .into_iter()
        .map(|(at, (text, tooltip))| {
            let mut widened: String = chars[start..at.min(chars.len())].iter().collect();
            widened.push_str(&text);
            (widened, tooltip)
        })
        .collect();
    Some((start, matches))
}

/// The character index `units` UTF-16 units into `text`.
fn char_index(text: &str, units: usize) -> usize {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= units
        })
        .count()
}

/// `CommandSuggestions.getExceptionMessage`: `message` with where in `value` it
/// happened, `position` bytes in (`CommandSyntaxException.getContext`).
fn parse_error(lang: &Lang, value: &str, message: &str, position: usize) -> StyledText {
    let position = position.min(value.len());
    let chars: Vec<char> = value[..position].chars().collect();
    let mut context = String::new();
    if chars.len() > 10 {
        context.push_str("...");
    }
    context.extend(&chars[chars.len().saturating_sub(10)..]);
    context.push_str("<--[HERE]");
    // `StringReader.getCursor` counts UTF-16 units.
    let java_position = value[..position].encode_utf16().count();
    let line = lang.format(
        "command.context.parse_error",
        &[message, &java_position.to_string(), &context],
    );
    StyledText::plain(&line)
}

/// `CommandSuggestions.getLastWordIndex`: the byte after the last run of whitespace.
fn last_word_index(text: &str) -> usize {
    text.char_indices()
        .rfind(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8())
}

impl ChatInput {
    /// `updateCommandInfo` without the completions; with `keep` (`keepSuggestions`,
    /// while a suggestion is applied) the list stays and no usage is shown.
    pub(super) fn update_command_info(&mut self, completer: &Completer, keep: bool) {
        if !keep {
            self.input.set_suggestion(None);
            self.suggestions = None;
        }
        self.usage.clear();
        let value = self.value();
        if !value.starts_with('/') {
            self.colors = None;
            return;
        }
        let tree = completer.tree;
        let parse = tree.complete(&value[1..]);
        let char_at = |byte: usize| value[..=byte].chars().count();
        let mut colors = vec![colors::GRAY; value.chars().count()];
        let mut next = 0;
        for span in &parse.spans {
            let color = match span.kind {
                SpanKind::Literal => continue,
                SpanKind::Argument => {
                    let color = ARGUMENT_COLORS[next % ARGUMENT_COLORS.len()];
                    next += 1;
                    color
                }
                SpanKind::Unparsed => colors::RED,
            };
            for c in &mut colors[char_at(span.range.start)..char_at(span.range.end)] {
                *c = color;
            }
        }
        self.colors = Some((value.clone(), colors));
        if keep {
            return;
        }

        // A cursor before the `/` asks for nothing, as vanilla's `cursor >= 1` check.
        let before = self.input.before_cursor();
        let Some(before) = before.strip_prefix('/') else {
            return;
        };
        let at = tree.complete(before);
        self.usage_start = char_at(at.start);
        let at_end = self.input.cursor() == self.input.len();
        // `updateUsageInfo`: at the end, with nothing to suggest, the parse errors.
        let word = &before[at.start..];
        let nothing_to_suggest = at.literals.is_empty()
            && at.arguments.iter().all(|argument| {
                command_suggestions::suggest(argument, word, &completer.source).is_some_and(
                    |found| {
                        found
                            .iter()
                            .all(|s| word.get(s.offset..) == Some(s.text.as_str()))
                    },
                )
            });
        if at_end && at.unparsed && nothing_to_suggest {
            let lang = completer.lang;
            if parse.errors.is_empty() {
                let position = 1 + parse.spans.last().map_or(0, |s| s.range.start);
                let message = lang.get("command.unknown.argument");
                self.usage
                    .push(parse_error(lang, &value, message, position));
            }
            for error in &parse.errors {
                let args: Vec<&str> = error.args.iter().map(String::as_str).collect();
                let message = lang.format(error.key, &args);
                // `getExceptionMessage`: without a context, only the message.
                self.usage.push(match error.cursor {
                    Some(cursor) => parse_error(lang, &value, &message, 1 + cursor),
                    None => StyledText::plain(&message),
                });
            }
            return;
        }
        let gray = TextStyle::colored(colors::GRAY);
        for line in tree.smart_usage(at.parent) {
            let mut text = StyledText::default();
            text.push(&line, &gray);
            self.usage.push(text);
        }
    }

    /// `ChatScreen.onEdited`: completions are asked for again.
    pub(super) fn edited(
        &mut self,
        settings: &ChatSettings,
        completer: &Completer,
    ) -> OverlayAction {
        self.is_draft = false;
        self.allow_suggestions = true;
        self.update_command_info(completer, false);
        self.request(settings, false, completer)
    }

    /// `getCompletionSuggestions` and `showSuggestions`: the list from the command
    /// tree, or the server asked when an argument needs it.
    pub(super) fn request(
        &mut self,
        settings: &ChatSettings,
        forced: bool,
        completer: &Completer,
    ) -> OverlayAction {
        // Every request makes the answers to older ones stale (`pendingSuggestions`).
        self.transaction += 1;
        self.pending = None;
        let text = self.input.before_cursor();
        if !text.starts_with('/') || !(settings.toggles.on(ChatToggle::AutoSuggestions) || forced) {
            return OverlayAction::None;
        }
        let completion = completer.tree.complete(&text[1..]);
        let word_start = 1 + completion.start;
        let word = &text[word_start..];
        let start = text[..word_start].chars().count();
        // `SuggestionsBuilder.suggest` drops what is typed already.
        let mut found: Vec<(usize, Match)> = completion
            .literals
            .into_iter()
            .filter(|m| m != word)
            .map(|m| (start, (m, None)))
            .collect();
        let mut ask_server = false;
        for argument in &completion.arguments {
            let Some(suggestions) = command_suggestions::suggest(argument, word, &completer.source)
            else {
                ask_server = true;
                continue;
            };
            for s in suggestions {
                let at = word_start + s.offset;
                if text.get(at..) == Some(s.text.as_str()) {
                    continue;
                }
                let tooltip = s
                    .tooltip
                    .map(|key| StyledText::plain(completer.lang.get_dynamic(key)));
                found.push((text[..at].chars().count(), (s.text, tooltip)));
            }
        }
        if ask_server {
            self.pending = Some(Pending { matches: found });
            return OverlayAction::RequestSuggestions {
                transaction: self.transaction,
                text,
            };
        }
        let end = text.chars().count();
        if let Some((start, matches)) = merge(&text, found) {
            self.open_list(start, end - start, matches);
        }
        OverlayAction::None
    }

    /// `ClientboundCommandSuggestionsPacket` for the latest request.
    pub(super) fn receive_suggestions(&mut self, suggestions: Suggestions, lang: &Lang) {
        if suggestions.transaction != self.transaction || !self.allow_suggestions {
            return;
        }
        // The range counts UTF-16 units, as Java's strings do.
        let value = self.value();
        let start = char_index(&value, suggestions.start);
        let end = char_index(&value, suggestions.start + suggestions.length);
        let mut found: Vec<(usize, Match)> = suggestions
            .matches
            .into_iter()
            .map(|(text, tooltip)| {
                let tooltip = tooltip.map(|t| StyledText::from_component(&t, lang));
                (start, (text, tooltip))
            })
            .collect();
        // `Suggestions.merge`: the tree's own completions join them.
        if let Some(pending) = self.pending.take() {
            found.extend(pending.matches);
        }
        if let Some((start, matches)) = merge(&value, found) {
            self.open_list(start, end.max(start) - start, matches);
        }
    }

    /// `showSuggestions` with `sortSuggestions`: the list opens on its first entry.
    fn open_list(&mut self, start: usize, length: usize, mut matches: Vec<Match>) {
        if matches.is_empty() {
            return;
        }
        // `Suggestions.create` sorts them ignoring case.
        matches.sort_by_cached_key(|(m, _)| m.to_lowercase());
        matches.dedup_by(|a, b| a.0 == b.0);
        let before = self.input.before_cursor();
        let last_word = before[last_word_index(&before)..].to_lowercase();
        let namespaced = format!("minecraft:{last_word}");
        let (mut first, rest): (Vec<_>, Vec<_>) = matches
            .into_iter()
            .partition(|(m, _)| m.starts_with(&last_word) || m.starts_with(&namespaced));
        first.extend(rest);
        self.suggestions = Some(SuggestionList {
            original: self.value(),
            start,
            length,
            matches: first,
            selected: 0,
            offset: 0,
            cycled: false,
            last_mouse: self.mouse,
        });
        self.select(0);
    }

    /// Tab outside a command: `getCustomTabSuggestions` (the players and the
    /// server's words) for the last word.
    pub(super) fn suggest_names(&mut self, known: &Known) {
        let value = self.value();
        if value.trim().is_empty() {
            return;
        }
        let before = self.input.before_cursor();
        let start = last_word_index(&before);
        let word = &before[start..];
        let lower = word.to_lowercase();
        let matches: Vec<Match> = known
            .players
            .iter()
            .chain(&known.custom)
            .filter(|name| {
                *name != word && command_suggestions::matches_sub_str(&lower, &name.to_lowercase())
            })
            .map(|name| (name.clone(), None))
            .collect();
        self.open_list(
            before[..start].chars().count(),
            word.chars().count(),
            matches,
        );
    }

    /// `SuggestionsList.select`: the grey rest of the pick after the cursor.
    pub(super) fn select(&mut self, index: usize) {
        let Some(list) = &mut self.suggestions else {
            return;
        };
        list.selected = index % list.matches.len();
        let applied = list.apply(list.selected);
        let suffix = applied.strip_prefix(&self.input.value()).map(str::to_owned);
        self.input.set_suggestion(suffix);
    }

    /// `SuggestionsList.useSuggestion`.
    pub(super) fn use_suggestion(&mut self, completer: &Completer) {
        let Some(list) = &self.suggestions else {
            return;
        };
        let applied = list.apply(list.selected);
        let cursor = list.start + list.matches[list.selected].0.chars().count();
        self.input.set_value(&applied);
        self.input.set_cursor(cursor);
        // `setValue` → `onEdited` under `keepSuggestions`.
        self.is_draft = false;
        self.allow_suggestions = true;
        self.update_command_info(completer, true);
        if let Some(list) = &mut self.suggestions {
            list.cycled = true;
            let selected = list.selected;
            self.select(selected);
        }
    }

    /// `SuggestionsList.cycle`.
    pub(super) fn cycle(&mut self, step: isize) {
        let Some(list) = &self.suggestions else {
            return;
        };
        let count = list.matches.len().wrapping_as::<isize>();
        let index = (list.selected.wrapping_as::<isize>() + step).rem_euclid(count);
        self.select(index.wrapping_as::<usize>());
        if let Some(list) = &mut self.suggestions {
            let max_offset = list.matches.len().saturating_sub(SUGGESTION_LINES);
            if list.selected < list.offset {
                list.offset = list.selected.min(max_offset);
            } else if list.selected >= list.offset + SUGGESTION_LINES {
                list.offset = (list.selected + 1 - SUGGESTION_LINES).min(max_offset);
            }
        }
    }

    /// Escape: closes the completion list first. `true` when it did.
    pub(super) fn close_suggestions(&mut self) -> bool {
        self.input.set_suggestion(None);
        self.suggestions.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_ranges_count_utf16_units() {
        assert_eq!(char_index("/say 😀 hi", 8), 7);
        assert_eq!(char_index("/tp", 9), 3);
        assert_eq!(last_word_index("/give  @s st"), 10);
        assert_eq!(last_word_index("hi"), 0);
    }

    #[test]
    fn merging_widens_to_the_first_start() {
        let found = vec![(12, ("d".to_owned(), None)), (10, ("5".to_owned(), None))];
        let (start, matches) = merge("/time add 10", found).unwrap();
        let texts: Vec<&str> = matches.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!((start, texts), (10, vec!["10d", "5"]));
        assert!(merge("/x", Vec::new()).is_none());
    }
}
