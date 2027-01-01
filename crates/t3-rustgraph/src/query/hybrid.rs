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
