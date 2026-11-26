//! Mapping between DOM positions and source byte offsets.
//!
//! The view (see `rinee_core::html`) puts every source byte in a leaf run
//! `<span data-o>` inside a top-level block `<div class="b" data-s>`, and
//! replaces some ranges with widgets carrying `data-ws`/`data-we`. DOM
//! offsets count UTF-16 code units; source offsets count UTF-8 bytes.

use wasm_bindgen::JsCast;
use web_sys::{Element, Node};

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

/// The absolute source offset of the block containing `el`.
fn block_base(el: &Element) -> Option<usize> {
    let block = el.closest(".b").ok()??;
    attr_usize(&block, "data-s")
}

fn run_text(el: &Element) -> String {
    el.text_content().unwrap_or_default()
}

/// The source range a run or widget element stands for.
fn element_range(el: &Element) -> Option<(usize, usize)> {
    let base = block_base(el)?;
    if let Some(o) = attr_usize(el, "data-o") {
        return Some((base + o, base + o + run_text(el).len()));
    }
    let ws = attr_usize(el, "data-ws")?;
    let we = attr_usize(el, "data-we")?;
    Some((base + ws, base + we))
}

/// The enclosing widget of `node`, if any (inside `root`).
fn widget_of(node: &Node, root: &Element) -> Option<Element> {
    let el = if let Some(e) = node.dyn_ref::<Element>() { e.clone() } else { node.parent_element()? };
    let w = el.closest("[data-ws]").ok()??;
    root.contains(Some(&w)).then_some(w)
}

/// Maps a DOM position inside `root` to a source offset.
pub fn to_source(root: &Element, node: &Node, offset: u32) -> Option<usize> {
    if !root.contains(Some(node)) {
        return None;
    }
    if let Some(w) = widget_of(node, root) {
        return element_range(&w).map(|(s, _)| s);
    }
    if node.node_type() == Node::TEXT_NODE {
        let run = node.parent_element()?;
        let (start, _) = element_range(&run)?;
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
        && let Some(pos) = first_offset(root, &child)
    {
        return Some(pos);
    }
    // After the last run-bearing child (or before a `<br>`): the end of the
    // last run before the position.
    for i in (0..offset.min(children.length())).rev() {
        if let Some(prev) = children.get(i).and_then(|c| c.dyn_into::<Element>().ok())
            && let Some(end) = element_range(&prev).map(|(_, e)| e).or_else(|| last_end(&prev))
        {
            return Some(end);
        }
    }
    if el == root {
        return None;
    }
    first_offset(root, el.as_ref())
}

/// The source positions equivalent to `pos` because hidden runs (syntax
/// markers away from the caret) lie between them and the visible text.
pub fn hidden_extent(node: &Node, pos: usize) -> (usize, usize) {
    let el = if let Some(e) = node.dyn_ref::<Element>() { Some(e.clone()) } else { node.parent_element() };
    let Some(block) = el.and_then(|e| e.closest(".b").ok().flatten()) else { return (pos, pos) };
    let Some(base) = attr_usize(&block, "data-s") else { return (pos, pos) };
    let Ok(runs) = block.query_selector_all("[data-o]") else { return (pos, pos) };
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
fn first_offset(root: &Element, node: &Node) -> Option<usize> {
    let el = match node.dyn_ref::<Element>() {
        Some(e) => e.clone(),
        None => return to_source(root, node, 0),
    };
    if el.has_attribute("data-o") || el.has_attribute("data-ws") {
        return element_range(&el).map(|(s, _)| s);
    }
    if el.class_list().contains("b") {
        return attr_usize(&el, "data-s");
    }
    let first = el.query_selector("[data-o], [data-ws]").ok()??;
    element_range(&first).map(|(s, _)| s)
}

fn last_end(el: &Element) -> Option<usize> {
    let all = el.query_selector_all("[data-o], [data-ws]").ok()?;
    let last = all.get(all.length().checked_sub(1)?)?;
    element_range(last.dyn_ref()?).map(|(_, e)| e)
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
    let nodes = block.query_selector_all("[data-o], [data-ws]").ok()?;
    let mut boundary: Option<Point> = None;
    let mut empty_run: Option<Element> = None;
    for i in 0..nodes.length() {
        let Some(el) = nodes.get(i).and_then(|n| n.dyn_into::<Element>().ok()) else { continue };
        if let Some(ws) = attr_usize(&el, "data-ws") {
            let we = attr_usize(&el, "data-we").unwrap_or(ws);
            if rel == ws && boundary.is_none() {
                return Some(Point::Before(el));
            }
            if rel == we {
                boundary = Some(Point::After(el.clone()));
            }
            continue;
        }
        // Runs inside widgets are display-only.
        if el.closest("[data-ws]").ok().flatten().is_some() {
            continue;
        }
        let Some(o) = attr_usize(&el, "data-o") else { continue };
        let text = run_text(&el);
        let end = o + text.len();
        if text.is_empty() {
            if o == rel && empty_run.is_none() {
                empty_run = Some(el);
            }
            continue;
        }
        if !(o <= rel && rel <= end) || !visible(&el) {
            continue;
        }
        let node = el.first_child()?;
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
