//! Safe, single-file Markdown → HTML export for a note.
//!
//! Image destinations resolved to attachments use vault-root-relative paths, so
//! an exported note must remain at the vault root for those images to resolve.
//!
//! The renderer is intentionally pure and standard-library only. It emits a
//! complete offline HTML5 document with inline CSS, no JavaScript and no remote
//! network assets. Raw HTML in the note is always escaped as text; links and
//! image sources are filtered to safe schemes before they reach an attribute,
//! so a note cannot inject script or event handlers into the exported page.
//!
//! The supported Markdown is the subset Muninn notes use: ATX headings,
//! paragraphs with single line breaks, emphasis, strikethrough, inline code,
//! fenced code blocks, blockquotes and `[!note]` callouts, ordered, unordered
//! and task lists, GFM pipe tables, horizontal rules, links, images and a
//! read-only frontmatter properties table. Wikilinks that were not rewritten
//! by [`Vault::preview_note`] are shown as escaped label text.
//!
//! Use [`render_note_html`] when the caller already has (possibly rewritten)
//! Markdown, or [`render_vault_note_html`] to preview a note and render it in
//! one step.

use crate::frontmatter::{Frontmatter, FrontmatterValue};
use crate::vault::{Vault, rel_path};

/// Which colour scheme the exported document should use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HtmlTheme {
    /// Follow the reader's `prefers-color-scheme` setting.
    #[default]
    Auto,
    /// Always use the light palette.
    Light,
    /// Always use the dark palette.
    Dark,
}

/// Options for [`render_note_html`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlOptions {
    /// Render non-empty frontmatter as a properties table before the body.
    /// Defaults to `true`.
    pub frontmatter: bool,
    /// Colour scheme for the standalone document. Defaults to
    /// [`HtmlTheme::Auto`].
    pub theme: HtmlTheme,
}

impl Default for HtmlOptions {
    fn default() -> Self {
        Self {
            frontmatter: true,
            theme: HtmlTheme::Auto,
        }
    }
}

/// Render `source` as a standalone, safe HTML5 document titled `title`.
///
/// `source` is Markdown, typically the output of [`Vault::preview_note`] so
/// wikilinks, tags and attachment embeds have already been rewritten. The
/// returned string is complete (`<!doctype html>` through `</html>`) and
/// contains inline CSS only. Raw HTML, unsafe URLs and attribute-breaking
/// characters are escaped or refused.
#[must_use]
pub fn render_note_html(source: &str, title: &str, options: HtmlOptions) -> String {
    render_note_html_with_context(source, title, options, RenderContext::default())
}

/// Optional vault context used to resolve `attachment:` image destinations to
/// vault-relative paths when rendering a vault note.
#[derive(Clone, Copy, Default)]
struct RenderContext<'a> {
    vault: Option<&'a Vault>,
    note_id: usize,
}

impl RenderContext<'_> {
    fn resolve_attachment(&self, target: &str) -> Option<String> {
        let vault = self.vault?;
        let path = vault.attachment_path(target, self.note_id)?;
        rel_path(&path, &vault.root)
    }
}

fn render_note_html_with_context(
    source: &str,
    title: &str,
    options: HtmlOptions,
    ctx: RenderContext<'_>,
) -> String {
    let frontmatter = Frontmatter::parse(source);
    let display_title = if title.trim().is_empty() {
        "Untitled"
    } else {
        title
    };

    let mut out = String::with_capacity(source.len() + source.len() / 2 + 4096);
    out.push_str("<!doctype html>\n<html lang=\"en\"");
    match options.theme {
        HtmlTheme::Auto => {}
        HtmlTheme::Light => out.push_str(" data-theme=\"light\""),
        HtmlTheme::Dark => out.push_str(" data-theme=\"dark\""),
    }
    out.push_str(">\n<head>\n<meta charset=\"utf-8\">\n");
    out.push_str(
        "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>",
    );
    escape_html_into(display_title, &mut out);
    out.push_str("</title>\n<style>\n");
    out.push_str(STYLES);
    out.push_str("\n</style>\n</head>\n<body>\n<main class=\"note\">\n");
    out.push_str("<header class=\"note-header\"><h1 class=\"note-title\">");
    escape_html_into(display_title, &mut out);
    out.push_str("</h1></header>\n");

    if options.frontmatter && !frontmatter.is_empty() {
        render_properties(&frontmatter, &mut out);
    }

    let body = source.get(frontmatter.body_start()..).unwrap_or_default();
    let body = body.strip_prefix('\u{feff}').unwrap_or(body);
    let lines: Vec<String> = body
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect();
    render_blocks(&lines, &mut out, ctx);

    out.push_str("</main>\n</body>\n</html>\n");
    out
}

/// Render a vault note by id: rewrite its wikilinks and attachments with
/// [`Vault::preview_note`], then render it with default [`HtmlOptions`].
///
/// Attachment image sources are resolved through [`Vault::attachment_path`]
/// and emitted vault-root-relative (with `/` separators), so the exported
/// HTML assumes it is saved at the vault root. `#`, `?` and `%` in resolved
/// attachment paths are percent-encoded.
///
/// Returns `None` for an unknown id and for a locked note that has no session
/// plaintext overlay, so a ciphertext envelope is never shown as note content.
#[must_use]
pub fn render_vault_note_html(vault: &Vault, id: usize) -> Option<String> {
    render_vault_note_html_with_options(vault, id, HtmlOptions::default())
}

/// [`render_vault_note_html`] with explicit options.
///
/// Attachment image sources are resolved atomically through
/// [`Vault::attachment_path`] and emitted relative to the vault root;
/// save the HTML at the vault root for those paths to refer to the stored
/// files. `#`, `?` and `%` in emitted attachment paths are percent-encoded.
///
/// Returns `None` for an unknown id and for a locked note that has no session
/// plaintext overlay.
#[must_use]
pub fn render_vault_note_html_with_options(
    vault: &Vault,
    id: usize,
    options: HtmlOptions,
) -> Option<String> {
    let note = vault.notes.get(id)?;
    let source = note.readable_source()?;
    let rewritten = vault.preview_note(source, id);
    let ctx = RenderContext {
        vault: Some(vault),
        note_id: id,
    };
    Some(render_note_html_with_context(
        &rewritten,
        &note.title,
        options,
        ctx,
    ))
}

const STYLES: &str = r#":root {
  color-scheme: light dark;
  --bg: #fcfcfd;
  --fg: #1c1e26;
  --muted: #5f6675;
  --border: #d8dce6;
  --panel: #f3f5f9;
  --code-bg: #eef1f6;
  --accent: #2f5fb3;
  --quote: #6b7385;
  --callout-bg: #eef4ff;
  --callout-border: #6b95dd;
  --mark: #ffe7a3;
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    --bg: #17191f;
    --fg: #e7e9ef;
    --muted: #a0a7b8;
    --border: #363b49;
    --panel: #20232c;
    --code-bg: #242833;
    --accent: #8ab4ff;
    --quote: #a7afc0;
    --callout-bg: #1e2a40;
    --callout-border: #5e8ad6;
    --mark: #5b4c1d;
  }
}
:root[data-theme="dark"] {
  --bg: #17191f;
  --fg: #e7e9ef;
  --muted: #a0a7b8;
  --border: #363b49;
  --panel: #20232c;
  --code-bg: #242833;
  --accent: #8ab4ff;
  --quote: #a7afc0;
  --callout-bg: #1e2a40;
  --callout-border: #5e8ad6;
  --mark: #5b4c1d;
}
* { box-sizing: border-box; }
html { background: var(--bg); color: var(--fg); }
body {
  margin: 0;
  font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
  font-size: 16px;
  line-height: 1.65;
  background: var(--bg);
  color: var(--fg);
}
.note { max-width: 860px; margin: 0 auto; padding: 2rem 1.25rem 4rem; }
.note-header { border-bottom: 1px solid var(--border); margin-bottom: 1.5rem; }
.note-title { font-size: clamp(1.7rem, 4vw, 2.4rem); line-height: 1.2; margin: 0 0 0.75rem; overflow-wrap: anywhere; }
h1, h2, h3, h4, h5, h6 { line-height: 1.25; margin: 1.5em 0 0.6em; overflow-wrap: anywhere; }
p { margin: 0.85em 0; overflow-wrap: anywhere; }
a { color: var(--accent); text-underline-offset: 0.15em; overflow-wrap: anywhere; }
.missing-link { color: var(--muted); text-decoration-style: dotted; }
.tag-link, .wiki-link { text-decoration-thickness: 1px; }
code {
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 0.92em;
  background: var(--code-bg);
  border-radius: 4px;
  padding: 0.12em 0.32em;
  overflow-wrap: anywhere;
}
pre {
  background: var(--code-bg);
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 0.9rem 1rem;
  overflow-x: auto;
  line-height: 1.5;
}
pre code { background: transparent; padding: 0; border-radius: 0; font-size: 0.9em; white-space: pre; }
blockquote {
  margin: 1em 0;
  padding: 0.2rem 0 0.2rem 1rem;
  border-left: 4px solid var(--border);
  color: var(--quote);
}
blockquote p { margin: 0.5em 0; }
blockquote.callout {
  color: var(--fg);
  background: var(--callout-bg);
  border-left: 4px solid var(--callout-border);
  border-radius: 0 8px 8px 0;
  padding: 0.65rem 1rem;
}
.callout-title { font-weight: 650; margin: 0 0 0.35em; }
.callout-note, .callout-info { --callout-border: #4c7bd9; }
.callout-tip, .callout-success { --callout-border: #2e9d67; }
.callout-warning, .callout-caution { --callout-border: #c18418; }
.callout-danger, .callout-error, .callout-bug { --callout-border: #cf4b4b; }
ul, ol { padding-left: 1.5rem; margin: 0.75em 0; }
li { margin: 0.25em 0; }
li.task { list-style: none; margin-left: -1.35rem; }
li.task input { margin: 0 0.45em 0 0; vertical-align: middle; }
li > p { margin: 0.3em 0; }
hr { border: 0; border-top: 1px solid var(--border); margin: 1.8rem 0; }
img { display: block; max-width: 100%; height: auto; border-radius: 6px; margin: 1em 0; }
.table-wrap { overflow-x: auto; margin: 1em 0; }
table { border-collapse: collapse; width: 100%; font-size: 0.95em; }
th, td { border: 1px solid var(--border); padding: 0.45em 0.65em; text-align: left; vertical-align: top; }
thead th { background: var(--panel); }
.align-left { text-align: left; }
.align-center { text-align: center; }
.align-right { text-align: right; }
.properties {
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 0.65rem 0.85rem;
  margin: 0 0 1.5rem;
}
.properties summary { cursor: pointer; font-weight: 600; color: var(--muted); }
.properties-table { margin-top: 0.6rem; font-size: 0.92em; }
.properties-table th { width: 30%; color: var(--muted); font-weight: 600; }
.properties-table th, .properties-table td { border: 0; border-top: 1px solid var(--border); padding: 0.35em 0.5em; }
.property-list { margin: 0; padding-left: 1.2rem; }
@media (max-width: 600px) {
  .note { padding: 1.25rem 0.9rem 3rem; }
  body { font-size: 15px; }
}
@media print {
  body { background: #fff; color: #000; }
  .note { max-width: none; padding: 0; }
}"#;

fn render_properties(frontmatter: &Frontmatter, out: &mut String) {
    out.push_str("<details class=\"properties\" open>\n<summary>Properties</summary>\n");
    out.push_str("<table class=\"properties-table\"><tbody>\n");
    for (key, value) in frontmatter.iter() {
        out.push_str("<tr><th scope=\"row\">");
        escape_html_into(key, out);
        out.push_str("</th><td>");
        match value {
            FrontmatterValue::Text(text) => escape_multiline(text, out),
            FrontmatterValue::List(items) => {
                if items.is_empty() {
                    out.push_str("<span class=\"muted\">[]</span>");
                } else {
                    out.push_str("<ul class=\"property-list\">");
                    for item in items {
                        out.push_str("<li>");
                        escape_multiline(item, out);
                        out.push_str("</li>");
                    }
                    out.push_str("</ul>");
                }
            }
        }
        out.push_str("</td></tr>\n");
    }
    out.push_str("</tbody></table>\n</details>\n");
}

fn escape_multiline(text: &str, out: &mut String) {
    let mut first = true;
    for line in text.split('\n') {
        if !first {
            out.push_str("<br>\n");
        }
        first = false;
        escape_html_into(line.strip_suffix('\r').unwrap_or(line), out);
    }
}

fn escape_html_into(text: &str, out: &mut String) {
    for c in text.chars() {
        push_escaped_char(c, out);
    }
}

fn push_escaped_char(c: char, out: &mut String) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        _ => out.push(c),
    }
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// Leading indentation in columns plus the remainder of the line.
fn leading_indent_and_rest(line: &str) -> (usize, &str) {
    let mut width = 0;
    let mut end = 0;
    for (index, c) in line.char_indices() {
        match c {
            ' ' => width += 1,
            '\t' => width += 4 - width % 4,
            _ => break,
        }
        end = index + c.len_utf8();
    }
    (width, &line[end..])
}

/// Remove up to `max_columns` of leading indentation, stopping at non-space.
fn strip_indent(line: &str, max_columns: usize) -> &str {
    let mut width = 0;
    let mut end = 0;
    for (index, c) in line.char_indices() {
        let next = match c {
            ' ' => width + 1,
            '\t' => width + 4 - width % 4,
            _ => break,
        };
        if next > max_columns {
            break;
        }
        width = next;
        end = index + c.len_utf8();
    }
    &line[end..]
}

fn render_blocks(lines: &[String], out: &mut String, ctx: RenderContext<'_>) {
    let mut i = 0;
    while i < lines.len() {
        if is_blank(&lines[i]) {
            i += 1;
            continue;
        }
        let line = lines[i].as_str();

        if let Some(fence) = parse_fence_open(line) {
            i += 1;
            let mut code = String::new();
            while i < lines.len() {
                if is_fence_close(&lines[i], &fence) {
                    i += 1;
                    break;
                }
                code.push_str(strip_indent(&lines[i], fence.indent));
                code.push('\n');
                i += 1;
            }
            out.push_str("<pre><code");
            if let Some(lang) = fence.info.split_whitespace().next() {
                out.push_str(" class=\"language-");
                escape_html_into(lang, out);
                out.push('"');
            }
            out.push('>');
            escape_html_into(&code, out);
            out.push_str("</code></pre>\n");
            continue;
        }

        if let Some((level, content)) = parse_heading(line) {
            out.push_str(&format!("<h{level}>"));
            render_inline_into(content, out, ctx);
            out.push_str(&format!("</h{level}>\n"));
            i += 1;
            continue;
        }

        if is_hr(line) {
            out.push_str("<hr>\n");
            i += 1;
            continue;
        }

        if let Some(rest) = strip_quote_marker(line) {
            let mut quote_lines = vec![rest.to_owned()];
            i += 1;
            while i < lines.len() {
                if let Some(rest) = strip_quote_marker(&lines[i]) {
                    quote_lines.push(rest.to_owned());
                    i += 1;
                } else {
                    break;
                }
            }
            render_blockquote(&quote_lines, out, ctx);
            continue;
        }

        if parse_table(lines, i).is_some() {
            i = render_table(lines, i, out, ctx);
            continue;
        }

        if let Some(marker) = parse_list_marker(line)
            && marker.indent <= 3
        {
            i = render_list(lines, i, &marker, out, ctx);
            continue;
        }

        let mut paragraph = vec![line.to_owned()];
        i += 1;
        while i < lines.len() && !is_blank(&lines[i]) && !starts_block(lines, i) {
            paragraph.push(lines[i].clone());
            i += 1;
        }
        let joined = paragraph.join("\n");
        out.push_str("<p>");
        render_inline_into(&joined, out, ctx);
        out.push_str("</p>\n");
    }
}

fn render_blockquote(lines: &[String], out: &mut String, ctx: RenderContext<'_>) {
    if let Some(first) = lines.first()
        && let Some((kind, title)) = parse_callout(first)
    {
        out.push_str("<blockquote class=\"callout callout-");
        escape_html_into(&kind, out);
        out.push_str("\">\n<p class=\"callout-title\">");
        render_inline_into(&title, out, ctx);
        out.push_str("</p>\n");
        if lines.len() > 1 {
            render_blocks(&lines[1..], out, ctx);
        }
        out.push_str("</blockquote>\n");
        return;
    }
    out.push_str("<blockquote>\n");
    render_blocks(lines, out, ctx);
    out.push_str("</blockquote>\n");
}

fn parse_callout(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix("[!")?;
    let close = inner.find(']')?;
    let kind = &inner[..close];
    if kind.is_empty()
        || !kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let rest = inner[close + 1..].trim();
    let class = kind.to_ascii_lowercase();
    let title = if rest.is_empty() {
        let mut chars = class.chars();
        let first = chars.next()?;
        format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
    } else {
        rest.to_owned()
    };
    Some((class, title))
}

fn starts_block(lines: &[String], i: usize) -> bool {
    let line = lines[i].as_str();
    parse_fence_open(line).is_some()
        || parse_heading(line).is_some()
        || is_hr(line)
        || strip_quote_marker(line).is_some()
        || parse_list_marker(line).is_some_and(|marker| marker.indent <= 3)
        || parse_table(lines, i).is_some()
}

fn strip_quote_marker(line: &str) -> Option<&str> {
    let (indent, rest) = leading_indent_and_rest(line);
    if indent > 3 {
        return None;
    }
    let after = rest.strip_prefix('>')?;
    let after = after.strip_prefix(' ').unwrap_or(after);
    Some(after)
}

struct FenceOpen<'a> {
    ch: char,
    len: usize,
    indent: usize,
    info: &'a str,
}

fn parse_fence_open(line: &str) -> Option<FenceOpen<'_>> {
    let (indent, rest) = leading_indent_and_rest(line);
    if indent > 3 {
        return None;
    }
    let ch = rest.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = rest.chars().take_while(|&c| c == ch).count();
    if len < 3 {
        return None;
    }
    let info = &rest[len..];
    if ch == '`' && info.contains('`') {
        return None;
    }
    Some(FenceOpen {
        ch,
        len,
        indent,
        info: info.trim(),
    })
}

fn is_fence_close(line: &str, fence: &FenceOpen<'_>) -> bool {
    let (indent, rest) = leading_indent_and_rest(line);
    if indent > 3 {
        return false;
    }
    let len = rest.chars().take_while(|&c| c == fence.ch).count();
    if len < fence.len {
        return false;
    }
    rest[len..].chars().all(|c| c == ' ' || c == '\t')
}

fn parse_heading(line: &str) -> Option<(usize, &str)> {
    let (indent, rest) = leading_indent_and_rest(line);
    if indent > 3 {
        return None;
    }
    let hashes = rest.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let after = &rest[hashes..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    let content = after.trim();
    Some((hashes, strip_closing_hashes(content)))
}

fn strip_closing_hashes(content: &str) -> &str {
    let trimmed = content.trim_end();
    let without = trimmed.trim_end_matches('#');
    if without.len() == trimmed.len() {
        return trimmed;
    }
    if without.is_empty() || without.ends_with([' ', '\t']) {
        without.trim_end()
    } else {
        trimmed
    }
}

fn is_hr(line: &str) -> bool {
    let (indent, rest) = leading_indent_and_rest(line);
    if indent > 3 {
        return false;
    }
    let mut first = None;
    let mut count = 0;
    for c in rest.chars() {
        if c.is_whitespace() {
            continue;
        }
        if !matches!(c, '-' | '*' | '_') {
            return false;
        }
        match first {
            Some(existing) if existing != c => return false,
            None => first = Some(c),
            _ => {}
        }
        count += 1;
    }
    count >= 3
}

struct ListMarker<'a> {
    ordered: bool,
    start: usize,
    indent: usize,
    content_indent: usize,
    content: &'a str,
    task: Option<bool>,
}

fn parse_list_marker(line: &str) -> Option<ListMarker<'_>> {
    let (indent, rest) = leading_indent_and_rest(line);
    let bytes = rest.as_bytes();
    let first = *bytes.first()?;
    let mut ordered = false;
    let mut start: usize = 1;
    let marker_len;

    if matches!(first, b'-' | b'*' | b'+') {
        if bytes.len() > 1 && !bytes[1].is_ascii_whitespace() {
            return None;
        }
        marker_len = 1;
    } else if first.is_ascii_digit() {
        let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 || digits > 9 {
            return None;
        }
        let after_digits = &rest[digits..];
        let delimiter = *after_digits.as_bytes().first()?;
        if delimiter != b'.' && delimiter != b')' {
            return None;
        }
        let after_delimiter = &after_digits[1..];
        if !after_delimiter.is_empty() && !after_delimiter.as_bytes()[0].is_ascii_whitespace() {
            return None;
        }
        start = rest[..digits].parse().ok()?;
        ordered = true;
        marker_len = digits + 1;
    } else {
        return None;
    }

    let after_marker = &rest[marker_len..];
    let ws_len = after_marker
        .bytes()
        .take_while(|b| *b == b' ' || *b == b'\t')
        .count();
    let content = &after_marker[ws_len..];
    let (content, task) = parse_task_checkbox(content);
    Some(ListMarker {
        ordered,
        start,
        indent,
        content_indent: indent + marker_len + ws_len,
        content,
        task,
    })
}

fn parse_task_checkbox(content: &str) -> (&str, Option<bool>) {
    let bytes = content.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'[' && bytes[2] == b']' {
        let checked = match bytes[1] {
            b' ' => Some(false),
            b'x' | b'X' => Some(true),
            _ => None,
        };
        if let Some(checked) = checked {
            let rest = &content[3..];
            if rest.is_empty() || rest.as_bytes()[0].is_ascii_whitespace() {
                return (rest.trim_start_matches([' ', '\t']), Some(checked));
            }
        }
    }
    (content, None)
}

fn render_list(
    lines: &[String],
    mut i: usize,
    first: &ListMarker<'_>,
    out: &mut String,
    ctx: RenderContext<'_>,
) -> usize {
    let ordered = first.ordered;
    let start = first.start;
    let base_indent = first.indent;
    if ordered {
        if start == 1 {
            out.push_str("<ol>\n");
        } else {
            out.push_str(&format!("<ol start=\"{start}\">\n"));
        }
    } else {
        out.push_str("<ul>\n");
    }

    while i < lines.len() {
        let Some(marker) = parse_list_marker(&lines[i]) else {
            break;
        };
        if marker.indent != base_indent || marker.ordered != ordered {
            break;
        }
        let content_indent = marker.content_indent;
        let task = marker.task;
        let mut item_lines = vec![marker.content.to_owned()];
        i += 1;

        while i < lines.len() {
            let line = lines[i].as_str();
            if is_blank(line) {
                let mut j = i;
                while j < lines.len() && is_blank(&lines[j]) {
                    j += 1;
                }
                if j >= lines.len() {
                    i = j;
                    break;
                }
                let next_line = lines[j].as_str();
                let (next_indent, _) = leading_indent_and_rest(next_line);
                let next_marker = parse_list_marker(next_line);
                let continues = next_indent > base_indent
                    || (next_indent == base_indent
                        && next_marker.is_some_and(|m| m.ordered == ordered));
                if !continues {
                    break;
                }
                item_lines.push(String::new());
                i += 1;
                continue;
            }

            let (indent, rest) = leading_indent_and_rest(line);
            if indent == base_indent {
                if parse_list_marker(line).is_some() || starts_block(lines, i) {
                    break;
                }
                item_lines.push(rest.to_owned());
                i += 1;
                continue;
            }
            if indent < base_indent {
                break;
            }
            item_lines.push(strip_indent(line, content_indent).to_owned());
            i += 1;
        }

        while item_lines.last().is_some_and(|line| is_blank(line)) {
            item_lines.pop();
        }
        let mut item_html = String::new();
        render_blocks(&item_lines, &mut item_html, ctx);
        if let Some(checked) = task {
            let checkbox = if checked {
                "<input type=\"checkbox\" disabled checked> "
            } else {
                "<input type=\"checkbox\" disabled> "
            };
            if let Some(rest) = item_html.strip_prefix("<p>") {
                item_html = format!("<p>{checkbox}{rest}");
            } else {
                item_html.insert_str(0, checkbox);
            }
            out.push_str("<li class=\"task\">");
        } else {
            out.push_str("<li>");
        }
        out.push_str(&item_html);
        out.push_str("</li>\n");
    }

    out.push_str(if ordered { "</ol>\n" } else { "</ul>\n" });
    i
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Alignment {
    None,
    Left,
    Center,
    Right,
}

fn parse_table(lines: &[String], i: usize) -> Option<Vec<Alignment>> {
    let header = lines.get(i)?;
    if !header.contains('|') {
        return None;
    }
    let delimiter = lines.get(i + 1)?;
    if !delimiter.contains('|') {
        return None;
    }
    let header_cells = split_table_row(header);
    let delimiter_cells = split_table_row(delimiter);
    if header_cells.is_empty() || header_cells.len() != delimiter_cells.len() {
        return None;
    }
    let mut aligns = Vec::with_capacity(delimiter_cells.len());
    for cell in &delimiter_cells {
        aligns.push(parse_alignment(cell)?);
    }
    Some(aligns)
}

fn parse_alignment(cell: &str) -> Option<Alignment> {
    let cell = cell.trim();
    if cell.is_empty() {
        return None;
    }
    let left = cell.starts_with(':');
    let right = cell.ends_with(':') && cell.len() > 1;
    let mut middle = cell;
    if left {
        middle = &middle[1..];
    }
    if right {
        if middle.is_empty() {
            return None;
        }
        middle = &middle[..middle.len() - 1];
    }
    if middle.is_empty() || !middle.bytes().all(|b| b == b'-') {
        return None;
    }
    Some(match (left, right) {
        (true, true) => Alignment::Center,
        (true, false) => Alignment::Left,
        (false, true) => Alignment::Right,
        (false, false) => Alignment::None,
    })
}

fn split_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let starts_pipe = chars.first() == Some(&'|');
    let mut ended_pipe = false;
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut in_code = false;
    let mut code_run = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            current.push('\\');
            current.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '`' {
            let start = i;
            while i < chars.len() && chars[i] == '`' {
                i += 1;
            }
            let run = i - start;
            for _ in 0..run {
                current.push('`');
            }
            if !in_code {
                in_code = true;
                code_run = run;
            } else if code_run == run {
                in_code = false;
            }
            continue;
        }
        if c == '|' && !in_code {
            cells.push(current.trim().to_owned());
            current.clear();
            if i + 1 == chars.len() {
                ended_pipe = true;
            }
            i += 1;
            continue;
        }
        current.push(c);
        i += 1;
    }
    cells.push(current.trim().to_owned());
    if starts_pipe && !cells.is_empty() {
        cells.remove(0);
    }
    if ended_pipe && !cells.is_empty() {
        cells.pop();
    }
    cells
}

fn render_table(lines: &[String], start: usize, out: &mut String, ctx: RenderContext<'_>) -> usize {
    let Some(aligns) = parse_table(lines, start) else {
        return start;
    };
    let header_cells = split_table_row(&lines[start]);

    out.push_str("<div class=\"table-wrap\">\n<table>\n<thead>\n<tr>");
    for (index, align) in aligns.iter().enumerate() {
        out.push_str("<th");
        push_alignment_class(*align, out);
        out.push('>');
        if let Some(cell) = header_cells.get(index) {
            render_inline_into(cell, out, ctx);
        }
        out.push_str("</th>");
    }
    out.push_str("</tr>\n</thead>\n<tbody>\n");

    let mut i = start + 2;
    while i < lines.len() {
        let line = lines[i].as_str();
        if is_blank(line) || !line.contains('|') || starts_non_table_block(line) {
            break;
        }
        let mut cells = split_table_row(line);
        cells.resize(aligns.len(), String::new());
        out.push_str("<tr>");
        for (column, align) in aligns.iter().enumerate() {
            out.push_str("<td");
            push_alignment_class(*align, out);
            out.push('>');
            render_inline_into(&cells[column], out, ctx);
            out.push_str("</td>");
        }
        out.push_str("</tr>\n");
        i += 1;
    }

    out.push_str("</tbody>\n</table>\n</div>\n");
    i
}

fn starts_non_table_block(line: &str) -> bool {
    parse_heading(line).is_some()
        || parse_fence_open(line).is_some()
        || is_hr(line)
        || strip_quote_marker(line).is_some()
        || parse_list_marker(line).is_some_and(|marker| marker.indent <= 3)
}

fn push_alignment_class(align: Alignment, out: &mut String) {
    match align {
        Alignment::None => {}
        Alignment::Left => out.push_str(" class=\"align-left\""),
        Alignment::Center => out.push_str(" class=\"align-center\""),
        Alignment::Right => out.push_str(" class=\"align-right\""),
    }
}

fn render_inline_into(text: &str, out: &mut String, ctx: RenderContext<'_>) {
    let chars: Vec<char> = text.chars().collect();
    render_inline_chars(&chars, out, ctx);
}

fn render_inline_chars(chars: &[char], out: &mut String, ctx: RenderContext<'_>) {
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i = match c {
            '\\' => render_backslash(chars, i, out),
            '`' => render_code_span(chars, i, out),
            '!' if chars.get(i + 1) == Some(&'[') => {
                if let Some(link) = parse_link_at(chars, i) {
                    render_image(chars, link, out, ctx)
                } else {
                    push_escaped_char('!', out);
                    i + 1
                }
            }
            '[' => render_bracket(chars, i, out, ctx),
            '*' | '_' | '~' => render_emphasis(chars, i, c, out, ctx),
            '\n' => {
                trim_trailing_spaces(out);
                out.push_str("<br>\n");
                i + 1
            }
            '\r' => i + 1,
            '<' => render_autolink(chars, i, out),
            _ => {
                push_escaped_char(c, out);
                i + 1
            }
        };
    }
}

fn render_backslash(chars: &[char], i: usize, out: &mut String) -> usize {
    let c = chars[i];
    let Some(&next) = chars.get(i + 1) else {
        push_escaped_char(c, out);
        return i + 1;
    };
    if next == '\n' {
        trim_trailing_spaces(out);
        out.push_str("<br>\n");
        i + 2
    } else if next.is_ascii_punctuation() {
        push_escaped_char(next, out);
        i + 2
    } else {
        push_escaped_char(c, out);
        i + 1
    }
}

fn render_code_span(chars: &[char], i: usize, out: &mut String) -> usize {
    let run = count_run(chars, i, '`');
    let Some(close) = find_closing_backticks(chars, i + run, run) else {
        for _ in 0..run {
            out.push('`');
        }
        return i + run;
    };
    let mut content: String = chars[i + run..close].iter().copied().collect();
    content = content.replace('\n', " ");
    if content.len() >= 2
        && content.starts_with(' ')
        && content.ends_with(' ')
        && content.chars().any(|c| c != ' ')
    {
        content = content[1..content.len() - 1].to_owned();
    }
    out.push_str("<code>");
    escape_html_into(&content, out);
    out.push_str("</code>");
    close + run
}

fn render_image(
    chars: &[char],
    link: ParsedLink,
    out: &mut String,
    ctx: RenderContext<'_>,
) -> usize {
    let raw_label: String = chars[link.label_start..link.label_end]
        .iter()
        .copied()
        .collect();
    let alt = plain_text_from_label(&raw_label);
    if let Some(src) = sanitize_image_url(&link.dest, ctx) {
        out.push_str("<img src=\"");
        escape_html_into(&src, out);
        out.push_str("\" alt=\"");
        escape_html_into(&alt, out);
        out.push('"');
        if let Some(title) = link.title {
            out.push_str(" title=\"");
            escape_html_into(&title, out);
            out.push('"');
        }
        out.push('>');
    } else {
        escape_html_into(&alt, out);
    }
    link.end
}

fn render_bracket(chars: &[char], i: usize, out: &mut String, ctx: RenderContext<'_>) -> usize {
    if chars.get(i + 1) == Some(&'[')
        && let Some(end) = find_wikilink_end(chars, i + 2)
    {
        let inner: String = chars[i + 2..end].iter().copied().collect();
        let label = inner
            .split_once('|')
            .map_or(inner.as_str(), |(_, alias)| alias)
            .trim();
        out.push_str("<span class=\"wikilink\">");
        escape_html_into(label, out);
        out.push_str("</span>");
        return end + 2;
    }
    let Some(link) = parse_link_at(chars, i) else {
        out.push('[');
        return i + 1;
    };
    let label = &chars[link.label_start..link.label_end];
    if let Some(href) = sanitize_link_url(&link.dest) {
        out.push_str("<a href=\"");
        escape_html_into(&href, out);
        out.push('"');
        if let Some(class) = link_class(&link.dest) {
            out.push_str(" class=\"");
            out.push_str(class);
            out.push('"');
        }
        if let Some(title) = link.title {
            out.push_str(" title=\"");
            escape_html_into(&title, out);
            out.push('"');
        }
        out.push('>');
        render_inline_chars(label, out, ctx);
        out.push_str("</a>");
    } else {
        render_inline_chars(label, out, ctx);
    }
    link.end
}

fn render_autolink(chars: &[char], i: usize, out: &mut String) -> usize {
    let Some((href, end)) = try_autolink(chars, i) else {
        out.push_str("&lt;");
        return i + 1;
    };
    out.push_str("<a href=\"");
    escape_html_into(&href, out);
    out.push_str("\">");
    let label: String = chars[i + 1..end - 1].iter().copied().collect();
    escape_html_into(&label, out);
    out.push_str("</a>");
    end
}

fn trim_trailing_spaces(out: &mut String) {
    while out.ends_with(' ') {
        out.pop();
    }
}

fn count_run(chars: &[char], start: usize, needle: char) -> usize {
    let mut end = start;
    while end < chars.len() && chars[end] == needle {
        end += 1;
    }
    end - start
}

fn find_closing_backticks(chars: &[char], start: usize, run: usize) -> Option<usize> {
    let mut i = start;
    while i < chars.len() {
        if chars[i] == '`' {
            let found = count_run(chars, i, '`');
            if found == run {
                return Some(i);
            }
            i += found;
        } else {
            i += 1;
        }
    }
    None
}

fn find_wikilink_end(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start;
    while i + 1 < chars.len() {
        if chars[i] == '\n' {
            return None;
        }
        if chars[i] == ']' && chars[i + 1] == ']' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn render_emphasis(
    chars: &[char],
    i: usize,
    c: char,
    out: &mut String,
    ctx: RenderContext<'_>,
) -> usize {
    let run = count_run(chars, i, c);
    if c == '~' {
        if run < 2 {
            push_escaped_char(c, out);
            return i + 1;
        }
        if i + 2 < chars.len()
            && !chars[i + 2].is_whitespace()
            && let Some(close) = find_delimiter_close(chars, i + 2, '~', 2)
        {
            out.push_str("<del>");
            render_inline_chars(&chars[i + 2..close], out, ctx);
            out.push_str("</del>");
            return close + 2;
        }
        for _ in 0..run {
            out.push('~');
        }
        return i + run;
    }

    let (can_open, _) = delimiter_flanking(chars, i, run, c);
    if !can_open {
        for _ in 0..run {
            out.push(c);
        }
        return i + run;
    }

    if run >= 3
        && let Some(close) = find_delimiter_close(chars, i + 3, c, 3)
    {
        out.push_str("<strong><em>");
        render_inline_chars(&chars[i + 3..close], out, ctx);
        out.push_str("</em></strong>");
        return close + 3;
    }
    if run >= 2
        && let Some(close) = find_delimiter_close(chars, i + 2, c, 2)
    {
        out.push_str("<strong>");
        render_inline_chars(&chars[i + 2..close], out, ctx);
        out.push_str("</strong>");
        return close + 2;
    }
    if let Some(close) = find_delimiter_close(chars, i + 1, c, 1) {
        out.push_str("<em>");
        render_inline_chars(&chars[i + 1..close], out, ctx);
        out.push_str("</em>");
        return close + 1;
    }
    for _ in 0..run {
        out.push(c);
    }
    i + run
}

fn delimiter_flanking(chars: &[char], i: usize, run: usize, delim: char) -> (bool, bool) {
    let prev = i.checked_sub(1).and_then(|index| chars.get(index)).copied();
    let next = chars.get(i + run).copied();
    let prev_ws = prev.is_none_or(char::is_whitespace);
    let next_ws = next.is_none_or(char::is_whitespace);
    let prev_punct = prev.is_some_and(is_delimiter_punctuation);
    let next_punct = next.is_some_and(is_delimiter_punctuation);
    let prev_boundary = prev.is_none_or(|c| c.is_whitespace() || prev_punct);
    let next_boundary = next.is_none_or(|c| c.is_whitespace() || next_punct);
    let left_flanking = !next_ws && (!next_punct || prev_boundary);
    let right_flanking = !prev_ws && (!prev_punct || next_boundary);
    if delim == '_' {
        (
            left_flanking && (!right_flanking || prev_punct),
            right_flanking && (!left_flanking || next_punct),
        )
    } else {
        (left_flanking, right_flanking)
    }
}

fn is_delimiter_punctuation(c: char) -> bool {
    if c.is_ascii_punctuation() {
        return true;
    }
    !c.is_alphanumeric()
        && !c.is_whitespace()
        && !unicode_normalization::char::is_combining_mark(c)
        && !is_format_char(c)
}

/// Unicode General_Category=Format (Cf), which CommonMark does not count as
/// punctuation.
fn is_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061c}'
            | '\u{06dd}'
            | '\u{070f}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

fn find_delimiter_close(chars: &[char], start: usize, delim: char, count: usize) -> Option<usize> {
    let mut i = start;
    let mut nested: Vec<usize> = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if c == '`' {
            let run = count_run(chars, i, '`');
            if let Some(close) = find_closing_backticks(chars, i + run, run) {
                i = close + run;
            } else {
                i += run;
            }
            continue;
        }
        if c == delim {
            let run = count_run(chars, i, delim);
            let (can_open, right_flanking) = delimiter_flanking(chars, i, run, delim);
            let can_close = i > start && right_flanking;
            if can_close {
                let mut remaining = run;
                let mut consumed = 0usize;
                while let Some(&top) = nested.last() {
                    if remaining < top {
                        break;
                    }
                    remaining -= top;
                    consumed += top;
                    nested.pop();
                }
                if remaining >= count && nested.is_empty() {
                    let at = i + consumed;
                    let intra_word = delim == '_'
                        && count == 1
                        && at > 0
                        && chars[at - 1].is_alphanumeric()
                        && chars.get(at + count).is_some_and(|c| c.is_alphanumeric());
                    if !intra_word {
                        return Some(at);
                    }
                }
                // A run that can close is not a nested opener; letting an
                // unmatched ambiguous run open would consume the outer close.
                i += run;
                continue;
            }
            if can_open {
                nested.push(run);
            }
            i += run;
            continue;
        }
        i += 1;
    }
    None
}

struct ParsedLink {
    label_start: usize,
    label_end: usize,
    dest: String,
    title: Option<String>,
    end: usize,
}

fn parse_link_at(chars: &[char], start: usize) -> Option<ParsedLink> {
    let bracket = if chars.get(start) == Some(&'!') {
        start + 1
    } else {
        start
    };
    if chars.get(bracket) != Some(&'[') {
        return None;
    }
    let label_start = bracket + 1;
    let label_end = find_link_label_end(chars, label_start)?;
    if chars.get(label_end + 1) != Some(&'(') {
        return None;
    }
    let k = skip_inline_ws(chars, label_end + 2);
    let (dest, k) = if chars.get(k) == Some(&'<') {
        parse_angle_destination(chars, k)?
    } else {
        parse_bare_destination(chars, k)
    };
    let k = skip_inline_ws(chars, k);
    let (title, k) = parse_link_title(chars, k).ok()?;
    let k = skip_inline_ws(chars, k);
    if chars.get(k) != Some(&')') {
        return None;
    }
    Some(ParsedLink {
        label_start,
        label_end,
        dest: unescape_markdown(&dest),
        title,
        end: k + 1,
    })
}

fn find_link_label_end(chars: &[char], label_start: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut j = label_start;
    while j < chars.len() {
        let c = chars[j];
        if c == '\\' {
            j += 2;
            continue;
        }
        if c == '`' {
            let run = count_run(chars, j, '`');
            if let Some(close) = find_closing_backticks(chars, j + run, run) {
                j = close + run;
            } else {
                j += run;
            }
            continue;
        }
        if c == '[' {
            depth += 1;
        } else if c == ']' {
            depth -= 1;
            if depth == 0 {
                return Some(j);
            }
        }
        j += 1;
    }
    None
}

fn skip_inline_ws(chars: &[char], mut k: usize) -> usize {
    while k < chars.len() && chars[k].is_whitespace() {
        k += 1;
    }
    k
}

fn parse_angle_destination(chars: &[char], mut k: usize) -> Option<(String, usize)> {
    k += 1;
    let mut dest = String::new();
    while k < chars.len() {
        let c = chars[k];
        if c == '\\' && k + 1 < chars.len() {
            dest.push('\\');
            dest.push(chars[k + 1]);
            k += 2;
            continue;
        }
        if c == '>' {
            return Some((dest, k + 1));
        }
        if c == '\n' || c == '\r' {
            return None;
        }
        dest.push(c);
        k += 1;
    }
    None
}

fn parse_bare_destination(chars: &[char], mut k: usize) -> (String, usize) {
    let mut dest = String::new();
    let mut paren_depth = 0usize;
    while k < chars.len() {
        let c = chars[k];
        if c == '\\' && k + 1 < chars.len() {
            dest.push('\\');
            dest.push(chars[k + 1]);
            k += 2;
            continue;
        }
        if c == '(' {
            paren_depth += 1;
        } else if c == ')' {
            if paren_depth == 0 {
                break;
            }
            paren_depth -= 1;
        } else if c.is_whitespace() {
            break;
        }
        dest.push(c);
        k += 1;
    }
    (dest, k)
}

fn parse_link_title(chars: &[char], mut k: usize) -> Result<(Option<String>, usize), ()> {
    let Some(&open) = chars.get(k) else {
        return Ok((None, k));
    };
    if open != '"' && open != '\'' && open != '(' {
        return Ok((None, k));
    }
    let close = if open == '(' { ')' } else { open };
    k += 1;
    let mut raw = String::new();
    while k < chars.len() {
        let c = chars[k];
        if c == '\\' && k + 1 < chars.len() {
            raw.push('\\');
            raw.push(chars[k + 1]);
            k += 2;
            continue;
        }
        if c == close {
            return Ok((Some(unescape_markdown(&raw)), k + 1));
        }
        if c == '\n' || c == '\r' {
            return Err(());
        }
        raw.push(c);
        k += 1;
    }
    Err(())
}

fn unescape_markdown(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
            out.push(chars[i + 1]);
            i += 2;
        } else if chars[i] == '&'
            && let Some((decoded, used)) = decode_character_reference(&chars[i..])
        {
            out.push(decoded);
            i += used;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// Decode one HTML/Markdown character reference at the start of `chars`.
fn decode_character_reference(chars: &[char]) -> Option<(char, usize)> {
    let end = chars.iter().take(16).position(|&c| c == ';')?;
    let name: String = chars[1..end].iter().collect();
    if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
        return u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .map(|c| (c, end + 1));
    }
    if let Some(dec) = name.strip_prefix('#') {
        return dec
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|c| (c, end + 1));
    }
    let decoded = match name.as_str() {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{00a0}',
        _ => return None,
    };
    Some((decoded, end + 1))
}

fn plain_text_from_label(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if matches!(c, '*' | '_' | '~' | '`') {
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn scheme_of(url: &str) -> Option<&str> {
    for (index, c) in url.char_indices() {
        match c {
            ':' => {
                let scheme = &url[..index];
                if !scheme.is_empty()
                    && scheme
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
                {
                    return Some(scheme);
                }
                // A colon before any path separator still looks like a URL
                // scheme to a browser even with odd characters; refuse it as
                // a relative path rather than trying to normalise it.
                return Some("");
            }
            '/' | '?' | '#' => return None,
            _ => {}
        }
    }
    None
}

fn sanitize_link_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.is_empty() || url.chars().any(char::is_control) {
        return None;
    }
    if let Some(scheme) = scheme_of(url) {
        if matches!(
            scheme.to_ascii_lowercase().as_str(),
            "http" | "https" | "mailto" | "note" | "missing" | "tag" | "attachment"
        ) {
            Some(url.to_owned())
        } else {
            None
        }
    } else {
        Some(url.to_owned())
    }
}

fn sanitize_image_url(raw: &str, ctx: RenderContext<'_>) -> Option<String> {
    let url = raw.trim();
    if url.is_empty() || url.chars().any(char::is_control) {
        return None;
    }
    if let Some(scheme) = scheme_of(url) {
        let lower = scheme.to_ascii_lowercase();
        if lower == "attachment" {
            let rest = url[scheme.len() + 1..].trim();
            if rest.is_empty() || scheme_of(rest).is_some() {
                return None;
            }
            let path = ctx
                .resolve_attachment(rest)
                .unwrap_or_else(|| rest.to_owned());
            Some(percent_encode_path(&path))
        } else if lower == "http" || lower == "https" {
            Some(url.to_owned())
        } else {
            None
        }
    } else {
        Some(url.to_owned())
    }
}

/// Percent-encode the characters that would change how a browser splits a
/// relative file path in an HTML `src` attribute (`#` fragment, `?` query,
/// `%` escape).
fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c == '%' {
            out.push_str("%25");
        } else if c == '#' {
            out.push_str("%23");
        } else if c == '?' {
            out.push_str("%3F");
        } else {
            out.push(c);
        }
    }
    out
}

fn link_class(dest: &str) -> Option<&'static str> {
    let scheme = scheme_of(dest)?;
    if scheme.eq_ignore_ascii_case("note") || scheme.eq_ignore_ascii_case("attachment") {
        Some("wiki-link")
    } else if scheme.eq_ignore_ascii_case("missing") {
        Some("missing-link")
    } else if scheme.eq_ignore_ascii_case("tag") {
        Some("tag-link")
    } else {
        None
    }
}

fn try_autolink(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut j = start + 1;
    while j < chars.len() && chars[j] != '>' {
        if chars[j].is_whitespace() || chars[j] == '<' {
            return None;
        }
        j += 1;
    }
    if j >= chars.len() {
        return None;
    }
    let inner: String = chars[start + 1..j].iter().copied().collect();
    let lower = inner.to_ascii_lowercase();
    let href = if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
    {
        sanitize_link_url(&inner)?
    } else if inner.contains('@') && !inner.contains(':') && inner.split('@').count() == 2 {
        format!("mailto:{inner}")
    } else {
        return None;
    };
    Some((href, j + 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::memory_vault;

    fn html(source: &str) -> String {
        render_note_html(source, "Test Note", HtmlOptions::default())
    }

    fn has(output: &str, needle: &str) {
        assert!(output.contains(needle), "expected {needle:?} in:\n{output}");
    }

    fn lacks(output: &str, needle: &str) {
        assert!(
            !output.contains(needle),
            "did not expect {needle:?} in:\n{output}"
        );
    }

    #[test]
    fn document_is_self_contained_and_escapes_title() {
        let output = render_note_html(
            "hello",
            "<script>alert('x')</script> & \"title\"",
            HtmlOptions::default(),
        );
        assert!(output.starts_with("<!doctype html>"), "{output}");
        has(&output, "<meta charset=\"utf-8\">");
        has(&output, "name=\"viewport\"");
        has(&output, "<style>");
        has(
            &output,
            "<title>&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; &quot;title&quot;</title>",
        );
        lacks(&output, "<script");
        lacks(&output, "http://");
        lacks(&output, "https://");
        assert!(output.trim_end().ends_with("</html>"), "{output}");
    }

    #[test]
    fn headings_paragraphs_breaks_and_inline_marks() {
        let output = html(
            "# Heading One\n\n## Heading <Two>\n\nline one\nline two  \n**bold** *em* _also_ ~~gone~~ `a < b`",
        );
        has(&output, "<h1>Heading One</h1>");
        has(&output, "<h2>Heading &lt;Two&gt;</h2>");
        has(
            &output,
            "<p>line one<br>\nline two<br>\n<strong>bold</strong> <em>em</em> <em>also</em> <del>gone</del> <code>a &lt; b</code></p>",
        );
    }

    #[test]
    fn code_fences_escape_html_and_keep_content_literal() {
        let output = html(
            "```rust\nlet x = \"<script>\";\n// **not bold**\n```\n\n~~~\n</code><img src=x onerror=alert(1)>\n~~~",
        );
        has(&output, "<pre><code class=\"language-rust\">");
        has(&output, "let x = &quot;&lt;script&gt;&quot;;");
        has(&output, "// **not bold**");
        has(&output, "&lt;/code&gt;&lt;img src=x onerror=alert(1)&gt;");
        lacks(&output, "<img");
    }

    #[test]
    fn lists_support_ordered_unordered_tasks_and_nesting() {
        let output =
            html("- one\n- two\n  - nested\n\n3. three\n4. four\n\n- [ ] todo\n- [x] done");
        has(&output, "<ul>\n<li>");
        has(&output, "nested");
        has(&output, "<ol start=\"3\">");
        assert!(
            output.contains("<li>three</li>") || output.contains("<li><p>three</p>"),
            "{output}"
        );
        has(
            &output,
            "<li class=\"task\"><p><input type=\"checkbox\" disabled> todo</p>",
        );
        has(&output, "<input type=\"checkbox\" disabled checked> done");
    }

    #[test]
    fn tables_render_alignment_and_escape_cells() {
        let output = html(
            "| Name | Value | Note |\n| :--- | :---: | ---: |\n| a \\| b | **<b>** | [x](javascript:alert(1)) |",
        );
        has(&output, "<div class=\"table-wrap\">");
        has(&output, "<th class=\"align-left\">Name</th>");
        has(&output, "<th class=\"align-center\">Value</th>");
        has(&output, "<th class=\"align-right\">Note</th>");
        has(&output, "<td class=\"align-left\">a | b</td>");
        has(
            &output,
            "<td class=\"align-center\"><strong>&lt;b&gt;</strong></td>",
        );
        has(&output, "<td class=\"align-right\">x</td>");
        lacks(&output, "javascript:");
    }

    #[test]
    fn blockquotes_and_callouts_render_blocks_safely() {
        let output = html(
            "> plain <script> quote\n>\n> second\n\n> [!warning] Careful <now>\n> **not raw**",
        );
        has(&output, "<blockquote>\n<p>plain &lt;script&gt; quote</p>");
        has(&output, "<p>second</p>");
        has(&output, "<blockquote class=\"callout callout-warning\">");
        has(
            &output,
            "<p class=\"callout-title\">Careful &lt;now&gt;</p>",
        );
        has(&output, "<strong>not raw</strong>");
        lacks(&output, "<script>");
    }

    #[test]
    fn frontmatter_is_a_display_only_properties_table() {
        let source =
            "---\ntitle: <script>bad</script>\ntags:\n  - work\n  - <b>urgent</b>\n---\n# Body\n";
        let output = html(source);
        has(&output, "<details class=\"properties\" open>");
        has(&output, "<th scope=\"row\">title</th>");
        has(&output, "<td>&lt;script&gt;bad&lt;/script&gt;</td>");
        has(&output, "<li>work</li>");
        has(&output, "<li>&lt;b&gt;urgent&lt;/b&gt;</li>");
        has(&output, "<h1>Body</h1>");
        lacks(&output, "<script>bad");
        lacks(&output, "title: &lt;script");

        let without = render_note_html(
            source,
            "Note",
            HtmlOptions {
                frontmatter: false,
                theme: HtmlTheme::Auto,
            },
        );
        lacks(&without, "<table class=\"properties-table\"");
        has(&without, "<h1>Body</h1>");
    }

    #[test]
    fn links_and_images_keep_relative_paths_and_escape_attributes() {
        let output = html(
            "![alt\" onerror=\"x](images/pic.png \"a \\\"title\\\"\") [rel](../other.md) [web](https://example.com/?a=1&b=\"2\") [note](<note:Folder/Note#Part>) [missing](<missing:Gone>) [tag](<tag:work>) [bad](javascript:alert(1)) [data](data:text/html,<script>)",
        );
        has(
            &output,
            "<img src=\"images/pic.png\" alt=\"alt&quot; onerror=&quot;x\" title=\"a &quot;title&quot;\">",
        );
        has(&output, "<a href=\"../other.md\">rel</a>");
        has(
            &output,
            "<a href=\"https://example.com/?a=1&amp;b=&quot;2&quot;\">web</a>",
        );
        has(
            &output,
            "<a href=\"note:Folder/Note#Part\" class=\"wiki-link\">note</a>",
        );
        has(
            &output,
            "<a href=\"missing:Gone\" class=\"missing-link\">missing</a>",
        );
        has(&output, "<a href=\"tag:work\" class=\"tag-link\">tag</a>");
        lacks(&output, "href=\"javascript:");
        lacks(&output, "href=\"data:");
        has(&output, "bad");
        has(&output, "data");
        lacks(&output, "<script>");
        lacks(&output, "onerror=\"x\"");
    }

    #[test]
    fn attachment_images_become_relative_src_and_wikilinks_are_plain() {
        let output = html("![shot](<attachment:assets/shot.jpg>) and [[Target|Alias <x>]]");
        has(&output, "<img src=\"assets/shot.jpg\" alt=\"shot\">");
        has(&output, "<span class=\"wikilink\">Alias &lt;x&gt;</span>");
        lacks(&output, "attachment:");
        lacks(&output, "[[Target");
    }

    #[test]
    fn xss_payloads_never_become_script_tags_or_event_handlers() {
        let source = "# <img src=x onerror=alert(1)>\n\n<script>alert(1)</script>\n\n- <svg onload=alert(1)>\n\n> <iframe srcdoc=alert(1)>\n\n`<script>`\n\n[click](java&#x73;cript:alert(1))\n\n![x\" onerror=\"alert(1)](https://example.com/a.png)\n\n<https://safe.example/path>\n\n<javascript:alert(1)>\n\n[[<b>wiki</b>]]\n";
        let output = html(source);
        lacks(&output, "<script");
        lacks(&output, "<img src=x");
        lacks(&output, "<svg");
        lacks(&output, "<iframe");
        lacks(&output, "href=\"javascript:");
        has(&output, "&lt;script&gt;alert(1)&lt;/script&gt;");
        has(&output, "&lt;img src=x onerror=alert(1)&gt;");
        has(&output, "&lt;svg onload=alert(1)&gt;");
        has(&output, "&lt;iframe srcdoc=alert(1)&gt;");
        has(&output, "&lt;javascript:alert(1)&gt;");
        has(
            &output,
            "<a href=\"https://safe.example/path\">https://safe.example/path</a>",
        );
        has(&output, "&lt;b&gt;wiki&lt;/b&gt;");
    }

    #[test]
    fn unicode_content_and_theme_selection_are_preserved() {
        let source = "# 日本語 😀\n\n| 名前 | 値 |\n| --- | --- |\n| café | 東京 |\n\n> Привет\n";
        let output = render_note_html(
            source,
            "标题 😀",
            HtmlOptions {
                frontmatter: true,
                theme: HtmlTheme::Dark,
            },
        );
        has(&output, "<html lang=\"en\" data-theme=\"dark\">");
        has(&output, "<h1>日本語 😀</h1>");
        has(&output, "<td>café</td>");
        has(&output, "<td>東京</td>");
        has(&output, "<p>Привет</p>");
        has(&output, "<title>标题 😀</title>");

        let light = render_note_html(
            "x",
            "y",
            HtmlOptions {
                frontmatter: true,
                theme: HtmlTheme::Light,
            },
        );
        has(&light, "<html lang=\"en\" data-theme=\"light\">");
        let auto = html("x");
        lacks(&auto, "<html lang=\"en\" data-theme=");
    }

    #[test]
    fn vault_convenience_rewrites_links_images_and_hides_locked_envelopes() {
        let envelope = "MUNINN-NOTE-LOCK v999\nopaque-ciphertext";
        let (_, vault) = memory_vault(
            "mem",
            &[
                ("Home.md", b"See [[Target]] and ![[pic.png]]\n"),
                ("Target.md", b"# Target\n"),
                ("assets/pic.png", b"png"),
                ("Secret.md", envelope.as_bytes()),
            ],
        );
        let home = vault.resolve("Home").expect("Home");
        let output = render_vault_note_html(&vault, home).expect("render Home");
        has(&output, "<title>Home</title>");
        has(&output, "href=\"note:Target\" class=\"wiki-link\"");
        has(&output, "src=\"assets/pic.png\" alt=\"pic.png\"");

        let secret = vault.resolve("Secret").expect("Secret");
        assert!(render_vault_note_html(&vault, secret).is_none());
        assert!(render_vault_note_html(&vault, usize::MAX).is_none());
    }

    #[test]
    fn vault_attachments_resolve_from_a_note_in_a_subfolder() {
        let (_, vault) = memory_vault(
            "mem",
            &[
                (
                    "notes/Shot.md",
                    b"![[local.png]] ![[pic.png]] ![[gone.png]]\n",
                ),
                ("notes/local.png", b"local"),
                ("assets/pic.png", b"shared"),
            ],
        );
        let note = vault.resolve("Shot").expect("Shot");
        let output = render_vault_note_html(&vault, note).expect("render Shot");
        has(&output, "src=\"notes/local.png\" alt=\"local.png\"");
        has(&output, "src=\"assets/pic.png\" alt=\"pic.png\"");
        has(&output, "src=\"gone.png\" alt=\"gone.png\"");
    }

    #[test]
    fn attachment_paths_percent_encode_url_delimiters_and_keep_safe_urls() {
        let output = render_note_html(
            "![shot](<attachment:assets/a#b?c%d.png>) ![rel](images/pic.png) ![remote](https://example.com/x.png) ![bad](javascript:alert(1))",
            "Encoded",
            HtmlOptions::default(),
        );
        has(
            &output,
            "<img src=\"assets/a%23b%3Fc%25d.png\" alt=\"shot\">",
        );
        has(&output, "<img src=\"images/pic.png\" alt=\"rel\">");
        has(
            &output,
            "<img src=\"https://example.com/x.png\" alt=\"remote\">",
        );
        has(&output, "bad");
        lacks(&output, "javascript:");
        lacks(&output, "src=\"javascript");
    }

    #[test]
    fn markdown_character_references_decode_before_attribute_escaping() {
        let output = html("[web](https://example.com/?a=1&amp;b=2)");
        has(&output, "href=\"https://example.com/?a=1&amp;b=2\"");
        lacks(&output, "&amp;amp;");
    }

    #[test]
    fn shared_closing_delimiters_nest_strong_and_emphasis() {
        let output = html("**bold and *italic*** and *italic and **bold***");
        has(&output, "<strong>bold and <em>italic</em></strong>");
        has(&output, "<em>italic and <strong>bold</strong></em>");
        lacks(&output, "**bold");
    }

    #[test]
    fn unmatched_inner_delimiters_stay_literal_inside_strong() {
        let output = html("__foo_bar__ and **a*b**");
        has(&output, "<strong>foo_bar</strong>");
        has(&output, "<strong>a*b</strong>");
        lacks(&output, "<em>");
    }

    #[test]
    fn combining_marks_and_format_characters_do_not_block_closers() {
        let output = html("**a\u{301}**b and **c\u{200d}**d");
        has(&output, "<strong>a\u{301}</strong>b");
        has(&output, "<strong>c\u{200d}</strong>d");
    }
}
