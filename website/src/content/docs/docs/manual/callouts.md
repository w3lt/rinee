---
title: Callouts and environments
description: Note, tip and warning boxes, folding sections, and numbered theorems.
sidebar:
  order: 9
---

A block between `::: kind` and `:::` sets its content apart: as a callout,
or as a theorem-like environment. The kind may be followed by a title.

## Callouts

`note`, `tip`, `warning`, `important` and `caution` are boxes, each in its own
color, with an optional title. `details` is a section a reader can fold away.

```rin
::: note
The timings were taken on a laptop running on battery.
:::

::: tip Recommendation
Run each task five times and keep the median.
:::

::: warning
Results from the first run are slower: caches are cold.
:::
```

Callouts aren't numbered, so they can't take a label.

## Environments

`theorem`, `lemma`, `definition`, `example` and `proof` are the environments
of mathematical writing. All but proofs are numbered, and take a
[label](../references/) after their title, or after the kind when they
have none.

```rin
::: definition Geometric series {#def-geom}
A series whose terms have a constant ratio $r$.
:::

::: theorem {#thm-conv}
The series of @ref(def-geom) converges when $@abs(r) < 1$.
:::

::: proof
Its partial sums are $@(1 - r^@(n+1))/@(1 - r)$.
:::

By @ref(thm-conv), the sum is $1/@(1 - r)$.
```

They hold any blocks: paragraphs, lists, formulas, tables. **Insert ›
Callout** and **Insert › Environment** add each, with the caret inside.
