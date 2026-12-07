---
title: Figures and images
description: Images as numbered figures, their size and their label.
sidebar:
  order: 7
---

An image alone in a paragraph is a figure: numbered, with its caption under
it.

```rin
![Throughput by tool](assets/chart.png)
```

The text in brackets is the caption. In the exported PDF, it is also what a
screen reader says for the image.

## Size and label

After the image, braces may hold a size and a [label](../references/), both
optional:

```rin
![Throughput by tool](assets/chart.png){width=60% #fig-chart}

As @ref(fig-chart) shows, ours is faster.

![The setup](assets/setup.jpg){height=5cm}
```

`width` or `height` is a number and a unit: `%` (of the text's width, up to
100), `cm`, `mm`, `in`, `pt`, `em` or `px`.

## Image files

The PDF can draw PNG and JPEG images. An image is a file in the document's
folder or a folder under it, written as its path from the document: no `/`
first, no `..` and no `:`.

These are errors, which keep the document from being exported:

- an image that is missing, or outside the document's folder;
- an image from the web (`https://…`);
- an image in another format;
- an image inside a line of text, rather than alone in its paragraph.

[Images in the editor](../../editor/images/) explains how pasting and
dropping images stores them beside the document.
