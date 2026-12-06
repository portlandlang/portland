# Pattern matching

**Summary:** `case/in` is compile-checked exhaustive, `===` is static, and captures are fenced.

**Status:** specced ([ADR 0013](../adr/0013-2026-07-22-case-in-spec.md); the pattern-edge calls are tentative) and the **runtime half is built** in the seed and the compiler — including the payoff: the compiler's evaluator dispatches on its own AST with struct patterns. Of the static half, exhaustiveness and unreachable arms are built in the checker ([static-checks.md](static-checks.md)); the unused-capture lint is [#299](https://github.com/portlandlang/portland/issues/299).

## Ruby

Two `case` forms: `when` compares values through monkeypatchable `===`; `in` (2.7+) matches shapes and binds, raising `NoMatchingPatternError` at runtime when nothing matches. A bare lowercase pattern silently captures anything.

## Portland

Both forms survive, Ruby's split kept — `when` for "which value is it," `in` for "what shape is it, hand me the pieces":

```ruby
case node
in ReturnNode(value: nil)      then "(return)"
in ReturnNode(value:)          then sexp(value)
in BreakNode | NextNode        then simple(node)
in ^expected                   then "the one we wanted"
in Token(kind:) if kind == "integer" then integer(node)
in nil                         then "absent"
end
```

What changes from Ruby:

- **Exhaustiveness is compile-checked** for `case/in`: cover the subject or write `else`. A maybe missing `in nil` refuses to build. (`when` requires `else` instead when coverage can't be proven.)
- **`===` is a statically resolved method** — `when Integer` / `when 1..9` / user-defined `===` all work; runtime redefinition is gone with the rest of the runtime magic. Built on both implementations 2026-09-27 ([#150](https://github.com/portlandlang/portland/issues/150), [#151](https://github.com/portlandlang/portland/issues/151)): until then `when` had compared by equality alone, so `when 1..9` silently missed. The `===` operator itself reads the same way, `Integer === 5`, and a `def ===` answering anything but true or false refuses.
- **Captures are Ruby's**, fenced by no-shadow (collision = error), exhaustiveness (catch-alls make later arms unreachable = error), and an unused-capture lint. The silent-capture typo class dies.
- **Struct patterns are keyword-only** and ceremony-free — no `deconstruct_keys`; fields are the pattern surface.
- **In:** pin `^`, testing by `===` as Ruby's does — a pinned type type-tests, a range covers, a Regexp matches, a set holds, a struct answers its own `===`, anything else compares by `==` ([#255](https://github.com/portlandlang/portland/issues/255), [#257](https://github.com/portlandlang/portland/issues/257)) — guards, alternatives `|`, one-line `=>` and `in`. **Out until demanded:** the find pattern (`in [*, x, *]`). **Out:** positional struct patterns.
- **Built 2026-11-05** ([ADR 0080](../adr/0080-2026-11-03-the-pattern-matching-gaps.md), [#193](https://github.com/portlandlang/portland/issues/193)), each as Ruby reads it: **hash patterns** on a hash (`in {a: 0, b:}` matches partially and binds `b`, `in {}` matches only the empty hash, `**rest` binds the remaining pairs, `**nil` demands none; keys are the shorthand's labels, and a missing key is a miss), **`unless` guards** as `if not`, the **AS pattern** `in Integer => number` at any depth, **`_`-prefixed names that never bind** and so may repeat (`in [0, _, _]`), and a **pin reading a name bound to its left** in the same pattern (`in [n, ^n]`).
- **One superset edge** ([ADR 0042](../adr/0042-2026-08-19-then-rows-everywhere.md)): the whole-construct one-liner `case status in :paid then "receipt" end` parses here and not in Ruby, whose subject eats `status in :paid` as the match test and errors. Portland's case subject parses one notch below full expression, so a following `in` is always the first arm; a match-test *subject* takes parens.
- `pair => [a, b]` is Portland's destructuring; `a, b = pair` multiple assignment stays out.
- A block's parameters spread a yielded array as Ruby's do — `pairs.each { |key, value| }` — with one difference ([ADR 0057](../adr/0057-2026-10-16-block-parameters-spread-a-yielded-array.md)): where Ruby fills a parameter the array cannot with nil, Portland refuses, naming the array and the count. `|(a, b), c|` nesting waits for a pull.

## Pattern arguments

Ruby's Enumerable takes a pattern where it also takes a block — `all?(1..3)`, `any?(2)`, `none?`, `one?`, `grep(3..7)`, `grep_v`, `slice_before(pattern)`, `slice_after(pattern)` — asking `pattern === element`. Here they take one too ([ADR 0066](../adr/0066-2026-10-25-pattern-arguments-take-the-when-rule.md)), under the `when` rule: a range covers a number, a regex matches a string or a symbol, anything else asks `==`. `grep(3..7) { it + 1 }` is `filter_map` under that rule. A pattern beside a block refuses — `'all?' takes a pattern or a block, not both` — and a type name is not a pattern argument, since a type is not a value: `all? { it in Integer }` is the spelling. A type held in a value, a set, and a struct that defines `===` are compared by `==` here, where `case/in` asks each its own question; [#403](https://github.com/portlandlang/portland/issues/403) decides them.

A trait name is not a pattern. Ruby's `in Comparable` matches every value whose class includes the module; here no value is of a trait's type, so `in Basic` refuses, naming the structs to write, where it would have matched nothing without a word. [#364](https://github.com/portlandlang/portland/issues/364) decides whether a trait becomes a pattern. An enum's name is not one either ([#698](https://github.com/portlandlang/portland/issues/698)): Ruby has no enums, and here a case carries no enum at run time, so `in Status` refuses, naming the cases to write.

## Migration

- `case/in` code compiles verbatim where patterns are the supported set; non-exhaustive matches become compile errors naming the missing case — loud, never silent, and strictly fewer runtime crashes.
- `case/when` migrates untouched, including custom `===`, minus runtime `===` redefinition (loud).
- Find-pattern uses get a clean "not supported yet" parse error.
- Polyfill: tier 1 — the supported pattern grammar is a subset of Ruby's, meaning the same thing; the linter fakes exhaustiveness warnings pre-flip.
