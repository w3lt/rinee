//! Documents to start from: File > New from Template.

/// Each starter's name, as the menu id uses it, and its text.
const STARTERS: &[(&str, &str)] = &[
    ("report", include_str!("starters/report.md")),
    ("proposal", include_str!("starters/proposal.md")),
    ("math", include_str!("starters/math.md")),
];

/// The names, in the menu's order.
pub fn names() -> impl Iterator<Item = &'static str> {
    STARTERS.iter().map(|(n, _)| *n)
}

/// The text of starter `name`.
pub fn starter(name: &str) -> Option<&'static str> {
    STARTERS.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reference_resolves() {
        for name in names() {
            let text = starter(name).unwrap();
            let doc = crate::parse(text);
            let targets = crate::refs::targets(&doc);
            let refs: Vec<&str> = text.match_indices('@').map(|(i, _)| &text[i + 1..]).collect();
            assert!(!refs.is_empty(), "{name} shows no references");
            for r in refs {
                let label: String = r.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                assert!(targets.contains_key(&label), "{name}: @{label} points nowhere");
            }
        }
        assert_eq!(starter("nope"), None);
    }
}
