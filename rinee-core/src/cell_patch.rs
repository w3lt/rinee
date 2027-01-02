//! What to change on the page when a block with a table is drawn anew: laying
//! out a long table again for each key pressed in it takes too long.

/// The attributes that hold a place in the source.
const PLACES: [&str; 5] = ["data-o", "data-ws", "data-we", "data-ts", "data-te"];

/// How to get from a drawing of a block to a newer one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Patch<'n> {
    /// The cells that are drawn otherwise: which of the block's cells, and
    /// its HTML.
    pub cells: Vec<(u32, &'n str)>,
    /// Then, the places that moved: which of the block's elements that have
    /// one, the attribute's name, and its value.
    pub places: Vec<(u32, &'static str, &'n str)>,
    /// How many elements have a place, once the cells are replaced.
    pub placed: u32,
}

/// What to change of a block drawn as `old` to have it drawn as `new`, or
/// nothing if more than its cells and places differs.
pub fn between<'n>(old: &str, new: &'n str) -> Option<Patch<'n>> {
    let (was, now) = (pieces(old), pieces(new));
    if was.len() != now.len() || now.len() < 2 {
        return None;
    }
    let mut patch = Patch::default();
    for (i, (was, now)) in was.into_iter().zip(now).enumerate() {
        // Between two cells is a piece that is none.
        let cell = (i % 2 == 1).then_some(i as u32 / 2);
        let first = (patch.places.len(), patch.placed);
        if !moves(was, now, &mut patch) {
            patch.places.truncate(first.0);
            patch.cells.push((cell?, now));
            patch.placed = first.1 + now.split('<').filter(|tag| places(tag).next().is_some()).count() as u32;
        }
    }
    Some(patch)
}

/// `html` cut before and after each table cell.
fn pieces(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    for (i, _) in html.match_indices('<') {
        let tag = &html[i..];
        let start = tag.starts_with("<td ") || tag.starts_with("<th ");
        if start || tag.starts_with("</td>") || tag.starts_with("</th>") {
            let cut = if start { i } else { i + "</td>".len() };
            out.push(&html[from..cut]);
            from = cut;
        }
    }
    out.push(&html[from..]);
    out
}

/// Whether `was` and `now` differ in nothing but places, which go to `patch`.
fn moves<'n>(was: &str, now: &'n str, patch: &mut Patch<'n>) -> bool {
    let (mut was, mut now) = (was.split('<'), now.split('<'));
    loop {
        let (a, b) = match (was.next(), now.next()) {
            (Some(a), Some(b)) => (a, b),
            (None, None) => return true,
            _ => return false,
        };
        if a != b {
            if !same_without_places(a, b) {
                return false;
            }
            let moved = places(a).zip(places(b)).filter(|(a, b)| a.1 != b.1);
            patch.places.extend(moved.map(|(_, (name, value))| (patch.placed, name, value)));
        }
        patch.placed += u32::from(places(b).next().is_some());
    }
}

/// The places in a tag, and in the text after it, which has none: its quotes
/// are escaped.
fn places(tag: &str) -> impl Iterator<Item = (&'static str, &str)> {
    tag.split(" data-").skip(1).filter_map(|attr| {
        let (name, rest) = attr.split_once("=\"")?;
        let name = PLACES.into_iter().find(|p| p["data-".len()..] == *name)?;
        Some((name, rest.split_once('"')?.0))
    })
}

fn same_without_places(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (a.split(" data-"), b.split(" data-"));
    loop {
        match (a.next(), b.next()) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => match (without_place(a), without_place(b)) {
                (Some(a), Some(b)) if a == b => {}
                _ => return false,
            },
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// The name of an attribute that holds a place, and what follows its value.
fn without_place(attr: &str) -> Option<(&str, &str)> {
    let (name, rest) = attr.split_once("=\"")?;
    PLACES.iter().any(|p| p["data-".len()..] == *name).then_some(())?;
    Some((name, rest.split_once('"')?.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html::{NoResources, render};

    fn drawn(src: &str) -> String {
        render(src, rinc::analyze(src).document(), usize::MAX..usize::MAX, &NoResources).swap_remove(0).html
    }

    const TABLE: &str = "@table()\n@header(a; b)\n@row(1; **2**)\n@row(3; <)\n@end(table)";

    #[test]
    fn a_cell_typed_in_is_replaced_and_those_after_it_move() {
        let (old, new) = (drawn(TABLE), drawn(&TABLE.replace("(1;", "(1x;")));
        let patch = between(&old, &new).unwrap();
        let [(2, cell)] = patch.cells[..] else { panic!("{patch:?}") };
        assert!(cell.starts_with("<td ") && cell.ends_with("</td>") && cell.contains(">1x<"), "{cell}");
        let count = |html: &str| PLACES[..4].iter().map(|p| html.matches(&format!(" {p}=\"")).count()).sum::<usize>();
        assert_eq!(patch.placed as usize, count(&new) - new.matches(" data-we=\"").count());
        // The table's end, and the runs of the cells after it.
        type Places<'p> = Vec<(u32, &'static str, &'p str)>;
        let (te, runs): (Places, Places) = patch.places.iter().partition(|p| p.1 == "data-te");
        assert_eq!((te.len(), te[0].0), (1, 0));
        assert!(runs.iter().all(|p| p.1 == "data-o" && p.0 > 3), "{runs:?}");
        assert_eq!(runs.len(), 4, "`**`, `2`, `**` and `3`");
    }

    #[test]
    fn a_table_of_another_shape_is_drawn_anew() {
        let old = drawn(TABLE);
        assert_eq!(
            between(&old, &old),
            Some(Patch { placed: between(&old, &old).unwrap().placed, ..Patch::default() })
        );
        for new in [
            TABLE.replace("@row(3; <)\n", ""),
            TABLE.replace("@row(3; <)", "@row(3; 4)"),
            TABLE.replace("@table()", "@table(caption=\"C\")"),
            "Text".to_owned(),
        ] {
            assert_eq!(between(&old, &drawn(&new)), None, "{new}");
        }
        assert_eq!(between("", &old), None, "one to draw whatever it was");
        assert_eq!(between(&drawn("a"), &drawn("b")), None);
    }

    #[test]
    fn text_that_looks_like_a_place_is_text() {
        let src = |n: u32| format!("@table()\n@header(a <td data-o=\"{n}\")\n@end(table)");
        let patch_of = |a: &str, b: &str| between(a, b).map(|p| (p.cells.len(), p.places.len()));
        assert_eq!(patch_of(&drawn(&src(1)), &drawn(&src(2))), Some((1, 0)));
    }
}
