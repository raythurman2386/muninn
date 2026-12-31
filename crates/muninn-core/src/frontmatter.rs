//! A minimal reader and byte-preserving flat editor for a note's leading
//! frontmatter.
//!
//! `docs/kanban-format.md` section 9 and the Kanban slices need a few values
//! from the YAML block at the top of a note (a board's `kanban-plugin`, a
//! note's `tags`, a linked note's metadata). Muninn has no YAML dependency,
//! so this reader understands only the flat shape both Obsidian and people
//! write: `key: value` (including an empty value), quoted values with standard
//! double-quoted escapes, `|` / `>` block scalars, `- item` lists, `[a, b]`
//! flow lists, comments, CRLF and a leading byte-order mark.
//!
//! Anything nested (an indented `key:`, a map inside a list) is ignored by the
//! reader. [`set_property`] and [`remove_property`] only rewrite a flat
//! top-level scalar line; nested maps, block scalars, block lists and other
//! unknown shapes are refused with [`FrontmatterEditError::UnsupportedShape`]
//! rather than silently mangled. Every other byte of the note (other keys,
//! comments, unknown YAML, list/block text, line endings, BOM, body and the
//! closing delimiter) is preserved exactly. The reader keeps the byte offset
//! where the block ends so a body scanner can skip it.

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
            if let Some(mark) = raw.chars().next().filter(|c| matches!(c, '"' | '\''))
                && quote_open_after(&raw[mark.len_utf8()..], mark)
            {
                while let Some(&(next_line, _)) = lines.get(index) {
                    if next_line.trim_end() == "---" || next_line.trim_end() == "..." {
                        break;
                    }
                    index += 1;
                    if !quote_open_after(next_line, mark) {
                        break;
                    }
                }
            }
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

/// Why a frontmatter edit was refused.
///
/// Every variant leaves the caller's source untouched: [`set_property`] and
/// [`remove_property`] return a new `String` only on success.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrontmatterEditError {
    /// The property key is empty or contains whitespace, a control character
    /// or a colon, or starts with a YAML indicator (`#` or `-`) that would
    /// change how the line is read.
    InvalidKey,
    /// More than one top-level line declares the target key. Updating or
    /// removing one of them would be ambiguous, so the edit is refused.
    DuplicateKey,
    /// The target key is nested, or its value is a block scalar, block list,
    /// flow map, anchor/alias/tag or another shape this flat editor will not
    /// rewrite.
    UnsupportedShape,
}

impl std::fmt::Display for FrontmatterEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrontmatterEditError::InvalidKey => f.write_str("the frontmatter key is not valid"),
            FrontmatterEditError::DuplicateKey => {
                f.write_str("the frontmatter key appears more than once")
            }
            FrontmatterEditError::UnsupportedShape => {
                f.write_str("the frontmatter property has a nested or unsupported shape")
            }
        }
    }
}

impl std::error::Error for FrontmatterEditError {}

/// Set or add a flat top-level frontmatter property, preserving all other
/// bytes.
///
/// Updating an existing flat scalar replaces only the value bytes on that
/// line: the key spelling, spacing around the colon, a trailing comment, the
/// line ending, comments and unknown YAML around it, the body and the closing
/// delimiter stay byte-for-byte identical. Adding a missing key inserts
/// `key: value` immediately before the closing delimiter using the block's
/// line-ending style. When the source has no frontmatter, a new `---`/`---`
/// block is prepended before the body (after a leading BOM), using the
/// source's newline style (LF when there is none).
///
/// A value that cannot be a plain YAML scalar — empty, leading or trailing
/// whitespace, a control character or newline, `#`, `: `, a YAML indicator
/// start, or a string that looks like a boolean, null or number — is emitted
/// as double-quoted YAML with escapes; every other value is written plain.
///
/// Duplicate top-level keys, nested occurrences of `key`, and block scalars,
/// block lists, flow maps or anchor/alias/tag values are refused with
/// [`FrontmatterEditError`]. A leading `---` block with no key lines is
/// treated as frontmatter only when it contains nothing but comments and blank
/// lines (an empty block); a leading thematic break with other content is
/// ordinary body text. An unterminated `---` opener is also treated as body.
///
/// # Errors
///
/// [`FrontmatterEditError::InvalidKey`] for an empty or malformed key,
/// [`FrontmatterEditError::DuplicateKey`] when the target key repeats at top
/// level, or [`FrontmatterEditError::UnsupportedShape`] when the target is
/// nested or has a shape this flat editor will not rewrite.
pub fn set_property(source: &str, key: &str, value: &str) -> Result<String, FrontmatterEditError> {
    validate_key(key)?;
    let formatted = format_scalar(value);
    let Some(block) = find_edit_block(source) else {
        return Ok(prepend_block(source, key, &formatted));
    };
    let found = locate_key(&block.content, key)?;
    if let Some(top) = found.target {
        if entry_unsupported(&block.content, &top, found.next_index) {
            return Err(FrontmatterEditError::UnsupportedShape);
        }
        let line = block.content[top.index];
        let updated = render_updated_line(line.text, top.colon, &formatted);
        let mut out = String::with_capacity(source.len() + updated.len());
        out.push_str(&source[..line.start]);
        out.push_str(&updated);
        out.push_str(line.newline);
        out.push_str(&source[line.end..]);
        return Ok(out);
    }
    if found.nested {
        return Err(FrontmatterEditError::UnsupportedShape);
    }
    let newline = block_newline(&block);
    let line = format!("{key}: {formatted}{newline}");
    let mut out = String::with_capacity(source.len() + line.len());
    out.push_str(&source[..block.close.start]);
    out.push_str(&line);
    out.push_str(&source[block.close.start..]);
    Ok(out)
}

/// Remove a flat top-level frontmatter property, preserving all other bytes.
///
/// Removing a flat scalar (or a single-line flow list) deletes only that
/// line, including its line ending and any inline comment; every other line,
/// comment, delimiter, BOM, line ending and the body stay byte-for-byte
/// identical. Removing an absent key, or removing from a note without
/// frontmatter, is an idempotent success that returns the source unchanged.
/// Removing the last property leaves the empty `---`/`---` delimiters (and any
/// standalone comments) in place rather than deleting bytes; the existing
/// reader treats a key-less block as body until another property is added,
/// while [`set_property`] recognizes such a comment-only block and inserts
/// into it again.
///
/// # Errors
///
/// [`FrontmatterEditError::InvalidKey`] for an empty or malformed key,
/// [`FrontmatterEditError::DuplicateKey`] when the target key repeats at top
/// level, or [`FrontmatterEditError::UnsupportedShape`] when the target is
/// nested or has a shape this flat editor will not rewrite.
pub fn remove_property(source: &str, key: &str) -> Result<String, FrontmatterEditError> {
    validate_key(key)?;
    let Some(block) = find_edit_block(source) else {
        return Ok(source.to_owned());
    };
    let found = locate_key(&block.content, key)?;
    if let Some(top) = found.target {
        if entry_unsupported(&block.content, &top, found.next_index) {
            return Err(FrontmatterEditError::UnsupportedShape);
        }
        let line = block.content[top.index];
        let mut out = String::with_capacity(source.len() - (line.end - line.start));
        out.push_str(&source[..line.start]);
        out.push_str(&source[line.end..]);
        return Ok(out);
    }
    if found.nested {
        return Err(FrontmatterEditError::UnsupportedShape);
    }
    Ok(source.to_owned())
}

fn validate_key(key: &str) -> Result<(), FrontmatterEditError> {
    if key.is_empty()
        || key.starts_with([
            '#', '-', '?', ':', ',', '[', ']', '{', '}', '&', '*', '!', '|', '>', '\'', '"', '%',
            '@', '`',
        ])
        || key.starts_with("...")
        || key
            .chars()
            .any(|c| c == ':' || c.is_whitespace() || c.is_control())
    {
        return Err(FrontmatterEditError::InvalidKey);
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct EditLine<'a> {
    start: usize,
    text: &'a str,
    newline: &'a str,
    end: usize,
}

struct EditBlock<'a> {
    open_newline: &'a str,
    content: Vec<EditLine<'a>>,
    close: EditLine<'a>,
}

fn edit_lines(source: &str, from: usize) -> Vec<EditLine<'_>> {
    let mut lines = Vec::new();
    let mut at = from;
    while at < source.len() {
        let rest = &source[at..];
        if let Some(offset) = rest.find('\n') {
            let raw_end = at + offset;
            let line_part = &source[at..raw_end];
            let (text, newline_start) = match line_part.strip_suffix('\r') {
                Some(text) => (text, raw_end - 1),
                None => (line_part, raw_end),
            };
            let end = raw_end + 1;
            lines.push(EditLine {
                start: at,
                text,
                newline: &source[newline_start..end],
                end,
            });
            at = end;
        } else {
            let (text, newline_start) = match rest.strip_suffix('\r') {
                Some(text) => (text, at + text.len()),
                None => (rest, at + rest.len()),
            };
            let end = source.len();
            lines.push(EditLine {
                start: at,
                text,
                newline: &source[newline_start..end],
                end,
            });
            at = end;
        }
    }
    lines
}

fn find_edit_block(source: &str) -> Option<EditBlock<'_>> {
    let bom_len = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let lines = edit_lines(source, bom_len);
    let first = *lines.first()?;
    if first.text.trim_end() != "---" {
        return None;
    }
    let mut content = Vec::new();
    let mut close = None;
    for line in lines.into_iter().skip(1) {
        if line.text.trim_end() == "---" || line.text.trim_end() == "..." {
            close = Some(line);
            break;
        }
        content.push(line);
    }
    let close = close?;
    let saw_key = !top_keys(&content).is_empty();
    let only_comments_or_blank = content
        .iter()
        .all(|line| line.text.trim().is_empty() || line.text.trim_start().starts_with('#'));
    if !saw_key && !only_comments_or_blank {
        return None;
    }
    Some(EditBlock {
        open_newline: first.newline,
        content,
        close,
    })
}

fn block_newline<'a>(block: &EditBlock<'a>) -> &'a str {
    if !block.open_newline.is_empty() {
        return block.open_newline;
    }
    if !block.close.newline.is_empty() {
        return block.close.newline;
    }
    for line in &block.content {
        if !line.newline.is_empty() {
            return line.newline;
        }
    }
    "\n"
}

fn source_newline(source: &str) -> &'static str {
    match source.find('\n') {
        Some(at) if at > 0 && source.as_bytes()[at - 1] == b'\r' => "\r\n",
        _ => "\n",
    }
}

fn prepend_block(source: &str, key: &str, formatted: &str) -> String {
    let bom_len = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let body = &source[bom_len..];
    let newline = source_newline(body);
    let mut out = String::with_capacity(source.len() + key.len() + formatted.len() + 16);
    out.push_str(&source[..bom_len]);
    out.push_str("---");
    out.push_str(newline);
    out.push_str(key);
    out.push_str(": ");
    out.push_str(formatted);
    out.push_str(newline);
    out.push_str("---");
    out.push_str(newline);
    out.push_str(body);
    out
}

#[derive(Clone, Copy)]
struct TopKey<'a> {
    index: usize,
    key: &'a str,
    colon: usize,
}

struct KeyLocation<'a> {
    target: Option<TopKey<'a>>,
    next_index: usize,
    nested: bool,
}

fn locate_key<'a>(
    content: &[EditLine<'a>],
    key: &str,
) -> Result<KeyLocation<'a>, FrontmatterEditError> {
    let keys = top_keys(content);
    let mut target = None;
    for (position, top) in keys.iter().enumerate() {
        if top.key == key {
            if target.is_some() {
                return Err(FrontmatterEditError::DuplicateKey);
            }
            target = Some((position, *top));
        }
    }
    if let Some((position, top)) = target {
        let next_index = keys
            .get(position + 1)
            .map_or(content.len(), |next| next.index);
        return Ok(KeyLocation {
            target: Some(top),
            next_index,
            nested: false,
        });
    }
    let mut ranges = block_scalar_ranges(content, &keys);
    ranges.extend(quoted_scalar_ranges(content));
    let flow = flow_collection_ranges(content);
    let nested = content.iter().enumerate().any(|(index, line)| {
        let inside_flow = flow
            .iter()
            .any(|&(start, end)| index >= start && index < end);
        if inside_flow {
            key_value(line.text.trim_start()).is_some_and(|(found, _)| found == key)
        } else {
            !line_in_ranges(index, &ranges) && nested_key_matches(line.text, key)
        }
    });
    Ok(KeyLocation {
        target: None,
        next_index: 0,
        nested,
    })
}

fn top_keys<'a>(content: &[EditLine<'a>]) -> Vec<TopKey<'a>> {
    let quoted = quoted_scalar_ranges(content);
    let flow = flow_collection_ranges(content);
    content
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            if line_in_ranges(index, &quoted) || line_in_ranges(index, &flow) {
                return None;
            }
            let trimmed = line.text.trim_start();
            if line.text.trim().is_empty()
                || trimmed.starts_with('#')
                || trimmed.starts_with('-')
                || line.text.starts_with([' ', '\t'])
            {
                return None;
            }
            let (key, colon) = split_key_line(line.text)?;
            Some(TopKey { index, key, colon })
        })
        .collect()
}

/// Line ranges (excluding their opening key line) that belong to a quoted
/// scalar spanning more than one line. YAML lets a double- or single-quoted
/// value continue on later lines; those lines are content, not top-level keys.
fn quoted_scalar_ranges(content: &[EditLine<'_>]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < content.len() {
        let line = &content[index];
        let trimmed = line.text.trim_start();
        if line.text.trim().is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with('-')
            || line.text.starts_with([' ', '\t'])
        {
            index += 1;
            continue;
        }
        let Some((_, colon)) = split_key_line(line.text) else {
            index += 1;
            continue;
        };
        let after_colon = &line.text[colon + 1..];
        let raw = after_colon.trim_start();
        let Some(mark) = raw.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            index += 1;
            continue;
        };
        let quote_at = line.text.len() - raw.len();
        if !quote_open_after(&line.text[quote_at + mark.len_utf8()..], mark) {
            index += 1;
            continue;
        }
        let start = index + 1;
        let mut end = start;
        while end < content.len() {
            if !quote_open_after(content[end].text, mark) {
                end += 1;
                break;
            }
            end += 1;
        }
        ranges.push((start, end));
        index = end.max(index + 1);
    }
    ranges
}

/// Line ranges (excluding their opening key line) that belong to a flow
/// collection opened on that line and continuing past it. Non-conforming YAML
/// can place a later `key: value` line inside an unclosed `[`/`{`; those lines
/// are content of the opening key, not top-level keys.
fn flow_collection_ranges(content: &[EditLine<'_>]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < content.len() {
        let line = &content[index];
        let trimmed = line.text.trim_start();
        if line.text.trim().is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with('-')
            || line.text.starts_with([' ', '\t'])
        {
            index += 1;
            continue;
        }
        let Some((_, colon)) = split_key_line(line.text) else {
            index += 1;
            continue;
        };
        let raw = line.text[colon + 1..].trim_start();
        if !raw.starts_with(['[', '{']) {
            index += 1;
            continue;
        }
        let (mut balance, quote_open) = flow_balance(raw);
        if balance <= 0 || quote_open {
            index += 1;
            continue;
        }
        let start = index + 1;
        let mut end = start;
        while end < content.len() && balance > 0 {
            let (delta, _) = flow_balance(content[end].text);
            balance += delta;
            end += 1;
        }
        ranges.push((start, end));
        index = end;
    }
    ranges
}

/// Net count of `[`/`{` minus `]`/`}` outside quotes and comments on one line,
/// and whether a quote remained open at the line end.
fn flow_balance(text: &str) -> (isize, bool) {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut balance = 0isize;
    for (at, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(mark) = quote {
            if c == '\\' && mark == '"' {
                escaped = true;
            } else if c == mark {
                quote = None;
            }
            continue;
        }
        if c == '#' && (at == 0 || text[..at].ends_with(char::is_whitespace)) {
            break;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '[' | '{' => balance += 1,
            ']' | '}' => balance -= 1,
            _ => {}
        }
    }
    (balance, quote.is_some())
}

fn quote_open_after(text: &str, mark: char) -> bool {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if mark == '"' && c == '\\' {
            chars.next();
            continue;
        }
        if c == mark {
            if mark == '\'' && chars.peek() == Some(&'\'') {
                chars.next();
                continue;
            }
            return false;
        }
    }
    true
}

fn block_scalar_ranges(content: &[EditLine<'_>], keys: &[TopKey<'_>]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for top in keys {
        let line = &content[top.index];
        let raw = line.text[top.colon + 1..].trim();
        let Some(header) = block_scalar_header(raw) else {
            continue;
        };
        let mut indent = header.indent;
        let mut at = top.index + 1;
        while let Some(line) = content.get(at) {
            let spaces = line.text.bytes().take_while(|&b| b == b' ').count();
            let blank = line.text.bytes().all(|b| matches!(b, b' ' | b'\r'));
            let block_indent = indent.unwrap_or(spaces.max(1));
            if !blank && spaces < block_indent {
                break;
            }
            if !blank {
                indent = Some(block_indent);
            }
            at += 1;
        }
        ranges.push((top.index + 1, at));
    }
    ranges
}

fn line_in_ranges(index: usize, ranges: &[(usize, usize)]) -> bool {
    ranges
        .iter()
        .any(|&(start, end)| index >= start && index < end)
}

fn entry_unsupported(content: &[EditLine<'_>], top: &TopKey<'_>, next_index: usize) -> bool {
    let line = &content[top.index];
    let raw = line.text[top.colon + 1..].trim();
    if block_scalar_header(raw).is_some() {
        return true;
    }
    let value = strip_comment(raw).trim();
    if value.starts_with(['|', '>', '{', '&', '*', '!', '%', '@', '`']) {
        return true;
    }
    if value.starts_with('[') && flow_balance(value).0 > 0 {
        return true;
    }
    for line in &content[top.index + 1..next_index] {
        if line.text.trim().is_empty() || line.text.trim_start().starts_with('#') {
            continue;
        }
        if line.text.starts_with([' ', '\t']) {
            return true;
        }
        if line.text.trim_start().starts_with('-') {
            return true;
        }
        // Any other unindented line before the next top-level key is malformed.
        return true;
    }
    false
}

fn nested_key_matches(text: &str, key: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix('-') {
        return (rest.is_empty() || rest.starts_with(char::is_whitespace))
            && key_value(rest.trim_start()).is_some_and(|(found, _)| found == key);
    }
    text.starts_with([' ', '\t']) && key_value(trimmed).is_some_and(|(found, _)| found == key)
}

fn comment_offset(raw: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut at_value_start = true;
    let mut flow_depth = 0usize;
    let mut at_flow_item_start = false;
    for (at, c) in raw.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(mark) = quote {
            if c == '\\' && mark == '"' {
                escaped = true;
            } else if c == mark {
                quote = None;
            }
            continue;
        }
        match c {
            '#' if at == 0 || raw[..at].ends_with(char::is_whitespace) => return Some(at),
            '\'' | '"' if at_value_start || at_flow_item_start => {
                quote = Some(c);
                at_value_start = false;
                at_flow_item_start = false;
            }
            '[' | '{' if at_value_start || flow_depth > 0 => {
                flow_depth += 1;
                at_value_start = false;
                at_flow_item_start = true;
            }
            ']' | '}' if flow_depth > 0 => {
                flow_depth -= 1;
                at_value_start = false;
                at_flow_item_start = false;
            }
            ',' if flow_depth > 0 => {
                at_value_start = false;
                at_flow_item_start = true;
            }
            c if c.is_whitespace() => {}
            _ => {
                at_value_start = false;
                at_flow_item_start = false;
            }
        }
    }
    None
}

fn render_updated_line(line: &str, colon: usize, formatted: &str) -> String {
    let prefix = &line[..=colon];
    let after = &line[colon + 1..];
    let trimmed_start = after.trim_start_matches([' ', '\t']);
    let leading = &after[..after.len() - trimmed_start.len()];
    let sep = if leading.is_empty() { " " } else { leading };
    let mut out = String::with_capacity(line.len() + formatted.len());
    out.push_str(prefix);
    out.push_str(sep);
    out.push_str(formatted);
    if let Some(at) = comment_offset(trimmed_start) {
        let before = &trimmed_start[..at];
        let before_trimmed = before.trim_end_matches([' ', '\t']);
        let comment_ws = &before[before_trimmed.len()..];
        let comment = &trimmed_start[at..];
        if comment_ws.is_empty() {
            out.push(' ');
        } else {
            out.push_str(comment_ws);
        }
        out.push_str(comment);
    } else {
        let rest_trimmed = trimmed_start.trim_end_matches([' ', '\t']);
        out.push_str(&trimmed_start[rest_trimmed.len()..]);
    }
    out
}

fn format_scalar(value: &str) -> String {
    if scalar_needs_quotes(value) {
        quote_scalar(value)
    } else {
        value.to_owned()
    }
}

fn has_yaml_special_chars(value: &str) -> bool {
    value.chars().any(|c| {
        c.is_control() || matches!(c, '"' | '\'' | '\\' | '\u{0085}' | '\u{2028}' | '\u{2029}')
    })
}

fn has_ambiguous_colon_or_comment(value: &str) -> bool {
    for (at, c) in value.char_indices() {
        if c == '#' {
            return true;
        }
        if c == ':' {
            let next = value[at + c.len_utf8()..].chars().next();
            let prev = value[..at].chars().next_back();
            if next.is_none()
                || next.is_some_and(char::is_whitespace)
                || prev.is_none()
                || prev.is_some_and(char::is_whitespace)
            {
                return true;
            }
        }
    }
    false
}

fn starts_with_yaml_indicator(value: &str) -> bool {
    value.starts_with([
        '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@',
        '`',
    ]) || value.starts_with("...")
}

fn scalar_needs_quotes(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let first = value.chars().next().unwrap_or_default();
    let last = value.chars().last().unwrap_or_default();
    if first.is_whitespace() || last.is_whitespace() || has_yaml_special_chars(value) {
        return true;
    }
    if starts_with_yaml_indicator(value) || has_ambiguous_colon_or_comment(value) {
        return true;
    }
    looks_like_yaml_keyword(value) || looks_like_yaml_number(value)
}

fn looks_like_yaml_keyword(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "true"
            | "false"
            | "yes"
            | "no"
            | "on"
            | "off"
            | "y"
            | "n"
            | "null"
            | "~"
            | ".nan"
            | ".inf"
            | "-.inf"
            | "+.inf"
    )
}

fn looks_like_yaml_number(value: &str) -> bool {
    let unsigned = value
        .strip_prefix('+')
        .or_else(|| value.strip_prefix('-'))
        .unwrap_or(value);
    if unsigned.is_empty() {
        return false;
    }
    let lower = unsigned.to_ascii_lowercase();
    if matches!(lower.as_str(), ".inf" | ".nan" | "inf" | "nan" | "infinity") {
        return true;
    }
    if let Some(rest) = lower.strip_prefix("0x") {
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_hexdigit() || c == '_');
    }
    if let Some(rest) = lower.strip_prefix("0o") {
        return !rest.is_empty() && rest.chars().all(|c| matches!(c, '0'..='7' | '_'));
    }
    if let Some(rest) = lower.strip_prefix("0b") {
        return !rest.is_empty() && rest.chars().all(|c| matches!(c, '0' | '1' | '_'));
    }
    if value.parse::<i128>().is_ok()
        || value.parse::<u128>().is_ok()
        || value.parse::<f64>().is_ok()
    {
        return true;
    }
    let without_underscores: String = value.chars().filter(|&c| c != '_').collect();
    without_underscores.len() < value.len()
        && !without_underscores.is_empty()
        && (without_underscores.parse::<f64>().is_ok()
            || without_underscores.parse::<i128>().is_ok())
}

fn quote_scalar(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\0' => out.push_str("\\0"),
            '\x07' => out.push_str("\\a"),
            '\x08' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\x0b' => out.push_str("\\v"),
            '\x0c' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\x1b' => out.push_str("\\e"),
            '\u{0085}' => out.push_str("\\N"),
            '\u{2028}' => out.push_str("\\L"),
            '\u{2029}' => out.push_str("\\P"),
            c if c.is_control() => {
                let point = c as u32;
                if point <= 0xFF {
                    out.push_str(&format!("\\x{point:02X}"));
                } else if point <= 0xFFFF {
                    out.push_str(&format!("\\u{point:04X}"));
                } else {
                    out.push_str(&format!("\\U{point:08X}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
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

/// Split a flat `key: value` line, returning the key and the colon's byte
/// offset. `foo:: bar` is an inline field, not `foo: : bar` frontmatter.
fn split_key_line(line: &str) -> Option<(&str, usize)> {
    let colon = line.find(':')?;
    if line.as_bytes().get(colon + 1) == Some(&b':') {
        return None;
    }
    let key = line[..colon].trim();
    if key.is_empty() || key.contains(char::is_whitespace) {
        return None;
    }
    Some((key, colon))
}

fn key_value(line: &str) -> Option<(&str, &str)> {
    let (key, colon) = split_key_line(line)?;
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
    match comment_offset(raw) {
        Some(at) => raw[..at].trim_end(),
        None => raw.trim_end(),
    }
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

#[cfg(test)]
mod edit_tests {
    use super::*;

    #[test]
    fn property_edits_update_add_and_remove_only_the_target_line() {
        let source = "---\ntitle: Old\n# keep\ntags: [a, b] # list note\ncustom: |\n  block\n  text\nalpha: one\n---\nBody\n\n---\nnot: front\n";
        let updated = set_property(source, "title", "New").expect("update");
        assert_eq!(updated, source.replacen("title: Old", "title: New", 1));

        let added = set_property(&updated, "status", "draft").expect("add");
        assert_eq!(
            added,
            updated.replacen("---\nBody", "status: draft\n---\nBody", 1)
        );
        assert_eq!(
            &added[Frontmatter::parse(&added).body_start()..],
            "Body\n\n---\nnot: front\n"
        );

        let removed = remove_property(&added, "title").expect("remove");
        let expected = "---\n# keep\ntags: [a, b] # list note\ncustom: |\n  block\n  text\nalpha: one\nstatus: draft\n---\nBody\n\n---\nnot: front\n";
        assert_eq!(removed, expected);
        let front = Frontmatter::parse(&removed);
        assert_eq!(front.text("title"), None);
        assert_eq!(front.text("status"), Some("draft"));
        assert_eq!(
            front.list("tags"),
            Some(&["a".to_owned(), "b".to_owned()][..])
        );
        assert_eq!(front.text("custom"), Some("block\ntext\n"));
    }

    #[test]
    fn updating_preserves_key_spacing_and_inline_comments() {
        let source = "---\ntitle :   Old   # keep me\nowner: x\n---\nBody\n";
        let updated = set_property(source, "title", "New").expect("update");
        assert_eq!(
            updated,
            "---\ntitle :   New   # keep me\nowner: x\n---\nBody\n"
        );

        let no_space = set_property("---\nkey:Old # c\n---\n", "key", "New").expect("update");
        assert_eq!(no_space, "---\nkey: New # c\n---\n");

        let empty_comment = set_property("---\nkey:   # c\n---\n", "key", "New").expect("update");
        assert_eq!(empty_comment, "---\nkey:   New # c\n---\n");

        let flow = set_property("---\ntags: [a, b] # c\n---\n", "tags", "work").expect("update");
        assert_eq!(flow, "---\ntags: work # c\n---\n");
    }

    #[test]
    fn values_are_quoted_only_when_needed_and_round_trip() {
        let cases = [
            ("Board", "Board"),
            ("hello world", "hello world"),
            ("café 秘密", "café 秘密"),
            ("", "\"\""),
            (" padded ", "\" padded \""),
            ("a: b", "\"a: b\""),
            ("a # b", "\"a # b\""),
            ("line\nbreak", "\"line\\nbreak\""),
            ("tab\there", "\"tab\\there\""),
            ("quote \" and \\", "\"quote \\\" and \\\\\""),
            ("true", "\"true\""),
            ("FALSE", "\"FALSE\""),
            ("null", "\"null\""),
            ("~", "\"~\""),
            ("42", "\"42\""),
            ("-3.5", "\"-3.5\""),
            ("0x10", "\"0x10\""),
            ("1_000", "\"1_000\""),
            ("[a, b]", "\"[a, b]\""),
            ("#tag", "\"#tag\""),
            ("*alias", "\"*alias\""),
            ("&anchor", "\"&anchor\""),
            ("!tag", "\"!tag\""),
            ("https://example.com/a", "https://example.com/a"),
            ("\u{0085}", "\"\\N\""),
            ("\u{2028}", "\"\\L\""),
            ("a\u{0007}b", "\"a\\ab\""),
            ("\0", "\"\\0\""),
            ("a\u{0080}b", "\"a\\x80b\""),
        ];
        for (value, formatted) in cases {
            let source = "---\nold: keep\n---\nBody\n";
            let updated = set_property(source, "prop", value).expect("set");
            assert_eq!(
                updated,
                format!("---\nold: keep\nprop: {formatted}\n---\nBody\n"),
                "{value:?}"
            );
            assert_eq!(
                Frontmatter::parse(&updated).text("prop"),
                Some(value),
                "{value:?}"
            );
        }
    }

    #[test]
    fn adding_without_frontmatter_preserves_bom_and_body() {
        let source = "Just a body\n---\nmore\n";
        let added = set_property(source, "title", "Hello").expect("add");
        assert_eq!(added, "---\ntitle: Hello\n---\nJust a body\n---\nmore\n");

        let bom = "\u{feff}# Heading\n";
        let added_bom = set_property(bom, "title", "Hello").expect("add");
        assert_eq!(added_bom, "\u{feff}---\ntitle: Hello\n---\n# Heading\n");

        assert_eq!(
            set_property("", "k", "v").expect("empty body"),
            "---\nk: v\n---\n"
        );

        let crlf = "Body\r\nsecond\r\n";
        assert_eq!(
            set_property(crlf, "k", "v").expect("crlf body"),
            "---\r\nk: v\r\n---\r\nBody\r\nsecond\r\n"
        );
    }

    #[test]
    fn crlf_bom_comments_and_order_are_preserved() {
        let source =
            "\u{feff}---\r\n# top\r\nz: last\r\ntitle: Old # note\r\n# bottom\r\n---\r\nBody\r\n";
        let updated = set_property(source, "title", "New").expect("update");
        assert_eq!(
            updated,
            "\u{feff}---\r\n# top\r\nz: last\r\ntitle: New # note\r\n# bottom\r\n---\r\nBody\r\n"
        );
        let added = set_property(&updated, "first", "one").expect("add");
        assert_eq!(
            added,
            "\u{feff}---\r\n# top\r\nz: last\r\ntitle: New # note\r\n# bottom\r\nfirst: one\r\n---\r\nBody\r\n"
        );
        let removed = remove_property(&added, "title").expect("remove");
        assert_eq!(
            removed,
            "\u{feff}---\r\n# top\r\nz: last\r\n# bottom\r\nfirst: one\r\n---\r\nBody\r\n"
        );
    }

    #[test]
    fn nested_block_scalar_list_flow_map_and_duplicate_shapes_are_refused() {
        let nested = "---\nouter:\n  inner: value\nflat: ok\n---\nBody\n";
        assert_eq!(
            set_property(nested, "outer", "x"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        assert_eq!(
            remove_property(nested, "outer"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        assert_eq!(
            set_property(nested, "inner", "x"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        assert_eq!(
            remove_property(nested, "inner"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        assert_eq!(
            set_property(nested, "flat", "fine").expect("unrelated flat key"),
            nested.replacen("flat: ok", "flat: fine", 1)
        );

        let block = "---\ndesc: |\n  title: not a key\n  more\nnext: x\n---\n";
        assert_eq!(
            set_property(block, "desc", "x"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        assert_eq!(
            remove_property(block, "desc"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        assert_eq!(
            set_property(block, "title", "real").expect("title outside block scalar"),
            block.replacen("next: x", "next: x\ntitle: real", 1)
        );

        let list = "---\ntags:\n  - one\n  - two\nother: x\n---\n";
        assert_eq!(
            set_property(list, "tags", "x"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        assert_eq!(
            remove_property(list, "tags"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        let unindented = "---\ntags:\n- one\n- two\n---\n";
        assert_eq!(
            set_property(unindented, "tags", "x"),
            Err(FrontmatterEditError::UnsupportedShape)
        );

        let flow_map = "---\nmeta: {a: b}\n---\n";
        assert_eq!(
            set_property(flow_map, "meta", "x"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        assert_eq!(
            remove_property(flow_map, "meta"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        let anchor = "---\na: &anchor value\n---\n";
        assert_eq!(
            set_property(anchor, "a", "x"),
            Err(FrontmatterEditError::UnsupportedShape)
        );

        let dup = "---\ntitle: one\ntitle: two\nother: x\n---\n";
        assert_eq!(
            set_property(dup, "title", "x"),
            Err(FrontmatterEditError::DuplicateKey)
        );
        assert_eq!(
            remove_property(dup, "title"),
            Err(FrontmatterEditError::DuplicateKey)
        );
        assert_eq!(
            set_property(dup, "other", "fine").expect("unrelated flat key"),
            dup.replacen("other: x", "other: fine", 1)
        );
    }

    #[test]
    fn last_property_removal_leaves_delimiters_and_can_be_set_again() {
        let source = "---\ntitle: x\n---\nBody\n";
        let removed = remove_property(source, "title").expect("remove");
        assert_eq!(removed, "---\n---\nBody\n");
        assert_eq!(
            Frontmatter::parse(&removed).body_start(),
            0,
            "the existing reader treats a key-less block as body"
        );
        let added = set_property(&removed, "title", "ok").expect("add again");
        assert_eq!(added, "---\ntitle: ok\n---\nBody\n");

        let commented = "---\n# keep\ntitle: x\n---\nBody\n";
        let removed = remove_property(commented, "title").expect("remove");
        assert_eq!(removed, "---\n# keep\n---\nBody\n");
        let added = set_property(&removed, "title", "ok").expect("add again");
        assert_eq!(added, "---\n# keep\ntitle: ok\n---\nBody\n");

        assert_eq!(remove_property(source, "absent").expect("absent"), source);
        assert_eq!(
            remove_property("Body\n", "absent").expect("no frontmatter"),
            "Body\n"
        );
    }

    #[test]
    fn invalid_keys_are_refused() {
        for key in [
            "",
            "a b",
            " a",
            "a\tb",
            "a:b",
            "a\nb",
            "a\u{0000}b",
            "#tag",
            "-tag",
        ] {
            assert_eq!(
                set_property("Body\n", key, "v"),
                Err(FrontmatterEditError::InvalidKey),
                "{key:?}"
            );
            assert_eq!(
                remove_property("Body\n", key),
                Err(FrontmatterEditError::InvalidKey),
                "{key:?}"
            );
        }
    }

    #[test]
    fn thematic_break_unterminated_and_unicode_round_trip() {
        let thematic = "---\nfirst #one\n---\nsecond\n";
        let added = set_property(thematic, "title", "café").expect("add");
        assert_eq!(added, format!("---\ntitle: café\n---\n{thematic}"));

        let open = "---\ntitle: x\nno close\n";
        assert_eq!(
            set_property(open, "status", "ok").expect("add before malformed body"),
            format!("---\nstatus: ok\n---\n{open}")
        );
        assert_eq!(remove_property(open, "status").expect("remove"), open);

        let source = "---\n标题: 旧\n---\nBody\n";
        let updated = set_property(source, "标题", "新").expect("unicode key");
        assert_eq!(updated, "---\n标题: 新\n---\nBody\n");
        assert_eq!(Frontmatter::parse(&updated).text("标题"), Some("新"));
    }

    #[test]
    fn multiline_quoted_scalar_content_is_not_a_top_level_key() {
        let source = "---\ndesc: \"line\nstatus: draft\nnext: text\nend\"\n---\nBody\n";
        let parsed = Frontmatter::parse(source);
        assert_eq!(parsed.get("status"), None, "status is inside desc");
        assert_eq!(parsed.get("next"), None);
        assert_eq!(remove_property(source, "status").unwrap(), source);
        assert_eq!(
            set_property(source, "desc", "x"),
            Err(FrontmatterEditError::UnsupportedShape)
        );
        let added = set_property(source, "status", "x").unwrap();
        assert!(
            added.ends_with("end\"\nstatus: x\n---\nBody\n"),
            "a real status key is appended after the quoted scalar: {added:?}"
        );
    }

    #[test]
    fn multiline_flow_collections_refuse_edits_to_their_lines() {
        for source in [
            "---\ntags: [\nstatus: draft]\nother: x\n---\n",
            "---\ntags: [a,\nstatus: draft]\nother: x\n---\n",
        ] {
            for key in ["tags", "status"] {
                assert_eq!(
                    set_property(source, key, "New"),
                    Err(FrontmatterEditError::UnsupportedShape),
                    "{key} in {source:?}"
                );
                assert_eq!(
                    remove_property(source, key),
                    Err(FrontmatterEditError::UnsupportedShape),
                    "{key} in {source:?}"
                );
            }
            let other = set_property(source, "other", "later").unwrap();
            assert_eq!(other, source.replacen("other: x", "other: later", 1));
        }
    }

    #[test]
    fn plain_scalars_with_brackets_remain_editable() {
        let source = "---\ntitle: Hello [world\nstatus: draft\n---\n";
        let title = set_property(source, "title", "New").unwrap();
        assert_eq!(title, "---\ntitle: New\nstatus: draft\n---\n");
        let status = set_property(source, "status", "ready").unwrap();
        assert_eq!(status, "---\ntitle: Hello [world\nstatus: ready\n---\n");
        assert_eq!(
            remove_property(source, "status").unwrap(),
            "---\ntitle: Hello [world\n---\n"
        );
    }

    #[test]
    fn commas_outside_flow_lists_do_not_start_quotes() {
        let source = "---\ntitle: Hello, \"world # keep\n---\n";
        let front = Frontmatter::parse(source);
        assert_eq!(front.text("title"), Some("Hello, \"world"));
        assert_eq!(
            set_property(source, "title", "new").unwrap(),
            "---\ntitle: new # keep\n---\n"
        );
    }

    #[test]
    fn apostrophes_in_plain_scalars_keep_the_trailing_comment() {
        let source = "---\ntitle: Bob's note # keep me\n---\n";
        assert_eq!(
            set_property(source, "title", "new").unwrap(),
            "---\ntitle: new # keep me\n---\n"
        );
    }

    #[test]
    fn quoted_flow_list_items_keep_hashes_and_plain_apostrophes_stay_quoted_out() {
        let source = "---\ntags: [\"release # one\", work]\ntitle: Bob's note # keep\n---\n";
        let front = Frontmatter::parse(source);
        assert_eq!(
            front.list("tags"),
            Some(&["release # one".to_owned(), "work".to_owned()][..])
        );
        assert_eq!(front.text("title"), Some("Bob's note"));
    }

    #[test]
    fn keys_requiring_yaml_syntax_are_refused() {
        for key in [
            "[broken", "{map", "'quoted", "&anchor", "*alias", "!tag", ">fold",
        ] {
            assert_eq!(
                set_property("Body\n", key, "v"),
                Err(FrontmatterEditError::InvalidKey),
                "{key:?}"
            );
        }
    }
}
