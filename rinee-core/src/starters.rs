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
            let doc = crate::parse(text);
            let targets = crate::refs::targets(&doc);
            // `@` inside math names a symbol, not a label.
            let mut display = false;
            let mut refs: Vec<&str> = Vec::new();
            for line in text.lines() {
                if line.starts_with("$$") {
                    display = !display;
                    continue;
                }
                let at = line.as_ptr() as usize - text.as_ptr() as usize;
                for (i, _) in line.match_indices('@') {
                    let inline = line[..i].replace("\\$", "").matches('$').count() % 2 == 1;
                    if !display && !inline {
                        refs.push(&text[at + i + 1..]);
                    }
                }
            }
            assert!(!refs.is_empty(), "{name} shows no references");
            for r in refs {
                let label: String = r.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                assert!(targets.contains_key(&label), "{name}: @{label} points nowhere");
            }
        }
        assert_eq!(starter("nope"), None);
    }
}
