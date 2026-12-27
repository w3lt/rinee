---
title: Figures and images
description: Images as numbered figures, their caption, size and label.
sidebar:
  order: 7
---

An image is a figure: `@img(` at the start of a line, the image's path in
quotes, and `)`. It stands on its own, numbered, with its caption under it.

```rin
@img("assets/chart.png", caption="Throughput by tool")
```

The path is the only argument an image needs. The others are optional, in
any order, each `key=value`:

| Argument | What it is |
|---|---|
| `caption` | the text under the figure: a string, `"…"`, or `@format(…)` for text with markup |
| `width` | how wide the image is set, as a string: a number and a unit |
| `height` | how tall the image is set, as a string: a number and a unit |

## Caption

A caption in quotes is taken as written. `@format(…)` keeps its markup:
emphasis, code, math and the rest, on one line, with
[references](../references/), [citations](../citations/) and
[footnotes](../definitions-and-footnotes/). Parentheses in it come in pairs,
or are [escaped](../escaping/#parentheses).

```rin
@img("assets/speed.png", caption=@format(Speed of *our* tool for $n = 10$.[^runs]))

[^runs]: The mean of five runs.
```

A caption shows something: to have none, leave `caption` out. The captions of
[charts](../charts/) and [plots](../plots/) are written the same way.

## Size and label

`width` or `height` is a number and a unit: `%` (of the text's width, up to
100), `cm`, `mm`, `in`, `pt`, `em` or `px`. With one of them, the image keeps
its shape; with both, it fills that box. An image is never set wider than
the text.

A [label](../references/) goes after the closing `)`, a space before it:

```rin
@img("assets/chart.png", caption="Throughput by tool", width="60%") {#fig-chart}

As @ref(fig-chart) shows, ours is faster.

@img("assets/setup.jpg",
     caption="The setup",
     height="5cm")
```

An image may run over several lines, as the last one does: it ends at the
`)` closing it. One left open runs to the end of the callout it is in, or
of the document.

## Image files

The PDF can draw PNG and JPEG images. An image is a file in the document's
folder or a folder under it, written as its path from the document: no `/`
first, no `..` and no `:`. In the string, `\"` writes a quote and `\\` a
backslash.

These are errors, which keep the document from being exported:

- an image that is missing, or outside the document's folder;
- an image from the web (`https://…`);
- an image in another format;
- `@img(` anywhere but at the start of a line: in text, a list item or a
  quote;
- an `@img(` left open.

[Images in the editor](../../editor/images/) explains how pasting and
dropping images stores them beside the document. A [chart](../charts/) is
a figure too, drawn from a CSV file's data, and so is a [plot](../plots/),
drawn from functions of x.
