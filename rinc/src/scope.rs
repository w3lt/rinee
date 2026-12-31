//! Scopes: the regions of a document whose content a grammar of their own
//! reads, independently of the scope around them.
//!
//! The document is the root scope. Every construct between a pair of Rin's
//! delimiters is a scope, an unclosed one included: code, math, a
//! callout, a command's arguments (a figure's too), a string, a style,
//! a link's text and its destination, a formula's brackets. Structure (paragraphs, list
//! items, quotes, table cells) is not.
//!
//! - **Isolation.** A scope's grammar reads its content; the scope around
//!   it hands over at the opener and goes on after the scope ends, without
//!   reading what it holds. A scope's delimiters, and the metadata written
//!   with them (a label), belong to the scope around it.
//! - **Boundaries.** An inline scope ends at its closer or at the end of
//!   its line; a block scope at its closer, or before the line closing a
//!   block around it, or at the end of the document. A scope that isn't
//!   closed runs to that boundary (an inline one past the spaces ending the
//!   line), and until then the scope around it can't close. In code only
//!   its own closer is a boundary: a line closing another block is code.
//! - **Recognition.** An eager opener opens a scope by itself. A lookahead
//!   opener is one only when the whole construct follows; paired
//!   delimiters (styles, colors, a link's brackets, a formula's brackets)
//!   are paired once the scope around them has ended, and those left
//!   unpaired are content. See [`Recognition`].
//!
//! [`analyze`](crate::analyze) records every scope in one table, in
//! document order, the root first: see [`Analysis::scopes`] and
//! [`Analysis::scope_at`].
//!
//! [`Analysis::scopes`]: crate::Analysis::scopes
//! [`Analysis::scope_at`]: crate::Analysis::scope_at

use crate::Diagnostic;
use crate::ast::Span;

/// A scope's index in its analysis's table. The root's is 0.
pub type ScopeId = usize;

/// The root scope's index.
pub const ROOT: ScopeId = 0;

/// A scope: where its delimiters are and what lies between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub kind: ScopeKind,
    /// The scope holding it; `None` for the root.
    pub parent: Option<ScopeId>,
    /// The opening delimiter, without metadata. Empty for the root.
    pub open: Span,
    /// What its grammar reads. For a scope whose delimiters are lines of
    /// their own (see [`ScopeKind::is_line_delimited`]), the lines between
    /// them; without one, empty at the start of the closing line.
    pub content: Span,
    /// The closing delimiter, without metadata; `None` when nothing closes
    /// it (and for the root, which has none).
    pub close: Option<Span>,
}

impl Scope {
    /// Where its delimiters end: its whole extent, from its opener.
    pub fn end(&self) -> usize {
        self.close.as_ref().map_or(self.content.end, |c| c.end)
    }

    /// Whether it was opened and never closed.
    pub fn is_unclosed(&self) -> bool {
        self.kind != ScopeKind::Root && self.close.is_none()
    }

    /// Whether position `pos` (a place between characters of `text`) is in
    /// it: in its content, but not on the lines of its delimiters.
    pub fn holds(&self, text: &str, pos: usize) -> bool {
        if pos < self.content.start || pos > self.content.end {
            return false;
        }
        if !self.kind.is_line_delimited() {
            return true;
        }
        let opener_line_end = text[self.open.end..].find('\n').map_or(text.len(), |e| self.open.end + e);
        pos > opener_line_end && self.close.as_ref().is_none_or(|c| pos < c.start)
    }
}

/// What kind of scope: which construct, and so which grammar reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopeKind {
    /// The document.
    Root,
    /// `---` … `---` on the first line: `key: value` lines.
    FrontMatter,
    /// `@code(lang)` … `@end(code)`: the code.
    CodeBlock,
    /// `@math()` … `@end(math)`: a math block's body.
    MathBlock,
    /// `@callout(kind)` … `@end(callout)`: a callout's blocks.
    Container,
    /// `@title(…)` in a callout: its title, Rin text.
    Title,
    /// `@source(…)`.
    Source,
    /// `@img(…)`: a figure's arguments.
    Figure,
    /// `@references()`.
    References,
    /// A command block's arguments: `@chart(…)`'s, from its `(`. They are
    /// written with the block's opener, so they belong to the scope
    /// around the block.
    BlockArguments,
    /// `@chart(…)` … `@end(chart)`: a chart's series, a line each.
    Chart,
    /// `@bar(…)`, `@line(…)`, `@pie(…)` in a chart: a series' arguments.
    Series,
    /// `@plot(…)` … `@end(plot)`: a plot's functions, a formula a line.
    Plot,
    /// `@table(…)` … `@end(table)`: a table's rows.
    Table,
    /// `@header(…)`, `@row(…)` in a table: a row's cells, Rin text. Cells
    /// are structure.
    Row,
    /// `@cite(…)`.
    Citation,
    /// `@ref(…)`.
    Reference,
    /// `"…"` in arguments, or a link's title.
    String,
    /// `[…]` in arguments.
    List,
    /// `@person(…)`, `@org(…)` in arguments.
    Call,
    /// `@format(…)`: Rin text in arguments.
    Format,
    /// `` `code` ``.
    Code,
    /// `$math$`.
    Math,
    /// `*…*`
    Emphasis,
    /// `**…**`
    Strong,
    /// `~~…~~`
    Strike,
    /// `==…==`
    Highlight,
    /// `~…~`
    Subscript,
    /// `^…^`
    Superscript,
    /// `{red}…{/}`
    Color,
    /// A link's text: `[…]`.
    LinkText,
    /// A link's `(address "title")`.
    Destination,
    /// `<https://…>`
    Autolink,
    /// `"…"` in math.
    MathText,
    /// `(…)`, `[…]`, `{…}` in math, closed by any of `)`, `]`, `}`.
    MathBrackets,
    /// `@(…)` in math.
    MathGroup,
    /// A structure's arguments in math: `@sqrt(…)`.
    MathArguments,
}

/// Where a scope ends, when nothing closes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// The document: from its start to its end.
    Root,
    /// At its closer, or the end of its line's text, or of the scope
    /// holding it.
    Inline,
    /// At its closer, or the end of the scope holding it.
    Block,
}

/// How a scope's opener is recognized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recognition {
    /// The opener alone opens it, closed or not.
    Eager,
    /// The opener opens it only if the whole construct follows; else the
    /// opener is content.
    Lookahead,
    /// Its delimiters are its parent grammar's, paired once the parent's
    /// scope has ended: each closer with the innermost open opener it may
    /// close. Delimiters left unpaired are content.
    Paired,
}

/// Which grammar reads a scope's content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grammar {
    /// Rin's blocks.
    Blocks,
    /// Rin's text: styles, code, math, links, commands.
    Text,
    /// Taken as written (strings and math text read `\"` and `\\`).
    Literal,
    /// `key: value` lines.
    FrontMatter,
    /// Rin math.
    Math,
    /// A command's arguments.
    Arguments,
    /// A label.
    Label,
    /// A chart's series, a line each.
    Series,
    /// A table's rows.
    Rows,
    /// An address, and a title.
    Address,
}

impl ScopeKind {
    pub const ALL: [ScopeKind; 37] = {
        use ScopeKind::*;
        [
            Root,
            FrontMatter,
            CodeBlock,
            MathBlock,
            Container,
            Title,
            Source,
            Figure,
            References,
            BlockArguments,
            Chart,
            Series,
            Plot,
            Table,
            Row,
            Citation,
            Reference,
            String,
            List,
            Call,
            Format,
            Code,
            Math,
            Emphasis,
            Strong,
            Strike,
            Highlight,
            Subscript,
            Superscript,
            Color,
            LinkText,
            Destination,
            Autolink,
            MathText,
            MathBrackets,
            MathGroup,
            MathArguments,
        ]
    };

    pub const fn class(self) -> Class {
        use ScopeKind::*;
        match self {
            Root => Class::Root,
            FrontMatter | CodeBlock | MathBlock | Container | Source | Figure | BlockArguments | Chart | Series
            | Plot | Table | Row | List | Call | MathBrackets | MathGroup | MathArguments => Class::Block,
            Title | References | Citation | Reference | String | Format | Code | Math | Emphasis | Strong | Strike
            | Highlight | Subscript | Superscript | Color | LinkText | Destination | Autolink | MathText => {
                Class::Inline
            }
        }
    }

    /// How its opener is recognized; `None` for the root.
    pub const fn recognition(self) -> Option<Recognition> {
        use ScopeKind::*;
        Some(match self {
            Root => return None,
            CodeBlock | MathBlock | Container | Title | Source | Figure | References | BlockArguments | Chart
            | Series | Plot | Table | Row | Citation | Reference | String | List | Call | Format | Code | Math
            | MathText => Recognition::Eager,
            FrontMatter | Destination | Autolink => Recognition::Lookahead,
            Emphasis | Strong | Strike | Highlight | Subscript | Superscript | Color | LinkText | MathBrackets
            | MathGroup | MathArguments => Recognition::Paired,
        })
    }

    pub const fn grammar(self) -> Grammar {
        use ScopeKind::*;
        match self {
            Root | Container => Grammar::Blocks,
            Title | Row | Format | Emphasis | Strong | Strike | Highlight | Subscript | Superscript | Color
            | LinkText => Grammar::Text,
            Table => Grammar::Rows,
            CodeBlock | Code | String | MathText => Grammar::Literal,
            FrontMatter => Grammar::FrontMatter,
            MathBlock | Plot | Math | MathBrackets | MathGroup | MathArguments => Grammar::Math,
            Source | Figure | References | BlockArguments | Series | Citation | List | Call => Grammar::Arguments,
            Chart => Grammar::Series,
            Reference => Grammar::Label,
            Destination | Autolink => Grammar::Address,
        }
    }

    /// Whether its opener and closer are lines of their own, at the
    /// margin; the rest of those lines is metadata.
    pub const fn is_line_delimited(self) -> bool {
        matches!(
            self,
            Self::FrontMatter
                | Self::CodeBlock
                | Self::MathBlock
                | Self::Container
                | Self::Chart
                | Self::Plot
                | Self::Table
        )
    }

    /// Whether a scope of this kind may hold one of `child`'s.
    pub const fn permits(self, child: ScopeKind) -> bool {
        use ScopeKind::*;
        let in_text = matches!(
            child,
            Code | Math
                | Citation
                | Reference
                | Emphasis
                | Strong
                | Strike
                | Highlight
                | Subscript
                | Superscript
                | Color
                | LinkText
                | Destination
                | Autolink
        );
        let in_math = matches!(child, MathText | MathBrackets | MathGroup | MathArguments);
        let in_arguments = matches!(child, String | List | Call | Format);
        let blocks = matches!(child, CodeBlock | Source | Figure | References);
        let command_block = matches!(child, BlockArguments | MathBlock | Chart | Plot | Table | Container);
        match self {
            Root => in_text || blocks || command_block || matches!(child, FrontMatter),
            Container => in_text || blocks || command_block || matches!(child, Title),
            Title | Row | Format => in_text,
            Chart => matches!(child, Series),
            Table => matches!(child, Row),
            Emphasis | Strong | Strike | Highlight | Subscript | Superscript | Color => in_text,
            // Links hold no links.
            LinkText => in_text && !matches!(child, LinkText | Autolink),
            MathBlock | Plot | Math | MathBrackets | MathGroup | MathArguments => in_math,
            Source | Figure | BlockArguments | Series | Citation | List | Call => in_arguments,
            Destination => matches!(child, String),
            FrontMatter | CodeBlock | References | Reference | String | Code | Autolink | MathText => false,
        }
    }
}

/// What parsing records: scopes, in any order until [`link`] orders
/// them, and diagnostics.
#[derive(Debug, Default)]
pub(crate) struct Out {
    pub scopes: Vec<Scope>,
    pub diagnostics: Vec<Diagnostic>,
    /// The labels given, in the order read.
    pub labels: Vec<crate::ast::Label>,
}

/// How much an [`Out`] held, to go back to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    scopes: usize,
    diagnostics: usize,
}

impl Out {
    pub fn mark(&self) -> Mark {
        Mark { scopes: self.scopes.len(), diagnostics: self.diagnostics.len() }
    }

    /// The diagnostics made since `mark`.
    pub fn diagnostics_since(&self, mark: Mark) -> &[Diagnostic] {
        &self.diagnostics[mark.diagnostics..]
    }

    /// Where the first scope recorded since `mark` that nothing closes
    /// opens, if one does.
    pub fn unclosed_since(&self, mark: Mark) -> Option<usize> {
        self.scopes[mark.scopes..].iter().filter(|s| s.is_unclosed()).map(|s| s.open.start).min()
    }

    /// Forgets the diagnostics made since `mark`: what an unclosed scope
    /// holds isn't checked further.
    pub fn forget_diagnostics(&mut self, mark: Mark) {
        self.diagnostics.truncate(mark.diagnostics);
    }

    pub fn report(&mut self, d: Diagnostic) {
        self.diagnostics.push(d);
    }

    /// Records a scope; [`link`] finds its parent.
    pub fn scope(&mut self, kind: ScopeKind, open: Span, content: Span, close: Option<Span>) {
        self.scopes.push(Scope { kind, parent: None, open, content, close });
    }
}

/// Orders `scopes` (the root among them) by where their content starts,
/// which puts each after the scope holding it, and gives each its parent.
pub(crate) fn link(scopes: &mut [Scope]) {
    // Recorded nearly in order: only paired scopes, made once what they
    // hold is read, come late.
    scopes.sort_by_key(|s| (s.content.start, std::cmp::Reverse(s.content.end)));
    let mut stack: Vec<ScopeId> = Vec::new();
    for i in 0..scopes.len() {
        while let Some(&top) = stack.last() {
            let (t, s) = (&scopes[top], &scopes[i]);
            if t.content.start <= s.open.start && s.end() <= t.content.end {
                break;
            }
            stack.pop();
        }
        scopes[i].parent = stack.last().copied();
        stack.push(i);
    }
}

/// The innermost scope of `scopes` (ordered and linked) holding `pos`.
pub(crate) fn at(scopes: &[Scope], text: &str, pos: usize) -> ScopeId {
    // The last scope whose content starts at or before `pos`: the scope
    // holding `pos` is it or one of its ancestors.
    let mut id = scopes.partition_point(|s| s.content.start <= pos).saturating_sub(1);
    loop {
        let s = &scopes[id];
        if s.holds(text, pos) {
            return id;
        }
        match s.parent {
            Some(p) => id = p,
            None => return ROOT,
        }
    }
}

/// An invariant the scope table of `text` breaks: the index of the first
/// scope that breaks one.
///
/// The root is first, holding all of `text`. Every other scope has a
/// parent before it that permits its kind, and lies inside the parent's
/// content; scopes are in order of their content's start, and those side
/// by side don't overlap. A scope's delimiters and content are in order and
/// on characters; an inline scope stays on one line, and a line-delimited
/// one's delimiters start lines.
pub fn check(text: &str, scopes: &[Scope]) -> Result<(), ScopeId> {
    let root = Scope { kind: ScopeKind::Root, parent: None, open: 0..0, content: 0..text.len(), close: None };
    if scopes.first() != Some(&root) {
        return Err(0);
    }
    let on = |at: usize| at <= text.len() && text.is_char_boundary(at);
    // Whether `s` comes after its parent's child before it, `(start, end)`:
    // wholly, or (for a line-delimited scope) with only its opener line,
    // whose metadata may hold scopes of the parent's, around it.
    let after = |s: &Scope, (start, end): (usize, usize)| {
        s.open.start >= end || (s.kind.is_line_delimited() && start >= s.open.end && s.content.start >= end)
    };
    // Where the last child seen of each scope starts and ends.
    let mut last_child = vec![(0usize, 0usize); scopes.len()];
    // Where each line break is: whether a span holds one is a search, not
    // a scan, however the spans nest.
    let breaks: Vec<usize> = text.bytes().enumerate().filter(|&(_, b)| b == b'\n').map(|(i, _)| i).collect();
    let holds_break =
        |span: Span| breaks.get(breaks.partition_point(|&b| b < span.start)).is_some_and(|&b| b < span.end);
    for (i, s) in scopes.iter().enumerate().skip(1) {
        let Some(p) = s.parent.filter(|&p| p < i) else { return Err(i) };
        let parent = &scopes[p];
        let close = s.close.clone().unwrap_or(s.content.end..s.content.end);
        let ordered = s.open.start <= s.open.end
            && s.open.end <= s.content.start
            && s.content.start <= s.content.end
            && s.content.end <= close.start
            && close.start <= close.end;
        let points = [s.open.start, s.open.end, s.content.start, s.content.end, close.start, close.end];
        if s.kind == ScopeKind::Root
            || !ordered
            || !points.iter().all(|&at| on(at))
            || !parent.kind.permits(s.kind)
            || s.open.start < parent.content.start
            || close.end > parent.content.end
            || s.content.start < scopes[i - 1].content.start
            || !after(s, last_child[p])
        {
            return Err(i);
        }
        last_child[p] = (s.open.start, close.end);
        if s.kind.class() == Class::Inline && holds_break(s.open.start..close.end) {
            return Err(i);
        }
        if s.kind.is_line_delimited() {
            let starts_line = |at: usize| at == 0 || text.as_bytes()[at - 1] == b'\n';
            if !starts_line(s.open.start) || s.close.as_ref().is_some_and(|c| !starts_line(c.start)) {
                return Err(i);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scopes of `src`: each kind, with its content as written, and
    /// whether it is closed.
    fn scopes(src: &str) -> Vec<(ScopeKind, &str, bool)> {
        let a = crate::analyze(src);
        check(src, a.scopes()).unwrap_or_else(|i| panic!("scope {i} of {:?}: {:?}", src, a.scopes()));
        a.scopes().iter().skip(1).map(|s| (s.kind, &src[s.content.clone()], s.close.is_some())).collect()
    }

    /// The kind of scope at each `‸` in `marked`, which is the source with
    /// them.
    fn at_carets(marked: &str) -> Vec<ScopeKind> {
        let src = marked.replace('‸', "");
        let a = crate::analyze(src.as_str());
        let mut found = Vec::new();
        let mut offset = 0;
        for (i, _) in marked.match_indices('‸') {
            found.push(a.scopes()[a.scope_at(i - offset)].kind);
            offset += '‸'.len_utf8();
        }
        found
    }

    use ScopeKind::*;

    #[test]
    fn a_table_is_checked_without_rescanning_its_text() {
        // Inline scopes nested as deep as a table may say, each over most
        // of one long line: each was scanned for a line break.
        let (n, len) = (200_000, 2_000_000);
        let text = "a".repeat(len);
        let mut table = vec![Scope { kind: Root, parent: None, open: 0..0, content: 0..len, close: None }];
        for k in 0..n {
            let (open, close) = (k..k + 1, len - k - 1..len - k);
            table.push(Scope {
                kind: Emphasis,
                parent: Some(k),
                open: open.clone(),
                content: open.end..close.start,
                close: Some(close),
            });
        }
        let t = std::time::Instant::now();
        assert_eq!(check(&text, &table), Ok(()));
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        // A line break in any of them is still found.
        let text = format!("{}\n{}", "a".repeat(len / 2), "a".repeat(len / 2 - 1));
        assert_eq!(check(&text, &table), Err(1));
    }

    #[test]
    fn every_kind_has_its_facts() {
        for k in ScopeKind::ALL {
            assert_eq!(k.recognition().is_none(), k == Root, "{k:?}");
            // A paired scope's delimiters are its parent's: it reads its
            // parent's grammar.
            if k.recognition() == Some(Recognition::Paired) {
                assert!(matches!(k.grammar(), Grammar::Text | Grammar::Math), "{k:?}");
            }
            assert!(!k.permits(Root), "{k:?}");
        }
    }

    #[test]
    fn inline_scopes_and_their_content() {
        assert_eq!(
            scopes("a *b `c` d* $e$ @ref(f)"),
            [(Emphasis, "b `c` d", true), (Code, "c", true), (Math, "e", true), (Reference, "f", true)]
        );
        assert_eq!(
            scopes("[t](u \"v\") ![i](j) <https://k>"),
            [
                (LinkText, "t", true),
                (Destination, "u \"v\"", true),
                (String, "v", true),
                // Markdown's image is a `!` and a link: an error.
                (LinkText, "i", true),
                (Destination, "j", true),
                (Autolink, "https://k", true),
            ]
        );
    }

    #[test]
    fn unclosed_inline_scopes_run_to_the_end_of_their_line() {
        assert_eq!(scopes("a `b *c*\nd"), [(Code, "b *c*", false)]);
        assert_eq!(scopes("a $x \"p$q\" y$ b"), [(Math, "x \"p$q\" y", true), (MathText, "p$q", true)]);
        assert_eq!(scopes("a $x \"p y$ z  \nb"), [(Math, "x \"p y$ z  ", false), (MathText, "p y$ z  ", false)]);
        assert_eq!(scopes("@cite(a, page=\"1)"), [(Citation, "a, page=\"1)", false), (String, "1)", false)]);
    }

    #[test]
    fn block_scopes_hold_whole_lines() {
        assert_eq!(
            scopes("@code(rust)\nfn a()\n@end(code)"),
            [(BlockArguments, "rust", true), (CodeBlock, "fn a()", true)]
        );
        assert_eq!(scopes("@code()\n@end(code)"), [(BlockArguments, "", true), (CodeBlock, "", true)]);
        assert_eq!(
            scopes("@math()\n(a\n= b)\n@end(math)"),
            [(BlockArguments, "", true), (MathBlock, "(a\n= b)", true), (MathBrackets, "a\n= b", true)]
        );
        assert_eq!(
            scopes("@callout(note)\n@title(*T*)\nx\n@end(callout)"),
            [
                (BlockArguments, "note", true),
                (Container, "@title(*T*)\nx", true),
                (Title, "*T*", true),
                (Emphasis, "T", true)
            ]
        );
        assert_eq!(scopes("---\na: b\n---\n"), [(FrontMatter, "a: b", true)]);
    }

    #[test]
    fn a_child_left_open_ends_where_its_parent_does() {
        assert_eq!(
            scopes("@callout(note)\n@math() {#e}\n(a\n@end(callout)\nx"),
            [
                (BlockArguments, "note", true),
                (Container, "@math() {#e}\n(a", true),
                (BlockArguments, "", true),
                (MathBlock, "(a", false)
            ]
        );
        assert_eq!(
            scopes("@callout(note)\n@img(\"a\", [\"b\n@end(callout)"),
            [
                (BlockArguments, "note", true),
                (Container, "@img(\"a\", [\"b", true),
                (Figure, "\"a\", [\"b", false),
                (String, "a", true),
                (List, "\"b", false),
                (String, "b", false)
            ]
        );
        // Without lines of its own, it holds nothing.
        assert_eq!(at_carets("@callout(note)\n@math()‸\n‸@end(callout)\n‸"), [Container, Root, Root]);
        assert_eq!(at_carets("@callout(note)\n@math()\n‸\n@end(callout)"), [MathBlock]);
        // A block closed past its own arguments holds nothing more.
        assert_eq!(
            scopes("@chart(\"a\",\n@end(chart)\nx"),
            [(BlockArguments, "\"a\",", false), (String, "a", true), (Chart, "", true)]
        );
    }

    #[test]
    fn code_left_open_keeps_its_parent_open() {
        assert_eq!(
            scopes("@callout(note)\n@code()\n@end(callout)\nx"),
            [
                (BlockArguments, "note", true),
                (Container, "@code()\n@end(callout)\nx", false),
                (BlockArguments, "", true),
                (CodeBlock, "@end(callout)\nx", false)
            ]
        );
        assert_eq!(
            scopes("@callout(note)\n@code()\n@end(callout)\n@end(code)\n@end(callout)"),
            [
                (BlockArguments, "note", true),
                (Container, "@code()\n@end(callout)\n@end(code)", true),
                (BlockArguments, "", true),
                (CodeBlock, "@end(callout)", true)
            ]
        );
    }

    #[test]
    fn arguments_hold_their_values() {
        assert_eq!(
            scopes("@source(a, type=book, title=@format(*T*),\n\n  authors=[@person(given=\"A\")])"),
            [
                (Source, "a, type=book, title=@format(*T*),\n\n  authors=[@person(given=\"A\")]", true),
                (Format, "*T*", true),
                (Emphasis, "T", true),
                (List, "@person(given=\"A\")", true),
                (Call, "given=\"A\"", true),
                (String, "A", true),
            ]
        );
        // A figure's, which a label may follow.
        assert_eq!(
            scopes("@img(\"a.png\",\n  caption=@format(*C*)) {#f}"),
            [
                (Figure, "\"a.png\",\n  caption=@format(*C*)", true),
                (String, "a.png", true),
                (Format, "*C*", true),
                (Emphasis, "C", true),
            ]
        );
        assert_eq!(scopes("@img(\"a.png\"\n\nText"), [(Figure, "\"a.png\"\n\nText", false), (String, "a.png", true)]);
    }

    #[test]
    fn formulas_hold_their_brackets_and_text() {
        assert_eq!(
            scopes("$@sqrt(x) + @(a) + [0, 1) + \"t\"$"),
            [
                (Math, "@sqrt(x) + @(a) + [0, 1) + \"t\"", true),
                (MathArguments, "x", true),
                (MathGroup, "a", true),
                (MathBrackets, "0, 1", true),
                (MathText, "t", true),
            ]
        );
        // Unpaired brackets are no scopes.
        assert_eq!(scopes("$(x$"), [(Math, "(x", true)]);
    }

    #[test]
    fn a_position_is_in_the_innermost_scope_holding_it() {
        assert_eq!(at_carets("a‸$‸x‸$‸"), [Root, Math, Math, Root]);
        assert_eq!(at_carets("$x‸  \n‸"), [Math, Root]);
        assert_eq!(at_carets("@ci‸te(‸a‸)‸"), [Root, Citation, Citation, Root]);
        assert_eq!(at_carets("@code(rust)‸"), [Root]);
        assert_eq!(at_carets("@code(rust)‸\n‸"), [Root, CodeBlock]);
        assert_eq!(at_carets("@code()\n‸x‸\n‸@end(code)‸"), [CodeBlock, CodeBlock, Root, Root]);
        assert_eq!(at_carets("@code()\n‸@end(code)"), [Root]);
        assert_eq!(at_carets("@callout(note)‸\n@title(‸*T*)‸\n‸x\n@end(callout)"), [Root, Title, Container, Container]);
        assert_eq!(at_carets("*a ‸`b‸`*"), [Emphasis, Code]);
        // A scope left open takes the rest of its line, spaces and all.
        assert_eq!(at_carets("@cite(a, ‸\n‸"), [Citation, Root]);
        assert_eq!(at_carets("$x  ‸"), [Math]);
        assert_eq!(at_carets("*a*  ‸"), [Root]);
        assert_eq!(at_carets("@references(‸)‸"), [References, Root]);
    }

    /// Nodes that are scopes: each node's kind of scope, its span, and its
    /// content where the node keeps it.
    type Nodes = Vec<(ScopeKind, Span, Option<Span>)>;

    /// The nodes of the tree of `a` that are scopes.
    fn scoped_nodes(a: &crate::Analysis) -> Nodes {
        let mut out = Vec::new();
        block_nodes(&a.document().blocks, &mut out);
        out
    }

    fn block_nodes(bs: &[crate::ast::Block], out: &mut Nodes) {
        use crate::ast::BlockKind;
        for b in bs {
            let s = b.span.clone();
            match &b.kind {
                BlockKind::Paragraph(is) | BlockKind::Heading { content: is, .. } => inline_nodes(is, out),
                BlockKind::Figure(f) => {
                    out.push((Figure, s, None));
                    figure_nodes(f, out);
                }
                BlockKind::CodeBlock { code_span, .. } => out.push((CodeBlock, s, Some(code_span.clone()))),
                BlockKind::MathBlock { content, .. } => out.push((MathBlock, s, Some(content.clone()))),
                BlockKind::Container { title, blocks: inner, .. } => {
                    out.push((Container, s, None));
                    if let Some(t) = title {
                        out.push((Title, t.span.clone(), None));
                        inline_nodes(&t.content, out);
                    }
                    block_nodes(inner, out);
                }
                BlockKind::Quote(inner) | BlockKind::FootnoteDef { blocks: inner, .. } => block_nodes(inner, out),
                BlockKind::List(l) => l.items.iter().for_each(|it| block_nodes(&it.blocks, out)),
                BlockKind::DefList(items) => {
                    for it in items {
                        block_nodes(std::slice::from_ref(&it.term), out);
                        it.defs.iter().for_each(|d| block_nodes(&d.blocks, out));
                    }
                }
                BlockKind::Table(t) => {
                    inline_nodes(t.caption_inlines(), out);
                    // One drawing a file is its arguments only.
                    let Some(grid) = t.grid() else { continue };
                    out.push((Table, s, None));
                    for row in &grid.rows {
                        out.push((Row, row.span.clone(), None));
                        row.cells.iter().for_each(|c| inline_nodes(&c.content, out));
                    }
                }
                BlockKind::Source(source) => {
                    out.push((Source, s, None));
                    source.fields.iter().for_each(|f| value_nodes(&f.value, out));
                }
                _ => {}
            }
        }
    }

    /// A figure's arguments that it keeps.
    fn figure_nodes(f: &crate::ast::Figure, out: &mut Nodes) {
        use crate::ast::Caption;
        if !f.path_span.is_empty() {
            out.push((String, f.path_span.clone(), None));
        }
        match &f.caption {
            Some(Caption::Text { span, .. }) => out.push((String, span.clone(), None)),
            Some(Caption::Format { inlines, span }) => {
                out.push((Format, span.clone(), None));
                inline_nodes(inlines, out);
            }
            None => {}
        }
        for size in [&f.width, &f.height].into_iter().flatten() {
            out.push((String, size.span.clone(), None));
        }
    }

    fn inline_nodes(is: &[crate::ast::Inline], out: &mut Nodes) {
        use crate::ast::InlineKind;
        for i in is {
            let s = i.span.clone();
            let kind = match &i.kind {
                InlineKind::Code { content, .. } => {
                    out.push((Code, s, Some(content.clone())));
                    continue;
                }
                InlineKind::Math { content, .. } => {
                    out.push((Math, s, Some(content.clone())));
                    continue;
                }
                InlineKind::Cite(cited) => {
                    out.push((Citation, s, None));
                    cited.iter().flat_map(|c| &c.args).for_each(|a| value_nodes(&a.value, out));
                    continue;
                }
                InlineKind::Emph(_) => Emphasis,
                InlineKind::Strong(_) => Strong,
                InlineKind::Strike(_) => Strike,
                InlineKind::Highlight(_) => Highlight,
                InlineKind::Sub(_) => Subscript,
                InlineKind::Sup(_) => Superscript,
                InlineKind::Color { .. } => Color,
                InlineKind::Ref(_) => Reference,
                _ => {
                    inline_nodes(i.children(), out);
                    continue;
                }
            };
            out.push((kind, s, None));
            inline_nodes(i.children(), out);
        }
    }

    fn value_nodes(v: &crate::ast::Value, out: &mut Nodes) {
        use crate::ast::ValueKind;
        match &v.kind {
            ValueKind::Format(is) => {
                out.push((Format, v.span.clone(), None));
                inline_nodes(is, out);
            }
            ValueKind::List(vs) => {
                out.push((List, v.span.clone(), None));
                vs.iter().for_each(|v| value_nodes(v, out));
            }
            ValueKind::Call { args, .. } => {
                out.push((Call, v.span.clone(), None));
                args.iter().for_each(|a| value_nodes(&a.value, out));
            }
            ValueKind::Str(_) => out.push((String, v.span.clone(), None)),
            _ => {}
        }
    }

    /// Checks that the tree and the scope table of `src` agree: each node
    /// that is a scope has its scope, from its start to its end, with its
    /// content; and each scope of a kind that makes a node when closed has
    /// its node.
    fn agree(src: &str) {
        let a = crate::analyze(src);
        assert_eq!(a.validate(), Ok(()), "{src:?}");
        let table = a.scopes();
        let nodes = scoped_nodes(&a);
        for (kind, span, content) in &nodes {
            let found = table.iter().any(|s| {
                s.kind == *kind
                    && s.open.start == span.start
                    && (s.end() == span.end
                        || matches!(kind, String | List | Call | Format)
                        // What follows a block's closing delimiter on its
                        // line is the block's: a label, spaces.
                        || ((kind.is_line_delimited() || *kind == Figure)
                            && s.end() <= span.end
                            && !src[s.end()..span.end].contains('\n')))
                    && content.as_ref().is_none_or(|c| *c == s.content)
            });
            // One whose arguments are left open may have no body.
            let no_body = kind.is_line_delimited()
                && table.iter().any(|s| {
                    s.kind == BlockArguments
                        && s.is_unclosed()
                        && s.end() == span.end
                        && src[span.start..].find('(').is_some_and(|open| s.open.start == span.start + open)
                });
            assert!(found || no_body, "{src:?}: no {kind:?} scope for {span:?} {content:?}: {table:?}");
        }
        // Whether scope `id` has its node.
        let has_node =
            |id: ScopeId| nodes.iter().any(|(k, span, _)| *k == table[id].kind && span.start == table[id].open.start);
        // Whether `id` is in a scope left open that is read as its source,
        // or in an argument its command drops, such as a key set twice:
        // what they hold makes no nodes. (A container left open still holds
        // its blocks.)
        let unread = |mut id: ScopeId| loop {
            match table[id].parent {
                Some(p) if table[p].is_unclosed() && table[p].kind != Container => return true,
                Some(p) if matches!(table[p].kind, Source | Figure | Citation) && !has_node(id) => return true,
                Some(p) => id = p,
                None => return false,
            }
        };
        for (id, s) in table.iter().enumerate() {
            let makes_node = match s.kind {
                CodeBlock | MathBlock | Container | Source | Figure => !unread(id),
                Title | Code | Math | Emphasis | Strong | Strike | Highlight | Subscript | Superscript | Color => {
                    !s.is_unclosed() && !unread(id)
                }
                _ => false,
            };
            if makes_node {
                let found = nodes.iter().any(|(k, span, _)| *k == s.kind && span.start == s.open.start);
                assert!(found, "{src:?}: no node for scope {id}, {s:?}");
            }
        }
    }

    /// The innermost scope holding `pos`, found by looking at every scope.
    fn at_by_search(a: &crate::Analysis, pos: usize) -> ScopeId {
        let holding = |id: ScopeId| a.scopes()[id].holds(a.text(), pos);
        let mut found = ROOT;
        for id in 1..a.scopes().len() {
            // Each scope holding `pos` is inside the one found before it.
            if holding(id) {
                found = id;
            }
        }
        found
    }

    #[test]
    fn the_tree_and_the_table_agree() {
        for src in [
            "a *b `c` d* $e$ @ref(f) {red}g{/} ~h~ ^i^ ==j== ~~k~~ **l**",
            "[t](u \"v\") ![i *j*](k) <https://l> @cite(m, page=\"1\"; n)",
            "@img(\"p.png\", caption=@format(A *b* $c$), width=\"5cm\") {#fig}\n\n@callout(note)\n@img(\"q.png\",\n  caption=\"Q\")\n@end(callout)",
            "@img(\"p.png\", caption=\"P\"\n\nleft open",
            // Arguments dropped: what they hold makes no nodes.
            "@img(\"p.png\", caption=@format(*a*), caption=@format(*b*), alt=@format(`c`)) @cite(m, page=@format(*d*))",
            "@source(s, title=@format(*a*), title=@format(*b*), nope=[@format($c$)])",
            "@source(k, type=book, title=@format(A *b* $c$), authors=[@person(given=\"A\")])\n\nText.",
            "@callout(theorem) {#thm}\n@title(T *x*)\n@code(rust)\ncode\n@end(code)\n@math() {#eq}\n(a\n= b)\n@end(math)\n@end(callout)\n",
            // A title left open, or out of place: what it holds makes no nodes.
            "@callout(note)\n@title(*a* `b\nc\n@title(*d*)\n@end(callout)",
            "@table(caption=@format(Cap *f*), align=[left, right]) {#tbl}\n@header(`a;b`; $c$)\n@row(*d*;\n  e @ref(tbl)\n)\n@end(table)",
            "@table()\n@header(a; `b)\n@row(*c*; $d\n@row(e; @cite(f\n\nnot *a* row\n@end(chart)\n@end(table)",
            "> *q* `r`\n> s\n\n- *t*\n- [x] u\n\nTerm\n: *def*\n\n[^n]: *note*",
            "`open *x*\n$open\n*a `b* c`\n@callout(note)\n@code()\n@end(callout)",
        ] {
            agree(src);
        }
    }

    /// A document of random pieces, each a construct, part of one, or
    /// what may break it.
    fn random(seed: &mut u64) -> std::string::String {
        const PIECES: &[&str] = &[
            "a",
            "b c",
            " ",
            // Spaces of more than a byte.
            "\u{a0}",
            "\u{3000}",
            "*",
            "**",
            "~",
            "~~",
            "==",
            "^",
            "`",
            "``",
            "$",
            "$$",
            "\\",
            "\\$",
            "\\|",
            "{red}",
            "{/}",
            "{#l}",
            "[",
            "]",
            "(",
            ")",
            "![",
            "](u)",
            "](u \"t\")",
            "<https://a>",
            "<",
            ">",
            "@ref(",
            "@ref(x)",
            "@cite(",
            "@cite(a)",
            "@cite(a, page=\"",
            "\"",
            "|",
            "\n",
            "\n",
            "\n\n",
            "\n@code()\n",
            "\n@code(rust)\n",
            "\n@end(code)\n",
            "\n@math()\n",
            "\n@math() {#e}\n",
            "\n@end(math)\n",
            "\n@callout(note)\n",
            "\n@callout(x) {#c}\n",
            "\n@chart(\"a\", x=\"b\")\n",
            "\n@chart(\"a\",",
            "\n@bar(\"c\")\n",
            "\n@bar(\"c\",",
            "\n@end(chart)\n",
            "\n@plot(xmin=0, xmax=1)\n",
            "\nf(x) = (x\n",
            "\n@end(plot)\n",
            "\n@math(",
            "\n@callout(note",
            "\n@title(T *u*)\n",
            "\n@title(",
            "\n@end(callout)\n",
            "\n---\n",
            "\n# ",
            "\n- ",
            "\n- [x] ",
            "\n> ",
            "\n>\n",
            "\n1. ",
            // A marker alone, or before a space of more than a byte.
            "\n-",
            "\n1.",
            "\n[^n]: ",
            "\n: ",
            "\n@table()\n@header(a; b)\n@row(",
            "\n@table(align=[left",
            "\n@header(",
            "\n@end(table)\n",
            ";",
            "\n  ",
            "\n@source(k, title=@format(",
            "\n@source(k, a=[1, @org(\"",
            "\n@img(\"a.png\"",
            "\n@img(\"a.png\", caption=@format(",
            ") {#f}",
            "@(",
            "@sqrt(",
            "\"t\"",
            "é",
            "😀",
        ];
        let mut out = std::string::String::new();
        for _ in 0..1 + below(seed, 30) {
            out.push_str(PIECES[below(seed, PIECES.len())]);
        }
        out
    }

    /// A number below `n`, from a xorshift generator.
    fn below(seed: &mut u64, n: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % n as u64) as usize
    }

    #[test]
    fn random_documents_keep_every_invariant() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..20_000 {
            let src = random(&mut seed);
            agree(&src);
            let a = crate::analyze(src.as_str());
            for pos in (0..=src.len()).filter(|&p| src.is_char_boundary(p)) {
                assert_eq!(a.scope_at(pos), at_by_search(&a, pos), "{src:?} at {pos}: {:?}", a.scopes());
            }
        }
    }
}
