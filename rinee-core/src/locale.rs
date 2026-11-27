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
    pub bibliography: &'static str,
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
            bibliography: "Bibliography",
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
            bibliography: "المراجع",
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
            bibliography: "Bibliografie",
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
            bibliography: "Bibliografi",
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
            bibliography: "Bibliografie",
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
            bibliography: "Bibliografía",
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
            bibliography: "Viitteet",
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
            bibliography: "Bibliographie",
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
            bibliography: "Bibliografia",
            abstract_: "Sommario",
        },
    ),
    (
        "ja",
        Words {
            figure: "図",
            table: "表",
            equation: "式",
            heading: "節",
            outline: "目次",
            bibliography: "参考文献",
            abstract_: "概要",
        },
    ),
    (
        "ko",
        Words {
            figure: "그림",
            table: "표",
            equation: "Equation",
            heading: "Section",
            outline: "차 례",
            bibliography: "참고 문헌",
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
            bibliography: "Bibliografi",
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
            bibliography: "Bibliografie",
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
            bibliography: "Piśmiennictwo",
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
            bibliography: "Bibliografia",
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
            bibliography: "Библиография",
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
            bibliography: "Referenser",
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
            bibliography: "Kaynakça",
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
            bibliography: "Бібліографія",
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
            bibliography: "Tài liệu tham khảo",
            abstract_: "Tóm tắt",
        },
    ),
    (
        "zh",
        Words {
            figure: "图",
            table: "表",
            equation: "式",
            heading: "小节",
            outline: "目录",
            bibliography: "参考文献",
            abstract_: "摘要",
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
        assert_eq!(words("de").bibliography, "Bibliografie");
    }
}
