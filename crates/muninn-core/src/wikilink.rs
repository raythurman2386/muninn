//! Parsing for `[[target|alias]]` and `[[target#heading]]` links.
//!
//! Links inside inline code and fenced blocks are left alone, as Obsidian leaves them.

use crate::frontmatter::Frontmatter;

/// A `[[target|alias]]` or `[[target#heading]]` occurrence in a note's source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiLink {
    /// Byte offset of the opening `[[`.
    pub start: usize,
    /// Byte offset just past the closing `]]`.
    pub end: usize,
    /// The note it names, without a heading or `.md`.
    pub target: String,
    pub heading: Option<String>,
    pub alias: Option<String>,
    /// True when the alias separator was written `\|` (the Markdown-table
    /// escape). Rewriters keep that spelling so a link inside a table stays in
    /// its cell instead of being split into two columns.
    pub alias_escaped: bool,
}

impl WikiLink {
    fn parse(inner: &str, start: usize, end: usize) -> Option<WikiLink> {
        let (left, alias, alias_escaped) = match split_alias(inner) {
            Some((left, alias, escaped)) => (
                left,
                Some(alias.trim().to_owned()).filter(|s| !s.is_empty()),
                escaped,
            ),
            None => (inner, None, false),
        };
        let (target, heading) = match left.split_once('#') {
            Some((target, heading)) => (
                target,
                Some(heading.trim().to_owned()).filter(|s| !s.is_empty()),
            ),
            None => (left, None),
        };
        let mut target = target.trim().to_owned();
        if target.to_ascii_lowercase().ends_with(".md") {
            target.truncate(target.len() - 3);
        }
        if target.is_empty() && heading.is_none() {
            return None;
        }
        let alias_present = alias.is_some();
        Some(WikiLink {
            start,
            end,
            target,
            heading,
            alias,
            alias_escaped: alias_escaped && alias_present,
        })
    }

    /// The alias separator as the author wrote it: `\|` for a table-escaped
    /// alias, otherwise `|`.
    #[must_use]
    pub fn alias_separator(&self) -> &'static str {
        if self.alias_escaped { "\\|" } else { "|" }
    }

    /// The text a link shows when it has no alias.
    #[must_use]
    pub fn label(&self) -> String {
        if let Some(alias) = &self.alias {
            return alias.clone();
        }
        if self.target.is_empty() {
            return self
                .heading
                .clone()
                .unwrap_or_else(|| muninn_i18n::t(muninn_i18n::Key::LinkThisNote).to_owned());
        }
        self.target.clone()
    }
}

/// Split `[[...]]`'s inner text at the alias pipe. A pipe escaped as `\|`
/// (how a wikilink alias survives a Markdown table cell) is also a separator;
/// the escape is removed from the target and reported so a rewrite can keep it.
fn split_alias(inner: &str) -> Option<(&str, &str, bool)> {
    let (left, alias) = inner.split_once('|')?;
    let trailing = left.bytes().rev().take_while(|&b| b == b'\\').count();
    if trailing % 2 == 1 {
        Some((&left[..left.len() - 1], alias, true))
    } else {
        Some((left, alias, false))
    }
}

/// Parse the wikilinks in one note's source, skipping fenced code blocks and inline code.
#[must_use]
pub fn parse_links(source: &str) -> Vec<WikiLink> {
    let mut links = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    let mut offset = 0;
    for raw in source.split_inclusive('\n') {
        let line = raw
            .strip_suffix('\n')
            .unwrap_or(raw)
            .strip_suffix('\r')
            .unwrap_or(raw);
        let trimmed = line.trim_start();
        if let Some((marker, run)) = fence {
            let bytes = trimmed.as_bytes();
            let closes = bytes.iter().take_while(|&&b| b == marker).count() >= run
                && trimmed[run..].trim().is_empty();
            if closes {
                fence = None;
            }
        } else if let Some(opened) = fence_open(trimmed) {
            fence = Some(opened);
        } else {
            parse_inline(line, offset, &mut links);
        }
        offset += raw.len();
    }
    links
}

/// Find the `[[` opening an unterminated wikilink that contains `caret`, outside
/// fenced code blocks and inline code.
///
/// Returns the byte offset of the opening `[[` and the text between it and the
/// caret (the autocomplete query). This is the detection half of link
/// autocomplete: `[[ind` yields `(offset, "ind")`, a closed `[[Done]]` or a link
/// inside a fence yields `None`. A query that already contains a heading (`#`),
/// an alias separator (`|`) or a closing bracket is not a candidate, because
/// the caret is no longer in the note-name part.
#[must_use]
pub fn unclosed_link(source: &str, caret: usize) -> Option<(usize, String)> {
    let caret = caret.min(source.len());
    if !source.is_char_boundary(caret) {
        return None;
    }
    let line_start = source[..caret].rfind('\n').map_or(0, |at| at + 1);
    // Fence state is line-scoped, so only the lines above the caret matter.
    let mut fence: Option<(u8, usize)> = None;
    for raw in source[..line_start].split_inclusive('\n') {
        let line = raw
            .strip_suffix('\n')
            .unwrap_or(raw)
            .strip_suffix('\r')
            .unwrap_or(raw);
        fence_step(&mut fence, line);
    }
    if fence.is_some() {
        return None;
    }
    let prefix = &source[line_start..caret];
    // The caret may be on the fence opener itself (` ```[[x `).
    if fence_open(prefix.trim_start()).is_some() {
        return None;
    }
    let start = last_open_bracket(prefix)?;
    let query = &prefix[start + 2..];
    if query.contains(['#', '|', ']', '\n']) {
        return None;
    }
    Some((line_start + start, query.to_owned()))
}

/// Offset of the heading a fragment names, outside fences and frontmatter.
///
/// The comparison is Unicode case-insensitive (so `café` matches `CAFÉ`),
/// and a nested path like `H1#H2` resolves against the heading hierarchy:
/// each part must match one heading on the ancestor chain ending at the
/// deepest matched heading, which is the offset returned. A single part keeps
/// the original "first heading with this text" behaviour. `None` means the
/// note has no such heading.
#[must_use]
pub fn heading_offset(source: &str, heading: &str) -> Option<usize> {
    let target = heading.trim().trim_start_matches('#').trim();
    if target.is_empty() {
        return None;
    }
    let entries = heading_lines(source);
    // A fragment without a hierarchy path keeps matching a heading whose
    // literal text is the whole fragment (including titles like `C#`).
    let whole = target.to_lowercase();
    if let Some((offset, _, _)) = entries
        .iter()
        .find(|(_, _, text)| text.to_lowercase() == whole)
    {
        return Some(*offset);
    }
    let parts: Vec<String> = target
        .split('#')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_lowercase)
        .collect();
    if parts.is_empty() {
        return None;
    }
    let mut path: Vec<(u8, String)> = Vec::new();
    for (offset, level, text) in entries {
        // Keep only the ancestors of this heading: headings at the same or a
        // deeper level start a sibling subtree, not a child.
        while path.last().is_some_and(|(ancestor, _)| *ancestor >= level) {
            path.pop();
        }
        path.push((level, text.to_lowercase()));
        if path.len() < parts.len() {
            continue;
        }
        let start = path.len() - parts.len();
        if parts
            .iter()
            .zip(&path[start..])
            .all(|(want, (_, have))| want == have)
        {
            return Some(offset);
        }
    }
    None
}

/// Where a `[[note#fragment]]` link lands.
///
/// A fragment that starts with `^` is a block id ([`block_offset`]). Anything
/// else is a heading ([`heading_offset`]).
#[must_use]
pub fn jump_offset(source: &str, fragment: &str) -> Option<usize> {
    let fragment = fragment.trim();
    if let Some(id) = fragment.strip_prefix('^') {
        return block_offset(source, id);
    }
    heading_offset(source, fragment)
}

/// Offset of the block named `id`, outside fenced code.
///
/// Obsidian's help on block references describes two shapes, and a kanban
/// card uses the first: a line ending in ` ^id` (a paragraph, or one line of
/// a list), or a line that is only `^id` (a structured block, whose id sits
/// on its own line). The offset is the start of that line, or, for an id on
/// its own line, the start of the previous non-blank line. `id` may be passed
/// with or without the leading caret. Letters, digits and dashes only.
#[must_use]
pub fn block_offset(source: &str, id: &str) -> Option<usize> {
    let id = id.trim().trim_start_matches('^').trim();
    if !valid_block_id(id) {
        return None;
    }
    block_anchors(source)
        .into_iter()
        .find(|(_, found)| found == id)
        .map(|(offset, _)| offset)
}

/// Every block id outside fenced code and leading frontmatter, as
/// `(anchor offset, id)`. Offsets are absolute byte offsets in `source`.
///
/// The anchor is where a link to that id jumps: the line that ends with
/// ` ^id`, or the content line before a line that is only `^id`.
#[must_use]
pub fn block_anchors(source: &str) -> Vec<(usize, String)> {
    let body_start = Frontmatter::parse(source).body_start();
    let body = source.get(body_start..).unwrap_or_default();
    let mut outside = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    let mut offset = body_start;
    for raw in body.split_inclusive('\n') {
        let line = raw
            .strip_suffix('\n')
            .unwrap_or(raw)
            .strip_suffix('\r')
            .unwrap_or(raw);
        let before = fence;
        fence_step(&mut fence, line);
        if before.is_none() && fence.is_none() {
            outside.push((offset, line.to_owned()));
        }
        offset += raw.len();
    }
    let mut out = Vec::new();
    for (index, (line_at, line)) in outside.iter().enumerate() {
        if let Some(id) = standalone_block_id(line) {
            let anchor = outside[..index]
                .iter()
                .rev()
                .find(|(_, earlier)| !earlier.trim().is_empty())
                .map(|(at, _)| *at)
                .unwrap_or(*line_at);
            out.push((anchor, id));
            continue;
        }
        if let Some(id) = trailing_block_id(line.trim_end()) {
            out.push((*line_at, id));
        }
    }
    out
}

/// Letters, digits and dashes, the block-id shape Obsidian's help describes.
fn valid_block_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// A line whose only text is `^id`.
fn standalone_block_id(line: &str) -> Option<String> {
    let id = line.trim().strip_prefix('^')?;
    valid_block_id(id).then(|| id.to_owned())
}

/// The ` ^id` at the end of a line, when `id` is a whole block id.
fn trailing_block_id(trimmed: &str) -> Option<String> {
    let split = trimmed.rfind(" ^")?;
    let id = &trimmed[split + 2..];
    valid_block_id(id).then(|| id.to_owned())
}

/// Every top-level ATX heading in `source` as `(absolute line offset, heading
/// text)`, skipping leading frontmatter and fenced code blocks. The text has
/// its leading hashes and any closing hashes removed; it is not case-folded.
#[must_use]
pub fn headings(source: &str) -> Vec<(usize, String)> {
    heading_lines(source)
        .into_iter()
        .map(|(offset, _, text)| (offset, text))
        .collect()
}

/// ATX headings with their level, in document order, outside fences and
/// frontmatter. Shared by [`headings`] and hierarchical heading resolution.
fn heading_lines(source: &str) -> Vec<(usize, u8, String)> {
    let body_start = Frontmatter::parse(source).body_start();
    let body = source.get(body_start..).unwrap_or_default();
    let mut out = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    let mut offset = body_start;
    for raw in body.split_inclusive('\n') {
        let line = raw
            .strip_suffix('\n')
            .unwrap_or(raw)
            .strip_suffix('\r')
            .unwrap_or(raw);
        let before = fence;
        fence_step(&mut fence, line);
        if before.is_none()
            && fence.is_none()
            && let Some((level, text)) = atx_heading(line)
        {
            out.push((offset, level, text.to_owned()));
        }
        offset += raw.len();
    }
    out
}

/// Update `fence` for one line: close the current fence or open a new one.
fn fence_step(fence: &mut Option<(u8, usize)>, line: &str) {
    let trimmed = line.trim_start();
    if let Some((marker, run)) = *fence {
        let bytes = trimmed.as_bytes();
        let closes = bytes.iter().take_while(|&&b| b == marker).count() >= run
            && trimmed[run..].trim().is_empty();
        if closes {
            *fence = None;
        }
    } else if let Some(opened) = fence_open(trimmed) {
        *fence = Some(opened);
    }
}

/// The level and heading text of an ATX line (`## Title ##` → `(2, "Title")`),
/// or `None`.
fn atx_heading(line: &str) -> Option<(u8, &str)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let text = rest.trim();
    // A closing hash sequence is only a delimiter when whitespace precedes it
    // (CommonMark): `## Title ##` is `Title`, but `## C#` keeps its `#`.
    let text = match text.trim_end_matches('#') {
        rest if rest.len() != text.len()
            && (rest.is_empty() || rest.ends_with(char::is_whitespace)) =>
        {
            rest.trim_end()
        }
        _ => text,
    };
    (!text.is_empty()).then_some((hashes as u8, text))
}

/// The last unclosed `[[` in `prefix`, skipping escaped characters, inline code
/// spans and complete `[[links]]`.
fn last_open_bracket(prefix: &str) -> Option<usize> {
    let bytes = prefix.as_bytes();
    let mut open = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if let Some(c) = prefix[i..].chars().next() {
                    i += c.len_utf8();
                }
            }
            b'`' => {
                let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                if let Some(at) = find_run(&prefix[i + run..], b'`', run) {
                    i += run + at + run;
                } else {
                    i += run;
                }
            }
            b'[' if bytes.get(i + 1) == Some(&b'[') => {
                if let Some(at) = prefix[i + 2..].find("]]") {
                    i += 2 + at + 2;
                    open = None;
                } else {
                    open = Some(i);
                    i += 2;
                }
            }
            _ => i += prefix[i..].chars().next().map_or(1, char::len_utf8),
        }
    }
    open
}

fn fence_open(line: &str) -> Option<(u8, usize)> {
    let marker = *line.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let run = line.as_bytes().iter().take_while(|&&b| b == marker).count();
    (run >= 3).then_some((marker, run))
}

fn parse_inline(line: &str, base: usize, out: &mut Vec<WikiLink>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if let Some(c) = line[i..].chars().next() {
                    i += c.len_utf8();
                }
            }
            b'`' => {
                let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                if let Some(at) = find_run(&line[i + run..], b'`', run) {
                    i += run + at + run;
                } else {
                    i += run;
                }
            }
            b'[' if bytes.get(i + 1) == Some(&b'[') => {
                if let Some(at) = line[i + 2..].find("]]") {
                    let end = i + 2 + at + 2;
                    if let Some(link) =
                        WikiLink::parse(&line[i + 2..i + 2 + at], base + i, base + end)
                    {
                        out.push(link);
                    }
                    i = end;
                } else {
                    i += 1;
                }
            }
            _ => {
                i += line[i..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
}

fn find_run(hay: &str, marker: u8, run: usize) -> Option<usize> {
    let bytes = hay.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == marker {
            let start = i;
            while i < bytes.len() && bytes[i] == marker {
                i += 1;
            }
            if i - start == run {
                return Some(start);
            }
        } else {
            i += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_spans_and_fences_keep_their_brackets() {
        let src = "a [[Real]] link\n\n`[[Not]]` and ``[[AlsoNot]]``\n\n```\n[[Fenced]]\n```\n\nend [[Last]]\n";
        let links = parse_links(src);
        let targets: Vec<&str> = links.iter().map(|l| l.target.as_str()).collect();
        assert_eq!(targets, ["Real", "Last"]);
    }

    #[test]
    fn aliases_headings_and_self_links_are_parsed() {
        let links = parse_links("[[Target#Part|the part]] and [[#Local]] and [[Target.md]]");
        assert_eq!(links.len(), 3);
        assert_eq!(links[0].target, "Target");
        assert_eq!(links[0].heading.as_deref(), Some("Part"));
        assert_eq!(links[0].alias.as_deref(), Some("the part"));
        assert_eq!(links[0].label(), "the part");
        assert!(links[1].target.is_empty());
        assert_eq!(links[1].heading.as_deref(), Some("Local"));
        assert_eq!(links[1].label(), "Local");
        assert_eq!(links[2].target, "Target");
    }

    #[test]
    fn table_escaped_alias_separator_is_parsed_and_flagged() {
        let links = parse_links("| [[Note\\|Alias]] | [[Other#H|x]] |");
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].target, "Note");
        assert_eq!(links[0].alias.as_deref(), Some("Alias"));
        assert!(links[0].alias_escaped);
        assert_eq!(links[0].label(), "Alias");
        assert_eq!(links[0].alias_separator(), "\\|");
        assert_eq!(links[1].target, "Other");
        assert_eq!(links[1].heading.as_deref(), Some("H"));
        assert_eq!(links[1].alias.as_deref(), Some("x"));
        assert!(!links[1].alias_escaped);
        assert_eq!(links[1].alias_separator(), "|");
        // A table-escaped alias after a heading keeps both parts.
        let heading = parse_links("[[Note#H1#H2\\|Alias]]");
        assert_eq!(heading[0].target, "Note");
        assert_eq!(heading[0].heading.as_deref(), Some("H1#H2"));
        assert_eq!(heading[0].alias.as_deref(), Some("Alias"));
        assert!(heading[0].alias_escaped);
    }
}

#[cfg(test)]
mod heading_path_tests {
    use super::*;

    #[test]
    fn nested_heading_paths_follow_the_hierarchy_and_target_the_deepest() {
        let src = "# One\n\n## Shared\n\ntext\n\n# Two\n\n## Shared\n\n### Deep\n\n## Other\n";
        let first = src.find("## Shared").unwrap();
        let second = src.find("# Two").unwrap() + "# Two\n\n".len();
        let deep = src.find("### Deep").unwrap();
        assert_eq!(heading_offset(src, "One#Shared"), Some(first));
        assert_eq!(heading_offset(src, "Two#Shared"), Some(second));
        assert_eq!(heading_offset(src, "Two#Shared#Deep"), Some(deep));
        assert_eq!(jump_offset(src, "two#shared#deep"), Some(deep));
        // A heading under the wrong parent does not resolve.
        assert_eq!(heading_offset(src, "One#Deep"), None);
        // Single-heading behaviour still picks the first matching text.
        assert_eq!(heading_offset(src, "shared"), Some(first));
        assert_eq!(
            jump_offset(src, "Other"),
            Some(src.find("## Other").unwrap())
        );
        // Sibling headings end the previous subtree.
        assert_eq!(heading_offset(src, "Deep#Other"), None);
    }

    #[test]
    fn nested_heading_paths_ignore_frontmatter_and_fences_and_fold_unicode() {
        let src =
            "---\ntitle: x\n# Fake\n---\n# CAFÉ\n## 日本語\n```\n# Big\n## Café\n```\n## Café\n";
        let cafe = src.find("# CAFÉ").unwrap();
        let cjk = src.find("## 日本語").unwrap();
        let body_cafe = src.rfind("## Café").unwrap();
        assert_eq!(heading_offset(src, "café"), Some(cafe));
        assert_eq!(heading_offset(src, "CAFÉ#日本語"), Some(cjk));
        assert_eq!(jump_offset(src, "café#日本語"), Some(cjk));
        assert_eq!(heading_offset(src, "CAFÉ#Café"), Some(body_cafe));
        assert_eq!(heading_offset(src, "Fake"), None);
        assert_eq!(heading_offset(src, "Big"), None);
        assert_eq!(heading_offset(src, "CAFÉ#Big"), None);
    }
}

#[cfg(test)]
mod completion_tests {
    use super::*;

    #[test]
    fn unclosed_link_detects_the_query_and_ignores_codes_and_closed_links() {
        let src = "text [[ind";
        assert_eq!(unclosed_link(src, src.len()), Some((5, "ind".to_owned())));
        // A closed link is not a candidate, but a later open one is.
        let src = "[[Done]] then [[in";
        assert_eq!(unclosed_link(src, src.len()), Some((14, "in".to_owned())));
        // Inline code and fenced blocks never trigger.
        let src = "`[[Not` and [[Yes";
        assert_eq!(unclosed_link(src, src.len()), Some((12, "Yes".to_owned())));
        let src = "```\n[[Fenced\n```\n[[Open";
        assert_eq!(unclosed_link(src, src.len()), Some((17, "Open".to_owned())));
        let src = "```\n[[Fenced";
        assert_eq!(unclosed_link(src, src.len()), None);
        let src = "```[[Fence opener";
        assert_eq!(unclosed_link(src, src.len()), None);
        // Headings and aliases are not note-name queries.
        let src = "[[Note#Head";
        assert_eq!(unclosed_link(src, src.len()), None);
        let src = "[[Note|Alias";
        assert_eq!(unclosed_link(src, src.len()), None);
        // A newline before the caret starts a fresh line.
        let src = "[[Open\nplain";
        assert_eq!(unclosed_link(src, src.len()), None);
    }

    #[test]
    fn headings_find_atx_lines_outside_fences_case_insensitively() {
        let src = "# Top\n\ntext\n\n## Second ##\n\n```\n# Not\n```\n";
        assert_eq!(heading_offset(src, "top"), Some(0));
        assert_eq!(heading_offset(src, "Second"), Some(13));
        assert_eq!(
            heading_offset(src, "not"),
            None,
            "fenced lines are not headings"
        );
        assert_eq!(heading_offset(src, "absent"), None);
        let all = headings(src);
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(all[1], (13, "Second".to_owned()));
        // A trailing hash that is not a closing sequence is part of the title.
        assert_eq!(headings("## C#\n")[0].1, "C#");
        assert_eq!(heading_offset("## C#\n", "C#"), Some(0));
        assert_eq!(headings("#\n"), Vec::new());
    }

    #[test]
    fn block_ids_jump_to_the_line_and_skip_fences() {
        let src =
            "A paragraph ^alpha\n\n- [ ] Fix the sync bug ^card-7f2\n\nquoted line\n\n^alone\n";
        assert_eq!(block_offset(src, "alpha"), Some(0));
        assert_eq!(block_offset(src, "^alpha"), Some(0));
        let card = src.find("- [ ]").unwrap();
        assert_eq!(block_offset(src, "card-7f2"), Some(card));
        assert_eq!(jump_offset(src, "^card-7f2"), Some(card));
        // An id on its own line names the block before it.
        let quoted = src.find("quoted line").unwrap();
        assert_eq!(block_offset(src, "alone"), Some(quoted));
        assert_eq!(block_offset(src, "card"), None, "a prefix is not the id");
        assert_eq!(block_offset(src, "nope"), None);
        assert_eq!(block_offset(src, ""), None);
        // The same id inside a fence is not a block; the one after it is.
        let fenced = "```\ntext ^hidden\n```\nreal ^hidden\n";
        assert_eq!(
            block_offset(fenced, "hidden"),
            Some(fenced.find("real").unwrap())
        );
        // A heading fragment still resolves as a heading.
        assert_eq!(jump_offset("# Top\n", "Top"), Some(0));
        assert_eq!(jump_offset("# Top\n", "^missing"), None);
    }
}

#[cfg(test)]
mod frontmatter_tests {
    use super::*;

    #[test]
    fn frontmatter_comments_and_block_ids_are_not_indexed() {
        let source =
            "---\n# status: draft\ntitle: Example ^meta\n---\n# Real heading\n\nBody ^body-id\n";
        let heading_at = source.find("# Real heading").unwrap();
        let block_at = source.find("Body ^body-id").unwrap();
        assert_eq!(
            headings(source),
            vec![(heading_at, "Real heading".to_owned())],
            "YAML comments are not headings"
        );
        assert_eq!(heading_offset(source, "status: draft"), None);
        assert_eq!(jump_offset(source, "status: draft"), None);
        assert_eq!(heading_offset(source, "Real heading"), Some(heading_at));
        assert_eq!(jump_offset(source, "Real heading"), Some(heading_at));
        assert_eq!(
            block_anchors(source),
            vec![(block_at, "body-id".to_owned())],
            "YAML values are not block anchors"
        );
        assert_eq!(block_offset(source, "meta"), None);
        assert_eq!(jump_offset(source, "^meta"), None);
        assert_eq!(block_offset(source, "body-id"), Some(block_at));
        assert_eq!(jump_offset(source, "^body-id"), Some(block_at));
    }

    #[test]
    fn body_offsets_after_frontmatter_are_absolute() {
        let source = "---\ntitle: Example\r\n---\r\n\r\n## Second ^sec\r\n\r\n^alone\r\n";
        let second = source.find("## Second").unwrap();
        assert_eq!(headings(source), vec![(second, "Second ^sec".to_owned())]);
        assert_eq!(heading_offset(source, "Second ^sec"), Some(second));
        assert_eq!(block_offset(source, "sec"), Some(second));
        assert_eq!(block_offset(source, "alone"), Some(second));
        assert_eq!(
            block_anchors(source),
            vec![(second, "sec".to_owned()), (second, "alone".to_owned()),]
        );
    }

    #[test]
    fn leading_thematic_break_keeps_the_whole_file_as_body() {
        let source = "---\nfirst #one\n---\n# Real\n\nline ^one\n";
        assert_eq!(Frontmatter::parse(source).body_start(), 0);
        assert_eq!(headings(source).len(), 1);
        assert_eq!(
            heading_offset(source, "Real"),
            Some(source.find("# Real").unwrap())
        );
        assert_eq!(headings("---\nfirst #one\n---"), Vec::new());
        let blocks = "---\nfirst #one\n---\nline ^one\n";
        assert_eq!(
            block_anchors(blocks),
            vec![(blocks.find("line ^one").unwrap(), "one".to_owned())]
        );
    }
}
