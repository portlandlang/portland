# The language

**For:** anyone reading or writing Portland — what it is, what the rules are, and how it's meant to be written.

Everything here **runs**, unless a section says otherwise. Run it with `script/console a_file.pdx`, or line by line with `script/console` and no arguments.

How it's built underneath is [architecture.md](architecture.md). Why each rule is the way it is lives in [ADRs](adr/); what it costs a Rubyist lives in [docs/ruby/](ruby/).

## A taste

```ruby
struct Token
  kind
  text

  def integer?
    kind == "integer"
  end
end

def describe(token)
  return "an empty token" if token.text.empty?

  case token
  in Token(kind: "integer", text:) then "the number #{text}"
  in Token(kind: "word", text:)    then "the word #{text}"
  else
    "a #{token.kind}"
  end
end

tokens = %w[42 pdx].map { Token.new(kind: "word", text: it) }
tokens.each do |token|
  puts describe(token)
end

puts tokens.first&.integer?
```

```text
the word 42
the word pdx
false
```

## The rules that govern everything

Four rules do most of the work. They are not features; they are the reasons other features look the way they do.

1. **No shadowing.** A name is a local or a method, never both. Assigning `greet = 1` where a method `greet` exists is an error. This is what makes a bare name unambiguous, which is what makes paren-less calls safe.
1. **Never guess.** Where one spelling has two genuine readings, Portland refuses and shows you both with their rewrites. It never picks.
1. **Immutable by default.** Bare binding is immutable; `mutable` is the marked, rare case. Values never mutate at all — names do.
1. **No truthiness, no ambient nil.** Conditions take booleans and nothing else. Absence is an explicit, typed maybe rather than a value's secret.

## Values

**Integers** are `i64`, written in decimal or with Ruby's `0x`, `0b`, `0o` prefixes, underscores between digits (`8_675_309`, `0xff_ff`). A bare leading zero refuses rather than meaning octal, and `0d` is gone ([ADR 0050](adr/0050-2026-09-24-integer-literals.md)). **Floats** are IEEE doubles, printed Ruby's way, and mixed arithmetic promotes. A dot is only a float when a digit follows it, which is what keeps `1..5` a range. An exponent makes a float too, dot or no dot, exactly as in Ruby: `1.2e-3`, `1e3`, `5E+2`, underscores between digits (#100).

Arithmetic is `+ - * / % **` with unary minus, unary plus (a number's identity, as in Ruby), and parens. `+` concatenates strings and arrays; `*` repeats them. Integer division and modulo are **floored, exactly as in Ruby** (ADR 0018) — `-7 / 2` is `-4`, and `-7 % 2` is `1`. Exponent is `**` or its named twin `pow` ([ADR 0033](adr/0033-2026-08-11-exponent-is-starstar-and-pow.md)): right-associative, above `*`, floats through the host, and a minus before `**` applies last — `-2 ** 2` is `-4`, Ruby's answer and mathematics'. The one refusal is the chained negative literal (`-5.abs ** 2`), where Ruby's own rules contradict each other. A negative integer exponent and a past-i64 result refuse with their rewrites named, since Portland has neither rationals nor bignums.

Comparison is `== != < <= > >=`, and `<=>` answers -1, 0, or 1 ([ADR 0054](adr/0054-2026-09-25-ordering.md)). Equality works across all types, with mixed types simply unequal. Numbers, strings (by canonical text), and arrays (element by element, under `<=>`) order; a struct orders by its own `def <=>(other)`, and `include Comparable` gives it the four operators, `between?`, and `clamp`.

**Strings** are double-quoted, with `\n` `\r` `\t` `\"` `\\` `\#` escapes and `#{...}` interpolation that auto-`to_s`es and nests. A **character is a grapheme cluster** and equality is **canonical** ([ADR 0038](adr/0038-2026-08-19-what-a-character-is.md)): `"🇺🇸".length` is 1, composed and decomposed `é` are the same character and the same string, storage stays byte-faithful, and casing is full Unicode (`"ß".upcase` is `"SS"`).

**Heredocs** are squiggly only — `<<~SQL`, SCREAMING_CAPS terminator (ADR 0020). `<<~'SQL'` suppresses interpolation. Indented terminators, attached method calls, and several per line all work. `<<EOS` and `<<-EOS` do not exist, and that is what lets `<<` stay unambiguously the append operator with no disambiguation rule anywhere.

**Arrays** are `[1, "two", [3]]`. **Hashes** are `{"key" => value}`, insertion-ordered, any type of key. `%w[rose city]` builds a word array and `%i[paid pending]` a symbol array, each opening with `[`, `(`, or `{` ([ADR 0051](adr/0051-2026-09-24-the-percent-literal-family.md)), with Ruby's content rules ([ADR 0030](adr/0030-2026-07-27-word-array-contents.md)): a backslash escapes the delimiter in use, balanced delimiters nest, `rose\ city` keeps its space, and whitespace runs split once. The rest of the `%` family refuses by name; `%r{...}` is a regex literal ([ADR 0086](adr/0086-2026-11-07-regex-is-rubys-and-a-match-is-a-value.md)), as `/.../` is.

**Ranges** are `1..5` and `1...5`, with endless and beginless forms (ADR 0019). Integer bounds only. `(1..n)` iterates via `each`/`map`/ `sum`/`to_a`, `include?` answers without walking, and range patterns match by membership.

A range spans a newline **only where one reading exists.** Both ambiguous shapes are errors: a trailing `1..` at end of line, and a line-initial `..4` after a complete expression. Ruby's line-crossing behavior here is three unrelated accidents — trailing `..` reaches forward, leading `..` does not reach back even inside parens, but a leading `.` does. Portland has one rule and names both readings.

**Structs** are immutable named records:

```ruby
struct Token
  kind
  text
end

token = Token.new(kind: "integer", text: "42")   # kwargs only, all fields required
token.kind                                       # field access
token.with(text: "43")                           # updated copy; nothing mutates
```

Value equality, definition-ordered fields, capitalized names. Struct bodies take fields first, then methods: an `include`, a constant, or a nested type may sit among the fields, and a field after a method refuses. Inside a method, bare names resolve locals → the receiver's fields → its own methods → top-level methods, with no-shadow enforced across every layer; `with`, `nil?`, `some?`, and `failure?` are reserved — a struct that could define its own presence or failure predicates could lie to every guard (ADR 0044). `self` is the receiver, and exists for the pass-myself-along case.

**Construction logic lives in type functions** ([ADR 0031](adr/0031-2026-07-31-smart-constructors-definable-new.md)): `def self.name` in a struct body declares a function on the type — `Token.of(raw)` — with no instance and no `self` value inside, bare names resolving outward from the struct's namespace. `new` is one of the definable names: defining it replaces the raw constructor everywhere, takes any signature (positional included), and returns the value or a `failure` (ADR 0027); inside it — and only there — `fields(kind: "word", text: raw)` is the raw kwargs-in-fields-out layer every struct starts with. One namespace serves instances and the type, so the same name on both sides refuses naming both. In a module body, `def self.` is accepted as a plain `def` — Ruby's spelling of the meaning Portland's module `def` already has.

```ruby
struct Badge
  label

  def self.new(raw)
    return failure("a badge needs text") if raw.empty?
    fields(label: raw)
  end
end

badge = Badge.new("rose") or panic "a badge was required"
```

Types nest in types (`Invoice::Line`). Modules inside structs are an error.

**Traits carry shared behavior** (ADR 0028): a `trait` is a bundle of methods with no state, and a struct `include`s it —

```ruby
trait Sexpable
  def sexp_list(nodes)
    nodes.map { it.sexp }.join(" ")
  end
end

struct ArrayNode
  elements

  include Sexpable

  def sexp
    "(array #{sexp_list(elements)})"
  end
end
```

The verb is Ruby's and the safety is in the noun: `trait` and `module` are distinct declarations, so `include Statistics` — a namespace — is a refusal with the rewrite named, and Ruby's two meanings of `include` cannot be spelled. Trait methods merge into the struct at its declaration, reach the carrier's fields bare, and sit in the same no-shadow ladder as everything else — every collision (two traits, a trait and an own method, a trait method and a field, even a trait method's *parameter* against a carrier's field) is a refusal naming both owners, never Ruby's silent last-include-wins. There is no inheritance — declined, not deferred — and `class` is a second spelling of `struct` ([ADR 0056](adr/0056-2026-09-27-class-is-a-spelling-of-struct.md)): `class Token` declares the same type, `class Token < Node` and `class << self` refuse with the rewrite named, and an instance variable (`@text`) refuses until [#103](https://github.com/portlandlang/portland/issues/103) decides what instance state is. The compiler's own AST nodes carry `trait Sexp`, which is the dogfood.

## Names and binding

```ruby
count = 1                  # immutable
mutable total = 0          # the one rebindable kind of name
total += 5
```

`mutable` is fused to first assignment and gates **rebinding only** (ADRs 0001, 0015). Compound assignment (`+= -= *= /= %=`), the append `line << word`, and index assignment (`hash[key] = value`, `array[index] = value`) all require it.

Values never mutate. `<<` and `[]=` are rebinding sugar, not mutation, so aliases can never be spooked:

```ruby
mutable numbers = [1]
others = numbers
numbers << 2
others.length              # 1 — in Ruby this would be 2
```

Bang *names* are legal ([ADR 0044](adr/0044-2026-08-19-propagation-is-the-toolkit.md)): `def save!` defines a method like Ruby's, the suffix meaning whatever the author's convention says. The mutate-family builtins (`upcase!`, `push`) still do not exist — values never mutate — and whether `name.upcase!` arrives as rebind sugar (ADR 0015 §5's original leading candidate) waits on the bang census. Until then, rebinding spells the mutation Ruby's bangs meant: `word = word.upcase`.

Parameters are binding sites too, so `def f(mutable position)` works. Blocks rebind outer mutables — the accumulator pattern — refuse outer immutables with the fix named, and their own fresh locals die at `end`. Loop iterations are fresh scopes for their own locals, which is the block rule applied to `while`.

**Constants** are `SCREAMING_CASE` bindings at the top level ([ADR 0053](adr/0053-2026-09-24-constants.md)): `LIMIT = 9` is computed once, read from inside every def and struct method and from every file that requires this one, and bound once — a second binding, or a `mutable` one, refuses. In a module body the same line is the module's constant, `Config::LIMIT`; in a struct or class body it is the type's, `Token::KINDS`, read bare from the type's own methods and type functions ([#145](https://github.com/portlandlang/portland/issues/145)). Each sees the constants written before it. A name is defined once, full stop ([ADR 0052](adr/0052-2026-09-24-one-definition-per-name.md)): a second `def`, `struct`, `enum`, or `trait` of a name refuses with `'apply' is already defined — rename one`, and a builtin's name is never taken.

**`__END__` ends the program, and `DATA` is the text after it** ([ADR 0092](adr/0092-2026-11-22-end-marker-and-data.md), [the ledger](ruby/data.md)). A line that is exactly `__END__` ends the program text, Ruby's rule; nothing after it is parsed. `DATA` is that text in the file that is run — a String, a top-level constant, empty when nothing follows the marker. `DATA.read` answers it, `DATA.lines` and `DATA.each_line` are the String's own, and the names that move a File's cursor (`rewind`, `gets`, `pos`) refuse, saying so. `DATA` in a run whose file has no `__END__` refuses by name. A required file's `__END__` ends that file and defines nothing.

## Absence

The headline feature (ADRs 0005–0010, 0012). There is no ambient nil. Absence is one explicit case of a maybe, and it is typed.

`nil` is a keyword literal with no methods — `nil.upcase` refuses and tells you to handle the nil case first, `puts nil` refuses, and it is not falsy because nothing is. `nil?` and `some?` work on every value; they are the one dispatch a maybe allows.

**Partial operations return maybes** instead of panicking: `[].first`, `last`, `min`, `max`, out-of-range array and string indexing, and missing hash keys. `fetch` retired, because all three of its arities are the or-guard with lazy evaluation for free.

The unwrap toolkit is five things, and deliberately nothing else:

```ruby
name = lookup(id) or "anonymous"        # or — lazy, typed
user = find(id) or return               # or-guard: return / break / next
config = load_config or panic "no key"  # the only crash you can write
title = article&.headline               # &. — absent receiver short-circuits
content = System.read_file(path)        # a maybe/failure — guarded below
case value
in nil then "nothing"                 # case/in matches payload or nil
in found then found.upcase
end
```

There is **no `if let`** and **no force-unwrap operator**. `or panic "why"` is the single crash spelling, which makes `grep panic` an audit of every accepted risk in a codebase.

`or`, `and`, and `not` are **dead-identical** to `||`, `&&`, and `!` — same precedence, same semantics (ADR 0007). Ruby's secret `and`/`or` precedence is gone, so `x = nil or 7` binds the `or` first. `or` is _typed_: booleans get logical or, a maybe gets unwrap-or-else.

`some(x)` is written only in genuinely nested cases. It is identity on plain values and a real box only around `nil` or another `some`, so `[nil].first` and `[].first` differ, and a stored hash nil beats an or-guard default — Ruby's `fetch` rule, preserved.

**Failure is absence with a reason** (ADR 0027). A fallible operation returns its value or a `failure(reason)` — always a real box, since its whole job is marking the sad path — and the toolkit above handles it unchanged: `or` takes the fallback, `case/in` reaches *through* the box to the reason (a failure is transparent to patterns, where a some-box stays opaque), and `failure?` joins `nil?`/`some?` as a universal dispatch. Propagation is the toolkit spelled out ([ADR 0044](adr/0044-2026-08-19-propagation-is-the-toolkit.md)): `return value if value.failure?` at each frame a failure crosses — every crossing written and greppable, unwinding to its write site like any `return` (ADR 0025). There is no `raise` and no `rescue`: a failure never crosses a frame that did not guard it. `puts` refuses a failure as it refuses nil; `p` and `inspect` render it. `System.read_file` and `System.write_file` are the first fallible operations. `!` is simply part of a method's name, as in Ruby — `def save!` is legal, its meaning the author's convention.

The **static** half of this is the checker's: flow narrowing and the unhandled-maybe refusal are built ([static checks](ruby/static-checks.md)); so are the `Boolean?` never-guess and the dead right-hand side ([#219](https://github.com/portlandlang/portland/issues/219)), each where inference knows the left side's type.

## Control flow

Everything is an expression.

```ruby
greeting = if morning?
  "good morning"
else
  "hello"
end

puts "quiet" unless loud?
return 0 if count < 0
```

The ternary is built ([ADR 0046](adr/0046-2026-08-20-the-ternary.md)): `cond ? yes : no`, the same If node as the one-line `if cond then yes else no end` underneath. The collision design is declared spacing — a spaced `?` is the ternary, an attached `?` ends a name like `ready?`, an attached `:` makes a symbol like `:ready` — and nesting refuses toward parens: `a ? b : (c ? d : e)`, never bare.

`if` / `elsif` / `else` / `end`, `unless`, `while` with its negated twin `until` and `loop do` — `while true` in Ruby's favorite clothes, desugared at parse ([ADR 0037](adr/0037-2026-08-18-the-loop-spellings.md)) — `case/when`, and the postfix modifiers: guards (`return if done?`) and loops (`i += 1 while i < 3`) both. **`then` rows work everywhere** ([ADR 0042](adr/0042-2026-08-19-then-rows-everywhere.md)): `if`/`elsif`/`unless` take the same aligned `then` one-liners `when` and `in` always had, `else` takes a same-line body, and whole constructs fit on one line — `if a then b else c end` is the decision table's row form and the ternary's interim spelling. Every loop is pre-checked: with no `begin`, Ruby's hidden do-while mode has nothing to attach to. Conditions are strict booleans — there is no truthiness, because there is no nil to be falsy.

**A branch that doesn't happen is nil** (ADR 0012): a branchless `if`, a finished `while`, and a call broken out of all produce nil, typed. `puts` alone produces _nothing_ — using its result is an error — because it could never have had an answer. That is the dividing rule: could this ever have produced a value? A def with an empty body is of the second kind, so reading its call refuses, `foo produced no value`, where Ruby answers nil ([#420](https://github.com/portlandlang/portland/issues/420)).

`return` exits the enclosing method, unwinding through loops _and_ blocks — the method the `return` was **written** in, so a helper that merely `yield`ed to the block is unwound through, never answered (ADR 0025, Ruby's rule). `break` and `next` control the enclosing `while` or block iteration — and a `break` written in a block ends the call that was handed the block, a builtin walk or a yielding method of your own alike, which answers nil (ADR 0012, [#166](https://github.com/portlandlang/portland/issues/166)). After a dot, though, `next` is a method name — `page.next` is `page.succ` — because loop control can never stand where a message goes, so the two readings never meet; `next` is the only keyword admitted there, on pull ([#79](https://github.com/portlandlang/portland/issues/79)), not keywords wholesale.

## Pattern matching

Load-bearing, not a corner feature (ADR 0013). The compiler dispatches on its own AST with it.

```ruby
case node
in Node(kind: "integer", text:)  then text.to_i
in [first, *rest]                then first
in 1 | 2 | 3                     then "small"
in ^expected                     then "matched the pinned value"
in count if count > 10           then "many"
in 1..9                          then "single digit"
in nil                           then "absent"
end
```

Struct patterns are **keyword-only**, and `text:` on its own binds a name of the same name. Captures bind and persist as in Ruby, fenced by no-shadow. One-line forms: `expression in pattern` is a boolean that binds on a hit, and `expression => pattern` destructures rightward and panics on mismatch — which is also the answer to destructuring assignment.

Builtin type patterns are `in String`, `Integer`, `Array`, `Hash`, `Boolean`. **The type predicate is a pattern, not a reflection API** — `is_a?` does not exist, and `.class` answers the type ([ADR 0074](adr/0074-2026-11-03-class-answers-the-type.md)).

No match and no `else` panics on the seed. On the compiler that is a **build** refusal wherever the arms say what the whole set is ([ADR 0035](adr/0035-2026-08-12-exhaustiveness-over-what-the-arms-reveal.md)): all-range arms claim the integers, and one payload-carrying arm names its enum. Range patterns count toward totality — sorted integer ranges with a beginless first, an endless last, and no gaps are total, and need no `else`; overlap is legal, first match wins, and a gap is named (`case/in leaves 10..19 uncovered`). Arms that can never fire — below a bare capture, or below a case already matched whole — are refused too. Where inference knows the subject is one of a closed set, the arms need not reveal it: a Boolean subject must have `true` and `false` taken (`case/in does not cover false`), and a maybe must have nil and the present case taken — a present Boolean by a `true` arm and a `false` arm between them. Everything the checker cannot reason about stays silent rather than demanding an `else`; an enum no arm reveals is one such, and [#369](https://github.com/portlandlang/portland/issues/369) tracks it.

Hash patterns and the find pattern (`in [*, x, *]`) are deliberately not built; they wait to be pulled for.

## Methods and calls

```ruby
def greet(name, greeting: "hello", loud: false)
  message = "#{greeting}, #{name}"
  return message.upcase if loud
  message
end
```

Implicit return of the last expression, arity-checked calls, trailing default parameter values that may reference earlier parameters, and Ruby 3 keyword parameters (ADR 0014) — `label:` required, `label: default` optional, strictly separate from positionals, accepted on both paren and command calls. Splats are deferred. Method bodies get a fresh scope and see no outer locals, which is Ruby's rule, kept. **Every Ruby def shape parses** ([ADR 0045](adr/0045-2026-08-20-the-def-shapes.md)): parameter lists span lines inside parens, the Seattle.rb paren-less list works (a trailing comma continues it), and `def answer = 42` is the endless form — one statement, no `end`, parens required around any parameters. A modifier after a `def` guards the definition, as Ruby reads it ([ADR 0090](adr/0090-2026-11-22-a-modifier-after-a-def-guards-the-definition.md)): `def answer = 42 if false` defines nothing. A struct or trait body refuses one, its methods being a fixed set.

**`alias hail greet`** gives a method a second name ([ADR 0039](adr/0039-2026-08-19-alias-a-second-name-for-a-method.md)) — Ruby's spelling, new name first, but with no redefinition there is nothing to snapshot: the two names are the same method forever. The target must already be defined; works at top level, in module bodies, and in struct and trait bodies (where a trait's alias rides `include` like any method).

**Paren-less calls** work at statement position — `puts "hello"`, `shout word, other` — and bare zero-argument calls work anywhere: `ready?`, `pdx`. **Dot calls take paren-less arguments too** ([ADR 0032](adr/0032-2026-08-11-dotted-calls-take-paren-less-arguments.md)): `expect(x).to eq(y)`, `words.join "-"`, `"portland".slice 0, 4` — adjacency nests to the innermost call, commas make siblings, a `do` past the arguments belongs to the outermost call, and a bare command as an argument (`.to eq y`) stays unparsed on purpose. Two rules replace Ruby's whitespace heuristics: no shadowing makes the bare name unambiguous, and never-guess turns the genuinely ambiguous forms into errors. `puts -1`, `puts [1]`, and `puts (1)` each say _ambiguous without parens_ and show both readings, dotted or bare. `foo - 1` stays subtraction.

## Blocks

`do |item| ... end` and `{ |item| ... }` are **dead-identical** (ADR 0016) — Ruby's braces-bind-tighter rule is gone. They work on `each` (arrays, and hashes with `|key, value|`), `each_with_index`, `map`/`collect`, `select`, `reject`, `reduce(initial)`/`inject`, `any?`, `all?`, `none?`, `find`/`detect`, `sort_by`, `flat_map`, `times`, `upto`, `downto`. Blocks are closures; their parameters are block-local.

Naming **`it`** declares the implicit parameter (ADR 0017):

```ruby
squares = numbers.map { it * it }
```

`it` is an ordinary binding under no-shadow, not a soft keyword. Every collision is a shadow and every shadow is an error: declared parameters, a nested `it`, or a local of that name. `_1`–`_9` do not exist; `it` and named parameters cover the space.

A user-defined method takes a block too, reached with `yield`, which hands it values as Ruby's does — `yield word, index` or `yield(word, index)`, taken by the block's parameters or by `it` ([#144](https://github.com/portlandlang/portland/issues/144)) — and a paren-less call may be handed one:

```ruby
describe "Array#first" do
  specify "comes back absent when the array was empty" do
    expect([].first).to(be_nil)
  end
end
```

`do ... end` there belongs to the **outermost** call, always — `outer inner do ... end` hands the block to `outer` — which is Ruby's rule and needs no menu, because there is only one reading to have.

**`{ ... }` attaches wherever `do ... end` does** (ADR 0024) — dot calls, parenthesized calls, and paren-less calls alike:

```ruby
repeat { greet name: "pdx" }
```

A bare `{` is refused only where the readings genuinely collide. After an argument there are three — hash argument, the inner call's block, the outer call's block — and directly after a name there are two, hash argument or block. The parser peeks at the **first pair position** to trim that menu: a hash's first element is `label: value` or `value => value`, so `{ greet name: "pdx" }` cannot be a hash however hash-like it looks further in. Where the menu trims to one reading there is nothing to guess and the braces are simply that call's block; where two survive — `{}`, `{name: 1}`, `{ "a" => 1 }` — the error names each with a rewrite that parses.

## Namespaces

```ruby
module Statistics
  LIMIT = 10

  struct Summary
    mean
  end

  def mean(values)
    values.sum / values.length
  end
end

Statistics.mean(readings)              # invoking → .
Statistics::LIMIT                      # naming → ::
Statistics::Summary.new(mean: 2)       # both, in order
```

`module` is a namespace and **nothing else** (ADR 0021). Mixins are traits: a `trait` is its own declaration kind, and `include` takes only traits (ADR 0028) — so `include Comparable` and `include Math` can never be confused the way they are in Ruby, because including a namespace is a refusal with the rewrite named.

**`::` names, `.` invokes** — a rule, not a convention. `Statistics::mean(x)` is a never-guess error.

Names are **always fully qualified**: no import, no aliasing, no injection, with lexical nesting the only shortening. `module A::B` and nested blocks are semantically identical, which drops Ruby's `Module.nesting` trap. Bare names resolve outward from where they were _written_, not from where they are called.

## Symbols and enums

A symbol is a name rather than data (ADR 0023). `:paid`, `:paid?`, and `:"odd key"` when the name is not identifier-shaped. Comparison is equality only; a symbol is not a String, and `:paid == "paid"` is `false` here where the checker will refuse it.

Hash keys use the shorthand, and it is the only spelling of a symbol key:

```ruby
config = {name: "pdx", port: 8080}
config[:name]                        # => "pdx"
mixed = {"string" => 1, sym: 2}      # the rocket stays for other keys
```

`{:name => "pdx"}` is refused with the rewrite named. **A symbol may be made from text** ([ADR 0071](adr/0071-2026-11-03-a-symbol-may-be-made-from-text.md), reversing ADR 0023 §3's cut): `"pending".to_sym` and `text.intern` answer a `Symbol`, a symbol's own `to_sym` is itself, and `:"prefix_#{name}"` is the string's `to_sym` — the quoted form is a string literal after the colon, escapes included. A symbol made from text is of no declared vocabulary: welcome anywhere a symbol is a value, to be refused where a vocabulary is checked once a position checks one, with `case/in` as the gate. In a pattern it refuses — `in :"#{name}"` has no name until it runs; pin a local instead. Operator symbols (`:+`, `:[]`) went with the `send` and `&:` family that needed them.

An **enum** declares a closed vocabulary of symbol cases, and a case may carry a keyword-only payload (ADR 0022):

```ruby
enum Ordering            # top-level: owned by no type
  :less
  :equal
  :greater
end

struct Purchase
  amount
  status

  enum Status            # nested: owned by Purchase
    :pending
    :paid(on:)
    :refunded(on:, reason:)
  end
end

purchase = Purchase.new(amount: 40, status: :paid(on: "tuesday"))

case purchase.status
in :pending           then "not paid yet"
in :paid(on:)         then "paid #{on}"
in :refunded(reason:) then "refunded — #{reason}"
end
```

Nesting follows the rule that nests types in types, so `Purchase::Status` names the type while `purchase.status` reads the value. A payload-free case is simply a symbol — nothing about `:pending` needs to exist at runtime. A payload-carrying one destructures in `case/in` by label, exactly as a struct pattern does.

There are no generated predicates and no `Status.all`: an enum is a type, not a lookup table.

**What the seed does not do.** Membership (`:pendign` is not a case of that enum) and exhaustiveness over cases are *static*, and the seed has no types — so both live in the compiler's checker instead ([ADR 0034](adr/0034-2026-08-11-the-checker-and-the-oracle-succession.md), [ADR 0035](adr/0035-2026-08-12-exhaustiveness-over-what-the-arms-reveal.md)), which refuses programs the seed runs to completion. Coverage reaches as far as the arms reveal the enum; reading the enum off the subject where no arm reveals it is [#369](https://github.com/portlandlang/portland/issues/369). The one check a runtime can make is here: a payload must name the labels its case declared, so `:paid(wrong: 1)` says `` `:paid` takes (on:) ``.

## Multi-file programs

`require_relative "lexer"` — resolved against the requiring file's directory, `.pdx` implied, loaded once and returning false on a repeat. A required file gets the scope a method call gets: its defs, structs, enums, traits, and namespace constants cross into the requirer, and bare locals do not, in either direction ([#95](https://github.com/portlandlang/portland/issues/95)). A require is not a paste.

## The library

Read-only, and small on purpose.

| Type       | Methods                                                                                                                                                                                        |
| ---------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| String     | `length upcase downcase capitalize swapcase reverse empty? chars split strip lstrip rstrip chomp lines include? index count start_with? end_with? to_i to_f slice` and `[index]`               |
| Integer    | `abs zero? positive? negative? even? odd? gcd pow succ pred next to_f` and `to_s(base)`; `Integer.sqrt(n)` ([ADR 0058](adr/0058-2026-10-16-builtin-types-carry-type-functions.md))                |
| Float      | `abs zero? positive? negative? nan? finite? infinite? floor ceil round truncate to_i`, and the constants `Float::MAX MIN EPSILON INFINITY NAN DIG` and kin ([#152](https://github.com/portlandlang/portland/issues/152)) |
| Symbol     | `to_s name id2name length empty? start_with? end_with? to_sym intern upcase downcase capitalize swapcase succ next` and `[index]`; `String#to_sym` and `intern` build one from text (ADR 0071)   |
| Array      | `length first last empty? join include? index count sum min max sort reverse uniq flatten compact to_a tally zip each_slice slice` and `[index]`, negative indices included — `sum`/`min`/`max`/`sort` take numbers or strings; `Array.new(count, fill)` and `Array.new(count) { |index| … }` build one ([ADR 0058](adr/0058-2026-10-16-builtin-types-carry-type-functions.md)) |
| Hash       | `length empty? key? keys values merge dig to_a` and `[key]`                                                                                                                                    |
| Range      | `include? to_a step min max`, and everything an array answers, by walking                                                                                                                      |
| Everything | `to_s`, `nil?`, `some?`                                                                                                                                                                        |

**Brackets take one index, and two on a match** ([ADR 0091](adr/0091-2026-11-22-a-matchs-slices-are-collections.md)). `found[1, 2]` reads a start and a length of a `MatchData`'s groups, and `found[1..3]` and `found.values_at(0..2, 4)` read ranges of them; each slice answers an array, empty past either end, as an array's slice is. A string takes two as well, reading them as its `slice` does: `text[1, 2]` is a start and a length, `text[/pattern/, 1]` a pattern and a group, and `text["needle"]` the needle or nil. On any other receiver two values between brackets refuse, an array naming `slice(start, length)`, which reads the same.

The twins ride along ([ADR 0036](adr/0036-2026-08-18-the-famous-twins-ship.md)): every pure Ruby synonym whose survivor exists here — `size` for `length`, `collect` for `map`, `inject` for `reduce`, `detect` for `find`, `filter`/`find_all` for `select`, `collect_concat` for `flat_map`, `entries` for `to_a`, `each_pair` for Hash's `each`, `magnitude` for `abs`, `member?` for membership, and Hash's `has_key?`/`include?`/`member?` all asking `key?`'s question. Each shares its survivor's implementation — one behavior, many spellings, drift impossible. The false aliases (`to_ary`, `to_int`, `to_str` — Ruby's implicit-conversion protocol, not spellings) refuse naming the real conversion.

Method chains continue across newlines with a leading dot. Inside an array's brackets, a hash's braces, or a call's parentheses, newlines end nothing, and a trailing comma before the closer is fine; an operator at the end of a line (`total = first +`) continues the expression onto the next ([#143](https://github.com/portlandlang/portland/issues/143)) — all Ruby's rules. A range's `..` at a line's end is the exception, since it has two readings (ADR 0019). A `;` ends a statement exactly where a newline would ([#136](https://github.com/portlandlang/portland/issues/136)), so `def five; 5; end` and `a = 1; b = 2` read as in Ruby. A backslash just before a newline joins the two lines ([#137](https://github.com/portlandlang/portland/issues/137)); anywhere else outside a string it refuses. A file with Windows line endings reads as Ruby reads it: every `\r\n` is a newline, inside strings and heredocs too ([#138](https://github.com/portlandlang/portland/issues/138)).

**IO** is `puts` (one line per argument, produces no value), `p` (prints `inspect` renderings and returns its argument, like Ruby), and the floor module **`System`** ([ADR 0068](adr/0068-2026-10-25-system-is-the-floor-module.md)), whose members are the coarse primitives the OS wrappers will be spelled over ([ADR 0064](adr/0064-2026-10-25-the-standard-library-core-default-tiles-external-tiles.md)): **`System.arguments`**, the strings the program was started with, which `ARGV` will wrap; and **`System.read_file(path)`**, one whole file as a string or a failure naming the path and the OS's reason, which `File.read` will wrap. and **`System.write_file(path, content)`**, the whole file replaced, answering the bytes written as Ruby's `File.write` does, or a failure — a value on both branches, so `or panic` reads the same as a read's. The old bare `argv`, `read_file`, and `write_file` refuse naming their members. **`System.write_standard_output(text)`** and **`System.write_standard_error(text)`** write the text as given to the two streams, no newline added, answering the bytes written; `puts` and `p` are a rendering and a newline over the first. **`System.capture_standard_output { … }`** and **`System.capture_standard_error { … }`** run the block and answer the text it wrote to that stream, in place of writing it; the spec suite reads output with them. **`System.wall_clock_time`** and **`System.monotonic_time`** are the two clocks in whole nanoseconds — the real clock since the Unix epoch, and one that only moves forward; **`System.entropy(count)`** is that many bytes from the kernel's random source as integers 0–255; **`System.append_file(path, content)`** adds to a file's end, creating it, answering the bytes written or a failure.

**`inspect(value)`** is `p` without the printing — the source-shaped rendering as a string, for composing into messages. A function rather than Ruby's method, because absence is its most important input and nil has no methods (ADR 0026); `inspect(nil)` is `"nil"`.

Comments are `#` to end of line. Names are `snake_case`, and `?`/`!` suffixes are part of the name.

## Style

Emerging rather than settled — this section describes how the compiler is actually written, and it will grow as more of the language exists.

- **`it` for a single block parameter**, named parameters otherwise. `nodes.map { it.sexp }` reads better than naming a variable you use once. Nesting forces names anyway, since a nested `it` is a shadow. Two or more parameters spread a yielded array, `pairs.each { |key, value| }`, as Ruby's do; an array too short to fill them refuses rather than nil-filling ([ADR 0057](adr/0057-2026-10-16-block-parameters-spread-a-yielded-array.md)).
- **`<<` to accumulate, `+=` to concatenate or count.** Building a collection an element at a time is `tokens << token`; adding two whole things is `+=`. The compiler converted about forty-five sites to this rule and kept `+=` where it was genuinely concatenation.
- **Leading dot for chains that break across lines.**
- **Keyword arguments at struct construction**, which the language requires, and increasingly at call sites where a bare positional would be a mystery at the call site.
- **Ask, don't guess.** When you write a construct with two readings, the compiler will make you disambiguate. Reach for the parens rather than learning which way it would have gone — there is no which-way to learn.

Open, and unruled: whether `or`/`and` or `||`/`&&` is preferred prose when they are dead-identical, and how much to lean on postfix guards. Both wait on more real Portland to look at.

## Concurrency

Three tiers, and you will live almost entirely in the first: implicit parallelism, safe _because_ values are immutable, where `photos.map { it.thumbnail }` will spread across cores when it is worth it and you never asked. **Tier two runs** — serially, with its semantics decided and pinned, so the eventual scheduler must match it (ADR 0029):

```ruby
together do
  meanwhile user = fetch_user(id)
  ~ orders = recent_orders(id)      # ~ and meanwhile are dead-identical
end
render(user, orders)                # plain values after end
```

The rules are the language's rules, applied: task names bind **at the `end`** and not before, so nothing can read a result before it exists; a task cannot see a sibling's name, because independence is the declaration; a failed task binds its `failure` to its name, handled after the join with the toolkit — siblings always run to completion; nothing unwinds across the join (`return`, `break`, `!` inside a task refuse); a task cannot rebind an outer `mutable`, which is safe-because-immutable as a rule rather than a slogan; and `together` produces nothing, its answer being the names. Plain lines interleave freely, their locals dying at `end`. Cross-task effect ordering is deliberately unpromised — that is the room the scheduler will live in.

Tier three — cancellation, timeouts, racing — is future work, rare by design.

## Undesigned

Compile-time macros ([#14](https://github.com/portlandlang/portland/issues/14)). Inheritance is not deferred but **declined** (ADR 0028 chose traits over it).

## Gone, on purpose, forever

Monkeypatching and open classes. `method_missing`. Runtime `define_method`. `eval`. Globals and `$specials`. Truthiness. Ambient nil and `NilClass`. The GIL and the `Thread` API. `for`, `BEGIN`/`END`, flip-flops, and the `and`/`or` precedence trick. `fetch`. Force-unwrap operators and `if let`-style binding conditionals. Numbered block parameters. In-place mutators. The bitwise operator glyphs, whose operations are named methods (ADR 0003).

Runtime metaprogramming's replacement is compile-time macros, which are undesigned. Everything else on this list is simply not coming back — see [docs/ruby/removed-syntax.md](ruby/removed-syntax.md) for what each one costs a migrating codebase, and how loudly it fails.
