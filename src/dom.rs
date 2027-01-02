//! Mapping between DOM positions and source byte offsets.
//!
//! The view (see `rinee_core::html`) puts every source byte in a leaf run
//! `<span data-o>` (offset relative to its block) inside a top-level block
//! `<div class="b">`, and
//! replaces some ranges with widgets carrying `data-ws`/`data-we`. A drawn
//! table (`data-ts`/`data-te`) has the runs of its cells only. DOM
//! offsets count UTF-16 code units; source offsets count UTF-8 bytes.

use std::ops::Range;

use rinee_core::session::Slot;

use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::prelude::wasm_bindgen;
use web_sys::{Element, Node};

#[wasm_bindgen(inline_js = "
export function set_highlight(name, ranges) {
  if (!globalThis.CSS || !CSS.highlights || typeof Highlight === 'undefined') return;
  if (ranges.length === 0) CSS.highlights.delete(name);
  else CSS.highlights.set(name, new Highlight(...ranges));
}
export function caret_at_point(x, y) {
  if (document.caretPositionFromPoint) {
    const p = document.caretPositionFromPoint(x, y);
    return p ? [p.offsetNode, p.offset] : null;
  }
  if (document.caretRangeFromPoint) {
    const r = document.caretRangeFromPoint(x, y);
    return r ? [r.startContainer, r.startOffset] : null;
  }
  return null;
}
export function cell_line_step_x(down) {
  const s = getSelection();
  const n = s.focusNode;
  const el = n && (n.nodeType === 1 ? n : n.parentElement);
  const cell = el && el.closest('[data-cell]');
  if (!cell) return null;
  const r = document.createRange();
  r.setStart(n, s.focusOffset);
  r.collapse(true);
  const c = r.getClientRects()[0];
  r.selectNodeContents(cell);
  const text = r.getBoundingClientRect();
  if (c && cell.textContent && (down ? c.bottom + c.height / 2 < text.bottom : c.top - c.height / 2 > text.top)) return null;
  const box = cell.getBoundingClientRect();
  return c ? c.left : (box.left + box.right) / 2;
}
export function point_in_cell(cell, x, top) {
  const r = document.createRange();
  r.selectNodeContents(cell);
  const lines = [...r.getClientRects()].filter((l) => l.height > 0);
  if (!lines.length) return null;
  const line = lines.reduce((a, b) => ((top ? b.top < a.top : b.bottom > a.bottom) ? b : a));
  const box = cell.getBoundingClientRect();
  const y = top ? line.top + Math.min(8, line.height / 2) : line.bottom - Math.min(8, line.height / 2);
  const p = caret_at_point(Math.min(Math.max(x, box.left + 1), box.right - 1), y);
  return p && cell.contains(p[0]) ? p : null;
}
export function all_selected(root) {
  const s = getSelection();
  if (!s.rangeCount || s.isCollapsed) return false;
  const all = s.getRangeAt(0);
  const rest = document.createRange();
  rest.selectNodeContents(root);
  rest.setEnd(all.startContainer, all.startOffset);
  if (rest.toString().trim()) return false;
  rest.selectNodeContents(root);
  rest.setStart(all.endContainer, all.endOffset);
  return !rest.toString().trim();
}
export function scroll_across(cell) {
  const box = cell.closest('.scroll');
  if (!box) return;
  const s = getSelection();
  const r = document.createRange();
  if (cell.contains(s.focusNode)) r.setStart(s.focusNode, s.focusOffset);
  const v = box.getBoundingClientRect();
  // All of the cell, if there is room for it.
  let c = cell.getBoundingClientRect();
  if (c.width > v.width) c = r.getClientRects()[0] || c;
  if (c.left < v.left) box.scrollLeft -= v.left - c.left;
  else if (c.right > v.right) box.scrollLeft += c.right - v.right;
}
export function focus_without_scroll(el) {
  el.focus({ preventScroll: true });
}
export function read_data_url(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}")]
extern "C" {
    /// Paints `ranges` with the CSS custom highlight `name` (`::highlight(name)`);
    /// no ranges removes it. Does nothing where the API is missing.
    pub fn set_highlight(name: &str, ranges: &js_sys::Array);
    /// The DOM position under a viewport point, as `[node, offset]`, or null.
    fn caret_at_point(x: f64, y: f64) -> JsValue;
    /// Where across the page the caret is, on the last line of a table's
    /// cell (its first unless `down`); `null` on another line, or in none.
    fn cell_line_step_x(down: bool) -> Option<f64>;
    /// The DOM position in `cell` at `x` of its first line, or its last
    /// unless `top`, as `[node, offset]`, or null.
    fn point_in_cell(cell: &Element, x: f64, top: bool) -> JsValue;
    /// Whether the page's selection leaves out no text of `root`.
    pub fn all_selected(root: &Element) -> bool;
    /// Scrolls a table wider than the page to its `cell`; to the caret in
    /// it, if there is no room for all of it.
    pub fn scroll_across(cell: &Element);
    /// Reads a file as a `data:` URL (a promise of a string).
    fn read_data_url(file: &web_sys::File) -> js_sys::Promise;
    /// Focuses `el` without scrolling to it.
    pub fn focus_without_scroll(el: &web_sys::HtmlElement);
}

/// The DOM position under a viewport point.
pub fn point_at(x: f64, y: f64) -> Option<(Node, u32)> {
    position(caret_at_point(x, y))
}

/// Where ↓ or ↑ goes from the caret in a table's cell.
pub enum Step {
    /// To another line of it.
    Within,
    /// Out of it, from this place across the page.
    Edge { x: f64 },
}

/// Where ↓ goes from the caret in a table's cell, or ↑.
pub fn cell_line_step(down: bool) -> Step {
    cell_line_step_x(down).map_or(Step::Within, |x| Step::Edge { x })
}

/// The DOM position in `cell` at `x` of its first line, or its last unless
/// `top`; `None` if it isn't in view, or is empty.
pub fn place_in_cell(cell: &Element, x: f64, top: bool) -> Option<(Node, u32)> {
    position(point_in_cell(cell, x, top))
}

/// The lines of the text a file's cell shows, between its `<br>`s.
pub fn lines_of(cell: &Element) -> Vec<String> {
    let nodes = cell.child_nodes();
    let nodes = (0..nodes.length()).filter_map(|i| nodes.get(i));
    nodes.filter(|n| n.node_type() == Node::TEXT_NODE).filter_map(|n| n.text_content()).collect()
}

/// The table's cell `node` is in, and its place.
pub fn slot_at(node: &Node) -> Option<(Element, Slot)> {
    let el = if let Some(e) = node.dyn_ref::<Element>() { e.clone() } else { node.parent_element()? };
    let cell = el.closest("[data-cell]").ok()??;
    let slot = slot_of(&cell)?;
    Some((cell, slot))
}

/// The place of the cell drawn as `el`.
pub fn slot_of(el: &Element) -> Option<Slot> {
    let place = el.get_attribute("data-cell")?;
    let (row, column) = place.split_once(',')?;
    Some(Slot { row: row.parse().ok()?, column: column.parse().ok()? })
}

fn position(v: JsValue) -> Option<(Node, u32)> {
    let a: &js_sys::Array = v.dyn_ref()?;
    let node: Node = a.get(0).dyn_into().ok()?;
    Some((node, a.get(1).as_f64()? as u32))
}

/// Reads a file as a `data:` URL.
pub async fn data_url(file: &web_sys::File) -> Result<String, String> {
    let v = wasm_bindgen_futures::JsFuture::from(read_data_url(file)).await.map_err(|e| format!("{e:?}"))?;
    v.as_string().ok_or_else(|| "unreadable file".to_owned())
}

/// The UTF-8 byte length of the first `units` UTF-16 code units of `s`.
pub fn utf16_to_utf8(s: &str, units: u32) -> usize {
    let mut seen = 0u32;
    for (i, c) in s.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16() as u32;
    }
    s.len()
}

/// The UTF-16 length of the first `bytes` bytes of `s`.
pub fn utf8_to_utf16(s: &str, bytes: usize) -> u32 {
    s[..bytes.min(s.len())].chars().map(|c| c.len_utf16() as u32).sum()
}

fn attr_usize(el: &Element, name: &str) -> Option<usize> {
    el.get_attribute(name)?.parse().ok()
}

fn run_text(el: &Element) -> String {
    el.text_content().unwrap_or_default()
}

/// Maps DOM positions in the editor to source offsets. Block starts come
/// from the editor's own list, so the DOM never stores absolute offsets
/// (which would all change on every keystroke).
pub struct Map<'a> {
    pub root: &'a Element,
    /// The top-level block elements, in order.
    pub blocks: &'a [Element],
    /// The source offset where each block starts.
    pub starts: &'a [usize],
}

impl Map<'_> {
    /// The absolute source offset of the block containing `el`.
    pub fn block_base(&self, el: &Element) -> Option<usize> {
        let block = el.closest(".b").ok()??;
        let i = self.blocks.iter().position(|b| *b == block)?;
        self.starts.get(i).copied()
    }

    /// The source range a run or widget element stands for.
    pub fn element_range(&self, el: &Element) -> Option<(usize, usize)> {
        let base = self.block_base(el)?;
        if let Some(o) = attr_usize(el, "data-o") {
            return Some((base + o, base + o + run_text(el).len()));
        }
        if let (Some(ts), Some(te)) = (attr_usize(el, "data-ts"), attr_usize(el, "data-te")) {
            return Some((base + ts, base + te));
        }
        let ws = attr_usize(el, "data-ws")?;
        let we = attr_usize(el, "data-we")?;
        Some((base + ws, base + we))
    }

    /// The enclosing widget of `node`, if any.
    fn widget_of(&self, node: &Node) -> Option<Element> {
        let el = if let Some(e) = node.dyn_ref::<Element>() { e.clone() } else { node.parent_element()? };
        let w = el.closest("[data-ws]").ok()??;
        self.root.contains(Some(&w)).then_some(w)
    }

    /// Where a press on `node` is in the source: the start of the run it is
    /// on, exact inside a widget too (a table's cell), or else the start of
    /// the widget it is in (a formula's drawing). `None` on neither (a
    /// block's margin, beside its text).
    pub fn press_point(&self, node: &Node) -> Option<usize> {
        if !self.root.contains(Some(node)) {
            return None;
        }
        let el = if let Some(e) = node.dyn_ref::<Element>() { e.clone() } else { node.parent_element()? };
        let on = el.closest("[data-o]").ok().flatten().or_else(|| self.widget_of(node))?;
        self.element_range(&on).map(|(start, _)| start)
    }

    /// The source ranges of the widgets `node` is in, innermost first.
    pub fn drawn_at(&self, node: &Node) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let mut w = self.widget_of(node);
        while let Some(el) = w {
            if let Some((start, end)) = self.element_range(&el) {
                out.push(start..end);
            }
            w = el.parent_node().and_then(|p| self.widget_of(&p));
        }
        out
    }

    /// Maps a DOM position inside the editor to a source offset.
    pub fn to_source(&self, node: &Node, offset: u32) -> Option<usize> {
        if !self.root.contains(Some(node)) {
            return None;
        }
        if let Some(w) = self.widget_of(node) {
            return self.element_range(&w).map(|(s, _)| s);
        }
        if node.node_type() == Node::TEXT_NODE {
            let run = node.parent_element()?;
            let (start, _) = self.element_range(&run)?;
            let text = node.text_content().unwrap_or_default();
            // A run holds one text node; count any preceding siblings too.
            let mut before = 0;
            let mut sib = node.previous_sibling();
            while let Some(s) = sib {
                before += s.text_content().unwrap_or_default().len();
                sib = s.previous_sibling();
            }
            return Some(start + before + utf16_to_utf8(&text, offset));
        }
        let el: &Element = node.dyn_ref()?;
        let children = el.child_nodes();
        if let Some(child) = children.get(offset)
            && let Some(pos) = self.first_offset(&child)
        {
            return Some(pos);
        }
        // After the last run-bearing child (or before a `<br>`): the end of
        // the last run before the position.
        for i in (0..offset.min(children.length())).rev() {
            if let Some(prev) = children.get(i).and_then(|c| c.dyn_into::<Element>().ok())
                && let Some(end) = self.element_range(&prev).map(|(_, e)| e).or_else(|| self.last_end(&prev))
            {
                return Some(end);
            }
        }
        if el == self.root {
            return None;
        }
        self.first_offset(el.as_ref())
    }

    /// The source positions equivalent to `pos` because hidden runs (syntax
    /// markers away from the caret) lie between them and the visible text.
    pub fn hidden_extent(&self, node: &Node, pos: usize) -> (usize, usize) {
        let el = if let Some(e) = node.dyn_ref::<Element>() { Some(e.clone()) } else { node.parent_element() };
        let block = el.as_ref().and_then(|e| e.closest(".b").ok().flatten());
        let Some(block) = block else { return (pos, pos) };
        let Some(base) = self.block_base(&block) else { return (pos, pos) };
        // None lies between two cells of a table: `;` isn't on the page.
        let cell = el.and_then(|e| e.closest("[data-cell]").ok().flatten());
        let Ok(runs) = cell.unwrap_or(block).query_selector_all("[data-o]") else { return (pos, pos) };
        let mut hidden: Vec<(usize, usize)> = Vec::new();
        for i in 0..runs.length() {
            let Some(run) = runs.get(i).and_then(|n| n.dyn_into::<Element>().ok()) else { continue };
            let Some(o) = attr_usize(&run, "data-o") else { continue };
            let len = run_text(&run).len();
            if len > 0 && !visible(&run) && run.closest("[data-ws]").ok().flatten().is_none() {
                hidden.push((base + o, base + o + len));
            }
        }
        let (mut lo, mut hi) = (pos, pos);
        while let Some(&(_, e)) = hidden.iter().find(|&&(s, _)| s == hi) {
            hi = e;
        }
        while let Some(&(s, _)) = hidden.iter().find(|&&(_, e)| e == lo) {
            lo = s;
        }
        (lo, hi)
    }

    /// The source offset where `node`'s content starts.
    fn first_offset(&self, node: &Node) -> Option<usize> {
        let el = match node.dyn_ref::<Element>() {
            Some(e) => e.clone(),
            None => return self.to_source(node, 0),
        };
        if ["data-o", "data-ws", "data-ts"].iter().any(|a| el.has_attribute(a)) {
            return self.element_range(&el).map(|(s, _)| s);
        }
        if el.class_list().contains("b") {
            return self.block_base(&el);
        }
        let first = el.query_selector("[data-o], [data-ws]").ok()??;
        self.element_range(&first).map(|(s, _)| s)
    }

    fn last_end(&self, el: &Element) -> Option<usize> {
        let all = el.query_selector_all("[data-o], [data-ws]").ok()?;
        let last = all.get(all.length().checked_sub(1)?)?;
        self.element_range(last.dyn_ref()?).map(|(_, e)| e)
    }
}

fn visible(el: &Element) -> bool {
    el.get_client_rects().length() > 0
}

/// Where a source offset is in the DOM.
pub enum Point {
    /// Inside a text node (or an empty run element) at a UTF-16 offset.
    In(Node, u32),
    Before(Element),
    After(Element),
}

/// Maps a source offset to a DOM position inside a block element whose
/// absolute start is `block_start`.
pub fn to_dom(block: &Element, block_start: usize, pos: usize) -> Option<Point> {
    let rel = pos.checked_sub(block_start)?;
    let nodes = block.query_selector_all("[data-o], [data-ws], [data-ts]").ok()?;
    let mut boundary: Option<Point> = None;
    let mut empty_run: Option<Element> = None;
    for i in 0..nodes.length() {
        let Some(el) = nodes.get(i).and_then(|n| n.dyn_into::<Element>().ok()) else { continue };
        // A drawn table, at either end of it, is as a widget.
        let ends = |start, end| Some((attr_usize(&el, start)?, attr_usize(&el, end)?));
        if let Some((ws, we)) = ends("data-ws", "data-we").or_else(|| ends("data-ts", "data-te")) {
            if rel == ws && boundary.is_none() {
                return Some(Point::Before(el));
            }
            if rel == we {
                boundary = Some(Point::After(el.clone()));
            }
            continue;
        }
        // Runs after it can't hold it, and those inside widgets are
        // display-only.
        let Some(o) = attr_usize(&el, "data-o").filter(|o| *o <= rel + 1) else { continue };
        if el.closest("[data-ws]").ok().flatten().is_some() {
            continue;
        }
        let text = run_text(&el);
        let end = o + text.len();
        if text.is_empty() {
            if o == rel && empty_run.is_none() {
                empty_run = Some(el);
            }
            continue;
        }
        // Before the `\` this run leaves out is before the run.
        let escape = el.has_attribute("data-e") && rel + 1 == o;
        if !(escape || o <= rel && rel <= end) || !visible(&el) {
            continue;
        }
        let node = el.first_child()?;
        if escape {
            return Some(Point::In(node, 0));
        }
        let point = Point::In(node, utf8_to_utf16(&text, rel - o));
        if rel < end {
            return Some(point);
        }
        // At the end of a run: prefer the start of a following run.
        boundary = Some(point);
    }
    boundary.or_else(|| empty_run.map(|e| Point::In(e.into(), 0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_conversions() {
        let s = "aé😀b";
        assert_eq!(utf16_to_utf8(s, 0), 0);
        assert_eq!(utf16_to_utf8(s, 2), 3);
        assert_eq!(utf16_to_utf8(s, 4), 7);
        assert_eq!(utf16_to_utf8(s, 99), s.len());
        assert_eq!(utf8_to_utf16(s, 7), 4);
        assert_eq!(utf8_to_utf16(s, s.len()), 5);
    }
}
