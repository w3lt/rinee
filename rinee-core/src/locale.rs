//! The words numbered things are called by, in the document's language,
//! so the editor reads as the PDF does. Taken from Typst's own
//! translations; a language not listed falls back to English.

/// What figures, tables, equations, sections and the table of contents
/// are called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Words {
    pub figure: &'static str,
    pub table: &'static str,
    pub equation: &'static str,
    pub heading: &'static str,
    pub outline: &'static str,
    /// The heading over the front matter's `abstract`.
    pub abstract_: &'static str,
}

const WORDS: &[(&str, Words)] = &[
    (
        "en",
        Words {
            figure: "Figure",
            table: "Table",
            equation: "Equation",
            heading: "Section",
            outline: "Contents",
            abstract_: "Abstract",
        },
    ),
    (
        "ar",
        Words {
            figure: "شكل",
            table: "جدول",
            equation: "معادلة",
            heading: "الفصل",
            outline: "المحتويات",
            abstract_: "ملخص",
        },
    ),
    (
        "cs",
        Words {
            figure: "Obrázek",
            table: "Tabulka",
            equation: "Rovnice",
            heading: "Kapitola",
            outline: "Obsah",
            abstract_: "Abstrakt",
        },
    ),
    (
        "da",
        Words {
            figure: "Figur",
            table: "Tabel",
            equation: "Ligning",
            heading: "Afsnit",
            outline: "Indhold",
            abstract_: "Resumé",
        },
    ),
    (
        "de",
        Words {
            figure: "Abbildung",
            table: "Tabelle",
            equation: "Gleichung",
            heading: "Abschnitt",
            outline: "Inhaltsverzeichnis",
            abstract_: "Zusammenfassung",
        },
    ),
    (
        "es",
        Words {
            figure: "Figura",
            table: "Tabla",
            equation: "Ecuación",
            heading: "Sección",
            outline: "Índice",
            abstract_: "Resumen",
        },
    ),
    (
        "fi",
        Words {
            figure: "Kuva",
            table: "Taulukko",
            equation: "Yhtälö",
            heading: "Osio",
            outline: "Sisällys",
            abstract_: "Tiivistelmä",
        },
    ),
    (
        "fr",
        Words {
            figure: "Fig.",
            table: "Tableau",
            equation: "Équation",
            heading: "Chapitre",
            outline: "Table des matières",
            abstract_: "Résumé",
        },
    ),
    (
        "it",
        Words {
            figure: "Figura",
            table: "Tabella",
            equation: "Equazione",
            heading: "Sezione",
            outline: "Indice",
            abstract_: "Sommario",
        },
    ),
    ("ja", Words { figure: "図", table: "表", equation: "式", heading: "節", outline: "目次", abstract_: "概要" }),
    (
        "ko",
        Words {
            figure: "그림",
            table: "표",
            equation: "Equation",
            heading: "Section",
            outline: "차 례",
            abstract_: "概要",
        },
    ),
    (
        "nb",
        Words {
            figure: "Figur",
            table: "Tabell",
            equation: "Ligning",
            heading: "Kapittel",
            outline: "Innhold",
            abstract_: "Sammendrag",
        },
    ),
    (
        "nl",
        Words {
            figure: "Figuur",
            table: "Tabel",
            equation: "Vergelijking",
            heading: "Hoofdstuk",
            outline: "Inhoudsopgave",
            abstract_: "Samenvatting",
        },
    ),
    (
        "pl",
        Words {
            figure: "Rysunek",
            table: "Tabela",
            equation: "Równanie",
            heading: "Rozdział",
            outline: "Spis treści",
            abstract_: "Streszczenie",
        },
    ),
    (
        "pt",
        Words {
            figure: "Figura",
            table: "Tabela",
            equation: "Equação",
            heading: "Seção",
            outline: "Sumário",
            abstract_: "Resumo",
        },
    ),
    (
        "ru",
        Words {
            figure: "Рис.",
            table: "Таблица",
            equation: "Уравнение",
            heading: "Раздел",
            outline: "Содержание",
            abstract_: "Аннотация",
        },
    ),
    (
        "sv",
        Words {
            figure: "Figur",
            table: "Tabell",
            equation: "Ekvation",
            heading: "Avsnitt",
            outline: "Innehåll",
            abstract_: "Sammanfattning",
        },
    ),
    (
        "tr",
        Words {
            figure: "Şekil",
            table: "Tablo",
            equation: "Denklem",
            heading: "Bölüm",
            outline: "İçindekiler",
            abstract_: "Özet",
        },
    ),
    (
        "uk",
        Words {
            figure: "Рисунок",
            table: "Таблиця",
            equation: "Рівняння",
            heading: "Розділ",
            outline: "Зміст",
            abstract_: "Анотація",
        },
    ),
    (
        "vi",
        Words {
            figure: "Hình",
            table: "Bảng",
            equation: "Phương trình",
            heading: "Phần",
            outline: "Mục lục",
            abstract_: "Tóm tắt",
        },
    ),
    (
        "zh",
        Words {
            figure: "图", table: "表", equation: "式", heading: "小节", outline: "目录", abstract_: "摘要"
        },
    ),
];

impl Default for Words {
    /// English.
    fn default() -> Self {
        WORDS[0].1
    }
}

/// The words for `lang`, a language code such as `de` or `pt-BR`, as the
/// front matter gives it; English for a language rinee has none for.
/// What a container is called when it has no title of its own.
pub fn container_name(kind: rinc::ast::ContainerKind) -> &'static str {
    use rinc::ast::ContainerKind::*;
    match kind {
        Note => "Note",
        Tip => "Tip",
        Warning => "Warning",
        Important => "Important",
        Caution => "Caution",
        Details => "Details",
        Theorem => "Theorem",
        Lemma => "Lemma",
        Definition => "Definition",
        Proof => "Proof",
        Example => "Example",
    }
}

pub fn words(lang: &str) -> Words {
    let code = language(lang);
    WORDS.iter().find(|(l, _)| *l == code).map_or(WORDS[0].1, |(_, w)| *w)
}

/// Whether rinee has words for `lang`.
pub fn knows(lang: &str) -> bool {
    let code = language(lang);
    WORDS.iter().any(|(l, _)| *l == code)
}

/// The language of a tag: `pt` of `pt-BR`.
fn language(tag: &str) -> String {
    tag.trim().split(['-', '_']).next().unwrap_or("").to_ascii_lowercase()
}

/// The document's words, from its front matter's `lang`.
pub fn of(doc: &rinc::ast::Document) -> Words {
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
