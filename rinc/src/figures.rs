//! Figures: `@img("path", caption=…, width="…", height="…") {#label}`,
//! what each of its arguments holds, and what is wrong with them.

use crate::Diagnostic;
use crate::ast::{Arg, Caption, Figure, Size, Span, ValueKind, plain_text};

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
        let span = arg.value.span;
        match (key.as_str(), arg.value.kind) {
            ("caption", ValueKind::Str(text)) => figure.caption = caption(Caption::Text { text, span }, out),
            ("caption", ValueKind::Format(inlines)) => {
                crate::sources::formatted(&inlines, "a caption refers to nothing", out);
                figure.caption = caption(Caption::Format { inlines, span }, out);
            }
            ("caption", _) => out.push(
                Diagnostic::error(span, "a caption is a string or `@format(…)`")
                    .help("write `caption=\"…\"`, or `caption=@format(…)` for text with markup"),
            ),
            (_, ValueKind::Str(value)) => {
                let size = Some(Size { value, span });
                if key == "width" { figure.width = size } else { figure.height = size }
            }
            _ => out.push(
                Diagnostic::error(span, format!("`{key}` is a string"))
                    .help(format!("write a number and a unit in quotes: `{key}=\"5cm\"`")),
            ),
        }
    }
    figure
}

/// How an image is written, for help.
const USAGE: &str = "write `@img(\"path\")`, the path from the document to the file in quotes";

/// `caption`, unless it holds no text: an error.
fn caption(caption: Caption, out: &mut Vec<Diagnostic>) -> Option<Caption> {
    let empty = match &caption {
        Caption::Text { text, .. } => text.trim().is_empty(),
        Caption::Format { inlines, .. } => plain_text(inlines).trim().is_empty(),
    };
    if empty {
        out.push(
            Diagnostic::error(caption.span().clone(), "a caption holds text").help("leave `caption` out for none"),
        );
        return None;
    }
    Some(caption)
}
