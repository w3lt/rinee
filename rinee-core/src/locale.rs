//! The words numbered things are called by, in the document's language,
//! so the editor and HTML export read as the PDF does. Taken from Typst's
//! own translations; a language not listed falls back to English.

/// What figures, tables, equations, sections and the table of contents
/// are called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Words {
    pub figure: &'static str,
    pub table: &'static str,
    pub equation: &'static str,
    pub heading: &'static str,
    pub outline: &'static str,
}

const WORDS: &[(&str, Words)] = &[
    ("en", Words { figure: "Figure", table: "Table", equation: "Equation", heading: "Section", outline: "Contents" }),
    (
        "ar",
        Words {
            figure: "شكل", table: "جدول", equation: "معادلة", heading: "الفصل", outline: "المحتويات"
        },
    ),
    ("cs", Words { figure: "Obrázek", table: "Tabulka", equation: "Rovnice", heading: "Kapitola", outline: "Obsah" }),
    ("da", Words { figure: "Figur", table: "Tabel", equation: "Ligning", heading: "Afsnit", outline: "Indhold" }),
    (
        "de",
        Words {
            figure: "Abbildung",
            table: "Tabelle",
            equation: "Gleichung",
            heading: "Abschnitt",
            outline: "Inhaltsverzeichnis",
        },
    ),
    ("es", Words { figure: "Figura", table: "Tabla", equation: "Ecuación", heading: "Sección", outline: "Índice" }),
    ("fi", Words { figure: "Kuva", table: "Taulukko", equation: "Yhtälö", heading: "Osio", outline: "Sisällys" }),
    (
        "fr",
        Words {
            figure: "Fig.",
            table: "Tableau",
            equation: "Équation",
            heading: "Chapitre",
            outline: "Table des matières",
        },
    ),
    ("it", Words { figure: "Figura", table: "Tabella", equation: "Equazione", heading: "Sezione", outline: "Indice" }),
    ("ja", Words { figure: "図", table: "表", equation: "式", heading: "節", outline: "目次" }),
    ("ko", Words { figure: "그림", table: "표", equation: "Equation", heading: "Section", outline: "차 례" }),
    ("nb", Words { figure: "Figur", table: "Tabell", equation: "Ligning", heading: "Kapittel", outline: "Innhold" }),
    (
        "nl",
        Words {
            figure: "Figuur",
            table: "Tabel",
            equation: "Vergelijking",
            heading: "Hoofdstuk",
            outline: "Inhoudsopgave",
        },
    ),
    (
        "pl",
        Words {
            figure: "Rysunek", table: "Tabela", equation: "Równanie", heading: "Rozdział", outline: "Spis treści"
        },
    ),
    ("pt", Words { figure: "Figura", table: "Tabela", equation: "Equação", heading: "Seção", outline: "Sumário" }),
    (
        "ru",
        Words {
            figure: "Рис.", table: "Таблица", equation: "Уравнение", heading: "Раздел", outline: "Содержание"
        },
    ),
    ("sv", Words { figure: "Figur", table: "Tabell", equation: "Ekvation", heading: "Avsnitt", outline: "Innehåll" }),
    ("tr", Words { figure: "Şekil", table: "Tablo", equation: "Denklem", heading: "Bölüm", outline: "İçindekiler" }),
    (
        "uk",
        Words {
            figure: "Рисунок", table: "Таблиця", equation: "Рівняння", heading: "Розділ", outline: "Зміст"
        },
    ),
    (
        "vi",
        Words {
            figure: "Hình", table: "Bảng", equation: "Phương trình", heading: "Phần", outline: "Mục lục"
        },
    ),
    ("zh", Words { figure: "图", table: "表", equation: "式", heading: "小节", outline: "目录" }),
];

impl Default for Words {
    /// English.
    fn default() -> Self {
        WORDS[0].1
    }
}

/// The words for `lang`, a language code such as `de` or `pt-BR`, as the
/// front matter gives it.
pub fn words(lang: &str) -> Words {
    let code = lang.trim().split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    WORDS.iter().find(|(l, _)| *l == code).map_or(WORDS[0].1, |(_, w)| *w)
}

/// The document's words, from its front matter's `lang`.
pub fn of(doc: &crate::ast::Document) -> Words {
    words(doc.front_matter.as_ref().and_then(|f| f.get("lang")).unwrap_or("en"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_and_fallback() {
        assert_eq!(words("de").table, "Tabelle");
        assert_eq!(words(" DE ").heading, "Abschnitt");
        assert_eq!(words("pt-BR").figure, words("pt").figure);
        assert_eq!(words("xx"), words("en"));
        assert_eq!(words("en").outline, "Contents");
    }
}
