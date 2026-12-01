//! The packs' `.properties` files (`shaders.properties`, `block.properties`,
//! ...): run through the GLSL preprocessor first, as the format has it
//! (`#if MC_VERSION >= 12006`, option macros), then `key=value` lines.

use crate::glsl::preprocess::{Defines, preprocess_conditions};

/// Marks a line its `\` continues: a word of its own, which the
/// preprocessor keeps as it is.
const CONTINUED: &str = " _melon_continued_";

/// `line` without its continuing `\` (an odd run of them at its end).
fn continued(line: &str) -> Option<&str> {
    let trimmed = line.trim_end();
    let run = trimmed.len() - trimmed.trim_end_matches('\\').len();
    (run % 2 == 1).then(|| &trimmed[..trimmed.len() - 1])
}

/// A logical line's `key=value`.
fn entry(line: &str) -> Option<(String, String)> {
    let (key, value) = line.trim().split_once('=')?;
    let key = key.trim();
    (!key.is_empty()).then(|| (key.to_owned(), value.trim().to_owned()))
}

/// One file's entries, in order; a later key wins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Properties {
    entries: Vec<(String, String)>,
}

impl Properties {
    /// Reads `text` (the file `file`) with `defines` in force.
    ///
    /// # Errors
    ///
    /// When the file's `#if` lines don't preprocess.
    pub fn parse(file: &str, text: &str, defines: &Defines) -> anyhow::Result<Self> {
        // Properties files mark comments with `#` too: a line that isn't a
        // preprocessor directive is no directive to the preprocessor. A
        // line's closing `\` continues it on the next line the
        // preprocessor keeps (a `#else` between them is the preprocessor's),
        // so it is marked here and joined after.
        let text: String = text
            .lines()
            .map(|line| {
                let t = line.trim_start();
                if (t.starts_with('#') && !is_directive(t)) || t.starts_with('!') {
                    String::new()
                } else if let Some(head) = continued(line) {
                    format!("{head}{CONTINUED}")
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let out = preprocess_conditions(file, &text, defines)?;
        let mut entries = Vec::new();
        let mut logical = String::new();
        for line in out.code.lines().filter(|line| !line.starts_with("#line")) {
            let line = line.trim_end();
            // What the preprocessor left out comes as empty lines: a
            // continued line runs on past them.
            if line.is_empty() && !logical.is_empty() {
                continue;
            }
            let (part, more) = match line.strip_suffix(CONTINUED) {
                Some(head) => (head, true),
                None => (line, false),
            };
            logical.push_str(if logical.is_empty() {
                part
            } else {
                part.trim_start()
            });
            if more {
                continue;
            }
            entries.extend(entry(&logical));
            logical.clear();
        }
        entries.extend(entry(&logical));
        Ok(Self { entries })
    }

    /// The last value of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Every entry, in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// The entries whose key starts with `prefix`, the prefix taken off.
    pub(crate) fn with_prefix<'a>(
        &'a self,
        prefix: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
        self.iter()
            .filter_map(move |(k, v)| k.strip_prefix(prefix).map(|rest| (rest, v)))
    }

    /// `key` as a boolean (`true`/`false`, `on`/`off`).
    #[must_use]
    pub fn flag(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            "true" | "on" => Some(true),
            "false" | "off" => Some(false),
            _ => None,
        }
    }
}

/// Whether `line` (starting with `#`) is a preprocessor directive.
fn is_directive(line: &str) -> bool {
    const DIRECTIVES: [&str; 10] = [
        "if", "ifdef", "ifndef", "elif", "else", "endif", "define", "undef", "error", "include",
    ];
    let word: String = line[1..]
        .trim_start()
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    DIRECTIVES.contains(&word.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `\` line continues on the next line the conditions keep (Bliss's
    /// `block.properties`: a continued line closes each branch).
    #[test]
    fn a_continued_line_runs_past_the_conditions() {
        let mut defines = Defines::default();
        defines.flag("A");
        let text = "\
#ifdef A
block.1=stone \\
#else
block.1=dirt \\
#endif
 grass
block.2=sand
";
        let props = Properties::parse("shaders/block.properties", text, &defines).unwrap();
        assert_eq!(props.get("block.1"), Some("stone grass"));
        assert_eq!(props.get("block.2"), Some("sand"));
    }

    #[test]
    fn conditions_and_comments_pick_the_entries() {
        let mut defines = Defines::default();
        defines.set("MC_VERSION", "260300");
        defines.set("Clouds", "1");
        defines.flag("Shadows");
        let text = "\
# a comment, not a directive
#if Clouds == 1
clouds=fancy
#else
clouds=off
#endif
#if MC_VERSION <= 12111
program.gbuffers_hand_water.enabled=false
#endif
program.shadow.enabled=Shadows || Volumetric_Lighting
screen=<empty> [LIGHTING] \\
    Clouds
uniform.int.framemod8 = fmod(frameCounter, 8)
";
        let props = Properties::parse("shaders/shaders.properties", text, &defines).unwrap();
        assert_eq!(props.get("clouds"), Some("fancy"));
        assert_eq!(props.get("program.gbuffers_hand_water.enabled"), None);
        assert_eq!(
            props.get("program.shadow.enabled"),
            Some("Shadows || Volumetric_Lighting")
        );
        assert_eq!(
            props.get("screen").map(|s| s.split_whitespace().count()),
            Some(3)
        );
        assert_eq!(
            props.with_prefix("uniform.int.").collect::<Vec<_>>(),
            [("framemod8", "fmod(frameCounter, 8)")]
        );
    }
}
