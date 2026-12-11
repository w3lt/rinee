---
title: Callouts and environments
description: Note, tip and warning boxes, folding sections, and numbered theorems.
sidebar:
  order: 10
---

A block between `::: kind` and `:::` sets its content apart: as a callout,
or as a theorem-like environment. The kind may be followed by a title.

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
[label](../references/) after their title, or after the kind when they
have none.

```rin
@callout(definition) {#def-geom}
@title(Geometric series)
A series whose terms have a constant ratio $r$.
@end(callout)

@callout(theorem) {#thm-conv}
The series of @ref(def-geom) converges when $@abs(r) < 1$.
@end(callout)

@callout(proof)
Its partial sums are $@(1 - r^@(n+1))/@(1 - r)$.
@end(callout)

By @ref(thm-conv), the sum is $1/@(1 - r)$.
```

They hold any blocks: paragraphs, lists, formulas, tables. **Insert ›
Callout** and **Insert › Environment** add each, with the caret inside.
