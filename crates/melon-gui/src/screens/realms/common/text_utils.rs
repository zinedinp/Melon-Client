//! `TextRenderingUtils`: text broken into lines whose `%link` markers are links.

/// `TextRenderingUtils.LineSegment`: text, or a link with its title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineSegment {
    /// `LineSegment.text(fullText)`.
    Text(String),
    /// `LineSegment.link(linkTitle, linkUrl)`.
    Link { title: String, url: String },
}

impl LineSegment {
    /// `LineSegment.link`.
    #[must_use]
    pub fn link(title: impl Into<String>, url: impl Into<String>) -> Self {
        Self::Link {
            title: title.into(),
            url: url.into(),
        }
    }

    /// `renderedText()`: a link shows its title.
    #[must_use]
    pub fn rendered_text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Link { title, .. } => title,
        }
    }

    /// `getLinkUrl()`, for links.
    #[must_use]
    pub fn link_url(&self) -> Option<&str> {
        match self {
            Self::Text(_) => None,
            Self::Link { url, .. } => Some(url),
        }
    }
}

/// `TextRenderingUtils.Line`.
pub type Line = Vec<LineSegment>;

/// The marker each link replaces.
const LINK: &str = "%link";

/// `TextRenderingUtils.decompose(text, links...)`: the lines of `text` (split on `\n`), each
/// `%link` replaced by the next of `links`. Vanilla throws when the links run out; a marker
/// without a link stays text here.
#[must_use]
pub fn decompose(text: &str, links: &[LineSegment]) -> Vec<Line> {
    let mut links = links.iter();
    text.split('\n')
        .map(|line| {
            split(line, LINK)
                .into_iter()
                .map(|part| match (part, part == LINK) {
                    (_, true) => links
                        .next()
                        .cloned()
                        .unwrap_or_else(|| LineSegment::Text(LINK.to_owned())),
                    (part, false) => LineSegment::Text(part.to_owned()),
                })
                .collect()
        })
        .collect()
}

/// `TextRenderingUtils.split(line, delimiter)`: the parts between the delimiters and the
/// delimiters themselves, no empty parts. Vanilla refuses an empty delimiter; the whole line
/// is one part here.
#[must_use]
pub fn split<'a>(line: &'a str, delimiter: &str) -> Vec<&'a str> {
    if delimiter.is_empty() {
        return vec![line];
    }
    let mut parts = Vec::new();
    let mut start = 0;
    while let Some(found) = line[start..].find(delimiter) {
        let at = start + found;
        if at > start {
            parts.push(&line[start..at]);
        }
        parts.push(&line[at..at + delimiter.len()]);
        start = at + delimiter.len();
    }
    if start < line.len() {
        parts.push(&line[start..]);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> LineSegment {
        LineSegment::Text(text.to_owned())
    }

    #[test]
    fn splits_keep_the_delimiters() {
        assert_eq!(split("a%linkb", "%link"), ["a", "%link", "b"]);
        assert_eq!(split("%link%link", "%link"), ["%link", "%link"]);
        assert_eq!(split("", "%link"), Vec::<&str>::new());
        assert_eq!(split("abc", ""), ["abc"]);
    }

    #[test]
    fn links_fill_the_markers_in_order() {
        let one = LineSegment::link("one", "https://one");
        let two = LineSegment::link("two", "https://two");
        let lines = decompose("see %link\nand %link%link", &[one.clone(), two.clone()]);
        assert_eq!(
            lines,
            vec![
                vec![text("see "), one],
                vec![text("and "), two, text("%link")],
            ]
        );
        assert_eq!(lines[0][1].rendered_text(), "one");
        assert_eq!(lines[0][1].link_url(), Some("https://one"));
        assert_eq!(lines[0][0].link_url(), None);
    }
}
