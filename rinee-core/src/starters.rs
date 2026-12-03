//! Documents to start from: File > New from Template.

/// Each starter's name, as the menu id uses it, and its text.
const STARTERS: &[(&str, &str)] = &[
    ("report", include_str!("starters/report.rin")),
    ("proposal", include_str!("starters/proposal.rin")),
    ("math", include_str!("starters/math.rin")),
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
            let analysis = rinc::analyze(text);
            let doc = analysis.document();
            let targets = crate::refs::targets(&analysis);
            let mut refs = Vec::new();
            rinc::ast::each_inline(&doc.blocks, &mut |i| {
                if let rinc::ast::InlineKind::Ref(label) = &i.kind {
                    refs.push(label.clone());
                }
            });
            assert!(!refs.is_empty(), "{name} shows no references");
            for label in refs {
                assert!(targets.contains_key(&label), "{name}: @ref({label}) points nowhere");
            }
        }
        assert_eq!(starter("nope"), None);
    }
}
