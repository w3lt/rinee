//! The inputs benchmarks run on: deterministic text, generated here, and
//! the images some of it points to. Nothing comes from rinee's crates, so
//! a pull request cannot change what is measured.

/// What a workload represents. A workload may have several types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkloadType {
    /// Ordinary usage.
    Typical,
    /// Unusually large input.
    Large,
    /// Structurally complex input.
    Complex,
    /// Malformed, extreme or adversarial input.
    Pathological,
    /// The same shape at growing sizes.
    Scaling,
}

impl WorkloadType {
    pub fn label(self) -> &'static str {
        match self {
            WorkloadType::Typical => "typical",
            WorkloadType::Large => "large",
            WorkloadType::Complex => "complex",
            WorkloadType::Pathological => "pathological",
            WorkloadType::Scaling => "scaling",
        }
    }
}

/// A named input, generated at each of its scales.
pub struct Workload {
    pub name: &'static str,
    pub types: &'static [WorkloadType],
    /// One scale unless the workload is a scaling one.
    pub scales: &'static [usize],
    /// The text at a scale: the same text every time.
    pub generate: fn(usize) -> String,
    /// The images the text points to, by URL.
    pub images: &'static [(&'static str, &'static [u8])],
}

/// A fingerprint of a workload's input: its text and its images. Both
/// revisions must report the same one to be compared.
pub fn hash(w: &Workload, text: &str) -> u64 {
    let mut h = Fnv::default();
    h.write(text.as_bytes());
    for (url, bytes) in w.images {
        h.write(url.as_bytes());
        h.write(bytes);
    }
    h.0
}

/// FNV-1a, 64 bits; lengths are hashed too, so the parts can't run together.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for &b in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

use WorkloadType::*;

/// Every workload, for the checks below.
#[cfg(test)]
static ALL: &[&Workload] = &[&MIXED, &MIXED_SCALING, &LARGE, &SCOPES, &UNMATCHED, &PARAGRAPH, &NESTING, &FIGURES];

/// Prose with the usual inline markup, a list and a table per section.
pub const MIXED: Workload = Workload { name: "mixed", types: &[Typical], scales: &[40], generate: mixed, images: &[] };

/// [`MIXED`] at growing sizes.
pub const MIXED_SCALING: Workload =
    Workload { name: "mixed-scaling", types: &[Scaling], scales: &[25, 100, 400, 1600], generate: mixed, images: &[] };

/// A long document of [`MIXED`] sections.
pub const LARGE: Workload = Workload { name: "large", types: &[Large], scales: &[800], generate: mixed, images: &[] };

/// Many scopes: sources, citations, formulas with brackets, code and math
/// blocks, containers two deep.
pub const SCOPES: Workload =
    Workload { name: "scopes", types: &[Complex], scales: &[1], generate: scopes, images: &[] };

/// Long lines of delimiters that never close.
pub const UNMATCHED: Workload = Workload {
    name: "unmatched-delimiters",
    types: &[Pathological, Large],
    scales: &[1],
    generate: unmatched,
    images: &[],
};

/// One long paragraph of short lines.
pub const PARAGRAPH: Workload =
    Workload { name: "long-paragraph", types: &[Large], scales: &[1], generate: paragraph, images: &[] };

/// Quotes, containers and brackets nested far deeper than anyone writes.
pub const NESTING: Workload =
    Workload { name: "deep-nesting", types: &[Pathological], scales: &[1], generate: nesting, images: &[] };

/// Figures with images, and tables.
pub const FIGURES: Workload = Workload {
    name: "figures",
    types: &[Complex],
    scales: &[1],
    generate: figures,
    images: &[
        ("img/small.png", include_bytes!("../workloads/images/small.png")),
        ("img/wide.png", include_bytes!("../workloads/images/wide.png")),
    ],
};

fn mixed(sections: usize) -> String {
    (0..sections)
        .map(|i| {
            format!(
                "## Section {i}\n\nSome *text* with **bold**, `code`, $x_{i}$ and {{red}}color{{/}} [link](https://e.x).\n\n- item one\n- item two\n\n| a | b |\n|---|---|\n| {i} | 2 |\n\n"
            )
        })
        .collect()
}

fn scopes(_: usize) -> String {
    let sources: String = (0..200)
        .map(|i| format!("@source(s{i}, type=book, title=\"Title {i}\", year=2000,\n  authors=[@person(given=\"A\", family=\"B{i}\")])\n"))
        .collect();
    let body: String = (0..400)
        .map(|i| {
            format!(
                "@callout(theorem) {{#thm-{i}}}\n@title(T{i})\n@callout(note)\nSee @cite(s{}), $f(x) = @sqrt(x^2 + (y_{i} - 1)^2)$ and `a{i}`.\n@end(callout)\n@math()\n@sum_@(k=1)^n (a_k + [b_k, c_k))\n= 0\n@end(math)\n@code(rust)\nfn f() {{ {i} }}\n@end(code)\n@end(callout)\n\n",
                i % 200
            )
        })
        .collect();
    format!("{sources}\n{body}@references()\n")
}

fn unmatched(_: usize) -> String {
    let line: String = (0..2000).map(|_| "a *b [c {red}d ~e ==f ^g ").collect::<String>() + "\n";
    line.repeat(20)
}

fn paragraph(_: usize) -> String {
    (0..20_000).map(|i| format!("word {i} and *more* words\n")).collect()
}

fn nesting(_: usize) -> String {
    let quote = "> ".repeat(5_000) + "deep\n\n";
    let callouts = "@callout(note)\n".repeat(2_000) + "inside\n\n";
    let formula = "$".to_string() + &"(".repeat(2_000) + "x$\n";
    quote + &callouts + &formula
}

fn figures(_: usize) -> String {
    let table =
        "| a | b | c | d | e | f |\n|---|---|---|---|---|---|\n".to_string() + &"| 1 | 2 | 3 | 4 | 5 | 6 |\n".repeat(3);
    (0..30)
        .map(|i| {
            format!(
                "## Part {i}\n\nA paragraph about part {i}.\n\n@img(\"img/small.png\", caption=\"Small {i}\")\n\n@img(\"img/wide.png\", caption=\"Wide {i}\", width=\"80%\")\n\n{table}\n"
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generators_are_deterministic() {
        for w in ALL {
            for &s in w.scales {
                assert_eq!((w.generate)(s), (w.generate)(s), "{}", w.name);
            }
        }
    }

    #[test]
    fn hash_covers_text_and_images() {
        assert_ne!(hash(&MIXED, "a"), hash(&MIXED, "b"));
        assert_ne!(hash(&FIGURES, "a"), hash(&MIXED, "a"));
    }

    #[test]
    fn scaling_grows() {
        let sizes: Vec<usize> = MIXED_SCALING.scales.iter().map(|&k| (MIXED_SCALING.generate)(k).len()).collect();
        assert!(sizes.windows(2).all(|w| w[1] > w[0] * 3), "{sizes:?}");
    }

    #[test]
    fn every_type_is_used() {
        for t in [Typical, Large, Complex, Pathological, Scaling] {
            assert!(ALL.iter().any(|w| w.types.contains(&t)), "{t:?}");
        }
    }

    #[test]
    fn nesting_is_deep() {
        assert!((NESTING.generate)(1).matches("> ").count() >= 5_000);
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<&str> = ALL.iter().map(|w| w.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ALL.len());
    }
}
