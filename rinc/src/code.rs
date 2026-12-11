//! Code blocks: `@code(lang)`, or `@code()` for plain text, the code's
//! lines, taken as written, then `@end(code)`. Only a line at the margin
//! starting `@end(code)` closes one, so a code block holds no such line.

use crate::Diagnostic;
use crate::ast::{Arg, BlockKind, Span, Value, ValueKind};
use crate::block::Opener;

/// How a code block is written, for help.
const USAGE: &str = "write `@code(lang)`, the language a name, or `@code()` for plain text";

/// The code block of `opener` whose code is `src[code]`; what is wrong
/// with its arguments goes to `out`.
pub(crate) fn block(src: &str, opener: Opener, code: Span, out: &mut Vec<Diagnostic>) -> BlockKind {
    let mut args = opener.args.into_iter();
    let lang = match args.next() {
        None => String::new(),
        // As written: a name of digits only is read as a number.
        Some(Arg { key: None, value: Value { kind: ValueKind::Name(_) | ValueKind::Number(_), span }, .. }) => {
            src[span].to_owned()
        }
        Some(arg) => {
            out.push(Diagnostic::error(arg.span, "a code block's language is a name: `@code(lang)`").help(USAGE));
            String::new()
        }
    };
    for arg in args {
        out.push(Diagnostic::error(arg.span, "a code block takes only its language").help(USAGE));
    }
    BlockKind::CodeBlock { lang, code: src[code.clone()].to_owned(), code_span: code }
}

#[cfg(test)]
mod tests {
    use crate::ast::BlockKind;

    /// The language, code and code's source of the first block of `src`,
    /// a code block, and the messages of what is wrong with it.
    fn read(src: &str) -> ((String, String, &str), Vec<String>) {
        let a = crate::analyze(src);
        let BlockKind::CodeBlock { lang, code, code_span } = &a.document().blocks[0].kind else {
            panic!("not a code block: {src:?}")
        };
        let messages = a.diagnostics().iter().map(|d| d.message.clone()).collect();
        ((lang.clone(), code.clone(), &src[code_span.clone()]), messages)
    }

    #[test]
    fn a_code_block_holds_its_lines_as_written() {
        let src = "@code(rust)\nfn a() {}\n\n  *b* $c\n@end(chart)\n@end(code)\nAfter";
        let ((lang, code, written), errors) = read(src);
        assert_eq!((lang.as_str(), code.as_str()), ("rust", "fn a() {}\n\n  *b* $c\n@end(chart)"));
        assert_eq!(written, code);
        assert!(errors.is_empty(), "{errors:?}");
        let kinds: Vec<_> = crate::analyze(src).document().blocks.iter().map(|b| &src[b.span.clone()]).collect();
        assert_eq!(kinds, ["@code(rust)\nfn a() {}\n\n  *b* $c\n@end(chart)\n@end(code)", "After"]);
    }

    #[test]
    fn plain_text_names_no_language() {
        assert_eq!(read("@code()\nx\n@end(code)"), ((String::new(), "x".to_owned(), "x"), vec![]));
        // Empty, its code at the closer's line.
        let src = "@code()\n@end(code)";
        let a = crate::analyze(src);
        let BlockKind::CodeBlock { code_span, .. } = &a.document().blocks[0].kind else { panic!() };
        assert_eq!(code_span.clone(), 8..8);
    }

    #[test]
    fn only_its_closer_at_the_margin_closes_it() {
        let ((_, code, _), errors) = read("@code()\n @end(code)\n@end(code) x\nAfter");
        assert_eq!(code, " @end(code)");
        assert_eq!(errors, ["nothing may follow `@end(code)` on its line"]);
        // Unclosed, it runs to the end, and is an error.
        let ((_, code, _), errors) = read("@code(py)\nx\n\ny");
        assert_eq!(code, "x\n\ny");
        assert_eq!(errors, ["`@code(…)` isn't closed"]);
        // Without lines, its code is empty at the end of the document.
        let a = crate::analyze("@code(py)");
        let BlockKind::CodeBlock { code, code_span, .. } = &a.document().blocks[0].kind else { panic!() };
        assert_eq!((code.as_str(), code_span.clone()), ("", 9..9));
    }

    #[test]
    fn its_language_is_one_name() {
        for (src, error) in [
            ("@code(\"rust\")", "a code block's language is a name: `@code(lang)`"),
            ("@code(lang=rust)", "a code block's language is a name: `@code(lang)`"),
            ("@code(rust, py)", "a code block takes only its language"),
        ] {
            let ((lang, ..), errors) = read(&format!("{src}\nx\n@end(code)"));
            assert_eq!(errors, [error], "{src}");
            assert_eq!(lang, if src.contains("py") { "rust" } else { "" }, "{src}");
        }
    }

    #[test]
    fn a_language_of_digits_is_a_name_as_written() {
        for lang in ["6502", "007"] {
            let ((read, ..), errors) = read(&format!("@code({lang})\nx\n@end(code)"));
            assert_eq!((read.as_str(), errors), (lang, vec![]));
        }
    }

    #[test]
    fn it_takes_no_label() {
        let a = crate::analyze("@code(rust) {#lst}\nx\n@end(code)\n\n@ref(lst)");
        let messages: Vec<&str> = a.diagnostics().iter().map(|d| d.message.as_str()).collect();
        assert!(messages.contains(&"nothing may follow a `@code(…)` on its line"), "{messages:?}");
        assert!(a.document().labels.is_empty());
    }

    #[test]
    fn its_arguments_left_open_run_to_the_end() {
        let ((lang, code, _), errors) = read("@code(rust\nx\n@end(code)");
        assert_eq!((lang.as_str(), code.as_str()), ("rust", ""));
        assert_eq!(errors, ["`@code(` isn't closed"]);
    }
}
