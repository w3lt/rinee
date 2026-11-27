//! Curly quotes for straight ones, as Typst sets them in the PDF, so the
//! other exports read the same. Ported from Typst's `smartquote` (MIT or
//! Apache-2.0, as rinee).

/// A language's opening and closing quotes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quotes {
    pub single: (&'static str, &'static str),
    pub double: (&'static str, &'static str),
}

impl Quotes {
    /// The quotes for the front matter's `lang`. As for the PDF, only a plain
    /// language code counts (`de`, not `de-CH`); anything else is English.
    pub fn for_lang(lang: &str) -> Self {
        let lang = lang.trim();
        let code = if lang.len() <= 3 && lang.chars().all(|c| c.is_ascii_alphabetic()) {
            lang.to_ascii_lowercase()
        } else {
            "en".to_owned()
        };
        let (so, sc, d_o, dc) = match code.as_str() {
            "cs" | "de" | "et" | "is" | "lt" | "lv" | "sk" | "sl" => ("‚", "‘", "„", "“"),
            "fr" => ("“", "”", "«\u{202F}", "\u{202F}»"),
            "gl" | "it" | "la" | "es" | "uk" => ("“", "”", "«", "»"),
            "bs" | "fi" | "sv" => ("’", "’", "”", "”"),
            "hu" | "pl" | "ro" => ("’", "’", "„", "”"),
            "no" | "nb" | "nn" => ("’", "’", "«", "»"),
            "ru" => ("„", "“", "«", "»"),
            "el" => ("‘", "’", "«", "»"),
            "he" => ("’", "’", "”", "”"),
            "hr" => ("‘", "’", "„", "”"),
            "bg" => ("’", "’", "„", "“"),
            "ar" => ("’", "‘", "«", "»"),
            // Other right-to-left languages.
            "dv" | "fa" | "ks" | "ps" | "sd" | "ug" | "ur" | "yi" => ("’", "‘", "”", "“"),
            _ => ("‘", "’", "“", "”"),
        };
        Self { single: (so, sc), double: (d_o, dc) }
    }
}

/// Replaces the quotes of a paragraph's text, given piece by piece. Start a
/// new one for each paragraph.
#[derive(Clone, Debug)]
pub struct Quoter {
    quotes: Quotes,
    /// The quotes open, innermost last: true for a double one.
    open: Vec<bool>,
    /// The character before the next piece.
    before: Option<char>,
}

impl Quoter {
    pub fn new(quotes: Quotes) -> Self {
        Self { quotes, open: Vec::new(), before: None }
    }

    /// `text` with its quotes curled.
    pub fn text(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '"' | '\'' => out.push_str(self.quote(c == '"')),
                _ => out.push(c),
            }
            self.before = Some(c);
        }
        out
    }

    /// Notes text that is set as it is (code), or an object such as a
    /// formula (`'\u{FFFC}'`), standing before what follows.
    pub fn skip(&mut self, last: Option<char>) {
        if last.is_some() {
            self.before = last;
        }
    }

    fn quote(&mut self, double: bool) -> &'static str {
        let opened = self.open.last().copied();
        let before = self.before.unwrap_or(' ');
        // After a number, a prime, unless closing a quote of this kind.
        if before.is_numeric() && opened != Some(double) {
            return if double { "″" } else { "′" };
        }
        // After a letter, a single quote is an apostrophe.
        if !double && opened != Some(false) && (before.is_alphabetic() || before == '\u{FFFC}') {
            return "’";
        }
        let (open, close) = if double { self.quotes.double } else { self.quotes.single };
        if opened == Some(double) && !before.is_whitespace() && !matches!(before, '(' | '{' | '[') {
            self.open.pop();
            return close;
        }
        self.open.push(double);
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curl(lang: &str, pieces: &[&str]) -> String {
        let mut q = Quoter::new(Quotes::for_lang(lang));
        pieces.iter().map(|p| q.text(p)).collect()
    }

    #[test]
    fn quotes_as_the_pdf_sets_them() {
        assert_eq!(curl("en", &["He said \"it's fine\" and 'ok'."]), "He said “it’s fine” and ‘ok’.");
        // Across pieces (formatting) of one paragraph.
        assert_eq!(curl("en", &["\"", "bold", "\" ('x')"]), "“bold” (‘x’)");
        assert_eq!(curl("en", &["5' 10\" tall, the '90s"]), "5′ 10″ tall, the ‘90s");
        assert_eq!(curl("de", &["\"Ja\", 'so'"]), "„Ja“, ‚so‘");
        assert_eq!(curl("fr", &["\"Oui\""]), "«\u{202F}Oui\u{202F}»");
        // Regions don't reach the PDF's language: English quotes.
        assert_eq!(curl("de-CH", &["\"Ja\""]), "“Ja”");
    }

    #[test]
    fn code_and_formulas_count_as_what_comes_before() {
        let mut q = Quoter::new(Quotes::for_lang("en"));
        q.skip(Some('\u{FFFC}'));
        assert_eq!(q.text("'s value"), "’s value");
    }
}
