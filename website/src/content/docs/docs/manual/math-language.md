---
title: The Rin math language
description: How formulas are written, from scripts and fractions to matrices.
sidebar:
  label: Math language
  order: 5
---

Rin math is written the way it reads on paper. Its rules are few and strict:
each thing has one way to be written, nothing is guessed, and spaces never
change what a formula means. This page covers what you need to write
formulas; the full grammar is in
[the specification](https://github.com/w3lt/rinee/blob/main/rinc/spec/math.md).

## The basics

- **Letters are variables** and are set in italics. Letters side by side
  multiply: `2ab` is 2 times a times b.
- **`@name` is a name from the library**; everything else is literal.
  `alpha` is the letters a, l, p, h, a; `@alpha` is α.
- **Parentheses always show.** `(…)` is drawn; `@(…)` groups without being
  drawn.
- **Spaces only separate.** `@pi r` is π times r; `x^2+y^2` and `x^2 + y^2`
  are the same formula. Symbols are read longest first, so a space can keep
  two apart: `n!=1` is n ≠ 1, while `n! = 1` is n factorial equals 1.

```rin
The circle's area is $@pi r^2$, its circumference $2@pi r$,
and $e^@(i@pi) + 1 = 0$.
```

Characters other than plain ASCII are written by name: write `@alpha`, not
`α`, and `<=`, not `≤`. An error says which name to use.

## Scripts

`x^2` is a superscript and `x_i` a subscript. A script is **one** item:
`x^(n+1)` is drawn with its parentheses, `x^@(n+1)` without. So `a_ij` is
a_i times j; write `a_@(ij)` for both letters below.

A sign may start a script: `x^-1`, `e^-x`. A base takes one subscript and
one superscript, in either order: `x_i^2` is `x^2_i`. A prime comes before
the scripts: `f'_i`.

```rin
@math()
x_@(n+1) = x_n - f(x_n)/f'(x_n)
@end(math)
```

A function's name followed by `(…)` is the function applied to what the
brackets hold, and a script after the `)` is on all of it: `@sin(x)^2` is
the square of sin x. A script on the name comes before the brackets:
`@sin^2(x)` is sin²x, and `@log_2(x)` is the logarithm to base 2. `@max(a,b)`
is a function too; `@max` with a script, `@max_@(x@in S)`, takes its
limits as `@lim` does. A letter is no function: `f(x)` is f beside a
drawn `(x)`, except in a [plot](../plots/), which defines its functions.
A function applied is one item, so a script holds it whole: `2^@sin(x)` is
2 to the sin x. One with scripts of its own is grouped there:
`2^@(@log_2(x))`.

## Fractions

`/` is a fraction, and takes the items written next to each other on each
side: `2ab/3c` is 2ab over 3c, and `1/2x` is 1 over 2x. Any operator ends
them: `a+b/c` is a + b/c. So does a differential: `1/x @dx` is 1/x times dx,
and `1/@(x @dx)` puts dx under the bar.

To put a sum over or under the bar, group it: `@(a+b)/@(c+d)`, or
`(a+b)/(c+d)` to draw the parentheses. `a/b/c` is an error; write
`@(a/b)/c`.

## Operators and relations

| Write | For |
|---|---|
| `+` `-` `*` | plus, minus, a multiplication dot |
| `=` `!=` `<` `>` `<=` `>=` | =, ≠, <, >, ≤, ≥ |
| `->` `<-` `<->` `=>` `<=>` | →, ←, ↔, ⇒, ⇔ |
| `@pm` `@times` `@div` | ±, ×, ÷ |
| `@approx` `@equiv` `@in` `@subset` | ≈, ≡, ∈, ⊂ |
| `...` | an ellipsis, … |
| `'` `!` | a prime, a factorial |

## Sums, integrals and limits

`@sum`, `@prod`, `@int`, `@lim` and their kin take their limits as scripts,
set below and above in a display formula. Their body is what follows, up to
the next `+`, `-`, relation or closing bracket.

```rin
@math()
@sum_@(i=1)^n i = n(n+1)/2
@end(math)

@math()
@int_0^1 x^2 @dx = 1/3
@end(math)

@math()
@lim_@(x->0) @sin(x)/x = 1
@end(math)
```

`@dx` is the differential dx, set upright; `@d(@theta)` is dθ, and `@d`
alone is the d by itself, for `@d^2 y/@dx^2`. Plain `dx` is d times x.

## Structures

Names that take arguments are written `@name(…)`, the arguments separated by
commas. Their parentheses aren't drawn.

| Write | For |
|---|---|
| `@sqrt(x)`, `@root(n, x)` | a square root, an n-th root |
| `@abs(x)`, `@norm(x)` | \|x\|, ‖x‖ |
| `@floor(x)`, `@ceil(x)` | ⌊x⌋, ⌈x⌉ |
| `@binom(n, k)` | a binomial coefficient |
| `@vec(a, b, c)` | a column vector |
| `@mat(a, b; c, d)` | a matrix, rows separated by `;` |
| `@cases(v, c; w, d)` | a piecewise definition: each row a value and its condition |
| `@hat(x)`, `@bar(x)`, `@tilde(x)`, `@dot(x)`, `@arrow(x)` | accents |
| `@bold(x)`, `@bb(R)`, `@cal(x)`, `@frak(x)` | bold, ℝ, calligraphic, fraktur |
| `@gap(1)` | a space 1 em wide |

```rin
@math()
@abs(x) = @cases(x, "if" x >= 0; -x, "otherwise")
@end(math)

@math()
A = @mat(1, 2; 3, 4), @gap(1) v = @vec(x, y)
@end(math)
```

## Text in a formula

Text in double quotes is set upright, as written, spaces kept:
`v_"max"`, `x "if" x > 0`. `\"` writes a quotation mark inside.

## Names

- **Greek letters:** `@alpha` to `@omega`, and `@Alpha` to `@Omega` for
  capitals; also `@varepsilon`, `@vartheta`, `@varphi` and the other
  variants.
- **Constants:** `@pi` π and `@e`, Euler's number. A plain `e` is a
  variable, as every letter is: write `@e` for the constant.
- **Symbols:** `@infinity` ∞, `@partial` ∂, `@nabla` ∇, `@forall` ∀,
  `@exists` ∃, `@emptyset` ∅, `@degree` °, `@cdots` ⋯, and more.
- **Functions,** set upright: `@sin`, `@cos`, `@tan`, `@log`, `@ln`,
  `@exp`, `@det`, `@max`, `@min`, `@gcd`, and more.

The [specification](https://github.com/w3lt/rinee/blob/main/rinc/spec/math.md#symbols-and-functions)
lists every name.

## Escapes

A `\` before an ASCII punctuation character writes that character, with no
meaning: `\^`, `\_`, `\@`, `\$`. `&`, `#`, `~` and `` ` `` mean nothing in
math; write `\&` and so on.

## Mistakes rinee points out

Errors keep a formula from rendering, and say what to write instead:

```rin nocheck
$e^-x^2$     two superscripts on e: write e^@(-x^2)
$a/b/c$      chained fractions: write @(a/b)/c
$@sqrt x$    @sqrt takes arguments: write @sqrt(x)
$α$          write symbols by name: write @alpha
```

A group that changes nothing, such as `@(x)`, is a warning, with the simpler
spelling.
