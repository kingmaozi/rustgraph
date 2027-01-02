//! Shared query expansion for SQLite and resident snapshots.
use crate::store::IdentifierTokens;
use std::collections::HashMap;

pub(crate) fn doc(lines: &[&str], line: u32) -> String {
    let mut comments = Vec::new();
    for line in lines
        .iter()
        .take(line.saturating_sub(1) as usize)
        .rev()
        .take(12)
    {
        let text = line.trim();
        if text.starts_with("#[") {
            continue;
        }
        if !text.starts_with("//")
            && !text.starts_with('*')
            && !text.starts_with("/**")
            && !text.starts_with("# ")
        {
            break;
        }
        comments.push(text.trim_matches(['/', '*', '#', ' ']));
    }
    comments.reverse();
    comments
        .join(" ")
        .chars()
        .take(512)
        .collect::<String>()
        .to_lowercase()
}

pub(crate) struct Terms(Vec<String>, bool);
impl Terms {
    pub(crate) fn new(q: &str, exact: bool, empty: bool) -> Option<Self> {
        // A single ASCII identifier (no whitespace, no path separator)
        // resolves via the exact/prefix/FTS/token paths only. Running
        // the Terms scan for it would scan every symbol and doc on a
        // miss, so composite/infix/cross-field recall through Terms is
        // traded away here; non-ASCII, whitespace and path queries keep
        // the scan below.
        if q.is_ascii() && !q.contains(char::is_whitespace) && !q.contains(['/', '\\']) {
            return None;
        }
        if exact
            || (q.bytes().any(|b| b.is_ascii_digit()) && !q.contains(char::is_whitespace))
            || q.contains('.') && !q.contains(['/', ' ', '\\'])
        {
            return None;
        }
        let words: Vec<_> = IdentifierTokens::new(&[q])
            .parts()
            .iter()
            .map(|w| w.to_lowercase())
            .filter(|w| {
                !matches!(
                    w.as_str(),
                    "fn" | "pub"
                        | "the"
                        | "and"
                        | "for"
                        | "from"
                        | "with"
                        | "where"
                        | "how"
                        | "to"
                        | "in"
                        | "of"
                        | "is"
                        | "find"
                        | "fix"
                        | "src"
                        | "rs"
                        | "ts"
                        | "js"
                        | "py"
                        | "请问"
                        | "如何"
                        | "查找"
                        | "修复"
                        | "问题"
                )
            })
            .take(12)
            .collect();
        let partial = q.contains(char::is_whitespace) || q.contains(['/', '\\']);
        (!words.is_empty()
            && (empty || words.len() > 1 || q.contains(char::is_whitespace) || !q.is_ascii()))
        .then_some(Self(words, partial))
    }
    // No unseen candidate can exceed a match on every token in its name.
    pub(crate) fn can_improve<K>(&self, scores: &HashMap<K, f64>, limit: usize) -> bool {
        let ceiling = 50.0 + self.0.len() as f64 * 4.25;
        scores.len() < limit
            || scores
                .values()
                .filter(|&&v| v > ceiling)
                .take(limit)
                .count()
                < limit
    }
    pub(crate) fn score(&self, fields: [&str; 5]) -> Option<f64> {
        let mut weights = [0u8; 12];
        for (field, weight) in fields.into_iter().zip([8, 6, 4, 2, 1]) {
            if field.is_empty() {
                continue;
            }
            let lower = field.to_lowercase();
            for (i, t) in self.0.iter().enumerate() {
                if weights[i] == 0 && lower.contains(t) {
                    weights[i] = weight;
                }
            }
        }
        let count = weights.iter().filter(|&&n| n > 0).count();
        let weight = weights.into_iter().sum::<u8>();
        (count > 0 && (self.1 || count == self.0.len()))
            .then_some(50. + (count * 4) as f64 + f64::from(weight) / 32.)
    }
}

pub(crate) fn ranked<S: Ord, K: Eq + std::hash::Hash>(
    scores: HashMap<K, f64>,
    id: impl Fn(&K) -> S,
) -> Vec<(K, f64)> {
    let mut rows: Vec<_> = scores.into_iter().collect();
    rows.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| id(&a.0).cmp(&id(&b.0))));
    rows
}

fn has_camel_boundary(q: &str) -> bool {
    let bytes = q.as_bytes();
    for i in 1..bytes.len() {
        let prev = bytes[i - 1];
        let cur = bytes[i];
        let next_is_lower = bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase);
        if cur.is_ascii_uppercase()
            && (prev.is_ascii_lowercase() || (prev.is_ascii_uppercase() && next_is_lower))
        {
            return true;
        }
    }
    false
}

/// Extracts all identifier subtokens for a single compound ASCII query
/// (containing `_`, `::`, or a CamelCase boundary) with no whitespace or path
/// separators. All valid subtokens are preserved (including stopwords such as
/// `"for"`) so missing terms immediately terminate index intersections.
pub(crate) fn compound_ascii_subtokens(q: &str) -> Option<Vec<String>> {
    if q.is_empty() || !q.is_ascii() || q.contains(char::is_whitespace) || q.contains(['/', '\\']) {
        return None;
    }
    if !(q.contains('_') || q.contains("::") || has_camel_boundary(q)) {
        return None;
    }
    let parts: Vec<String> = crate::store::split_identifier_tokens(q)
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    (parts.len() >= 2).then_some(parts)
}

fn lexeme_prefix_matches(field: &str, term_lower: &str) -> bool {
    if field.is_empty() {
        return false;
    }
    let term_bytes = term_lower.as_bytes();
    let term_is_ascii = term_lower.is_ascii();
    field
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .any(|w| {
            if term_is_ascii && w.is_ascii() {
                w.len() >= term_bytes.len()
                    && w.as_bytes()
                        .get(..term_bytes.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(term_bytes))
            } else {
                w.to_lowercase().starts_with(term_lower)
            }
        })
}

fn field_matches_subtoken(field: &str, subtoken: &str, allow_id_tokens: bool) -> bool {
    if field.is_empty() {
        return false;
    }
    if lexeme_prefix_matches(field, subtoken) {
        return true;
    }
    allow_id_tokens
        && IdentifierTokens::new(&[field])
            .parts()
            .iter()
            .any(|part| part.eq_ignore_ascii_case(subtoken))
}

/// Guards SQLite FTS5 (`unicode61`, which strips diacritics by default)
/// against returning candidates that Resident CSR rejects because CSR only
/// lowercases without stripping diacritics.
pub(crate) fn fts_fields_match_query(query: &str, fields: [&str; 4]) -> bool {
    if fields.iter().all(|f| f.is_ascii()) {
        return true;
    }
    let terms: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|s| s.len() >= 2)
        .map(str::to_lowercase)
        .collect();
    if terms.is_empty() {
        return false;
    }
    let require_all = query.contains('.');
    let matches = |term: &str| fields.iter().any(|f| lexeme_prefix_matches(f, term));
    if require_all {
        terms.iter().all(|t| matches(t))
    } else {
        terms.iter().any(|t| matches(t))
    }
}

/// Guards SQLite `cg_symbols_fts_tokens` (`unicode61`) against returning
/// diacritic-stripped candidates that Resident CSR `by_token` (ASCII fold
/// only, keeping diacritics) does not match.
pub(crate) fn token_fields_match_terms(terms: &[&str], all: bool, fields: [&str; 3]) -> bool {
    if fields.iter().all(|f| f.is_ascii()) {
        return true;
    }
    let sym_fields: &[&str] = if fields[0] == fields[1] {
        &fields[..1]
    } else {
        &fields[..2]
    };
    let name_tokens = IdentifierTokens::new(sym_fields);
    let path_tokens = (!fields[2].is_empty()).then(|| IdentifierTokens::new(&[fields[2]]));
    let matches = |term: &str| {
        name_tokens
            .parts()
            .iter()
            .any(|p| p.eq_ignore_ascii_case(term))
            || path_tokens
                .as_ref()
                .is_some_and(|pt| pt.parts().iter().any(|p| p.eq_ignore_ascii_case(term)))
    };
    if all {
        terms.iter().all(|t| matches(t))
    } else {
        terms.iter().any(|t| matches(t))
    }
}

/// Deterministic score in `(2.0, 9.0]` (strictly below exact, heritage,
/// prefix, token AND/OR, and `sql_table` bands) shared by SQLite and resident
/// snapshot compound fallback paths. Returns `None` if any subtoken fails
/// strict non-diacritic-stripping matching across all four indexed fields.
pub(crate) fn compound_score(
    subtokens: &[String],
    name: &str,
    qualified_name: &str,
    rel_path: &str,
    signature: &str,
    has_fts_tokens: bool,
) -> Option<f64> {
    let mut weight_sum: u32 = 0;
    let fields = [
        (name, 8u32, has_fts_tokens),
        (qualified_name, 6u32, has_fts_tokens),
        (rel_path, 4u32, has_fts_tokens),
        (signature, 2u32, false),
    ];
    for t in subtokens {
        let mut matched_weight = None;
        for (field, weight, allow_id_tokens) in fields {
            if field_matches_subtoken(field, t, allow_id_tokens) {
                matched_weight = Some(weight);
                break;
            }
        }
        weight_sum += matched_weight?;
    }
    let max_weight = (subtokens.len() as u32).saturating_mul(8).max(1);
    Some(2.0 + 7.0 * (f64::from(weight_sum) / f64::from(max_weight)))
}
