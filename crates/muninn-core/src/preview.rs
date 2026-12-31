//! Rewrite wikilinks into ordinary Markdown links for the reader view.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::frontmatter::Frontmatter;
use crate::vault::Vault;
use crate::wikilink::{WikiLink, block_offset, heading_offset, headings, parse_links};

/// How many levels of nested `![[Note]]` transclusion the reader expands.
const MAX_EMBED_DEPTH: usize = 3;
/// Per-embed slice cap: one huge note cannot dominate the preview.
const MAX_EMBED_SECTION_BYTES: usize = 64 * 1024;
/// Whole-preview transclusion budget across all embeds.
const MAX_EMBED_TOTAL_BYTES: usize = 256 * 1024;

struct EmbedBudget {
    remaining: usize,
}

impl EmbedBudget {
    fn new() -> Self {
        Self {
            remaining: MAX_EMBED_TOTAL_BYTES,
        }
    }
}

/// One attachment embed (`![[pic.png]]`) found in a note's source.
///
/// The reader shows a filename and size instead of the image bytes: Rune's
/// Markdown view has no image pipeline in this revision, and its image cache
/// is only created from an `AppSpec::setup` hook Muninn does not own here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    /// The target exactly as written (`assets/pic.png`).
    pub target: String,
    /// The last path segment (`pic.png`), used as the visible label.
    pub name: String,
    /// An optional display alias (`![[pic.png|the shot]]`).
    pub alias: Option<String>,
    /// The absolute file path when the attachment exists in the vault.
    pub path: Option<PathBuf>,
    /// File size in bytes when the file exists and its metadata is readable.
    pub size: Option<u64>,
}

impl Attachment {
    /// `12.4 KB`-style size for the placeholder, or `None` for a missing file.
    #[must_use]
    pub fn size_label(&self) -> Option<String> {
        self.size.map(human_size)
    }

    /// True for an embedded Excalidraw board (`![[Plan.excalidraw]]`).
    #[must_use]
    pub fn is_board(&self) -> bool {
        is_board_name(&self.name)
    }

    /// True when [`Attachment::path`] exists on disk.
    #[must_use]
    pub fn exists(&self) -> bool {
        self.path.is_some()
    }
}

impl Vault {
    /// Rewrite `[[wikilinks]]` into ordinary Markdown links: `note:<stem>`
    /// when a note exists, `missing:<target>` when it doesn't. The destination
    /// is the vault-relative stem (not the bare title) so a link to a nested
    /// or duplicate-titled note opens the right file without relying on the
    /// duplicate-title fallback. Code spans and fenced blocks keep their
    /// brackets.
    #[must_use]
    pub fn preview(&self, source: &str, current: usize) -> String {
        let body_start = Frontmatter::parse(source).body_start();
        let source = if body_start == 0 {
            raw_html_fallback(source)
        } else {
            let mut out = String::with_capacity(source.len() + 16);
            out.push_str(&source[..body_start]);
            out.push_str(&raw_html_fallback(&source[body_start..]));
            out
        };
        self.preview_links(&source, current)
    }

    /// Rewrite wikilinks in already prepared Markdown source.
    fn preview_links(&self, source: &str, current: usize) -> String {
        let links = parse_links(source);
        if links.is_empty() {
            return source.to_owned();
        }
        let mut out = String::with_capacity(source.len() + links.len() * 24);
        let mut last = 0;
        for link in links {
            out.push_str(&source[last..link.start]);
            let label = link.label();
            let resolved = if link.target.is_empty() {
                Some(current)
            } else {
                self.resolve(&link.target)
            };
            let dest = match resolved {
                // EDT-04: keep the heading in the destination so `open_link`
                // can place the caret (Write) or scroll (Read) after resolving
                // the note.
                Some(id) => match &link.heading {
                    Some(heading) => format!("note:{}#{heading}", self.notes[id].stem()),
                    None => format!("note:{}", self.notes[id].stem()),
                },
                None => format!("missing:{}", link.target),
            };
            out.push('[');
            escape_label(&label, &mut out);
            out.push_str("](<");
            escape_dest(&dest, &mut out);
            out.push_str(">)");
            last = link.end;
        }
        out.push_str(&source[last..]);
        out
    }

    /// DES-02: the reader source. Image embeds (`![[pic.png]]`) become Markdown
    /// images the reader draws inline. Other attachment embeds become a
    /// filename-and-size placeholder before the ordinary wikilink rewrite runs.
    /// Leading frontmatter is metadata and is preserved byte-for-byte.
    #[must_use]
    pub fn preview_with_attachments(&self, source: &str, current: usize) -> String {
        let body_start = Frontmatter::parse(source).body_start();
        let prefix = &source[..body_start];
        let body = source.get(body_start..).unwrap_or_default();
        let body = self.rewrite_body(body, current);
        if prefix.is_empty() {
            return body;
        }
        let mut out = String::with_capacity(prefix.len() + body.len());
        out.push_str(prefix);
        out.push_str(&body);
        out
    }

    /// #294: the note reader's source. Attachments become placeholders and
    /// wikilinks become note links first; body `#tags` then become ordinary
    /// Markdown links with a `tag:` destination. Frontmatter is metadata, not
    /// Markdown body: its prefix is preserved byte-for-byte and never scanned
    /// for links, embeds or tags. The rewritten source keeps frontmatter so
    /// heading block keys computed from it stay in step with
    /// `State::goto_heading` (EDT-04).
    #[must_use]
    pub fn preview_note(&self, source: &str, current: usize) -> String {
        let body_start = Frontmatter::parse(source).body_start();
        let prefix = &source[..body_start];
        let body = source.get(body_start..).unwrap_or_default();
        let mut stack = Vec::new();
        if current < self.notes.len() {
            stack.push(current);
        }
        let mut budget = EmbedBudget::new();
        let body = self.render_note_body(body, current, 0, &mut stack, &mut budget);
        let mut out = String::with_capacity(prefix.len() + body.len());
        out.push_str(prefix);
        out.push_str(&body);
        out
    }

    /// Expand Read-only `![[Note]]` embeds and rewrite one note body. Embedded
    /// notes are rendered under their own note id so their relative attachments
    /// and self-links resolve from the embedded note, not the host. Their output
    /// is hidden behind placeholder tokens so the host's rewrite never touches
    /// it twice.
    fn render_note_body(
        &self,
        source: &str,
        current: usize,
        depth: usize,
        stack: &mut Vec<usize>,
        budget: &mut EmbedBudget,
    ) -> String {
        // Raw HTML fallback runs first so embeds inside an HTML block become
        // literal fenced HTML instead of expanding inside the code fence.
        let html = raw_html_fallback(source);
        let embeds: Vec<WikiLink> = embed_links(&html)
            .into_iter()
            .filter(|link| {
                attachment_name(&link.target).is_none()
                    || (!is_board_name(&link.target) && self.resolve(&link.target).is_some())
            })
            .collect();
        if embeds.is_empty() {
            let rewritten = self.rewrite_note_after_html(&html, current, depth > 0);
            return link_body_tags(&rewritten);
        }
        let sentinel = embed_sentinel(&html);
        let mut tokenized = String::with_capacity(html.len() + 16);
        let mut rendered = Vec::with_capacity(embeds.len());
        let mut last = 0;
        for link in &embeds {
            tokenized.push_str(&html[last..link.start - 1]);
            let block = self.render_note_embed(link, current, depth, stack, budget);
            let token = format!("{sentinel}{}{sentinel}", rendered.len());
            tokenized.push_str(&token);
            rendered.push(block);
            last = link.end;
        }
        tokenized.push_str(&html[last..]);
        let rewritten = self.rewrite_note_after_html(&tokenized, current, depth > 0);
        // Tags are linked before embedded blocks are substituted so each note
        // (host and embedded) is scanned on its own, with its own code fences
        // and BOM intact; embedded blocks are already tag-linked.
        let linked = link_body_tags(&rewritten);
        substitute_embeds(&linked, sentinel, &rendered)
    }

    /// The Read pipeline's body pass after raw HTML fallback: callouts,
    /// attachment placeholders and wikilinks. Frontmatter is already removed
    /// by the caller.
    fn rewrite_note_after_html(&self, source: &str, current: usize, embedded: bool) -> String {
        let callouts = callout_fallback(source);
        self.preview_links(
            &self.rewrite_attachments(&callouts, current, embedded),
            current,
        )
    }

    /// Render one `![[...]]` note embed as a quoted, attributed block, or a
    /// safe quoted placeholder when it cannot be read.
    fn render_note_embed(
        &self,
        link: &WikiLink,
        current: usize,
        depth: usize,
        stack: &mut Vec<usize>,
        budget: &mut EmbedBudget,
    ) -> String {
        let display = embed_display_target(link);
        let id = if link.target.is_empty() {
            (current < self.notes.len()).then_some(current)
        } else {
            self.resolve(&link.target)
        };
        let Some(id) = id else {
            return embed_placeholder("Embedded note not found", &display);
        };
        let note = &self.notes[id];
        let Some(source) = note.readable_source() else {
            return embed_placeholder("Embedded note unavailable (locked)", &display);
        };
        if depth >= MAX_EMBED_DEPTH {
            return embed_placeholder("Embedded note unavailable (depth limit)", &display);
        }
        if stack.contains(&id) {
            return embed_placeholder("Embedded note unavailable (cycle)", &display);
        }
        let slice = match &link.heading {
            Some(fragment) => match embed_slice(source, fragment) {
                Some(slice) => slice,
                None => return embed_placeholder("Embedded section not found", &display),
            },
            None => {
                let body_start = Frontmatter::parse(source).body_start();
                source.get(body_start..).unwrap_or_default()
            }
        };
        let raw = trim_embed_slice(slice);
        let limit = raw.len().min(MAX_EMBED_SECTION_BYTES).min(budget.remaining);
        if limit == 0 {
            return embed_placeholder("Embedded note too large", &display);
        }
        let mut cut = limit;
        while cut > 0 && !raw.is_char_boundary(cut) {
            cut -= 1;
        }
        if cut == 0 {
            return embed_placeholder("Embedded note too large", &display);
        }
        let capped = &raw[..cut];
        let truncated = cut < raw.len();
        budget.remaining -= cut;
        stack.push(id);
        let body = self.render_note_body(capped, id, depth + 1, stack, budget);
        stack.pop();
        embed_block(&note.title, &body, truncated)
    }

    /// Every distinct attachment embed in `source`, in reading order, with its
    /// resolved vault path and size when the file exists.
    ///
    /// This is the metadata behind the reader's attachment strip: the Markdown
    /// body cannot draw an image, so the Open button opens the real file with
    /// the platform handler instead.
    #[must_use]
    pub fn attachments(&self, source: &str, current: usize) -> Vec<Attachment> {
        let mut out: Vec<Attachment> = Vec::new();
        for link in attachment_links(source) {
            let Some(name) = attachment_name(&link.target).map(str::to_owned) else {
                continue;
            };
            if out
                .iter()
                .any(|seen| seen.target.eq_ignore_ascii_case(&link.target))
            {
                continue;
            }
            let path = self
                .attachment_path(&link.target, current)
                .and_then(|path| self.store.canonicalize(&path).ok());
            let size = path
                .as_deref()
                .and_then(|path| self.store.metadata(path).ok())
                .map(|meta| meta.len);
            out.push(Attachment {
                target: link.target,
                name,
                alias: link.alias,
                path,
                size,
            });
        }
        out
    }

    /// Resolve an attachment target to a file inside this vault.
    ///
    /// Resolution is deliberately conservative: try the note's own folder,
    /// then the vault root, then every scanned folder by full relative target
    /// and by bare filename (so `![[pic.png]]` finds `assets/pic.png`). A
    /// leading `/` anchors the lookup at the vault root without letting the
    /// path escape it. `..` and malformed targets are refused; the result must
    /// be an existing file.
    #[must_use]
    pub fn attachment_path(&self, target: &str, current: usize) -> Option<PathBuf> {
        let raw = target.trim().replace('\\', "/");
        let rooted = raw.starts_with('/');
        let rel = raw.trim_start_matches('/');
        let rel = rel.trim_start_matches("./");
        if rel.is_empty()
            || rel
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return None;
        }
        if rooted {
            let path = self.root.join(rel);
            return self.store.is_file(&path).then_some(path);
        }
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(note) = self.notes.get(current) {
            let folder = note.folder();
            if !folder.is_empty() {
                candidates.push(self.root.join(folder).join(rel));
            }
        }
        candidates.push(self.root.join(rel));
        for dir in &self.dirs {
            let base = if dir.is_empty() {
                self.root.clone()
            } else {
                self.root.join(dir)
            };
            candidates.push(base.join(rel));
            if name != rel {
                candidates.push(base.join(name));
            }
        }
        candidates.into_iter().find(|path| self.store.is_file(path))
    }

    /// Rewrite one Markdown body: attachment embeds first, then wikilinks.
    /// Callers hand this only the region after frontmatter so metadata values
    /// never become Markdown links or images.
    fn rewrite_body(&self, body: &str, current: usize) -> String {
        self.preview_links(
            &self.rewrite_attachments(&raw_html_fallback(body), current, false),
            current,
        )
    }

    /// Replace every `![[attachment]]` span with a visible placeholder, leaving
    /// note embeds and plain links for [`Vault::preview`].
    fn rewrite_attachments(&self, source: &str, current: usize, embedded: bool) -> String {
        let embeds = attachment_links(source);
        if embeds.is_empty() {
            return source.to_owned();
        }
        let mut out = String::with_capacity(source.len() + embeds.len() * 32);
        let mut last = 0;
        for link in embeds {
            out.push_str(&source[last..link.start - 1]);
            let found = self.attachment_path(&link.target, current);
            let size = found
                .as_deref()
                .and_then(|path| self.store.metadata(path).ok())
                .map(|meta| meta.len);
            let name = attachment_name(&link.target).unwrap_or(&link.target);
            if is_inline_image(name) {
                // Qualify a note-relative image to a root-anchored path when
                // its target differs from the written spelling, so an embedded
                // note's image stays bound to that note's folder in the host
                // reader and HTML export.
                let normalized = link.target.trim().replace('\\', "/");
                let normalized = normalized.trim_start_matches("./");
                let dest = match found
                    .as_deref()
                    .and_then(|path| crate::rel_path(path, &self.root))
                {
                    Some(rel) if embedded || rel != normalized => format!("/{rel}"),
                    _ => link.target.clone(),
                };
                inline_image(&link, name, &dest, &mut out);
            } else {
                attachment_placeholder(&link, size, &mut out);
            }
            last = link.end;
        }
        out.push_str(&source[last..]);
        out
    }
}

/// Turn body `#tags` into `[#tag](<tag:tag>)` links. A byte-order mark is a
/// boundary, not part of the first word (the scanner mirrors `note_tags`);
/// tag links are idempotent because the generated `#` follows `[`.
fn link_body_tags(body: &str) -> String {
    let (scan_body, base) = match body.strip_prefix('\u{feff}') {
        Some(scan_body) => (scan_body, '\u{feff}'.len_utf8()),
        None => (body, 0),
    };
    let tags = crate::kanban::scan_tags(scan_body);
    if tags.is_empty() {
        return body.to_owned();
    }
    let mut out = String::with_capacity(body.len() + tags.len() * 24);
    let mut last = 0;
    for token in tags {
        let start = base + token.start;
        let end = base + token.end;
        out.push_str(&body[last..start]);
        out.push('[');
        // The visible label keeps the `#` as the author wrote it.
        escape_label(&body[start..end], &mut out);
        out.push_str("](<tag:");
        escape_dest(&token.tag, &mut out);
        out.push_str(">)");
        last = end;
    }
    out.push_str(&body[last..]);
    out
}

/// True when the `!` before a parsed link opens an embed and is not escaped.
fn is_embed_bang(source: &str, start: usize) -> bool {
    start > 0
        && source.as_bytes()[start - 1] == b'!'
        && (start < 2 || source.as_bytes()[start - 2] != b'\\')
}

/// Embed links (`![[...]]`) in reading order. The caller separates note
/// targets from attachment/board embeds, which the attachment pass owns.
fn embed_links(source: &str) -> Vec<WikiLink> {
    parse_links(source)
        .into_iter()
        .filter(|link| is_embed_bang(source, link.start))
        .collect()
}

/// How an embed target is shown in a placeholder (`Target` or `Target#Part`).
fn embed_display_target(link: &WikiLink) -> String {
    match &link.heading {
        Some(heading) if link.target.is_empty() => format!("#{heading}"),
        Some(heading) => format!("{}#{heading}", link.target),
        None => link.target.clone(),
    }
}

/// Extract `![[Note#Heading]]` (including nested heading paths) or
/// `![[Note#^block]]` from a source that already passed frontmatter parsing.
fn embed_slice<'a>(source: &'a str, fragment: &str) -> Option<&'a str> {
    let fragment = fragment.trim();
    if fragment.is_empty() {
        return None;
    }
    if let Some(id) = fragment.strip_prefix('^') {
        let at = block_offset(source, id)?;
        let line_end = source[at..].find('\n').map_or(source.len(), |rel| at + rel);
        let line = source[at..line_end]
            .strip_suffix('\r')
            .unwrap_or(&source[at..line_end]);
        return Some(strip_block_id(line, id.trim()));
    }
    let at = heading_offset(source, fragment)?;
    let level = heading_level_at(source, at)?;
    let mut end = source.len();
    for (offset, _) in headings(source) {
        if offset <= at {
            continue;
        }
        if let Some(next_level) = heading_level_at(source, offset)
            && next_level <= level
        {
            end = offset;
            break;
        }
    }
    Some(&source[at..end])
}

fn strip_block_id<'a>(line: &'a str, id: &str) -> &'a str {
    let trimmed = line.trim_end();
    let suffix = format!(" ^{id}");
    trimmed
        .strip_suffix(&suffix)
        .map_or(line, |prefix| prefix.trim_end())
}

fn heading_level_at(source: &str, offset: usize) -> Option<u8> {
    let line = source.get(offset..)?;
    let line = line.split('\n').next().unwrap_or(line);
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    Some(hashes as u8)
}

fn trim_embed_slice(slice: &str) -> &str {
    slice.trim_matches(|c| c == '\n' || c == '\r')
}

/// A private-use delimiter absent from the host source; tokens hide embedded
/// output from the host note's rewrite passes until they are substituted.
fn embed_sentinel(source: &str) -> char {
    for code in 0xE000u32..=0xF8FFu32 {
        if let Some(ch) = char::from_u32(code)
            && !source.contains(ch)
        {
            return ch;
        }
    }
    '\u{fffc}'
}

fn substitute_embeds(text: &str, sentinel: char, rendered: &[String]) -> String {
    if rendered.is_empty() {
        return text.to_owned();
    }
    let extra: usize = rendered.iter().map(String::len).sum();
    let mut out = String::with_capacity(text.len() + extra);
    let mut rest = text;
    while let Some(at) = rest.find(sentinel) {
        let after = &rest[at + sentinel.len_utf8()..];
        let Some(close) = after.find(sentinel) else {
            out.push_str(rest);
            return out;
        };
        let Ok(index) = after[..close].parse::<usize>() else {
            out.push_str(&rest[..at + sentinel.len_utf8()]);
            rest = after;
            continue;
        };
        let Some(block) = rendered.get(index) else {
            out.push_str(&rest[..at + sentinel.len_utf8()]);
            rest = after;
            continue;
        };
        out.push_str(&rest[..at]);
        push_embed_into(&mut out, block);
        rest = &after[close + sentinel.len_utf8()..];
    }
    out.push_str(rest);
    out
}

/// Place an embedded block where its token stood. Mid-sentence embeds break
/// onto their own lines; embeds inside a blockquote keep the quote prefix on
/// every generated line.
fn push_embed_into(out: &mut String, block: &str) {
    if block.is_empty() {
        return;
    }
    let line_start = out.rfind('\n').map_or(0, |at| at + 1);
    let prefix = &out[line_start..];
    let at_line_start = prefix.trim().is_empty();
    let quote_prefix = (!at_line_start
        && prefix.contains('>')
        && prefix.chars().all(|c| matches!(c, '>' | ' ' | '\t')))
    .then(|| prefix.to_owned());
    if at_line_start {
        out.push_str(block);
    } else if let Some(quote_prefix) = quote_prefix {
        let mut first = true;
        for line in block.split_inclusive('\n') {
            if first {
                out.push_str(line);
                first = false;
            } else {
                out.push_str(&quote_prefix);
                out.push_str(line);
            }
        }
    } else {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(block);
    }
}

fn sanitize_embed_text(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '\n' | '\r' => escaped.push(' '),
            '\\' | '`' | '*' | '_' | '[' | ']' => {
                escaped.push('\\');
                escaped.push(c);
            }
            _ => escaped.push(c),
        }
    }
    inline_html_fallback(&escaped)
}

fn embed_placeholder(message: &str, detail: &str) -> String {
    format!("> **{message}: {}**\n", sanitize_embed_text(detail))
}

fn embed_block(title: &str, body: &str, truncated: bool) -> String {
    let mut out = String::with_capacity(body.len() + body.len() / 16 + 80);
    out.push_str("> **Embedded: ");
    out.push_str(&sanitize_embed_text(title));
    out.push_str("**\n");
    if !body.is_empty() {
        out.push_str(">\n");
        for raw in body.split_inclusive('\n') {
            let line = raw.strip_suffix('\n').unwrap_or(raw);
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.is_empty() {
                out.push_str(">\n");
            } else {
                out.push_str("> ");
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    if truncated {
        out.push_str("> … (embedded note truncated)\n");
    }
    out
}

struct CalloutHeader<'a> {
    label: String,
    title: &'a str,
    collapsed: bool,
}

/// Approximate Obsidian callouts as ordinary Markdown blockquotes: the
/// `> [!type] Title` line becomes a bold `> **Type — Title**` line and the
/// body lines are preserved as written. Fenced code (including quoted fences)
/// and non-quote lines are left untouched.
fn callout_fallback(source: &str) -> String {
    if !source.contains("[!") {
        return source.to_owned();
    }
    let mut out = String::with_capacity(source.len() + 16);
    let mut fence: Option<(u8, usize, usize)> = None;
    let mut pos = 0;
    while pos < source.len() {
        let line_end = source[pos..]
            .find('\n')
            .map_or(source.len(), |at| pos + at + 1);
        let raw = &source[pos..line_end];
        let body_end = if raw.ends_with('\n') {
            raw.len() - 1
        } else {
            raw.len()
        };
        let body_end = if body_end > 0 && raw.as_bytes()[body_end - 1] == b'\r' {
            body_end - 1
        } else {
            body_end
        };
        let line = &raw[..body_end];
        let newline = &raw[body_end..];
        let (quote_prefix, content) = match split_quote_prefix(line) {
            Some((prefix, content)) => (Some(prefix), content),
            None => (None, line),
        };
        let fence_view = content.trim_start();
        if let Some((marker, run, active_depth)) = fence {
            out.push_str(raw);
            let view = if active_depth == 0 {
                line
            } else {
                strip_quote_depth(line, active_depth).unwrap_or(line)
            };
            if fence_closes(view.trim_start(), marker, run) {
                fence = None;
            }
            pos = line_end;
            continue;
        }
        if let Some((marker, run)) = fence_open(fence_view) {
            let depth = quote_prefix.map_or(0, quote_prefix_depth);
            fence = Some((marker, run, depth));
            out.push_str(raw);
            pos = line_end;
            continue;
        }
        if let Some(prefix) = quote_prefix
            && let Some(header) = parse_callout_header(content)
        {
            out.push_str(prefix);
            out.push_str("**");
            out.push_str(&header.label);
            if !header.title.is_empty() {
                out.push_str(" — ");
                out.push_str(header.title);
            }
            out.push_str("**");
            if header.collapsed {
                out.push_str(" (collapsed)");
            }
            out.push_str(newline);
            pos = line_end;
            continue;
        }
        out.push_str(raw);
        pos = line_end;
    }
    out
}

fn split_quote_prefix(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && i < 3 && bytes[i] == b' ' {
        i += 1;
    }
    if bytes.get(i) != Some(&b'>') {
        return None;
    }
    loop {
        i += 1;
        if bytes.get(i) == Some(&b' ') {
            i += 1;
        }
        if bytes.get(i) == Some(&b'>') {
            continue;
        }
        break;
    }
    Some((&line[..i], &line[i..]))
}

fn quote_prefix_depth(prefix: &str) -> usize {
    prefix.bytes().filter(|&byte| byte == b'>').count()
}

/// Strip exactly `depth` quote markers from a line, preserving any deeper
/// markers as content.
fn strip_quote_depth(line: &str, depth: usize) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut spaces = 0;
    while i < bytes.len() && spaces < 3 && bytes[i] == b' ' {
        i += 1;
        spaces += 1;
    }
    for _ in 0..depth {
        if bytes.get(i) != Some(&b'>') {
            return None;
        }
        i += 1;
        if bytes.get(i) == Some(&b' ') {
            i += 1;
        }
    }
    Some(&line[i..])
}

fn fence_closes(trimmed: &str, marker: u8, run: usize) -> bool {
    let bytes = trimmed.as_bytes();
    bytes.iter().take_while(|&&b| b == marker).count() >= run
        && trimmed
            .get(run..)
            .is_some_and(|rest| rest.trim().is_empty())
}

fn parse_callout_header(content: &str) -> Option<CalloutHeader<'_>> {
    let trimmed = content.trim_start();
    let inner = trimmed.strip_prefix("[!")?;
    let close = inner.find(']')?;
    let raw_kind = inner[..close].trim();
    if raw_kind.is_empty()
        || !raw_kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || c.is_whitespace())
    {
        return None;
    }
    let mut rest = inner[close + 1..].trim_start();
    let mut collapsed = false;
    if let Some(after) = rest.strip_prefix('-')
        && (after.is_empty() || after.starts_with(|c: char| c.is_whitespace()))
    {
        collapsed = true;
        rest = after.trim_start();
    } else if let Some(after) = rest.strip_prefix('+')
        && (after.is_empty() || after.starts_with(|c: char| c.is_whitespace()))
    {
        rest = after.trim_start();
    }
    let kind = raw_kind.to_ascii_lowercase();
    Some(CalloutHeader {
        label: callout_label(&kind),
        title: rest.trim(),
        collapsed,
    })
}

fn callout_label(kind: &str) -> String {
    let known = match kind {
        "note" => Some("Note"),
        "info" => Some("Info"),
        "tip" => Some("Tip"),
        "success" => Some("Success"),
        "warning" => Some("Warning"),
        "caution" => Some("Caution"),
        "danger" => Some("Danger"),
        "bug" => Some("Bug"),
        "example" => Some("Example"),
        "quote" | "cite" => Some("Quote"),
        "abstract" => Some("Abstract"),
        "summary" => Some("Summary"),
        "todo" => Some("Todo"),
        "question" => Some("Question"),
        "failure" => Some("Failure"),
        "error" => Some("Error"),
        "important" => Some("Important"),
        "hint" => Some("Hint"),
        "check" => Some("Check"),
        _ => None,
    };
    if let Some(label) = known {
        return label.to_owned();
    }
    let mut out = String::new();
    for word in kind.split(|c: char| c.is_whitespace() || c == '-' || c == '_') {
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        "Note".to_owned()
    } else {
        out
    }
}

/// Raw HTML that Rune's preview renderer drops as events is made visible as
/// literal Markdown code instead: HTML blocks become ```` ```html ```` fences
/// and inline tags become inline code spans. Code fences, inline code and
/// Markdown autolinks are left untouched.
fn raw_html_fallback(source: &str) -> String {
    if !source.contains('<') {
        return source.to_owned();
    }
    let mut out = String::with_capacity(source.len() + source.len() / 8);
    let tag_matches = matching_tag_index(source);
    let mut pos = 0;
    let mut fence: Option<(u8, usize, usize)> = None;
    while pos < source.len() {
        let line_end = source[pos..]
            .find('\n')
            .map_or(source.len(), |at| pos + at + 1);
        let body_end = if line_end > pos && source.as_bytes()[line_end - 1] == b'\n' {
            let end = line_end - 1;
            if end > pos && source.as_bytes()[end - 1] == b'\r' {
                end - 1
            } else {
                end
            }
        } else {
            line_end
        };
        let line = &source[pos..body_end];
        let (quote_depth, fence_view) = match split_quote_prefix(line) {
            Some((prefix, content)) => (quote_prefix_depth(prefix), content),
            None => (0, line),
        };
        if let Some((marker, run, active_depth)) = fence {
            out.push_str(&source[pos..line_end]);
            let view = if active_depth == 0 {
                line
            } else {
                strip_quote_depth(line, active_depth).unwrap_or(line)
            };
            if fence_closes(view.trim_start(), marker, run) {
                fence = None;
            }
            pos = line_end;
            continue;
        }
        let trimmed = line.trim_start();
        if let Some((marker, run)) = fence_open(fence_view.trim_start()) {
            fence = Some((marker, run, quote_depth));
            out.push_str(&source[pos..line_end]);
            pos = line_end;
            continue;
        }
        let indent = line.len() - trimmed.len();
        if indent <= 3
            && let Some(end) =
                raw_html_block_end(source, pos, body_end, line_end, indent, &tag_matches)
        {
            push_fenced_html(&mut out, &source[pos..end]);
            pos = end;
            continue;
        }
        out.push_str(&inline_html_fallback(line));
        out.push_str(&source[body_end..line_end]);
        pos = line_end;
    }
    out
}

/// A fence opener line in [`raw_html_fallback`]'s line scanner, matching the
/// fences the wikilink and tag scanners skip.
fn fence_open(line: &str) -> Option<(u8, usize)> {
    let marker = *line.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let run = line.as_bytes().iter().take_while(|&&b| b == marker).count();
    (run >= 3).then_some((marker, run))
}

/// HTML block tags from CommonMark's type 6 list, plus the raw-text elements.
const HTML_BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

/// Tags that never have a closing tag or body to search for.
const HTML_VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

enum HtmlBlockStart {
    RawText(&'static str),
    Comment,
    Processing,
    Declaration,
    Cdata,
    Tag { name: String, closing: bool },
}

/// Recognise the start of a raw HTML block at `line[indent..]`, returning the
/// block kind and the byte offset just past its opening marker.
fn html_block_start(line: &str) -> Option<HtmlBlockStart> {
    let rest = line.strip_prefix('<')?;
    if rest.starts_with("!--") {
        return Some(HtmlBlockStart::Comment);
    }
    if rest.starts_with('?') {
        return Some(HtmlBlockStart::Processing);
    }
    if rest.starts_with("![CDATA[") {
        return Some(HtmlBlockStart::Cdata);
    }
    if rest.starts_with('!') && rest.as_bytes().get(1).is_some_and(u8::is_ascii_uppercase) {
        return Some(HtmlBlockStart::Declaration);
    }
    let bytes = line.as_bytes();
    let mut i = 1;
    let closing = bytes.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    if !bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let start = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }
    let name = line[start..i].to_ascii_lowercase();
    let after = &line[i..];
    let boundary = after.is_empty()
        || after.starts_with(|c: char| c.is_ascii_whitespace())
        || after.starts_with('>')
        || after.starts_with("/>");
    if !boundary {
        return None;
    }
    if !closing {
        let raw = match name.as_str() {
            "script" => Some("script"),
            "pre" => Some("pre"),
            "style" => Some("style"),
            "textarea" => Some("textarea"),
            _ => None,
        };
        if let Some(tag) = raw {
            return Some(HtmlBlockStart::RawText(tag));
        }
    }
    HTML_BLOCK_TAGS
        .contains(&name.as_str())
        .then_some(HtmlBlockStart::Tag { name, closing })
}

/// The exclusive end offset of a raw HTML block starting at `pos`, or `None`
/// when the line does not start one.
fn raw_html_block_end(
    source: &str,
    pos: usize,
    body_end: usize,
    line_end: usize,
    indent: usize,
    tag_matches: &HashMap<usize, usize>,
) -> Option<usize> {
    let line = &source[pos + indent..body_end];
    let start = html_block_start(line)?;
    let end = match start {
        HtmlBlockStart::Comment => terminator_block_end(source, pos + 4, "-->"),
        HtmlBlockStart::Processing => terminator_block_end(source, pos + 2, "?>"),
        HtmlBlockStart::Declaration => terminator_block_end(source, pos + 2, ">"),
        HtmlBlockStart::Cdata => terminator_block_end(source, pos + 9, "]]>"),
        HtmlBlockStart::RawText(tag) => raw_text_block_end(source, pos, tag),
        HtmlBlockStart::Tag { name, closing } => {
            if closing {
                line_end
            } else {
                let tag_end = tag_end_in_line(line);
                let slash_closed = tag_end
                    .is_some_and(|end| line[..end].trim_end_matches('>').trim_end().ends_with('/'));
                if slash_closed || HTML_VOID_TAGS.contains(&name.as_str()) {
                    line_end
                } else {
                    let opener = pos + indent;
                    if let Some(close_end) = tag_matches.get(&opener).copied() {
                        line_end_after(source, close_end)
                    } else {
                        blank_line_boundary(source, line_end)
                    }
                }
            }
        }
    };
    Some(end.max(line_end.min(source.len())))
}

fn terminator_block_end(source: &str, from: usize, terminator: &str) -> usize {
    let from = from.min(source.len());
    match source[from..].find(terminator) {
        Some(at) => line_end_after(source, from + at + terminator.len()),
        None => source.len(),
    }
}

fn raw_text_block_end(source: &str, from: usize, tag: &str) -> usize {
    let lower = source[from..].to_ascii_lowercase();
    let needle = format!("</{tag}");
    let mut search = 0;
    while let Some(rel) = lower[search..].find(&needle) {
        let at = from + search + rel;
        let after = at + needle.len();
        let boundary = source
            .as_bytes()
            .get(after)
            .is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'));
        if boundary && let Some(gt) = source[after..].find('>') {
            return line_end_after(source, after + gt + 1);
        }
        search += rel + needle.len();
    }
    source.len()
}

/// Pair every opening HTML tag with its matching close in one linear pass, so
/// an unmatched opener (repeated many times in a note) never rescans the rest
/// of the source per line.
fn matching_tag_index(source: &str) -> HashMap<usize, usize> {
    let bytes = source.as_bytes();
    let mut stacks: HashMap<String, Vec<usize>> = HashMap::new();
    let mut matches = HashMap::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let closing = bytes.get(j) == Some(&b'/');
        if closing {
            j += 1;
        }
        let name_start = j;
        while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-') {
            j += 1;
        }
        if j == name_start {
            i += 1;
            continue;
        }
        let boundary = bytes
            .get(j)
            .is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'));
        if !boundary {
            i += 1;
            continue;
        }
        let Some(gt) = source[j..].find('>') else {
            break;
        };
        let end = j + gt + 1;
        let name = source[name_start..j].to_ascii_lowercase();
        if closing {
            if let Some(stack) = stacks.get_mut(&name)
                && let Some(start) = stack.pop()
            {
                matches.insert(start, end);
            }
        } else if !source[name_start..end - 1].trim_end().ends_with('/') {
            stacks.entry(name).or_default().push(i);
        }
        i = end;
    }
    matches
}

/// The end of the line containing `at` (including its newline when present).
fn line_end_after(source: &str, at: usize) -> usize {
    let at = at.min(source.len());
    match source[at..].find('\n') {
        Some(rel) => at + rel + 1,
        None => source.len(),
    }
}

/// The start of the first blank line at or after `from`, or EOF: CommonMark's
/// type-6 HTML block ends before a blank line, so following Markdown stays out
/// of the fence.
fn blank_line_boundary(source: &str, from: usize) -> usize {
    let mut pos = from.min(source.len());
    while pos < source.len() {
        let end = source[pos..]
            .find('\n')
            .map_or(source.len(), |at| pos + at + 1);
        let body_end = if source.as_bytes()[end - 1] == b'\n' {
            end - 1
        } else {
            end
        };
        if source[pos..body_end].trim().is_empty() {
            return pos;
        }
        pos = end;
    }
    source.len()
}

/// Offset just past the `>` of a tag on one line, respecting quoted values.
fn tag_end_in_line(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut quote = None;
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' if quote == Some(bytes[i]) => quote = None,
            b'"' | b'\'' if quote.is_none() => quote = Some(bytes[i]),
            b'>' if quote.is_none() => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Make an inline HTML tag literal in inline code, skipping inline code
/// spans, backslash escapes, autolinks and angle-bracket link destinations.
fn inline_html_fallback(line: &str) -> String {
    if !line.contains('<') {
        return line.to_owned();
    }
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len() + 8);
    let mut last = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if let Some(ch) = line.get(i..).and_then(|rest| rest.chars().next()) {
                    i += ch.len_utf8();
                }
            }
            b'`' => {
                let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                if let Some(at) = closing_backtick_run(&line[i + run..], run) {
                    i += run + at + run;
                } else {
                    i += run;
                }
            }
            b'<' => {
                if i >= 2
                    && line[..i].ends_with("](")
                    && let Some(rel) = line[i + 1..].find('>')
                {
                    i += 1 + rel + 1;
                    continue;
                }
                if let Some(len) = inline_html_span(&line[i..]) {
                    out.push_str(&line[last..i]);
                    push_inline_code(&mut out, &line[i..i + len]);
                    i += len;
                    last = i;
                    continue;
                }
                i += 1;
            }
            _ => {
                i += line[i..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
    out.push_str(&line[last..]);
    out
}

fn closing_backtick_run(hay: &str, run: usize) -> Option<usize> {
    let mut start = 0;
    while start < hay.len() {
        let at = start + hay[start..].find('`')?;
        let len = hay[at..].bytes().take_while(|&b| b == b'`').count();
        if len == run {
            return Some(at);
        }
        start = at + len;
    }
    None
}

fn inline_html_span(rest: &str) -> Option<usize> {
    if rest.starts_with("<!--") {
        return rest.find("-->").map(|at| at + 3);
    }
    if rest.starts_with("<?") {
        return rest.find("?>").map(|at| at + 2);
    }
    if rest.starts_with("<![CDATA[") {
        return rest.find("]]>").map(|at| at + 3);
    }
    if rest.starts_with("<!") && rest.as_bytes().get(2).is_some_and(u8::is_ascii_uppercase) {
        return rest.find('>').map(|at| at + 1);
    }
    let bytes = rest.as_bytes();
    if bytes.first() != Some(&b'<') {
        return None;
    }
    if bytes.get(1) == Some(&b'/') {
        inline_closing_tag_len(bytes)
    } else {
        inline_open_tag_len(bytes)
    }
}

fn inline_closing_tag_len(bytes: &[u8]) -> Option<usize> {
    let mut i = 2;
    if !bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    i = scan_tag_name(bytes, i);
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    (bytes.get(i) == Some(&b'>')).then_some(i + 1)
}

fn scan_tag_name(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }
    i
}

fn inline_open_tag_len(bytes: &[u8]) -> Option<usize> {
    let mut i = 1;
    if !bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    i = scan_tag_name(bytes, i);
    let boundary = bytes
        .get(i)
        .is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'));
    if !boundary {
        return None;
    }
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        match *bytes.get(i)? {
            b'>' => return Some(i + 1),
            b'/' if bytes.get(i + 1) == Some(&b'>') => return Some(i + 2),
            b'/' => i += 1,
            _ => i = inline_attribute_end(bytes, i)?,
        }
    }
}

fn inline_attribute_end(bytes: &[u8], mut i: usize) -> Option<usize> {
    let start = i;
    while i < bytes.len()
        && !bytes[i].is_ascii_whitespace()
        && !matches!(bytes[i], b'=' | b'>' | b'/' | b'<' | b'"' | b'\'')
    {
        i += 1;
    }
    if i == start {
        return None;
    }
    let mut j = i;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if bytes.get(j) != Some(&b'=') {
        return Some(j);
    }
    j += 1;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    let byte = *bytes.get(j)?;
    if matches!(byte, b'"' | b'\'') {
        let after = j + 1;
        let close = bytes[after..].iter().position(|&b| b == byte)? + after;
        Some(close + 1)
    } else {
        let value_start = j;
        let mut k = j;
        while k < bytes.len() && !bytes[k].is_ascii_whitespace() && bytes[k] != b'>' {
            k += 1;
        }
        (k > value_start).then_some(k)
    }
}

fn push_inline_code(out: &mut String, content: &str) {
    let ticks = max_backtick_run(content).saturating_add(1);
    let delim = "`".repeat(ticks);
    out.push_str(&delim);
    let needs_pad = content.starts_with('`')
        || content.ends_with('`')
        || (content.starts_with(' ')
            && content.ends_with(' ')
            && content.chars().any(|c| c != ' '));
    if needs_pad {
        out.push(' ');
    }
    out.push_str(content);
    if needs_pad {
        out.push(' ');
    }
    out.push_str(&delim);
}

fn push_fenced_html(out: &mut String, content: &str) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let ticks = max_backtick_run(content).saturating_add(1).max(3);
    let fence = "`".repeat(ticks);
    out.push_str(&fence);
    out.push_str("html\n");
    out.push_str(content);
    if !content.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&fence);
    out.push('\n');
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

/// Attachment embeds in reading order. A plain `[[pic.png]]` (no `!`) and a
/// `![[Note]]` note embed are deliberately left to [`Vault::preview`].
fn attachment_links(source: &str) -> Vec<WikiLink> {
    parse_links(source)
        .into_iter()
        .filter(|link| is_attachment_embed(source, link.start, &link.target))
        .collect()
}

/// `999 B`, `12.4 KB`, `3.1 MB`; binary units keep the number short.
fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let bytes_f = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes_f < KB * KB {
        format!("{:.1} KB", bytes_f / KB)
    } else if bytes_f < KB * KB * KB {
        format!("{:.1} MB", bytes_f / (KB * KB))
    } else {
        format!("{:.1} GB", bytes_f / (KB * KB * KB))
    }
}

/// True when `![[target]]` (the `!` is the byte before `start`) names an
/// attachment: a non-Markdown extension, optionally path-qualified. A bare
/// `![[Note]]` keeps the ordinary link rewrite.
fn is_attachment_embed(source: &str, start: usize, target: &str) -> bool {
    let bang = start > 0
        && source.as_bytes()[start - 1] == b'!'
        && (start < 2 || source.as_bytes()[start - 2] != b'\\');
    if !bang || target.is_empty() {
        return false;
    }
    attachment_name(target).is_some()
}

/// True when `target` names an attachment by its non-Markdown extension
/// (`pic.png`, `Plan.excalidraw`). A bare link target (`Missing`) is not one.
pub(crate) fn is_attachment_target(target: &str) -> bool {
    attachment_name(target).is_some()
}

/// The file name of an attachment target (`assets/pic.png` → `pic.png`), or
/// `None` when the extension is Markdown or missing.
fn attachment_name(target: &str) -> Option<&str> {
    let name = target.rsplit(['/', '\\']).next().unwrap_or(target);
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty() && !extension.is_empty() && !extension.eq_ignore_ascii_case("md"))
        .then_some(name)
}

/// `true` for an Excalidraw board's file name (`Plan.excalidraw`).
pub(crate) fn is_board_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(crate::BOARD_EXTENSION))
}

/// Image extensions the reader draws inline.
#[must_use]
pub fn is_inline_image(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg"
        )
    })
}

/// An image embed becomes a Markdown image the reader can draw. The
/// destination is `attachment:` plus the target as written, so a missing file
/// still names the image instead of becoming a note link.
fn inline_image(link: &WikiLink, name: &str, dest: &str, out: &mut String) {
    let alt = link.alias.as_deref().unwrap_or(name);
    out.push_str("![");
    escape_label(alt, out);
    out.push_str("](<attachment:");
    escape_image_dest(dest, out);
    out.push_str(">)");
}

/// Backslash-escape the characters CommonMark forbids inside an angle-bracket
/// destination. `parse_image` unescapes them again for the vault lookup key.
fn escape_image_dest(dest: &str, out: &mut String) {
    for c in dest.chars() {
        match c {
            '\\' | '<' | '>' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
}

/// A reader-visible placeholder for an attachment embed. Rune has no image
/// pipeline and `Tx::open_url` refuses `file:` links, so the filename and size
/// are shown in an inline code span and marked as an attachment; the file
/// itself stays opaque (the vault scan ignores non-`.md` files) and the
/// reader's attachment strip offers an Open button.
fn attachment_placeholder(link: &WikiLink, size: Option<u64>, out: &mut String) {
    let name = attachment_name(&link.target).unwrap_or(&link.target);
    out.push('`');
    for c in name.chars() {
        // A backtick would close the code span and turn the rest into text.
        out.push(if c == '`' { '\'' } else { c });
    }
    // Board slice 7: an embedded Excalidraw board says so; the reader's
    // strip opens it on Board.
    out.push_str("` (");
    out.push_str(if is_board_name(name) {
        muninn_i18n::t(muninn_i18n::Key::PreviewBoardKind)
    } else {
        muninn_i18n::t(muninn_i18n::Key::PreviewAttachmentKind)
    });
    if let Some(alias) = &link.alias {
        out.push_str(" — ");
        escape_label(alias, out);
    }
    out.push(')');
    match size {
        Some(bytes) => {
            out.push_str(" · ");
            out.push_str(&human_size(bytes));
        }
        None => {
            out.push_str(" · ");
            out.push_str(muninn_i18n::t(muninn_i18n::Key::PreviewMissing));
        }
    }
}

/// A Markdown link destination escapes the characters that would end the
/// angle-bracketed target; newlines would split the link across lines.
fn escape_dest(dest: &str, out: &mut String) {
    for c in dest.chars() {
        match c {
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
}

pub(crate) fn escape_label(label: &str, out: &mut String) {
    for c in label.chars() {
        match c {
            '[' | ']' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
}

pub(crate) fn excerpt(line: &str) -> String {
    // Show the sentence, not its Markdown: wikilinks become their labels and list markers go.
    let mut plain = String::with_capacity(line.len());
    let mut last = 0;
    for link in parse_links(line) {
        plain.push_str(&line[last..link.start]);
        plain.push_str(&link.label());
        last = link.end;
    }
    plain.push_str(&line[last..]);
    let mut line = plain.trim().trim_start_matches(['#', '>', ' ']).trim();
    if let Some(rest) = line
        .strip_prefix("- [ ] ")
        .or_else(|| line.strip_prefix("- [x] "))
    {
        line = rest;
    }
    line = line.trim_start_matches(['-', '*', ' ']).trim();
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0
        && let Some(rest) = line[digits..]
            .strip_prefix(". ")
            .or_else(|| line[digits..].strip_prefix(") "))
    {
        line = rest;
    }
    let cleaned: String = line.chars().filter(|c| !matches!(c, '*' | '`')).collect();
    let mut out: String = cleaned.chars().take(92).collect();
    if cleaned.chars().count() > 92 {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::testing::TempVault;

    #[test]
    fn preview_rewrites_only_real_links() {
        let src = "a [[Real]] link\n\n`[[Not]]` and ``[[AlsoNot]]``\n\n```\n[[Fenced]]\n```\n\nend [[Last]]\n";
        let tmp = TempVault::new(&[("Real.md", "# Real\n")]);
        let v = tmp.load();
        let out = v.preview(src, 0);
        assert!(out.contains("[Real](<note:Real>)"), "{out}");
        assert!(out.contains("`[[Not]]`"));
        assert!(out.contains("[[Fenced]]"));
        assert!(out.contains("[Last](<missing:Last>)"));
        assert!(!out.contains("[[Real]]"));
    }

    #[test]
    fn aliases_headings_and_self_links_resolve() {
        let tmp = TempVault::new(&[
            (
                "Home.md",
                "[[Target#Part|the part]] and [[#Local]] and [[Target]]",
            ),
            ("Target.md", "# Part\n"),
        ]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let target = v.resolve("Target").unwrap();
        assert_eq!(v.note(home).links, vec![target]);
        let out = v.preview(&v.note(home).source, home);
        assert!(out.contains("[the part](<note:Target#Part>)"), "{out}");
        assert!(out.contains("[Local](<note:Home#Local>)"), "{out}");
    }

    #[test]
    fn inline_image_destinations_escape_angle_brackets() {
        let tmp = TempVault::new(&[("Home.md", "![[a>b.png]]\n")]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let out = v.preview_with_attachments(&v.note(home).source, home);
        assert!(out.contains("![a>b.png](<attachment:a\\>b.png>)"), "{out}");
    }

    #[test]
    fn attachment_embeds_render_a_placeholder_not_a_missing_link() {
        let tmp = TempVault::new(&[
            (
                "Home.md",
                "![[pic.png]] and ![[assets/shot.jpg|A shot]] and ![[notes.pdf]]\n",
            ),
            ("notes.pdf", "pdf"),
        ]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let out = v.preview_with_attachments(&v.note(home).source, home);
        assert!(out.contains("![pic.png](<attachment:pic.png>)"), "{out}");
        assert!(
            out.contains("![A shot](<attachment:assets/shot.jpg>)"),
            "{out}"
        );
        assert!(out.contains("`notes.pdf` (attachment)"), "{out}");
        assert!(!out.contains("missing:pic.png"), "{out}");
        assert!(!out.contains("![[pic.png]]"), "{out}");
        // A plain (non-embed) attachment link and a ![[Note]] embed are not
        // attachment placeholders: note embeds still rewrite as note links.
        let out = v.preview("[[pic.png]] and ![[Other]]", home);
        assert!(out.contains("missing:pic.png"), "{out}");
        assert!(out.contains("[Other](<missing:Other>)"), "{out}");
    }

    #[test]
    fn a_board_embed_renders_a_board_placeholder() {
        let tmp = TempVault::new(&[
            (
                "Home.md",
                "![[Plan.excalidraw]] and ![[Gone.excalidraw|old plan]]\n",
            ),
            ("Plan.excalidraw", "{}"),
        ]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let out = v.preview_with_attachments(&v.note(home).source, home);
        assert!(out.contains("`Plan.excalidraw` (board) · "), "{out}");
        assert!(
            out.contains("`Gone.excalidraw` (board — old plan) · missing"),
            "{out}"
        );
        assert!(!out.contains("(attachment"), "{out}");
    }

    #[test]
    fn nested_preview_uses_the_full_stem() {
        let tmp = TempVault::new(&[
            ("Home.md", "see [[b/note]] and [[note]]"),
            ("a/note.md", "a"),
            ("b/note.md", "b"),
        ]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let out = v.preview(&v.note(home).source, home);
        // The path-qualified link keeps its folder; the bare duplicate goes
        // to the deterministic smallest-rel note but still renders its stem.
        assert!(out.contains("note:b/note"), "{out}");
        assert!(out.contains("note:a/note"), "{out}");
    }

    #[test]
    fn table_escaped_alias_renders_as_a_clean_markdown_link() {
        let tmp = TempVault::new(&[
            ("Home.md", "| [[Target\\|Alias]] |\n"),
            ("Target.md", "# Target\n"),
        ]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let out = v.preview(&v.note(home).source, home);
        assert_eq!(out, "| [Alias](<note:Target>) |\n", "{out}");
        assert!(
            !out.contains('\\'),
            "escape is not left in the label: {out}"
        );
        // The escaped link counts as an ordinary resolved link and backlink.
        let target = v.resolve("Target").unwrap();
        assert_eq!(v.note(home).links, vec![target]);
        assert_eq!(v.note(target).backlinks, vec![home]);
        assert!(v.broken_links().is_empty(), "{:?}", v.broken_links());
    }
}

#[cfg(test)]
mod preview_html_tests {
    use crate::Frontmatter;
    use crate::testing::TempVault;

    fn vault(files: &[(&str, &str)]) -> (TempVault, crate::Vault) {
        let tmp = TempVault::new(files);
        let vault = tmp.load();
        (tmp, vault)
    }

    #[test]
    fn details_blocks_wrap_all_lines_without_swallowing_following_markdown() {
        let source = "<details><summary>Title</summary>\n\nBody text\n\n</details>\n\nAfter [[Target]] and #tag and ![[pic.png]]\n";
        let (_tmp, v) = vault(&[
            ("Home.md", source),
            ("Target.md", "# Target\n"),
            ("pic.png", ""),
        ]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        let expected = [
            "```html\n<details><summary>Title</summary>\n\nBody text\n\n</details>\n```",
            "After [Target](<note:Target>)",
            "[#tag](<tag:tag>)",
            "![pic.png](<attachment:pic.png>)",
        ];
        assert!(expected.iter().all(|needle| out.contains(needle)), "{out}");
        assert!(!out.contains("[Target](<note:Target>)\n\n```"), "{out}");
    }

    #[test]
    fn inline_html_tags_are_visible_without_hiding_text() {
        let (_tmp, v) = vault(&[("Home.md", "")]);
        let home = v.resolve("Home").unwrap();
        let source = "A <mark>hot</mark> word<br>next <img src=\"x.png\" alt=\"x\">.\n";
        let out = v.preview_note(source, home);
        let expected = [
            "`<mark>`hot`</mark>`",
            "`<br>`",
            "`<img src=\"x.png\" alt=\"x\">`",
        ];
        assert!(expected.iter().all(|needle| out.contains(needle)), "{out}");
    }

    #[test]
    fn autolinks_and_code_keep_their_source() {
        let (_tmp, v) = vault(&[("Home.md", "")]);
        let home = v.resolve("Home").unwrap();
        let autolinks = "See <https://example.com/a?b=1> and <user@example.com>.\n";
        assert_eq!(v.preview_note(autolinks, home), autolinks);
        let source =
            "`inline <mark>x</mark>` and <b>raw</b>\n\n```html\n<details>hidden</details>\n```\n";
        let out = v.preview_note(source, home);
        let expected = [
            "`inline <mark>x</mark>`",
            "`<b>`raw`</b>`",
            "```html\n<details>hidden</details>\n```",
        ];
        assert!(
            expected.iter().all(|needle| out.contains(needle)),
            "fenced/inline code changed: {out}"
        );
    }

    #[test]
    fn frontmatter_stays_byte_identical() {
        let source = "---\ntitle: <mark>not body</mark>\n---\n\n<mark>body</mark>\n";
        let (_tmp, v) = vault(&[("Home.md", source)]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        let prefix = &source[..Frontmatter::parse(source).body_start()];
        assert!(
            out.starts_with(prefix) && out[prefix.len()..].contains("`<mark>`body`</mark>`"),
            "{out}"
        );
    }
}

#[cfg(test)]
mod preview_note_tests {
    use crate::testing::TempVault;

    #[test]
    fn preview_note_links_body_tags_but_not_code_frontmatter_or_headings() {
        let source = "---\ntags: secret\n---\n\n#Work and #work/menu, `inline #code`\n\n```\n#fenced\n```\n\n# Heading\n";
        let tmp = TempVault::new(&[("Home.md", source)]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(out.contains("[#Work](<tag:Work>)"), "{out}");
        assert!(out.contains("[#work/menu](<tag:work/menu>)"), "{out}");
        assert!(
            out.contains("tags: secret"),
            "frontmatter is metadata: {out}"
        );
        assert!(!out.contains("[secret](<tag:"), "{out}");
        assert!(out.contains("`inline #code`"), "{out}");
        assert!(out.contains("#fenced"), "{out}");
        assert!(!out.contains("[code](<tag:"), "{out}");
        assert!(!out.contains("[fenced](<tag:"), "{out}");
        assert!(out.contains("# Heading"), "a heading is not a tag: {out}");
        assert!(!out.contains("[Heading](<tag:"), "{out}");
    }

    #[test]
    fn preview_note_keeps_wikilink_headings_and_all_previous_rewrites() {
        let tmp = TempVault::new(&[
            ("Home.md", "[[Target#Part]] #alpha ![[pic.png]]\n"),
            ("Target.md", "# Part\n"),
            ("pic.png", ""),
        ]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(out.contains("[Target](<note:Target#Part>)"), "{out}");
        assert!(!out.contains("tag:Part"), "{out}");
        assert!(out.contains("[#alpha](<tag:alpha>)"), "{out}");
        assert!(out.contains("![pic.png](<attachment:pic.png>)"), "{out}");

        // The Kanban card path keeps its own tag chips: no double link.
        let card = "---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] Ship #release\n";
        let out = v.preview_with_attachments(card, home);
        assert!(out.contains("#release"), "{out}");
        assert!(!out.contains("tag:release"), "{out}");
    }
}

#[cfg(test)]
mod preview_boundary_tests {
    use crate::testing::TempVault;
    use crate::{Frontmatter, Vault};

    fn load(files: &[(&str, &str)]) -> (TempVault, Vault, usize) {
        let tmp = TempVault::new(files);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        (tmp, v, home)
    }

    #[test]
    fn preview_note_preserves_frontmatter_and_rewrites_only_body() {
        let source = "---\nrelated: \"[[Target]]\"\ncover: \"![[gone.png]]\"\ntags: [secret, #meta]\n---\n\nBody [[Target]] and ![[body.png]] with #bodytag\n";
        let (_tmp, v, home) = load(&[("Home.md", source), ("Target.md", "# Target\n")]);
        let out = v.preview_note(&v.note(home).source, home);
        let prefix = &source[..Frontmatter::parse(source).body_start()];
        assert!(out.starts_with(prefix), "frontmatter was mutated: {out}");
        assert!(
            ["note:", "attachment:", "tag:"]
                .iter()
                .all(|s| !out[..prefix.len()].contains(s)),
            "{out}"
        );
        assert_eq!(
            &out[prefix.len()..],
            "\nBody [Target](<note:Target>) and ![body.png](<attachment:body.png>) with [#bodytag](<tag:bodytag>)\n"
        );
        let metadata = "---\ncover: \"![[gone.png]]\"\nrelated: \"[[Target]]\"\n---\n\nPlain.\n";
        assert_eq!(v.preview_note(metadata, home), metadata);
        assert_eq!(v.preview_with_attachments(metadata, home), metadata);
    }

    #[test]
    fn bom_and_thematic_break_bodies_still_rewrite_tags() {
        let (_tmp, v, home) = load(&[("Home.md", "")]);
        for (source, expected) in [
            ("\u{feff}#BomTag\n", "\u{feff}[#BomTag](<tag:BomTag>)\n"),
            (
                "---\nfirst #one\n---\n\n#BodyTag\n",
                "---\nfirst [#one](<tag:one>)\n---\n\n[#BodyTag](<tag:BodyTag>)\n",
            ),
        ] {
            assert_eq!(v.preview_note(source, home), expected, "{source}");
        }
    }
}

#[cfg(test)]
mod preview_transclusion_tests {
    use crate::testing::TempVault;

    fn vault(files: &[(&str, &str)]) -> (TempVault, crate::Vault) {
        let tmp = TempVault::new(files);
        let v = tmp.load();
        (tmp, v)
    }

    #[test]
    fn note_embed_expands_with_boundary_and_strips_embedded_frontmatter() {
        let (_tmp, v) = vault(&[
            ("Home.md", "Before\n\n![[notes/Target]]\n\nAfter\n"),
            (
                "notes/Target.md",
                "---\ntitle: hidden metadata\n---\n\n# Target\n\nBody [[Other]] and [[#Part]] and ![[doc.pdf]].\n",
            ),
            ("notes/doc.pdf", "pdf"),
            ("Other.md", "# Other\n"),
        ]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(out.contains("> **Embedded: Target**"), "{out}");
        assert!(!out.contains("hidden metadata"), "{out}");
        assert!(out.contains("> # Target"), "{out}");
        assert!(out.contains("[Other](<note:Other>)"), "{out}");
        assert!(
            out.contains("[Part](<note:notes/Target#Part>)"),
            "self links resolve against the embedded note: {out}"
        );
        assert!(
            out.contains("`doc.pdf` (attachment) · 3 B"),
            "attachments resolve against the embedded note's folder: {out}"
        );
        assert!(!out.contains("![[notes/Target]]"), "{out}");
        assert!(v.note(home).source.contains("![[notes/Target]]"));
    }

    #[test]
    fn heading_and_block_fragments_slice_the_target_note() {
        let (_tmp, v) = vault(&[
            (
                "Home.md",
                "![[Target#Part]]\n\n![[Target#Intro#Part]]\n\n![[Target#^item]]\n",
            ),
            (
                "Target.md",
                "# Intro\nintro text\n\n## Part\npart body\n\n### Sub\nsub body\n\n## Next\nnext body\n\nAlpha paragraph ^alpha\n\n- item one ^item\n\n- [ ] Task two ^task\n",
            ),
        ]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(out.contains("> ## Part"), "{out}");
        assert!(out.contains("> part body"), "{out}");
        assert!(out.contains("> ### Sub"), "{out}");
        assert!(out.contains("> sub body"), "{out}");
        assert!(!out.contains("intro text"), "{out}");
        assert!(!out.contains("next body"), "{out}");
        assert!(out.contains("> - item one"), "{out}");
        assert!(!out.contains("^item"), "block marker is hidden: {out}");
        assert!(!out.contains("Task two"), "{out}");
        assert!(!out.contains("Alpha paragraph"), "{out}");
    }

    #[test]
    fn missing_and_locked_embeds_render_safe_placeholders() {
        let body = "# Secret\n\ntop secret body\n";
        let envelope = crate::note_lock::lock(body, "pw", "Secret").expect("lock");
        let (_tmp, mut v) = vault(&[
            (
                "Home.md",
                "![[Gone]] and ![[Secret]] and ![[Secret#Heading]]\n",
            ),
            ("Secret.md", envelope.as_str()),
            ("Target.md", "# Target\n"),
        ]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(out.contains("> **Embedded note not found: Gone**"), "{out}");
        assert!(
            out.contains("> **Embedded note unavailable (locked): Secret**"),
            "{out}"
        );
        assert!(
            out.contains("> **Embedded note unavailable (locked): Secret#Heading**"),
            "{out}"
        );
        assert!(!out.contains("top secret"), "{out}");
        assert!(!out.contains(crate::LOCK_MAGIC), "{out}");
        assert!(!out.contains("[Secret](<note:Secret>)"), "{out}");

        // Once unlocked in this session, readable_source supplies plaintext.
        let secret = v.resolve("Secret").unwrap();
        v.set_unlocked_source(secret, body.to_owned());
        let out = v.preview_note(&v.note(home).source, home);
        assert!(out.contains("> **Embedded: Secret**"), "{out}");
        assert!(out.contains("> top secret body"), "{out}");
    }

    #[test]
    fn missing_fragment_renders_a_section_placeholder() {
        let (_tmp, v) = vault(&[
            (
                "Home.md",
                "![[Target#NoSuchHeading]]\n\n![[Target#^nope]]\n",
            ),
            ("Target.md", "# Target\n"),
        ]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(
            out.contains("> **Embedded section not found: Target#NoSuchHeading**"),
            "{out}"
        );
        assert!(
            out.contains("> **Embedded section not found: Target#^nope**"),
            "{out}"
        );
    }

    #[test]
    fn nested_embeds_expand_but_cycles_and_the_depth_cap_stop() {
        let (_tmp, v) = vault(&[
            ("A.md", "A body\n\n![[B]]\n"),
            ("B.md", "B body\n\n![[A]]\n"),
            ("Self.md", "self body\n\n![[Self]]\n"),
            ("N0.md", "![[N1]]\n"),
            ("N1.md", "![[N2]]\n"),
            ("N2.md", "![[N3]]\n"),
            ("N3.md", "![[N4]]\n"),
            ("N4.md", "deepest body\n"),
        ]);
        let a = v.resolve("A").unwrap();
        let out = v.preview_note(&v.note(a).source, a);
        assert!(out.contains("> **Embedded: B**"), "{out}");
        assert!(out.contains("> B body"), "{out}");
        assert!(
            out.contains("> **Embedded note unavailable (cycle): A**"),
            "{out}"
        );
        assert_eq!(out.matches("**Embedded: B**").count(), 1, "{out}");

        let own = v.resolve("Self").unwrap();
        let out = v.preview_note(&v.note(own).source, own);
        assert!(
            out.contains("> **Embedded note unavailable (cycle): Self**"),
            "{out}"
        );
        assert!(!out.contains("**Embedded: Self**"), "{out}");

        let n0 = v.resolve("N0").unwrap();
        let out = v.preview_note(&v.note(n0).source, n0);
        for title in ["N1", "N2", "N3"] {
            assert!(out.contains(&format!("**Embedded: {title}**")), "{out}");
        }
        assert!(
            out.contains("> **Embedded note unavailable (depth limit): N4**"),
            "{out}"
        );
        assert!(!out.contains("**Embedded: N4**"), "{out}");
        assert!(!out.contains("deepest body"), "{out}");
    }

    #[test]
    fn code_spans_fences_and_html_blocks_keep_embed_markup() {
        let (_tmp, v) = vault(&[
            (
                "Home.md",
                "![[Target]]\n\n`![[Target]]`\n\n```\n![[Target]]\n```\n\n<div>![[Target]]</div>\n",
            ),
            ("Target.md", "EMBEDDED BODY\n"),
        ]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert_eq!(out.matches("**Embedded: Target**").count(), 1, "{out}");
        assert!(out.contains("`![[Target]]`"), "{out}");
        assert!(out.contains("```\n![[Target]]\n```"), "{out}");
        assert!(
            out.contains("```html\n<div>![[Target]]</div>\n```"),
            "{out}"
        );
        assert!(out.contains("> EMBEDDED BODY"), "{out}");
    }

    #[test]
    fn embeds_are_size_capped_and_keep_surrounding_text() {
        let long = format!("{}\n", "x".repeat(70 * 1024));
        let (_tmp, v) = vault(&[
            ("Home.md", "before ![[Long]] after\n"),
            ("Long.md", long.as_str()),
        ]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(
            out.len() < 80 * 1024,
            "preview stayed bounded: {}",
            out.len()
        );
        assert!(out.contains("> **Embedded: Long**"), "{out}");
        assert!(out.contains("embedded note truncated"), "{out}");
        assert!(out.contains("before"), "{out}");
        assert!(out.contains("after"), "{out}");
    }

    #[test]
    fn embedded_notes_link_their_tags_and_keep_their_code_blocks_literal() {
        let (_tmp, v) = vault(&[
            ("Home.md", "host #hosttag\n\n![[Target]]\n"),
            (
                "Target.md",
                "#EmbeddedTag\n\n```\n#notatag\n![[Gone]]\n```\n",
            ),
        ]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(out.contains("[#hosttag](<tag:hosttag>)"), "{out}");
        assert!(out.contains("> [#EmbeddedTag](<tag:EmbeddedTag>)"), "{out}");
        assert!(out.contains("> #notatag"), "{out}");
        assert!(!out.contains("[#notatag](<tag:notatag>)"), "{out}");
        assert!(out.contains("> ![[Gone]]"), "{out}");
        assert!(!out.contains("Embedded note not found"), "{out}");
    }

    #[test]
    fn non_note_embeds_stay_attachment_placeholders_in_read() {
        let (_tmp, v) = vault(&[
            ("Home.md", "![[pic.png]] ![[Plan.excalidraw]]\n"),
            ("Plan.excalidraw", "{}"),
        ]);
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(out.contains("![pic.png](<attachment:pic.png>)"), "{out}");
        assert!(out.contains("`Plan.excalidraw` (board) · "), "{out}");
        assert!(!out.contains("Embedded:"), "{out}");
    }
}

#[cfg(test)]
mod preview_callout_tests {
    use crate::testing::TempVault;

    fn preview(source: &str) -> String {
        let tmp = TempVault::new(&[("Home.md", source)]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        v.preview_note(&v.note(home).source, home)
    }

    #[test]
    fn callouts_render_as_bold_titled_blockquotes_with_body() {
        let out = preview(
            "> [!note] Optional Title\n> Body line\n\n> [!warning]-\n> Hidden in Obsidian\n\n> [!tip]\n> Tip body\n\n> [!danger] DANGER\n> Do not\n",
        );
        let expected = [
            "> **Note — Optional Title**\n> Body line",
            "> **Warning** (collapsed)\n> Hidden in Obsidian",
            "> **Tip**\n> Tip body",
            "> **Danger — DANGER**\n> Do not",
        ];
        assert!(expected.iter().all(|needle| out.contains(needle)), "{out}");
        assert!(!out.contains("[!"), "{out}");
    }

    #[test]
    fn callout_types_case_spaces_and_unknown_types_degrade_gracefully() {
        let out = preview(
            "> [!INFO] info title\n> a\n\n> [!Caution]+\n> b\n\n> [!SUCCESS]\n> c\n\n> [!BUG]\n> d\n\n> [!EXAMPLE]\n> e\n\n> [!QUOTE]\n> f\n\n> [!custom-kind] Mine\n> g\n\n> [! note ]\n> spaced\n",
        );
        let expected = [
            "> **Info — info title**\n> a",
            "> **Caution**\n> b",
            "> **Success**\n> c",
            "> **Bug**\n> d",
            "> **Example**\n> e",
            "> **Quote**\n> f",
            "> **Custom Kind — Mine**\n> g",
            "> **Note**\n> spaced",
        ];
        assert!(expected.iter().all(|needle| out.contains(needle)), "{out}");
        assert!(!out.contains("[!"), "{out}");
    }

    #[test]
    fn nested_blockquotes_and_nested_callouts_are_preserved() {
        let out = preview("> [!info] Outer\n> > [!tip] Inner\n> > nested body\n> >\n> > tail\n");
        let expected = [
            "> **Info — Outer**",
            "> > **Tip — Inner**",
            "> > nested body",
            "> >",
            "> > tail",
        ];
        assert!(expected.iter().all(|needle| out.contains(needle)), "{out}");
        assert!(!out.contains("[!"), "{out}");
    }

    #[test]
    fn callouts_inside_code_and_inline_code_are_untouched() {
        let out = preview(
            "> [!note] real\n> body\n\n```markdown\n> [!warning] fenced\n```\n\nInline `> [!tip]` stays.\n\n> ```\n> [!danger] quoted fence\n> ```\n",
        );
        assert!(out.contains("> **Note — real**\n> body"), "{out}");
        assert!(out.contains("> [!warning] fenced"), "{out}");
        assert!(out.contains("Inline `> [!tip]` stays."), "{out}");
        assert!(out.contains("> [!danger] quoted fence"), "{out}");
        assert!(!out.contains("**Warning**"), "{out}");
        assert!(!out.contains("**Tip**"), "{out}");
        assert!(!out.contains("**Danger**"), "{out}");
    }

    #[test]
    fn ordinary_blockquotes_and_frontmatter_are_unchanged() {
        let source = "---\nmeta: \"> [!note] top\"\n---\n\n> plain quote\n> second line\n";
        let out = preview(source);
        let prefix = &source[..crate::Frontmatter::parse(source).body_start()];
        assert!(out.starts_with(prefix), "frontmatter was mutated: {out}");
        assert_eq!(
            &out[prefix.len()..],
            "\n> plain quote\n> second line\n",
            "{out}"
        );
        let plain = "> plain quote\n> second line\n";
        assert_eq!(preview(plain), plain);
    }

    #[test]
    fn callouts_in_embedded_notes_stay_quoted_inside_the_embed() {
        let tmp = TempVault::new(&[
            ("Home.md", "![[Target]]\n"),
            ("Target.md", "> [!tip] Embedded tip\n> body\n"),
        ]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(out.contains("> > **Tip — Embedded tip**"), "{out}");
        assert!(!out.contains("[!tip]"), "{out}");
    }
}

#[cfg(test)]
mod reviewer_followup_tests {
    use crate::testing::TempVault;

    #[test]
    fn quoted_code_fences_keep_html_literal() {
        let tmp = TempVault::new(&[("Home.md", "")]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let source = "> ```html\n> <div>inside quoted fence</div>\n> ```\n";
        let out = v.preview_note(source, home);
        assert_eq!(
            out, source,
            "quoted fence HTML must not get inline code spans"
        );
    }

    #[test]
    fn embedded_note_images_bind_to_the_embedded_notes_folder() {
        let tmp = TempVault::new(&[
            ("Home.md", "![[notes/Target]]\n"),
            ("notes/Target.md", "![[local.png]]\n"),
            ("local.png", "root"),
            ("notes/local.png", "target"),
        ]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(
            out.contains("![local.png](<attachment:/notes/local.png>)"),
            "embedded image resolves to the target folder: {out}"
        );
        let root = v
            .attachment_path("/notes/local.png", home)
            .expect("root-qualified");
        assert!(root.ends_with("notes/local.png"));
        assert!(v.attachment_path("/../outside.png", home).is_none());
    }

    #[test]
    fn unquoted_fences_keep_quote_markers_as_literal_content() {
        let tmp = TempVault::new(&[("Home.md", "")]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let source = "```\n> ```\n<div>literal</div>\n```\n";
        assert_eq!(v.preview_note(source, home), source);
    }

    #[test]
    fn an_embedded_root_note_image_stays_root_qualified_in_host_and_html() {
        let tmp = TempVault::new(&[
            ("notes/Home.md", "![[Target]]\n"),
            ("Target.md", "![[local.png]]\n"),
            ("local.png", "root"),
            ("notes/local.png", "host"),
        ]);
        let v = tmp.load();
        let home = v.resolve("notes/Home").unwrap();
        let out = v.preview_note(&v.note(home).source, home);
        assert!(
            out.contains("![local.png](<attachment:/local.png>)"),
            "embedded root image stays root-qualified: {out}"
        );
        let html = crate::html::render_vault_note_html(&v, home).expect("render host");
        assert!(
            html.contains("<img src=\"local.png\" alt=\"local.png\">"),
            "{html}"
        );
    }

    #[test]
    fn many_unmatched_html_openers_stay_linear_and_bounded() {
        let tmp = TempVault::new(&[("Home.md", "")]);
        let v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let source = "<div>\n\n".repeat(500);
        let out = v.preview_note(&source, home);
        assert!(out.contains("```html"));
    }
}
