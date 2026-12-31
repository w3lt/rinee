---
title: Citations and sources
description: Declaring the works you cite, citing them, and placing the list of references.
sidebar:
  order: 13
---

Citing takes three parts: the works are declared at the start of the
document with `@source`, the text cites them with `@cite`, and
`@references()` places the list of the works cited.

```rin
---
title: Typesetting notes
---

@source(knuth84, type=book, title="The TeXbook",
  authors=[@person(given="Donald", family="Knuth")],
  publisher="Addison-Wesley", year=1984)
@source(lamport94, type=book, title="LaTeX: A Document Preparation System",
  authors=[@person(given="Leslie", family="Lamport")], edition="2", year=1994)

# Notes

TeX sets paragraphs as a whole @cite(knuth84, page="96").
Both books cover macros @cite(knuth84; lamport94).

# References

@references()
```

## Declaring sources

`@source(id, …)` declares a work, under an id of your choosing. Sources go at
the start of the document, right after the front matter; a source anywhere
else is an error. A declaration may run over several lines.

Every source has a `type` and a `title`:

| Field | Value |
|---|---|
| `type` | `article`, `book`, `chapter`, `paper`, `report`, `thesis`, `webpage` or `misc` |
| `title` | text |
| `authors`, `editors` | a list of names: `[@person(…), @org("…")]` |
| `year` | a whole number |
| `container` | text: the journal, book or site holding the work |
| `publisher`, `place`, `edition`, `volume`, `issue`, `pages`, `doi`, `isbn`, `url` | strings |

Any other field, or a value of another kind, is an error.

### Values

- A string is written in double quotes, as written: `"Addison-Wesley"`.
- A number is written as is: `1984`. Commands that take other numbers
  write them the same way, with `-` for a negative one and `.` for the
  decimal point: `-5`, `0.25`. A year is a whole number, with no sign.
- A list is written in brackets: `[@person(…), @person(…)]`.
- A person is `@person(given="…", middle="…", family="…")`; an organization
  is `@org("…")`.
- Text, for `title` and `container`, is a string, or `@format(…)` for text
  with Rin formatting: `title=@format(On *E. coli*)`. Parentheses in it
  come in pairs, or are [escaped](../escaping/#parentheses).

## Citing

| Write | For |
|---|---|
| `@cite(knuth84)` | one source |
| `@cite(knuth84; lamport94)` | several, separated by `;` |
| `@cite(knuth84, page="96")` | a place in it: `page`, `chapter` or `section`, as a string |
| `@cite(knuth84, page="96"; lamport94, chapter="3")` | several, each with its place |

A citation reads as the citation style writes it: in the editor (away from the
caret) and in the PDF, where it links to the list of references. A citation of
several sources links to the first one's entry.

## The list of references

`@references()` on a line of its own places the list. It holds only the
sources cited, each written as the style writes a work of its type.

## Citation style

The front matter's `citation-style` sets how citations read. rinee knows one
style, `ieee`, the default. IEEE numbers sources in the order they are first
cited: `[1]`, `[1], [3]`, `[1]–[3]` for three or more in a row, `[2, p. 12]`
with a place. The list is in the same order. What a footnote cites counts from
the footnote's first mark in the text, wherever the footnote is written.

## Mistakes

| What | Is |
|---|---|
| Citing a source that isn't declared | an error |
| Placing `@references()` twice | an error |
| Citing without `@references()` | a warning |
| A source nothing cites | a warning |

The [Sources pane](../../editor/panels/#the-sources-pane) lists, edits and
adds sources without writing their declarations by hand.
