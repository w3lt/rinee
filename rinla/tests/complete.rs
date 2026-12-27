//! What `complete` offers at a caret (`‸` in each text), and what
//! accepting an item writes.

use rinla::{CaretError, Completion, Item, Kind, complete};

/// `src` without its `‸`, and where the `‸` was.
fn split(src: &str) -> (String, usize) {
    let caret = src.find('‸').expect("a caret");
    (src.replacen('‸', "", 1), caret)
}

fn completion(src: &str) -> Option<Completion> {
    let (text, caret) = split(src);
    complete(&rinc::analyze(text), caret).unwrap()
}

/// The labels offered at the `‸`; `None` where Rin has no place to complete.
fn offered(src: &str) -> Option<Vec<String>> {
    completion(src).map(|c| c.items.into_iter().map(|i| i.label).collect())
}

/// The text after accepting the item labeled `label`, the caret marked.
fn accept(src: &str, label: &str) -> String {
    let (text, _) = split(src);
    let c = completion(src).expect("a place to complete");
    let item: &Item = c.items.iter().find(|i| i.label == label).unwrap_or_else(|| panic!("{label} in {:?}", c.items));
    let mut out = text.clone();
    out.replace_range(c.range.clone(), &item.insert);
    out.insert(c.range.start + item.caret, '‸');
    out
}

#[test]
fn commands_where_a_word_starts_in_text() {
    assert_eq!(offered("See @‸").unwrap(), ["@ref", "@cite"]);
    assert_eq!(offered("See @c‸").unwrap(), ["@cite"]);
    assert_eq!(offered("# Title @r‸").unwrap(), ["@ref"]);
    // Not in a mail address, nor after `\@`.
    assert_eq!(offered("me@‸"), None);
    assert_eq!(offered("a \\@‸"), None);
    assert_eq!(offered("Just words‸"), None);
}

/// A link's destination is an address, and an image's path a string, not
/// text: no command there. A link's text is text.
#[test]
fn no_commands_in_a_link_destination_or_an_image_path() {
    assert_eq!(offered("[x](https://example.org/@ci‸)"), None);
    assert_eq!(offered("[x](img/@ci‸.png)"), None);
    assert_eq!(offered("@img(\"img/@ci‸.png\")"), None, "the editor offers files there");
    assert_eq!(offered("A chart:\n\n@img(\"ch‸)"), None);
    assert_eq!(offered("@img(\n  \"my pics/a‸"), None);
    assert_eq!(offered("> @img(\n> \"a b‸"), None);
    assert_eq!(offered("- @img(\"a b‸"), None);
    assert_eq!(offered("@img(\"a.png\",\n  caption=\"@ci‸"), Some(vec![]));
    assert_eq!(offered("[see @ci‸](u)").unwrap(), ["@cite"]);
}

/// A command in code earlier on the line isn't open where the caret is.
#[test]
fn commands_in_code_before_the_caret_are_not_open() {
    assert_eq!(offered("`@ref(` then @ci‸").unwrap(), ["@cite"]);
}

/// A command written in a string of another's arguments isn't open: the
/// arguments it's in are. Nor is one in arguments closed before the caret.
#[test]
fn commands_in_strings_before_the_caret_are_not_open() {
    assert_eq!(offered(&format!("{SOURCES}See @cite(knuth, page=\"@ref(\", ‸)")).unwrap(), ["chapter", "section"]);
    assert_eq!(offered(&format!("{SOURCES}See @cite(knuth, page=\"@ref(\") @ci‸")).unwrap(), ["@cite"]);
    // A string's quote closed with its arguments doesn't hold what follows.
    assert_eq!(
        offered(&format!("{SOURCES}See @cite(knuth, page=\"3\") said \"@cite(‸")).unwrap(),
        ["knuth", "lamport"]
    );
}

#[test]
fn block_commands_at_a_line_start_and_sources_only_first() {
    assert_eq!(
        offered("@‸").unwrap(),
        ["@ref", "@cite", "@source", "@img", "@math", "@chart", "@plot", "@table", "@code", "@callout", "@references"]
    );
    assert_eq!(offered("---\ntitle: T\n---\n@s‸").unwrap(), ["@source", "@references"]);
    assert_eq!(
        offered("@source(k, type=book, title=\"T\")\n@‸").unwrap(),
        ["@ref", "@cite", "@source", "@img", "@math", "@chart", "@plot", "@table", "@code", "@callout", "@references"]
    );
    assert_eq!(
        offered("Text\n\n@‸").unwrap(),
        ["@ref", "@cite", "@img", "@math", "@chart", "@plot", "@table", "@code", "@callout", "@references"]
    );
    assert_eq!(accept("@im‸", "@img"), "@img(‸)");
    // A formula's opener takes nothing: the caret goes after it.
    assert_eq!(accept("@ma‸", "@math"), "@math()‸");
    assert_eq!(accept("@co‸", "@code"), "@code(‸)");
    // A code block's language is the editor's to complete.
    assert_eq!(offered("@code(ru‸)"), None);
    assert_eq!(offered("@code(‸"), None);
    // A string there is no path, and nothing is offered in it.
    assert_eq!(offered("@code(\"ru‸\")"), Some(Vec::new()));
    // On the line after text, in its paragraph, a source isn't first.
    assert_eq!(offered("Text\n@s‸").unwrap(), ["@references"]);
    // Not after other text on the line.
    assert_eq!(offered("@‸ x").unwrap(), ["@ref", "@cite"]);
}

#[test]
fn a_command_is_written_whole_and_its_parenthesis_not_twice() {
    assert_eq!(accept("See @ci‸", "@cite"), "See @cite(‸)");
    assert_eq!(accept("See @ci‸te", "@cite"), "See @cite(‸)", "the whole token is replaced");
    assert_eq!(accept("See @ci‸(knuth)", "@cite"), "See @cite(‸knuth)");
    assert_eq!(accept("@ref‸", "@references"), "@references()‸");
    assert_eq!(accept("@references‸()", "@references"), "@references()‸");
    // A complete name still writes what follows it.
    assert_eq!(accept("See @cite‸", "@cite"), "See @cite(‸)");
}

#[test]
fn formulas_offer_math_names() {
    assert_eq!(offered("$@alp‸$").unwrap(), ["@alpha", "@Alpha"], "ignoring case");
    assert_eq!(accept("Area $@sq‸$", "@sqrt"), "Area $@sqrt(‸)$");
    assert_eq!(accept("@math()\nx = @be‸\n@end(math)", "@beta"), "@math()\nx = @beta‸\n@end(math)");
    // An unclosed `$` on the line opens a formula, as rinc reports it.
    assert_eq!(accept("Let $x + @sq‸", "@sqrt"), "Let $x + @sqrt(‸)");
    assert_eq!(offered("$x‸$"), None);
    assert!(!offered("$@‸$").unwrap().contains(&"@cite".to_owned()));
}

#[test]
fn nothing_in_code_or_the_front_matter() {
    assert_eq!(offered("`@ci‸`"), None);
    assert_eq!(offered("@code()\n@ci‸\n@end(code)"), None);
    assert_eq!(offered("---\ntitle: @ci‸\n---\n"), None);
}

const LABELS: &str = "---\nnumbering: true\n---\n# Intro {#sec-intro}\n\n@table(caption=\"Speed\") {#tbl-speed}\n@header(a)\n@end(table)\n\n@math() {#eq-t}\nx\n@end(math)\n\n";

#[test]
fn references_offer_labels_in_document_order() {
    let c = completion(&format!("{LABELS}See @ref(‸)")).unwrap();
    let shown: Vec<(&str, &str, Kind)> = c.items.iter().map(|i| (&*i.label, &*i.detail, i.kind)).collect();
    assert_eq!(shown, [("sec-intro", "1", Kind::Label), ("tbl-speed", "1", Kind::Label), ("eq-t", "1", Kind::Label)]);
    // Prefix matches first, then substring matches, ignoring case.
    assert_eq!(offered(&format!("{LABELS}See @ref(T‸)")).unwrap(), ["tbl-speed", "sec-intro", "eq-t"]);
    assert_eq!(accept(&format!("{LABELS}See @ref(tb‸)"), "tbl-speed"), format!("{LABELS}See @ref(tbl-speed‸)"));
    // A label written out changes nothing to accept: nothing is offered.
    assert_eq!(offered(&format!("{LABELS}See @ref(eq-t‸)")).unwrap(), Vec::<String>::new());
    // Only right after the parenthesis.
    assert_eq!(offered(&format!("{LABELS}See @ref( ‸)")).unwrap(), Vec::<String>::new());
    assert_eq!(offered(&format!("{LABELS}See @ref(eq-t) ‸")), None);
}

const SOURCES: &str =
    "@source(knuth, type=book, title=\"The TeXbook\")\n@source(lamport, type=book, title=@format(*LaTeX*))\n\n";

#[test]
fn citations_offer_sources_then_locators() {
    let c = completion(&format!("{SOURCES}See @cite(‸)")).unwrap();
    let shown: Vec<(&str, &str)> = c.items.iter().map(|i| (&*i.label, &*i.detail)).collect();
    assert_eq!(shown, [("knuth", "The TeXbook"), ("lamport", "LaTeX")]);
    assert_eq!(offered(&format!("{SOURCES}See @cite(knuth; ‸)")).unwrap(), ["knuth", "lamport"]);
    assert_eq!(offered(&format!("{SOURCES}See @cite(knuth, ‸)")).unwrap(), ["page", "chapter", "section"]);
    assert_eq!(offered(&format!("{SOURCES}See @cite(knuth, page=\"3\", ‸)")).unwrap(), ["chapter", "section"]);
    assert_eq!(
        offered(&format!("{SOURCES}See @cite(knuth, page=\"3\"; lamport, ‸)")).unwrap(),
        ["page", "chapter", "section"]
    );
    assert_eq!(
        accept(&format!("{SOURCES}See @cite(knuth, pa‸)"), "page"),
        format!("{SOURCES}See @cite(knuth, page=‸)")
    );
    // The `=` that follows isn't written again: the caret goes past it.
    assert_eq!(
        accept(&format!("{SOURCES}See @cite(knuth, pa‸=\"3\")"), "page"),
        format!("{SOURCES}See @cite(knuth, page=‸\"3\")")
    );
    // Nothing inside a string, or after `@` where a source goes.
    assert_eq!(offered(&format!("{SOURCES}See @cite(knuth, page=\"a, ‸")).unwrap(), Vec::<String>::new());
    assert_eq!(offered(&format!("{SOURCES}See @cite(@‸")).unwrap(), Vec::<String>::new());
    // After the citation, commands again.
    assert_eq!(offered(&format!("{SOURCES}See @cite(knuth) @c‸")).unwrap(), ["@cite"]);
}

#[test]
fn images_offer_unused_keys_and_a_formatted_caption() {
    assert_eq!(offered("@img(\"a.png\", ‸").unwrap(), ["caption", "width", "height"]);
    assert_eq!(offered("@img(\"a.png\",\n  width=\"50%\",\n  ‸").unwrap(), ["caption", "height"]);
    assert_eq!(accept("@img(\"a.png\", he‸", "height"), "@img(\"a.png\", height=‸");
    assert_eq!(offered("@img(\"a.png\", caption=‸").unwrap(), ["@format"]);
    assert_eq!(accept("@img(\"a.png\",\n  caption=@fo‸", "@format"), "@img(\"a.png\",\n  caption=@format(‸)");
    // A caption refers to others, as any text does; a source's text doesn't.
    for src in [
        "@img(\"a.png\", caption=@format(@c‸))",
        "@img(\"a.png\", caption=@format(A *@c‸",
        "@chart(\"a.csv\", x=\"m\", caption=@format(@c‸))\n@end(chart)",
        "@plot(xmin=0, xmax=1, caption=@format(@c‸))\n@end(plot)",
    ] {
        assert_eq!(offered(src).unwrap(), ["@cite"], "{src}");
    }
    for src in ["@source(s, title=@format(@c‸))", "@source(s, title=@format(A *@r‸*))"] {
        assert_eq!(offered(src).unwrap(), Vec::<String>::new(), "{src}");
    }
    assert_eq!(offered("See *@c‸*").unwrap(), ["@cite"]);
    // A size is a string: nothing to offer. Nor before the path.
    assert_eq!(offered("@img(\"a.png\", width=‸").unwrap(), Vec::<String>::new());
    assert_eq!(offered("@img(‸").unwrap(), Vec::<String>::new());
    // In text, a list item's or a quote's too, where it is an error, it is
    // no image: text goes on.
    for text in ["See @img(\"a.png\", ‸", "- @img(\"a.png\", ‸", "> @img(\"a.png\", caption=‸"] {
        assert_eq!(offered(text), None, "{text}");
    }
}

#[test]
fn sources_offer_unused_fields_types_and_names() {
    let all: Vec<String> = rinc::sources::FIELDS.iter().map(|f| f.name.to_owned()).collect();
    assert_eq!(offered("@source(k, ‸").unwrap(), all);
    assert_eq!(offered("@source(k,\n  type=book,\n  ‸").unwrap(), all[1..]);
    assert_eq!(offered("@source(k, type=‸").unwrap(), rinc::sources::TYPES);
    assert_eq!(accept("@source(k, type=bo‸", "book"), "@source(k, type=book‸");
    assert_eq!(offered("@source(k, title=‸").unwrap(), ["@format"]);
    assert_eq!(accept("@source(k, title=@fo‸", "@format"), "@source(k, title=@format(‸)");
    assert_eq!(offered("@source(k, authors=[‸").unwrap(), ["@person", "@org"]);
    assert_eq!(offered("@source(k, authors=[@person(given=\"A\"), ‸").unwrap(), ["@person", "@org"]);
    assert_eq!(offered("@source(k, authors=[@person(‸").unwrap(), ["given", "middle", "family"]);
    assert_eq!(offered("@source(k, authors=[@person(given=\"A\", ‸").unwrap(), ["middle", "family"]);
    // The id is new: nothing to offer. A year is a number.
    assert_eq!(offered("@source(‸").unwrap(), Vec::<String>::new());
    assert_eq!(offered("@source(k, year=‸").unwrap(), Vec::<String>::new());
    // A closed source is over.
    assert_eq!(offered("@source(k, type=book, title=\"T\")\n\nSee @c‸").unwrap(), ["@cite"]);
}

#[test]
fn links_offer_headings() {
    let c = completion("# Next steps\n\n## Costs\n\nSee [the plan](#‸)").unwrap();
    let shown: Vec<(&str, &str)> = c.items.iter().map(|i| (&*i.label, &*i.detail)).collect();
    assert_eq!(shown, [("next-steps", "Next steps"), ("costs", "Costs")]);
    assert_eq!(accept("# Next steps\n\nSee [x](#ne‸)", "next-steps"), "# Next steps\n\nSee [x](#next-steps‸)");
}

#[test]
fn only_where_rin_reads_the_command() {
    assert_eq!(offered("(@ref(fig‸))"), Some(Vec::new()), "a reference, with no labels to offer");
    assert_eq!(offered("mail a@ref(b‸"), None);
    assert_eq!(offered("a@cite(b‸"), None);
    assert_eq!(offered("See (tbl‸"), None);
    assert_eq!(offered("See @cite(a) and b‸"), None);
    assert_eq!(offered("@math()\n@ref(x‸\n@end(math)"), None);
    assert_eq!(offered("@code()\n@cite(x‸\n@end(code)"), None);
    assert_eq!(offered("See [it](https://x.org/#a‸"), None);
    assert_eq!(offered("See [it](#a b‸"), None);
    assert_eq!(offered("@code()\n[a](#x‸\n@end(code)"), None);
}

#[test]
fn a_caret_outside_the_text_is_an_error() {
    let a = rinc::analyze("é");
    assert_eq!(complete(&a, 3), Err(CaretError::PastEnd));
    assert_eq!(complete(&a, 1), Err(CaretError::NotOnCharacter));
    assert!(complete(&a, 2).is_ok());
}

/// A small generator of texts, without dependencies.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % n as u64) as usize
    }
}

const PIECES: &[&str] = &[
    "@",
    "@ref(",
    "@cite(",
    "@source(",
    "@person(",
    "@format(",
    "authors=[",
    "type=",
    ", ",
    "; ",
    "=",
    "\"",
    ")",
    "]",
    "(",
    "[",
    "$",
    "@math()\n",
    "@end(math)\n",
    "`",
    "@code(",
    "@code()\n",
    "@table(",
    "@table()\n",
    "@row(",
    "@end(code)",
    "\n",
    "\n\n",
    " ",
    "é",
    "{#a}",
    "](#",
    "# ",
    "---\n",
    "k",
    "page",
    "sq",
    "@alpha",
    "\\@",
    "ü",
];

#[test]
fn every_caret_of_random_texts_completes_consistently() {
    let mut r = Rng(0x5EED);
    for _ in 0..400 {
        let text: String = (0..1 + r.below(24)).map(|_| PIECES[r.below(PIECES.len())]).collect();
        let a = rinc::analyze(text.as_str());
        for caret in 0..=text.len() {
            let got = complete(&a, caret);
            if !text.is_char_boundary(caret) {
                assert_eq!(got, Err(CaretError::NotOnCharacter));
                continue;
            }
            let Some(c) = got.unwrap() else { continue };
            assert!(c.range.start <= caret && caret <= c.range.end, "{text:?} {caret}");
            assert_eq!((c.typed.start, c.typed.end), (c.range.start, caret));
            assert!(text.is_char_boundary(c.range.start) && text.is_char_boundary(c.range.end));
            let line_rest = text[c.range.end..].split('\n').next().unwrap_or("").len();
            for item in &c.items {
                let mut out = text.clone();
                out.replace_range(c.range.clone(), &item.insert);
                let at = c.range.start + item.caret;
                assert!(item.caret <= item.insert.len() + line_rest, "{text:?} {caret} {item:?}");
                assert!(out.is_char_boundary(at), "{text:?} {caret} {item:?}");
                assert!(out != text || at != caret, "a no-op is offered: {text:?} {caret} {item:?}");
            }
        }
    }
}

/// In a callout, a line's start offers what it does in the document, and
/// the callout's closer too; first in it, its title.
#[test]
fn a_callouts_title_and_closer() {
    let callout = "@callout(note)\n";
    assert_eq!(
        offered(&format!("{callout}@‸")).unwrap(),
        [
            "@ref",
            "@cite",
            "@img",
            "@math",
            "@chart",
            "@plot",
            "@table",
            "@code",
            "@callout",
            "@title",
            "@references",
            "@end(callout)"
        ]
    );
    assert_eq!(accept(&format!("{callout}@ti‸"), "@title"), format!("{callout}@title(‸)"));
    assert_eq!(accept(&format!("{callout}Text\n@e‸"), "@end(callout)"), format!("{callout}Text\n@end(callout)‸"));
    // After blank lines, a title; after a title or a block, none.
    assert!(offered(&format!("{callout}\n\n@‸")).unwrap().contains(&"@title".to_owned()));
    assert!(offered(&format!("{callout}@ti‸tle(T)")).unwrap().contains(&"@title".to_owned()));
    for body in ["@title(T)\n@‸", "Text\n\n@‸", "@math()\nx\n@end(math)\n@‸"] {
        let offered = offered(&format!("{callout}{body}\n@end(callout)")).unwrap();
        assert!(!offered.contains(&"@title".to_owned()) && offered.contains(&"@end(callout)".to_owned()), "{body:?}");
    }
    // A callout in another, after its content, is first in itself.
    assert!(offered(&format!("{callout}Text\n@callout(tip)\n@‸")).unwrap().contains(&"@title".to_owned()));
    // Not within a line, nor in a title, nor after the callout.
    assert_eq!(offered(&format!("{callout}Text @‸")).unwrap(), ["@ref", "@cite"]);
    assert_eq!(offered(&format!("{callout}@title(See @‸)")).unwrap(), ["@ref", "@cite"]);
    assert_eq!(
        offered(&format!("{callout}@end(callout)\n@‸")).unwrap(),
        ["@ref", "@cite", "@img", "@math", "@chart", "@plot", "@table", "@code", "@callout", "@references"]
    );
}

/// A chart's keys after its path, and its body's series, each a line,
/// and its closer; a series' keys after its column, a pie taking none.
#[test]
fn a_charts_keys_series_and_closer() {
    let chart = "@chart(\"s.csv\", x=\"m\")\n";
    assert_eq!(
        offered("@chart(\"s.csv\", ‸").unwrap(),
        ["x", "category", "caption", "xlabel", "ylabel", "width", "height"]
    );
    assert_eq!(offered("@chart(\"s.csv\", x=\"m\", width=\"50%\", ‸").unwrap()[..2], ["category", "caption"]);
    assert_eq!(offered("@chart(\"s.csv\", caption=‸").unwrap(), ["@format"]);
    // Its path is a path, which the editor completes.
    assert_eq!(offered("@chart(\"da‸"), None);
    assert_eq!(offered(&format!("{chart}@‸")).unwrap(), ["@bar", "@line", "@scatter", "@pie", "@end(chart)"]);
    assert_eq!(accept(&format!("{chart}@bar(\"v\")\n@e‸"), "@end(chart)"), format!("{chart}@bar(\"v\")\n@end(chart)‸"));
    assert_eq!(accept(&format!("{chart}@l‸"), "@line"), format!("{chart}@line(‸)"));
    // What it closes, written already, is kept.
    assert_eq!(accept(&format!("{chart}@en‸(chart)"), "@end(chart)"), format!("{chart}@end(‸chart)"));
    // Not within a line, nor in text after the chart.
    assert_eq!(offered(&format!("{chart}@bar(\"v\") @‸")).unwrap_or_default(), Vec::<String>::new());
    assert_eq!(
        offered(&format!("{chart}@end(chart)\n@‸")).unwrap(),
        ["@ref", "@cite", "@img", "@math", "@chart", "@plot", "@table", "@code", "@callout", "@references"]
    );
    assert_eq!(offered(&format!("{chart}@bar(\"v\", ‸")).unwrap(), ["label", "color"]);
    assert_eq!(offered(&format!("{chart}@line(\"v\", color=\"red\", ‸")).unwrap(), ["label"]);
    assert_eq!(offered(&format!("{chart}@scatter(\"v\", ‸")).unwrap(), ["label", "color"]);
    assert_eq!(offered(&format!("{chart}@pie(\"v\", ‸")).unwrap(), Vec::<String>::new());
}

#[test]
fn a_plots_keys_its_closer_and_the_math_of_its_functions() {
    let keys = ["xmin", "xmax", "ymin", "ymax", "caption", "xlabel", "ylabel", "width", "height"];
    assert_eq!(offered("@plot(‸").unwrap(), keys);
    assert_eq!(offered("@plot(xmin=-5, xmax=5, ‸").unwrap()[..2], ["ymin", "ymax"]);
    assert_eq!(offered("@plot(xmin=-5, caption=‸").unwrap(), ["@format"]);
    let plot = "@plot(xmin=-5, xmax=5)\n";
    assert_eq!(offered(&format!("{plot}@‸")).unwrap(), ["@end(plot)"]);
    assert_eq!(accept(&format!("{plot}f(x) = x\n@e‸"), "@end(plot)"), format!("{plot}f(x) = x\n@end(plot)‸"));
    // Each function is a formula: the math library's names.
    assert_eq!(accept(&format!("{plot}f(x) = @si‸\n@end(plot)"), "@sin"), format!("{plot}f(x) = @sin‸\n@end(plot)"));
    assert_eq!(
        accept(&format!("{plot}f(x) = @sqrt(@p‸)\n@end(plot)"), "@pi"),
        format!("{plot}f(x) = @sqrt(@pi‸)\n@end(plot)")
    );
}

/// A table's keys, and its body's rows, each a line, and its closer. A
/// row's cells are text.
#[test]
fn a_tables_keys_rows_and_closer() {
    assert_eq!(offered("@table(‸").unwrap(), ["caption", "align"]);
    assert_eq!(offered("@table(caption=\"A\", ‸").unwrap(), ["align"]);
    assert_eq!(offered("@table(caption=‸").unwrap(), ["@format"]);
    // One drawing a file takes its columns too.
    assert_eq!(offered("@table(\"a.csv\", ‸").unwrap(), ["caption", "columns", "align"]);
    assert_eq!(offered("@table(\"a.csv\", columns=[\"a\"], ‸").unwrap(), ["caption", "align"]);
    assert_eq!(offered("@table(\"a‸"), None, "a path, which the editor completes");
    let table = "@table()\n@header(a; b)\n";
    assert_eq!(offered(&format!("{table}@‸")).unwrap(), ["@header", "@row", "@end(table)"]);
    assert_eq!(accept(&format!("{table}@r‸"), "@row"), format!("{table}@row(‸)"));
    assert_eq!(accept(&format!("{table}@e‸"), "@end(table)"), format!("{table}@end(table)‸"));
    assert_eq!(offered(&format!("{table}@row(1; see @‸)\n@end(table)")).unwrap(), ["@ref", "@cite"]);
    assert_eq!(offered(&format!("{table}@row(1;\n  @‸)\n@end(table)")).unwrap(), ["@ref", "@cite"]);
    assert_eq!(offered(&format!("{table}@row(1; $@alph‸$)\n@end(table)")).unwrap(), ["@alpha", "@Alpha"]);
    assert_eq!(offered(&format!("{table}@row(1;\n@‸)\n@end(table)")).unwrap(), ["@ref", "@cite"]);
    // Elsewhere there are none.
    assert!(!offered("@‸").unwrap().iter().any(|c| c == "@row" || c == "@header"));
    assert_eq!(offered(&format!("{table}@row(1; 2) @‸")).unwrap_or_default(), Vec::<String>::new());
}
