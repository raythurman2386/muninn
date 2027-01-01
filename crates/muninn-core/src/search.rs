//! Title and body search over a vault, plus derived text from image attachments.

mod fold;
mod query;

use std::collections::{BTreeMap, BTreeSet};

use crate::frontmatter::{Frontmatter, FrontmatterValue};
use crate::note::Note;
use crate::vault::Vault;
use fold::{FoldedRange, FoldedText, fold};
pub use query::{SearchClause, SearchQuery, SearchScope, SearchTerm};

/// One recognized line, kept so a later view can highlight the image.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentLine {
    /// Line text.
    pub text: String,
    /// Corner points in image pixels, clockwise from the top-left.
    pub quad: [(f32, f32); 4],
}

/// Derived text for one attachment, already loaded from the OCR cache.
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedAttachment {
    /// Vault-relative path.
    pub rel: String,
    /// SHA-256 of the bytes that produced `text`.
    pub sha256: String,
    /// Joined recognized text.
    pub text: String,
    /// Lines with boxes.
    pub lines: Vec<AttachmentLine>,
}

/// One image-search hit.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentHit {
    /// Vault-relative attachment path.
    pub rel: String,
    /// File name shown in the result row.
    pub name: String,
    /// Excerpt around the match.
    pub snippet: String,
    /// A readable note that embeds this attachment, if any.
    pub note_id: Option<usize>,
    /// Line boxes from the cache entry.
    pub lines: Vec<AttachmentLine>,
}

/// Which text a [`SearchMatch`] range indexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchField {
    /// The range indexes [`SearchResult::title`].
    Title,
    /// The range indexes [`SearchResult::snippet`].
    Snippet,
}

/// A highlight range inside a result's title or snippet.
///
/// Ranges are in the original text (not folded text), so slicing the field by
/// the byte offsets yields the matched characters unchanged (accents, case and
/// all). Character offsets are provided for callers that index by character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    /// Which result field this range belongs to.
    pub field: MatchField,
    /// Inclusive start byte offset in the target field.
    pub start: usize,
    /// Exclusive end byte offset in the target field.
    pub end: usize,
    /// Inclusive start character offset in the target field.
    pub char_start: usize,
    /// Exclusive end character offset in the target field.
    pub char_end: usize,
}

/// One structured note hit from [`Vault::search_v2`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResult {
    /// Note id (index into [`Vault::notes`]).
    pub id: usize,
    /// Note title (file stem).
    pub title: String,
    /// Vault-relative path with `/` separators.
    pub rel: String,
    /// Relevance score; higher ranks first, ties break by `rel`.
    pub score: u32,
    /// Single-line Unicode-safe excerpt around the strongest body match, with
    /// runs of whitespace collapsed to one space, or empty for a
    /// title/metadata-only hit.
    pub snippet: String,
    /// 1-based line of the snippet's first character in the readable source.
    pub line: Option<usize>,
    /// Highlight ranges into [`SearchResult::title`] and
    /// [`SearchResult::snippet`]. Title ranges come first.
    pub matches: Vec<SearchMatch>,
}

/// One `quick open` fuzzy hit from [`Vault::quick_open`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickOpenHit {
    /// Note id (index into [`Vault::notes`]).
    pub id: usize,
    /// Note title (file stem).
    pub title: String,
    /// Vault-relative path with `/` separators.
    pub rel: String,
    /// Higher is better; title matches always outrank path-only matches.
    pub score: u32,
    /// True when the query matched the title, false for a path-only match.
    pub title_match: bool,
}

impl Vault {
    /// Notes matching `query` by title or body, alphabetically by title with
    /// a deterministic `rel` tie-break for duplicate titles (the sidebar
    /// re-groups these by folder). An empty query matches all.
    ///
    /// A locked note's title is always matched, but its body only when the
    /// session overlay makes it readable ([`crate::Note::readable_source`]).
    /// The envelope is never searched, so a query cannot hit base64 noise.
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        let mut ids: Vec<usize> = self
            .notes
            .iter()
            .filter(|n| {
                q.is_empty()
                    || n.title.to_lowercase().contains(&q)
                    || n.readable_source()
                        .is_some_and(|source| source.to_lowercase().contains(&q))
            })
            .map(|n| n.id)
            .collect();
        ids.sort_by(|&a, &b| {
            let (na, nb) = (&self.notes[a], &self.notes[b]);
            (!na.title.to_lowercase().contains(&q))
                .cmp(&!nb.title.to_lowercase().contains(&q))
                .then_with(|| na.title.to_lowercase().cmp(&nb.title.to_lowercase()))
                .then_with(|| na.rel.to_lowercase().cmp(&nb.rel.to_lowercase()))
                .then_with(|| na.rel.cmp(&nb.rel))
        });
        ids
    }

    /// Image attachments whose derived text matches `query`.
    ///
    /// `Vault::search` is unchanged. An empty query returns no image hits.
    /// An entry is skipped when `current_hashes` has no matching SHA-256 for
    /// its path, so a stale cache file cannot surface old text. An attachment
    /// embedded only by locked notes that are not unlocked in this session is
    /// omitted, and so is an unreferenced attachment while any locked note is
    /// still closed: that note's embeds cannot be read, so the image might
    /// belong only to it.
    #[must_use]
    pub fn search_attachments(
        &self,
        query: &str,
        derived: &[DerivedAttachment],
        current_hashes: &BTreeMap<String, String>,
    ) -> Vec<AttachmentHit> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let readable = self.readable_attachment_refs();
        let closed_lock = self
            .notes
            .iter()
            .any(|note| note.is_locked() && note.readable_source().is_none());
        let mut by_sha: BTreeMap<&str, &DerivedAttachment> = BTreeMap::new();
        for entry in derived {
            by_sha.entry(entry.sha256.as_str()).or_insert(entry);
        }
        let mut hits = Vec::new();
        for (rel, sha) in current_hashes {
            let Some(entry) = by_sha.get(sha.as_str()) else {
                continue;
            };
            if !entry.text.to_lowercase().contains(&q) {
                continue;
            }
            let name = rel.rsplit('/').next().unwrap_or(rel.as_str()).to_owned();
            if closed_lock && !readable.paths.contains(rel) {
                continue;
            }
            hits.push(AttachmentHit {
                rel: rel.clone(),
                name,
                snippet: snippet_around(&entry.text, &q),
                note_id: readable.note_for(rel),
                lines: entry.lines.clone(),
            });
        }
        hits.sort_by_key(|hit| hit.rel.to_lowercase());
        hits
    }

    fn readable_attachment_refs(&self) -> ReadableAttachments {
        let mut refs = ReadableAttachments::default();
        for note in &self.notes {
            let Some(source) = note.readable_source() else {
                continue;
            };
            for attachment in self.attachments(source, note.id) {
                if let Some(path) = attachment.path.as_ref()
                    && let Some(rel) = rel_under_root(&self.root, path)
                {
                    refs.paths.insert(rel.clone());
                    refs.notes.entry(rel).or_insert(note.id);
                }
            }
        }
        refs
    }
}

#[derive(Default)]
struct ReadableAttachments {
    paths: BTreeSet<String>,
    notes: BTreeMap<String, usize>,
}

impl ReadableAttachments {
    fn note_for(&self, rel: &str) -> Option<usize> {
        self.notes.get(rel).copied()
    }
}

/// Vault-relative path of `path`. The attachment path is canonical, and on
/// macOS the vault root often is not (`/var` vs `/private/var`).
fn rel_under_root(root: &std::path::Path, path: &std::path::Path) -> Option<String> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path.strip_prefix(&root)
        .ok()
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
}

fn snippet_around(text: &str, query: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if query.is_empty() {
        return chars.into_iter().take(80).collect();
    }
    let folded = text.to_lowercase();
    let mut char_at_byte = vec![0usize; folded.len()];
    let mut byte = 0usize;
    for (index, ch) in chars.iter().enumerate() {
        let lower_len: usize = ch.to_lowercase().map(char::len_utf8).sum();
        let end = (byte + lower_len).min(folded.len());
        if byte < end {
            char_at_byte[byte..end].fill(index);
        }
        byte = end;
    }
    let Some(at) = folded.find(query) else {
        return chars.into_iter().take(80).collect();
    };
    let char_at = char_at_byte.get(at).copied().unwrap_or(0);
    let start = char_at.saturating_sub(24);
    let snippet: String = chars.iter().skip(start).take(80).collect();
    if start > 0 {
        format!("…{snippet}")
    } else {
        snippet
    }
}

const SCORE_TITLE_EXACT: u32 = 1000;
const SCORE_TITLE_PREFIX: u32 = 900;
const SCORE_TITLE_CONTAINS: u32 = 800;
const SCORE_TITLE_PARTIAL: u32 = 700;
const SCORE_HEADING: u32 = 600;
const SCORE_ALIAS: u32 = 550;
const SCORE_FRONTMATTER: u32 = 500;
const SCORE_PATH: u32 = 450;
const SCORE_FILE: u32 = 450;
const SCORE_TAG: u32 = 400;
const SCORE_PROP: u32 = 400;
const SCORE_BODY: u32 = 300;
const SCORE_HAS_LINK: u32 = 200;
const SCORE_ORPHAN: u32 = 150;

const MAX_RESULT_MATCHES: usize = 64;
const MATCHES_PER_NEEDLE: usize = 16;
const SNIPPET_BEFORE_CHARS: usize = 32;
const SNIPPET_MIN_CHARS: usize = 96;
const SNIPPET_MAX_CHARS: usize = 240;

impl Vault {
    /// Structured search over the vault using the search v2 query language.
    ///
    /// Supports quoted phrases, `-term` negation, `tag:name`, `path:segment`,
    /// `file:name`, `in:body|title`, `has:link`, `is:orphan` and `prop:key`.
    /// Bare terms match title and readable body case- and diacritic-insensitively;
    /// operators combine with AND. Results are ranked exact title, then title
    /// prefix, title contains, heading, alias, frontmatter and body, with ties
    /// broken deterministically by `rel`.
    ///
    /// A locked note's title (and path) is always searchable, but its body,
    /// tags, properties and headings are only read through
    /// [`Note::readable_source`]; the envelope bytes are never searched.
    /// An empty (or clause-free) query matches every note with score 0 sorted by
    /// `rel`.
    #[must_use]
    pub fn search_v2(&self, query: &str) -> Vec<SearchResult> {
        self.search_parsed(&SearchQuery::parse(query))
    }

    /// Run an already-parsed [`SearchQuery`] (see [`Vault::search_v2`]).
    #[must_use]
    pub fn search_parsed(&self, query: &SearchQuery) -> Vec<SearchResult> {
        let plan = QueryPlan::from_query(query);
        if plan.clauses.is_empty() {
            let mut results: Vec<SearchResult> = self
                .notes
                .iter()
                .map(|note| SearchResult {
                    id: note.id,
                    title: note.title.clone(),
                    rel: note.rel.clone(),
                    score: 0,
                    snippet: String::new(),
                    line: None,
                    matches: Vec::new(),
                })
                .collect();
            sort_results(&mut results);
            return results;
        }
        let mut results: Vec<SearchResult> = self
            .notes
            .iter()
            .filter_map(|note| evaluate_note(note, &plan))
            .collect();
        sort_results(&mut results);
        results
    }

    /// Rank notes by a case- and diacritic-insensitive subsequence fuzzy match
    /// over titles and vault-relative paths.
    ///
    /// Title matches always rank before path-only matches; exact and prefix
    /// title matches rank above looser subsequences. There is no recency state,
    /// so ordering is fully deterministic. An empty query returns every note
    /// with score 0 in title/rel order.
    #[must_use]
    pub fn quick_open(&self, query: &str) -> Vec<QuickOpenHit> {
        let needle = fold(query.trim());
        let mut hits: Vec<QuickOpenHit> = if needle.is_empty() {
            self.notes.iter().map(empty_quick_open_hit).collect()
        } else {
            self.notes
                .iter()
                .filter_map(|note| quick_open_hit(note, &needle))
                .collect()
        };
        sort_quick_open(&mut hits);
        hits
    }
}

fn empty_quick_open_hit(note: &Note) -> QuickOpenHit {
    QuickOpenHit {
        id: note.id,
        title: note.title.clone(),
        rel: note.rel.clone(),
        score: 0,
        title_match: false,
    }
}

fn quick_open_hit(note: &Note, needle: &str) -> Option<QuickOpenHit> {
    let title_folded = fold(&note.title);
    let (score, title_match) = if let Some(sub) = fuzzy_score_folded(&title_folded, needle) {
        let tier = quick_open_tier(&title_folded, needle, 1000, 900, 700);
        (tier + sub.min(99), true)
    } else {
        let rel_folded = fold(&note.rel);
        let sub = fuzzy_score_folded(&rel_folded, needle)?;
        let tier = quick_open_tier(&rel_folded, needle, 500, 450, 300);
        (tier + sub.min(99), false)
    };
    Some(QuickOpenHit {
        id: note.id,
        title: note.title.clone(),
        rel: note.rel.clone(),
        score,
        title_match,
    })
}

fn quick_open_tier(haystack: &str, needle: &str, exact: u32, prefix: u32, fuzzy: u32) -> u32 {
    if haystack == needle {
        exact
    } else if haystack.starts_with(needle) {
        prefix
    } else {
        fuzzy
    }
}

/// Score `needle` as a case- and diacritic-insensitive subsequence of
/// `haystack`.
///
/// Returns `None` when `needle` is not a subsequence, `Some(0)` for an empty
/// needle, and a larger deterministic number for tighter matches (consecutive
/// characters and word starts score higher). Used by [`Vault::quick_open`].
#[must_use]
pub fn fuzzy_score(haystack: &str, needle: &str) -> Option<u32> {
    fuzzy_score_folded(&fold(haystack), &fold(needle))
}

fn fuzzy_score_folded(haystack: &str, needle: &str) -> Option<u32> {
    if needle.is_empty() {
        return Some(0);
    }
    let hay: Vec<char> = haystack.chars().collect();
    let mut pos = 0usize;
    let mut prev: Option<usize> = None;
    let mut score = 0u32;
    for wanted in needle.chars() {
        let idx = next_fuzzy_index(&hay, &mut pos, wanted)?;
        apply_fuzzy_char_score(&mut score, &hay, idx, prev);
        prev = Some(idx);
    }
    Some(score)
}

fn next_fuzzy_index(hay: &[char], pos: &mut usize, wanted: char) -> Option<usize> {
    while *pos < hay.len() {
        let idx = *pos;
        *pos += 1;
        if hay[idx] == wanted {
            return Some(idx);
        }
    }
    None
}

fn apply_fuzzy_char_score(score: &mut u32, hay: &[char], idx: usize, prev: Option<usize>) {
    *score = score.saturating_add(10);
    if idx == 0 {
        *score = score.saturating_add(15);
    }
    if prev.is_some_and(|p| idx == p + 1) {
        *score = score.saturating_add(8);
    }
    if is_fuzzy_boundary(hay, idx) {
        *score = score.saturating_add(6);
    }
    if let Some(p) = prev {
        let gap = idx.saturating_sub(p + 1).min(20) as u32;
        *score = score.saturating_sub(gap);
    }
}

fn is_fuzzy_boundary(hay: &[char], idx: usize) -> bool {
    idx == 0
        || hay[idx - 1].is_whitespace()
        || matches!(hay[idx - 1], '_' | '-' | '/' | '.' | '(' | '[')
}

fn sort_results(results: &mut [SearchResult]) {
    results.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.rel.to_lowercase().cmp(&b.rel.to_lowercase()))
            .then_with(|| a.rel.cmp(&b.rel))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn sort_quick_open(hits: &mut [QuickOpenHit]) {
    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.rel.to_lowercase().cmp(&b.rel.to_lowercase()))
            .then_with(|| a.rel.cmp(&b.rel))
            .then_with(|| a.id.cmp(&b.id))
    });
}

struct QueryPlan {
    clauses: Vec<PlannedClause>,
    scope: SearchScope,
    positive_text: Vec<String>,
    joined_positive_text: String,
    has_text_clauses: bool,
    needs_frontmatter: bool,
}

struct PlannedClause {
    negated: bool,
    term: PlannedTerm,
}

enum PlannedTerm {
    Text { folded: String },
    Tag(String),
    Path(String),
    File(String),
    HasLink,
    IsOrphan,
    Prop(String),
}

impl QueryPlan {
    fn from_query(query: &SearchQuery) -> Self {
        let mut clauses = Vec::new();
        let mut positive_text = Vec::new();
        let mut has_text_clauses = false;
        let mut needs_frontmatter = false;
        for clause in query.clauses() {
            let term = match &clause.term {
                SearchTerm::Text { text, .. } => {
                    let folded = fold(text);
                    if folded.is_empty() {
                        continue;
                    }
                    has_text_clauses = true;
                    if !clause.negated {
                        positive_text.push(folded.clone());
                        needs_frontmatter = true;
                    }
                    PlannedTerm::Text { folded }
                }
                SearchTerm::Tag(value) => {
                    let folded = fold(value.strip_prefix('#').unwrap_or(value));
                    if folded.is_empty() {
                        continue;
                    }
                    PlannedTerm::Tag(folded)
                }
                SearchTerm::Path(value) => PlannedTerm::Path(fold(value)),
                SearchTerm::File(value) => PlannedTerm::File(fold(value)),
                SearchTerm::HasLink => PlannedTerm::HasLink,
                SearchTerm::IsOrphan => PlannedTerm::IsOrphan,
                SearchTerm::Prop(value) => {
                    needs_frontmatter = true;
                    PlannedTerm::Prop(fold(value))
                }
            };
            clauses.push(PlannedClause {
                negated: clause.negated,
                term,
            });
        }
        let joined_positive_text = positive_text.join(" ");
        Self {
            clauses,
            scope: query.scope(),
            positive_text,
            joined_positive_text,
            has_text_clauses,
            needs_frontmatter,
        }
    }
}

struct NoteContext<'a> {
    note: &'a Note,
    source: Option<&'a str>,
    title: FoldedText,
    rel_folded: String,
    file_folded: String,
    body: Option<FoldedText>,
    frontmatter: Option<Frontmatter>,
}

impl<'a> NoteContext<'a> {
    fn new(note: &'a Note, plan: &QueryPlan) -> Self {
        let source = note.readable_source();
        let rel_folded = fold(&note.rel);
        let file_name = note.rel.rsplit('/').next().unwrap_or(note.rel.as_str());
        let body = if plan.has_text_clauses {
            source.map(FoldedText::new)
        } else {
            None
        };
        let frontmatter = if plan.needs_frontmatter {
            source.map(Frontmatter::parse)
        } else {
            None
        };
        Self {
            note,
            source,
            title: FoldedText::new(&note.title),
            rel_folded,
            file_folded: fold(file_name),
            body,
            frontmatter,
        }
    }

    fn text_hits(
        &self,
        scope: SearchScope,
        folded: &str,
    ) -> (Option<FoldedRange>, Option<FoldedRange>) {
        let title_hit = if scope != SearchScope::Body {
            self.title.find_all_folded(folded, 1).into_iter().next()
        } else {
            None
        };
        let body_hit = if scope != SearchScope::Title {
            self.body
                .as_ref()
                .and_then(|body| body.find_all_folded(folded, 1).into_iter().next())
        } else {
            None
        };
        (title_hit, body_hit)
    }

    fn tag_hit(&self, wanted: &str) -> bool {
        !wanted.is_empty()
            && self.note.tags.iter().any(|tag| {
                let key = fold(tag.strip_prefix('#').unwrap_or(tag));
                key.as_str() == wanted
                    || key
                        .strip_prefix(wanted)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
    }

    fn prop_hit(&self, wanted: &str) -> bool {
        !wanted.is_empty()
            && self.frontmatter.as_ref().is_some_and(|front| {
                front.iter().any(|(key, _)| {
                    let folded_key = fold(key);
                    folded_key.as_str() == wanted
                })
            })
    }
}

struct MatchState {
    matched_clauses: u32,
    operator_score: u32,
    all_text_in_title: bool,
    any_title_match: bool,
    any_body_match: bool,
    title_needles: Vec<String>,
    body_needles: Vec<String>,
    focus_body: Option<FoldedRange>,
}

impl MatchState {
    fn new(plan: &QueryPlan) -> Self {
        Self {
            matched_clauses: 0,
            operator_score: 0,
            all_text_in_title: plan.scope != SearchScope::Body && !plan.positive_text.is_empty(),
            any_title_match: false,
            any_body_match: false,
            title_needles: Vec::new(),
            body_needles: Vec::new(),
            focus_body: None,
        }
    }

    fn record_focus(&mut self, range: FoldedRange) {
        if self.focus_body.as_ref().is_none_or(|current| {
            (range.byte_start, range.byte_end) < (current.byte_start, current.byte_end)
        }) {
            self.focus_body = Some(range);
        }
    }
}

fn evaluate_note(note: &Note, plan: &QueryPlan) -> Option<SearchResult> {
    let ctx = NoteContext::new(note, plan);
    let mut state = MatchState::new(plan);
    for clause in &plan.clauses {
        match &clause.term {
            PlannedTerm::Text { folded } => {
                match_text_clause(&ctx, plan, &mut state, folded, clause.negated)?;
            }
            term => {
                let (hit, score) = operator_hit(&ctx, term);
                if !clause_passes(clause.negated, hit) {
                    return None;
                }
                if !clause.negated {
                    state.matched_clauses = state.matched_clauses.saturating_add(1);
                    state.operator_score = state.operator_score.max(score);
                }
            }
        }
    }
    let base = note_base_score(&ctx, plan, &state);
    let score = base.saturating_add(state.matched_clauses.min(16));
    let (snippet, line) = snippet_and_line(&ctx, state.focus_body);
    let matches = build_result_matches(&ctx, &state, &snippet);
    Some(SearchResult {
        id: note.id,
        title: note.title.clone(),
        rel: note.rel.clone(),
        score,
        snippet: snippet.text,
        line,
        matches,
    })
}

fn clause_passes(negated: bool, hit: bool) -> bool {
    if negated { !hit } else { hit }
}

fn match_text_clause(
    ctx: &NoteContext<'_>,
    plan: &QueryPlan,
    state: &mut MatchState,
    folded: &str,
    negated: bool,
) -> Option<()> {
    let (title_hit, body_hit) = ctx.text_hits(plan.scope, folded);
    let found = title_hit.is_some() || body_hit.is_some();
    if !clause_passes(negated, found) {
        return None;
    }
    if negated {
        return Some(());
    }
    state.matched_clauses = state.matched_clauses.saturating_add(1);
    if title_hit.is_some() {
        state.any_title_match = true;
        state.title_needles.push(folded.to_owned());
    } else {
        state.all_text_in_title = false;
    }
    if let Some(range) = body_hit {
        state.any_body_match = true;
        state.body_needles.push(folded.to_owned());
        state.record_focus(range);
    }
    Some(())
}

fn operator_hit(ctx: &NoteContext<'_>, term: &PlannedTerm) -> (bool, u32) {
    match term {
        PlannedTerm::Tag(wanted) => (ctx.tag_hit(wanted), SCORE_TAG),
        PlannedTerm::Path(wanted) => (contains_nonempty(&ctx.rel_folded, wanted), SCORE_PATH),
        PlannedTerm::File(wanted) => (contains_nonempty(&ctx.file_folded, wanted), SCORE_FILE),
        PlannedTerm::HasLink => (!ctx.note.links.is_empty(), SCORE_HAS_LINK),
        PlannedTerm::IsOrphan => (
            ctx.note.links.is_empty() && ctx.note.backlinks.is_empty(),
            SCORE_ORPHAN,
        ),
        PlannedTerm::Prop(wanted) => (ctx.prop_hit(wanted), SCORE_PROP),
        PlannedTerm::Text { .. } => (false, 0),
    }
}

fn contains_nonempty(haystack: &str, needle: &str) -> bool {
    !needle.is_empty() && haystack.contains(needle)
}

fn note_base_score(ctx: &NoteContext<'_>, plan: &QueryPlan, state: &MatchState) -> u32 {
    let mut base = state.operator_score;
    if plan.positive_text.is_empty() {
        return base;
    }
    base = base.max(title_score(&ctx.title.text, plan, state));
    if state.any_body_match {
        base = base.max(body_metadata_score(ctx, state));
    }
    base
}

fn title_score(title: &str, plan: &QueryPlan, state: &MatchState) -> u32 {
    if state.all_text_in_title && plan.scope != SearchScope::Body {
        if title == plan.joined_positive_text {
            SCORE_TITLE_EXACT
        } else if title.starts_with(plan.joined_positive_text.as_str()) {
            SCORE_TITLE_PREFIX
        } else {
            SCORE_TITLE_CONTAINS
        }
    } else if state.any_title_match {
        SCORE_TITLE_PARTIAL
    } else {
        0
    }
}

fn body_metadata_score(ctx: &NoteContext<'_>, state: &MatchState) -> u32 {
    let mut score = SCORE_BODY;
    let Some(source) = ctx.source else {
        return score;
    };
    if heading_matches(source, &state.body_needles) {
        score = score.max(SCORE_HEADING);
    }
    if let Some(front) = ctx.frontmatter.as_ref() {
        if alias_matches(front, &state.body_needles) {
            score = score.max(SCORE_ALIAS);
        }
        if frontmatter_matches(front, &state.body_needles) {
            score = score.max(SCORE_FRONTMATTER);
        }
    }
    score
}

fn heading_matches(source: &str, needles: &[String]) -> bool {
    crate::headings(source).into_iter().any(|(_, heading)| {
        let heading = fold(&heading);
        needles
            .iter()
            .any(|needle| heading.contains(needle.as_str()))
    })
}

fn alias_matches(front: &Frontmatter, needles: &[String]) -> bool {
    frontmatter_aliases(front)
        .iter()
        .any(|alias| needles.iter().any(|needle| alias.contains(needle.as_str())))
}

struct SnippetExcerpt {
    text: String,
    /// For each display character, the source character range it came from.
    /// Ellipses and collapsed whitespace runs map as one display span.
    spans: Vec<Option<(usize, usize)>>,
}

impl SnippetExcerpt {
    fn empty() -> Self {
        Self {
            text: String::new(),
            spans: Vec::new(),
        }
    }

    fn source_match(
        &self,
        source_start: usize,
        source_end: usize,
    ) -> Option<(usize, usize, usize, usize)> {
        let mut first = None;
        let mut last = None;
        for (index, span) in self.spans.iter().enumerate() {
            let Some((start, end)) = *span else {
                continue;
            };
            if start < source_end && end > source_start {
                first.get_or_insert(index);
                last = Some(index + 1);
            }
        }
        let first = first?;
        let last = last?;
        let byte_start = byte_at_char(&self.text, first);
        let byte_end = byte_at_char(&self.text, last);
        (byte_start < byte_end).then_some((byte_start, byte_end, first, last))
    }
}

fn snippet_and_line(
    ctx: &NoteContext<'_>,
    focus_body: Option<FoldedRange>,
) -> (SnippetExcerpt, Option<usize>) {
    let (Some(range), Some(source)) = (focus_body, ctx.source) else {
        return (SnippetExcerpt::empty(), None);
    };
    let line = 1 + source[..range.byte_start.min(source.len())]
        .bytes()
        .filter(|&byte| byte == b'\n')
        .count();
    (
        build_snippet(source, range.char_start, range.char_end),
        Some(line),
    )
}

fn build_result_matches(
    ctx: &NoteContext<'_>,
    state: &MatchState,
    snippet: &SnippetExcerpt,
) -> Vec<SearchMatch> {
    let mut matches = Vec::new();
    collect_matches(
        &mut matches,
        &ctx.title,
        &state.title_needles,
        MatchField::Title,
    );
    collect_snippet_matches(&mut matches, ctx, state, snippet);
    normalize_matches(&mut matches);
    matches
}

fn collect_snippet_matches(
    matches: &mut Vec<SearchMatch>,
    ctx: &NoteContext<'_>,
    state: &MatchState,
    snippet: &SnippetExcerpt,
) {
    let Some(body) = &ctx.body else {
        return;
    };
    if snippet.text.is_empty() {
        return;
    }
    for needle in &state.body_needles {
        for range in body.find_all_folded(needle, MATCHES_PER_NEEDLE) {
            if let Some((start, end, char_start, char_end)) =
                snippet.source_match(range.char_start, range.char_end)
            {
                matches.push(SearchMatch {
                    field: MatchField::Snippet,
                    start,
                    end,
                    char_start,
                    char_end,
                });
            }
        }
    }
}

fn collect_matches(
    matches: &mut Vec<SearchMatch>,
    text: &FoldedText,
    needles: &[String],
    field: MatchField,
) {
    for needle in needles {
        for range in text.find_all_folded(needle.as_str(), MATCHES_PER_NEEDLE) {
            matches.push(SearchMatch {
                field,
                start: range.byte_start,
                end: range.byte_end,
                char_start: range.char_start,
                char_end: range.char_end,
            });
        }
        if matches.len() >= MAX_RESULT_MATCHES {
            break;
        }
    }
}

fn frontmatter_aliases(front: &Frontmatter) -> Vec<String> {
    let mut aliases = Vec::new();
    for (key, value) in front.iter() {
        if key.eq_ignore_ascii_case("alias") || key.eq_ignore_ascii_case("aliases") {
            match value {
                FrontmatterValue::Text(text) => aliases.push(fold(text)),
                FrontmatterValue::List(items) => {
                    aliases.extend(items.iter().map(|item| fold(item)));
                }
            }
        }
    }
    aliases
}

fn frontmatter_matches(front: &Frontmatter, needles: &[String]) -> bool {
    front.iter().any(|(key, value)| {
        let key = fold(key);
        if needles.iter().any(|needle| key.contains(needle.as_str())) {
            return true;
        }
        match value {
            FrontmatterValue::Text(text) => {
                let folded = fold(text);
                needles
                    .iter()
                    .any(|needle| folded.contains(needle.as_str()))
            }
            FrontmatterValue::List(items) => items.iter().any(|item| {
                let folded = fold(item);
                needles
                    .iter()
                    .any(|needle| folded.contains(needle.as_str()))
            }),
        }
    })
}

fn normalize_matches(matches: &mut Vec<SearchMatch>) {
    matches.sort_by_key(|m| (m.field, m.start, m.end, m.char_start, m.char_end));
    matches.dedup();
    matches.truncate(MAX_RESULT_MATCHES);
}

fn build_snippet(source: &str, match_char_start: usize, match_char_end: usize) -> SnippetExcerpt {
    let total_chars = source.chars().count();
    if total_chars == 0 {
        return SnippetExcerpt::empty();
    }
    let start = match_char_start.min(total_chars);
    let end = match_char_end.min(total_chars).max(start);
    let window_start = start.saturating_sub(SNIPPET_BEFORE_CHARS);
    let desired = (end - start).max(SNIPPET_MIN_CHARS);
    let mut window_end = window_start
        .saturating_add(desired)
        .max(end)
        .min(total_chars);
    if window_end.saturating_sub(window_start) > SNIPPET_MAX_CHARS {
        window_end = window_start
            .saturating_add(SNIPPET_MAX_CHARS)
            .min(total_chars);
    }
    let start_byte = byte_at_char(source, window_start);
    let end_byte = byte_at_char(source, window_end);
    let mut excerpt = String::new();
    let mut excerpt_spans: Vec<Option<(usize, usize)>> = Vec::new();
    let mut pending_space: Option<(usize, usize)> = None;
    for (offset, ch) in source[start_byte..end_byte].chars().enumerate() {
        let source_char = window_start + offset;
        if ch.is_whitespace() {
            pending_space = Some(match pending_space {
                Some((space_start, _)) => (space_start, source_char + 1),
                None => (source_char, source_char + 1),
            });
            continue;
        }
        if let Some((space_start, space_end)) = pending_space.take()
            && !excerpt.is_empty()
        {
            excerpt.push(' ');
            excerpt_spans.push(Some((space_start, space_end)));
        }
        excerpt.push(ch);
        excerpt_spans.push(Some((source_char, source_char + 1)));
    }
    if excerpt.is_empty() {
        return SnippetExcerpt::empty();
    }
    let mut text = String::new();
    let mut spans = Vec::with_capacity(excerpt.len() + 2);
    if window_start > 0 {
        text.push('…');
        spans.push(None);
    }
    for (ch, span) in excerpt.chars().zip(excerpt_spans) {
        text.push(ch);
        spans.push(span);
    }
    if window_end < total_chars {
        text.push('…');
        spans.push(None);
    }
    SnippetExcerpt { text, spans }
}

fn byte_at_char(source: &str, target: usize) -> usize {
    source
        .char_indices()
        .nth(target)
        .map_or(source.len(), |(byte, _)| byte)
}

#[cfg(test)]
mod tests {
    use crate::note_lock;
    use crate::testing::TempVault;

    #[test]
    fn search_and_snippets_find_notes() {
        let tmp = TempVault::new(&[
            (
                "One.md",
                "the orchard is quiet\n\nsee [[Two|second]] for more",
            ),
            ("Two.md", "nothing here"),
            ("Three.md", "an orchard too"),
        ]);
        let v = tmp.load();
        let found = v.search("orchard");
        let titles: Vec<&str> = found.iter().map(|&id| v.note(id).title.as_str()).collect();
        assert_eq!(titles, ["One", "Three"]);
        let one = v.resolve("One").unwrap();
        let two = v.resolve("Two").unwrap();
        assert!(
            v.snippet(one, two).contains("see second"),
            "{}",
            v.snippet(one, two)
        );
    }

    #[test]
    fn a_locked_note_is_searched_by_title_and_not_by_body() {
        let body = "# Secret\n\nTOP SECRET BODY\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[("Secret.md", envelope.as_str())]);
        let v = tmp.load();
        let secret = v.resolve("Secret").expect("Secret");

        assert_eq!(v.search("secret"), vec![secret], "the title matches");
        assert!(
            v.search("top secret").is_empty(),
            "the body is an envelope, not searchable text"
        );
        assert_eq!(v.snippet(secret, secret), "", "no excerpt from ciphertext");
    }

    fn derived(rel: &str, sha: &str, text: &str) -> crate::search::DerivedAttachment {
        crate::search::DerivedAttachment {
            rel: rel.to_owned(),
            sha256: sha.to_owned(),
            text: text.to_owned(),
            lines: vec![crate::search::AttachmentLine {
                text: text.to_owned(),
                quad: [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
            }],
        }
    }

    #[test]
    fn attachment_hits_come_from_derived_text_and_keep_line_boxes() {
        let tmp = TempVault::new(&[("Home.md", "# Home\n\n![[pic.png]]\n")]);
        std::fs::write(tmp.path().join("pic.png"), b"png").expect("image");
        let v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("pic.png".to_owned(), "abc".to_owned());
        let hits = v.search_attachments(
            "orchard",
            &[derived("pic.png", "abc", "the orchard gate")],
            &hashes,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "pic.png");
        assert!(hits[0].snippet.contains("orchard"));
        assert_eq!(hits[0].lines.len(), 1);
        assert_eq!(hits[0].note_id, v.resolve("Home"));
        assert!(
            v.search("orchard").is_empty(),
            "note search stays unchanged"
        );
    }

    #[test]
    fn a_stale_attachment_entry_is_skipped() {
        let tmp = TempVault::new(&[("Home.md", "# Home\n")]);
        let v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("pic.png".to_owned(), "new".to_owned());
        let hits =
            v.search_attachments("orchard", &[derived("pic.png", "old", "orchard")], &hashes);
        assert!(hits.is_empty());
    }

    #[test]
    fn a_locked_only_attachment_is_hidden_until_the_note_is_unlocked() {
        let body = "# Secret\n\n![[secret.png]]\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[("Secret.md", envelope.as_str())]);
        std::fs::write(tmp.path().join("secret.png"), b"png").expect("image");
        let mut v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("secret.png".to_owned(), "abc".to_owned());
        let entries = [derived("secret.png", "abc", "hidden orchard")];
        assert!(
            v.search_attachments("orchard", &entries, &hashes)
                .is_empty()
        );
        let id = v.resolve("Secret").expect("Secret");
        v.set_unlocked_source(id, body.to_owned());
        let hits = v.search_attachments("orchard", &entries, &hashes);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].note_id, Some(id));
    }

    #[test]
    fn snippet_around_survives_case_folding_that_changes_length() {
        for text in ["İorchard", "ẞorchard", "Korchard"] {
            let snippet = super::snippet_around(text, "orchard");
            assert!(snippet.contains("orchard"), "{text} -> {snippet}");
        }
    }

    #[test]
    fn snippet_around_finds_greek_sigma_after_eighty_chars() {
        let text = format!("{} ΟΣ", "x".repeat(100));
        let query = "ος";
        assert!(text.to_lowercase().contains(query));
        let snippet = super::snippet_around(&text, query);
        assert!(snippet.contains("ΟΣ"), "{text} -> {snippet}");
    }

    #[test]
    fn an_orphan_attachment_does_not_inherit_a_same_named_notes_id() {
        let tmp = TempVault::new(&[(
            "Public.md",
            "# Public

![[public/orchid.png]]
",
        )]);
        std::fs::create_dir(tmp.path().join("public")).expect("public dir");
        std::fs::create_dir(tmp.path().join("orphan")).expect("orphan dir");
        std::fs::write(tmp.path().join("public/orchid.png"), b"public").expect("public");
        std::fs::write(tmp.path().join("orphan/orchid.png"), b"orphan").expect("orphan");
        let v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("public/orchid.png".to_owned(), "public-sha".to_owned());
        hashes.insert("orphan/orchid.png".to_owned(), "orphan-sha".to_owned());
        let hits = v.search_attachments(
            "orchard",
            &[derived("orphan/orchid.png", "orphan-sha", "orphan orchard")],
            &hashes,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel, "orphan/orchid.png");
        assert_eq!(
            hits[0].note_id, None,
            "the unrelated note owns a different path"
        );
    }

    #[test]
    fn a_renamed_or_duplicated_image_is_found_by_content_hash() {
        let tmp = TempVault::new(&[("Home.md", "# Home\n\n![[copy.png]]\n")]);
        std::fs::write(tmp.path().join("copy.png"), b"png").expect("copy");
        std::fs::write(tmp.path().join("renamed.png"), b"png").expect("rename");
        let v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("copy.png".to_owned(), "abc".to_owned());
        hashes.insert("renamed.png".to_owned(), "abc".to_owned());
        let hits = v.search_attachments(
            "orchard",
            &[derived("old.png", "abc", "the orchard")],
            &hashes,
        );
        let mut rels: Vec<_> = hits.iter().map(|hit| hit.rel.as_str()).collect();
        rels.sort_unstable();
        assert_eq!(rels, ["copy.png", "renamed.png"]);
        assert_eq!(
            hits.iter()
                .find(|hit| hit.rel == "copy.png")
                .unwrap()
                .note_id,
            v.resolve("Home")
        );
    }

    #[test]
    fn a_locked_image_is_not_found_through_another_files_basename() {
        let body = "# Secret\n\n![[secret/orchid.png]]\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[
            ("Secret.md", envelope.as_str()),
            ("Public.md", "# Public\n\n![[public/orchid.png]]\n"),
        ]);
        std::fs::create_dir(tmp.path().join("secret")).expect("secret dir");
        std::fs::create_dir(tmp.path().join("public")).expect("public dir");
        std::fs::write(tmp.path().join("secret/orchid.png"), b"secret").expect("secret image");
        std::fs::write(tmp.path().join("public/orchid.png"), b"public").expect("public image");
        let mut v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("secret/orchid.png".to_owned(), "secret-sha".to_owned());
        hashes.insert("public/orchid.png".to_owned(), "public-sha".to_owned());
        let entries = [derived("secret/orchid.png", "secret-sha", "hidden orchard")];
        assert!(
            v.search_attachments("orchard", &entries, &hashes)
                .is_empty(),
            "a closed lock hides the secret path"
        );
        let id = v.resolve("Secret").expect("Secret");
        v.set_unlocked_source(id, body.to_owned());
        let hits = v.search_attachments("orchard", &entries, &hashes);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel, "secret/orchid.png");
        assert_eq!(hits[0].note_id, Some(id));
        v.clear_unlocked_source(id);
        assert!(
            v.search_attachments("orchard", &entries, &hashes)
                .is_empty(),
            "relock hides the secret path again"
        );
    }

    fn rels(v: &crate::Vault, query: &str) -> Vec<String> {
        v.search_v2(query).into_iter().map(|hit| hit.rel).collect()
    }

    #[test]
    fn search_v2_understands_operators_phrases_and_negation() {
        let tmp = TempVault::new(&[
            (
                "projects/Alpha.md",
                "---\ntags: [work, alpha/beta]\nstatus: active\n---\n# Orchard plan\norchard project notes [[Beta]]\n",
            ),
            (
                "projects/Beta.md",
                "---\ntags: [work]\nstatus: draft\n---\norchard without extra\n",
            ),
            ("Inbox/Gamma.md", "---\ntags: [home]\n---\nquiet meadow\n"),
            (
                "Inbox/Delta.md",
                "---\nstatus: active\n---\nlinked [[Gamma]]\n",
            ),
            ("Lonely.md", "nothing links here\n"),
        ]);
        let v = tmp.load();

        assert_eq!(rels(&v, "orchard \"project notes\""), ["projects/Alpha.md"]);
        assert_eq!(rels(&v, "orchard -project"), ["projects/Beta.md"]);
        assert_eq!(
            rels(&v, "tag:work"),
            ["projects/Alpha.md", "projects/Beta.md"]
        );
        assert_eq!(rels(&v, "tag:alpha"), ["projects/Alpha.md"]);
        assert_eq!(
            rels(&v, "tag:work path:projects -file:Beta"),
            ["projects/Alpha.md"]
        );
        assert_eq!(
            rels(&v, "prop:status"),
            ["Inbox/Delta.md", "projects/Alpha.md", "projects/Beta.md"]
        );
        assert_eq!(
            rels(&v, "prop:STATUS"),
            ["Inbox/Delta.md", "projects/Alpha.md", "projects/Beta.md"]
        );
        assert_eq!(
            rels(&v, "has:link"),
            ["Inbox/Delta.md", "projects/Alpha.md"]
        );
        assert_eq!(rels(&v, "is:orphan"), ["Lonely.md"]);
        assert_eq!(
            rels(&v, "in:body orchard"),
            ["projects/Alpha.md", "projects/Beta.md"]
        );
        assert!(rels(&v, "in:title orchard").is_empty());
        assert_eq!(rels(&v, "in:title Alpha"), ["projects/Alpha.md"]);
        assert_eq!(
            rels(&v, "tag:work orchard -tag:home"),
            ["projects/Alpha.md", "projects/Beta.md"]
        );
    }

    #[test]
    fn search_v2_folds_case_and_diacritics() {
        let tmp = TempVault::new(&[
            ("Café.md", "the crème brûlée recipe\n"),
            ("Body.md", "we met at the café\nde\u{301}ja\u{301} vu\n"),
        ]);
        let v = tmp.load();
        assert_eq!(rels(&v, "cafe"), ["Café.md", "Body.md"]);
        assert_eq!(rels(&v, "CAFÉ"), ["Café.md", "Body.md"]);
        assert_eq!(rels(&v, "creme brulee"), ["Café.md"]);
        assert_eq!(rels(&v, "café"), ["Café.md", "Body.md"]);
        assert_eq!(rels(&v, "deja vu"), ["Body.md"]);
    }

    #[test]
    fn search_v2_snippets_and_ranges_are_unicode_safe() {
        let long = format!("{} café İorchard پایان", "α".repeat(40));
        let tmp = TempVault::new(&[("Diary.md", long.as_str()), ("Title.md", "plain")]);
        let v = tmp.load();

        let hit = v.search_v2("orchard").into_iter().next().expect("body hit");
        assert_eq!(hit.rel, "Diary.md");
        assert!(hit.snippet.contains("orchard"), "{}", hit.snippet);
        assert!(hit.snippet.starts_with('…'), "{}", hit.snippet);
        assert_eq!(hit.line, Some(1));
        let snippet_matches: Vec<_> = hit
            .matches
            .iter()
            .filter(|m| m.field == super::MatchField::Snippet)
            .collect();
        assert_eq!(snippet_matches.len(), 1);
        let range = snippet_matches[0];
        assert_eq!(&hit.snippet[range.start..range.end], "orchard");
        let by_chars: String = hit
            .snippet
            .chars()
            .skip(range.char_start)
            .take(range.char_end - range.char_start)
            .collect();
        assert_eq!(by_chars, "orchard");

        let cafe = v
            .search_v2("cafe")
            .into_iter()
            .next()
            .expect("diacritic hit");
        let range = cafe
            .matches
            .iter()
            .find(|m| m.field == super::MatchField::Snippet)
            .expect("snippet match");
        assert_eq!(&cafe.snippet[range.start..range.end], "café");

        let title = v.search_v2("diary").into_iter().next().expect("title hit");
        assert!(title.snippet.is_empty());
        assert!(
            title
                .matches
                .iter()
                .all(|m| m.field == super::MatchField::Title)
        );
        let range = title.matches[0];
        assert_eq!(&title.title[range.start..range.end], "Diary");
    }

    #[test]
    fn search_v2_snippets_collapse_whitespace_and_keep_matches_aligned() {
        let tmp = TempVault::new(&[(
            "Log.md",
            "\r\n\t\tDaily   planning\tnotes\r\nwith\trepeated   spaces",
        )]);
        let v = tmp.load();

        let hit = v.search_v2("daily").into_iter().next().expect("body hit");
        assert_eq!(hit.rel, "Log.md");
        assert_eq!(hit.snippet, "Daily planning notes with repeated spaces");
        assert!(!hit.snippet.contains(['\n', '\r', '\t']));
        let range = hit
            .matches
            .iter()
            .find(|m| m.field == super::MatchField::Snippet)
            .expect("snippet match");
        assert_eq!(&hit.snippet[range.start..range.end], "Daily");
        let by_chars: String = hit
            .snippet
            .chars()
            .skip(range.char_start)
            .take(range.char_end - range.char_start)
            .collect();
        assert_eq!(by_chars, "Daily");
    }

    #[test]
    fn search_v2_snippet_highlights_follow_source_matches() {
        let tmp = TempVault::new(&[
            ("Spaced.md", "alpha daily   planning omega\n"),
            ("Phrase.md", "concatenate cat nap\n"),
            ("Marked.md", "alpha daily \u{0301} planning omega\n"),
        ]);
        let v = tmp.load();
        let check = |query: &str, rel: &str, snippet: &str, matched: &str| {
            let hit = v
                .search_v2(query)
                .into_iter()
                .find(|hit| hit.rel == rel)
                .unwrap_or_else(|| panic!("{query} should hit {rel}"));
            assert_eq!(hit.snippet, snippet);
            let range = hit
                .matches
                .iter()
                .find(|m| m.field == super::MatchField::Snippet)
                .expect("snippet highlight");
            assert_eq!(&hit.snippet[range.start..range.end], matched);
        };
        check(
            "\"daily   planning\"",
            "Spaced.md",
            "alpha daily planning omega",
            "daily planning",
        );
        check("\" cat \"", "Phrase.md", "concatenate cat nap", " cat ");
        check(
            "\"daily \u{0301} planning\"",
            "Marked.md",
            "alpha daily \u{0301} planning omega",
            "daily \u{0301} planning",
        );
    }

    #[test]
    fn search_v2_snippets_trim_edges_and_preserve_ellipses() {
        let source = format!(
            "{}{}daily{}",
            "a".repeat(50),
            " ".repeat(100),
            " ".repeat(100)
        );
        let tmp = TempVault::new(&[("Wide.md", source.as_str())]);
        let v = tmp.load();

        let hit = v.search_v2("daily").into_iter().next().expect("body hit");
        assert_eq!(hit.rel, "Wide.md");
        assert_eq!(hit.snippet, "…daily…");
        let range = hit
            .matches
            .iter()
            .find(|m| m.field == super::MatchField::Snippet)
            .expect("snippet match");
        assert_eq!(&hit.snippet[range.start..range.end], "daily");
        assert_eq!(range.start, "…".len());
        assert_eq!(range.end, "…".len() + "daily".len());
        assert_eq!(range.char_start, 1);
        assert_eq!(range.char_end, 6);
    }

    #[test]
    fn search_v2_never_searches_locked_bodies() {
        let body = "---\ntags: [secret]\nstatus: hidden\n---\n# Secret\n\nTOP SECRET BODY\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[("Secret.md", envelope.as_str())]);
        let mut v = tmp.load();
        let id = v.resolve("Secret").expect("Secret");

        assert_eq!(rels(&v, "secret"), ["Secret.md"]);
        assert!(rels(&v, "top secret").is_empty());
        assert!(rels(&v, "prop:status").is_empty());
        assert!(rels(&v, "tag:secret").is_empty());
        assert!(rels(&v, "in:body secret").is_empty());
        let hit = v
            .search_v2("in:title secret")
            .into_iter()
            .next()
            .expect("title hit");
        assert_eq!(hit.id, id);
        assert!(hit.snippet.is_empty());

        v.set_unlocked_source(id, body.to_owned());
        assert_eq!(rels(&v, "top secret"), ["Secret.md"]);
        assert_eq!(rels(&v, "prop:status"), ["Secret.md"]);
        assert_eq!(rels(&v, "tag:secret"), ["Secret.md"]);

        v.clear_unlocked_source(id);
        assert!(rels(&v, "top secret").is_empty());
        assert!(rels(&v, "prop:status").is_empty());
    }

    #[test]
    fn search_v2_ranks_title_then_metadata_then_body_deterministically() {
        let tmp = TempVault::new(&[
            ("Orbit.md", "body\n"),
            ("Orbit trail.md", "body\n"),
            ("My orbit.md", "body\n"),
            ("Head.md", "# Orbit\nunrelated\n"),
            ("Alias.md", "---\naliases: [Orbit]\n---\ntext\n"),
            ("Front.md", "---\nsubject: Orbit\n---\ntext\n"),
            ("Body.md", "unrelated orbit\n"),
        ]);
        let v = tmp.load();
        assert_eq!(
            rels(&v, "orbit"),
            [
                "Orbit.md",
                "Orbit trail.md",
                "My orbit.md",
                "Head.md",
                "Alias.md",
                "Front.md",
                "Body.md",
            ]
        );

        let tie_tmp = TempVault::new(&[
            ("b/one.md", "zephyr\n"),
            ("a/two.md", "zephyr\n"),
            ("a/one.md", "zephyr\n"),
        ]);
        let tie_v = tie_tmp.load();
        assert_eq!(rels(&tie_v, "zephyr"), ["a/one.md", "a/two.md", "b/one.md"]);
    }

    #[test]
    fn quick_open_fuzzy_matches_titles_first_and_folds_diacritics() {
        let tmp = TempVault::new(&[
            ("Daily notes.md", "x"),
            ("Café.md", "x"),
            ("draft/notes/Alpha.md", "x"),
        ]);
        let v = tmp.load();

        let hits = v.quick_open("dn");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].rel, "Daily notes.md");
        assert!(hits[0].title_match);
        assert_eq!(hits[1].rel, "draft/notes/Alpha.md");
        assert!(!hits[1].title_match);
        assert!(hits[0].score > hits[1].score);

        let cafe = v.quick_open("cafe");
        assert_eq!(cafe[0].rel, "Café.md");
        assert!(cafe[0].title_match);
        assert!(v.quick_open("zzz").is_empty());
        assert_eq!(v.quick_open("").len(), 3);

        assert!(super::fuzzy_score("Daily notes", "dn").is_some());
        assert!(super::fuzzy_score("café", "cafe").is_some());
        assert!(super::fuzzy_score("abc", "xyz").is_none());
    }

    #[test]
    fn search_v2_empty_queries_are_tolerant_and_sorted() {
        let tmp = TempVault::new(&[
            ("b/Two.md", "alpha"),
            ("a/One.md", "beta"),
            ("Café.md", "gamma"),
        ]);
        let v = tmp.load();
        let all = v.search_v2("");
        assert_eq!(all.len(), 3);
        assert_eq!(
            all.iter().map(|h| h.rel.as_str()).collect::<Vec<_>>(),
            ["a/One.md", "b/Two.md", "Café.md"]
        );
        assert!(
            all.iter()
                .all(|h| h.score == 0 && h.snippet.is_empty() && h.matches.is_empty())
        );

        let parsed = super::SearchQuery::parse("tag: has:404 in:sideways \"unclosed phrase");
        assert!(!parsed.warnings().is_empty());
        let _ = v.search_parsed(&parsed);

        let phrase_hits = v.search_v2("\"alpha");
        assert_eq!(phrase_hits.len(), 1);
        assert_eq!(phrase_hits[0].rel, "b/Two.md");
        assert_eq!(v.search_v2("- \"\"").len(), 3);
        assert!(
            v.search_parsed(&super::SearchQuery::parse("tag:missing"))
                .is_empty()
        );

        let q = super::SearchQuery::parse(
            "\"exact phrase\" -tag:work path:docs/a file:note.md in:body has:link is:orphan prop:status",
        );
        assert_eq!(q.scope(), super::SearchScope::Body);
        assert_eq!(q.clauses().len(), 7);
        assert!(q.warnings().is_empty());
    }
}
