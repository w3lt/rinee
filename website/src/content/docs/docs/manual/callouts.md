---
title: Callouts and environments
description: Note, tip and warning boxes, folding sections, and numbered theorems.
sidebar:
  order: 11
---

A block between `@callout(kind)` and `@end(callout)`, each on a line of its
own, sets its content apart: as a callout, or as a theorem-like
environment. Its title, if it has one, is `@title(…)` on the line after the
opener: text on one line, with its styles, formulas and references.
Parentheses in it come in pairs: `@title(Results (draft))`. Write
[`\(` or `\)`](../escaping/#parentheses) for one on its own.

## Callouts

`note`, `tip`, `warning`, `important`, `caution` and `details` are boxes,
each in its own color, with an optional title.

```rin
@callout(note)
The timings were taken on a laptop running on battery.
@end(callout)

@callout(tip)
@title(Recommendation)
Run each task five times and keep the median.
@end(callout)

@callout(warning)
Results from the first run are slower: caches are cold.
@end(callout)
```

Callouts aren't numbered, so they can't take a label.

## Environments

`theorem`, `lemma`, `definition`, `example` and `proof` are the environments
of mathematical writing. All but proofs are numbered, and take a
[label](../references/) after their opener: `@callout(theorem) {#thm-conv}`.

```rin
@callout(definition) {#def-geom}
@title(Geometric series)
A series whose terms have a constant ratio $r$.
@end(callout)

@callout(theorem) {#thm-conv}
The series of @ref(def-geom) converges when $@abs(r) < 1$.
@end(callout)

@callout(proof)
@title(Proof of @ref(thm-conv))
Its partial sums are $@(1 - r^@(n+1))/@(1 - r)$.
@end(callout)

By @ref(thm-conv), the sum is $1/@(1 - r)$.
```

They hold any blocks: paragraphs, lists, formulas, tables, other callouts.
A `@title(…)` after the content, or a second one, is an error. **Insert ›
Callout** and **Insert › Environment** add each, with the caret inside.

`@end(callout)` closes the innermost callout, with anything left open in it,
such as a formula without its `@end(math)`: that is an error, and what comes
after the callout isn't affected. In a code block without its `@end(code)`,
`@end(callout)` is code: the block, and the callout, run to the end of the
document.
