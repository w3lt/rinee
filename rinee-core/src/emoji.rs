//! Emoji by their `:shortcode:`, as GitHub and Typora name them.

/// The emoji whose shortcodes hold `typed` (without colons), best first:
/// those starting with it, then those containing it, shorter first; at
/// most `MOST`, as (emoji, `:shortcode:`).
pub fn suggestions(typed: &str) -> Vec<(String, String)> {
    const MOST: usize = 12;
    let typed = typed.to_ascii_lowercase();
    let mut found: Vec<(u8, usize, &str, &str)> = emojis::iter()
        .flat_map(|e| e.shortcodes().map(move |code| (e.as_str(), code)))
        .filter_map(|(emoji, code)| {
            let tier = if code.starts_with(&typed) {
                0
            } else if code.contains(&typed) {
                1
            } else {
                return None;
            };
            Some((tier, code.len(), code, emoji))
        })
        .collect();
    found.sort();
    found.into_iter().take(MOST).map(|(.., code, emoji)| (emoji.to_owned(), format!(":{code}:"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_emoji_by_shortcode() {
        let smile = suggestions("smile");
        assert_eq!(smile[0], ("😄".to_owned(), ":smile:".to_owned()));
        assert!(smile.iter().any(|(e, c)| e == "😸" && c == ":smile_cat:"), "{smile:?}");
        assert!(smile.len() <= 12);
        assert_eq!(suggestions("TADA")[0].0, "🎉");
        // Containing it, after those starting with it.
        let heart = suggestions("heart");
        let first_inner = heart.iter().position(|(_, c)| !c.starts_with(":heart")).unwrap_or(heart.len());
        assert!(heart[first_inner..].iter().all(|(_, c)| !c.starts_with(":heart")), "{heart:?}");
        assert!(suggestions("zzzzq").is_empty());
    }
}
