---
title: Text formatting
description: Emphasis, highlight, sub- and superscripts, color, links and line breaks.
sidebar:
  order: 1
---

## Emphasis and strong text

| Write | For |
|---|---|
| `*emphasis*` | *emphasis*, set in italics |
| `**strong**` | **strong**, set in bold |
| `==highlight==` | highlighted text |
| `~~strike~~` | ~~struck through~~ text |
| `H~2~O` | a subscript: H₂O |
| `m^2^` | a superscript: m² |

An underscore is always text: `_this_` is not emphasis. A subscript or
superscript holds no spaces.

```rin
The **first** run was *slower*, but ==every== result held.
Water is H~2~O; the room is 12 m^2^. The ~~old~~ plan is gone.
```

## Color

`{red}text{/}` colors text. The color is a CSS color name (`red`,
`green`, `teal`, …) or a hex code: `#rrggbb`, or `#rrggbbaa` with an alpha.
`{bg:yellow}text{/}` shades the text's background instead, and takes the same
colors. `{/}` ends either.

```rin
Results were {green}**good**{/} on four tasks and {#e03e3e}poor{/} on one.
The {bg:#fff3a3}open questions{/} are listed at the end.
```

Text in braces that isn't a color, such as `{hello}`, is text.

## Links

```rin
See [the project page](https://example.org) or
[the spec](https://example.org/spec "Rin's specification").
Write to <team@example.org>, or read <https://example.org/news>.
```

- `[text](url)` links the text; `[text](url "title")` adds a title, shown on
  hover.
- `<https://…>` and `<name@example.com>` link an address shown as itself.
- An address written without these is text.
- Parentheses in an address come in pairs, as in
  `[Rust](https://en.wikipedia.org/wiki/Rust_(programming_language))`, or are
  [escaped](../escaping/#parentheses).

### Links to headings

A link to `#` and a heading's words goes to that heading: `[see the plan](#next-steps)`
goes to `## Next steps`. The words are written in lower case, with hyphens
for spaces and punctuation left out: `# Rin's guide` is `#rins-guide`. A
heading whose words make a name already taken gets `-1`, `-2` and so on,
whichever is free. A link may also name a heading's [label](../references/):
`[the summary](#sec-summary)`.

```rin
# Next steps {#sec-next}

Measure again. [The summary](#summary) has the numbers,
and [this section](#sec-next) the plan.

# Summary

Four of five tasks were faster.
```

In the editor ⌘-click follows such a link, typing `](#` suggests the headings,
and a link to no heading is underlined in red, so renaming a heading shows the
links it breaks. In the PDF the link goes to the heading's page.

## Line breaks

A line in a paragraph continues the same paragraph. To break the line there,
end it with `\`:

```rin
Research team\
Building 4, room 12
```

## Quotation marks

Straight quotes become curly in the PDF, as the document's
[language](../front-matter/) writes them: `"so"` becomes “so” in English and
„so“ in German. `\"` keeps a straight one.
