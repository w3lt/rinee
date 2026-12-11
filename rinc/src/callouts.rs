//! Callouts: `@callout(kind) {#label}`, its `@title(…)`, its blocks, then
//! `@end(callout)`; what its kind is, and what is wrong with its arguments.

use crate::Diagnostic;
use crate::ast::{Arg, BlockKind, ContainerKind, Value, ValueKind};
use crate::block::{Contents, Opener};

/// The callout `opener` opens, holding `contents`; what is wrong with its
/// arguments goes to `out`.
pub(crate) fn callout(opener: Opener, contents: Contents, out: &mut Vec<Diagnostic>) -> BlockKind {
    let kind = kind(&opener, out);
    let Contents { title, blocks } = contents;
    BlockKind::Container { kind, title, label: opener.label, blocks }
}

/// The kind `opener`'s arguments name: one word, alone. `None` when they
/// name none.
fn kind(opener: &Opener, out: &mut Vec<Diagnostic>) -> Option<ContainerKind> {
    let mut args = opener.args.iter();
    let kind = match args.next() {
        Some(Arg { key: None, value: Value { kind: ValueKind::Name(name), span }, .. }) => {
            let kind = ContainerKind::from_name(name);
            if kind.is_none() {
                out.push(Diagnostic::error(span.clone(), format!("there is no `@callout({name})`")).help(kinds()));
            }
            kind
        }
        first => {
            let at = first.map_or(&opener.opening, |a| &a.span);
            out.push(Diagnostic::error(at.clone(), "a callout starts with its kind: `@callout(note)`").help(kinds()));
            None
        }
    };
    for arg in args {
        let d = Diagnostic::error(arg.span.clone(), "a callout takes its kind only");
        out.push(d.help("write its title on the line after, as `@title(…)`"));
    }
    kind
}

/// The kinds of callout, for help.
fn kinds() -> String {
    format!("the kinds are {}", ContainerKind::ALL.map(|k| k.name()).join(", "))
}
