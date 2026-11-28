//! Light syntax highlighting for code blocks in the editor: keywords,
//! strings, comments and numbers for common languages. (The PDF uses
//! Typst's own highlighting.)

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    String,
    Comment,
    Number,
    /// A diff's added line.
    Inserted,
    /// A diff's removed line.
    Deleted,
}

impl Token {
    /// The CSS class the view uses.
    pub fn class(self) -> &'static str {
        match self {
            Token::Keyword => "tk-kw",
            Token::String => "tk-str",
            Token::Comment => "tk-com",
            Token::Number => "tk-num",
            Token::Inserted => "tk-ins",
            Token::Deleted => "tk-del",
        }
    }
}

struct Lang {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// Quotes that open strings; strings in backquotes and triple quotes may
    /// span lines, others end at the line.
    quotes: &'static [&'static str],
    /// Whether other strings may span lines too (Rust, shell, SQL): when
    /// closed on a later line; unclosed, they still end at theirs.
    spanning: bool,
    keywords: &'static [&'static str],
    case_insensitive: bool,
}

const C_LIKE: &[&str] = &[
    "abstract",
    "auto",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "defer",
    "delete",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "extern",
    "false",
    "final",
    "finally",
    "float",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "implements",
    "import",
    "inline",
    "int",
    "interface",
    "long",
    "namespace",
    "new",
    "null",
    "nullptr",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "super",
    "switch",
    "template",
    "this",
    "throw",
    "throws",
    "true",
    "try",
    "typedef",
    "typename",
    "union",
    "unsigned",
    "using",
    "var",
    "virtual",
    "void",
    "volatile",
    "while",
    "chan",
    "map",
    "range",
    "select",
    "type",
    "fun",
    "val",
    "when",
    "is",
    "in",
    "let",
    "guard",
    "override",
    "self",
    "nil",
];
const RUST: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self",
    "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
];
const PYTHON: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
    "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal",
    "not", "or", "pass", "raise", "return", "self", "try", "while", "with", "yield",
];
const JS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "of",
    "private",
    "public",
    "readonly",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "yield",
];
const SHELL: &[&str] = &[
    "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if", "in", "local", "return",
    "then", "until", "while",
];
const SQL: &[&str] = &[
    "and", "as", "asc", "by", "case", "create", "delete", "desc", "distinct", "drop", "else", "end", "exists", "from",
    "group", "having", "in", "index", "insert", "into", "is", "join", "left", "like", "limit", "not", "null", "on",
    "or", "order", "outer", "right", "select", "set", "table", "then", "union", "update", "values", "when", "where",
    "with",
];
const R: &[&str] = &[
    "break", "else", "FALSE", "for", "function", "if", "in", "Inf", "library", "NA", "NaN", "next", "NULL", "repeat",
    "require", "return", "TRUE", "while",
];
const MATLAB: &[&str] = &[
    "break",
    "case",
    "catch",
    "continue",
    "else",
    "elseif",
    "end",
    "false",
    "for",
    "function",
    "global",
    "if",
    "otherwise",
    "persistent",
    "return",
    "switch",
    "true",
    "try",
    "while",
];
const JULIA: &[&str] = &[
    "abstract", "begin", "break", "catch", "const", "continue", "do", "else", "elseif", "end", "export", "false",
    "finally", "for", "function", "global", "if", "import", "in", "let", "local", "macro", "module", "mutable",
    "nothing", "quote", "return", "struct", "true", "try", "type", "using", "while",
];
const LITERALS: &[&str] = &["true", "false", "null"];
const MERMAID: &[&str] = &[
    "flowchart",
    "graph",
    "sequenceDiagram",
    "classDiagram",
    "stateDiagram",
    "erDiagram",
    "gantt",
    "pie",
    "journey",
    "mindmap",
    "timeline",
    "gitGraph",
    "quadrantChart",
    "xychart",
    "TD",
    "TB",
    "BT",
    "LR",
    "RL",
    "subgraph",
    "end",
    "direction",
    "participant",
    "actor",
    "loop",
    "alt",
    "else",
    "opt",
    "par",
    "and",
    "critical",
    "break",
    "rect",
    "note",
    "over",
    "activate",
    "deactivate",
    "autonumber",
    "class",
    "state",
    "title",
    "section",
    "dateFormat",
    "classDef",
    "style",
    "linkStyle",
    "click",
    "commit",
    "branch",
    "checkout",
    "merge",
];

fn lang(name: &str) -> Option<Lang> {
    let l = |line: &'static [&'static str], block, quotes, keywords| Lang {
        line_comments: line,
        block_comment: block,
        quotes,
        keywords,
        spanning: false,
        case_insensitive: false,
    };
    let spanning = |l: Lang| Lang { spanning: true, ..l };
    Some(match name.to_ascii_lowercase().as_str() {
        "rust" | "rs" => spanning(l(&["//"], Some(("/*", "*/")), &["\""], RUST)),
        "python" | "py" => l(&["#"], None, &["\"\"\"", "'''", "\"", "'"], PYTHON),
        "javascript" | "js" | "jsx" | "typescript" | "ts" | "tsx" | "mjs" => {
            l(&["//"], Some(("/*", "*/")), &["`", "\"", "'"], JS)
        }
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "java" | "go" | "cs" | "csharp" | "kotlin" | "kt" | "swift" => {
            l(&["//"], Some(("/*", "*/")), &["\"", "'"], C_LIKE)
        }
        "bash" | "sh" | "shell" | "zsh" | "console" => spanning(l(&["#"], None, &["\"", "'"], SHELL)),
        "sql" => Lang { case_insensitive: true, ..spanning(l(&["--"], Some(("/*", "*/")), &["'", "\""], SQL)) },
        "r" => spanning(l(&["#"], None, &["\"", "'"], R)),
        // `'` is also MATLAB's transpose (`A'`): only `"` opens a string.
        "matlab" | "octave" => l(&["%"], Some(("%{", "%}")), &["\""], MATLAB),
        "julia" | "jl" => spanning(l(&["#"], Some(("#=", "=#")), &["\"\"\"", "\""], JULIA)),
        "json" | "jsonc" => l(&["//"], None, &["\""], LITERALS),
        "yaml" | "yml" | "toml" | "ini" => l(&["#"], None, &["\"", "'"], LITERALS),
        "mermaid" => l(&["%%"], None, &["\""], MERMAID),
        _ => return None,
    })
}

/// The languages a code block can name, as written and as called.
const LANGUAGES: &[(&str, &str)] = &[
    ("rust", "Rust"),
    ("python", "Python"),
    ("javascript", "JavaScript"),
    ("typescript", "TypeScript"),
    ("c", "C"),
    ("cpp", "C++"),
    ("csharp", "C#"),
    ("java", "Java"),
    ("go", "Go"),
    ("kotlin", "Kotlin"),
    ("swift", "Swift"),
    ("bash", "Shell"),
    ("sql", "SQL"),
    ("r", "R"),
    ("matlab", "MATLAB"),
    ("julia", "Julia"),
    ("json", "JSON"),
    ("yaml", "YAML"),
    ("toml", "TOML"),
    ("diff", "Changes (diff)"),
    ("mermaid", "Mermaid diagram"),
];

/// Languages for a code block whose name starts `typed` (or whose name
/// holds it), as `(name, what it is)`; none once `typed` names one, so
/// Enter after it starts the code.
pub fn language_suggestions(typed: &str) -> Vec<(String, String)> {
    let t = typed.to_lowercase();
    if t.is_empty() || known(&t) {
        return Vec::new();
    }
    let mut found: Vec<(bool, &(&str, &str))> = LANGUAGES
        .iter()
        .filter_map(|l| {
            let (name, called) = (l.0, l.1.to_lowercase());
            if name.starts_with(&t) || called.starts_with(&t) {
                Some((false, l))
            } else if name.contains(&t) || called.contains(&t) {
                Some((true, l))
            } else {
                None
            }
        })
        .collect();
    found.sort_by_key(|f| f.0);
    found.into_iter().take(8).map(|(_, (n, c))| ((*n).to_owned(), (*c).to_owned())).collect()
}

/// Whether code named `name` is highlighted.
fn known(name: &str) -> bool {
    is_diff(name) || lang(name).is_some()
}

fn is_diff(name: &str) -> bool {
    name.eq_ignore_ascii_case("diff") || name.eq_ignore_ascii_case("patch")
}

/// The highlighted ranges of `code` (byte offsets), in order; text between
/// them is plain. Unknown languages get none.
pub fn highlight(lang_name: &str, code: &str) -> Vec<(Range<usize>, Token)> {
    if is_diff(lang_name) {
        return diff(code);
    }
    let Some(lang) = lang(lang_name) else { return Vec::new() };
    let b = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let rest = &code[i..];
        if let Some(c) = lang.line_comments.iter().find(|c| rest.starts_with(**c)) {
            // `#` starts a comment only at a word boundary (`a#b` in shell).
            if *c != "#" || i == 0 || !is_ident(b[i - 1]) {
                let end = rest.find('\n').map_or(b.len(), |p| i + p);
                out.push((i..end, Token::Comment));
                i = end;
                continue;
            }
        }
        if let Some((open, close)) = lang.block_comment
            && rest.starts_with(open)
        {
            let end = rest[open.len()..].find(close).map_or(b.len(), |p| i + open.len() + p + close.len());
            out.push((i..end, Token::Comment));
            i = end;
            continue;
        }
        if let Some(q) = lang.quotes.iter().find(|q| rest.starts_with(**q)) {
            let multiline = q.len() == 3 || *q == "`";
            let mut end = string_end(code, i + q.len(), q, multiline);
            if !multiline && lang.spanning && !b[..end].ends_with(q.as_bytes()) {
                let further = string_end(code, i + q.len(), q, true);
                if b[..further].ends_with(q.as_bytes()) {
                    end = further;
                }
            }
            out.push((i..end, Token::String));
            i = end;
            continue;
        }
        let c = b[i];
        if c.is_ascii_digit() && (i == 0 || !is_ident(b[i - 1])) {
            let end = i + rest.bytes().take_while(|&c| is_ident(c) || c == b'.').count();
            out.push((i..end, Token::Number));
            i = end;
            continue;
        }
        if is_ident(c) {
            let end = i + rest.bytes().take_while(|&c| is_ident(c)).count();
            let word = &code[i..end];
            let keyword = if lang.case_insensitive {
                lang.keywords.iter().any(|k| k.eq_ignore_ascii_case(word))
            } else {
                lang.keywords.contains(&word)
            };
            if keyword {
                out.push((i..end, Token::Keyword));
            }
            i = end;
            continue;
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// A diff's lines: added, removed, its hunks' `@@` and its files' names.
fn diff(code: &str) -> Vec<(Range<usize>, Token)> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in code.split('\n') {
        let r = start..start + line.len();
        start = r.end + 1;
        let token = if ["+++ ", "--- ", "diff ", "index "].iter().any(|h| line.starts_with(h)) {
            Token::Comment
        } else if line.starts_with("@@") {
            Token::Keyword
        } else if line.starts_with('+') {
            Token::Inserted
        } else if line.starts_with('-') {
            Token::Deleted
        } else {
            continue;
        };
        out.push((r, token));
    }
    out
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Where a string whose body starts at `from` ends (after its closing quote).
fn string_end(code: &str, from: usize, quote: &str, multiline: bool) -> usize {
    let b = code.as_bytes();
    let mut i = from;
    while i < b.len() {
        if b[i] == b'\\' {
            i += 2;
            continue;
        }
        if b[i] == b'\n' && !multiline {
            return i;
        }
        // Bytes, not `&code[i..]`: `i` may be inside a multibyte character.
        if b[i..].starts_with(quote.as_bytes()) {
            return i + quote.len();
        }
        i += 1;
    }
    b.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(lang: &str, code: &str) -> Vec<(&'static str, String)> {
        highlight(lang, code).into_iter().map(|(r, t)| (t.class(), code[r].to_owned())).collect()
    }

    #[test]
    fn rust() {
        let got = show("rust", "fn main() { let s = \"hi \\\" there\"; // done\n  1_000 }");
        assert_eq!(
            got,
            [
                ("tk-kw", "fn".into()),
                ("tk-kw", "let".into()),
                ("tk-str", "\"hi \\\" there\"".into()),
                ("tk-com", "// done".into()),
                ("tk-num", "1_000".into()),
            ]
        );
    }

    #[test]
    fn python_triple_quotes_span_lines() {
        let got = show("py", "def f():\n    \"\"\"Doc\n    more\"\"\"\n    return x1 # note");
        assert_eq!(got[0], ("tk-kw", "def".into()));
        assert_eq!(got[1], ("tk-str", "\"\"\"Doc\n    more\"\"\"".into()));
        assert_eq!(got[2], ("tk-kw", "return".into()));
        assert_eq!(got[3], ("tk-com", "# note".into()));
        assert_eq!(got.len(), 4, "x1 is no number");
    }

    #[test]
    fn scientific_languages() {
        assert_eq!(
            show("r", "f <- function(x) if (x) TRUE # yes"),
            [
                ("tk-kw", "function".into()),
                ("tk-kw", "if".into()),
                ("tk-kw", "TRUE".into()),
                ("tk-com", "# yes".into())
            ]
        );
        assert_eq!(
            show("matlab", "y = A' * x; % transpose\nend"),
            [("tk-com", "% transpose".into()), ("tk-kw", "end".into())]
        );
        assert_eq!(
            show("julia", "#= note =#\nfunction f(x) \"s\" end"),
            [
                ("tk-com", "#= note =#".into()),
                ("tk-kw", "function".into()),
                ("tk-str", "\"s\"".into()),
                ("tk-kw", "end".into())
            ]
        );
    }

    #[test]
    fn strings_span_lines_where_the_language_allows() {
        assert_eq!(
            show("rust", "let s = \"one\ntwo\"; x"),
            [("tk-kw", "let".into()), ("tk-str", "\"one\ntwo\"".into())]
        );
        assert_eq!(show("sql", "SELECT 'a\nb'"), [("tk-kw", "SELECT".into()), ("tk-str", "'a\nb'".into())]);
        // Unclosed, to the line's end only, so typing a quote recolors no more.
        assert_eq!(
            show("rust", "let s = \"one\nlet t"),
            [("tk-kw", "let".into()), ("tk-str", "\"one".into()), ("tk-kw", "let".into())]
        );
        // Not in C or JavaScript, where it can't.
        assert_eq!(
            show("c", "\"a\nint b\""),
            [("tk-str", "\"a".into()), ("tk-kw", "int".into()), ("tk-str", "\"".into())]
        );
    }

    #[test]
    fn diffs() {
        let code = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n keep\n-old\n+new\n--\n";
        assert_eq!(
            highlight("Diff", code).into_iter().map(|(r, t)| (t.class(), &code[r])).collect::<Vec<_>>(),
            [
                ("tk-com", "diff --git a/x b/x"),
                ("tk-com", "--- a/x"),
                ("tk-com", "+++ b/x"),
                ("tk-kw", "@@ -1,2 +1,2 @@"),
                ("tk-del", "-old"),
                ("tk-ins", "+new"),
                ("tk-del", "--"),
            ]
        );
        assert_eq!(highlight("patch", "+a").len(), 1);
    }

    #[test]
    fn unclosed_strings_end_at_the_line() {
        assert_eq!(
            show("js", "const a = 'oops\nlet b"),
            [("tk-kw", "const".into()), ("tk-str", "'oops".into()), ("tk-kw", "let".into())]
        );
    }

    #[test]
    fn languages_to_name() {
        let names = |t: &str| language_suggestions(t).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(names("ja"), ["javascript", "java"]);
        assert_eq!(names("Scr"), ["javascript", "typescript"]);
        assert_eq!(names("merm"), ["mermaid"]);
        // A name already known (short ones too) wants nothing more.
        assert!(names("py").is_empty() && names("sh").is_empty() && names("").is_empty());
        assert!(names("diff").is_empty() && names("patch").is_empty());
        assert!(LANGUAGES.iter().all(|(n, _)| known(n)), "every name highlights");
    }

    #[test]
    fn mermaid() {
        assert_eq!(
            show("mermaid", "flowchart LR\n  A[\"Go\"] --> B %% next"),
            [
                ("tk-kw", "flowchart".into()),
                ("tk-kw", "LR".into()),
                ("tk-str", "\"Go\"".into()),
                ("tk-com", "%% next".into())
            ]
        );
    }

    #[test]
    fn sql_keywords_ignore_case() {
        assert_eq!(
            show("sql", "SELECT a FROM t -- all"),
            [("tk-kw", "SELECT".into()), ("tk-kw", "FROM".into()), ("tk-com", "-- all".into())]
        );
    }

    #[test]
    fn shell_hash_inside_words_is_no_comment() {
        assert_eq!(show("sh", "echo a#b # c"), [("tk-com", "# c".into())]);
    }

    #[test]
    fn unknown_languages_and_unicode() {
        assert!(highlight("klingon", "fn x").is_empty());
        assert_eq!(show("rust", "let é = \"世界\";"), [("tk-kw", "let".into()), ("tk-str", "\"世界\"".into())]);
    }
}
