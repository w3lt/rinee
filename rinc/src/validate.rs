//! Rin's structural invariants of an [`Analysis`]: what the code that
//! lowers and renders a document relies on, checked rather than assumed.
//! [`analyze`](crate::analyze) always makes an analysis that holds them; one
//! decoded from bytes is checked with [`Analysis::validate`] before use.
//!
//! A valid analysis is structurally sound. It isn't necessarily what
//! `analyze` makes of its text, and nothing that reads it needs it to be.

use std::collections::{HashMap, HashSet};

use crate::analysis::Analysis;
use crate::ast::{
    Arg, Block, BlockKind, Caption, Document, Inline, InlineKind, Span, Table, TableContent, Value, ValueKind,
    each_block, each_inline,
};
use crate::front_matter::FONT_SIZES;
use crate::math::ast::{Expr, ExprKind};
use crate::math::{Parsed, Standalone};
use crate::semantics::{Kind, Refers, Semantics};

/// An invariant an analysis breaks, and where.
#[derive(Clone, Debug, PartialEq)]
pub enum Invalid {
    /// A span reversed, off a character, or outside the text or the node
    /// that holds it.
    Span(Span),
    /// Nodes side by side that overlap or are out of order: the second.
    Order(Span),
    /// A heading's level outside 1 to 6: the heading's span.
    HeadingLevel(Span),
    /// A table's grid that breaks an invariant of
    /// [`Grid::check`](crate::ast::Grid::check), or not one alignment a
    /// column: the table's span.
    Grid(Span),
    /// What a table's grid leaves out that a cell holds: its span.
    Omitted(Span),
    /// A citation naming no source: its span.
    EmptyCitation(Span),
    /// A formula whose source isn't the text it was written as: the
    /// formula's span in the document.
    FormulaSource(Span),
    /// A formula's span, or one of its diagnostics', outside its source or
    /// off a character there: the span, in the formula's source.
    FormulaSpan(Span),
    /// A numbered block that isn't where it says, or isn't of its kind, or
    /// one out of order or listed twice: where it says.
    Numbered(usize),
    /// A target whose label no block there carries, or one out of order or
    /// listed twice.
    Target(String),
    /// A footnote whose definition isn't where it says, one out of order or
    /// listed twice, or one numbered other than 1, 2, … in turn.
    Footnote(String),
    /// A citation that isn't where it says, or names a source the list
    /// doesn't hold there, or one out of order or listed twice: where it
    /// says.
    Citation(usize),
    /// A listed source not declared where it says, or listed twice.
    Listed(String),
    /// An anchor that isn't a heading's: where it says.
    Anchor(usize),
    /// A `fontsize` that isn't a number from 6 to 24.
    FontSize(f32),
    /// A plot's bound that isn't a finite number: its span.
    Bound(Span),
    /// A scope table that breaks an invariant of [`crate::scope::check`]:
    /// the index of the first scope that does.
    Scope(usize),
}

impl Analysis {
    /// Whether this analysis holds Rin's structural invariants: every span
    /// on characters of the text and inside the node holding it, nodes
    /// side by side in order, tables whose cells make a grid, formula
    /// spans inside their formula's source, semantic tables that name what
    /// the tree holds, front-matter values in their range, and a scope
    /// table that [`crate::scope::check`] accepts. The first invariant
    /// broken is the error.
    pub fn validate(&self) -> Result<(), Invalid> {
        let text = self.text();
        crate::scope::check(text, self.scopes()).map_err(Invalid::Scope)?;
        let doc = self.document();
        let all = 0..text.len();
        let tree = Tree { text };
        if let Some(fm) = &doc.front_matter {
            tree.within(&fm.span, &all)?;
            for e in &fm.entries {
                tree.within(&e.value_span, &fm.span)?;
            }
        }
        for l in &doc.labels {
            tree.within(&l.span, &all)?;
        }
        for d in self.diagnostics() {
            tree.within(&d.span, &all)?;
        }
        tree.blocks(&doc.blocks, &all)?;
        semantics(doc, self.semantics())
    }
}

/// The checks of a tree over `text`.
struct Tree<'a> {
    text: &'a str,
}

impl Tree<'_> {
    /// `span` is ordered, on characters, and inside `parent`.
    fn within(&self, span: &Span, parent: &Span) -> Result<(), Invalid> {
        let fits = span.start <= span.end && parent.start <= span.start && span.end <= parent.end;
        if fits && self.text.is_char_boundary(span.start) && self.text.is_char_boundary(span.end) {
            Ok(())
        } else {
            Err(Invalid::Span(span.clone()))
        }
    }

    /// Each span inside `parent`, each after the one before.
    fn in_order<'s>(&self, spans: impl IntoIterator<Item = &'s Span>, parent: &Span) -> Result<(), Invalid> {
        let mut end = parent.start;
        for s in spans {
            self.within(s, parent)?;
            if s.start < end {
                return Err(Invalid::Order(s.clone()));
            }
            end = s.end;
        }
        Ok(())
    }

    /// A figure's or a chart's caption, inside its block's `span`.
    /// What a plot's spans hold, in block `span`.
    fn plot(&self, p: &crate::ast::Plot, span: &Span) -> Result<(), Invalid> {
        let bounds = [&p.xmin, &p.xmax, &p.ymin, &p.ymax].into_iter().flatten();
        for b in bounds.clone() {
            if crate::args::finite(&b.value).is_none() {
                return Err(Invalid::Bound(b.span.clone()));
            }
        }
        let quoted = p.xlabel.iter().chain(&p.ylabel).map(|q| &q.span);
        let sizes = p.width.iter().chain(&p.height).map(|s| &s.span);
        for s in bounds.map(|b| &b.span).chain(quoted).chain(sizes) {
            self.within(s, span)?;
        }
        self.caption(p.caption.as_ref(), span)?;
        self.in_order(p.functions.iter().map(|d| &d.span), span)?;
        for d in &p.functions {
            if self.text[d.span.clone()] != *d.math {
                return Err(Invalid::FormulaSource(d.span.clone()));
            }
            formula_spans(&d.math, &d.formula)?;
        }
        Ok(())
    }

    fn caption(&self, caption: Option<&Caption>, span: &Span) -> Result<(), Invalid> {
        match caption {
            Some(Caption::Format { inlines, span: c }) => {
                self.within(c, span)?;
                self.inlines(inlines, c)
            }
            Some(Caption::Text { span: c, .. }) => self.within(c, span),
            None => Ok(()),
        }
    }

    fn blocks(&self, blocks: &[Block], parent: &Span) -> Result<(), Invalid> {
        self.in_order(blocks.iter().map(|b| &b.span), parent)?;
        blocks.iter().try_for_each(|b| self.block(b))
    }

    fn block(&self, b: &Block) -> Result<(), Invalid> {
        let span = &b.span;
        match &b.kind {
            BlockKind::Paragraph(inlines) => self.inlines(inlines, span),
            BlockKind::Heading { level, content, .. } => {
                if !(1..=6).contains(level) {
                    return Err(Invalid::HeadingLevel(span.clone()));
                }
                self.inlines(content, span)
            }
            BlockKind::Figure(f) => {
                self.within(&f.path_span, span)?;
                for s in f.width.iter().chain(&f.height) {
                    self.within(&s.span, span)?;
                }
                self.caption(f.caption.as_ref(), span)
            }
            BlockKind::Chart(c) => {
                let quoted =
                    c.axis.iter().map(|a| &a.column().span).chain(c.xlabel.iter().chain(&c.ylabel).map(|q| &q.span));
                let sizes = c.width.iter().chain(&c.height).map(|s| &s.span);
                for s in std::iter::once(&c.path_span).chain(quoted).chain(sizes) {
                    self.within(s, span)?;
                }
                self.caption(c.caption.as_ref(), span)?;
                self.in_order(c.series.iter().map(|s| &s.span), span)?;
                for s in &c.series {
                    let color = s.color.iter().map(|(_, c)| c);
                    for part in std::iter::once(&s.column.span).chain(s.label.iter().map(|q| &q.span)).chain(color) {
                        self.within(part, &s.span)?;
                    }
                }
                Ok(())
            }
            // Apart: its frame is not in every nested block's.
            BlockKind::Plot(p) => self.plot(p, span),
            BlockKind::CodeBlock { code_span, .. } => self.within(code_span, span),
            BlockKind::MathBlock { math, content, formula, .. } => {
                self.within(content, span)?;
                if self.text[content.clone()] != *math {
                    return Err(Invalid::FormulaSource(span.clone()));
                }
                formula_spans(math, formula)
            }
            BlockKind::Quote(blocks) | BlockKind::FootnoteDef { blocks, .. } => self.blocks(blocks, span),
            BlockKind::List(list) => {
                self.in_order(list.items.iter().map(|i| &i.span), span)?;
                for item in &list.items {
                    self.within(&item.marker, &item.span)?;
                    self.blocks(&item.blocks, &(item.marker.end..item.span.end))?;
                }
                Ok(())
            }
            BlockKind::DefList(items) => {
                let mut end = span.start;
                for item in items {
                    let parts = std::iter::once(&item.term.span).chain(item.defs.iter().map(|d| &d.span));
                    self.in_order(parts, &(end..span.end))?;
                    self.block(&item.term)?;
                    for d in &item.defs {
                        self.within(&d.marker, &d.span)?;
                        self.blocks(&d.blocks, &(d.marker.end..d.span.end))?;
                    }
                    end = item.defs.last().map_or(item.term.span.end, |d| d.span.end);
                }
                Ok(())
            }
            BlockKind::Table(t) => self.table(t, span),
            BlockKind::Container { title, blocks, .. } => {
                let Some(title) = title else { return self.blocks(blocks, span) };
                self.within(&title.span, span)?;
                self.inlines(&title.content, &title.span)?;
                // Its blocks follow its title.
                self.blocks(blocks, &(title.span.end..span.end))
            }
            BlockKind::Source(s) => {
                self.within(&s.id_span, span)?;
                self.args(&s.fields, span)
            }
            BlockKind::ThematicBreak | BlockKind::PageBreak | BlockKind::References => Ok(()),
        }
    }

    fn table(&self, t: &Table, span: &Span) -> Result<(), Invalid> {
        self.caption(t.caption.as_ref(), span)?;
        t.align_span.iter().try_for_each(|s| self.within(s, span))?;
        let grid = match &t.content {
            TableContent::Rows(grid) => grid,
            TableContent::File(file) => {
                self.within(&file.path_span, span)?;
                let Some(columns) = &file.columns else { return Ok(()) };
                if t.aligns.len() != columns.len() {
                    return Err(Invalid::Grid(span.clone()));
                }
                return self.in_order(columns.iter().map(|c| &c.span), span);
            }
        };
        if !grid.check() || t.aligns.len() != grid.columns {
            return Err(Invalid::Grid(span.clone()));
        }
        self.in_order(grid.rows.iter().map(|r| &r.span), span)?;
        for row in &grid.rows {
            self.in_order(row.cells.iter().map(|c| &c.extent), &row.span)?;
            for c in &row.cells {
                self.within(&c.span, &c.extent)?;
                self.inlines(&c.content, &c.span)?;
            }
        }
        self.in_order(&grid.omitted, span)?;
        // The cells are in order: only the last to start before its end can
        // meet one.
        let cells: Vec<&Span> = grid.cells().map(|c| &c.extent).collect();
        for o in &grid.omitted {
            let before = cells.partition_point(|c| c.start < o.end);
            if before > 0 && cells[before - 1].end > o.start {
                return Err(Invalid::Omitted(o.clone()));
            }
        }
        Ok(())
    }

    fn inlines(&self, inlines: &[Inline], parent: &Span) -> Result<(), Invalid> {
        self.in_order(inlines.iter().map(|i| &i.span), parent)?;
        inlines.iter().try_for_each(|i| self.inline(i))
    }

    fn inline(&self, i: &Inline) -> Result<(), Invalid> {
        let span = &i.span;
        match &i.kind {
            InlineKind::Code { content, .. } => self.within(content, span),
            InlineKind::Math { math, content, formula } => {
                self.within(content, span)?;
                if self.text[content.clone()] != *math {
                    return Err(Invalid::FormulaSource(span.clone()));
                }
                formula_spans(math, formula)
            }
            InlineKind::Cite(cited) => {
                if cited.is_empty() {
                    return Err(Invalid::EmptyCitation(span.clone()));
                }
                self.in_order(cited.iter().map(|c| &c.span), span)?;
                for c in cited {
                    self.within(&c.source_span, &c.span)?;
                    self.args(&c.args, &c.span)?;
                }
                Ok(())
            }
            _ => self.inlines(i.children(), span),
        }
    }

    fn args(&self, args: &[Arg], parent: &Span) -> Result<(), Invalid> {
        self.in_order(args.iter().map(|a| &a.span), parent)?;
        for a in args {
            self.value(&a.value, &a.span)?;
        }
        Ok(())
    }

    fn value(&self, v: &Value, parent: &Span) -> Result<(), Invalid> {
        self.within(&v.span, parent)?;
        match &v.kind {
            ValueKind::List(items) => {
                self.in_order(items.iter().map(|i| &i.span), &v.span)?;
                items.iter().try_for_each(|i| self.value(i, &v.span))
            }
            ValueKind::Call { args, .. } => self.args(args, &v.span),
            ValueKind::Format(inlines) => self.inlines(inlines, &v.span),
            ValueKind::Name(_) | ValueKind::Str(_) | ValueKind::Number(_) => Ok(()),
        }
    }
}

impl Standalone {
    /// Whether this formula holds Rin's invariants: every span of it, and
    /// of its diagnostics, inside its source and on characters there.
    pub fn validate(&self) -> Result<(), Invalid> {
        formula_spans(&self.source, &self.parsed)
    }
}

/// Every span of `formula`, and of its diagnostics, inside its source
/// `math` and on characters there.
fn formula_spans(math: &str, formula: &Parsed) -> Result<(), Invalid> {
    let ok = |s: &Span| {
        if s.start <= s.end && s.end <= math.len() && math.is_char_boundary(s.start) && math.is_char_boundary(s.end) {
            Ok(())
        } else {
            Err(Invalid::FormulaSpan(s.clone()))
        }
    };
    fn walk(e: &Expr, ok: &impl Fn(&Span) -> Result<(), Invalid>) -> Result<(), Invalid> {
        ok(&e.span)?;
        let one = |e: &Option<Box<Expr>>| e.as_deref().map_or(Ok(()), |e| walk(e, ok));
        match &e.kind {
            ExprKind::Juxt(items) => items.iter().try_for_each(|e| walk(e, ok)),
            ExprKind::Frac { num, den } | ExprKind::Apply { head: num, arg: den } => {
                walk(num, ok).and_then(|()| walk(den, ok))
            }
            ExprKind::Scripts { base, sub, sup } => walk(base, ok).and_then(|()| one(sub)).and_then(|()| one(sup)),
            ExprKind::Postfix { base, .. } | ExprKind::Group(base) => walk(base, ok),
            ExprKind::Signed { sign, operand } => ok(&sign.span).and_then(|()| walk(operand, ok)),
            ExprKind::Fenced { body, .. } | ExprKind::Differential(body) => one(body),
            ExprKind::Call { rows, .. } => rows.iter().flatten().try_for_each(|e| walk(e, ok)),
            ExprKind::Large { sub, sup, body, .. } => one(sub).and_then(|()| one(sup)).and_then(|()| walk(body, ok)),
            ExprKind::Infix { first, rest } => {
                one(first)?;
                rest.iter().try_for_each(|(op, e)| ok(&op.span).and_then(|()| walk(e, ok)))
            }
            ExprKind::Number(_)
            | ExprKind::Letter(_)
            | ExprKind::Symbol(_)
            | ExprKind::Text(_)
            | ExprKind::Escape(_)
            | ExprKind::Lone(_)
            | ExprKind::Error => Ok(()),
        }
    }
    formula.diagnostics.iter().try_for_each(|d| ok(&d.span))?;
    formula.formula.lines.iter().try_for_each(|l| walk(&l.expr, &ok))
}

/// The semantic tables name what the tree holds: each entry's block,
/// citation or source is where it says, and of its kind.
fn semantics(doc: &Document, s: &Semantics) -> Result<(), Invalid> {
    let mut starts: HashMap<usize, Vec<&Block>> = HashMap::new();
    each_block(&doc.blocks, &mut |b| starts.entry(b.span.start).or_default().push(b));
    let at =
        |at: usize, wanted: &dyn Fn(&Block) -> bool| starts.get(&at).is_some_and(|bs| bs.iter().any(|b| wanted(b)));
    let labels: HashSet<&str> = doc.labels.iter().map(|l| l.name.as_str()).collect();
    for n in s.numbered() {
        let of_kind = |b: &Block| match (n.kind, &b.kind) {
            (Kind::Heading, BlockKind::Heading { .. })
            | (Kind::Figure, BlockKind::Figure(_) | BlockKind::Chart(_) | BlockKind::Plot(_))
            | (Kind::Table, BlockKind::Table(_))
            | (Kind::Equation, BlockKind::MathBlock { .. }) => true,
            (Kind::Environment(k), BlockKind::Container { kind, .. }) => Some(k) == *kind,
            _ => false,
        };
        if n.number.is_empty() || !at(n.at, &of_kind) {
            return Err(Invalid::Numbered(n.at));
        }
    }
    // Each table looked up by binary search is sorted, each key once,
    // checked after its entries are.
    ascending(s.numbered(), |n| n.at, |n| Invalid::Numbered(n.at))?;
    for t in s.targets() {
        let labeled = |b: &Block| block_label(b) == Some(t.label.as_str());
        let numbered = match &t.refers {
            Refers::Number { number, .. } => !number.is_empty(),
            Refers::Title(_) => true,
        };
        if !labels.contains(t.label.as_str()) || !numbered || !at(t.at, &labeled) {
            return Err(Invalid::Target(t.label.clone()));
        }
    }
    ascending(s.targets(), |t| t.label.as_str(), |t| Invalid::Target(t.label.clone()))?;
    for f in s.footnotes() {
        let defines = |b: &Block| matches!(&b.kind, BlockKind::FootnoteDef { id, .. } if *id == f.id);
        if !at(f.definition.start, &|b| b.span == f.definition && defines(b)) {
            return Err(Invalid::Footnote(f.id.clone()));
        }
    }
    ascending(s.footnotes(), |f| f.id.as_str(), |f| Invalid::Footnote(f.id.clone()))?;
    // The numbered ones are numbered 1, 2, … in some order, each once.
    let mut numbers: Vec<(u32, &str)> = s.footnotes().iter().filter_map(|f| Some((f.number?, f.id.as_str()))).collect();
    numbers.sort_unstable();
    if let Some((&(_, id), _)) = numbers.iter().zip(1..).find(|&(&(n, _), want)| n != want) {
        return Err(Invalid::Footnote(id.to_owned()));
    }
    let mut ids = HashSet::new();
    for l in s.listed() {
        let declares = |b: &Block| matches!(&b.kind, BlockKind::Source(src) if src.id == l.id);
        if !ids.insert(l.id.as_str()) || !at(l.declaration, &declares) {
            return Err(Invalid::Listed(l.id.clone()));
        }
    }
    citations(doc, s)?;
    for a in s.anchors() {
        if !at(a.at, &|b| matches!(b.kind, BlockKind::Heading { .. })) {
            return Err(Invalid::Anchor(a.at));
        }
    }
    match s.settings().font_size {
        Some(size) if !FONT_SIZES.contains(&size) => Err(Invalid::FontSize(size)),
        _ => Ok(()),
    }
}

/// Each citation in the tables is one in the tree, of the same sources,
/// and resolves to the source listed where it says.
fn citations(doc: &Document, s: &Semantics) -> Result<(), Invalid> {
    let mut cites: HashMap<usize, &[crate::ast::Cited]> = HashMap::new();
    each_inline(&doc.blocks, &mut |i| {
        if let InlineKind::Cite(cited) = &i.kind {
            cites.insert(i.span.start, cited);
        }
    });
    for c in s.citations() {
        let written = cites
            .get(&c.at)
            .is_some_and(|w| w.len() == c.cited.len() && w.iter().zip(&c.cited).all(|(w, c)| w.source == c.id));
        let resolved = c.cited.iter().all(|cite| {
            cite.resolved.is_none_or(|r| {
                s.listed().get(r.position as usize).is_some_and(|l| l.id == cite.id && l.declaration == r.declaration)
            })
        });
        if !written || !resolved {
            return Err(Invalid::Citation(c.at));
        }
    }
    ascending(s.citations(), |c| c.at, |c| Invalid::Citation(c.at))
}

/// Whether `items` are in strictly ascending order of `key`; if not,
/// `invalid` of the first item not after the one before it.
fn ascending<'a, T, K: Ord>(
    items: &'a [T],
    key: impl Fn(&'a T) -> K,
    invalid: impl Fn(&T) -> Invalid,
) -> Result<(), Invalid> {
    match items.windows(2).find(|w| key(&w[0]) >= key(&w[1])) {
        Some(w) => Err(invalid(&w[1])),
        None => Ok(()),
    }
}

/// The label a block carries.
fn block_label(b: &Block) -> Option<&str> {
    match &b.kind {
        BlockKind::Heading { label, .. }
        | BlockKind::MathBlock { label, .. }
        | BlockKind::Container { label, .. }
        | BlockKind::Table(crate::ast::Table { label, .. }) => label.as_deref(),
        BlockKind::Figure(f) => f.label.as_deref(),
        BlockKind::Chart(c) => c.label.as_deref(),
        BlockKind::Plot(p) => p.label.as_deref(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze;
    use crate::ast::{CellPlace, Table, TableFile};

    const DOC: &str = "---\nnumbering: true\nfontsize: 11pt\n---\n@source(k, type=book, title=\"K\")\n\n\
# Intro {#sec}\n\nSee @ref(sec), @cite(k, page=\"2\") and $x^2$[^1].\n\n- item\n\n\
@table(caption=\"Cap\") {#tbl}\n@header(a; b)\n@row(1; 2; 3)\n@end(table)\n\n@math() {#eq}\n@alpha\n@end(math)\n\nTerm\n: Def\n\n[^1]: Note.\n";

    /// `DOC`'s analysis, which is valid, changed by `f`, then validated.
    fn broken(f: impl FnOnce(&mut Analysis)) -> Result<(), Invalid> {
        let mut a = analyze(DOC);
        assert_eq!(a.validate(), Ok(()));
        f(&mut a);
        a.validate()
    }

    /// `DOC`'s first top-level block of the kind `of` picks.
    fn block(a: &mut Analysis, of: fn(&BlockKind) -> bool) -> &mut Block {
        a.document.blocks.iter_mut().find(|b| of(&b.kind)).unwrap()
    }

    /// The rows of `t`, which has them.
    fn rows_of(t: &mut Table) -> &mut crate::ast::Grid {
        let TableContent::Rows(grid) = &mut t.content else { unreachable!() };
        grid
    }

    #[test]
    fn a_files_table_keeps_its_parts_inside_it() {
        let broken = |f: fn(&mut Table, &mut TableFile)| {
            let mut a = analyze("Text\n\n@table(\"a.csv\", columns=[\"x\", \"y\"], align=[left, right])");
            assert_eq!(a.validate(), Ok(()));
            let BlockKind::Table(t) = &mut a.document.blocks[1].kind else { unreachable!() };
            let mut file = t.file().unwrap().clone();
            f(t, &mut file);
            t.content = TableContent::File(file);
            a.validate()
        };
        assert_eq!(broken(|_, _| ()), Ok(()));
        assert_eq!(broken(|_, f| f.columns = None), Ok(()), "how many the file has isn't known");
        assert!(matches!(broken(|t, _| t.aligns.truncate(1)), Err(Invalid::Grid(_))));
        assert!(matches!(broken(|_, f| f.path_span = 0..1), Err(Invalid::Span(_))));
        assert!(matches!(broken(|t, _| t.align_span = Some(0..1)), Err(Invalid::Span(_))));
        assert!(matches!(broken(|_, f| f.columns.as_mut().unwrap().swap(0, 1)), Err(Invalid::Order(_))));
    }

    fn heading(k: &BlockKind) -> bool {
        matches!(k, BlockKind::Heading { .. })
    }

    fn paragraph(k: &BlockKind) -> bool {
        matches!(k, BlockKind::Paragraph(_))
    }

    /// The paragraph's inline the kind `of` picks.
    fn inline(a: &mut Analysis, of: fn(&InlineKind) -> bool) -> &mut Inline {
        let BlockKind::Paragraph(inlines) = &mut block(a, paragraph).kind else { unreachable!() };
        inlines.iter_mut().find(|i| of(&i.kind)).unwrap()
    }

    #[test]
    fn spans_are_ordered_on_characters_and_in_the_text() {
        let mut a = analyze("é");
        a.document.blocks[0].span = 0..1;
        assert_eq!(a.validate(), Err(Invalid::Span(0..1)));
        let len = DOC.len();
        let start = analyze(DOC).document.blocks[0].span.start;
        assert_eq!(broken(|a| a.document.blocks[0].span.end = len + 1), Err(Invalid::Span(start..len + 1)));
        let reversed = Span { start: 41, end: 40 };
        assert_eq!(broken(|a| a.document.blocks[0].span = reversed.clone()), Err(Invalid::Span(reversed)));
        assert_eq!(
            broken(|a| a.diagnostics.push(crate::Diagnostic::error(len..len + 1, "x"))),
            Err(Invalid::Span(len..len + 1))
        );
    }

    #[test]
    fn children_stay_inside_their_parents_and_in_order() {
        let mut want = 0..0;
        let got = broken(|a| {
            let end = block(a, heading).span.end;
            let BlockKind::Heading { content, .. } = &mut block(a, heading).kind else { unreachable!() };
            content[0].span.end = end + 1;
            want = content[0].span.clone();
        });
        assert_eq!(got, Err(Invalid::Span(want)));
        let mut want = 0..0;
        let got = broken(|a| {
            a.document.blocks.swap(1, 2);
            want = a.document.blocks[2].span.clone();
        });
        assert_eq!(got, Err(Invalid::Order(want)));
        let mut want = 0..0;
        let got = broken(|a| {
            let BlockKind::List(l) = &mut block(a, |k| matches!(k, BlockKind::List(_))).kind else { unreachable!() };
            l.items[0].marker.end = l.items[0].span.end + 1;
            want = l.items[0].marker.clone();
        });
        assert_eq!(got, Err(Invalid::Span(want)), "a list marker is in its item");
        let mut want = 0..0;
        let got = broken(|a| {
            let InlineKind::Cite(cited) = &mut inline(a, |k| matches!(k, InlineKind::Cite(_))).kind else {
                unreachable!()
            };
            cited[0].args[0].value.span.start -= 20;
            want = cited[0].args[0].value.span.clone();
        });
        assert_eq!(got, Err(Invalid::Span(want)), "an argument's value is in its argument");
    }

    #[test]
    fn headings_tables_and_citations_keep_their_shape() {
        let mut want = 0..0;
        let got = broken(|a| {
            let b = block(a, heading);
            want = b.span.clone();
            let BlockKind::Heading { level, .. } = &mut b.kind else { unreachable!() };
            *level = 7;
        });
        assert_eq!(got, Err(Invalid::HeadingLevel(want)));
        let mut want = 0..0;
        let got = broken(|a| {
            let b = block(a, |k| matches!(k, BlockKind::Table(_)));
            want = b.span.clone();
            let BlockKind::Table(t) = &mut b.kind else { unreachable!() };
            rows_of(t).rows[0].cells.pop();
        });
        assert_eq!(got, Err(Invalid::Grid(want)), "a row narrower than the others");
        let mut want = 0..0;
        let got = broken(|a| {
            let b = block(a, |k| matches!(k, BlockKind::Table(_)));
            want = b.span.clone();
            let BlockKind::Table(t) = &mut b.kind else { unreachable!() };
            rows_of(t).rows[0].cells[0].place = CellPlace::Joined { row: 7, column: 7 };
        });
        assert_eq!(got, Err(Invalid::Grid(want)), "a cell joined to none");
        // Changes a table so; returns its span and what validation says.
        let table = |f: fn(&mut Table)| {
            let mut span = 0..0;
            let got = broken(|a| {
                let b = block(a, |k| matches!(k, BlockKind::Table(_)));
                span = b.span.clone();
                let BlockKind::Table(t) = &mut b.kind else { unreachable!() };
                f(t);
            });
            (got, span)
        };
        let (got, span) = table(|t| t.aligns.truncate(1));
        assert_eq!(got, Err(Invalid::Grid(span)), "a column without an alignment");
        let (got, _) = table(|t| {
            let cell = rows_of(t).rows[1].cells[1].span.clone();
            rows_of(t).omitted[0] = cell;
        });
        assert!(matches!(got, Err(Invalid::Omitted(_))), "{got:?}: left out, and a cell's");
        let (got, _) = table(|t| {
            let end = rows_of(t).rows[1].span.end;
            rows_of(t).omitted.insert(0, end..end);
        });
        assert!(matches!(got, Err(Invalid::Order(_))), "{got:?}: left out, and out of order");
        let (got, _) = table(|t| rows_of(t).rows[1].cells.swap(0, 1));
        assert!(matches!(got, Err(Invalid::Order(_))), "{got:?}: cells out of order");
        let (got, _) = table(|t| rows_of(t).rows[1].cells[0].span.end += 1);
        assert!(matches!(got, Err(Invalid::Span(_))), "{got:?}: a cell's text outside it");
        let mut want = 0..0;
        let got = broken(|a| {
            let i = inline(a, |k| matches!(k, InlineKind::Cite(_)));
            want = i.span.clone();
            i.kind = InlineKind::Cite(Vec::new());
        });
        assert_eq!(got, Err(Invalid::EmptyCitation(want)));
    }

    #[test]
    fn formula_spans_stay_in_their_formula() {
        let got = broken(|a| {
            let InlineKind::Math { formula, .. } = &mut inline(a, |k| matches!(k, InlineKind::Math { .. })).kind else {
                unreachable!()
            };
            formula.formula.lines[0].expr.span = 0..4;
        });
        assert_eq!(got, Err(Invalid::FormulaSpan(0..4)), "`x^2` is 3 bytes");
        let got = broken(|a| {
            let BlockKind::MathBlock { formula, .. } = &mut block(a, |k| matches!(k, BlockKind::MathBlock { .. })).kind
            else {
                unreachable!()
            };
            formula.diagnostics.push(crate::Diagnostic::error(6..7, "x"));
        });
        assert_eq!(got, Err(Invalid::FormulaSpan(6..7)), "a diagnostic past `@alpha`");
    }

    #[test]
    fn a_formula_is_the_text_it_was_written_as() {
        let mut want = 0..0;
        let got = broken(|a| {
            let i = inline(a, |k| matches!(k, InlineKind::Math { .. }));
            want = i.span.clone();
            let InlineKind::Math { math, .. } = &mut i.kind else { unreachable!() };
            math.push('y');
        });
        assert_eq!(got, Err(Invalid::FormulaSource(want)));
        let mut want = 0..0;
        let got = broken(|a| {
            let b = block(a, |k| matches!(k, BlockKind::MathBlock { .. }));
            want = b.span.clone();
            let BlockKind::MathBlock { math, .. } = &mut b.kind else { unreachable!() };
            *math = "@beta".to_owned();
        });
        assert_eq!(got, Err(Invalid::FormulaSource(want)));
    }

    #[test]
    fn a_plots_bounds_are_finite_numbers() {
        let mut a = analyze("@plot(xmin=-5, xmax=5)\nf(x) = x\n@end(plot)\n");
        assert_eq!(a.validate(), Ok(()));
        for value in ["five", "1e999", ""] {
            let BlockKind::Plot(p) = &mut a.document.blocks[0].kind else { unreachable!() };
            p.xmax.as_mut().unwrap().value = value.to_owned();
            assert_eq!(a.validate(), Err(Invalid::Bound(20..21)), "{value:?}");
        }
    }

    #[test]
    fn the_semantic_tables_name_what_the_tree_holds() {
        let at = |a: &mut Analysis, of: fn(&BlockKind) -> bool| block(a, of).span.start;
        let mut want = 0;
        let got = broken(|a| {
            want = at(a, paragraph);
            a.semantics.numbered[0].at = want;
        });
        assert_eq!(got, Err(Invalid::Numbered(want)), "a paragraph isn't numbered");
        assert_eq!(broken(|a| a.semantics.numbered[0].kind = Kind::Figure), Err(Invalid::Numbered(a_heading_start())));
        assert_eq!(broken(|a| a.semantics.targets[0].label = "zzz".to_owned()), Err(Invalid::Target("zzz".to_owned())));
        assert_eq!(
            broken(|a| {
                let p = at(a, paragraph);
                a.semantics.targets.iter_mut().find(|t| t.label == "sec").unwrap().at = p;
            }),
            Err(Invalid::Target("sec".to_owned()))
        );
        assert_eq!(broken(|a| a.semantics.footnotes[0].definition.end -= 1), Err(Invalid::Footnote("1".to_owned())));
        assert_eq!(broken(|a| a.semantics.listed[0].declaration += 1), Err(Invalid::Listed("k".to_owned())));
        assert_eq!(
            broken(|a| a.semantics.listed.push(a.semantics.listed[0].clone())),
            Err(Invalid::Listed("k".to_owned())),
            "listed twice"
        );
        let mut want = 0;
        let got = broken(|a| {
            want = a.semantics.citations[0].at;
            a.semantics.citations[0].cited[0].resolved.as_mut().unwrap().position = 1;
        });
        assert_eq!(got, Err(Invalid::Citation(want)), "the list holds one source");
        let mut want = 0;
        let got = broken(|a| {
            want = a.semantics.citations[0].at + 1;
            a.semantics.citations[0].at = want;
        });
        assert_eq!(got, Err(Invalid::Citation(want)));
        let mut want = 0;
        let got = broken(|a| {
            want = at(a, paragraph);
            a.semantics.anchors[0].at = want;
        });
        assert_eq!(got, Err(Invalid::Anchor(want)));
        for size in [5.5, 24.5, f32::NAN, f32::INFINITY] {
            let got = broken(|a| a.semantics.settings.font_size = Some(size));
            assert!(matches!(got, Err(Invalid::FontSize(s)) if s.to_bits() == size.to_bits()), "{size}");
        }
    }

    /// The tables looked up by binary search are sorted, each key once.
    #[test]
    fn the_semantic_tables_are_in_order() {
        let mut want = 0;
        let got = broken(|a| {
            a.semantics.numbered.swap(0, 1);
            want = a.semantics.numbered[1].at;
        });
        assert_eq!(got, Err(Invalid::Numbered(want)));
        let mut want = String::new();
        let got = broken(|a| {
            a.semantics.targets.swap(0, 1);
            want = a.semantics.targets[1].label.clone();
        });
        assert_eq!(got, Err(Invalid::Target(want)));
        let got = broken(|a| a.semantics.footnotes.push(a.semantics.footnotes[0].clone()));
        assert_eq!(got, Err(Invalid::Footnote("1".to_owned())), "a footnote twice");
        let mut want = 0;
        let got = broken(|a| {
            want = a.semantics.citations[0].at;
            a.semantics.citations.push(a.semantics.citations[0].clone());
        });
        assert_eq!(got, Err(Invalid::Citation(want)), "a citation twice");
    }

    /// Footnotes are numbered 1, 2, … in some order: export sizes its list
    /// of notes by the greatest.
    #[test]
    fn footnotes_are_numbered_from_one_without_gaps() {
        for number in [0, 2, u32::MAX] {
            let got = broken(|a| a.semantics.footnotes[0].number = Some(number));
            assert_eq!(got, Err(Invalid::Footnote("1".to_owned())), "{number}");
        }
        assert_eq!(broken(|a| a.semantics.footnotes[0].number = None), Ok(()), "a footnote nothing refers to");
    }

    fn a_heading_start() -> usize {
        let mut a = analyze(DOC);
        block(&mut a, heading).span.start
    }
}
