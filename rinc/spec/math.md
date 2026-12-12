# Rin math

Rin math is written the way it reads on paper: `x / y` is a fraction, `x^2`
a superscript, `x_i` a subscript, `@sqrt(x)` a root. Its rules are few and
strict: every construct has one way to be written, nothing is guessed, and
whitespace never changes what a formula means.

Math appears inline between `$` and `$`, or as display math between
`@math()` and `@end(math)` lines (see the crate documentation). This
document defines what goes between them.

## Principles

- **The source looks like the result.** Letters are italic variables, `ab`
  is a times b, `/` is a fraction.
- **`@name` is the library; everything else is literal.** `alpha` is the
  letters a·l·p·h·a; `@alpha` is α.
- **Parentheses always show.** `(…)` is drawn; `@(…)` groups without being
  drawn.
- **Whitespace is not syntax.** It separates tokens (`@pi r`) and nothing
  more; adding or removing it never changes the structure or the spacing.
  A space to draw is written: `@gap(1)`, or inside text.

## Tokens

Tokens are read left to right, longest first.

| Token | Written | Notes |
|---|---|---|
| Number | `12`, `3.14` | digits, optionally `.` and more digits |
| Letter | `x`, `B` | one ASCII letter: a variable |
| Name | `@alpha`, `@sqrt`, `@dx` | `@` and ASCII letters; case matters |
| Group | `@(` … `)` | an invisible group |
| Brackets | `(` `[` `{` … `)` `]` `}` | drawn; any opening closes with any closing, so `[0, 1)` works |
| Text | `"if"` | upright text, as written, its spaces kept, at its ends too; `\"` and `\\` inside |
| Escape | `\` and an ASCII punctuation character | that character, with no meaning: `\\`, `\^`, `\_`, `\@`, `\"`, `\$`, `\/`, `\{` … |
| Operators | `+ - * = < > <= >= != \| : -> <- <-> => <=>` | see below |
| Marks | `/ ^ _ ' ! , ;` | fraction, scripts, prime, factorial, separators |
| Punctuation | `.` `?` `%` `...` | drawn as written; `...` is … |

Longest first means `<=>` before `<=`, `<->` before `<-`, `!=` before `!`
(write `n! = 1` for a factorial equal to 1), and `<-` before `<` (write
`a < -b` for a less than minus b). A space between two tokens only keeps
them apart.

Characters other than ASCII are written by name: `α` is an error that says
to write `@alpha`, and `≤` one that says to write `<=`. Inside text any
character is allowed. `&`, `#`, `~` and `` ` `` have no meaning in math;
write `\&` and so on for the character.

## Atoms

An atom is one of: a number, a letter, a name that is a symbol or function
(`@alpha`, `@sin`), text, an escape, punctuation, a bracketed expression
`(…)`, a group `@(…)`, a structure with its arguments (`@sqrt(…)`), a
differential (`@dx`, `@d(…)`, `@d`), or a function applied to its
arguments (`@sin(x)`, see [Functions](#functions)).

## Precedence

Strongest first. Whitespace has no part in it.

| # | Construct | Written | Takes |
|---|---|---|---|
| 1 | Atoms | see above | — |
| 2 | Postfix | `'` (prime, repeatable), `!` (factorial) | the atom before |
| 3 | Scripts | `_` `^` | base: the atom before, with its postfix. Script: one atom, optionally signed, or a lone sign |
| — | Application | a function, with its postfix and scripts, then `(…)` | an atom, taking rows 2 and 3 again: `@sin(x)^2` |
| 4 | Implicit product | `2ab`, `2@pi r`, `x^2y` | adjacent atoms: a chain |
| 5 | Fraction | `/` | the chain on each side |
| 6 | Explicit product | `*` (·), `@times`, `@div`, `@circ`, `@ast`, `@star`, `@otimes`, `@odot`, `@mod` | — |
| 7 | Large operators | `@sum`, `@int`, `@lim` … | their body: everything at rows 1–6 to their right |
| 8 | Sum | `+`, `-`, `@pm`, `@mp`, `@cup`, `@cap`, `@setminus`, `@wedge`, `@vee`, `@oplus`, `@ominus`; a unary sign starting an operand | — |
| 9 | Relations | `=` `!=` `<` `>` `<=` `>=` `\|` `:` `@approx` `@in` `@subset` … | may chain: `a < b <= c` |
| 10 | Arrows | `->` `<-` `<->` `=>` `<=>` `@mapsto` … | — |
| 11 | Separators | `,`; `;` only between the rows of `@mat` and `@cases` | — |

Only scripts, fractions, large operators and structures change the layout.
Every other operator is drawn in a line, so its row only decides the
spacing around it.

The operators draw as: `-` −, `*` ·, `<=` ≤, `>=` ≥, `!=` ≠, `->` →, `<-` ←,
`<->` ↔, `=>` ⇒, `<=>` ⇔.

### Scripts

A script is **one atom**: `x^2`, `x_i`, `x^(n+1)` (drawn with its
parentheses), `x^@(n+1)` (without), `2^@sin(x)` (an application). So
`a_ij` is a_i times j; write `a_@(ij)` for both letters in the subscript.
A function applied in a script has no scripts of its own: group one that
does, `2^@(@log_2(x))`.

A sign may come first: `x^-1`, `e^-x`, `x^+y`. After `^` or `_`, a sign
(`+`, `-`, `@pm`, `@mp`) followed by an atom is a signed atom; a sign
followed by anything else stands alone: `x^+ * y` is x⁺ · y, and
`@lim_@(x->0^+)` ends in 0⁺. `*` is never a sign, so in a script it always
stands alone and is drawn as an asterisk: `z^*`. To make a sign stand alone
before an atom, group it: `x^@(+)y` is x⁺ times y.

A base takes at most one subscript and one superscript, in either order:
`x_i^2` and `x^2_i` are the same. `e^-x^2` is an error, since the script is
`-x` and the `^2` would be a second superscript on `e`; it says to write
`e^@(-x^2)`. A prime goes before the scripts: `f'_i`.

### Fractions

`/` takes the **chain** on each side: the atoms written next to each other.

- `2ab/3c` is 2ab over 3c, `mc^2/2` is mc² over 2, `1/2x` is 1 over 2x.
- Any operator ends a chain: `a+b/c` is a + b/c, and `a*b/c` is a · b/c.
- A numerator or denominator holding an operator is grouped:
  `@(a+b)/@(c+d)`, or `(a+b)/(c+d)` to draw the parentheses.
- Chained fractions are an error: `a/b/c` says to write `@(a/b)/c`.

### Large operators

The library marks two kinds:

- **N-ary operators**, always large: `@sum` ∑, `@prod` ∏, `@coprod` ∐,
  `@int` ∫, `@iint` ∬, `@iiint` ∭, `@oint` ∮, `@bigcup` ⋃, `@bigcap` ⋂,
  `@bigvee` ⋁, `@bigwedge` ⋀, `@bigoplus` ⨁, `@bigotimes` ⨂.
- **Limit operators**: `@lim`, `@limsup`, `@liminf`, `@max`, `@min`,
  `@sup`, `@inf`, `@argmax`, `@argmin`. Written with no script and followed
  by `(…)`, one of these is a function instead, applied to what the
  brackets hold: `@max(a,b)` is the maximum of a and b (see
  [Functions](#functions)). With a script, or with no `(…)` after it, it is
  a large operator: `@max_@(x@in S) f(x)`, `@lim x`.

A large operator takes its scripts (as limits below and above it in display
math, beside it inline) and then a **body**: everything to its right at
precedence rows 1–6, which includes chains, fractions, explicit products and
further large operators. The body ends at a sum operator, a relation, an
arrow, a separator or a closing bracket. A body may start with a sign. A
large operator with no body is an error.

A large operator is a left boundary for fractions: the numerator of a `/`
starts after the last large operator. A large operator may start a
denominator, and then its body comes with it.

- `@sum_i x_i/n` is ∑ (xᵢ over n); `@(@sum_i x_i)/n` puts the sum over n.
- `@sum_i a_i + b` is (∑ aᵢ) + b; `@sum_i a_i * b_i` is ∑ (aᵢ · bᵢ).
- `1/@sum_i x_i` is 1 over ∑ xᵢ.

### Functions

A **function** is a name of the library's functions (`@sin`, `@log`, the
list below), a limit operator with no script (`@max`), or a letter that
the formula's context declares a function. A document's formulas declare
none, so in them `f(x)` is f beside a drawn `(x)`; a plot declares the
functions it defines. The grammar is the same either way: only what is
declared differs.

A function followed by `(…)` is an **application**: one atom, the function
applied to what the brackets hold. The brackets are drawn, as always.

- **The function keeps its own primes and scripts**, written before the
  brackets: `@log_2(x)` is the logarithm to base 2, `@sin^2(x)` is sin²x.
- **What follows the `)` is on the whole application**, as on any atom:
  `@sin(x)^2` is (sin x)², and `@sin(x)!` the factorial of sin x. Only a
  function's brackets are taken with it: `a(b+c)^2` is a times (b+c)²,
  since `a` is no function.
- **Only `(…)` applies a function.** `@sin x` is sin beside x, and
  `@sin[x]` sin beside a drawn `[x]`. Whitespace changes nothing, so
  `@sin (x)` is `@sin(x)`.
- **What the brackets hold** is what any bracket holds: an expression,
  commas included (`@max(a, b)`), or nothing (`@sin()`).
- **An application is an atom of a chain**, so where fractions, sums and
  large operators' bodies end doesn't change: `@sin(x)/x` is sin(x) over
  x, and `@lim_@(x->0) @sin(x)/x` the limit of that.

### Differentials

`@d(…)` is a differential: an upright d and its argument, whose parentheses
are not drawn: `@d(@theta)` is dθ. `@d` followed by exactly one ASCII letter
is short for it: `@dx` is `@d(x)`, from `@da` to `@dz` and `@dA` to `@dZ`.
No other name has two letters starting with `d`, so these never clash;
longer names (`@delta`, `@dot`, `@det`) are read whole. `@d` alone, not
followed by `(`, is the d by itself, for higher derivatives: `@d^2 y/@dx^2`.

A differential **ends the chain before it** but may start one. So
`@int_0^1 1/x @dx` is ∫ (1 over x) dx, `@dy/@dx` is dy over dx, and
`x @dy/@dx` is x times dy/dx. Plain `dx` is d times x.

### Grouping

`@(…)` groups without drawing anything. It is an atom, so it can be a
script, a numerator or a denominator. A group that changes nothing, such as
`@(x)` or `a + @(b+c)`, is valid but warned about, with the simpler
spelling. An empty group is an error.

## Structures

Names that take arguments are written `@name(…)`: arguments are separated
by `,`, and for `@mat` and `@cases` rows by `;`. Their parentheses are not
drawn. Arguments may span lines in display math.

| Name | Arguments | Result |
|---|---|---|
| `@sqrt(x)` | 1 | square root |
| `@root(n, x)` | 2 | n-th root |
| `@abs(x)`, `@norm(x)` | 1 | \|x\|, ‖x‖ |
| `@floor(x)`, `@ceil(x)` | 1 | ⌊x⌋, ⌈x⌉ |
| `@binom(n, k)` | 2 | binomial coefficient |
| `@vec(a, b, …)` | 1 or more | column vector |
| `@mat(a, b; c, d)` | rows of equal length | matrix |
| `@cases(v, c; w, d)` | rows of 1 or 2 | piecewise definition: value, condition |
| `@hat(x)` `@bar(x)` `@tilde(x)` `@dot(x)` `@ddot(x)` `@arrow(x)` | 1 | accents |
| `@bold(x)` `@bb(x)` `@cal(x)` `@frak(x)` | 1 | bold, double-struck (ℝ), calligraphic, fraktur |
| `@d(x)` | 1 | differential |
| `@gap(n)` | a number, at most 100 | a space n em wide: `"if" @gap(1) x` |

A structure name without `(…)` is an error that shows how to write it.

## Symbols and functions

Names that stand alone. Case matters: `@gamma` is γ, `@Gamma` Γ.

- **Greek, lower case:** `@alpha` α, `@beta` β, `@gamma` γ, `@delta` δ,
  `@epsilon` ε, `@varepsilon` ϵ, `@zeta` ζ, `@eta` η, `@theta` θ,
  `@vartheta` ϑ, `@iota` ι, `@kappa` κ, `@lambda` λ, `@mu` μ, `@nu` ν,
  `@xi` ξ, `@omicron` ο, `@pi` π, `@varpi` ϖ, `@rho` ρ, `@varrho` ϱ,
  `@sigma` σ, `@varsigma` ς, `@tau` τ, `@upsilon` υ, `@phi` φ, `@varphi` ϕ,
  `@chi` χ, `@psi` ψ, `@omega` ω.
- **Greek, upper case:** `@Alpha` to `@Omega` in the same spelling.
- **Other letters:** `@e` e, Euler's number, as `@pi` is π (the letter
  `e` alone is a variable), `@aleph` ℵ, `@hbar` ℏ, `@ell` ℓ, `@Re` ℜ, `@Im` ℑ.
- **Symbols:** `@infinity` ∞, `@partial` ∂, `@nabla` ∇, `@forall` ∀,
  `@exists` ∃, `@nexists` ∄, `@emptyset` ∅, `@angle` ∠, `@degree` °,
  `@top` ⊤, `@bot` ⊥, `@cdots` ⋯, `@vdots` ⋮, `@ddots` ⋱, `@therefore` ∴,
  `@because` ∵, `@not` ¬, `@dagger` †.
- **Functions** (upright): `@sin` `@cos` `@tan` `@cot` `@sec` `@csc`
  `@arcsin` `@arccos` `@arctan` `@sinh` `@cosh` `@tanh` `@coth` `@log`
  `@ln` `@lg` `@exp` `@det` `@dim` `@ker` `@deg` `@gcd` `@lcm` `@hom`
  `@arg` `@sgn` `@tr` `@Pr`.
- **Explicit products:** `@times` ×, `@div` ÷, `@circ` ∘, `@ast` ∗,
  `@star` ⋆, `@otimes` ⊗, `@odot` ⊙, `@mod` mod.
- **Sum operators:** `@pm` ±, `@mp` ∓, `@cup` ∪, `@cap` ∩, `@setminus` ∖,
  `@wedge` ∧, `@vee` ∨, `@oplus` ⊕, `@ominus` ⊖.
- **Relations:** `@approx` ≈, `@equiv` ≡, `@sim` ∼, `@simeq` ≃, `@cong` ≅,
  `@propto` ∝, `@ll` ≪, `@gg` ≫, `@prec` ≺, `@succ` ≻, `@in` ∈,
  `@notin` ∉, `@ni` ∋, `@subset` ⊂, `@subseteq` ⊆, `@supset` ⊃,
  `@supseteq` ⊇, `@perp` ⊥, `@parallel` ∥, `@vdash` ⊢, `@models` ⊨.
- **Arrows:** `@mapsto` ↦, `@Leftarrow` ⇐, `@uparrow` ↑, `@downarrow` ↓,
  `@hookrightarrow` ↪, `@rightleftharpoons` ⇌.

A symbol with an ASCII spelling has no name: `->` is the arrow, `*` the
dot, `...` the ellipsis.

## Lines

Display math may hold several lines. A line that **starts with a relation
or an arrow** continues the line before and lines up under its first
relation, as written by hand:

```text
@math()
(a+b)^2 = (a+b)(a+b)
        = a^2 + 2ab + b^2
@end(math)
```

Any other line is an equation of its own. The leading spaces don't matter.
A first line starting with a relation is an error, since there is nothing to
continue. Inline math is one line.

A formula that is a single operator, like `$=$` or `$->$`, draws that
operator.

## Diagnostics

Errors stop a formula from rendering; warnings don't. Each points at the
source it concerns, and many say what to write instead.

| Problem | Kind |
|---|---|
| a character other than ASCII outside text | error, naming the symbol to write |
| `&`, `#`, `~`, `` ` `` | error |
| `\` before something other than ASCII punctuation | error; `\alpha` says to write `@alpha` |
| unclosed text, bracket or group; unmatched closing bracket | error |
| `@(` closed by `]` or `}` | error |
| an empty group `@()` | error |
| an unknown name | error |
| a structure without `(…)`, or with the wrong number of arguments | error |
| `@gap` with anything but one number, or wider than 100 em | error |
| rows of `@mat` of unequal length; a `@cases` row of more than 2 | error |
| `;` outside `@mat` and `@cases` | error |
| a missing operand (`a +`, `x^`, `/2`) | error |
| a script that isn't an atom, or has two signs | error |
| two subscripts or two superscripts on one base | error, with the grouping to write |
| chained fractions | error, with the grouping to write |
| a large operator with no body | error |
| a first line starting with a relation | error |
| groups, brackets, a structure's arguments, large operators' bodies and postfix operators nested more than 32 deep (`rinc::MAX_NESTING`) | error |
| a group that changes nothing | warning, with the simpler spelling |

## Test cases

Each line below is a regression test: the source, `⟶`, and the structure it
parses to, or the diagnostic it gives. `⏎` in a source is a line break.

The structure is written as an S-expression:

- atoms as written: `x`, `12`, `@alpha`, `"if"`, `\/`, `...`
- `(juxt a b …)`: an implicit product
- `(frac a b)`, `(sub a b)`, `(sup a b)`, `(subsup base sub sup)`
- `(prime n f)` for n primes, `(fact n)` for a factorial
- `(sign - x)`: a signed operand; a lone sign or `*` as written
- `(group x)`: `@(…)`; `(fence "(" ")" x)`: drawn brackets
- `(call @name a b)`, with `(row …)` for each row when there are several
- `(apply f a)`: the function `f` applied to what its `(…)` holds, `a`;
  `(apply f)` when they hold nothing, and the brackets shown when they
  close with another, `(apply f (fence "(" "]" a))`
- `(d x)` for a differential, `(d)` for `@d` alone
- `(large @op sub sup body)`, `_` for a missing script
- `(a + b - c)`: operators of one row in a line; `(= b)` for a continued line
- `(lines a b)`: several lines

```text
x^2+y^2 ⟶ ((sup x 2) + (sup y 2))
x^2 + y^2 ⟶ ((sup x 2) + (sup y 2))
a + b/c ⟶ (a + (frac b c))
a+b / c ⟶ (a + (frac b c))
x^@(n+1) ⟶ (sup x (group (n + 1)))
x^(n+1) ⟶ (sup x (fence "(" ")" (n + 1)))
e^@(i@pi) ⟶ (sup e (group (juxt i @pi)))
@e^@(i@pi) ⟶ (sup @e (group (juxt i @pi)))
@ex ⟶ error: unknown name `@ex`
a_@(ij) ⟶ (sub a (group (juxt i j)))
a_ij ⟶ (juxt (sub a i) j)
x_i^2 ⟶ (subsup x i 2)
x^2_i ⟶ (subsup x i 2)
2@pi r ⟶ (juxt 2 @pi r)
E = mc^2 ⟶ (E = (juxt m (sup c 2)))
2ab/3c ⟶ (frac (juxt 2 a b) (juxt 3 c))
mc^2/2 ⟶ (frac (juxt m (sup c 2)) 2)
1/2x ⟶ (frac 1 (juxt 2 x))
a*b/c ⟶ (a * (frac b c))
@(a+b)/@(c+d) ⟶ (frac (group (a + b)) (group (c + d)))
(a+b)/(c+d) ⟶ (frac (fence "(" ")" (a + b)) (fence "(" ")" (c + d)))
a/b/c ⟶ error: chained fractions need grouping; help: write `@(a/b)/c`
@(a/b)/c ⟶ (frac (group (frac a b)) c)
x = @(-b @pm @sqrt(b^2-4ac))/2a ⟶ (x = (frac (group ((sign - b) @pm (call @sqrt ((sup b 2) - (juxt 4 a c))))) (juxt 2 a)))
@sum_@(i=1)^n i^2 ⟶ (large @sum (group (i = 1)) n (sup i 2))
@sum_i x_i/n ⟶ (large @sum i _ (frac (sub x i) n))
@lim_@(x->0) @sin(x)/x ⟶ (large @lim (group (x -> 0)) _ (frac (apply @sin x) x))
1/@sum_i x_i ⟶ (frac 1 (large @sum i _ (sub x i)))
a@sum_i b_i/2 ⟶ (juxt a (large @sum i _ (frac (sub b i) 2)))
@(@sum_i x_i)/n ⟶ (frac (group (large @sum i _ (sub x i))) n)
@max(a,b)/2 ⟶ (frac (apply @max (a , b)) 2)
@max (a,b)/2 ⟶ (frac (apply @max (a , b)) 2)
@max(a,b)^2 ⟶ (sup (apply @max (a , b)) 2)
@lim x ⟶ (large @lim _ _ x)
@sin(x)^2 ⟶ (sup (apply @sin x) 2)
@sin^2(x) ⟶ (apply (sup @sin 2) x)
@log_2(x) ⟶ (apply (sub @log 2) x)
@log_2(x)^3 ⟶ (sup (apply (sub @log 2) x) 3)
@sin(x)! ⟶ (fact (apply @sin x))
@sin x ⟶ (juxt @sin x)
@sin (x) ⟶ (apply @sin x)
@sin[x] ⟶ (juxt @sin (fence "[" "]" x))
@sin(x] ⟶ (apply @sin (fence "(" "]" x))
@sin() ⟶ (apply @sin)
@sin(x)(y) ⟶ (juxt (apply @sin x) (fence "(" ")" y))
2@sin(x)@cos(x) ⟶ (juxt 2 (apply @sin x) (apply @cos x))
@sin(x)/x ⟶ (frac (apply @sin x) x)
@sin(@pi/2) ⟶ (apply @sin (frac @pi 2))
2^@sin(x) ⟶ (sup 2 (apply @sin x))
@e^-@sin(x) ⟶ (sup @e (sign - (apply @sin x)))
x_@max(a,b)y ⟶ (juxt (sub x (apply @max (a , b))) y)
2^@sin x ⟶ (juxt (sup 2 @sin) x)
@(@sin)(x) ⟶ (juxt (group @sin) (fence "(" ")" x))
f(x)^2 ⟶ (juxt f (sup (fence "(" ")" x) 2))
a(b+c)^2 ⟶ (juxt a (sup (fence "(" ")" (b + c)) 2))
@max_@(x@in S) f(x)/2 ⟶ (large @max (group (x @in S)) _ (frac (juxt f (fence "(" ")" x)) 2))
@lim_@(n->@infinity) (1+1/n)^n ⟶ (large @lim (group (n -> @infinity)) _ (sup (fence "(" ")" (1 + (frac 1 n))) n))
@sum_i a_i + b ⟶ ((large @sum i _ (sub a i)) + b)
@sum_i a_i * b_i ⟶ (large @sum i _ ((sub a i) * (sub b i)))
@sum_i @sum_j a_@(ij) + c ⟶ ((large @sum i _ (large @sum j _ (sub a (group (juxt i j))))) + c)
@sum_i a_i/@sum_j b_j ⟶ (large @sum i _ (frac (sub a i) (large @sum j _ (sub b j))))
@sum_i (a_i + b_i) ⟶ (large @sum i _ (fence "(" ")" ((sub a i) + (sub b i))))
@sum_i -a_i ⟶ (large @sum i _ (sign - (sub a i)))
@sum_i a_i = S ⟶ ((large @sum i _ (sub a i)) = S)
@sum_i ⟶ error: `@sum` needs a body
@int_0^1 1/x @dx ⟶ (large @int 0 1 (juxt (frac 1 x) (d x)))
@int f(t) @dt ⟶ (large @int _ _ (juxt (juxt f (fence "(" ")" t)) (d t)))
@dy/@dx ⟶ (frac (d y) (d x))
@d^2 y/@dx^2 ⟶ (frac (juxt (sup (d) 2) y) (sup (d x) 2))
x @dy/@dx ⟶ (juxt x (frac (d y) (d x)))
@int @dx/x ⟶ (large @int _ _ (frac (d x) x))
@int_0^1 @int_0^1 f @dx @dy ⟶ (large @int 0 1 (large @int 0 1 (juxt f (d x) (d y))))
@int @sin(@theta) @d(@theta) ⟶ (large @int _ _ (juxt (apply @sin @theta) (d @theta)))
dx ⟶ (juxt d x)
@delta x ⟶ (juxt @delta x)
x^+y ⟶ (sup x (sign + y))
x^+ y ⟶ (sup x (sign + y))
x^@(+)y ⟶ (juxt (sup x (group +)) y)
x^+ * y ⟶ ((sup x +) * y)
@lim_@(x->0^+) f(x) ⟶ (large @lim (group (x -> (sup 0 +))) _ (juxt f (fence "(" ")" x)))
x^-1 ⟶ (sup x (sign - 1))
e^-x ⟶ (sup e (sign - x))
z^*w ⟶ (juxt (sup z *) w)
x^--1 ⟶ error: a script takes one sign
e^-x^2 ⟶ error: two superscripts on one base; help: write `e^@(-x^2)`
e^@(-x^2) ⟶ (sup e (group (sign - (sup x 2))))
x_1_2 ⟶ error: two subscripts on one base; help: write `x_@(1_2)`
x^ ⟶ error: `^` needs an atom after it
x^= ⟶ error: `^` takes one atom; help: group a longer script with `@(…)`
f'(x) ⟶ (juxt (prime 1 f) (fence "(" ")" x))
f''_i ⟶ (sub (prime 2 f) i)
n! ⟶ (fact n)
n! = 1 ⟶ ((fact n) = 1)
n!=1 ⟶ (n != 1)
a < -b ⟶ (a < (sign - b))
a<-b ⟶ (a <- b)
@(x) ⟶ (group x); warning: `@(…)` changes nothing here; help: write `x`
a + @(b+c) ⟶ (a + (group (b + c))); warning: `@(…)` changes nothing here; help: write `b+c`
e^@(-x) ⟶ (sup e (group (sign - x))); warning: `@(…)` changes nothing here; help: write `-x`
@() ⟶ error: empty group
@(a] ⟶ error: `@(` closes with `)`
[0, 1) ⟶ (fence "[" ")" (0 , 1))
{x | x > 0} ⟶ (fence "{" "}" (x | x > 0))
f() ⟶ (juxt f (fence "(" ")"))
(a+b ⟶ error: unclosed `(`
a+b) ⟶ error: unmatched `)`
x "if" x >= 0 ⟶ ((juxt x "if" x) >= 0)
v_"max" ⟶ (sub v "max")
"if " x ⟶ (juxt "if " x)
1, @gap(1) "if" x > 0 ⟶ (1 , ((juxt (call @gap 1) "if" x) > 0))
@gap(0.5) ⟶ (call @gap 0.5)
@gap(100) ⟶ (call @gap 100)
@gap(100.5) ⟶ error: `@gap` is at most 100 em wide
@gap(20000000000000000000000000000000000000) ⟶ error: `@gap` is at most 100 em wide
@gap(-1) ⟶ error: `@gap` takes a width in em: one number, such as `1` or `0.5`; help: write `@gap(1)`
@gap(x) ⟶ error: `@gap` takes a width in em: one number, such as `1` or `0.5`; help: write `@gap(1)`
@gap(1, 2) ⟶ error: `@gap` takes a width in em: one number, such as `1` or `0.5`; help: write `@gap(1)`
@gap ⟶ error: `@gap` takes arguments; help: write `@gap(1)`
"say \"hi\"" ⟶ "say \"hi\""
"a ⟶ error: unclosed text
@foo ⟶ error: unknown name `@foo`
@sqrt x ⟶ error: `@sqrt` takes arguments; help: write `@sqrt(x)`
@root(x) ⟶ error: `@root` takes 2 arguments; help: write `@root(n, x)`
α ⟶ error: write symbols by name; help: write `@alpha`
≤ ⟶ error: write symbols by name; help: write `<=`
a & b ⟶ error: `&` has no meaning in math; help: write `\&` for the character
\a ⟶ error: `\` escapes ASCII punctuation only
\alpha + 1 ⟶ error: `\` escapes ASCII punctuation only; help: write `@alpha`
a\/b ⟶ (juxt a \/ b)
\\ \^ \_ \@ \" \$ ⟶ (juxt \\ \^ \_ \@ \" \$)
@ ⟶ error: `@` starts a name or a group; help: write `@alpha` or `@(…)`
@mat(1, 2; 3, 4) ⟶ (call @mat (row 1 2) (row 3 4))
@mat(1, 2;⏎ 3, 4) ⟶ (call @mat (row 1 2) (row 3 4))
@mat(1, 2; 3) ⟶ error: every row of `@mat` needs the same number of cells
@cases(x^2, "if" x >= 0; -x, "otherwise") ⟶ (call @cases (row (sup x 2) ((juxt "if" x) >= 0)) (row (sign - x) "otherwise"))
@cases(a, b, c) ⟶ error: a row of `@cases` holds a value and a condition
@vec(1, 2, 3) ⟶ (call @vec 1 2 3)
@root(3, x) ⟶ (call @root 3 x)
@abs(x) + @norm(v) ⟶ ((call @abs x) + (call @norm v))
@bb(R) ⟶ (call @bb R)
@hat(x) ⟶ (call @hat x)
a; b ⟶ error: `;` separates the rows of `@mat` and `@cases`; help: write `\;` for the character
a <= b != c -> d ⟶ ((a <= b != c) -> d)
x @in A @subset B ⟶ (x @in A @subset B)
P(A | B) ⟶ (juxt P (fence "(" ")" (A | B)))
f: A -> B ⟶ ((f : A) -> B)
1, 2, ..., n ⟶ (1 , 2 , ... , n)
50% ⟶ (juxt 50 %)
= ⟶ =
-> ⟶ ->
a + ⟶ error: `+` needs an operand after it
/2 ⟶ error: expected an operand
(a+b)^2 = (a+b)(a+b)⏎        = a^2 + 2ab + b^2 ⟶ (lines ((sup (fence "(" ")" (a + b)) 2) = (juxt (fence "(" ")" (a + b)) (fence "(" ")" (a + b)))) (= ((sup a 2) + (juxt 2 a b) + (sup b 2))))
a = b⏎c = d ⟶ (lines (a = b) (c = d))
= x ⟶ error: a line starting with `=` continues the line above, and there is none
```
