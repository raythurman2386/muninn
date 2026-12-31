//! Parser for the small search v2 query language.
//!
//! The grammar is deliberately flat: whitespace-separated clauses combined
//! with AND, an optional leading `-` on any clause, quoted phrases, and the
//! operators `tag:`, `path:`, `file:`, `in:`, `has:`, `is:` and `prop:`.
//! Malformed or unknown operators are kept as free text or skipped with a
//! warning; parsing never panics and unclosed quotes run to the end of input.

/// Where bare text terms are searched, set by `in:title` / `in:body`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchScope {
    /// Search both the title and the readable body (the default).
    #[default]
    Both,
    /// Search only note titles.
    Title,
    /// Search only readable note bodies.
    Body,
}

/// One parsed search term.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchTerm {
    /// A bare word or quoted phrase searched as a case- and
    /// diacritic-insensitive substring.
    Text {
        /// The term text without surrounding quotes.
        text: String,
        /// True when the term came from a quoted phrase.
        phrase: bool,
    },
    /// `tag:name` — a tag, including hierarchical children when `name` is a
    /// parent tag.
    Tag(String),
    /// `path:segment` — substring of the vault-relative path.
    Path(String),
    /// `file:name` — substring of the file's base name.
    File(String),
    /// `has:link` — the note has at least one outgoing note link.
    HasLink,
    /// `is:orphan` — the note has no outgoing or incoming note links.
    IsOrphan,
    /// `prop:key` — the readable frontmatter has a property named `key`.
    Prop(String),
}

/// One parsed clause, optionally negated with a leading `-`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchClause {
    /// True when the clause was written `-term` / `-operator:value`.
    pub negated: bool,
    /// The term or operator to test.
    pub term: SearchTerm,
}

/// A parsed search v2 query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    clauses: Vec<SearchClause>,
    scope: SearchScope,
    warnings: Vec<String>,
}

#[derive(Default)]
struct ScopeFlags {
    title: bool,
    body: bool,
}

impl ScopeFlags {
    fn record(&mut self, scope: SearchScope) {
        match scope {
            SearchScope::Title => self.title = true,
            SearchScope::Body => self.body = true,
            SearchScope::Both => {
                self.title = true;
                self.body = true;
            }
        }
    }

    fn finish(self) -> SearchScope {
        match (self.title, self.body) {
            (true, false) => SearchScope::Title,
            (false, true) => SearchScope::Body,
            _ => SearchScope::Both,
        }
    }
}

enum ParsedToken {
    Clause(SearchClause),
    Scope(SearchScope),
    Warning(String),
    Ignore,
}

impl SearchQuery {
    /// Parse `input` tolerantly. Empty input has no clauses and matches all
    /// notes. Unrecognized operator values and empty operator values are
    /// reported in [`SearchQuery::warnings`] and skipped.
    #[must_use]
    pub fn parse(input: &str) -> Self {
        let mut clauses = Vec::new();
        let mut warnings = Vec::new();
        let mut scopes = ScopeFlags::default();
        let mut cursor = 0usize;

        while let Some((negated, started_quote, token, next)) = next_token(input, cursor) {
            cursor = next;
            if token.is_empty() {
                continue;
            }
            match interpret_token(token, negated, started_quote) {
                ParsedToken::Clause(clause) => clauses.push(clause),
                ParsedToken::Scope(scope) => scopes.record(scope),
                ParsedToken::Warning(warning) => warnings.push(warning),
                ParsedToken::Ignore => {}
            }
        }

        Self {
            clauses,
            scope: scopes.finish(),
            warnings,
        }
    }

    /// The parsed clauses, in query order.
    #[must_use]
    pub fn clauses(&self) -> &[SearchClause] {
        &self.clauses
    }

    /// Where bare text terms are searched.
    #[must_use]
    pub fn scope(&self) -> SearchScope {
        self.scope
    }

    /// Tolerant-parser diagnostics for ignored or unsupported tokens.
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// True when there are no clauses, so an empty query matches all notes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.clauses.is_empty()
    }
}

/// Read the next token, skipping whitespace and stray hyphens. Returns
/// `(negated, started_with_quote, text, next_cursor)`.
fn next_token(input: &str, mut cursor: usize) -> Option<(bool, bool, String, usize)> {
    loop {
        cursor = skip_whitespace(input, cursor)?;
        let rest = &input[cursor..];
        if rest.starts_with('-') {
            let after = cursor + 1;
            let separated = after >= input.len()
                || input[after..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_whitespace());
            if separated {
                // A stray hyphen is not a term.
                cursor = after;
                continue;
            }
            let started_quote = input[after..].starts_with('"');
            let (token, consumed) = scan_token(&input[after..]);
            return Some((true, started_quote, token, after + consumed));
        }
        let started_quote = rest.starts_with('"');
        let (token, consumed) = scan_token(rest);
        return Some((false, started_quote, token, cursor + consumed));
    }
}

fn skip_whitespace(input: &str, cursor: usize) -> Option<usize> {
    if cursor >= input.len() {
        return None;
    }
    let skip = input[cursor..].find(|c: char| !c.is_whitespace())?;
    Some(cursor + skip)
}

/// Read one token up to unquoted whitespace, stripping quotes and decoding
/// `\"` / `\\` inside quotes. Returns the text and bytes consumed.
fn scan_token(rest: &str) -> (String, usize) {
    let mut token = String::new();
    let mut in_quote = false;
    let mut consumed = 0usize;
    let mut chars = rest.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        consumed = index + c.len_utf8();
        if !in_quote && c.is_whitespace() {
            consumed = index;
            break;
        }
        match (in_quote, c) {
            (false, '"') => in_quote = true,
            (true, '"') => in_quote = false,
            (true, '\\') => match chars.next() {
                Some((next_index, escaped @ ('"' | '\\'))) => {
                    token.push(escaped);
                    consumed = next_index + escaped.len_utf8();
                }
                Some((next_index, other)) => {
                    token.push('\\');
                    token.push(other);
                    consumed = next_index + other.len_utf8();
                }
                None => token.push('\\'),
            },
            _ => token.push(c),
        }
    }
    (token, consumed)
}

fn interpret_token(token: String, negated: bool, started_quote: bool) -> ParsedToken {
    if started_quote {
        return text_clause(negated, &token, true);
    }
    let text = token.trim();
    let Some((key, raw_value)) = token.split_once(':') else {
        return text_clause(negated, text, false);
    };
    let value = raw_value.trim();
    match key.to_ascii_lowercase().as_str() {
        "tag" => value_clause(
            value.strip_prefix('#').unwrap_or(value).trim(),
            negated,
            "tag",
            SearchTerm::Tag,
        ),
        "path" => value_clause(value, negated, "path", SearchTerm::Path),
        "file" => value_clause(value, negated, "file", SearchTerm::File),
        "in" => scope_outcome(value, negated),
        "has" => has_outcome(value, negated),
        "is" => is_outcome(value, negated),
        "prop" => value_clause(value, negated, "prop", SearchTerm::Prop),
        _ => text_clause(negated, text, false),
    }
}

fn text_clause(negated: bool, text: &str, phrase: bool) -> ParsedToken {
    if text.is_empty() {
        return ParsedToken::Ignore;
    }
    ParsedToken::Clause(SearchClause {
        negated,
        term: SearchTerm::Text {
            text: text.to_owned(),
            phrase,
        },
    })
}

fn value_clause(
    value: &str,
    negated: bool,
    label: &str,
    make_term: fn(String) -> SearchTerm,
) -> ParsedToken {
    if value.is_empty() {
        return ParsedToken::Warning(format!("ignored empty {label}: filter"));
    }
    ParsedToken::Clause(SearchClause {
        negated,
        term: make_term(value.to_owned()),
    })
}

fn scope_outcome(value: &str, negated: bool) -> ParsedToken {
    if negated {
        return ParsedToken::Warning("negating in: is not supported".to_owned());
    }
    match value.to_ascii_lowercase().as_str() {
        "title" => ParsedToken::Scope(SearchScope::Title),
        "body" => ParsedToken::Scope(SearchScope::Body),
        _ => ParsedToken::Warning(format!("unsupported in: scope `{value}`")),
    }
}

fn has_outcome(value: &str, negated: bool) -> ParsedToken {
    if value.eq_ignore_ascii_case("link") || value.eq_ignore_ascii_case("links") {
        ParsedToken::Clause(SearchClause {
            negated,
            term: SearchTerm::HasLink,
        })
    } else {
        ParsedToken::Warning(format!("unsupported has: filter `{value}`"))
    }
}

fn is_outcome(value: &str, negated: bool) -> ParsedToken {
    if value.eq_ignore_ascii_case("orphan") {
        ParsedToken::Clause(SearchClause {
            negated,
            term: SearchTerm::IsOrphan,
        })
    } else {
        ParsedToken::Warning(format!("unsupported is: filter `{value}`"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operators_quotes_and_negation_parse() {
        let query = SearchQuery::parse(
            "\"exact phrase\" plain -tag:work path:docs/a file:note.md in:body has:link is:orphan prop:status",
        );
        assert_eq!(query.scope(), SearchScope::Body);
        assert_eq!(query.clauses().len(), 8);
        assert_eq!(
            query.clauses()[0],
            SearchClause {
                negated: false,
                term: SearchTerm::Text {
                    text: "exact phrase".to_owned(),
                    phrase: true,
                },
            }
        );
        assert!(
            query
                .clauses()
                .iter()
                .any(|c| c.negated && c.term == SearchTerm::Tag("work".to_owned()))
        );
        assert!(query.warnings().is_empty());
    }

    #[test]
    fn malformed_queries_are_tolerant() {
        let query = SearchQuery::parse("tag: has:nope is:maybe in:sideways -in:body \"open phrase");
        assert!(!query.warnings().is_empty());
        assert_eq!(query.clauses().len(), 1);
        assert_eq!(query.scope(), SearchScope::Both);
        assert!(SearchQuery::parse("").is_empty());
        assert!(SearchQuery::parse("- \"\" -in:title").is_empty());
    }

    #[test]
    fn quoted_escapes_preserve_unknown_backslashes_and_spaces() {
        let query = SearchQuery::parse(r#""C:\temp" "cat " " ""#);
        let texts: Vec<&str> = query
            .clauses()
            .iter()
            .filter_map(|clause| match &clause.term {
                SearchTerm::Text { text, phrase } if *phrase => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, [r"C:\temp", "cat ", " "]);
    }
}
