//! Shared test intent and symbol classification for both query backends.
use crate::{SymbolHit, context::test_select, store::is_test_rel_path};

pub(crate) fn wants_tests(query: &str) -> bool {
    query.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(
            word.to_ascii_lowercase().as_str(),
            "test" | "tests" | "spec" | "specs" | "fixture" | "fixtures" | "mock" | "mocks"
        ) || word.ends_with("Test")
            || word.ends_with("Tests")
    })
}

pub(crate) fn test_parts(path: &str, name: &str, signature: &str) -> bool {
    is_test_rel_path(path)
        || name
            .split([':', '.'])
            .any(|part| matches!(part, "test" | "tests") || part.starts_with("test_"))
        || (signature.contains(['#', '@'])
            && (signature.contains("#[cfg(test)]") || test_select::test_attribute(signature)))
}
pub(crate) fn is_test_symbol(s: &SymbolHit) -> bool {
    (s.kind == "line" && s.id.starts_with("test-line:"))
        || test_parts(&s.rel_path, &s.qualified_name, &s.signature)
}
