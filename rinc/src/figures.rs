//! Figures: `@img("path", caption=…, width="…", height="…") {#label}`,
//! what each of its arguments holds, and what is wrong with them.

use crate::Diagnostic;
use crate::ast::{Arg, Caption, Figure, Inline, InlineKind, Size, Span, Value, ValueKind, plain_text};

/// What an image takes after its path, each with how it is written.
pub const KEYS: &[(&str, &str)] = &[
    ("caption", "caption=\"…\", or caption=@format(…) for text with markup"),
    ("width", "width=\"60%\": a number and a unit"),
    ("height", "height=\"5cm\": a number and a unit"),
];

/// The figure that the arguments of an `@img(…)`, whose `@img(` is at
/// `opening`, describe, labeled `label`; what is wrong with them goes to
/// `out`. What can't be read is left out.
pub(crate) fn figure(args: Vec<Arg>, opening: &Span, label: Option<String>, out: &mut Vec<Diagnostic>) -> Figure {
    let mut args = args.into_iter().peekable();
    let path = args.next_if(|a| a.key.is_none() && matches!(a.value.kind, ValueKind::Str(_)));
    let (path, path_span) = match path {
        Some(Arg { value, .. }) => {
            let ValueKind::Str(path) = value.kind else { unreachable!() };
            if path.trim().is_empty() {
                out.push(Diagnostic::error(value.span.clone(), "an image's path names its file").help(USAGE));
            }
            (path, value.span)
        }
        None => {
            let at = args.peek().map_or(opening.clone(), |a| a.span.clone());
            out.push(Diagnostic::error(at, "an image starts with its path").help(USAGE));
            (String::new(), opening.end..opening.end)
        }
    };
    let mut figure = Figure { path, path_span, caption: None, width: None, height: None, label };
    let mut set: Vec<String> = Vec::new();
    for arg in args {
        let Some(key) = arg.key else {
            out.push(Diagnostic::error(arg.span, "after its path, an image takes `key=value`").help(USAGE));
            continue;
        };
        if !KEYS.iter().any(|(k, _)| *k == key) {
            let d = Diagnostic::error(arg.span, format!("an image has no `{key}`"));
            out.push(d.help("it takes `caption`, `width` and `height`"));
            continue;
        }
        if set.contains(&key) {
            out.push(Diagnostic::error(arg.span, format!("`{key}` is set twice")).help("set each once"));
            continue;
        }
        set.push(key.clone());
        match key.as_str() {
            "caption" => figure.caption = caption(arg.value, out),
            "width" => figure.width = size(&key, arg.value, out),
            _ => figure.height = size(&key, arg.value, out),
        }
    }
    figure
}

/// The caption `value` writes, a string or `@format(…)`, unless it shows
/// nothing; what is wrong with it goes to `out`.
pub(crate) fn caption(value: Value, out: &mut Vec<Diagnostic>) -> Option<Caption> {
    let span = value.span;
    let caption = match value.kind {
        ValueKind::Str(text) => Caption::Text { text, span },
        ValueKind::Format(inlines) => Caption::Format { inlines, span },
        _ => {
            let d = Diagnostic::error(span, "a caption is a string or `@format(…)`");
            out.push(d.help("write `caption=\"…\"`, or `caption=@format(…)` for text with markup"));
            return None;
        }
    };
    let empty = match &caption {
        Caption::Text { text, .. } => text.trim().is_empty(),
        Caption::Format { inlines, .. } => plain_text(inlines).trim().is_empty() && !holds_a_mark(inlines),
    };
    if empty {
        out.push(
            Diagnostic::error(caption.span().clone(), "a caption holds text").help("leave `caption` out for none"),
        );
        return None;
    }
    Some(caption)
}

/// Whether `inlines` hold a citation or a footnote's mark, which show but
/// are no text.
fn holds_a_mark(inlines: &[Inline]) -> bool {
    inlines
        .iter()
        .any(|i| matches!(i.kind, InlineKind::Cite(_) | InlineKind::FootnoteRef(_)) || holds_a_mark(i.children()))
}

/// The size `value`, the value of `key`, writes: a string, which what
/// sets the figure reads; what is wrong with it goes to `out`.
pub(crate) fn size(key: &str, value: Value, out: &mut Vec<Diagnostic>) -> Option<Size> {
    match value.kind {
        ValueKind::Str(text) => Some(Size { value: text, span: value.span }),
        _ => {
            let d = Diagnostic::error(value.span, format!("`{key}` is a string"));
            out.push(d.help(format!("write a number and a unit in quotes: `{key}=\"5cm\"`")));
            None
        }
    }
}

/// How an image is written, for help.
const USAGE: &str = "write `@img(\"path\")`, the path from the document to the file in quotes";
