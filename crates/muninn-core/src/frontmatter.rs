//! A minimal, read-only reader for a note's leading frontmatter.
//!
//! `docs/kanban-format.md` section 9 and the Kanban slices need a few values
//! from the YAML block at the top of a note (a board's `kanban-plugin`, a
//! note's `tags`, a linked note's metadata). Muninn has no YAML dependency,
//! so this reader understands only the flat shape both Obsidian and people
//! write: `key: value` (including an empty value), quoted values with standard
//! double-quoted escapes, `|` / `>` block scalars, `- item` lists, `[a, b]`
//! flow lists, comments, CRLF and a leading byte-order mark.
//!
//! Anything nested (an indented `key:`, a map inside a list) is ignored; it is
//! not rewritten and no caller writes through this reader. Unsupported YAML
//! shapes keep their raw text rather than being silently mangled. The reader
//! keeps the byte offset where the block ends so a body scanner can skip it.

/// One frontmatter value, as far as the flat shape goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrontmatterValue {
    /// A scalar, unquoted and with its comment removed.
    Text(String),
    /// The items of a `- item` or `[a, b]` list, in order.
    List(Vec<String>),
}

/// The frontmatter block of a note, or an empty one when the note has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frontmatter {
    entries: Vec<(String, FrontmatterValue)>,
    body_start: usize,
}

impl Frontmatter {
    /// Read the block at the start of `source`. A source without a leading
    /// `---` line, or whose block never closes, has no frontmatter.
    #[must_use]
    pub fn parse(source: &str) -> Self {
        let start = if source.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        let Some((first, used)) = next_line(source, start) else {
            return Self::default();
        };
        if first.trim_end() != "---" {
            return Self::default();
        }
        let lines = collect_lines(source, start + used);
        let mut entries = Vec::new();
        // A leading `---` is also a thematic break. The block is frontmatter
        // only when at least one line reads as `key: value`; otherwise the
        // whole file is body (section 7's the-break case).
        let mut saw_key = false;
        let mut index = 0;
        while let Some(&(line, end)) = lines.get(index) {
            index += 1;
            if line.trim_end() == "---" || line.trim_end() == "..." {
                return if saw_key {
                    Self {
                        entries: finish_entries(entries),
                        body_start: end,
                    }
                } else {
                    Self::default()
                };
            }
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            // A list item belongs to the previous key whether it is indented
            // (`  - work`) or not (`- work`); both are common in frontmatter.
            let trimmed = line.trim_start();
            if trimmed.starts_with('-') {
                add_list_item(&mut entries, trimmed);
                continue;
            }
            if line.starts_with(' ') || line.starts_with('\t') {
                // A nested map or other indented line: flat reading ignores it.
                continue;
            }
            let Some((key, raw)) = key_value(line) else {
                continue;
            };
            saw_key = true;
            let value = match block_scalar_header(raw) {
                Some(header) => {
                    let content = block_scalar_content(&lines, &mut index, header.indent);
                    Some(FrontmatterValue::Text(block_scalar(
                        &content,
                        header.style,
                        header.chomp,
                    )))
                }
                None => (!raw.is_empty()).then(|| parse_value(raw)),
            };
            entries.push((key.to_owned(), value));
        }
        // An unterminated block is ordinary text, like a line `---` that
        // never closes: the note is read as a body, not as frontmatter.
        Self::default()
    }

    /// Byte offset where the note's body starts (after the closing line).
    /// Zero when there is no frontmatter.
    #[must_use]
    pub fn body_start(&self) -> usize {
        self.body_start
    }

    /// The value for `key`. A repeated key keeps its first value.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&FrontmatterValue> {
        self.entries
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    /// Every entry in file order, with its first spelling and value. A
    /// reader that needs all keys (card metadata, slice 11) uses this; the
    /// values are the flat reading described in the module docs.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &FrontmatterValue)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value))
    }

    /// A scalar value for `key`; a list is not a scalar.
    #[must_use]
    pub fn text(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(FrontmatterValue::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// A list value for `key`. A scalar is not a list.
    #[must_use]
    pub fn list(&self, key: &str) -> Option<&[String]> {
        match self.get(key) {
            Some(FrontmatterValue::List(items)) => Some(items),
            _ => None,
        }
    }

    /// True when the note has no frontmatter or an empty block.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One line without its `\n`/`\r\n`, and the bytes it used including the
/// ending.
fn next_line(source: &str, at: usize) -> Option<(&str, usize)> {
    let rest = source.get(at..)?;
    if rest.is_empty() {
        return None;
    }
    match rest.find('\n') {
        Some(end) => {
            let line = &rest[..end];
            Some((line.strip_suffix('\r').unwrap_or(line), end + 1))
        }
        None => Some((rest.strip_suffix('\r').unwrap_or(rest), rest.len())),
    }
}

/// Lines after the opening `---`, each paired with the byte offset just after
/// its line ending, so a block scalar can consume continuations in place.
fn collect_lines(source: &str, start: usize) -> Vec<(&str, usize)> {
    let mut lines = Vec::new();
    let mut at = start;
    while let Some((body, used)) = next_line(source, at) {
        at += used;
        let closing = body.trim_end() == "---" || body.trim_end() == "...";
        lines.push((body, at));
        if closing {
            break;
        }
    }
    lines
}

/// Split a flat `key: value` line. `foo:: bar` is an inline field, not
/// `foo: : bar` frontmatter.
fn key_value(line: &str) -> Option<(&str, &str)> {
    let colon = line.find(':')?;
    if line.as_bytes().get(colon + 1) == Some(&b':') {
        return None;
    }
    let key = line[..colon].trim();
    if key.is_empty() || key.contains(char::is_whitespace) {
        return None;
    }
    Some((key, line[colon + 1..].trim()))
}

/// A present key with nothing after `:` is still an entry, with an empty text
/// value, so `owner:` and `owner: ""` agree.
fn finish_entries(
    entries: Vec<(String, Option<FrontmatterValue>)>,
) -> Vec<(String, FrontmatterValue)> {
    entries
        .into_iter()
        .map(|(key, value)| {
            (
                key,
                value.unwrap_or_else(|| FrontmatterValue::Text(String::new())),
            )
        })
        .collect()
}

fn add_list_item(entries: &mut [(String, Option<FrontmatterValue>)], item: &str) {
    let Some(item) = item.strip_prefix('-') else {
        return;
    };
    if !item.is_empty() && !item.starts_with(char::is_whitespace) {
        return;
    }
    let Some((_, slot)) = entries.last_mut() else {
        return;
    };
    let text = parse_scalar(item);
    match slot {
        Some(FrontmatterValue::List(items)) => items.push(text),
        Some(FrontmatterValue::Text(_)) => {
            // A scalar followed by list items is malformed; keep the scalar.
        }
        None => *slot = Some(FrontmatterValue::List(vec![text])),
    }
}

fn parse_value(raw: &str) -> FrontmatterValue {
    let raw = strip_comment(raw).trim();
    if let Some(inner) = raw
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return FrontmatterValue::List(flow_items(inner));
    }
    FrontmatterValue::Text(unquote(raw))
}

#[derive(Clone, Copy)]
enum BlockStyle {
    Literal,
    Folded,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Chomp {
    Clip,
    Strip,
    Keep,
}

#[derive(Clone, Copy)]
struct BlockHeader {
    style: BlockStyle,
    chomp: Chomp,
    /// Explicit indentation indicator (`1`..=`9`), when present.
    indent: Option<usize>,
}

/// Recognise a YAML block scalar header: `|` or `>`, optionally followed by
/// one indentation indicator (`1`..=`9`) and/or one chomping indicator
/// (`-` or `+`) in either order, then a comment or end of line.
fn block_scalar_header(raw: &str) -> Option<BlockHeader> {
    let header = strip_comment(raw).trim();
    let mut chars = header.chars();
    let style = match chars.next()? {
        '|' => BlockStyle::Literal,
        '>' => BlockStyle::Folded,
        _ => return None,
    };
    let mut chomp = Chomp::Clip;
    let mut indent = None;
    for c in chars {
        match c {
            '-' if chomp == Chomp::Clip => chomp = Chomp::Strip,
            '+' if chomp == Chomp::Clip => chomp = Chomp::Keep,
            '1'..='9' if indent.is_none() => indent = Some((c as u8 - b'0') as usize),
            _ => return None,
        }
    }
    Some(BlockHeader {
        style,
        chomp,
        indent,
    })
}

/// Consume the blank and indented lines belonging to a block scalar, removing
/// the block indentation from each content line. A line indented less than the
/// block ends it and is left for the outer loop.
fn block_scalar_content(
    lines: &[(&str, usize)],
    index: &mut usize,
    indent: Option<usize>,
) -> Vec<String> {
    let mut content = Vec::new();
    let mut indent = indent;
    while let Some(&(candidate, _)) = lines.get(*index) {
        let spaces = candidate.bytes().take_while(|&b| b == b' ').count();
        // A tab is content, not a blank line, and a column-0 key ends the
        // block even before the indentation has been inferred.
        let blank = candidate.bytes().all(|b| matches!(b, b' ' | b'\r'));
        let block_indent = indent.unwrap_or(spaces.max(1));
        if !blank && spaces < block_indent {
            break;
        }
        content.push(candidate[block_indent.min(spaces)..].to_owned());
        if !blank {
            indent = Some(block_indent);
        }
        *index += 1;
    }
    content
}

fn has_leading_ws(line: &str) -> bool {
    line.starts_with([' ', '\t'])
}

/// Assemble a block scalar from its content lines with the block indentation
/// already removed. `chomp` controls the trailing line breaks: clip keeps one,
/// strip keeps none, keep preserves every blank line.
fn block_scalar(content: &[String], style: BlockStyle, chomp: Chomp) -> String {
    let last = content.iter().rposition(|line| !line.is_empty());
    let (body, trailing_blanks) = match last {
        Some(index) => (&content[..=index], content.len() - 1 - index),
        None => (&[][..], content.len()),
    };
    let mut text = match style {
        BlockStyle::Literal => body.join("\n"),
        BlockStyle::Folded => fold_lines(body),
    };
    if body.is_empty() {
        let mut out = String::new();
        if chomp == Chomp::Keep {
            for _ in 0..trailing_blanks {
                out.push('\n');
            }
        }
        return out;
    }
    match chomp {
        Chomp::Strip => {}
        Chomp::Clip => text.push('\n'),
        Chomp::Keep => {
            text.push('\n');
            for _ in 0..trailing_blanks {
                text.push('\n');
            }
        }
    }
    text
}

/// YAML folded scalar: a break between two ordinary lines folds to a space;
/// blank lines contribute one newline each (two when a blank run borders a
/// more-indented line, whose adjacent breaks are never folded).
fn fold_lines(lines: &[String]) -> String {
    let mut out = String::new();
    let mut index = 0;
    while let Some(line) = lines.get(index) {
        if line.is_empty() {
            out.push('\n');
            index += 1;
            continue;
        }
        out.push_str(line);
        let Some(next) = ((index + 1)..lines.len()).find(|&at| !lines[at].is_empty()) else {
            break;
        };
        let blanks = next - index - 1;
        let breaks = if has_leading_ws(line) || has_leading_ws(&lines[next]) {
            blanks + 1
        } else {
            blanks
        };
        for _ in 0..breaks {
            out.push('\n');
        }
        if breaks == 0 {
            out.push(' ');
        }
        index = next;
    }
    out
}

/// Split a flow list on commas that are not inside quotes.
fn flow_items(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut item = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in inner.chars() {
        if escaped {
            item.push(c);
            escaped = false;
            continue;
        }
        match quote {
            Some(mark) => {
                if c == '\\' && mark == '"' {
                    // Keep the backslash so `parse_scalar` / `unquote` can
                    // decode the escape (or preserve an unsupported one).
                    item.push(c);
                    escaped = true;
                } else {
                    if c == mark {
                        quote = None;
                    }
                    item.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    item.push(c);
                }
                ',' => {
                    items.push(parse_scalar(&item));
                    item.clear();
                }
                _ => item.push(c),
            },
        }
    }
    items.push(parse_scalar(&item));
    items.retain(|item| !item.is_empty());
    items
}

/// Remove a YAML comment: `#` at the start or after whitespace, outside
/// quotes.
fn strip_comment(raw: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (at, c) in raw.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match quote {
            Some(mark) => {
                if c == '\\' && mark == '"' {
                    escaped = true;
                } else if c == mark {
                    quote = None;
                }
            }
            None => match c {
                '\'' | '"' => quote = Some(c),
                '#' if at == 0 || raw[..at].ends_with(char::is_whitespace) => {
                    return raw[..at].trim_end();
                }
                _ => {}
            },
        }
    }
    raw.trim_end()
}

/// Decode YAML double-quoted escapes; single-quoted `''` becomes `'`.
/// Unsupported escapes keep their backslash and characters verbatim.
fn unquote(raw: &str) -> String {
    let raw = raw.trim();
    let Some(first) = raw.chars().next() else {
        return String::new();
    };
    if raw.len() < 2 || !raw.ends_with(first) || !matches!(first, '"' | '\'') {
        return raw.to_owned();
    }
    let inner = &raw[1..raw.len() - 1];
    if first == '\'' {
        return inner.replace("''", "'");
    }
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(esc) => push_escape(&mut out, &mut chars, esc),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn push_escape(out: &mut String, chars: &mut std::iter::Peekable<std::str::Chars<'_>>, esc: char) {
    let simple = match esc {
        '0' => Some('\0'),
        'a' => Some('\x07'),
        'b' => Some('\x08'),
        't' | '\t' => Some('\t'),
        'n' => Some('\n'),
        'v' => Some('\x0b'),
        'f' => Some('\x0c'),
        'r' => Some('\r'),
        'e' => Some('\x1b'),
        ' ' => Some(' '),
        '"' => Some('"'),
        '/' => Some('/'),
        '\\' => Some('\\'),
        'N' => Some('\u{0085}'),
        '_' => Some('\u{00a0}'),
        'L' => Some('\u{2028}'),
        'P' => Some('\u{2029}'),
        _ => None,
    };
    match simple {
        Some(c) => out.push(c),
        None => push_hex_escape(out, chars, esc),
    }
}

fn push_hex_escape(
    out: &mut String,
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    esc: char,
) {
    let digits = match esc {
        'x' => 2,
        'u' => 4,
        'U' => 8,
        _ => {
            out.push('\\');
            out.push(esc);
            return;
        }
    };
    let hex: String = chars.clone().take(digits).collect();
    if hex.len() != digits || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        out.push('\\');
        out.push(esc);
        return;
    }
    for _ in 0..digits {
        chars.next();
    }
    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
        Some(c) => out.push(c),
        None => {
            out.push('\\');
            out.push(esc);
            out.push_str(&hex);
        }
    }
}

fn parse_scalar(raw: &str) -> String {
    unquote(strip_comment(raw.trim()).trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar(source: &str, key: &str) -> String {
        Frontmatter::parse(source)
            .text(key)
            .unwrap_or_else(|| panic!("missing key {key}"))
            .to_owned()
    }

    #[test]
    fn a_scalar_quoted_list_and_absent_key() {
        let source = "---\ntitle: Board\nkanban-plugin: \"board\"\ntags: [alpha, \"beta gamma\"]\nlist:\n  - one\n  - 'two'\n---\nbody\n";
        let front = Frontmatter::parse(source);
        assert_eq!(front.text("title"), Some("Board"));
        assert_eq!(front.text("kanban-plugin"), Some("board"));
        assert_eq!(
            front.list("tags"),
            Some(&["alpha".to_owned(), "beta gamma".to_owned()][..])
        );
        assert_eq!(
            front.list("list"),
            Some(&["one".to_owned(), "two".to_owned()][..])
        );
        assert!(front.get("absent").is_none());
        assert_eq!(&source[front.body_start()..], "body\n");
    }

    #[test]
    fn comments_blank_lines_crlf_and_a_bom() {
        let source = "\u{feff}---\r\n# a comment\r\n\r\ntags: one, two # trailing\r\nother: \"x # y\"\r\n---\r\n";
        let front = Frontmatter::parse(source);
        assert_eq!(front.text("tags"), Some("one, two"));
        assert_eq!(front.text("other"), Some("x # y"));
        assert_eq!(&source[front.body_start()..], "");
    }

    #[test]
    fn list_items_belong_to_the_previous_key_with_or_without_indent() {
        let flat = "---\ntags:\n- work\n- home/garden\n---\n";
        let front = Frontmatter::parse(flat);
        assert_eq!(
            front.list("tags"),
            Some(&["work".to_owned(), "home/garden".to_owned()][..])
        );
        let indented = "---\ntags:\n  - work\n  - home/garden\n---\n";
        let front = Frontmatter::parse(indented);
        assert_eq!(
            front.list("tags"),
            Some(&["work".to_owned(), "home/garden".to_owned()][..])
        );
    }

    #[test]
    fn a_leading_thematic_break_is_not_frontmatter_without_a_key() {
        let source = "---\nfirst #one\n---\nsecond #two\n";
        let front = Frontmatter::parse(source);
        assert!(front.is_empty());
        assert_eq!(front.body_start(), 0, "the whole file is body");
    }

    #[test]
    fn nested_maps_are_ignored_and_never_rewritten() {
        let source = "---\nouter:\n  inner: value\n  - kept\ntags: work\n---\n";
        let front = Frontmatter::parse(source);
        assert_eq!(front.text("outer"), None);
        assert_eq!(
            front.list("outer"),
            Some(&["kept".to_owned()][..]),
            "a list item under an empty key is the flat reading"
        );
        assert_eq!(front.text("tags"), Some("work"));
    }

    #[test]
    fn a_double_colon_line_is_an_inline_field_not_frontmatter() {
        let source = "---\n[foo:: real]\nfoo:: break\n---\nbody\n";
        let front = Frontmatter::parse(source);
        assert!(
            front.is_empty(),
            "`foo::` is not the flat `key: value` shape"
        );
        assert_eq!(front.body_start(), 0, "the break is ordinary body text");
        assert_eq!(
            Frontmatter::parse("---\nfoo: a::b\n---\n").text("foo"),
            Some("a::b")
        );
    }

    #[test]
    fn no_frontmatter_or_an_unterminated_one_is_read_as_a_body() {
        assert!(Frontmatter::parse("just a body\n").is_empty());
        assert_eq!(Frontmatter::parse("# Heading\n").body_start(), 0);
        let open = "---\ntitle: x\nno close\n";
        assert!(Frontmatter::parse(open).is_empty());
        assert_eq!(Frontmatter::parse(open).body_start(), 0);
    }

    #[test]
    fn empty_values_stay_in_entries_and_match_quoted_empty() {
        let alone = Frontmatter::parse("---\nowner:\n---\n");
        assert!(!alone.is_empty());
        assert_eq!(alone.iter().count(), 1);
        assert_eq!(alone.text("owner"), Some(""));
        assert!(alone.get("absent").is_none());

        let source = "---\nowner:\ntitle: \"\"\n---\nBody\n---\nnot: frontmatter\n...\n";
        let front = Frontmatter::parse(source);
        assert!(!front.is_empty());
        assert_eq!(
            front.get("owner"),
            Some(&FrontmatterValue::Text(String::new()))
        );
        assert_eq!(front.text("owner"), Some(""));
        assert_eq!(front.text("title"), Some(""));
        assert_eq!(front.list("owner"), None, "an empty text is not a list");
        assert_eq!(
            front.iter().collect::<Vec<_>>(),
            vec![
                ("owner", &FrontmatterValue::Text(String::new())),
                ("title", &FrontmatterValue::Text(String::new())),
            ],
            "file order is kept"
        );
        assert_eq!(
            &source[front.body_start()..],
            "Body\n---\nnot: frontmatter\n...\n"
        );
    }

    #[test]
    fn first_occurrence_wins_even_when_the_first_value_is_empty() {
        let empty_first = Frontmatter::parse("---\nowner:\nowner: later\n---\n");
        assert_eq!(empty_first.text("owner"), Some(""));
        assert_eq!(
            empty_first.iter().map(|(key, _)| key).collect::<Vec<_>>(),
            ["owner", "owner"],
            "duplicates stay in file order; the first one wins for lookups"
        );
        assert_eq!(
            Frontmatter::parse("---\nowner: first\nowner:\n---\n").text("owner"),
            Some("first")
        );
    }

    #[test]
    fn an_empty_key_still_takes_following_list_items() {
        let front = Frontmatter::parse("---\ntags:\n  - work\n  - home\n---\n");
        assert_eq!(
            front.list("tags"),
            Some(&["work".to_owned(), "home".to_owned()][..])
        );
    }

    #[test]
    fn flow_list_items_keep_escape_backslashes_for_unquote() {
        let source = "---\ntags: [\"a\\tb\", \"e\\qf\", \"c\\\\d\", \"say \\\"hi\\\"\"]\n---\n";
        assert_eq!(
            Frontmatter::parse(source).list("tags"),
            Some(
                &[
                    "a\tb".to_owned(),
                    "e\\qf".to_owned(),
                    "c\\d".to_owned(),
                    "say \"hi\"".to_owned(),
                ][..]
            )
        );
    }

    #[test]
    fn quoted_scalars_decode_escapes_and_keep_unsupported_ones() {
        let cases = [
            ("title: \"Line\\nBreak\"", "title", "Line\nBreak"),
            ("path: \"C:\\temp\"", "path", "C:\temp"),
            ("quotes: \"a\\\"b\\\\c\\/d\"", "quotes", "a\"b\\c/d"),
            (
                "controls: \"\\b\\f\\r\\t\\0\\a\\v\\e\"",
                "controls",
                "\x08\x0c\r\t\0\x07\x0b\x1b",
            ),
            ("unicode: \"\\u00e9\\U0001F600\\x41\"", "unicode", "é😀A"),
            (
                "specials: \"\\N\\_\\L\\P\\ \"",
                "specials",
                "\u{0085}\u{00a0}\u{2028}\u{2029} ",
            ),
            ("a: 'it''s'", "a", "it's"),
            ("b: 'C:\\temp'", "b", r"C:\temp"),
            ("c: ''", "c", ""),
            (
                "odd: \"\\q \\u12 \\U00110000 \\uD800\"",
                "odd",
                "\\q \\u12 \\U00110000 \\uD800",
            ),
            ("trailing: \"abc\\\"", "trailing", "abc\\"),
            ("tab: \"a\\\tb\"", "tab", "a\tb"),
        ];
        for (line, key, expected) in cases {
            assert_eq!(
                scalar(&format!("---\n{line}\n---\n"), key),
                expected,
                "{line}"
            );
        }
    }

    #[test]
    fn literal_block_scalars_read_indented_lines_and_chomping() {
        let cases = [
            ("|\n  Line one\n  Line two\n", "Line one\nLine two\n"),
            ("|-\n  Line one\n  Line two\n", "Line one\nLine two"),
            ("|+\n  Line one\n\n", "Line one\n\n"),
            (
                "|2 # note\n  Line one\n  Line two\n",
                "Line one\nLine two\n",
            ),
            ("|-\n  a\n    indented\n  b\n", "a\n  indented\nb"),
            ("|-\n  a\n    \n  b\n", "a\n  \nb"),
            ("|-\n  \tfirst\n  second\n", "\tfirst\nsecond"),
            ("|foo\n  ignored\n", "|foo"),
            ("\"|\"\n", "|"),
        ];
        for (yaml, expected) in cases {
            let source = format!("---\ndescription: {yaml}---\nBody\n");
            let front = Frontmatter::parse(&source);
            assert_eq!(front.text("description"), Some(expected), "{yaml}");
            assert_eq!(&source[front.body_start()..], "Body\n");
        }
        let crlf = "---\r\ndescription: |\r\n  Line one\r\nnext: value\r\n---\r\nBody\r\n";
        let front = Frontmatter::parse(crlf);
        assert_eq!(front.text("description"), Some("Line one\n"));
        assert_eq!(front.text("next"), Some("value"));
        assert_eq!(&crlf[front.body_start()..], "Body\r\n");
        assert!(!front.is_empty());
    }

    #[test]
    fn a_tab_line_or_empty_gap_after_a_header_does_not_swallow_the_next_key() {
        let source = "---\ndescription: |-\n  \t\nnext: value\n---\n";
        let front = Frontmatter::parse(source);
        assert_eq!(front.text("description"), Some("\t"));
        assert_eq!(front.text("next"), Some("value"));
        assert_eq!(&source[front.body_start()..], "");

        let gap = "---\ndescription: |-\n\nnext: value\n---\n";
        let front = Frontmatter::parse(gap);
        assert_eq!(front.text("description"), Some(""));
        assert_eq!(front.text("next"), Some("value"));
    }

    #[test]
    fn folded_block_scalars_fold_breaks_and_keep_blank_or_indented_lines() {
        let cases = [
            (">\n  Line one\n  Line two\n", "Line one Line two\n"),
            (">-\n  Line one\n  Line two\n", "Line one Line two"),
            (">+\n  one\n\n", "one\n\n"),
            (">\n  a\n  b\n\n  c\n", "a b\nc\n"),
            (">\n  a\n    indented\n  b\n", "a\n  indented\nb\n"),
            (">-\n  a\n\n    code\n\n  b\n", "a\n\n  code\n\nb"),
        ];
        for (yaml, expected) in cases {
            let source = format!("---\nsummary: {yaml}---\n");
            assert_eq!(scalar(&source, "summary"), expected, "{yaml}");
        }
    }
}
