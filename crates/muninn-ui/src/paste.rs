//! #111: pasting into the Write editor.
//!
//! Rune hands a focused field's `on_input_paste` hook every form the clipboard
//! holds (`ClipboardContent`): plain text, and sanitised HTML when the source
//! offered it. [`paste_into`] turns that into one Markdown insertion:
//!
//! - a single http(s) URL over a non-empty selection becomes
//!   `[selection](url)`; with no selection it stays plain text;
//! - otherwise HTML becomes Markdown (headings, lists, links, emphasis,
//!   paragraphs and line breaks) through [`html_to_markdown`];
//! - everything else — no HTML, blank HTML, or HTML that would produce the
//!   plain text already there — returns `false`, leaving Rune's ordinary
//!   plain-text paste (and its already-Markdown text) untouched.
//!
//! Every insertion goes through [`TextEdit::insert`], which replaces the
//! selection and records one undo step in the field's history, so the normal
//! autosave/`⌘S` path sees it like any other edit.

use rune::{ClipboardContent, TextEdit};

/// The longest clipboard text still treated as a single pasted URL.
const MAX_URL: usize = 2048;

/// Maximum cells a table may expand to (GTE row padding multiplies columns by
/// rows). Beyond this the table falls back to plain text rows so a small HTML
/// fragment cannot allocate a giant Markdown table.
const MAX_TABLE_CELLS: usize = 10_000;

/// Maximum estimated Markdown bytes for a table and maximum bytes emitted by
/// the plain-text table fallback.
const MAX_TABLE_BYTES: usize = 1_048_576;

/// Paste the clipboard into the note editor at the selection.
///
/// Returns `true` when this took the paste (one undo step), and `false` when
/// the caller should let Rune paste the plain text as it does today.
pub(crate) fn paste_into(edit: &mut TextEdit, content: &ClipboardContent) -> bool {
    let text = content.text();
    if let Some(url) = single_url(text) {
        if edit.range().0 != edit.range().1 {
            let label = link_label(edit.selected());
            if !label.is_empty() {
                edit.insert(&format!("[{label}]({})", escape_url(url)));
                return true;
            }
        }
        // A URL with no selection keeps today's plain-text paste. Declining
        // also stops a copied link's HTML form wrapping it in Markdown.
        return false;
    }
    let Some(html) = content.html() else {
        return false;
    };
    let Some(markdown) = html_to_markdown(html) else {
        return false;
    };
    // HTML that says no more than the plain item keeps the plain paste, so a
    // styled code editor's copy is not reflowed or re-escaped.
    if markdown == text {
        return false;
    }
    edit.insert(&markdown);
    true
}

/// The single http(s) URL `text` holds, trimmed, or `None`.
///
/// Requires one token: no whitespace or control characters anywhere, a
/// `http://` or `https://` scheme, and a host. A sentence that merely contains
/// a link is not a URL.
pub(crate) fn single_url(text: &str) -> Option<&str> {
    let url = text.trim();
    if url.is_empty() || url.len() > MAX_URL {
        return None;
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() || host.starts_with('.') {
        return None;
    }
    Some(url)
}

/// Convert an HTML clipboard fragment to Markdown.
///
/// Keeps headings (`h1`–`h6`), unordered and ordered lists (nested included),
/// links (`<a href>`), images (`<img src alt>`), emphasis (`b`/`strong`,
/// `i`/`em`, `s`/`del`), paragraphs, line breaks, blockquotes, rules, tables,
/// task-list checkboxes, and `<pre>`/`<code>` blocks. Other tags are dropped
/// and their text kept; literal Markdown punctuation in the text is escaped so
/// a page's characters are not read back as formatting.
///
/// Returns `None` for blank or text-less HTML, so the caller keeps the
/// clipboard's plain item unchanged.
pub(crate) fn html_to_markdown(html: &str) -> Option<String> {
    if html.trim().is_empty() {
        return None;
    }
    let mut out = Markdown::default();
    out.run(tokenize(html));
    out.finish()
}

/// Called for an `<li>`'s start: the marker its first line gets.
fn item_marker(ordered: bool, next: &mut usize) -> String {
    if ordered {
        let number = *next;
        *next += 1;
        format!("{number}. ")
    } else {
        "- ".to_owned()
    }
}

/// One link label: whitespace runs collapse to a space, and the characters
/// that would end the label early are escaped.
fn link_label(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        if matches!(ch, '\\' | '[' | ']') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// A Markdown link destination. A URL holding whitespace or parentheses uses
/// the `<...>` form so the link does not end early.
fn escape_url(url: &str) -> String {
    let url = url.trim();
    if url.contains([' ', '(', ')', '<', '>']) {
        format!("<{url}>")
    } else {
        url.to_owned()
    }
}

// ---------------------------------------------------------------------------
// HTML tokenizer
// ---------------------------------------------------------------------------

/// A tag kept whole, or text with its entities decoded.
enum Token {
    Text(String),
    Open {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    Close(String),
}

/// Elements whose whole content is dropped (they cannot carry note text, and
/// their contents are code or styling, not prose).
const SKIP_WITH_CONTENT: &[&str] = &[
    "script", "style", "template", "noscript", "title", "textarea",
];

fn tokenize(html: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while i < html.len() {
        let rest = &html[i..];
        let Some(lt) = rest.find('<') else {
            text.push_str(rest);
            break;
        };
        if lt > 0 {
            text.push_str(&rest[..lt]);
            i += lt;
            continue;
        }
        // Text before a tag belongs before it in the output, not after every tag.
        if !text.is_empty() {
            tokens.push(Token::Text(decode_entities(&text)));
            text.clear();
        }
        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            i += end + 3;
        } else if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            text.push_str(&rest[9..end]);
            i += end + 3;
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            let Some(end) = rest.find('>') else { break };
            i += end + 1;
        } else if rest.starts_with("</") {
            let Some(end) = rest.find('>') else { break };
            let name = rest[2..end].trim().to_ascii_lowercase();
            if !name.is_empty() {
                tokens.push(Token::Close(name));
            }
            i += end + 1;
        } else if rest.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic) {
            // `parse_open` gets the tag from its name, without the `<`.
            let Some(tag) = parse_open(&rest[1..]) else {
                text.push('<');
                i += 1;
                continue;
            };
            i += 1 + tag.len;
            if SKIP_WITH_CONTENT.contains(&tag.name.as_str()) {
                i += skip_element(&html[i..], &tag.name);
            } else {
                tokens.push(Token::Open {
                    name: tag.name,
                    attrs: tag.attrs,
                    self_closing: tag.self_closing,
                });
            }
        } else {
            text.push('<');
            i += 1;
        }
    }
    if !text.is_empty() {
        tokens.push(Token::Text(decode_entities(&text)));
    }
    tokens
}

/// Bytes from `html`'s start through the closing tag of `name`, so a skipped
/// element's contents never reach the Markdown.
fn skip_element(html: &str, name: &str) -> usize {
    let needle = format!("</{name}");
    let lower = html.to_ascii_lowercase();
    let Some(at) = lower.find(&needle) else {
        return html.len();
    };
    let Some(close) = lower[at..].find('>') else {
        return html.len();
    };
    at + close + 1
}

/// An opening tag from just after its `<`.
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    self_closing: bool,
    /// Byte length consumed through `>`.
    len: usize,
}

/// Parse an opening tag from just after its `<`.
fn parse_open(s: &str) -> Option<Tag> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b':')
    {
        i += 1;
    }
    if i == 0 {
        return None;
    }
    let name = s[..i].to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        match bytes[i] {
            b'>' => {
                i += 1;
                break;
            }
            b'/' => {
                self_closing = true;
                i += 1;
                continue;
            }
            _ => {}
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let attr = s[start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let from = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                value = decode_entities(&s[from..i]);
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                let from = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                value = decode_entities(&s[from..i]);
            }
        }
        if !attr.is_empty() {
            attrs.push((attr, value));
        }
    }
    Some(Tag {
        name,
        attrs,
        self_closing,
        len: i,
    })
}

/// Decode the HTML entities a copied passage is likely to carry. Unknown
/// entities stay as written.
fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find(';').filter(|end| *end > 1 && *end <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let name = &tail[1..end];
        match entity(name) {
            Some(decoded) => {
                out.push_str(&decoded);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<String> {
    if let Some(digits) = name.strip_prefix('#') {
        let code = if let Some(hex) = digits.strip_prefix(['x', 'X']) {
            u32::from_str_radix(hex, 16).ok()
        } else {
            digits.parse::<u32>().ok()
        }?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    let named = match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" | "ensp" | "emsp" | "thinsp" => " ",
        "ndash" => "–",
        "mdash" => "—",
        "hellip" => "…",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "laquo" => "«",
        "raquo" => "»",
        "bull" => "•",
        "middot" => "·",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "times" => "×",
        "divide" => "÷",
        "plusmn" => "±",
        "deg" => "°",
        "sect" => "§",
        "para" => "¶",
        "dagger" => "†",
        "euro" => "€",
        "pound" => "£",
        "yen" => "¥",
        "cent" => "¢",
        "frac12" => "½",
        "frac14" => "¼",
        "frac34" => "¾",
        "larr" => "←",
        "rarr" => "→",
        "harr" => "↔",
        "uarr" => "↑",
        "darr" => "↓",
        "hearts" => "♥",
        _ => return None,
    };
    Some(named.to_owned())
}

// ---------------------------------------------------------------------------
// Markdown builder
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inline {
    Link,
    Strong,
    Em,
    Strike,
}

struct Open {
    inline: Inline,
    /// The opening characters, empty when the tag opens nothing (a link with
    /// no usable `href`, say).
    open: &'static str,
    close: String,
    /// Whether `open` has been written on the current line. An empty element
    /// (`<b></b>`) writes neither half.
    opened: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Container {
    Quote,
    List,
}

struct Marker {
    text: String,
    task: bool,
}

struct List {
    ordered: bool,
    next: usize,
    /// Spaces contributed by this list for continuation lines and descendants.
    content_indent: usize,
}

struct Pre {
    body: String,
    lang: Option<String>,
}

#[derive(Default)]
struct Markdown {
    lines: Vec<String>,
    /// The line being built, prefix included.
    line: String,
    /// The first index of `line` that is content rather than prefix.
    content_start: usize,
    started: bool,
    has_content: bool,
    pending_space: bool,
    /// Blockquote and list nesting in source order, for prefix ordering.
    containers: Vec<Container>,
    lists: Vec<List>,
    /// The marker for a list item's next line.
    line_marker: Option<Marker>,
    /// A heading's `#`s for its next line.
    block_prefix: Option<String>,
    opens: Vec<Open>,
    /// `<pre>` text, kept verbatim until the block closes.
    pre: Option<Pre>,
    /// Inline `<code>` text, buffered until its closing tag.
    inline_code: Option<String>,
    /// Adjacent inline code spans are merged before choosing a delimiter
    /// length, so `<code>a</code><code>b</code>` stays one valid code span.
    pending_code: Option<String>,
}

impl Markdown {
    fn run(&mut self, tokens: Vec<Token>) {
        let mut tokens = tokens.into_iter();
        while let Some(token) = tokens.next() {
            if self.inline_code.is_some() {
                self.run_code_token(token);
                continue;
            }
            let keep_pending = match &token {
                Token::Open { name, .. } if name == "code" => true,
                Token::Open { name, .. } => !Self::open_has_effect(name),
                Token::Close(name) => !Self::close_has_effect(name),
                Token::Text(text) => text.is_empty(),
            };
            if !keep_pending {
                self.flush_pending_code();
            }
            self.run_token(token, &mut tokens);
        }
        self.flush_pending_code();
    }

    fn open_has_effect(name: &str) -> bool {
        matches!(
            name,
            "br" | "hr"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "p"
                | "div"
                | "section"
                | "article"
                | "header"
                | "footer"
                | "main"
                | "aside"
                | "nav"
                | "figure"
                | "figcaption"
                | "address"
                | "table"
                | "thead"
                | "tbody"
                | "tr"
                | "dl"
                | "dt"
                | "dd"
                | "form"
                | "fieldset"
                | "ul"
                | "ol"
                | "li"
                | "blockquote"
                | "pre"
                | "code"
                | "img"
                | "input"
                | "a"
                | "strong"
                | "b"
                | "em"
                | "i"
                | "del"
                | "s"
                | "strike"
        )
    }

    fn close_has_effect(name: &str) -> bool {
        matches!(
            name,
            "h1" | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "p"
                | "div"
                | "section"
                | "article"
                | "header"
                | "footer"
                | "main"
                | "aside"
                | "nav"
                | "figure"
                | "figcaption"
                | "address"
                | "table"
                | "thead"
                | "tbody"
                | "tr"
                | "dl"
                | "dt"
                | "dd"
                | "form"
                | "fieldset"
                | "ul"
                | "ol"
                | "li"
                | "blockquote"
                | "pre"
                | "a"
                | "strong"
                | "b"
                | "em"
                | "i"
                | "del"
                | "s"
                | "strike"
        )
    }

    fn run_code_token(&mut self, token: Token) {
        match token {
            Token::Text(text) => self.text(&text),
            Token::Close(name) if name == "code" => self.close_inline_code(),
            _ => {}
        }
    }

    fn run_token(&mut self, token: Token, tokens: &mut impl Iterator<Item = Token>) {
        match token {
            Token::Text(text) => self.text(&text),
            Token::Open {
                name,
                attrs,
                self_closing,
            } => {
                if name == "table" {
                    if !self_closing {
                        self.run_table(&mut *tokens);
                    }
                } else {
                    self.open(&name, &attrs);
                    if self_closing {
                        self.close(&name);
                    }
                }
            }
            Token::Close(name) => self.close(&name),
        }
    }

    fn attr(attrs: &[(String, String)], name: &str) -> Option<String> {
        attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    }

    fn text(&mut self, text: &str) {
        if let Some(code) = &mut self.inline_code {
            code.push_str(text);
            return;
        }
        if let Some(pre) = &mut self.pre {
            // HTML drops one newline straight after `<pre>`; do the same so the
            // fence's first line is the code's own.
            let text = if pre.body.is_empty() {
                text.strip_prefix('\n').unwrap_or(text)
            } else {
                text
            };
            pre.body.push_str(text);
            return;
        }
        for ch in text.chars() {
            if ch.is_whitespace() {
                if self.has_content {
                    self.pending_space = true;
                }
                continue;
            }
            self.ensure_started();
            if self.pending_space && self.has_content {
                self.line.push(' ');
            }
            self.pending_space = false;
            self.ensure_inline_open();
            self.push_char(ch);
            self.has_content = true;
        }
    }

    fn push_char(&mut self, ch: char) {
        let leading = !self.has_content;
        match ch {
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' => {
                self.line.push('\\');
                self.line.push(ch);
            }
            _ => {
                // A text block that starts like a heading, quote, rule or list
                // marker would be read back as one; escape the first character.
                if leading && matches!(ch, '#' | '>' | '-' | '+' | '=' | '~' | '|') {
                    self.line.push('\\');
                }
                // "1. " at the start of a block is an ordered item.
                if ch == '.' && self.digits_only() {
                    self.line.push('\\');
                }
                self.line.push(ch);
            }
        }
    }

    /// Whether the line's content so far is only ASCII digits.
    fn digits_only(&self) -> bool {
        let content = &self.line[self.content_start.min(self.line.len())..];
        !content.is_empty() && content.bytes().all(|b| b.is_ascii_digit())
    }

    fn take_line_prefix(&mut self) -> String {
        let marker = self.line_marker.take();
        let marker_list = marker.as_ref().map(|_| self.lists.len().saturating_sub(1));
        let mut prefix = String::new();
        let mut list_index = 0usize;
        for container in &self.containers {
            match container {
                Container::Quote => prefix.push_str("> "),
                Container::List => {
                    let list = &self.lists[list_index];
                    if marker_list == Some(list_index) {
                        if let Some(marker) = &marker {
                            prefix.push_str(&marker.text);
                        }
                    } else {
                        prefix.push_str(&" ".repeat(list.content_indent));
                    }
                    list_index += 1;
                }
            }
        }
        if let Some(marker) = marker
            && list_index == 0
        {
            // A stray item marker outside the container stack: keep it visible.
            prefix.push_str(&marker.text);
        }
        if let Some(block) = self.block_prefix.take() {
            prefix.push_str(&block);
        }
        prefix
    }

    fn ensure_started(&mut self) {
        if self.started {
            return;
        }
        let prefix = self.take_line_prefix();
        self.line.push_str(&prefix);
        self.content_start = self.line.len();
        self.started = true;
    }

    fn ensure_inline_open(&mut self) {
        let line = &mut self.line;
        for open in &mut self.opens {
            if !open.opened && !open.open.is_empty() {
                line.push_str(open.open);
                open.opened = true;
            }
        }
    }

    fn open_inline(&mut self, inline: Inline, open: &'static str, close: String) {
        self.opens.push(Open {
            inline,
            open,
            close,
            opened: false,
        });
    }

    fn close_inline(&mut self, inline: Inline) {
        let Some(at) = self.opens.iter().rposition(|open| open.inline == inline) else {
            return;
        };
        while self.opens.len() > at {
            let Some(open) = self.opens.pop() else { break };
            if !open.opened {
                continue;
            }
            while self.line.ends_with(' ') {
                self.line.pop();
            }
            self.line.push_str(&open.close);
            self.pending_space = false;
        }
    }

    fn finish_line(&mut self, hard_break: bool) {
        self.pending_space = false;
        if !self.started {
            return;
        }
        if !self.has_content {
            self.line.clear();
            self.content_start = 0;
            self.started = false;
            return;
        }
        let end = self.line.trim_end().len();
        self.line.truncate(end);
        if hard_break {
            self.line.push_str("  ");
        }
        self.lines.push(std::mem::take(&mut self.line));
        self.content_start = 0;
        self.started = false;
        self.has_content = false;
    }

    /// Finish the line and leave one blank line between blocks (not inside
    /// blockquotes, matching the old quote layout).
    fn separate(&mut self) {
        self.finish_line(false);
        self.blank();
    }

    fn blank(&mut self) {
        if self.containers.contains(&Container::Quote) {
            return;
        }
        if self.lines.last().is_some_and(|line| !line.is_empty()) {
            self.lines.push(String::new());
        }
    }

    fn heading(&mut self, level: usize) {
        self.separate();
        self.block_prefix = Some(format!("{} ", "#".repeat(level.clamp(1, 6))));
    }

    fn start_list(&mut self, ordered: bool, start: usize) {
        if self.containers.contains(&Container::List) {
            self.finish_line(false);
        } else {
            self.separate();
        }
        self.lists.push(List {
            ordered,
            next: start.max(1),
            content_indent: 0,
        });
        self.containers.push(Container::List);
    }

    fn end_list(&mut self) {
        self.finish_line(false);
        self.lists.pop();
        if let Some(at) = self
            .containers
            .iter()
            .rposition(|container| *container == Container::List)
        {
            self.containers.remove(at);
        }
        if self.lists.is_empty() {
            self.blank();
        }
    }

    fn start_item(&mut self) {
        self.finish_line(false);
        let marker = match self.lists.last_mut() {
            Some(list) => {
                let marker = item_marker(list.ordered, &mut list.next);
                list.content_indent = marker.len();
                marker
            }
            None => String::new(),
        };
        self.line_marker = Some(Marker {
            text: marker,
            task: false,
        });
    }

    fn end_item(&mut self) {
        self.finish_line(false);
        self.line_marker = None;
    }

    fn start_pre(&mut self, attrs: &[(String, String)]) {
        self.separate();
        self.pre = Some(Pre {
            body: String::new(),
            lang: code_language(attrs),
        });
    }

    fn end_pre(&mut self) {
        let Some(pre) = self.pre.take() else {
            return;
        };
        let body = pre.body.trim_end_matches('\n');
        if body.is_empty() {
            self.blank();
            return;
        }
        let ticks = max_backtick_run(body).saturating_add(1).max(3);
        let fence = "`".repeat(ticks);
        let open = match pre.lang.as_deref() {
            Some(lang) if !lang.is_empty() => format!("{fence}{lang}"),
            _ => fence.clone(),
        };
        self.lines.push(open);
        for line in body.split('\n') {
            self.lines.push(line.trim_end().to_owned());
        }
        self.lines.push(fence);
        self.blank();
    }

    fn close_inline_code(&mut self) {
        let Some(raw) = self.inline_code.take() else {
            return;
        };
        if raw.is_empty() {
            return;
        }
        let content = raw.replace("\r\n", " ").replace(['\r', '\n'], " ");
        self.pending_code
            .get_or_insert_with(String::new)
            .push_str(&content);
    }

    fn flush_pending_code(&mut self) {
        let Some(content) = self.pending_code.take() else {
            return;
        };
        let ticks = max_backtick_run(&content).saturating_add(1);
        let delim = "`".repeat(ticks);
        let pad = content.starts_with('`')
            || content.ends_with('`')
            || (content.starts_with(' ')
                && content.ends_with(' ')
                && content.chars().any(|c| c != ' '));
        let mut rendered = String::new();
        rendered.push_str(&delim);
        if pad {
            rendered.push(' ');
        }
        rendered.push_str(&content);
        if pad {
            rendered.push(' ');
        }
        rendered.push_str(&delim);
        self.push_literal(&rendered);
    }

    fn push_literal(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.ensure_started();
        if self.pending_space && self.has_content {
            self.line.push(' ');
        }
        self.pending_space = false;
        self.ensure_inline_open();
        self.line.push_str(text);
        self.has_content = true;
    }

    fn line_break(&mut self) {
        self.finish_line(true);
    }

    fn open(&mut self, name: &str, attrs: &[(String, String)]) {
        if self.pre.is_some() {
            self.open_in_pre(name, attrs);
            return;
        }
        match name {
            "br" => self.line_break(),
            "hr" => {
                self.separate();
                self.lines.push("---".to_owned());
                self.blank();
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = name[1..].parse::<usize>().unwrap_or(1);
                self.heading(level);
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "aside"
            | "nav" | "figure" | "figcaption" | "address" | "table" | "thead" | "tbody" | "tr"
            | "dl" | "dt" | "dd" | "form" | "fieldset" => self.separate(),
            "ul" => self.start_list(false, 1),
            "ol" => {
                let start = Self::attr(attrs, "start")
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .unwrap_or(1);
                self.start_list(true, start);
            }
            "li" => self.start_item(),
            "blockquote" => {
                self.separate();
                self.containers.push(Container::Quote);
            }
            "pre" => self.start_pre(attrs),
            "code" => self.inline_code = Some(String::new()),
            "img" => self.image(attrs),
            "input" => self.input(attrs),
            "a" => {
                let href = Self::attr(attrs, "href").unwrap_or_default();
                if href.trim().is_empty() || !safe_url(&href) {
                    self.open_inline(Inline::Link, "", String::new());
                } else {
                    self.open_inline(Inline::Link, "[", format!("]({})", escape_url(&href)));
                }
            }
            "strong" | "b" => self.open_inline(Inline::Strong, "**", "**".to_owned()),
            "em" | "i" => self.open_inline(Inline::Em, "*", "*".to_owned()),
            "del" | "s" | "strike" => self.open_inline(Inline::Strike, "~~", "~~".to_owned()),
            _ => {}
        }
    }

    fn open_in_pre(&mut self, name: &str, attrs: &[(String, String)]) {
        match name {
            "br" => {
                if let Some(pre) = &mut self.pre {
                    pre.body.push('\n');
                }
            }
            "code" => {
                if let Some(pre) = &mut self.pre
                    && pre.lang.is_none()
                {
                    pre.lang = code_language(attrs);
                }
            }
            _ => {}
        }
    }

    fn close(&mut self, name: &str) {
        if name == "code" && self.inline_code.is_some() {
            self.close_inline_code();
            return;
        }
        if self.pre.is_some() {
            if name == "pre" {
                self.end_pre();
            }
            return;
        }
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.separate();
                // An empty heading still took its prefix; don't hand it to the
                // next block.
                self.block_prefix = None;
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "aside"
            | "nav" | "figure" | "figcaption" | "address" | "table" | "thead" | "tbody" | "tr"
            | "dl" | "dt" | "dd" | "form" | "fieldset" => self.separate(),
            "ul" | "ol" => self.end_list(),
            "li" => self.end_item(),
            "blockquote" => {
                self.separate();
                if let Some(at) = self
                    .containers
                    .iter()
                    .rposition(|container| *container == Container::Quote)
                {
                    self.containers.remove(at);
                }
                self.blank();
            }
            "pre" => self.end_pre(),
            "a" => self.close_inline(Inline::Link),
            "strong" | "b" => self.close_inline(Inline::Strong),
            "em" | "i" => self.close_inline(Inline::Em),
            "del" | "s" | "strike" => self.close_inline(Inline::Strike),
            _ => {}
        }
    }

    fn image(&mut self, attrs: &[(String, String)]) {
        let src = Self::attr(attrs, "src").unwrap_or_default();
        let src = src.trim();
        let alt = Self::attr(attrs, "alt").unwrap_or_default();
        if src.is_empty() || !safe_url(src) {
            if !alt.is_empty() {
                self.text(&alt);
            }
            return;
        }
        let mut rendered = String::from("![");
        rendered.push_str(&link_label(&alt));
        rendered.push_str("](");
        rendered.push_str(&escape_url(src));
        rendered.push(')');
        self.push_literal(&rendered);
    }

    fn input(&mut self, attrs: &[(String, String)]) {
        let is_checkbox = Self::attr(attrs, "type")
            .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("checkbox"));
        if !is_checkbox {
            return;
        }
        let Some(marker) = &mut self.line_marker else {
            return;
        };
        if marker.task {
            return;
        }
        let checked = attrs.iter().any(|(key, _)| key == "checked");
        marker.text.push_str(if checked { "[x] " } else { "[ ] " });
        marker.task = true;
    }

    fn run_table(&mut self, tokens: &mut impl Iterator<Item = Token>) {
        let mut rows: Vec<TableRow> = Vec::new();
        let mut current: Option<TableRow> = None;
        let mut caption = None;
        let mut in_head = false;
        while let Some(token) = tokens.next() {
            match token {
                Token::Open {
                    name, self_closing, ..
                } if name == "tr" => {
                    if let Some(row) = current.take() {
                        rows.push(row);
                    }
                    if !self_closing {
                        current = Some(TableRow {
                            header: in_head,
                            cells: Vec::new(),
                        });
                    }
                }
                Token::Close(name) if name == "tr" => {
                    if let Some(row) = current.take() {
                        rows.push(row);
                    }
                }
                Token::Open {
                    name,
                    attrs,
                    self_closing,
                } if name == "td" || name == "th" => {
                    let cell_tokens = if self_closing {
                        Vec::new()
                    } else {
                        collect_cell(&mut *tokens, &name)
                    };
                    let mut cell = Markdown::default();
                    cell.run(cell_tokens);
                    let content = cell_markdown(cell.finish().unwrap_or_default());
                    let align = table_align(&attrs);
                    let row = current.get_or_insert_with(|| TableRow {
                        header: false,
                        cells: Vec::new(),
                    });
                    if name == "th" {
                        row.header = true;
                    }
                    row.cells.push(TableCell {
                        text: content,
                        align,
                        rowspan: span_attr(&attrs, "rowspan"),
                        colspan: span_attr(&attrs, "colspan"),
                    });
                }
                Token::Open { name, .. } if name == "thead" => in_head = true,
                Token::Close(name) if name == "thead" => in_head = false,
                Token::Open {
                    name, self_closing, ..
                } if name == "caption" => {
                    let inner = if self_closing {
                        Vec::new()
                    } else {
                        collect_cell(&mut *tokens, "caption")
                    };
                    let mut md = Markdown::default();
                    md.run(inner);
                    caption = md.finish();
                }
                Token::Open {
                    name, self_closing, ..
                } if name == "table" => {
                    if !self_closing {
                        skip_nested_table(&mut *tokens);
                    }
                }
                Token::Close(name) if name == "table" => break,
                _ => {}
            }
        }
        if let Some(row) = current.take() {
            rows.push(row);
        }
        self.emit_table(rows, caption);
    }

    fn emit_table(&mut self, rows: Vec<TableRow>, caption: Option<String>) {
        let caption = caption
            .map(|text| text.trim().replace('\n', " "))
            .filter(|text| !text.is_empty());
        if rows.is_empty() {
            if let Some(caption) = caption {
                self.push_caption(&caption);
            }
            return;
        }
        let header_at = rows.iter().position(|row| row.header).unwrap_or(0);
        let source_cells = rows
            .iter()
            .fold(0usize, |sum, row| sum.saturating_add(row.cells.len()));
        let Some(mut rows) = expand_table_rows(&rows) else {
            let mut original = rows;
            let header = original.remove(header_at);
            self.emit_table_plain(&header, &original, caption.as_deref());
            return;
        };
        let header = rows.remove(header_at);
        let width = rows
            .iter()
            .map(|row| row.cells.len())
            .chain(std::iter::once(header.cells.len()))
            .max()
            .unwrap_or(0);
        if width == 0 {
            if let Some(caption) = caption {
                self.push_caption(&caption);
            }
            return;
        }
        let expanded_cells = width.saturating_mul(rows.len().saturating_add(1));
        let cell_bytes = header
            .cells
            .iter()
            .fold(0usize, |sum, cell| sum.saturating_add(cell.text.len()))
            .saturating_add(rows.iter().fold(0usize, |sum, row| {
                sum.saturating_add(row.cells.iter().fold(0usize, |row_sum, cell| {
                    row_sum.saturating_add(cell.text.len())
                }))
            }));
        let estimated_bytes = cell_bytes
            .saturating_add(expanded_cells.saturating_mul(3))
            .saturating_add(width.saturating_mul(8))
            .saturating_add(rows.len().saturating_add(2).saturating_mul(16));
        if source_cells > MAX_TABLE_CELLS
            || expanded_cells > MAX_TABLE_CELLS
            || estimated_bytes > MAX_TABLE_BYTES
        {
            self.emit_table_plain(&header, &rows, caption.as_deref());
            return;
        }
        let mut aligns: Vec<Option<Align>> = Vec::with_capacity(width);
        for column in 0..width {
            let align = header
                .cells
                .get(column)
                .and_then(|cell| cell.align)
                .or_else(|| {
                    rows.iter()
                        .find_map(|row| row.cells.get(column).and_then(|cell| cell.align))
                });
            aligns.push(align);
        }
        let header_cells: Vec<&str> = header.cells.iter().map(|c| c.text.as_str()).collect();
        let row_cells: Vec<Vec<&str>> = rows
            .iter()
            .map(|row| row.cells.iter().map(|cell| cell.text.as_str()).collect())
            .collect();
        self.separate();
        let first_prefix = if let Some(caption) = caption {
            self.push_caption(&caption);
            self.table_prefix()
        } else {
            self.take_line_prefix()
        };
        let prefix = self.table_prefix();
        let header_line = format_table_row(&header_cells, width);
        self.lines.push(format!("{first_prefix}{header_line}"));
        let mut divider = String::from("|");
        for align in &aligns {
            divider.push(' ');
            divider.push_str(match align {
                Some(Align::Center) => ":---:",
                Some(Align::Right) => "---:",
                Some(Align::Left) => ":---",
                None => "---",
            });
            divider.push_str(" |");
        }
        self.lines.push(format!("{prefix}{divider}"));
        for cells in row_cells {
            self.lines
                .push(format!("{prefix}{}", format_table_row(&cells, width)));
        }
        self.blank();
    }

    /// Bounded text-preserving fallback for an oversized table: one plain line
    /// per row, cells joined with ` | ` and no padding to the widest row. The
    /// emitted lines are capped at [`MAX_TABLE_BYTES`].
    fn emit_table_plain(&mut self, header: &TableRow, rows: &[TableRow], caption: Option<&str>) {
        self.separate();
        let continuation = self.table_prefix();
        let mut budget = MAX_TABLE_BYTES;
        let mut first_prefix =
            if let Some(caption) = caption.map(str::trim).filter(|text| !text.is_empty()) {
                if !self.push_bounded_plain_line(&continuation, caption, &mut budget) {
                    self.blank();
                    return;
                }
                self.blank();
                budget = budget.saturating_sub(1);
                None
            } else {
                Some(self.take_line_prefix())
            };
        let has_spans = std::iter::once(header)
            .chain(rows.iter())
            .flat_map(|row| row.cells.iter())
            .any(|cell| cell.rowspan > 1 || cell.colspan > 1);
        for row in std::iter::once(header).chain(rows.iter()) {
            if has_spans {
                for cell in &row.cells {
                    let text = cell.text.trim();
                    if text.is_empty() {
                        continue;
                    }
                    let prefix = first_prefix.as_deref().unwrap_or(&continuation);
                    if !self.push_bounded_plain_line(prefix, text, &mut budget) {
                        self.blank();
                        return;
                    }
                    first_prefix = None;
                }
                continue;
            }
            let prefix_len = first_prefix
                .as_ref()
                .map_or(continuation.len(), String::len);
            let limit = budget.saturating_sub(prefix_len).saturating_sub(1);
            if limit == 0 {
                break;
            }
            let mut line = String::new();
            for (index, cell) in row.cells.iter().enumerate() {
                if index > 0 && line.len() < limit {
                    let remaining = limit - line.len();
                    push_truncated(&mut line, " | ", remaining);
                }
                if line.len() >= limit {
                    break;
                }
                let remaining = limit - line.len();
                push_truncated(&mut line, &cell.text, remaining);
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let prefix = first_prefix.as_deref().unwrap_or(&continuation);
            if !self.push_bounded_plain_line(prefix, line, &mut budget) {
                break;
            }
            first_prefix = None;
        }
        self.blank();
    }

    fn push_bounded_plain_line(&mut self, prefix: &str, text: &str, budget: &mut usize) -> bool {
        let remaining = (*budget).saturating_sub(prefix.len()).saturating_sub(1);
        if remaining == 0 {
            return false;
        }
        let mut line = String::with_capacity(prefix.len() + text.len().min(remaining));
        line.push_str(prefix);
        push_truncated(&mut line, text, remaining);
        let used = line.len().saturating_add(1);
        *budget = (*budget).saturating_sub(used);
        self.lines.push(line);
        true
    }

    fn push_caption(&mut self, caption: &str) {
        self.separate();
        let prefix = self.table_prefix();
        self.lines.push(format!("{prefix}{caption}"));
        self.blank();
    }

    fn table_prefix(&self) -> String {
        let mut prefix = String::new();
        let mut list_index = 0usize;
        for container in &self.containers {
            match container {
                Container::Quote => prefix.push_str("> "),
                Container::List => {
                    if let Some(list) = self.lists.get(list_index) {
                        prefix.push_str(&" ".repeat(list.content_indent));
                    }
                    list_index += 1;
                }
            }
        }
        prefix
    }

    fn finish(mut self) -> Option<String> {
        self.finish_line(false);
        while self.lines.last().is_some_and(|line| line.is_empty()) {
            self.lines.pop();
        }
        let text = self.lines.join("\n");
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone)]
struct TableCell {
    text: String,
    align: Option<Align>,
    rowspan: usize,
    colspan: usize,
}

struct TableRow {
    header: bool,
    cells: Vec<TableCell>,
}

/// Expand `rowspan`/`colspan` into a rectangular grid of cells. Covered
/// positions become empty cells so later columns stay under the right header;
/// returns `None` when the expansion would exceed the table cell budget.
fn expand_table_rows(rows: &[TableRow]) -> Option<Vec<TableRow>> {
    expand_table_rows_with(rows, |_, _| {})
}

fn expand_table_rows_with(
    rows: &[TableRow],
    mut on_resize: impl FnMut(usize, usize),
) -> Option<Vec<TableRow>> {
    let mut grid: Vec<Vec<Option<TableCell>>> = vec![Vec::new(); rows.len()];
    let mut slots = 0usize;
    let mut width = 0usize;
    for (row_index, row) in rows.iter().enumerate() {
        let mut col = 0usize;
        for cell in &row.cells {
            while grid[row_index].get(col).is_some_and(|slot| slot.is_some()) {
                col += 1;
            }
            let rowspan = cell.rowspan.max(1).min(rows.len() - row_index);
            let colspan = cell.colspan.max(1);
            if col.checked_add(colspan)? > MAX_TABLE_CELLS {
                return None;
            }
            let add = rowspan.checked_mul(colspan)?;
            slots = slots.checked_add(add)?;
            if slots > MAX_TABLE_CELLS {
                return None;
            }
            if width.max(col + colspan).checked_mul(rows.len())? > MAX_TABLE_CELLS {
                return None;
            }
            for dr in 0..rowspan {
                let target = row_index + dr;
                let end = col + colspan;
                if grid[target].len() < end {
                    on_resize(target, end);
                    grid[target].resize(end, None);
                }
                for dc in 0..colspan {
                    grid[target][col + dc] = Some(if dr == 0 && dc == 0 {
                        TableCell {
                            text: cell.text.clone(),
                            align: cell.align,
                            rowspan: 1,
                            colspan: 1,
                        }
                    } else {
                        TableCell {
                            text: String::new(),
                            align: cell.align,
                            rowspan: 1,
                            colspan: 1,
                        }
                    });
                }
            }
            width = width.max(col + colspan);
            col += colspan;
        }
    }
    if width.checked_mul(rows.len())? > MAX_TABLE_CELLS {
        return None;
    }
    let mut expanded = Vec::with_capacity(rows.len());
    for (row_index, row) in rows.iter().enumerate() {
        let mut cells = Vec::with_capacity(width);
        for col in 0..width {
            cells.push(
                grid[row_index]
                    .get(col)
                    .and_then(Option::as_ref)
                    .cloned()
                    .unwrap_or(TableCell {
                        text: String::new(),
                        align: None,
                        rowspan: 1,
                        colspan: 1,
                    }),
            );
        }
        expanded.push(TableRow {
            header: row.header,
            cells,
        });
    }
    Some(expanded)
}

fn collect_cell(tokens: &mut impl Iterator<Item = Token>, tag: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut depth = 1usize;
    for token in tokens.by_ref() {
        match &token {
            // Keep a nested table's text in the cell, but drop its table tags
            // so cell conversion cannot recurse through `table` without bound.
            Token::Open { name, .. } if name.as_str() == "table" => continue,
            Token::Close(name) if name.as_str() == "table" => continue,
            Token::Open {
                name, self_closing, ..
            } if name.as_str() == tag => {
                if !self_closing {
                    depth += 1;
                }
            }
            Token::Close(name) if name.as_str() == tag => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        out.push(token);
    }
    out
}

/// Append `text` to `out`, stopping at `max_bytes` without splitting UTF-8.
fn push_truncated(out: &mut String, text: &str, max_bytes: usize) {
    if max_bytes == 0 {
        return;
    }
    if text.len() <= max_bytes {
        out.push_str(text);
        return;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    out.push_str(&text[..end]);
}

fn skip_nested_table(tokens: &mut impl Iterator<Item = Token>) {
    let mut depth = 1usize;
    for token in tokens.by_ref() {
        match token {
            Token::Open {
                name, self_closing, ..
            } if name == "table" => {
                if !self_closing {
                    depth += 1;
                }
            }
            Token::Close(name) if name == "table" => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
}

fn span_attr(attrs: &[(String, String)], name: &str) -> usize {
    Markdown::attr(attrs, name)
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|&value| value > 0)
        .unwrap_or(1)
        .min(MAX_TABLE_CELLS)
}

fn table_align(attrs: &[(String, String)]) -> Option<Align> {
    if let Some(value) = Markdown::attr(attrs, "align") {
        return align_name(&value);
    }
    for (key, value) in attrs {
        if key == "style" {
            let compact: String = value
                .to_ascii_lowercase()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if compact.contains("text-align:center") {
                return Some(Align::Center);
            }
            if compact.contains("text-align:right") {
                return Some(Align::Right);
            }
            if compact.contains("text-align:left") {
                return Some(Align::Left);
            }
        }
    }
    None
}

fn align_name(value: &str) -> Option<Align> {
    match value.trim().to_ascii_lowercase().as_str() {
        "left" => Some(Align::Left),
        "center" => Some(Align::Center),
        "right" => Some(Align::Right),
        _ => None,
    }
}

fn cell_markdown(text: String) -> String {
    let joined = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" / ");
    let mut out = String::with_capacity(joined.len());
    let mut chars = joined.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            out.push(ch);
            if let Some(&next) = chars.peek() {
                out.push(next);
                chars.next();
            }
        } else if ch == '|' {
            out.push_str("\\|");
        } else {
            out.push(ch);
        }
    }
    out
}

fn format_table_row(cells: &[&str], width: usize) -> String {
    let mut row = String::from("|");
    for index in 0..width {
        row.push(' ');
        row.push_str(cells.get(index).copied().unwrap_or(""));
        row.push_str(" |");
    }
    row
}

fn code_language(attrs: &[(String, String)]) -> Option<String> {
    let class = Markdown::attr(attrs, "class")?;
    for token in class.split_whitespace() {
        if let Some(lang) = token.strip_prefix("language-") {
            let lang: String = lang
                .chars()
                .filter(|ch| !ch.is_whitespace() && *ch != '`')
                .collect();
            if !lang.is_empty() {
                return Some(lang);
            }
        }
    }
    None
}

fn max_backtick_run(text: &str) -> usize {
    let mut max = 0;
    let mut run = 0;
    for byte in text.bytes() {
        if byte == b'`' {
            run += 1;
            max = max.max(run);
        } else {
            run = 0;
        }
    }
    max
}

/// Whether a link may keep its target: no active-content scheme.
fn safe_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    let scheme = lower.split(':').next().unwrap_or_default();
    let has_scheme = lower.contains(':')
        && !lower.starts_with('/')
        && !lower.starts_with('#')
        && !lower.starts_with('.');
    !has_scheme || !matches!(scheme, "javascript" | "vbscript" | "data" | "blob" | "file")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(html: &str) -> String {
        html_to_markdown(html).unwrap_or_else(|| panic!("no Markdown for {html:?}"))
    }

    #[test]
    fn headings_keep_their_level() {
        assert_eq!(md("<h1>One</h1>"), "# One");
        assert_eq!(
            md("<h1>One</h1><h2>Two</h2><h3>Three</h3><h4>Four</h4><h5>Five</h5><h6>Six</h6>"),
            "# One\n\n## Two\n\n### Three\n\n#### Four\n\n##### Five\n\n###### Six"
        );
        assert_eq!(md("<h2>Empty</h2><p>after</p>"), "## Empty\n\nafter");
        // An empty heading does not lend its prefix to the next paragraph.
        assert_eq!(md("<h2></h2><p>after</p>"), "after");
    }

    #[test]
    fn lists_keep_their_markers_and_nesting() {
        assert_eq!(md("<ul><li>One</li><li>Two</li></ul>"), "- One\n- Two");
        assert_eq!(md("<ol><li>One</li><li>Two</li></ol>"), "1. One\n2. Two");
        assert_eq!(
            md("<ol start=\"3\"><li>Three</li><li>Four</li></ol>"),
            "3. Three\n4. Four"
        );
        assert_eq!(
            md("<ul><li>One<ul><li>Nested</li></ul></li><li>Two</li></ul>"),
            "- One\n  - Nested\n- Two"
        );
        assert_eq!(
            md("<ul><li><p>Para one</p><p>Para two</p></li></ul>"),
            "- Para one\n\n  Para two"
        );
        assert_eq!(
            md("<blockquote><ul><li>One</li><li>Two</li></ul></blockquote>"),
            "> - One\n> - Two"
        );
        assert_eq!(
            md("<ul><li><p>One</p><blockquote><p>quoted</p></blockquote></li></ul>"),
            "- One\n\n  > quoted"
        );
    }

    #[test]
    fn links_keep_their_text_and_target() {
        assert_eq!(
            md("<p>See <a href=\"https://example.com\">the site</a>.</p>"),
            "See [the site](https://example.com)."
        );
        assert_eq!(
            md("<a href=\"https://example.com/a(b)\">brackets</a>"),
            "[brackets](<https://example.com/a(b)>)"
        );
        assert_eq!(
            md("<a href=\"https://example.com\"><strong>bold link</strong></a>"),
            "[**bold link**](https://example.com)"
        );
        // No target, and active content, are just text.
        assert_eq!(md("<a>plain</a>"), "plain");
        assert_eq!(md("<a href=\"javascript:steal()\">x</a>"), "x");
    }

    #[test]
    fn emphasis_maps_to_markdown_markers() {
        assert_eq!(
            md("<p><strong>Bold</strong> and <em>italic</em></p>"),
            "**Bold** and *italic*"
        );
        assert_eq!(md("<p><b>b</b> <i>i</i></p>"), "**b** *i*");
        assert_eq!(md("<p><strong><em>both</em></strong></p>"), "***both***");
        // Space inside the tag stays outside the markers.
        assert_eq!(md("<b> padded </b>"), "**padded**");
        // An empty tag writes nothing at all.
        assert_eq!(md("<p>a<b></b>b</p>"), "ab");
    }

    #[test]
    fn paragraphs_and_breaks() {
        assert_eq!(md("<p>one<br>two</p><p>three</p>"), "one  \ntwo\n\nthree");
        assert_eq!(md("<div>one</div><div>two</div>"), "one\n\ntwo");
        assert_eq!(
            md("<blockquote><p>quoted</p></blockquote><p>after</p>"),
            "> quoted\n\nafter"
        );
        assert_eq!(md("<p>a</p><hr><p>b</p>"), "a\n\n---\n\nb");
    }

    #[test]
    fn entities_and_whitespace_collapse() {
        assert_eq!(md("<p>a &amp; b   &mdash;   c&nbsp;d</p>"), "a & b — c d");
        assert_eq!(md("<p>&lt;tag&gt; &#65;&#x42;</p>"), "\\<tag> AB");
        // Source newlines and indentation are HTML whitespace, not Markdown.
        assert_eq!(md("<p>\n  wrapped\n  words\n</p>"), "wrapped words");
    }

    #[test]
    fn literal_markdown_in_text_is_escaped() {
        assert_eq!(md("<p>*not bold*</p>"), "\\*not bold\\*");
        assert_eq!(md("<p>[not a link]</p>"), "\\[not a link\\]");
        assert_eq!(md("<p># not a heading</p>"), "\\# not a heading");
        assert_eq!(md("<p>- not a list</p>"), "\\- not a list");
        assert_eq!(md("<p>1. not a list</p>"), "1\\. not a list");
        assert_eq!(md("<p>snake_case_name</p>"), "snake\\_case\\_name");
    }

    #[test]
    fn pre_blocks_stay_preformatted() {
        assert_eq!(
            md("<pre><code>let a = 1;\n  let b = 2;\n</code></pre>"),
            "```\nlet a = 1;\n  let b = 2;\n```"
        );
    }

    #[test]
    fn blank_html_has_no_markdown() {
        assert_eq!(html_to_markdown(""), None);
        assert_eq!(html_to_markdown("   \n\t "), None);
        assert_eq!(html_to_markdown("<p></p><span>  </span>"), None);
        assert_eq!(html_to_markdown("<script>alert(1)</script>"), None);
    }

    #[test]
    fn a_lone_http_url_is_recognised() {
        assert_eq!(
            single_url("https://example.com"),
            Some("https://example.com")
        );
        assert_eq!(
            single_url("  http://localhost:3000/x?y=1  "),
            Some("http://localhost:3000/x?y=1")
        );
        assert_eq!(
            single_url("HTTPS://Example.COM"),
            Some("HTTPS://Example.COM")
        );
        for not_url in [
            "",
            "example.com",
            "ftp://example.com",
            "https://example.com and more",
            "https://",
            "https:///path",
            "see https://example.com",
        ] {
            assert_eq!(single_url(not_url), None, "{not_url:?}");
        }
    }

    #[test]
    fn url_over_a_selection_becomes_one_undoable_link() {
        let mut edit = TextEdit::new("Select me here");
        edit.set_selection(0, 9);
        let content = ClipboardContent::new("  https://example.com/a  ");
        assert!(paste_into(&mut edit, &content));
        assert_eq!(edit.text, "[Select me](https://example.com/a) here");
        edit.undo();
        assert_eq!(edit.text, "Select me here", "the link was one undo step");
        assert_eq!(edit.range(), (0, 9), "undo restores the selection");

        // A label that would end early is escaped, and a multi-line selection
        // folds to one line.
        let mut edit = TextEdit::new("a ] b\nsecond");
        edit.set_selection(0, edit.text.len());
        assert!(paste_into(
            &mut edit,
            &ClipboardContent::new("https://x.dev")
        ));
        assert_eq!(edit.text, "[a \\] b second](https://x.dev)");

        // Whitespace only is no selection; the URL pastes as plain text.
        let mut edit = TextEdit::new("  ");
        edit.set_selection(0, 2);
        assert!(!paste_into(
            &mut edit,
            &ClipboardContent::new("https://x.dev")
        ));
        assert_eq!(edit.text, "  ");

        // A URL with no selection is Rune's plain paste, not a link — even when
        // the clipboard also carries the copied link's HTML form.
        let mut edit = TextEdit::new("done");
        edit.set_caret(4);
        assert!(!paste_into(
            &mut edit,
            &ClipboardContent::new("https://x.dev")
        ));
        assert_eq!(edit.text, "done");
        let linked = ClipboardContent::new("https://x.dev")
            .with_html("<a href=\"https://x.dev\">https://x.dev</a>");
        assert!(!paste_into(&mut edit, &linked));
        assert_eq!(edit.text, "done");
    }

    #[test]
    fn rich_clipboard_text_becomes_one_undoable_markdown_insert() {
        let mut edit = TextEdit::new("intro\n\n");
        edit.set_caret(edit.text.len());
        let content = ClipboardContent::new("Title\nBody with weight.").with_html(
            "<h2>Title</h2><p>Body with <strong>weight</strong>.</p><ul><li>one</li></ul>",
        );
        assert!(paste_into(&mut edit, &content));
        assert_eq!(
            edit.text,
            "intro\n\n## Title\n\nBody with **weight**.\n\n- one"
        );
        edit.undo();
        assert_eq!(edit.text, "intro\n\n", "the rich paste was one undo step");
    }

    #[test]
    fn plain_and_already_markdown_clipboards_decline() {
        for plain in [
            "**already Markdown** and [a link](https://x.dev)",
            "# heading\n- item",
            "just some words",
        ] {
            let mut edit = TextEdit::new("");
            edit.set_caret(0);
            assert!(
                !paste_into(&mut edit, &ClipboardContent::new(plain)),
                "{plain:?} must keep the plain paste"
            );
            assert_eq!(edit.text, "");
        }
        // HTML that says no more than the plain item declines too.
        let mut edit = TextEdit::new("");
        let content = ClipboardContent::new("Hello").with_html("<p>Hello</p>");
        assert!(!paste_into(&mut edit, &content));
        assert_eq!(edit.text, "");
        // Blank HTML falls back to the plain item.
        let mut edit = TextEdit::new("");
        let content = ClipboardContent::new("Hello").with_html("   ");
        assert!(!paste_into(&mut edit, &content));
        assert_eq!(edit.text, "");
    }

    #[test]
    fn html_only_clipboards_paste_their_text() {
        let mut edit = TextEdit::new("");
        edit.set_caret(0);
        let content = ClipboardContent::new("").with_html("<p><em>only</em> rich</p>");
        assert!(paste_into(&mut edit, &content));
        assert_eq!(edit.text, "*only* rich");
    }
}

#[cfg(test)]
mod html_extension_tests {
    use super::*;

    fn md(html: &str) -> String {
        html_to_markdown(html).unwrap_or_else(|| panic!("no Markdown for {html:?}"))
    }

    #[test]
    fn tables_become_gfm_pipe_tables_with_alignment() {
        assert_eq!(
            md(
                "<table><thead><tr><th align=\"left\">Name</th><th style=\"text-align: right\">Age</th><th>City</th></tr></thead><tbody><tr><td>Alice</td><td>30</td><td>Oslo</td></tr><tr><td>Bob</td><td>4</td><td>Rome</td></tr></tbody></table>"
            ),
            "| Name | Age | City |\n| :--- | ---: | --- |\n| Alice | 30 | Oslo |\n| Bob | 4 | Rome |"
        );
        // A header-less table keeps every row, promoting the first to header.
        assert_eq!(
            md("<table><tr><td>A</td><td>B</td></tr><tr><td>1</td><td>2</td></tr></table>"),
            "| A | B |\n| --- | --- |\n| 1 | 2 |"
        );
        // Cells keep inline formatting and escape pipes; captions stay text.
        assert_eq!(
            md(
                "<table><caption>Data</caption><tr><th>Cell</th></tr><tr><td><strong>a | b</strong></td></tr></table>"
            ),
            "Data\n\n| Cell |\n| --- |\n| **a \\| b** |"
        );
    }

    #[test]
    fn images_keep_alt_text_and_their_url() {
        assert_eq!(
            md(
                "<p>See <img src=\"assets/pic.png\" alt=\"A shot\"> and <img src=\"https://example.com/a(b).png\" alt=\"Remote\"></p>"
            ),
            "See ![A shot](assets/pic.png) and ![Remote](<https://example.com/a(b).png>)"
        );
        assert_eq!(md("<img src=\"gone.png\" alt=\"\">"), "![](gone.png)");
    }

    #[test]
    fn checkbox_inputs_become_task_items() {
        assert_eq!(
            md(
                "<ul><li><input type=\"checkbox\"> Todo</li><li><input type=\"CHECKBOX\" checked> Done</li></ul>"
            ),
            "- [ ] Todo\n- [x] Done"
        );
        assert_eq!(
            md("<ol><li><input type=\"checkbox\"> First</li></ol>"),
            "1. [ ] First"
        );
    }

    #[test]
    fn fenced_code_keeps_its_language_and_backticks() {
        assert_eq!(
            md("<pre><code class=\"language-rust\">let a = 1;\n</code></pre>"),
            "```rust\nlet a = 1;\n```"
        );
        assert_eq!(
            md("<pre><code class=\"language-js\">const s = ```;\n</code></pre>"),
            "````js\nconst s = ```;\n````"
        );
    }

    #[test]
    fn inline_code_handles_backticks_and_spacing() {
        assert_eq!(
            md("<p>Use <code>foo</code> and <code>a ` b</code> and <code>a``b</code></p>"),
            "Use `foo` and ``a ` b`` and ```a``b```"
        );
        assert_eq!(md("<p><code> padded </code></p>"), "`  padded  `");
    }

    #[test]
    fn mark_sup_sub_are_plain_text_and_scripts_comments_are_skipped() {
        assert_eq!(
            md("<p><mark>hi</mark> x<sup>2</sup> H<sub>2</sub>O</p>"),
            "hi x2 H2O"
        );
        assert_eq!(
            md("<p>a</p><script>alert(1)</script><style>x{}</style><!-- hidden --><p>b</p>"),
            "a\n\nb"
        );
    }

    fn nested_table(levels: usize, leaf: &str) -> String {
        let mut html = String::new();
        for _ in 0..levels {
            html.push_str("<table><tr><td>");
        }
        html.push_str(leaf);
        for _ in 0..levels {
            html.push_str("</td></tr></table>");
        }
        html
    }

    #[test]
    fn deeply_nested_tables_are_bounded_and_keep_text() {
        for levels in [64, 1000] {
            let output = md(&nested_table(levels, "deep cell"));
            assert!(output.contains("deep cell"), "{output}");
            assert!(output.len() < 10_000, "len {}", output.len());
        }
    }

    #[test]
    fn oversized_expanded_table_falls_back_to_bounded_plain_rows() {
        let mut html = String::from("<table><tr>");
        for column in 0..120 {
            html.push_str(&format!("<td>h{column}</td>"));
        }
        html.push_str("</tr>");
        for row in 0..100 {
            html.push_str(&format!("<tr><td>r{row}</td></tr>"));
        }
        html.push_str("</table>");
        let output = md(&html);
        assert!(
            output.len() < MAX_TABLE_BYTES + 64 * 1024,
            "len {}",
            output.len()
        );
        assert!(output.contains("h0"), "{output}");
        assert!(output.contains("h119"), "{output}");
        assert!(output.contains("r0"), "{output}");
        assert!(output.contains("r99"), "{output}");
        // No giant padding: the last row is not padded out to 120 columns.
        let last = output
            .lines()
            .find(|line| line.contains("r99"))
            .unwrap_or("");
        assert!(last.len() < 500, "padded row: {}", last.len());
    }

    #[test]
    fn many_cells_budget_is_bounded_and_preserves_text() {
        let cells = MAX_TABLE_CELLS + 100;
        let mut html = String::from("<table><tr>");
        for _ in 0..cells {
            html.push_str("<td>x</td>");
        }
        html.push_str("</tr></table>");
        let output = md(&html);
        assert!(
            output.len() < MAX_TABLE_BYTES + 64 * 1024,
            "len {}",
            output.len()
        );
        assert_eq!(output.matches('x').count(), cells);
    }

    #[test]
    fn adjacent_inline_code_spans_merge_before_choosing_delimiters() {
        assert_eq!(md("<p><code>a</code><code>b</code></p>"), "`ab`");
        assert_eq!(
            md("<p><code>a</code><code>b</code> <code>c</code></p>"),
            "`ab` `c`"
        );
        assert_eq!(
            md("<p><code>a</code><span></span><code>b</code></p>"),
            "`ab`"
        );
    }

    #[test]
    fn fallback_caption_is_charged_to_the_table_byte_budget() {
        let caption = "c".repeat(MAX_TABLE_BYTES + 5);
        let mut html = format!("<table><caption>{caption}</caption><tr>");
        for _ in 0..(MAX_TABLE_CELLS + 1) {
            html.push_str("<td>x</td>");
        }
        html.push_str("</tr></table>");
        let output = md(&html);
        assert!(
            output.len() <= MAX_TABLE_BYTES,
            "fallback output is capped: len {}",
            output.len()
        );
        assert!(!output.contains(&caption));
    }

    #[test]
    fn multiline_cells_use_a_separator_read_preview_keeps() {
        assert_eq!(
            md("<table><tr><td>a<br>b</td><td>c</td></tr></table>"),
            "| a / b | c |\n| --- | --- |"
        );
    }

    #[test]
    fn a_rowspan_rectangle_is_rejected_before_resizing_the_grid() {
        let width = MAX_TABLE_CELLS / 2;
        let rows_count = width;
        let mut rows = Vec::with_capacity(rows_count);
        let mut cells: Vec<TableCell> = (0..width.saturating_sub(1))
            .map(|_| TableCell {
                text: "x".to_owned(),
                align: None,
                rowspan: 1,
                colspan: 1,
            })
            .collect();
        // Place the tall cell after the ordinary cells so processing it would
        // resize every row to the full width before the final rectangle check.
        cells.push(TableCell {
            text: "span".to_owned(),
            align: None,
            rowspan: rows_count,
            colspan: 1,
        });
        rows.push(TableRow {
            header: true,
            cells,
        });
        for _ in 1..rows_count {
            rows.push(TableRow {
                header: false,
                cells: Vec::new(),
            });
        }
        let mut lengths = vec![0usize; rows.len()];
        let mut max_allocated = 0usize;
        let result = expand_table_rows_with(&rows, |row, len| {
            if len > lengths[row] {
                lengths[row] = len;
            }
            let total: usize = lengths.iter().sum();
            max_allocated = max_allocated.max(total);
        });
        assert!(result.is_none(), "the oversized grid is rejected");
        assert!(
            max_allocated <= MAX_TABLE_CELLS,
            "rejected before the rowspan resize allocates past the budget: {max_allocated}"
        );
    }

    #[test]
    fn a_sparse_oversized_rectangle_falls_back_before_padding() {
        let width = MAX_TABLE_CELLS / 2 + 1;
        let mut rows = Vec::with_capacity(MAX_TABLE_CELLS - width + 1);
        rows.push(TableRow {
            header: true,
            cells: (0..width)
                .map(|_| TableCell {
                    text: "x".to_owned(),
                    align: None,
                    rowspan: 1,
                    colspan: 1,
                })
                .collect(),
        });
        for _ in 0..(MAX_TABLE_CELLS - width) {
            rows.push(TableRow {
                header: false,
                cells: vec![TableCell {
                    text: "x".to_owned(),
                    align: None,
                    rowspan: 1,
                    colspan: 1,
                }],
            });
        }
        assert_eq!(rows.len(), MAX_TABLE_CELLS - width + 1);
        assert!(
            expand_table_rows(&rows).is_none(),
            "a sparse table whose padded rectangle exceeds the cell budget is refused"
        );
    }

    #[test]
    fn table_spans_preserve_column_positions_with_empty_continuation_cells() {
        let output =
            md("<table><tr><td rowspan=\"2\">A</td><td>B</td></tr><tr><td>C</td></tr></table>");
        let lines: Vec<&str> = output.lines().collect();
        assert_eq!(lines[0], "| A | B |", "{output}");
        let c_row = lines.iter().find(|line| line.contains('C')).expect("C row");
        assert!(c_row.starts_with("|  | C"), "C stays under B: {output}");
        let colspan =
            md("<table><tr><td colspan=\"2\">Wide</td></tr><tr><td>X</td><td>Y</td></tr></table>");
        assert!(
            colspan.lines().next().unwrap_or("").starts_with("| Wide"),
            "{colspan}"
        );
    }

    #[test]
    fn a_table_inside_a_list_item_consumes_the_item_marker_once() {
        let output = md("<ul><li><table><tr><td>A</td></tr></table></li></ul>");
        assert!(output.starts_with("- | A |"), "{output}");
        let lines: Vec<&str> = output.lines().collect();
        assert!(
            lines.iter().skip(1).all(|line| line.starts_with("  |")),
            "continuation rows align under the marker: {output}"
        );
    }
}
