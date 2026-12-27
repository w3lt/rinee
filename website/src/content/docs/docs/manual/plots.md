---
title: Plots
description: Plots of functions of x, written in Rin math, as numbered figures.
sidebar:
  order: 9
---

A plot draws functions of x, each written in [Rin math](../math-language/).
It is a figure: numbered with the images and charts, its caption under it,
and referred to as they are. It starts with `@plot(…)` at the start of a
line, holds one function a line, and ends with `@end(plot)`:

```rin
@plot(xmin=-5, xmax=5, caption="Mathematical functions") {#fig-functions}
f(x) = x^2
g(x) = f(x) + 1
h(x) = @sin(x)
@end(plot)

@ref(fig-functions) shows a parabola, the same moved up, and a sine.
```

## The plot

`xmin` and `xmax`, the range of x drawn, are required. The others are
optional, in any order, each `key=value`:

| Argument | What it is |
|---|---|
| `xmin`, `xmax` | the least and greatest x drawn, as numbers: `-5`, `0.25` |
| `ymin`, `ymax` | the least and greatest y shown, as numbers; both or neither |
| `caption` | the text under the plot, as [a figure's](../figures/#caption): a string, `"…"`, or `@format(…)` for text with markup |
| `xlabel` | the x axis' title, as a string |
| `ylabel` | the y axis' title, as a string |
| `width` | how wide the plot is set, as a string: a number and a unit |
| `height` | how tall the plot is set, as a string: a number and a unit |

Numbers are written without quotes, with `.` for the decimal point and a
`-` before them if negative. `xmin` is less than `xmax`, and `ymin` less
than `ymax`.

The x axis runs exactly from `xmin` to `xmax`. Without `ymin` and `ymax`,
the y axis runs from the least to the greatest value of the functions at
257 evenly spaced x, but those beside an asymptote, rounded out to its
ticks; with them, exactly from one to the other. Neither axis is made to
include 0.

`width`, `height` and the label are as for a [chart](../charts/#the-chart).

## Functions

Each line between `@plot(…)` and `@end(plot)` defines one function, or is
blank. A definition is the function's name, a letter other than `x`, its
`(x)`, `=`, and its value:

```rin
@plot(xmin=-1, xmax=2)
f(x) = 3x^2 - 2x + 1
@end(plot)
```

A plot draws up to 16 functions. Each takes the next color of the charts'
sequence, in order, and a legend lists them when there are two or more.

The value is Rin math, read as any formula is. It may use:

- `x`, and numbers: `2`, `0.5`;
- `@pi` and `@e`;
- `+`, `-`, `*`, `/`, and juxtaposition for a product: `2x`, `x@sin(x)`;
- powers, `x^2`, and roots, `@sqrt(x)` and `@root(3, x)`;
- `@sin`, `@cos`, `@tan`, `@cot`, `@sec`, `@csc`, `@arcsin`, `@arccos`,
  `@arctan`, `@sinh`, `@cosh`, `@tanh`, `@coth`, `@exp`, `@ln`, `@lg`,
  `@sgn`, each applied to its `(…)`, and `@log_b(x)`, the logarithm to base
  b;
- `@abs(x)`, `@floor(x)` and `@ceil(x)`;
- the functions defined above it, applied: `g(x) = f(x+1)/2`.

A function is defined before it is used, and not in terms of itself. Other
letters are not values: a plot has no variables but `x`, so write `@e`, not
`e`, for Euler's number.

A power of a function's name, `@sin^2(x)`, means the square of `@sin(x)`,
but a plot can't evaluate it yet: write `@sin(x)^2`.

## Where a function has no value

A function has no value where its formula has no real, finite one: `1/x`
at 0, `@sqrt(x)` below 0, `@ln(x)` at 0 and below. There, the curve isn't
drawn: it ends near where its value stops, and starts again where it comes
back.

A plot samples each function at a few hundred points, then more where the
curve needs them, the same ones each time. It never joins two points across
one with no value. It looks for jumps, as `@floor(x)` makes, and for
asymptotes, as `1/x` has at 0, and breaks the curve there. These are found
among the samples, so:

- a jump smaller than the curve's change between neighboring samples may
  be drawn as a steep line;
- a gap narrower than the samples' spacing may be drawn across;
- a spike between two samples may be missed, or cut short;
- a curve steep enough may be broken where it is continuous;
- what the curve does between the 257 evenly spaced x may run past the
  automatic y range, and be cut off.

A narrower range of x, `xmin` to `xmax`, resolves more. Values near an
asymptote can make the automatic y range tall: give `ymin` and `ymax` to
show less, or more.

## In the editor

With the caret outside it, a plot is drawn as the PDF draws it; inside it,
its text shows, to edit. Clicking it puts the caret in it. Typing a
function suggests the math library's names, as in any formula.

## Errors and warnings

These are errors, which keep the document from being exported:

- `xmin` or `xmax` missing; a bound that isn't a number; `ymin` without
  `ymax`, or the reverse; a range whose ends are in the wrong order, or too
  close together for their size;
- a line that isn't a definition, `f(x) = …`;
- a function used before it is defined, defined twice, or in terms of
  itself; a letter other than `x` used as a value;
- what a plot can't evaluate: relations, sums and integrals, text, a
  derivative `f'(x)`, a power of a function's name;
- a function so long to evaluate that its plot would be slow: one using the
  functions above it, each using the ones above it, many times over;
- a plot with no function, or more than 16;
- a plot that may take the document's plots, together, past
  1,000,000,000 operations to draw, about a second's work: each function
  is counted at the most points sampling may take, 2,048, though most
  take fewer;
- a plot left open: one without `@end(plot)` runs to the end of the
  callout it is in, or of the document.

These are warnings: the plot is drawn, and the PDF made.

- no sampled x gives a function a real value, as `@sqrt(-1 - x^2)`;
- with `ymin` and `ymax`, every sampled value of a function is above or
  below them.
