# Architecture

**For:** anyone who wants to know how Portland is built, what runs what, and which parts are meant to be thrown away.

What Portland _is_ — syntax, rules, style — lives in [language.md](language.md). This file is the machinery underneath it.

Portland is being bootstrapped. That single fact explains most of the layout: there are two implementations of the language in this repo, one in Rust and one in Portland, and they are not rivals. One is the reference; the other is the future. Keeping them byte-identical is the central discipline of the project.

## The shape

```text
compiler/*.pdx     the compiler — Portland, written in Portland
       ↑ runs on
seed/  (Rust)      the seed — lexer, parser, tree-walking interpreter, pdx binary
       ↑ runs on
macOS 27+ / Apple silicon
```

The compiler does not emit binaries — it checks, then runs programs through its evaluator; the back end (#5) is the missing part. The seed interprets, and the compiler is interpreted _by_ the seed. Everything below the seed is just the operating system.

![Three states of the architecture: "now", with a fat Rust seed and the compiler interpreted on top of it; next, with the seed retired and a Portland compiler lowering through LLVM to a native binary over a thin Rust floor; and the ideal future, adding inference and heterogeneous dispatch across P/E cores, SME, and the Metal GPU, with FFI and Apple-framework bridges, the Rust floor still thin and shrinking.](architecture.svg)

## The two kinds of Rust

This distinction is the one to keep straight, because "there's a lot of Rust here" is misleading:

- **The disposable seed** (`seed/`, ~7,900 lines). Crude on purpose. It never has to be good — it has to exist and be correct. It is **deleted at Stage 2** and nothing in it is a commitment.
- **The permanent-but-shrinking floor** (unbuilt; #5 designs it). Memory, LLVM/MLIR glue, GPU dispatch, syscalls. The irreducible bottom that cannot be written in Portland. The standing design pressure is to push this boundary _down_. Its Portland face is the `System` module ([ADR 0068](adr/0068-2026-10-25-system-is-the-floor-module.md)): a member touches the host or it is not a member, and the share of members still written in Rust is the boundary made into a number.

Almost all the Rust in this repo is the first kind. That is why its crudeness is a non-issue and why adding `rustyline` to it was an easy call — you do not optimize something you plan to delete.

## The seed

`seed/` is the `portland-seed` crate, never published. One dependency, `rustyline`, for REPL line editing.

| File             | Job                                                                                                                                     |
| ---------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| `lexer.rs`       | source → tokens                                                                                                                         |
| `heredoc.rs`     | expands `<<~` into string literals _before_ the lexer, because `Token.text` borrows the source and a dedented body is not a slice of it |
| `parser.rs`      | hand-written recursive descent → AST                                                                                                    |
| `ast.rs`         | the node types                                                                                                                          |
| `interpreter.rs` | tree-walking evaluation; the reference semantics live here                                                                              |
| `value.rs`       | the runtime value representation                                                                                                        |
| `main.rs`        | the `pdx` binary — runs a file, or opens the REPL                                                                                       |

The parser is hand-written recursive descent, which is what every language that cares about error messages does. Parser-generator and PEG libraries give worse errors and can silently misparse, and Ruby-shaped grammar is context-sensitive exactly where it matters. Prism's C lexer is the textbook for the hard lexical parts; `ruby_prism` itself is no help — it is parse-only, with no lexer API and no grammar hooks, so it can serve as a reference oracle during development and nothing more.

The interpreter runs on a **512 MB-stack thread**. On the default 8 MB main stack the seed died at roughly 1,200 nested parens, 1,500-term arithmetic chains, and 900 Portland call frames — and died as a silent macOS _hang_, not a crash, because even a trivial `fn f() { f() }` in Rust hangs on overflow under macOS 26. The fat stack moves the real limits about 64× out. Above that, explicit depth guards fail as clean Portland errors long before the Rust stack is at risk: expression nesting over 10,000 at parse time, expression evaluation over 100,000, call stack over 10,000 frames.

**Panics are the seed's whole error story.** Parse errors, type errors, arity mismatches, a missing `end` — all panics. Real diagnostics are a headline joy feature of the compiler and deliberately not the seed's job.

## The compiler

`compiler/` is Portland written in Portland — the beginning of Stage 1.

| File            | Lines | Job                                 |
| --------------- | ----- | ----------------------------------- |
| `lexer.pdx`     | 446   | source → tokens                     |
| `parser.pdx`    | 1,961 | tokens → AST, with `sexp` rendering |
| `evaluator.pdx` | 963   | walks the AST                       |
| `checker.pdx`   | 800   | static checks before evaluation (#9, ADR 0034) — the first walker the seed will never have; the inference-backed refusals (ADR 0047) live here |
| `inference.pdx` | 700   | type synthesis (#9 increments 3a–3b, ADR 0040) — the checker reads it; `unknown` is an opinion withheld, never an error |
| `refusals.pdx`  | 140   | the refusal renderer (ADR 0047 §4) — the one place the checker's voice lives; a check hands it a tagged refusal, never a sentence |

Plus small drivers that make each stage runnable on its own: `tokenize.pdx` dumps a token stream, `parse.pdx` prints one S-expression per statement, `check.pdx` checks without running, `types.pdx` dumps inferred binding types, `pin.pdx` dumps the types the native build pins from a program's call sites ([#445](https://github.com/portlandlang/portland/issues/445)), `intermediate.pdx` dumps the native build's intermediate representation ([#446](https://github.com/portlandlang/portland/issues/446)), `build.pdx` checks a program and writes it as LLVM IR text, which `script/build` hands to `clang` ([#447](https://github.com/portlandlang/portland/issues/447)), `run.pdx` checks and evaluates a file. Each is a handful of lines around one composed expression — `evaluate_program(parse_program(lex(System.read_file(path))))`, with `path` the first of `System.arguments`.

Two milestones are reached: **`parser.pdx` parses the whole compiler including itself**, and **`evaluator.pdx` runs the fixture suite byte-identically to the seed**. The evaluator also dispatches on its own AST using `case/in` struct patterns, and the AST nodes print themselves via a `sexp` method — Portland matching on Portland, which is the point.

## The contract between them: direct vs hosted

The differential harness is the reason two implementations do not drift. Every fixture runs twice:

- **direct** — the seed runs `fixture.pdx`
- **hosted** — the seed runs `compiler/run.pdx`, which runs `fixture.pdx`

The two stdouts are compared byte-for-byte. **Expected output is never hand-written**; the seed is the oracle, so the test asserts agreement rather than a transcript somebody typed. This covers **error wording as well as results** — where the compiler can diagnose at all, it must say exactly what the seed says, pinned by `portland_evaluator_reports_the_seed_wording_on_errors`.

The failure mode this harness has already shown: it stayed green through an entire batch of new syntax the compiler did not understand, because no fixture used it. Green is not covered — see [principles](principles.md#7-the-seed-is-the-oracle).

### The oracle relationship is asymmetric, and dated

"The seed is the oracle" stops being true per check, in a predictable way. It is worth writing down, because each time it does it looks like a regression.

What lives in `compiler/` is not a second implementation kept around for comparison — **it is the language's one real implementation**, at an early stage. Stage 1 grows into Stage 2, and the seed is deleted. So the compiler is expected to overtake the seed, and the first place it does is static analysis: a tree-walking interpreter structurally cannot check exhaustiveness, and a compiler must ([#9](https://github.com/portlandlang/portland/issues/9) inventories the seven deferred checks).

At that point, for a non-exhaustive `case/in`, the seed runs the program and panics at runtime while the compiler refuses to build it. Byte-equivalence breaks — **because the compiler got better**.

So the contract has three states, not two — and with the checker ([ADR 0034](adr/0034-2026-08-11-the-checker-and-the-oracle-succession.md)), all three exist: an enum typo in a dead branch runs to completion on the seed and refuses to build on the compiler, exactly as this section predicted. A day later ([ADR 0035](adr/0035-2026-08-12-exhaustiveness-over-what-the-arms-reveal.md)) the sentence above stopped being hypothetical too: a `case/in` missing an enum case or leaving an integer gap is refused at build, on the same terms.

|                                 | seed    | compiler         | harness                                                                  |
| ------------------------------- | ------- | ---------------- | ------------------------------------------------------------------------ |
| Both accept                     | runs    | runs             | byte-identical, forever — this is the fixture suite                      |
| Compiler cannot tell            | refuses | accepts silently | recorded as a gap, below                                                 |
| **Compiler refuses, seed runs** | runs    | refuses to build | **nothing to compare** — the seed stops being an oracle for that program |

The third row is progress, not drift. When it appears, the answer is not to weaken the compiler: it is that the seed's runtime behavior has stopped being evidence about a program the compiler has correctly rejected. The harness narrows to programs both accept, which stays the overwhelming majority.

Note the overlap window is real rather than theoretical — the order is #9, then #5, then Stage 2 — so the compiler gains static checks while the seed still exists.

## Where the compiler falls short, on purpose

The compiler's parser is **functional** — it holds no mutable per-block state — where the seed's is not. So there are checks the seed can make that the compiler structurally cannot, and where it cannot tell, it **declines to check** rather than checking wrongly.

A nested `it` is read per frame, as the seed reads it ([#353](https://github.com/portlandlang/portland/issues/353)): a block takes `it` when its own parsed body reads one outside the blocks it hands on, and a body that reads its own `it` beside a nested block's refuses in the seed's sentence. (`it` colliding with a local is a *binding* question instead, and the evaluator catches it at bind time, where ADR 0001 enforcement runs hosted ([#45](https://github.com/portlandlang/portland/issues/45)) — rebinding immutables, double `mutable` declarations, and method shadows all refuse with the seed's wording.) Everything else reports the seed's wording verbatim, including the never-guess brace menu at both widths.

The related check that _is_ possible — `it` mixed with declared `|parameters|` — works only because it declines to guess whenever the block body opens a block of its own. That is the whole principle in miniature: a gap leaves the compiler incomplete, a false positive would make it unusable, and the seed catches it either way.

### Guest values the compiler cannot spell

The compiler represents some guest values as **tagged arrays** — `["__struct__", name, pairs]`, `["__symbol__", name]`, `["__enum_case__", name, payload]` — because it cannot construct the host equivalent. They compare and match correctly, and since [#39](https://github.com/portlandlang/portland/issues/39) they _print_ correctly too: the evaluator carries the seed's Display and inspect rules as two Portland walkers (`render` and `render_inspect`), so `puts`, `p`, `to_s`, `join`, and interpolation say what the seed says, tagged shapes included. The representation is the compiler's private business again, which is what a representation should be.

For structs and symbols alike the tags are ordinary crudeness. `String#to_sym` exists ([ADR 0071](adr/0071-2026-11-03-a-symbol-may-be-made-from-text.md)), so the symbol tag is retirable whenever the compiler cares to call it; the checking ADR 0023 §3 had bought by cutting `to_sym` belongs in the checker, as a refusal where a declared vocabulary is expected, and [#200](https://github.com/portlandlang/portland/issues/200) tracks it.

Two rendering divergences are accepted and recorded: the seed asks Unicode whether a symbol is identifier-shaped where the compiler asks an ASCII table, and the seed escapes strings with Rust's debug formatting where the compiler escapes the four sequences Portland strings can spell. No literally-written program has met either edge.

## Appending without copying

`<<` is rebinding sugar (ADR 0015): `list << item` binds `list` to a new array with `item` on the end. The seed appends in place when the old array is unshared — at refcount 1 it is dead, so mutating it is unobservable — and copies only when another binding still holds it (`Rc::make_mut`). That is what reference-count exactness buys (#34, on the road to #12), and it is why the compiler parsing its own source is not quadratic.

## The core

The language's own library is Portland source under `core/`, one file per type or trait, loaded before every program ([ADR 0093](adr/0093-2026-11-22-the-core-is-portland-source.md)). `core/core.pdx` lists the files in load order. The seed embeds them at build and runs them ahead of the program; `System.core_source(name)` hands one file's text to the compiler, whose evaluator runs the same core ahead of a hosted program and whose checker reads its declarations, so both implementations read the same bytes ([#436](https://github.com/portlandlang/portland/issues/436)). A function the core defines is as fixed as a builtin: a program that defines one by the same name is told so. `core/kernel.pdx` holds the bare functions, `putc` the first of them.

In core, `class Array` is the builtin array ([#437](https://github.com/portlandlang/portland/issues/437)): the methods `core/array.pdx` defines, and those of the traits it includes, are what an array answers, ahead of the floor's own arms, and whatever it does not define stays a floor arm in Rust. `core/enumerable.pdx` is the trait written over `each`; `map`, `select`, `reject`, `find`, their synonyms, and `empty?` are the first methods written there. A core method answers the calls it was written for, and any other count of arguments goes on to the floor. Inside one, the value is `self`, written out: `self.each`, `self.length`. A program that declares a struct named for a core type is refused. What is left in Rust is the primitive set, and that set is the interface a native runtime supplies. What moving a method costs in speed is measured on [#438](https://github.com/portlandlang/portland/issues/438).

## The bootstrap ladder

- **Stage 0** — Rust seed for a tiny subset. Crude, disposable, done.
- **Stage 1** — the compiler rewritten in that subset, built by the seed. Begun: the compiler is its beginning.
- **Stage 2** — the fixpoint. Feed the compiler its own source to the previous build of itself, and out comes a compiler that no longer needs the seed. **The seed is deleted.** This is what "bootstrapped" means.
- **Stage 3** — gardening. Push the primitive boundary down; move more of the standard library and compiler internals into Portland; shrink the Rust floor toward its irreducible core.

The design question is never "when is the language done." It is **where is the primitive boundary** — the smallest set of operations that genuinely need Rust underneath. Draw it low and tight.

Self-hosting early is deliberate, and it comes from Rubinius. So does the strategic framing: Portland is **greenfield, not an alt-implementation**. Rubinius's failure to overtake MRI was social, not technical — an alt-implementation has to convince a happy community to leave a beloved incumbent. Greenfield has no incumbent to displace, so it dodges that trap entirely. Its different problem is cold-start adoption, and the answers to that are joy, the killer niche, and the migration story in [docs/ruby/](ruby/).

## The backend — designed, not built

Everything in this section is direction, not code. Issue #5 owns it.

**MLIR on LLVM.** Not cargo cult: on Apple silicon the road to the metal _is_ LLVM. Metal's GPU IR is LLVM underneath, SME's matrix instructions are LLVM intrinsics, and Clang and Swift are both LLVM. MLIR is the layer that exists for precisely our thesis — one program, many execution targets. The premise nearly dictates the choice.

**A first spike** ([ADR 0094](adr/0094-2026-11-22-a-native-spike-through-llvm-ir-text.md), [#443](https://github.com/portlandlang/portland/issues/443)). Ahead of MLIR, `script/build` takes a program inside a small slice — integers, comparisons, `if`, `while`, `def`, and `puts` of an Integer — to a native executable. `compiler/pinning.pdx` pins each def's types from its call sites, `compiler/intermediate_representation.pdx` lowers the program to a typed form of Portland's own, and `compiler/llvm.pdx` prints that as LLVM IR text for Apple's `clang`: checked 64-bit arithmetic, libc and no runtime. Anything outside the slice refuses by name. The programs in `seed/tests/native/` are held to the seed's output and exit status, and that directory is the list of what is native. The typed form is the part that carries over to MLIR. The minimum macOS a build supports is the one in `.macos-version`.

**The second slice: Strings** ([ADR 0095](adr/0095-2026-11-23-native-strings-a-runtime-and-reference-counting.md), [#461](https://github.com/portlandlang/portland/issues/461)). A native program holds Strings: literals, `puts`, `+`, interpolation of a String or an Integer, and `==`. Every binary is linked with `runtime/`, a crate in the workspace built as a static library, which reuses nothing of the seed's code. A String is a pointer to a block holding a reference count, a byte length, and UTF-8 bytes; a literal is that block as a constant in the binary. The compiler counts plainly — a retain where a String is read, a release where it is done with, every slot released on every way out — and the debug runtime, linked by `script/build --unoptimized`, refuses a program that leaks a String or releases one too often. `==` is canonical equivalence, through the `unicode-normalization` crate the workspace pins once for the seed and the runtime. A String's `length` counts grapheme clusters through the `unicode-segmentation` crate the workspace pins for the seed and the runtime both ([#481](https://github.com/portlandlang/portland/issues/481)). Both crates, and the regex engine's tables, carry the one Unicode version named in `.unicode-version`, the reference Ruby's, and a test refuses one that carries another ([#456](https://github.com/portlandlang/portland/issues/456)); `[]` is not native, since an index past the end answers nil and a maybe is not native. An Integer answers `abs`, `succ`, `pred`, and the questions about its sign and parity. Integers and Booleans have the rest of their arithmetic ([#479](https://github.com/portlandlang/portland/issues/479)): `/` and `%` as Ruby rounds them, unary minus, `&&`, `||`, and `!`, with `break`, `next`, and `until` for loops. A String's source form, what `inspect` writes, is the one piece of Portland's own that both use: `source_form/` is a crate in the workspace the seed and the runtime each depend on ([#507](https://github.com/portlandlang/portland/issues/507)), which is sharing a crate and no source, as the Unicode crates are shared.

**The third slice** ([ADR 0096](adr/0096-2026-11-23-native-blocks-arrays-and-maybes.md), [#491](https://github.com/portlandlang/portland/issues/491)). What a method written in the core is made of comes next, in order: a block; an array, laid out by its element type as plain words or counted pointers; a maybe, as a flag beside its value; then methods on a type. The core holds at Array until the native build can compile one of its methods. Blocks are built ([#493](https://github.com/portlandlang/portland/issues/493)): a def that yields takes its block as a function and a frame, the block is a function of its own written out after its writer, and the frame is an array on the writer's stack holding the address of each local the block reaches, so the block reads and rebinds them where they live and nothing goes on the heap. Pinning reads a block with the def it is handed to: its parameters from what the def yields, and a `yield` as what the block answers. An array of Integers is built ([#497](https://github.com/portlandlang/portland/issues/497)): a counted block in the runtime holding a count, a length, a capacity, the kind of its slots, and its elements. `<<` grows an array one name holds where it is and copies one another name holds first, so values never mutate natively either; `each` is a loop written where the call is, calling the block's function for each element. An array holds Strings, Booleans, and arrays as well ([#499](https://github.com/portlandlang/portland/issues/499)): the kind of slot is written on the block, and an array of counted pointers holds each element once, releasing them when it is freed. A maybe is built ([#503](https://github.com/portlandlang/portland/issues/503)): a flag beside the value, answered by `array[index]`, `first`, and `last`. Used where its value is needed it is opened when the line runs, as the interpreters open one, and nil leaves through the runtime in the seed's sentence. Pinning reads an index as a maybe and a maybe in use as its value, under a name the checker never binds, so the checker's opinions are as they were.

**What the native build is for, and the next two decisions** ([ADR 0097](adr/0097-2026-11-23-a-def-compiled-for-each-combination-of-types-and-leaving-a-block.md), [#511](https://github.com/portlandlang/portland/issues/511)). Decided and unbuilt: a def is compiled once for each combination of types it is called with, which replaces the spike's rule that every call must agree; and a `return` or a `break` inside a block leaves as Ruby's does, by a flag each caller passes up. With methods on a type, those are what compiling the core's own source needs. After that the order is read off a build: the linter ([ADR 0098](adr/0098-2026-11-23-a-linter-written-in-portland-and-the-order-of-an-implementation-file.md)), which is mostly the compiler's lexer and parser, is the program the native build is aimed at, and what is built next is what its build refuses next. The first is built ([#521](https://github.com/portlandlang/portland/issues/521)): pinning gathers the combinations of types each def is called with, from the top level and from inside each combination's own body, until a round finds no new one, and each is a function of its own named for its def and its types. The second is built too ([#523](https://github.com/portlandlang/portland/issues/523)): a block that can leave answers a pair, where it is leaving to and its answer, and so does a def handed one; whoever called either looks at the first, and goes on, arrives, or lets go of what it holds and answers the same. Whether its block can leave is part of a def's combination, so a def handed only blocks that cannot is compiled with no pair and no test. And a method written in the core compiles ([#525](https://github.com/portlandlang/portland/issues/525)): the native build reads `core/` as the interpreters do, takes each method of a core type as a def that is handed `self` first, and compiles it once for each combination of types a program calls it with. A native `numbers.map { … }` is `core/enumerable.pdx`, built for an array of Integers and a block that answers one. A call with a dot is the core's where the method answers that shape of call, and the floor's otherwise, the rule the interpreters follow.

**Toward the linter** ([#511](https://github.com/portlandlang/portland/issues/511)). What the linter's native build refuses is what is built next. The first was `require_relative` ([#530](https://github.com/portlandlang/portland/issues/530)): `compiler/program.pdx` gathers an entry file and everything it requires into one list of statements, each file once and in the place its line runs, and the build goes on from there as it did for one file. The second was a struct ([#532](https://github.com/portlandlang/portland/issues/532)): a counted block of a count, the address of its shape, and its fields, one word each. Each field has one type, read off where the struct is made, as an array's elements have; a struct's methods are defs handed `self`, as a core type's are; and its shape, written into the binary once, is what the runtime frees it and prints it by. The third was the floor's `System` ([#534](https://github.com/portlandlang/portland/issues/534)): the entry function hands the runtime its command line first, `System.arguments` answers it, and `System.read_file` answers a file's text where an `or` beside it takes the place of the failure it would otherwise answer. The fourth was a parameter with a default and one handed by name ([#536](https://github.com/portlandlang/portland/issues/536)): which parameters a call hands over is part of the combination it names, and the function for it binds each one left out to its default on the way in.

**Memory (#12, plan proposed).** Portland is memory-safe by semantics on every chip, not by hardware. The key observation: **immutable values cannot form reference cycles**, so plain reference counting is _exact_ — no tracing garbage collector, no weak/unowned ceremony, no borrow-checker bookkeeping in the surface language. MIE and EMTE (A19 and M5 or newer, not M1–M4) are defense-in-depth for the Rust floor, never the foundation.

**Types (#9).** Inference is the checker's job; the seed is dynamically checked at runtime. The lean is bidirectional inference with local generalization rather than Hindley-Milner purity — better errors, and it plays well with structural typing and future macros. The static half of optionals lives here: flow narrowing, unhandled-maybe errors, exhaustiveness.

## The Apple silicon layer — bets, not library calls

These are language semantics, not an SDK we call into. Issue #13 owns the dispatch story.

- **Unified memory.** No host/device distinction. The same `.map` line is a GPU dispatch on a big array and one core on a small one, and the line does not change.
- **Heterogeneous units.** P and E cores, the Metal GPU, the SME matrix unit. The runtime _places_ work; you declare independence and it decides. Immutability is what makes that safe enough to do without asking.
- **Hardware safety.** MIE/EMTE as hardening for the floor; PAC for the runtime. Defense in depth beneath a language that is already safe.
- **The honest limit.** The Neural Engine is not openly programmable. The only door is CoreML, and CoreML picks its own units — Accelerate is the CPU path, MPS runs on the GPU, and neither reaches the ANE. Portland does not compile to the NPU, and the placement decision there belongs to Apple, not to our runtime. We do not pretend otherwise.

## Repo layout

| Path                   | What                                                                |
| ---------------------- | ------------------------------------------------------------------- |
| `seed/`                | the disposable Rust seed and its tests                              |
| `compiler/`            | the compiler, in Portland                                               |
| `crate/`               | the crates.io `portland` placeholder — a name squat, nothing more   |
| `script/`              | Scripts to Rule Them All: `bootstrap`, `test`, `console`, `cibuild` |
| `script/docs/`         | `check` and `generate`, plus one file per check and per generator   |
| `script/hooks/`        | tracked git hooks, installed by `bootstrap` via `core.hooksPath`    |
| `seed/tests/fixtures/` | `.pdx` programs that are both tests and living documentation        |
