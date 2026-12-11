//! What may be written in each kind of place, from rinc's tables and the
//! document's semantics, in table or document order.

use rinc::Analysis;
use rinc::ast::{BlockKind, ValueKind, each_block, plain_text};
use rinc::commands::{COMMANDS, Command, Place, Syntax};
use rinc::math::library::{Class, NAMED};
use rinc::semantics::Refers;
use rinc::sources::{FIELDS, FieldKind, LOCATORS, PERSON_NAMES, TYPES};

use crate::Kind;
use crate::context::Slot;

/// Something that may be written, before it is matched and placed.
pub(crate) struct Candidate {
    /// What the typed text is matched against.
    pub name: String,
    pub label: String,
    pub detail: String,
    pub kind: Kind,
    /// Its name as written, without what [`Form`] adds.
    pub insert: String,
    pub form: Form,
}

/// What follows a name when it is written in full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// Nothing: a label, a source, a value.
    Plain,
    /// `(…)`, the caret inside: `@cite()`.
    Call,
    /// `()`, the caret after: `@references()`.
    Empty,
    /// `=`, the caret after: `page=`.
    Key,
    /// `(…)` holding these arguments, the caret after: `@end(chart)`.
    With(&'static str),
}

impl Form {
    /// What replaces the token, and where the caret goes from its start,
    /// when `name` is accepted before the text `after`. Delimiters that
    /// already follow aren't written again; the caret goes past them.
    pub fn written(self, name: &str, after: &str) -> (String, usize) {
        let n = name.len();
        match self {
            Form::Plain => (name.to_owned(), n),
            Form::Call if after.starts_with('(') => (name.to_owned(), n + 1),
            Form::Call => (format!("{name}()"), n + 1),
            Form::Empty if after.starts_with("()") => (name.to_owned(), n + 2),
            Form::Empty if after.starts_with('(') => (name.to_owned(), n + 1),
            Form::Empty => (format!("{name}()"), n + 2),
            Form::Key if after.starts_with('=') => (name.to_owned(), n + 1),
            Form::Key => (format!("{name}="), n + 1),
            // Arguments written already are kept, the caret in them.
            Form::With(_) if after.starts_with('(') => (name.to_owned(), n + 1),
            Form::With(args) => (format!("{name}({args})"), n + args.len() + 2),
        }
    }
}

/// What may be written at `slot`.
pub(crate) fn candidates(a: &Analysis, slot: &Slot) -> Vec<Candidate> {
    match slot {
        Slot::Commands { line, sources, within } => {
            let mut out = commands(|c| match c.place {
                Place::Text => true,
                // `@end(…)` closes a command block: it is offered in one's body.
                Place::Line => *line && c.name != "end" && (c.syntax != Syntax::Declaration || *sources),
                Place::Block => *line,
                Place::Body(b) => *line && within.is_some_and(|w| w.first && w.name == b),
                Place::Field => false,
            });
            out.extend(within.filter(|_| *line).and_then(|w| closer(w.name)));
            out
        }
        Slot::NameCall => commands(|c| c.place == Place::Field && matches!(c.syntax, Syntax::Keyed | Syntax::Name)),
        Slot::Format => commands(|c| c.place == Place::Field && c.syntax == Syntax::Text),
        Slot::Math => math(),
        Slot::Label => labels(a),
        Slot::Source => sources(a),
        Slot::Locator(used) => keys(LOCATORS.iter().map(|l| (l.0, "where in the source")), used),
        Slot::Field(used) => keys(FIELDS.iter().map(|f| (f.name, f.example)), used),
        Slot::Keys(table, used) => keys(table.iter().copied(), used),
        Slot::Body(block) => {
            let mut out = commands(|c| c.place == Place::Body(block));
            out.extend(closer(block));
            out
        }
        Slot::PersonKey(used) => keys(PERSON_NAMES.iter().map(|&n| (n, "a name, as a string")), used),
        Slot::Type => TYPES
            .iter()
            .map(|&t| Candidate {
                name: t.to_owned(),
                label: t.to_owned(),
                detail: "a kind of work".to_owned(),
                kind: Kind::Value,
                insert: t.to_owned(),
                form: Form::Plain,
            })
            .collect(),
        Slot::Anchor => anchors(a),
        Slot::Nothing => Vec::new(),
    }
}

/// The closer of the command block `block`, written in full: only
/// `@end(chart)` closes a chart.
fn closer(block: &'static str) -> Option<Candidate> {
    rinc::commands::command("end").map(|end| Candidate {
        name: end.name.to_owned(),
        label: format!("@end({block})"),
        detail: end.summary.to_owned(),
        kind: Kind::Command,
        insert: "@end".to_owned(),
        form: Form::With(block),
    })
}

/// The commands `valid` keeps, as `@name`.
fn commands(valid: impl Fn(&Command) -> bool) -> Vec<Candidate> {
    COMMANDS
        .iter()
        .filter(|c| valid(c))
        .map(|c| Candidate {
            name: c.name.to_owned(),
            label: format!("@{}", c.name),
            detail: c.summary.to_owned(),
            kind: Kind::Command,
            insert: format!("@{}", c.name),
            form: if c.syntax == Syntax::Nothing { Form::Empty } else { Form::Call },
        })
        .collect()
}

/// The math library's names; a structure takes `(…)`.
fn math() -> Vec<Candidate> {
    NAMED
        .iter()
        .map(|e| {
            let (detail, form) = match e.class {
                Class::Structure(s) => (s.usage(e.name), Form::Call),
                _ => (e.text.to_owned(), Form::Plain),
            };
            Candidate {
                name: e.name.to_owned(),
                label: format!("@{}", e.name),
                detail,
                kind: Kind::Math,
                insert: format!("@{}", e.name),
                form,
            }
        })
        .collect()
}

/// `keys` not already `used`, each written with its `=`.
fn keys<'a>(keys: impl Iterator<Item = (&'a str, &'a str)>, used: &[String]) -> Vec<Candidate> {
    keys.filter(|(k, _)| !used.iter().any(|u| u == k))
        .map(|(k, detail)| Candidate {
            name: k.to_owned(),
            label: k.to_owned(),
            detail: detail.to_owned(),
            kind: Kind::Key,
            insert: k.to_owned(),
            form: Form::Key,
        })
        .collect()
}

/// Every label, in document order, with its number or title.
fn labels(a: &Analysis) -> Vec<Candidate> {
    let mut targets: Vec<_> = a.semantics().targets().iter().collect();
    targets.sort_by_key(|t| t.at);
    targets
        .into_iter()
        .map(|t| Candidate {
            name: t.label.clone(),
            label: t.label.clone(),
            detail: match &t.refers {
                Refers::Number { number, .. } => number.iter().map(u32::to_string).collect::<Vec<_>>().join("."),
                Refers::Title(title) => title.clone(),
            },
            kind: Kind::Label,
            insert: t.label.clone(),
            form: Form::Plain,
        })
        .collect()
}

/// The declared sources, in the order they are declared, with their titles.
fn sources(a: &Analysis) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    each_block(&a.document().blocks, &mut |b| {
        let BlockKind::Source(s) = &b.kind else { return };
        if s.id.is_empty() || out.iter().any(|c| c.name == s.id) {
            return;
        }
        let title = s.fields.iter().find(|f| f.key.as_deref() == Some("title")).map(|f| match &f.value.kind {
            ValueKind::Str(t) => t.clone(),
            ValueKind::Format(inlines) => plain_text(inlines),
            _ => String::new(),
        });
        out.push(Candidate {
            name: s.id.clone(),
            label: s.id.clone(),
            detail: title.unwrap_or_default(),
            kind: Kind::Source,
            insert: s.id.clone(),
            form: Form::Plain,
        });
    });
    out
}

/// The headings a link can go to, in document order, with their titles.
fn anchors(a: &Analysis) -> Vec<Candidate> {
    let blocks = &a.document().blocks;
    a.semantics()
        .anchors()
        .iter()
        .filter_map(|anchor| {
            let id = anchor.id()?;
            let i = blocks.partition_point(|b| b.span.start < anchor.at);
            let title = match blocks.get(i).map(|b| &b.kind) {
                Some(BlockKind::Heading { content, .. }) => plain_text(content),
                _ => String::new(),
            };
            Some(Candidate {
                name: id.to_owned(),
                label: id.to_owned(),
                detail: title,
                kind: Kind::Anchor,
                insert: id.to_owned(),
                form: Form::Plain,
            })
        })
        .collect()
}

/// Whether a field takes names: `authors=[…]`.
pub(crate) fn takes_names(key: &str) -> bool {
    FIELDS.iter().any(|f| f.name == key && f.kind == FieldKind::Names)
}

/// The kind of value the field `key` takes.
pub(crate) fn field_kind(key: &str) -> Option<FieldKind> {
    FIELDS.iter().find(|f| f.name == key).map(|f| f.kind)
}
