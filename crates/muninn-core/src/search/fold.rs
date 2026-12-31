//! Pure-std case and diacritic folding with source-offset mapping.
//!
//! Search v2 needs two things the existing lowercase helpers do not give it:
//! matching that ignores common Latin diacritics (`cafe` finds `café`), and a
//! way to map a match in the folded text back to byte and character offsets in
//! the original text so snippets and highlights stay Unicode-safe. No extra
//! dependency is needed for either: the fold table covers common Latin
//! precomposed accents, combining marks are dropped, and every folded
//! character remembers the source character that produced it.

/// The case- and diacritic-folded form of `text`.
pub(crate) fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_folded_char(c, &mut out);
    }
    out
}

/// Append the folded form of `c` to `out`, returning how many folded
/// characters were appended.
pub(crate) fn push_folded_char(c: char, out: &mut String) -> usize {
    let mut added = 0usize;
    for lower in c.to_lowercase() {
        if is_combining_mark(lower) {
            continue;
        }
        // Keep final and non-final Greek sigma identical.
        if lower == 'ς' {
            out.push('σ');
            added += 1;
            continue;
        }
        if let Some(replacement) = latin_fold(lower) {
            out.push_str(replacement);
            added += replacement.chars().count();
        } else {
            out.push(lower);
            added += 1;
        }
    }
    added
}

fn is_combining_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

fn latin_fold(c: char) -> Option<&'static str> {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ȁ' | 'ȃ' | 'ȧ' | 'ạ' | 'ả'
        | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' => {
            Some("a")
        }
        'æ' => Some("ae"),
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' | 'ƈ' => Some("c"),
        'ď' | 'đ' | 'ð' => Some("d"),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ȅ' | 'ȇ' | 'ȩ' | 'ẹ' | 'ẻ' | 'ẽ'
        | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' => Some("e"),
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => Some("g"),
        'ĥ' | 'ħ' => Some("h"),
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' | 'ȉ' | 'ȋ' | 'ỉ' | 'ị' => {
            Some("i")
        }
        'ĵ' => Some("j"),
        'ķ' | 'ƙ' => Some("k"),
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => Some("l"),
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' => Some("n"),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ȍ' | 'ȏ' | 'ȫ' | 'ȭ' | 'ȯ' | 'ȱ'
        | 'ọ' | 'ỏ' | 'ơ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => Some("o"),
        'œ' => Some("oe"),
        'ŕ' | 'ŗ' | 'ř' | 'ȑ' | 'ȓ' => Some("r"),
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' | 'ſ' => Some("s"),
        'ß' => Some("ss"),
        'ţ' | 'ť' | 'ŧ' | 'ț' => Some("t"),
        'þ' => Some("th"),
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ǔ' | 'ȕ' | 'ȗ' | 'ụ' | 'ủ'
        | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' => Some("u"),
        'ŵ' => Some("w"),
        'ý' | 'ÿ' | 'ŷ' | 'ȳ' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => Some("y"),
        'ź' | 'ż' | 'ž' | 'ẑ' | 'ẓ' | 'ẕ' => Some("z"),
        'ĳ' => Some("ij"),
        'ǆ' => Some("dz"),
        'ǉ' => Some("lj"),
        'ǌ' => Some("nj"),
        'ﬀ' => Some("ff"),
        'ﬁ' => Some("fi"),
        'ﬂ' => Some("fl"),
        'ﬃ' => Some("ffi"),
        'ﬄ' => Some("ffl"),
        'ﬅ' | 'ﬆ' => Some("st"),
        _ => None,
    }
}

/// Folded text plus a map from every folded character to its source character
/// and byte offset. Built once per field and searched with
/// [`FoldedText::find_all_folded`].
#[derive(Clone, Debug)]
pub(crate) struct FoldedText {
    /// The folded text that substring searches run over.
    pub(crate) text: String,
    /// Original character index for each folded character.
    orig_char_for_folded: Vec<usize>,
    /// Original byte offset for each original character, plus the end offset.
    orig_char_bytes: Vec<usize>,
    /// Whether each original character is a combining mark dropped by folding.
    orig_is_mark: Vec<bool>,
}

/// A match in folded text mapped back to the original text's offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FoldedRange {
    /// Inclusive byte start in the original text.
    pub(crate) byte_start: usize,
    /// Exclusive byte end in the original text.
    pub(crate) byte_end: usize,
    /// Inclusive character start in the original text.
    pub(crate) char_start: usize,
    /// Exclusive character end in the original text.
    pub(crate) char_end: usize,
}

impl FoldedText {
    /// Fold `text`, keeping the mapping back to its original offsets.
    pub(crate) fn new(text: &str) -> Self {
        let mut folded = String::with_capacity(text.len());
        let mut orig_char_for_folded = Vec::with_capacity(text.len());
        let mut orig_char_bytes = Vec::new();
        let mut orig_is_mark = Vec::new();
        for (index, (byte, ch)) in text.char_indices().enumerate() {
            orig_char_bytes.push(byte);
            orig_is_mark.push(is_combining_mark(ch));
            let added = push_folded_char(ch, &mut folded);
            for _ in 0..added {
                orig_char_for_folded.push(index);
            }
        }
        orig_char_bytes.push(text.len());
        Self {
            text: folded,
            orig_char_for_folded,
            orig_char_bytes,
            orig_is_mark,
        }
    }

    /// Every occurrence of already-folded `needle`, in order, up to `limit`.
    pub(crate) fn find_all_folded(&self, needle: &str, limit: usize) -> Vec<FoldedRange> {
        if needle.is_empty() || limit == 0 || self.text.is_empty() {
            return Vec::new();
        }
        let mut ranges = Vec::new();
        let mut from = 0usize;
        while ranges.len() < limit && from <= self.text.len() {
            let Some(found) = self.text.get(from..).and_then(|rest| rest.find(needle)) else {
                break;
            };
            let start = from + found;
            let end = start + needle.len();
            if let Some(range) = self.range_for_folded_bytes(start, end) {
                ranges.push(range);
            }
            let step = self.text[start..].chars().next().map_or(1, char::len_utf8);
            from = start + step;
        }
        ranges
    }

    fn range_for_folded_bytes(&self, start: usize, end: usize) -> Option<FoldedRange> {
        if start >= end || end > self.text.len() {
            return None;
        }
        let first = self.text.get(..start)?.chars().count();
        let last = self.text.get(..end)?.chars().count();
        if first >= last {
            return None;
        }
        let orig_char_start = *self.orig_char_for_folded.get(first)?;
        let mut orig_char_end = *self.orig_char_for_folded.get(last - 1)? + 1;
        while self
            .orig_is_mark
            .get(orig_char_end)
            .copied()
            .unwrap_or(false)
        {
            orig_char_end += 1;
        }
        let byte_start = *self.orig_char_bytes.get(orig_char_start)?;
        let byte_end = *self.orig_char_bytes.get(orig_char_end)?;
        Some(FoldedRange {
            byte_start,
            byte_end,
            char_start: orig_char_start,
            char_end: orig_char_end,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_includes_trailing_combining_marks() {
        let folded = FoldedText::new("cafe\u{301}");
        let ranges = folded.find_all_folded("cafe", 1);
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].byte_start, 0);
        assert_eq!(ranges[0].byte_end, "cafe\u{301}".len());
        assert_eq!(ranges[0].char_start, 0);
        assert_eq!(ranges[0].char_end, 5);
    }
}
