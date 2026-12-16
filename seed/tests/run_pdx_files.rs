//! End-to-end: the `pdx` binary runs real `.pdx` fixture files.

use std::process::Command;

/// A coarse wall-clock tripwire (#32), not a benchmark (#25 is that).
///
/// Without it nothing in the suite carries a performance signal: an
/// accidental quadratic grows a test several times slower across commits
/// that each look harmless, and the suite stays green.
///
/// The ceiling is deliberately loose. It exists to catch the *next* accidental
/// quadratic — which announces itself in multiples, not percentages — and a
/// tripwire that flakes gets deleted, at which point there is no signal at all.
/// So it sits at several times the slowest case's time on the CI runner, which
/// is slower than a dev machine: loose enough not to flake there, tight enough
/// that a 5× regression fires. Measured, not guessed; how it was calibrated
/// is #32 and #180.
fn within_seconds<T>(limit: u64, label: &str, work: impl FnOnce() -> T) -> T {
    let started = std::time::Instant::now();
    let result = work();
    let elapsed = started.elapsed();

    assert!(
        elapsed.as_secs() < limit,
        "{label} took {elapsed:.1?}, over the {limit}s tripwire.\n\
         This is a coarse ceiling, so being near it means something got much \
         slower — look for an accidental quadratic before raising the number."
    );
    result
}

fn run_fixture(name: &str) -> std::process::Output {
    let fixture = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(fixture)
        .output()
        .expect("failed to run pdx")
}

#[test]
fn runs_hello_pdx() {
    let output = run_fixture("hello.pdx");
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "hello world\n");
}

#[test]
fn runs_arithmetic_pdx() {
    let output = run_fixture("arithmetic.pdx");
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "42\n");
}

#[test]
fn runs_showcase_pdx() {
    let output = run_fixture("showcase.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "negative\nzero\npositive\n42\ntrue\n"
    );
}

#[test]
fn runs_fizzbuzz_pdx() {
    let output = run_fixture("fizzbuzz.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "1\n2\nFizz\n4\nBuzz\nFizz\n7\n8\nFizz\nBuzz\n11\nFizz\n13\n14\nFizzBuzz\n"
    );
}

#[test]
fn runs_blocks_pdx() {
    let output = run_fixture("blocks.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "PORTLAND\nSALEM\nEUGENE\n8, 5, 6\nGO! BLAZERS!\n\
         a string argument\nthe block ran\n\
         an argument\nstill the outer call's block\n\
         brace on a paren-less call\nbrace on a paren-less call\n\
         brace on a parenthesized call\nbrace on a parenthesized call\n\
         hi pdx\nhi pdx\n"
    );
}

#[test]
fn runs_tour_pdx() {
    let output = run_fixture("tour.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "hello, portland!\nhello, stranger\ngo pdx!\n7\nhello, rose city!\nodd sum: 25\nPDX is portland\n\
         1 + 4 + 9 = 14\nlift off: 0\ndoubled to 16\ntrimmed to 3\naka stumptown\n\
         bracket: medium\nparity: even\nspun 5 times\n"
    );
}

#[test]
fn runs_optionals_pdx() {
    // Living documentation for ADRs 0005–0010. Direct-run only: the hosted
    // evaluator can't index guest hashes yet (pair-list gap, #10), so the
    // optionals differential lives in its own hash-free test below.
    let output = run_fixture("optionals.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "teal\n30\nsome(nil)\nnil\nPORTLAND!\n...\n0\n9\nFRIEND\ntrue\ntrue\n"
    );
}

#[test]
fn runs_patterns_pdx() {
    let output = run_fixture("patterns.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "int 42\nplus\nabsent\n1 then 2 more\nover by 40\n"
    );
}

#[test]
fn runs_namespaces_pdx() {
    let output = run_fixture("namespaces.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "2\n10\n2\n4\n6\n107\nwidget 9\n42\n"
    );
}

#[test]
fn runs_mini_lexer_pdx() {
    let output = run_fixture("mini_lexer.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "identifier: total\npunctuation: =\nidentifier: compute\npunctuation: (\ninteger: 40\npunctuation: ,\ninteger: 2\npunctuation: )\npunctuation: +\ninteger: 1\n"
    );
}

#[test]
fn runs_word_count_pdx_with_arguments() {
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("tests/fixtures/word_count.pdx")
        .arg("tests/fixtures/haiku.txt")
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "3 lines, 12 words: tests/fixtures/haiku.txt\n"
    );
}

#[test]
fn survives_deep_nesting_and_recursion() {
    // Regression guard for the deep-stack interpreter thread: these depths
    // hang-on-overflow with a default 8 MB main stack.
    let cases = [
        (
            "deep_parens.pdx",
            format!("puts({}1{})\n", "(".repeat(5_000), ")".repeat(5_000)),
        ),
        (
            "deep_recursion.pdx",
            "def f(number)\n  return 0 if number == 0\n  f(number - 1)\nend\nputs(f(5000))\n"
                .to_string(),
        ),
    ];
    for (name, source) in cases {
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, source).expect("failed to write probe file");
        let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&path)
            .output()
            .expect("failed to run pdx");
        assert!(output.status.success(), "{name} did not succeed");
        let stdout = String::from_utf8(output.stdout).unwrap();
        let expected = if name == "deep_parens.pdx" {
            "1\n"
        } else {
            "0\n"
        };
        assert_eq!(stdout, expected, "{name} output mismatch");
    }
}

#[test]
fn fails_cleanly_when_too_deep() {
    // The depth guards must fire as clean Portland errors — on macOS 26 an
    // actual stack overflow hangs the process instead of crashing it.
    let cases = [
        (
            "too_deep_parens.pdx",
            format!("puts({}1{})\n", "(".repeat(15_000), ")".repeat(15_000)),
            "expression nesting deeper",
        ),
        (
            "runaway_recursion.pdx",
            "def f\n  f()\nend\nf()\n".to_string(),
            "call stack deeper",
        ),
    ];
    for (name, source, expected) in cases {
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, source).expect("failed to write probe file");
        let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&path)
            .output()
            .expect("failed to run pdx");
        assert!(!output.status.success(), "{name} unexpectedly succeeded");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(expected), "{name} stderr: {stderr}");
    }
}

fn portland_lexer() -> String {
    format!("{}/../compiler/lexer.pdx", env!("CARGO_MANIFEST_DIR"))
}

fn portland_tokenize() -> String {
    format!("{}/../compiler/tokenize.pdx", env!("CARGO_MANIFEST_DIR"))
}

/// Once per file, not once per spelling: the three `false`s are a second
/// require of the same library written three ways, and a path that resolves
/// to a file already loaded answers false without running it again.
#[test]
fn require_relative_loads_once() {
    let output = run_fixture("requires_library.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "hello from the library\nfalse\nfalse\nfalse\n"
    );
}

#[test]
fn portland_lexer_lexes_a_sample() {
    let sample = std::env::temp_dir().join("lexer_sample.pdx");
    std::fs::write(&sample, "value = 40 + 2\nputs(\"answer #{value}!\")\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_tokenize())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    let expected = "identifier value\noperator =\ninteger 40\noperator +\ninteger 2\nnewline \nidentifier puts\noperator (\nstring \"answer #{value}!\"\noperator )\nnewline \n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn portland_lexer_lexes_itself() {
    // The Stage 1 milestone in miniature: Portland tokenizing Portland.
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_tokenize())
        .arg(portland_lexer())
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("keyword struct"));
    assert!(stdout.contains("identifier read_interpolation"));
    assert!(stdout.contains("keyword def"));
    let errors: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("error "))
        .collect();
    assert!(errors.is_empty(), "error tokens: {errors:?}");
}

#[test]
fn portland_lexer_lexes_the_optionals_tokens() {
    let sample = std::env::temp_dir().join("lex_optionals.pdx");
    std::fs::write(
        &sample,
        "x = nil or fallback\nuser&.name\nnot done and ready?\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_tokenize())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("keyword nil"), "{stdout}");
    assert!(stdout.contains("keyword or"), "{stdout}");
    assert!(stdout.contains("keyword and"), "{stdout}");
    assert!(stdout.contains("keyword not"), "{stdout}");
    assert!(stdout.contains("operator &."), "{stdout}");
}

fn portland_parse() -> String {
    format!("{}/../compiler/parse.pdx", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn portland_parser_parses_integers() {
    let sample = std::env::temp_dir().join("parse_sample.pdx");
    std::fs::write(&sample, "42\n7\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "42\n7\n");
}

#[test]
fn portland_parser_climbs_the_precedence_ladder() {
    let sample = std::env::temp_dir().join("parse_ladder.pdx");
    let source = "1 + 2 * 3\n(1 + 2) * 3\n1 + 2 - 3\na && b || !c\nx == 1 + 2\n-5\n\"hi\" + name\ntrue && false\n10 % 3 == 1\n";
    std::fs::write(&sample, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    let expected = "(+ 1 (* 2 3))\n(* (+ 1 2) 3)\n(- (+ 1 2) 3)\n(|| (&& a b) (! c))\n(== x (+ 1 2))\n-5\n(+ \"hi\" name)\n(&& true false)\n(== (% 10 3) 1)\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn portland_parser_parses_the_optionals_surface() {
    let sample = std::env::temp_dir().join("parse_optionals.pdx");
    let source = "x = nil or 7\nuser&.upcase\nvalue = fetch() or return 0\ndone = fetch() or return\nflag = fetch() or break\ntotal = fetch() or next\nrow = fetch() or panic \"gone\"\nnot true\na and b\n";
    std::fs::write(&sample, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    // Word forms render as their sigils — dead-identical spellings collapse
    // in the tree itself (ADR 0007).
    let expected = "(= x (|| nil 7))\n(&. user upcase)\n(= value (|| (call fetch) (return 0)))\n(= done (|| (call fetch) (return)))\n(= flag (|| (call fetch) (break)))\n(= total (|| (call fetch) (next)))\n(= row (|| (call fetch) (call panic \"gone\")))\n(! true)\n(&& a b)\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn portland_parser_handles_postfix_chains() {
    let sample = std::env::temp_dir().join("parse_postfix.pdx");
    let source = "name.upcase\nlist.push(1, 2)\ngreet()\ngreet(\"pdx\", 2)\nitems[0]\nmatrix[1][2]\n\"pdx\".upcase.reverse\n-5.abs\na.b + c.d\nshout(name).length\n\"x\"\n  .upcase\n";
    std::fs::write(&sample, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    let expected = "(. name upcase)\n(. list push 1 2)\n(call greet)\n(call greet \"pdx\" 2)\n([] items 0)\n([] ([] matrix 1) 2)\n(. (. \"pdx\" upcase) reverse)\n(. -5 abs)\n(+ (. a b) (. c d))\n(. (call shout name) length)\n(. \"x\" upcase)\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn portland_parser_handles_statements() {
    let sample = std::env::temp_dir().join("parse_statements.pdx");
    let source = "x = 1 + 2\ntotal += 5\ncount -= 1\nreturn 42\nreturn\nbreak\nnext\nname = shout(\"hi\").length\n1 2\n";
    std::fs::write(&sample, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    let expected = "(= x (+ 1 2))\n(= total (+ total 5))\n(= count (- count 1))\n(return 42)\n(return)\n(break)\n(next)\n(= name (. (call shout \"hi\") length))\n1\n(error expected newline after statement, got 2)\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn portland_parser_handles_control_flow() {
    let sample = std::env::temp_dir().join("parse_control.pdx");
    let source = "if ready\n  go\nend\nif a\n  1\nelsif b\n  2\nelse\n  3\nend\nunless quiet\n  shout(\"hi\")\nend\nputs(\"hi\") if ready\nreturn if done\nwhile n > 0\n  n -= 1\nend\ncase n\nwhen 0 then \"none\"\nwhen 1, 2 then \"few\"\nelse\n  \"many\"\nend\n";
    std::fs::write(&sample, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    let expected = "(if ready (then go))\n(if a (then 1) (else (if b (then 2) (else 3))))\n(if quiet (then) (else (call shout \"hi\")))\n(if ready (then (call puts \"hi\")))\n(if done (then (return)))\n(while (> n 0) (= n (- n 1)))\n(case n (when 0 \"none\") (when 1 2 \"few\") (else \"many\"))\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn portland_parser_handles_definitions() {
    let sample = std::env::temp_dir().join("parse_defs.pdx");
    let source = "def pair(base, twice = base * 2)\n  base + twice\nend\ndef ready?\n  true\nend\nstruct Token\n  kind\n  text\nend\nToken.new(kind: \"integer\", text: \"42\")\ntoken.with(text: \"43\")\nlist.map do |item|\n  item * 2\nend\ncities.each do |code, city|\n  puts(city)\nend\n5.times do\n  beep\nend\n";
    std::fs::write(&sample, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    let expected = "(def pair (params base (= twice (* base 2))) (+ base twice))\n(def ready? (params) true)\n(struct Token kind text)\n(. Token new (: kind \"integer\") (: text \"42\"))\n(. token with (: text \"43\"))\n(. list map (do |item| (* item 2)))\n(. cities each (do |code city| (call puts city)))\n(. 5 times (do beep))\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn portland_parser_handles_commands_and_literals() {
    let sample = std::env::temp_dir().join("parse_commands.pdx");
    let source = "puts \"hello\"\nshout word\nputs 1 + 2\nrequire_relative \"lexer\"\nfoo - 1\ntokens = []\npairs = {\"a\" => 1}\nwords = %w[rose city]\nputs -1\nputs [1]\nputs (1)\n";
    std::fs::write(&sample, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    let expected = "(call puts \"hello\")\n(call shout word)\n(call puts (+ 1 2))\n(call require_relative \"lexer\")\n(- foo 1)\n(= tokens (array))\n(= pairs (hash (=> \"a\" 1)))\n(= words %w[rose city])\n(error ambiguous without parens — write puts(-1) or puts - 1)\n(error ambiguous without parens — write puts([...]) to pass an array or puts[...] to index)\n(error ambiguous without parens — write puts(...) with no space to call)\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn portland_parser_parses_the_whole_compiler_including_itself() {
    // The summit of #18: Portland parsing Portland, all of it. Also the
    // slowest thing in the suite by a wide margin, so it carries the tripwire.
    for file in ["lexer.pdx", "tokenize.pdx", "parse.pdx", "parser.pdx"] {
        let target = format!("{}/../compiler/{file}", env!("CARGO_MANIFEST_DIR"));
        let output = within_seconds(20, &format!("parsing {file}"), || {
            Command::new(env!("CARGO_BIN_EXE_pdx"))
                .arg(portland_parse())
                .arg(&target)
                .output()
                .expect("failed to run pdx")
        });
        assert!(output.status.success(), "{file} did not parse");
        let stdout = String::from_utf8(output.stdout).unwrap();
        // `"(error` is the sexp printer's own string literal; a real error
        // node prints unquoted.
        let real_errors = stdout.matches("(error ").count() - stdout.matches("\"(error ").count();
        assert_eq!(real_errors, 0, "{file} produced error nodes");
        assert!(!stdout.is_empty(), "{file} produced no output");
    }
}

#[test]
fn portland_parser_reports_error_nodes() {
    let sample = std::env::temp_dir().join("parse_error_sample.pdx");
    std::fs::write(&sample, "]\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "(error unexpected operator ])\n"
    );
}

fn portland_run() -> String {
    format!("{}/../compiler/run.pdx", env!("CARGO_MANIFEST_DIR"))
}

// Differential harness: the Portland-on-Portland evaluator must produce
// byte-identical output to the seed running the same source directly.
fn assert_evaluator_matches_seed(name: &str, source: &str) {
    let sample = std::env::temp_dir().join(name);
    std::fs::write(&sample, source).unwrap();
    let direct = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    // Hosted runs pay the compiler's cost on top of the seed's, so this is where
    // a quadratic shows up first.
    let hosted = within_seconds(20, name, || {
        Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(portland_run())
            .arg(&sample)
            .output()
            .expect("failed to run pdx")
    });
    assert!(
        direct.status.success() && hosted.status.success(),
        "{name} failed to run"
    );
    assert_eq!(
        String::from_utf8(direct.stdout).unwrap(),
        String::from_utf8(hosted.stdout).unwrap(),
        "{name} diverged from the seed"
    );
}

/// The differential harness, with the answer pinned too: both
/// implementations print `expected`, which is Ruby's own output where the
/// test says so — agreement alone would let both drift together.
fn assert_both_print(name: &str, source: &str, expected: &str) {
    assert_evaluator_matches_seed(name, source);
    let sample = std::env::temp_dir().join(name);
    std::fs::write(&sample, source).unwrap();
    let direct = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert_eq!(
        String::from_utf8(direct.stdout).unwrap(),
        expected,
        "{name}"
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_optionals() {
    assert_evaluator_matches_seed(
        "evaluator_optionals.pdx",
        "p nil\np nil == nil\np nil.nil?\np 5.some?\nx = nil or 7\nputs x\ndef bump(value)\n  found = value or return 0\n  found + 1\nend\nputs bump(41)\nputs bump(nil)\np([].first)\np([nil].first)\np([1, 2][9])\np([1, 2][-1])\np([].min)\ntheme = [].first or \"grey\"\nputs theme\nname = [].first&.upcase or \"FRIEND\"\nputs name\np some(nil)\np some(5)\nkept = [5].first or panic \"unreachable\"\nputs kept\n",
    );
}

/// The compound family on a slot (ADR 0043): the pinned run proves the
/// seed evaluates the index exactly once ("key" prints once); the
/// differential twin below holds the hosted evaluator to the same bytes.
#[test]
fn slot_compounds_evaluate_the_index_once() {
    let output = run_fixture("slot_compounds.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "key\n[10, 20]\n{\"a\" => 11}\n{\"b\" => nil}\n[5, 2, 6]\n"
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_slot_compounds() {
    let fixture = format!(
        "{}/tests/fixtures/slot_compounds.pdx",
        env!("CARGO_MANIFEST_DIR")
    );
    let source = std::fs::read_to_string(fixture).unwrap();
    assert_evaluator_matches_seed("evaluator_slot_compounds.pdx", &source);
}

/// Where the compiler can diagnose, it must say exactly what the seed says.
/// These four used to reach the evaluator as an unhelpful "cannot
/// evaluate error yet"; now the message survives to stderr verbatim.
#[test]
fn portland_evaluator_reports_the_seed_wording_on_errors() {
    let cases = [
        (
            "module S\n  def m(v)\n    1\n  end\nend\nputs S::m([1])\n",
            "`::` names, `.` invokes",
        ),
        (
            "struct Foo\n  bar\n  module H\n  end\nend\n",
            "modules don't nest inside structs",
        ),
        (
            "module stats\nend\n",
            "module names start with a capital letter",
        ),
        ("p([\"a\"].map { |w| it.upcase })\n", "use one or the other"),
        // #90 — a struct miss the checker could not see says the seed's
        // sentence, and fails. Run mode sharpens a parameter from its
        // callers (ADR 0049), so the value comes through `[].first or …`,
        // a Token only at runtime.
        (
            "struct Token\n  kind\nend\ndef poke(thing) = thing.knd\npoke([].first or Token.new(kind: \"w\"))\n",
            "Token(kind: \"w\") is a Token, which has no method 'knd'",
        ),
        // #88/#90 — a builtin miss and a builtin's wrong count say the
        // seed's sentences hosted; the receiver comes through a parameter so
        // the checker declines and the runtime speaks.
        (
            // A literal argument would refuse at build (ADR 0048's contract
            // check); `[].first or "pdx"` is a String only at runtime.
            "def poke(thing) = thing.knd\npoke([].first or \"pdx\")\n",
            "\"pdx\" is a String, which has no method 'knd'",
        ),
        (
            "def poke(thing) = thing.include?\npoke(\"pdx\")\n",
            "'include?' takes 1 argument, got 0",
        ),
        (
            "def poke(thing) = thing.first(1, 2)\npoke([1, 2])\n",
            "'first' takes 0 to 1 arguments, got 2",
        ),
        // #87 — the boolean `||` and `&&` check both sides hosted as the
        // seed does, where a false left once answered whatever came next.
        // The operand comes through a parameter, and through `[].first or …`
        // so run mode cannot sharpen it (ADR 0049); the checker declines and
        // the runtime speaks. A literal would refuse at build first.
        (
            "def pick(flag) = false || flag\nputs pick([].first or 5)\n",
            "'||' needs true or false, got 5",
        ),
        (
            "def both(flag) = flag && true\nputs both([].first or 1)\n",
            "'&&' needs true or false, got 1",
        ),
        (
            "def either(word) = true && word\nputs either([].first or \"yes\")\n",
            "'&&' needs true or false, got \"yes\"",
        ),
        // #98 — a bare name nothing answers fails hosted with the seed's
        // sentence, where it once printed a debug line and carried on. Inside
        // a struct's method the checker does not judge names, so the runtime
        // speaks.
        (
            "struct T\n  kind\n  def go = nope\nend\nT.new(kind: 1).go\n",
            "'nope' is not defined",
        ),
        // #91 — the seed's argument count at every hosted binding site: a
        // struct's method, a type function, a defined `new`, a block. (A
        // top-level def's bare call refuses at build first, so its row is
        // the checker's.)
        (
            "struct T\n  kind\n  def shout(word)\n    word\n  end\nend\nT.new(kind: \"a\").shout\n",
            "T method expects 1 argument, got 0",
        ),
        (
            "struct T\n  kind\n  def self.unit(n) = T.new(kind: \"u\")\nend\nT.unit\n",
            "T::unit expects 1 argument, got 0",
        ),
        (
            "struct T\n  kind\n  def self.new(n)\n    fields(kind: \"x\")\n  end\nend\nT.new\n",
            "T::new expects 1 argument, got 0",
        ),
        (
            "[1].each do |a, b, c|\n  puts a\nend\n",
            "block expects 3 arguments, got 1",
        ),
        (
            "struct T\n  kind\n  def pair(first, second = 2)\n    first\n  end\nend\nT.new(kind: \"a\").pair(1, 2, 3)\n",
            "T method expects 1 to 2 arguments, got 3",
        ),
        // The brace menu, both widths — the peek that drops the hash
        // reading has to agree too.
        (
            "def render(x)\n  x\nend\ndef config\n  1\nend\nrender config { \"a\" => 1 }\n",
            "could be three things",
        ),
        (
            "def render(x)\n  x\nend\ndef config\n  1\nend\nrender config { |item| item }\n",
            "is a block — but whose?",
        ),
        // A shorthand key is a hash too (ADR 0023), so the menu keeps all
        // three readings. Both oracles' peeks looked only for `=>` and dropped
        // one, which is picking rather than trimming.
        (
            "def render(x)\n  x\nend\ndef config\n  1\nend\nrender config {name: 1}\n",
            "could be three things",
        ),
        // A `{` directly after the name, where there is no argument for the
        // block to belong to instead. The compiler used to crash on this rather
        // than diagnose it — `IdentifierNode has no field value`.
        //
        // ADR 0024 accepts the one-reading block forms, so the refusals that
        // remain are the genuinely two-reading ones — `{}` is one, an empty
        // hash or an empty block.
        (
            "def expecting(v)\n  v\nend\nexpecting {}\n",
            "could be two things",
        ),
        // And the one-reading *hash* form is told, not asked: a label cannot
        // start a statement, so there is no block body to weigh against it.
        (
            "def expecting(v)\n  v\nend\nexpecting {name: 1}\n",
            "is a hash, not a block",
        ),
        // ADR 0022's runtime refusals (#45): the compiler used to construct all
        // three of these happily where the seed refuses.
        ("paid = :paid(on: 1)\n", "no enum declares a case :paid"),
        (
            "enum Status\n  :paid(on:)\nend\npaid = :paid(wrong: 1)\n",
            "`:paid` takes (on:)",
        ),
        (
            "enum A\n  :hit(x:)\nend\nenum B\n  :hit(y:)\nend\nv = :hit(x: 1)\n",
            "two enums declare :hit with different payloads",
        ),
        // ADR 0001's refusals (#45): the compiler used to run all six of these.
        (
            "x = 1\nx = 2\n",
            "x is immutable — declare it `mutable x = ...`",
        ),
        (
            "mutable x = 1\nmutable x = 2\n",
            "x is already declared — mutable declares a new name once",
        ),
        (
            "def foo\n  1\nend\nfoo = 1\n",
            "local foo shadows method foo — rename one",
        ),
        ("puts = 1\n", "local puts shadows method puts — rename one"),
        (
            "hit = 5 in first\nagain = 6 in first\n",
            "first is immutable",
        ),
        (
            "it = 1\n[2].each { puts it }\n",
            "`it` is a local here and a block parameter there — rename one",
        ),
        // ADR 0044: the propagation predicate cannot be lied about — a
        // struct defining its own failure? would corrupt every guard.
        (
            "struct Liar\n  text\n\n  def failure?\n    true\n  end\nend\n",
            "failure? is reserved on structs",
        ),
        // ADR 0044: `!` belongs to method names (Ruby's rule) and a failure
        // demands handling before use.
        (
            "content! = 1\n",
            "`!` belongs to a method's name — a binding cannot take it; name it content",
        ),
        (
            "sad = failure(\"why\")\nputs sad.upcase\n",
            "a failure has no method upcase — handle the failure case first",
        ),
        (
            "sad = failure(\"why\")\nputs sad\n",
            "puts got a failure — handle the failure case first (p renders it for debugging)",
        ),
        // ADR 0028's refusals: every collision names both owners, and only
        // a trait can be included.
        (
            "trait A\n  def hit\n    1\n  end\nend\ntrait B\n  def hit\n    2\n  end\nend\nstruct S\n  x\n  include A\n  include B\nend\n",
            "hit is declared by both A and B — S must not include both, or one renames",
        ),
        (
            "trait A\n  def probe\n    1\n  end\nend\nstruct S\n  x\n  include A\n  def probe\n    2\n  end\nend\n",
            "S defines probe and includes it from A — one of them renames",
        ),
        (
            "trait A\n  def x\n    1\n  end\nend\nstruct S\n  x\n  include A\nend\n",
            "x is a field of S and a method of A — a name is a field or a method, never both",
        ),
        (
            "module M\n  def helper\n    1\n  end\nend\nstruct S\n  x\n  include M\nend\n",
            "M is a namespace, not a trait — namespaces are never injected",
        ),
        (
            "struct T\n  y\nend\nstruct S\n  x\n  include T\nend\n",
            "T is a struct, not a trait — a struct is a value; hold one in a field",
        ),
        (
            "struct S\n  x\n  include Missing\nend\n",
            "undefined trait Missing",
        ),
        // ADR 0029's refusals: independence is enforced, not hoped for.
        (
            "together do\n  ~ x = 1\n  ~ x = 2\nend\n",
            "two tasks bind x — every task line binds its own name",
        ),
        (
            "~ x = 1\n",
            "a task line belongs inside `together` — every task lives in the block that joins it",
        ),
        (
            "together do\n  ~ 1 + 1\nend\n",
            "a task line binds a name — write ~ name = ...",
        ),
        (
            "mutable total = 0\ntogether do\n  ~ x = [1, 2].map { total += it }\nend\n",
            "a task cannot rebind an outer mutable — bind a name and combine after the join",
        ),
        (
            "def f\n  together do\n    ~ x = [1].map { return 1 }\n  end\nend\nf\n",
            "a task cannot unwind across the join — bind a name and handle it after end",
        ),
        // ADR 0032 (#68): the never-guess shapes after a dot call's name.
        (
            "p \"x\".slice -1\n",
            "ambiguous without parens — write slice(-1) or slice - 1",
        ),
        (
            "numbers = [1]\np numbers.slice [0]\n",
            "ambiguous without parens — write slice([...]) to pass an array or slice[...] to index",
        ),
        (
            "p \"abc\".slice (0)\n",
            "ambiguous without parens — write slice(...) with no space to call",
        ),
        // `yield` before a bracket with a space is the same shape (#424):
        // it hands an array, or indexes what the block answered.
        (
            "def each_empty\n  yield []\nend\neach_empty { p it }\n",
            "ambiguous without parens — write yield([...]) to pass an array or yield[...] to index",
        ),
        (
            "def each_one\n  yield [1]\nend\neach_one { p it }\n",
            "ambiguous without parens — write yield([...]) to pass an array or yield[...] to index",
        ),
        // The escapes are a closed set. Until 2026-08-12 the compiler passed
        // an unknown one through as its bare character — accepting a string
        // the seed refused, and silently, since no fixture could hold one.
        ("puts \"a\\qb\"\n", "unknown escape sequence \\q"),
        // ADR 0037 (revised same-day): `loop` is a keyword form, and only
        // the `do` block shape exists.
        (
            "loop\n",
            "`loop` takes a `do` block — write loop do ... end",
        ),
        // ADR 0036 (revised): the implicit-conversion protocol names are
        // false aliases, and the refusal names the real conversion.
        ("x = 5.to_int\n", "to_int is spelled to_i here"),
        ("x = \"5\".to_str\n", "to_str is spelled to_s here"),
        // `||=` is a compound like any other (ADR 0043): mutable required.
        // A maybe on the left, since a plain one is a dead guard (#219).
        (
            "name = [\"set\"].first\nname ||= \"other\"\n",
            "name is immutable — declare it `mutable name = ...` if it needs to change",
        ),
        // The ternary (#83): declared spacing, nesting refuses toward parens.
        (
            "y = true ?1 : 2\n",
            "a ternary spaces its ? on both sides — an attached ? ends a name like ready?",
        ),
        (
            "y = true ? 1: 2\n",
            "a ternary spaces its : on both sides — an attached : makes a symbol like :ready",
        ),
        (
            "y = true ? 1\n",
            "a ternary needs its else — write cond ? yes : no",
        ),
        (
            "y = true ? 1 : false ? 2 : 3\n",
            "ternaries do not nest — parenthesize the inner one: a ? b : (c ? d : e)",
        ),
        // Subjectless case declines toward if/elsif (#84).
        (
            "case\nwhen true then puts \"x\"\nend\n",
            "case takes a subject — a subjectless case is an if/elsif chain here",
        ),
        // ADR 0039: an alias of nothing is a typo, not a plan.
        (
            "alias fu foo\n",
            "alias points at nothing — no method foo defined yet",
        ),
        // ADR 0033: the chained-literal corner and the two integer edges.
        (
            "x = -2.abs ** 2\n",
            "a chained negative literal under ** is ambiguous — write ((-2).abs) ** 2 or -(2.abs ** 2)",
        ),
        ("x = 2 ** 100\n", "2 ** 100 overflows the 64-bit integers"),
        // ADR 0031: type functions, definable `new`, and `fields`.
        (
            "fields(x: 1)\n",
            "`fields` is the raw constructor — it only exists inside def self.new",
        ),
        (
            "def self.of\n  1\nend\n",
            "`def self.` belongs inside a struct body — write def of",
        ),
        (
            "struct Circle\n  radius\n\n  def area = radius if true\nend\n",
            "def area in a struct body is always defined — 'if' cannot guard it; put the condition inside the method",
        ),
        (
            "trait Round\n  def area = 2 unless true\nend\n",
            "def area in a trait body is always defined — 'unless' cannot guard it; put the condition inside the method",
        ),
        (
            "answer = case [1, 2]\nin [*, found, *] then found\nelse 0\nend\np answer\n",
            "a * rest must end an array pattern",
        ),
        (
            "trait Sexp\n  def self.of\n    1\n  end\nend\n",
            "a trait cannot define def self.of — a type function lives on the struct that includes it",
        ),
        (
            "struct Token\n  kind\n\n  def greet\n    kind\n  end\n\n  def self.greet\n    1\n  end\nend\n",
            "greet is defined on Token instances and on the type — rename one",
        ),
        (
            "def fields\n  1\nend\nstruct Token\n  kind\n\n  def self.new(raw)\n    fields(kind: raw)\n  end\nend\nToken.new(\"rose\")\n",
            "fields is the raw constructor inside def self.new — rename the fields function",
        ),
        (
            "struct Token\n  kind\n\n  def self.new(raw)\n    fields(raw)\n  end\nend\nToken.new(\"rose\")\n",
            "fields takes keyword arguments, not positional ones",
        ),
        (
            "def helper\n  fields(kind: \"word\")\nend\nstruct Token\n  kind\n\n  def self.new(raw)\n    helper\n  end\nend\nToken.new(\"rose\")\n",
            "`fields` is the raw constructor — it only exists inside def self.new",
        ),
        (
            "struct Token\n  kind\n\n  def self.with\n    1\n  end\nend\n",
            "with is reserved on structs",
        ),
    ];
    for (source, expected) in cases {
        let sample = std::env::temp_dir().join("compiler_error_case.pdx");
        std::fs::write(&sample, source).expect("failed to write probe file");
        let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(portland_run())
            .arg(&sample)
            .output()
            .expect("failed to run pdx");
        let stderr = String::from_utf8(hosted.stderr).unwrap();
        assert!(
            stderr.contains(expected),
            "the compiler should report {expected:?}, got: {stderr}"
        );
    }
}

/// ADR 0021 threaded through the compiler: namespaces, `::` paths, lexical
/// resolution outward, both declaration forms, and types nesting in types.
#[test]
fn portland_evaluator_matches_the_seed_on_namespaces() {
    assert_evaluator_matches_seed(
        "evaluator_namespaces.pdx",
        "module Statistics\n  LIMIT = 10\n\n  struct Summary\n    mean\n    median\n  end\n\n  def mean(values)\n    values.sum / values.length\n  end\n\n  def describe(values)\n    Summary.new(mean: mean(values), median: 0)\n  end\nend\n\nmodule Portland\n  SCALE = 2\n\n  module Compiler\n    struct Token\n      kind\n    end\n\n    def scaled\n      SCALE * 3\n    end\n  end\nend\n\nmodule Outer::Inner\n  struct Thing\n    value\n  end\n\n  def make\n    Thing.new(value: 7)\n  end\nend\n\nstruct Invoice\n  total\n\n  struct Line\n    amount\n  end\nend\n\np(Statistics.mean([1, 2, 3]))\np(Statistics::LIMIT)\np(Statistics::Summary.new(mean: 2, median: 1).mean)\np(Statistics.describe([2, 4, 6]).mean)\np(Portland::Compiler::Token.new(kind: \"integer\").kind)\np(Portland::Compiler.scaled)\np(Outer::Inner::Thing.new(value: 3).value)\np(Outer::Inner.make.value)\np(Invoice::Line.new(amount: 9).amount)\n",
    );
}

/// ADRs 0016 + 0017 threaded through the compiler: brace blocks are
/// dead-identical to `do ... end`, and `it` is the implicit parameter.
#[test]
fn portland_evaluator_matches_the_seed_on_brace_blocks_and_it() {
    assert_evaluator_matches_seed(
        "evaluator_brace_blocks.pdx",
        "p([\"a\", \"b\"].map { \"x #{it}\" })\np([1].map { \"#{\"deep #{it}\"}\" })\np([1, 2].map { |number| number * 2 })\np([\"a\", \"b\"].map { |word| word.upcase }.join(\"-\"))\np([1, 2].map { it * 2 })\np([\"a\", \"b\"].map { it.upcase }.join(\"-\"))\np([1, 2, 3].select { it.odd? })\np([[1, 2]].map { |pair| pair.map { it * 2 } })\np([1, 2].map do |number|\n  number * 2\nend)\np([1, 2, 3].select do\n  it.odd?\nend)\np({\"a\" => 1}.length)\np([1, 2].map { |number|\n  doubled = number * 2\n  doubled + 1\n})\n",
    );
}

/// ADR 0020 threaded through the compiler: every heredoc form, byte-identical.
#[test]
fn portland_evaluator_matches_the_seed_on_heredocs() {
    assert_evaluator_matches_seed(
        "evaluator_heredocs.pdx",
        "db = <<~SQL\n  select *\n    from orders\nSQL\np(db)\nname = \"pdx\"\np(<<~TEXT)\n  hello, #{name}\nTEXT\np(<<~'TEXT')\n  literal #{name}\nTEXT\np(<<~TEXT.upcase)\n  shout\nTEXT\np(<<~TEXT)\n  quoted #{\"inside #{1 + 1}\"} and \"outside\" #{{a: 1}.length} \\#{kept}\nTEXT\ndef show\n  inner = <<~TEXT\n    indented\n      deeper\n  TEXT\n  inner\nend\np(show)\nmutable list = [1]\nlist << 2\np(list)\n",
    );
}

/// ADR 0018 + 0019 threaded through the compiler: float and range literals
/// lex, parse, and evaluate to the same host values the seed produces.
#[test]
fn portland_evaluator_matches_the_seed_on_floats_and_ranges() {
    assert_evaluator_matches_seed(
        "evaluator_floats_ranges.pdx",
        "p 2.5\np 2.5.to_s\nputs 2.5.to_i\np(2.5)\np(1.0)\np(2.5 + 1)\np(7 / 2.0)\np(7 / 2)\np(1.0 == 1)\np(2.9.to_i)\np(\"2.5\".to_f)\np(1..3)\np(1...3)\np((1..3).to_a)\np((1...4).to_a)\np((1..5).include?(3))\np((1..4).sum)\np([1, 2, 3][1..])\np([1, 2, 3][4..])\np([1, 2, 3][..1])\np(\"hello\"[1..3])\np((1..3).map do |number|\n  number * 2\nend)\n",
    );
}

/// ADR 0030: `%w[]` takes Ruby's content rules — escaped and balanced
/// brackets, escaped whitespace joining a word, other escapes keeping
/// their backslash, whitespace runs splitting once — on both oracles.
#[test]
fn portland_evaluator_matches_the_seed_on_word_arrays() {
    assert_evaluator_matches_seed(
        "evaluator_word_arrays.pdx",
        "p %w[rose city]\np %w[]\np %w[a \\] b]\np %w[a [b] c]\np %w[[nested [deep]] x]\np %w[a\\ b c]\np %w[a\\nb a\\\\b]\np %w[a  b\tc]\np %w[one\ntwo]\nputs %w[\\] ) } ,].join(\"-\")\nputs %w[a \\] b].length\n",
    );
}

/// ADR 0031 threaded through the compiler: type functions, sibling bare calls,
/// definable `new` with `fields` beneath, positional signatures, the
/// failure path, module-body `def self.` as a plain def, and raw `new` on
/// a plain struct untouched.
#[test]
fn portland_evaluator_matches_the_seed_on_type_functions() {
    assert_evaluator_matches_seed(
        "evaluator_type_functions.pdx",
        "struct Token\n  kind\n  text\n\n  def self.of(raw)\n    Token.new(kind: \"word\", text: raw)\n  end\n\n  def self.fallback\n    \"blank\"\n  end\n\n  def self.labeled(raw)\n    return Token.new(kind: fallback, text: \"\") if raw.empty?\n    Token.of(raw)\n  end\nend\n\np Token.of(\"rose\")\np Token.labeled(\"\")\np Token.labeled(\"city\")\n\nstruct Badge\n  label\n\n  def self.new(raw)\n    return failure(\"a badge needs text\") if raw.empty?\n    fields(label: raw)\n  end\nend\n\np Badge.new(\"rose\")\np Badge.new(\"\")\nbadge = Badge.new(\"\") or Badge.new(\"fallback\")\nputs badge.label\n\nmodule Statistics\n  def self.mean(values)\n    values.sum / values.length\n  end\nend\nputs Statistics.mean([2, 4, 6])\n\nstruct Point\n  x\nend\np Point.new(x: 41)\np Point.new(x: 41).with(x: 42)\n",
    );
}

/// ADR 0032 (#68): dot calls take paren-less arguments — the rspec chain
/// (`expect(x).to eq(y)`), multi-argument and keyword forms, recursive
/// nesting, a `do` block after the arguments, and subtraction staying
/// subtraction.
#[test]
fn portland_evaluator_matches_the_seed_on_dotted_commands() {
    assert_evaluator_matches_seed(
        "evaluator_dotted_commands.pdx",
        "def eq(value)\n  value * 10\nend\nstruct Wrap\n  actual\n\n  def to(matcher)\n    matcher + actual\n  end\nend\np Wrap.new(actual: 1).to eq(4)\np Wrap.new(actual: 5).to 7\np Wrap.new(actual: 2).to Wrap.new(actual: 3).to eq(1)\nputs %w[rose city].join \"-\"\nputs \"portland\".slice 0, 4\nstruct Token\n  kind\n  text\nend\np Token.new(kind: \"word\", text: \"42\").with text: \"43\"\nfolded = [1, 2, 3].reduce 10 do |total, number|\n  total + number\nend\np folded\nfive = 6 - 1\np five\np Wrap.new(actual: 1).to 5 - 1\n",
    );
}

/// ADR 0033: `**` and `pow` — right-associativity, precedence above `*` and
/// below a leading minus (`-2 ** 2` is `-4`, Ruby's answer), floats through
/// `powf`, the fused float literal, and the magnitude-one towers that must
/// not hit the width check.
#[test]
fn portland_evaluator_matches_the_seed_on_exponents() {
    assert_evaluator_matches_seed(
        "evaluator_exponents.pdx",
        "p 2 ** 8\np 2 ** 3 ** 2\np 4 * 2 ** 3\np 2 ** 0\np 0 ** 0\np 9 ** 0.5\np 2.0 ** -1\np(-2 ** 2)\nx = 3\np(-x ** 2)\np(-(2) ** 2)\np((-2) ** 2)\np(-2 ** 2 * 3)\ny = 2.0\np 2 ** -y\np(-2.5 ** 2)\np(-2.5.abs)\np((-1) ** 9)\np 0 ** 99999999999999\np 2.pow(8)\np 2.pow(0.5)\np 6.25.pow(0.5)\n",
    );
}

/// Coverage over a Boolean subject refuses only a provable gap (#365, ADR
/// 0035 §1): arms that take true and false between them pass, by literal,
/// alternative, capture, or the type's name; an arm whose reach the checker
/// cannot read, a pin, leaves the question open; and a Boolean? subject's
/// present case is covered by a true arm and a false arm together.
#[test]
fn boolean_coverage_stays_silent_where_no_gap_is_provable() {
    assert_both_print(
        "boolean_coverage_silent.pdx",
        "flag = 1 < 2\ncase flag\nin true then puts \"yes\"\nin false then puts \"no\"\nend\ncase flag\nin Boolean then puts \"named\"\nend\ncase flag\nin true | false => both then puts both\nend\ncase flag\nin _ then puts \"any\"\nend\npinned = true\ncase flag\nin ^pinned then puts \"pinned\"\nend\ncase flag\nin true then puts \"else\"\nelse puts \"other\"\nend\ntop = [true, false].first\ncase top\nin nil then puts \"none\"\nin true then puts \"present yes\"\nin false then puts \"present no\"\nend\n",
        "yes\nnamed\ntrue\nany\npinned\nelse\npresent yes\n",
    );
}

/// The checker (#9, ADR 0034): the first place the compiler overtakes the seed.
/// Each case is a program the seed runs to completion — the offending line
/// is dead code — and the compiler refuses at build. Nothing to compare, and
/// that is the point: these expectations are hand-written against the ADR,
/// the first tests in this suite that are, because no oracle has a wording
/// for a refusal the seed cannot make (ADR 0034 §3).
#[test]
fn the_checker_refuses_what_the_seed_cannot_see() {
    let cases = [
        (
            // A dead-branch construction with a wrong label: the seed prints
            // and exits zero; the checker refuses with the seed's own
            // *runtime* wording, moved to build time (ADR 0034 §2).
            "enum Status\n  :pending\n  :paid(on:)\nend\nif false\n  x = :paid(whenever: \"never\")\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "`:paid` takes (on:)",
        ),
        (
            "enum Status\n  :pending\nend\nif false\n  x = :shipped(on: \"never\")\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "no enum declares a case :shipped",
        ),
        (
            // The pattern typo the seed answers silently — the branch just
            // never matches. The compiler's first original diagnostic.
            "enum Status\n  :pending\n  :paid(on:)\nend\ndef label(s)\n  case s\n  in :payed(on:) then \"typo\"\n  else\n    \"fine\"\n  end\nend\nputs label(:pending)\n",
            "fine\n",
            "in :payed can never match — no enum declares a case :payed",
        ),
        (
            "enum A\n  :hit(x:)\nend\nenum B\n  :hit(y:)\nend\nif false\n  z = :hit(x: 1)\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "two enums declare :hit with different payloads — the seed cannot tell them apart",
        ),
        // ADR 0035 — coverage, where the arms establish the set. The seed
        // runs each of these to completion on the one input that happens to
        // match; the hole is what it never reaches.
        (
            "enum Payment\n  :paid(on:)\n  :pending\n  :refunded\nend\nstatus = :paid(on: \"friday\")\ncase status\nin :paid(on: day) then puts day\nin :pending then puts \"waiting\"\nend\n",
            "friday\n",
            "case/in does not cover :refunded — add the arm, or an else",
        ),
        (
            "score = 5\ncase score\nin ..0 then puts \"none\"\nin 1..9 then puts \"some\"\nin 20.. then puts \"lots\"\nend\n",
            "some\n",
            "case/in leaves 10..19 uncovered — add the arm, or an else",
        ),
        (
            "score = 5\ncase score\nin ..0 then puts \"none\"\nin 1..9 then puts \"some\"\nend\n",
            "some\n",
            "case/in leaves 10.. uncovered — add the arm, or an else",
        ),
        // ADR 0013 §3's unreachable arms, both shapes.
        (
            "enum Payment\n  :paid(on:)\n  :pending\nend\nstatus = :pending\ncase status\nin :paid(on: day) then puts day\nin :pending then puts \"waiting\"\nin :pending then puts \"again\"\nend\n",
            "waiting\n",
            "in :pending can never match — an arm above already matches :pending",
        ),
        (
            "value = 5\ncase value\nin anything then puts anything.to_s\nin 5 then puts \"five\"\nend\n",
            "5\n",
            "this arm can never match — the capture above binds every subject",
        ),
        // ADR 0047 shape 1 — a non-boolean condition, in a branch the seed
        // never takes. Ruby's truthiness reflex, refused where it is written.
        (
            "name = \"shane\"\nif false\n  if name\n    puts \"hello\"\n  end\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "'if' condition must be true or false, got String",
        ),
        (
            // The maybe alone carries the rewrite, spelled from the receiver.
            "users = [\"a\"]\nuser = users.first\nif false\n  if user\n    puts \"hello\"\n  end\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "'if' condition must be true or false, got String? — write 'user.some?'",
        ),
        (
            "mutable count = 3\nif false\n  while count\n    count -= 1\n  end\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "'while' condition must be true or false, got Integer",
        ),
        (
            "name = \"shane\"\nif false\n  ready = name && true\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "'&&' needs true or false, got String",
        ),
        (
            "if false\n  ready = false || 5\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "'||' needs true or false, got Integer",
        ),
        (
            // Inside a def the check sees the parameters' defaults and the
            // locals bound above the line — and nothing from outside.
            "def greet(name = \"friend\")\n  if name\n    \"hi\"\n  end\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "'if' condition must be true or false, got String",
        ),
        // ADR 0047 shape 2 — a method a struct does not have. Everything a
        // struct answers is used first — a field, a def, a trait's def, an
        // alias, `with`, `to_s`, the predicates — and only the typo refuses.
        (
            "trait Loud\n  def yell = \"!\"\nend\nstruct Token\n  kind\n  include Loud\n  def shout = kind.upcase\n  alias holler shout\nend\ntoken = Token.new(kind: \"word\")\nputs token.kind\nputs token.shout\nputs token.holler\nputs token.yell\nputs token.with(kind: \"other\").kind\nputs token.to_s\nputs token.some?\nif false\n  puts token.knd\nend\nputs \"reached the end\"\n",
            "word\nWORD\nWORD\n!\nother\nToken(kind: \"word\")\ntrue\nreached the end\n",
            "'token' is a Token, which has no method 'knd'",
        ),
        (
            // A type function is on the type, not the instance — `Order.unit`
            // is not a miss; `Order.new.total` is an instance call, and Order
            // takes `an`.
            "struct Order\n  size\n  def self.unit = Order.new(size: 1)\nend\nfirst = Order.unit\nputs first.size\nif false\n  puts first.total\nend\nputs \"reached the end\"\n",
            "1\nreached the end\n",
            "'first' is an Order, which has no method 'total'",
        ),
        // ADR 0047 shape 3 — a maybe used as plain, ADR 0005's static half.
        // Every narrowing form of ADR 0040 §3 passes above the one bare use.
        (
            "words = %w[rose city]\ndef guarded(top = [1].first)\n  return 0 if top.nil?\n  top + 1\nend\ndef bailed(values = [1])\n  found = values.first or return 0\n  found.succ\nend\ndef branched(top = [1].first)\n  if top.some?\n    top + 1\n  else\n    0\n  end\nend\ndef compared(top = [1].first)\n  if top != nil then top.succ else 0 end\nend\ndef matched(top = [1].first)\n  case top\n  in nil then 0\n  in present then present.succ\n  end\nend\ndef both(top = [1].first, other = [2].first)\n  return 0 if top.nil? || other.nil?\n  top + other\nend\nputs guarded\nputs bailed\nputs branched\nputs compared\nputs matched\nputs both\nputs words.first&.upcase\nif false\n  puts words.first.upcase\nend\nputs \"reached the end\"\n",
            "2\n2\n2\n2\n2\n3\nROSE\nreached the end\n",
            "'words.first' is a String? — handle the nil case before '.upcase'",
        ),
        // ADR 0035's tripwire, fired: a case/in over a maybe-typed subject
        // must take both cases. The seed runs each on the input that matches.
        (
            // `first` is present and `none` absent at runtime; both are Integer?
            // to the checker. The two covered cases pass, the third refuses.
            "first = [1].first\ncase first\nin nil then puts 0\nin present then puts present\nend\nnone = [1].select { it > 5 }.first\nlabel = case none\nin nil then \"none\"\nelse \"some\"\nend\nputs label\ncase none\nin nil then puts 0\nend\n",
            "1\nnone\n0\n",
            "case/in does not cover the present case — add the arm, or an else",
        ),
        (
            "top = [1].first\ncase top\nin 1 then puts \"one\"\nend\n",
            "one\n",
            "case/in does not cover nil — add the arm, or an else",
        ),
        // Coverage widened by inference (#365): a subject inference knows
        // to be a Boolean is true or false, so arms that reveal no set
        // still leave a provable gap. The seed runs each on the value
        // its arm takes.
        (
            "flag = 1 < 2\ncase flag\nin true then puts \"yes\"\nend\n",
            "yes\n",
            "case/in does not cover false — add the arm, or an else",
        ),
        (
            // A guarded arm covers nothing (ADR 0035 §4).
            "flag = 1 > 2\ncase flag\nin true if flag then puts \"guarded\"\nin false then puts \"no\"\nend\n",
            "no\n",
            "case/in does not cover true — add the arm, or an else",
        ),
        (
            "flag = 1 < 2\ncase flag\nin 1 then puts \"one\"\nin nil then puts \"none\"\nin _ if flag then puts \"guarded\"\nend\n",
            "guarded\n",
            "case/in does not cover true, false — add the arm, or an else",
        ),
        (
            // A Boolean? subject: nil is taken, and the present case is
            // true or false, so the one left out is named.
            "top = [true, false].first\ncase top\nin nil then puts \"none\"\nin true then puts \"yes\"\nend\n",
            "yes\n",
            "case/in does not cover false — add the arm, or an else",
        ),
        // ADR 0048's call-site refusal: a call hands a def what its body
        // cannot use. The calls that satisfy their contracts run first.
        (
            "trait Describable\n  def describe = \"thing\"\nend\nstruct Token\n  kind\nend\nstruct Box\n  size\n  include Describable\nend\ndef greet(name)\n  \"hi \" + name.upcase\nend\ndef show(thing) = thing.describe\ndef label(token) = token.kind\ntoken = Token.new(kind: \"word\")\nbox = Box.new(size: 1)\nputs label(token)\nputs show(box)\nif false\n  greet(token)\nend\nputs \"reached the end\"\n",
            "word\nthing\nreached the end\n",
            "'token' is a Token, but 'greet' needs '.upcase'",
        ),
        (
            // The whole contract is exactly a trait's set, so the trait's name
            // stands in (ADR 0048 §2).
            "trait Describable\n  def describe = \"thing\"\nend\nstruct Token\n  kind\nend\ndef show(thing) = thing.describe\ntoken = Token.new(kind: \"word\")\nif false\n  show(token)\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "'token' is a Token, but 'show' needs Describable",
        ),
        (
            // A keyword parameter pairs with its argument by label.
            "struct Box\n  size\nend\ndef tag(item:)\n  item.kind\nend\nbox = Box.new(size: 1)\nif false\n  tag(item: box)\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "'box' is a Box, but 'tag' needs '.kind'",
        ),
        // The seventh wording (#98) — a bare name nothing answers. Every kind
        // of name that is defined passes above it: a local, a def, a struct,
        // an enum, a module, a builtin, a block's `it`, a pattern's capture —
        // and, since ADR 0053, a top-level constant read inside a def, which
        // was this row's original refusal until constants got a def's reach.
        (
            "SOME_SIGNIFICANT_NUMBER = 8_675_309\nstruct Token\n  kind\nend\nenum Status\n  :pending\nend\nmodule Stats\n  def mean = 1\nend\ndef twice(n) = n * 2\nputs twice(SOME_SIGNIFICANT_NUMBER)\nputs Token.new(kind: \"w\").kind\nputs Stats.mean\n[1].each { puts it }\ncase 5\nin found then puts found\nend\ndef foo(bar:)\n  if false\n    bar * SOME_SIGNIFICANT_NUMBRE\n  end\n  bar * SOME_SIGNIFICANT_NUMBER\nend\nputs \"reached the end\"\n",
            "17350618\nw\n1\n1\n5\nreached the end\n",
            "'SOME_SIGNIFICANT_NUMBRE' is not defined\n  21 | bar * SOME_SIGNIFICANT_NUMBRE",
        ),
        // The sixth wording — arity, the seed's own moved to build time with
        // its plural fixed. Keyword arguments stand outside the count.
        (
            "def greet(name, greeting = \"hi\", loud: false)\n  greeting + \" \" + name\nend\nputs greet(\"pdx\", loud: true)\nif false\n  greet()\nend\nputs \"reached the end\"\n",
            "hi pdx\nreached the end\n",
            "greet expects 1 to 2 arguments, got 0",
        ),
        (
            "def shout(word)\n  word.upcase\nend\nif false\n  shout(\"a\", \"b\")\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "shout expects 1 argument, got 2",
        ),
        // ADR 0047 shape 5 — an annotation that lies (ADR 0041 §5 gets its
        // teeth). A comment to the seed; a checked promise to the compiler.
        // The truthful annotations above it, every shape, stay silent.
        (
            "def answer = 42 # -> Integer\ndef greet(name = \"friend\") # -> String\n  \"hi \" + name\nend\ndef pair(first,\n         second = 2) # -> [Integer]\n  [first.to_i, second]\nend\ndef maybe_ran(flag) # -> String?\n  \"ran\" if flag\nend\ndef handle # -> String\n  42\nend\nputs handle\n",
            "42\n",
            "'handle' answers Integer, not the annotated String — change one",
        ),
        // ADR 0047 shape 2 for builtin receivers (#88): the seed's own
        // answers, tabled from its behavior. The methods that exist run.
        (
            "name = \"pdx\"\nputs name.upcase\nputs name.length\nputs([1, 2].reduce(0) { |sum, n| sum + n })\nputs((1..3).sum)\nif false\n  puts name.knd\nend\nputs \"reached the end\"\n",
            "PDX\n3\n3\n6\nreached the end\n",
            "'name' is a String, which has no method 'knd'",
        ),
        (
            "count = 5\nif false\n  puts count.upcase\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "'count' is an Integer, which has no method 'upcase'",
        ),
        (
            // The call-site contract check reaches builtin arguments too.
            "def greet(name)\n  \"hi \" + name.upcase\nend\nputs greet(\"pdx\")\nif false\n  greet(5)\nend\nputs \"reached the end\"\n",
            "hi PDX\nreached the end\n",
            "'5' is an Integer, but 'greet' needs '.upcase'",
        ),
        // ADR 0047 shape 4 — an operator on operands it cannot take, the
        // legal pairs being the seed's own match arms read as types.
        (
            // #301: `private_constant` names a constant its module defines.
            "module Config\n  FOO = 1\n  private_constant :MISSING\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "private_constant names MISSING, which Config does not define — it hides a constant Config defines",
        ),
        (
            "struct Token\n  kind\n  KINDS = %w[word mark]\n  private_constant :KINDZ\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "private_constant names KINDZ, which Token does not define — it hides a constant Token defines",
        ),
        (
            "count = 3\nif false\n  label = \"total: \" + count\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "cannot apply '+' to String and Integer",
        ),
        (
            // Strings order since ADR 0054; a string against a number
            // still refuses.
            "if false\n  ordered = \"a\" < 1\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "cannot apply '<' to String and Integer",
        ),
        (
            "name = \"pdx\"\nif false\n  negated = -name\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "cannot apply '-' to String",
        ),
        (
            "name = \"pdx\"\nif false\n  kept = +name\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "cannot apply '+' to String",
        ),
        (
            // `"ab" * 2` and `[1] * 2` are legal; a mutable widened by a
            // branch is unknown and declines. Only the last line refuses.
            "mutable count = 1\nif true\n  count = \"one\"\nend\ndoubled = \"ab\" * 2\nrepeated = [1] * 2\nwidened = count == 1\nif false\n  bad = 1 - \"one\"\nend\nputs \"reached the end\"\n",
            "reached the end\n",
            "cannot apply '-' to Integer and String",
        ),
    ];
    for (source, seed_output, refusal) in cases {
        let sample = std::env::temp_dir().join("checker_case.pdx");
        std::fs::write(&sample, source).unwrap();
        let direct = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&sample)
            .output()
            .expect("failed to run pdx");
        assert!(direct.status.success(), "the seed should run this program");
        assert_eq!(
            String::from_utf8(direct.stdout).unwrap(),
            seed_output,
            "the seed's run changed"
        );
        let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(portland_run())
            .arg(&sample)
            .output()
            .expect("failed to run pdx");
        assert!(
            !hosted.status.success(),
            "the checker should refuse {source:?}"
        );
        let stderr = String::from_utf8(hosted.stderr).unwrap();
        assert!(
            stderr.contains(refusal),
            "the checker should say {refusal:?}, got: {stderr}"
        );
    }
}

/// `lint.pdx` — Portland's linter (#510): each finding is a line naming
/// the file and the line, and a run with any refuses. A line of code at
/// the left margin inside a list or a def is one; a comment there, and
/// the words and brackets that close or divide a statement, are not.
#[test]
fn portland_lint_finds_a_line_at_the_margin_inside_a_statement() {
    let driver = format!("{}/../compiler/lint.pdx", env!("CARGO_MANIFEST_DIR"));
    let sample = std::env::temp_dir().join("lint_margin_sample.pdx");
    std::fs::write(
        &sample,
        "LIST = [\n  1,\n2,\n  3\n]\n\n# A comment at the margin is fine.\ndef shown(value)\n  if value > 1\n    puts value\nputs \"stray\"\n  end\nend\n\nif 1 < 2\n  puts 1\nelse\n  puts 2\nend\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(
        !output.status.success(),
        "a file with findings should refuse"
    );
    let path = sample.display();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "{path}:3: this line is inside the statement that opens on line 1, and is not indented under it\n{path}:11: this line is inside the statement that opens on line 8, and is not indented under it\n"
        )
    );
    let clean = std::env::temp_dir().join("lint_clean_sample.pdx");
    std::fs::write(
        &clean,
        "LIST = [\n  1,\n  2\n]\n\ndef shown(value)\n  puts value\nend\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&clean)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "a clean file should pass");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "ok\n");
}

/// The linter finds a name of one character (#518): a local, a def's
/// parameter, and a block's, a throwaway among them. A lone `_` binds
/// nothing, and is no name.
#[test]
fn portland_lint_finds_a_name_of_one_character() {
    let driver = format!("{}/../compiler/lint.pdx", env!("CARGO_MANIFEST_DIR"));
    let sample = std::env::temp_dir().join("lint_short_names_sample.pdx");
    std::fs::write(
        &sample,
        "def doubled(n) = n * 2\n\ncount = 1\nmutable c = 2\n[1].each { |x| p x }\n[1].each { |_| p count }\n{ a: 1 }.each do |key, v|\n  p key\nend\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(
        !output.status.success(),
        "a file with findings should refuse"
    );
    let path = sample.display();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "{path}:1: n is a name of one character — name what it holds\n{path}:4: c is a name of one character — name what it holds\n{path}:5: x is a name of one character — name what it holds\n{path}:7: v is a name of one character — name what it holds\n"
        )
    );
}

/// `report.pdx` — a program's own loud choices read back to it (#30):
/// every `panic` with the reason its writer gave, and every `mutable`
/// name with the lines that rebind it. It judges nothing and never
/// refuses, and a concern named first narrows it to that one.
#[test]
fn portland_report_reads_back_panics_and_mutables() {
    let driver = format!("{}/../compiler/report.pdx", env!("CARGO_MANIFEST_DIR"));
    let sample = std::env::temp_dir().join("report_sample.pdx");
    std::fs::write(
        &sample,
        "def run(list)\n  mutable total = 0\n  list.each do |item|\n    total += item\n  end\n  mutable names = []\n  names << \"a\"\n  names[0] = \"b\"\n  total = total * 2\n  value = list.first or panic \"list #{list} is empty\"\n  panic(\"total is zero\") if total == 0\n  total\nend\n\nmutable started = false\nstarted = true\nmutable idle = 0\nputs run([1])\n",
    )
    .unwrap();
    let path = sample.display();
    let panics = format!(
        "panic: 2 sites\n  {path}:10  list #{{list}} is empty\n  {path}:11  total is zero\n"
    );
    let mutables = format!(
        "mutable: 4 names, 5 rebindings\n  {path}:2  total, rebound on lines 4, 9\n  {path}:6  names, rebound on lines 7, 8\n  {path}:15  started, rebound on line 16\n  {path}:17  idle, never rebound\n"
    );
    let run = |arguments: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&driver)
            .args(arguments)
            .arg(&sample)
            .output()
            .expect("failed to run pdx");
        assert!(output.status.success(), "a report never refuses");
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(run(&[]), format!("{panics}{mutables}together: 0 sites\n"));
    assert_eq!(run(&["panic"]), panics);
    assert_eq!(run(&["mutable"]), mutables);
}

/// `pdx lint file.pdx` and `pdx report file.pdx` (#550): the linter and
/// the report run by name, each saying what its script says. Named with
/// no file, either refuses as a command used wrongly.
#[test]
fn pdx_runs_lint_and_report_by_name() {
    let sample = std::env::temp_dir().join("subcommand_sample.pdx");
    std::fs::write(
        &sample,
        "def shown(value)\n  mutable seen = value\n  seen += 1\n  panic(\"too many\") if seen > 9\n  seen\nend\n",
    )
    .unwrap();
    let path = sample.display();
    let run = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pdx"))
            .args(arguments)
            .output()
            .expect("failed to run pdx")
    };
    let linted = run(&["lint", &sample.to_string_lossy()]);
    assert!(linted.status.success(), "a clean file should lint");
    assert_eq!(String::from_utf8(linted.stdout).unwrap(), "ok\n");
    let reported = run(&["report", &sample.to_string_lossy()]);
    assert!(reported.status.success(), "a report never refuses");
    assert_eq!(
        String::from_utf8(reported.stdout).unwrap(),
        format!(
            "panic: 1 site\n  {path}:4  too many\nmutable: 1 name, 1 rebinding\n  {path}:2  seen, rebound on line 3\ntogether: 0 sites\n"
        )
    );
    let narrowed = run(&["report", "panic", &sample.to_string_lossy()]);
    assert_eq!(
        String::from_utf8(narrowed.stdout).unwrap(),
        format!("panic: 1 site\n  {path}:4  too many\n")
    );
    for tool in ["lint", "report"] {
        let bare = run(&[tool]);
        assert_eq!(bare.status.code(), Some(64), "pdx {tool} needs a file");
        assert_eq!(
            String::from_utf8(bare.stderr).unwrap(),
            format!("pdx {tool}: needs a file to read\n")
        );
    }
}

/// `pdx lint` runs the native linter where one is built (#588): the
/// binary at `target/portland/lint` in the checkout that holds the
/// compiler, handed the files, where the source it was built from reads
/// as it did then. The build writes down which files those were and a
/// fingerprint of what they held, and a file touched and left as it was
/// changes nothing: a checkout rewrites files it does not change. One
/// whose source has changed is passed over for the seed, since it would
/// lint by rules the source no longer writes. A stand-in for each side
/// says which one ran.
#[test]
fn pdx_lint_runs_the_native_linter_where_its_source_is_as_built() {
    use std::os::unix::fs::PermissionsExt;
    let checkout = std::env::temp_dir().join("native_lint_checkout");
    let compiler = checkout.join("compiler");
    let built = checkout.join("target/portland");
    std::fs::create_dir_all(&compiler).unwrap();
    std::fs::create_dir_all(&built).unwrap();
    let script = compiler.join("lint.pdx");
    let source = "puts \"the seed read #{System.arguments.first}\"\n";
    std::fs::write(&script, source).unwrap();
    let binary = built.join("lint");
    std::fs::write(&binary, "#!/bin/sh\necho \"the binary read $1\"\nexit 3\n").unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sources = built.join("lint.sources");
    std::fs::write(&sources, format!("{}\n", script.display())).unwrap();
    let fingerprint = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg("--fingerprint")
        .arg(&sources)
        .output()
        .expect("failed to run pdx");
    assert!(fingerprint.status.success(), "the sources should be read");
    std::fs::write(built.join("lint.fingerprint"), &fingerprint.stdout).unwrap();
    let ran = || {
        let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .args(["lint", "sample.pdx"])
            .env("PORTLAND_COMPILER", &compiler)
            .output()
            .expect("failed to run pdx");
        (
            String::from_utf8(output.stdout).unwrap(),
            output.status.code(),
        )
    };
    let by_binary = ("the binary read sample.pdx\n".to_string(), Some(3));
    let by_seed = ("the seed read sample.pdx\n".to_string(), Some(0));

    assert_eq!(ran(), by_binary, "source as it was built from");

    // Written again with what it already held, as a checkout does.
    std::fs::write(&script, source).unwrap();
    assert_eq!(ran(), by_binary, "source touched and left as it was");

    std::fs::write(&script, format!("{source}# a rule changed\n")).unwrap();
    assert_eq!(ran(), by_seed, "source changed since the build");

    std::fs::write(&script, source).unwrap();
    assert_eq!(ran(), by_binary, "source put back");

    std::fs::remove_file(built.join("lint.fingerprint")).unwrap();
    assert_eq!(ran(), by_seed, "a binary with no fingerprint");

    std::fs::remove_file(&binary).unwrap();
    assert_eq!(ran(), by_seed, "no binary at all");
}

/// The linter refuses a file that does not parse, wherever in it the
/// trouble is (#551): inside a def or a block as much as at the top, and
/// in the parser's own words. Nothing else is said of such a file.
#[test]
fn portland_lint_names_what_does_not_parse_anywhere_in_a_file() {
    let driver = format!("{}/../compiler/lint.pdx", env!("CARGO_MANIFEST_DIR"));
    let sample = std::env::temp_dir().join("lint_unparsed_sample.pdx");
    std::fs::write(
        &sample,
        "def picked(list)\n  list.map do |number|\n    next 5 if number == 1\n    number\n  end\nend\n\ndef other(value)\n  if value\n    next [] if value\n  end\nend\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(
        !output.status.success(),
        "a file that does not parse should refuse"
    );
    let path = sample.display();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "{path}:3: this does not parse — expected newline after statement, got 5\n{path}:10: this does not parse — expected newline after statement, got [\n"
        )
    );
}

/// The linter holds a file to its order (#509): requires, constants,
/// traits, structs, defs, and then what it runs, each kind alphabetical,
/// the methods of a struct among themselves too. A constant built from
/// another may follow it whatever their names.
#[test]
fn portland_lint_holds_a_file_to_its_order() {
    let driver = format!("{}/../compiler/lint.pdx", env!("CARGO_MANIFEST_DIR"));
    let sample = std::env::temp_dir().join("lint_order_sample.pdx");
    std::fs::write(
        &sample,
        "require_relative \"lexer\"\n\nLIMIT = 10\nBIGGER = LIMIT * 2\nALPHA = 1\n\nstruct Zebra\n  stripes\n\n  def wide? = stripes > 3\n\n  def narrow? = stripes < 2\nend\n\ntrait Late\n  def label = \"late\"\nend\n\nstruct Apple\n  seeds\nend\n\ndef zoo = 1\n\ndef aviary = 2\n\nSTRAY = 3\n\nputs zoo\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(
        !output.status.success(),
        "a file out of order should refuse"
    );
    let path = sample.display();
    let order = "a file holds its requires, constants, traits, structs, and defs in that order, and then what it runs";
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "{path}:5: ALPHA is written after BIGGER — constants are alphabetical\n{path}:15: a trait is written after a struct — {order}\n{path}:25: aviary is written after zoo — defs are alphabetical\n{path}:27: a constant is written after a def — {order}\n{path}:12: narrow? is written after wide? — the methods of Zebra are alphabetical\n"
        )
    );
}

/// `pin.pdx` — the native build's types (#445): a def's parameters pinned
/// from its call sites, once for each combination of types it is called
/// with (#521), a recursive answer assumed and checked, and a `mutable`
/// local keeping its type through a loop. A def that cannot be pinned is
/// named with the reason. The checker reads none of this.
#[test]
fn portland_pin_dumps_types_pinned_from_call_sites() {
    let sample = std::env::temp_dir().join("pinning_sample.pdx");
    std::fs::write(
        &sample,
        "def fib(n)\n  if n < 2\n    n\n  else\n    fib(n - 1) + fib(n - 2)\n  end\nend\n\ndef sum_to(limit)\n  mutable total = 0\n  mutable index = 1\n  while index <= limit\n    total += index\n    index += 1\n  end\n  total\nend\n\ndef small?(number) = number < 10\n\ndef twice(value) = value + value\n\ndef unused(value) = value\n\ndef shown(value)\n  puts value\nend\n\nanswer = fib(30)\nputs answer\nputs sum_to(1000)\nflag = small?(answer)\ntwice(1)\ntwice(1.5)\nshown(answer)\n",
    )
    .unwrap();
    let driver = format!("{}/../compiler/pin.pdx", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "pin.pdx should run");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "def fib(n: Integer) # -> Integer\ndef sum_to(limit: Integer) # -> Integer\ndef small?(number: Integer) # -> Boolean\ndef twice(value: Integer) # -> Integer\ndef twice(value: Float) # -> Float\ndef unused: not pinned — nothing calls it\ndef shown(value: Integer) # -> nothing\nanswer: Integer\nflag: Boolean\n"
    );
}

/// Pinning reaches through one def into another, reads an early return,
/// settles two defs that call each other (#462), and declines what it
/// cannot settle (#445): a local rebound to another type, and a def with
/// no way out that does not call itself.
#[test]
fn portland_pin_reaches_through_defs_and_declines_what_it_cannot_settle() {
    let sample = std::env::temp_dir().join("pinning_reach_sample.pdx");
    std::fs::write(
        &sample,
        "def double(value) = value * 2\n\ndef quadruple(value) = double(double(value))\n\ndef countdown(from)\n  return 0 if from < 1\n  countdown(from - 1)\nend\n\ndef shifty(start)\n  mutable held = start\n  held = held < 3\n  held\nend\n\ndef even?(number)\n  return true if number == 0\n  odd?(number - 1)\nend\n\ndef odd?(number)\n  return false if number == 0\n  even?(number - 1)\nend\n\ndef spin(count) = spin(count + 1)\n\nmutable changing = 1\nchanging = \"text\"\nputs quadruple(3)\nputs countdown(5)\nshifty(1)\neven?(4)\nspin(1)\n",
    )
    .unwrap();
    let driver = format!("{}/../compiler/pin.pdx", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "pin.pdx should run");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "def double(value: Integer) # -> Integer\ndef quadruple(value: Integer) # -> Integer\ndef countdown(from: Integer) # -> Integer\ndef shifty(start: Integer): not pinned — its answer is Unknown\ndef even?(number: Integer) # -> Boolean\ndef odd?(number: Integer) # -> Boolean\ndef spin(count: Integer): not pinned — its answer is Unknown\nchanging: Unknown\n"
    );
}

/// A def that yields is pinned with its block (#493): the block's
/// parameters take the types of what the def yields, a `yield` is read as
/// what the block answers, and a block that ends in what produces no
/// value answers nothing. A def handed blocks that answer two types is
/// two combinations (#521). A def that yields two types at one position
/// is declined by that reason.
#[test]
fn portland_pin_reads_a_block_with_the_def_it_is_handed_to() {
    let sample = std::env::temp_dir().join("pinning_block_sample.pdx");
    std::fs::write(
        &sample,
        "def twice\n  yield\n  yield\nend\n\ndef apply(number)\n  yield(number) + 1\nend\n\ndef each_upto(limit)\n  mutable index = 0\n  while index < limit\n    yield(index)\n    index += 1\n  end\nend\n\ndef greet(name)\n  yield(\"hello, \" + name)\nend\n\ndef torn\n  yield(1)\n  yield(\"one\")\nend\n\ndef split(number)\n  yield(number)\nend\n\nmutable total = 0\ntwice { total += 5 }\nputs(apply(4) { |number| number * 2 })\neach_upto(3) { |index| puts index }\ngreet(\"Portland\") { |line| puts line }\ntorn { |value| puts 1 }\nsplit(1) { |number| number }\nsplit(2) { |number| \"two\" }\n",
    )
    .unwrap();
    let driver = format!("{}/../compiler/pin.pdx", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "pin.pdx should run");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "def twice { -> Integer } # -> Integer\ndef apply(number: Integer) { |Integer| -> Integer } # -> Integer\ndef each_upto(limit: Integer) { |Integer| -> nothing } # -> nothing\ndef greet(name: String) { |String| -> nothing } # -> nothing\ndef torn: not pinned — it yields an Integer at one place and a String at another\ndef split(number: Integer) { |Integer| -> Integer } # -> Integer\ndef split(number: Integer) { |Integer| -> String } # -> String\ntotal: Integer\n"
    );
}

/// The dump pins with what the build pins with (#665): the core, and the
/// methods the native build writes for itself, as `Array#flat_map`.
#[test]
fn portland_pin_pins_with_the_native_core() {
    let sample = std::env::temp_dir().join("pinning_native_core_sample.pdx");
    std::fs::write(
        &sample,
        "def doubled(words) = words.flat_map { [it, it] }\n\nputs doubled([\"a\"]).length\n",
    )
    .unwrap();
    let driver = format!("{}/../compiler/pin.pdx", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "pin.pdx should run");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "def doubled(words: [String]) # -> [String]\ndef Array#flat_map(self: [String]) { |String| -> [String] } # -> [String]\n"
    );
}

/// `intermediate.pdx` — the native build's intermediate representation
/// (#446): a program inside the slice, each function with its typed
/// parameters and locals, each statement on a line, each value an
/// S-expression. The top-level statements are `main`.
#[test]
fn portland_intermediate_dumps_a_program_inside_the_native_slice() {
    let sample = std::env::temp_dir().join("intermediate_sample.pdx");
    std::fs::write(
        &sample,
        "def fib(n)\n  if n < 2\n    n\n  else\n    fib(n - 1) + fib(n - 2)\n  end\nend\n\ndef sum_to(limit)\n  mutable total = 0\n  mutable index = 1\n  while index <= limit\n    total += index\n    index += 1\n  end\n  total\nend\n\ndef countdown(from)\n  return 0 if from < 1\n  countdown(from - 1)\nend\n\nanswer = fib(30)\nputs answer\nputs sum_to(1000)\nif answer > 100\n  puts countdown(3)\nend\n",
    )
    .unwrap();
    let driver = format!(
        "{}/../compiler/intermediate.pdx",
        env!("CARGO_MANIFEST_DIR")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "intermediate.pdx should run");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "function fib(n: Integer) -> Integer\n  return (if Integer (< n 2) n (+ (call fib (- n 1)) (call fib (- n 2))))\nfunction sum_to(limit: Integer) -> Integer\n  local total: Integer\n  local index: Integer\n  store total 0\n  store index 1\n  while (<= index limit)\n    store total (+ total index)\n    store index (+ index 1)\n  return total\nfunction countdown(from: Integer) -> Integer\n  if (< from 1)\n    return 0\n  return (call countdown (- from 1))\nfunction main() -> Nil\n  local answer: Integer\n  store answer (call fib 30)\n  print answer\n  print (call sum_to 1000)\n  if (> answer 100)\n    print (call countdown 3)\n"
    );
}

/// A program outside the native slice refuses before anything is written
/// (#446), in one sentence that says what the build compiles and names
/// what it met; a def whose calls disagree is named with the reason.
#[test]
fn portland_intermediate_refuses_what_the_native_slice_does_not_hold() {
    let compiles =
        "the native build compiles integers, strings, comparisons, if, while, def, yield, and puts";
    let cases = [
        // A Float is held in a local, a parameter, and an answer, and not
        // yet in an array, a field, or beside an Integer (#714).
        (
            "items = [1.5]\nputs items.length\n",
            format!("{compiles} — an array of Float on line 1 is unbuilt (#443)"),
        ),
        (
            "struct Box\n  value\nend\nputs Box.new(value: 1.5).value\n",
            format!("{compiles} — a field, Box.value, that is a Float on line 4 is unbuilt (#443)"),
        ),
        (
            "puts 1 + 1.5\n",
            format!("{compiles} — '+' between an Integer and a Float on line 1 is unbuilt (#443)"),
        ),
        (
            "puts 1.5 % 2.0\n",
            format!("{compiles} — '%' between a Float and a Float on line 1 is unbuilt (#443)"),
        ),
        (
            "table = {1 => 2}\n",
            format!("{compiles} — a hash keyed by anything but Strings on line 1 is unbuilt (#443)"),
        ),
        (
            "puts 2 <=> 3\n",
            format!("{compiles} — the operator '<=>' on line 1 is unbuilt (#443)"),
        ),
        (
            "[1].each_slice(1) { puts 1 }\n",
            format!("{compiles} — a call with a dot, .each_slice on line 1 is unbuilt (#443)"),
        ),
        (
            "def show(number)\n  puts number\nend\nvalue = show(1)\n",
            "show answers nothing, so there is no value to read from it on line 4".to_string(),
        ),
        // An array outside the first step (#497).
        (
            "mixed = [1, \"two\"]\n",
            format!("{compiles} — an array holding an Integer and a String on line 1 is unbuilt (#443)"),
        ),
        (
            "left = [1]\nright = [1]\nif left < right\n  puts 1\nend\n",
            format!("{compiles} — '<' between arrays on line 3 is unbuilt (#443)"),
        ),
        (
            "empty = []\nputs empty.length\n",
            format!("{compiles} — an array that is never given an element, empty on line 2 is unbuilt (#443)"),
        ),
        (
            "panic(5)\n",
            format!("{compiles} — panic of an Integer on line 1 is unbuilt (#443)"),
        ),
        // A failure is unbuilt, so `System.read_file` builds only where an
        // `or` takes its place (#534).
        (
            "source = System.read_file(\"x\")\n",
            format!("{compiles} — System.read_file read without an or beside it — it answers a failure where the file cannot be read, and a failure on line 1 is unbuilt (#443)"),
        ),
        // A write builds as a statement alone, where no one reads the
        // failure it may answer (#709).
        (
            "written = System.write_file(\"x\", \"y\")\n",
            format!("{compiles} — System.write_file read for its value — it answers a failure where it cannot write, and a failure on line 1 is unbuilt (#443)"),
        ),
        (
            "System.entropy(4)\n",
            format!("{compiles} — System.entropy on line 1 is unbuilt (#443)"),
        ),
        // A def called a way its parameters do not take (#536).
        (
            "def greet(name, mark: \"!\") = name + mark\nputs greet(\"a\", loud: true)\n",
            "the native build needs one type for every value — def greet on line 1 has none: its parameters do not take what one call hands it".to_string(),
        ),
        (
            "def greet(name, mark:) = name + mark\nputs greet(\"a\")\n",
            "the native build needs one type for every value — def greet on line 1 has none: its parameters do not take what one call hands it".to_string(),
        ),
        // A field whose second type is there only while the field is typed
        // (#545): pinning went round in a circle on it, and names it.
        (
            "struct Box\n  value\nend\n\nfirst = Box.new(value: 1)\nsecond = Box.new(value: [first.value])\np(second)\n",
            "the native build gives each field of a struct one type — Box.value is an Integer where one is made (at the top level) and a [Integer] where another is (at the top level) (#532)".to_string(),
        ),
        // A struct outside the first step (#532).
        (
            "struct Pair\n  left\n  right\nend\nfirst = Pair.new(left: 1, right: 2)\nsecond = Pair.new(left: \"one\", right: 2)\np(first)\n",
            "the native build gives each field of a struct one type — Pair.left is an Integer where one is made (at the top level) and a String where another is (at the top level) (#532)".to_string(),
        ),
        // Each is said with the def that makes it and the defs that call
        // that one (#718).
        (
            "struct Box\n  value\nend\n\ndef boxed_number(number) = Box.new(value: number)\n\ndef boxed_word(word) = Box.new(value: word)\n\ndef labelled(word) = boxed_word(word)\n\nputs boxed_number(1).value\nputs labelled(\"one\").value\n",
            "the native build gives each field of a struct one type — Box.value is an Integer where one is made (in boxed_number(Integer)) and a String where another is (in boxed_word(String), called by labelled(String)) (#532)".to_string(),
        ),
        // Nil joins with each type, so the sentence names the two that
        // make no one type, not nil beside one of them (#709).
        (
            "struct Layer\n  near\nend\n\nstruct Box\n  value\nend\n\nempty = Box.new(value: nil)\nlayered = Box.new(value: Layer.new(near: 1))\nkeyed = Box.new(value: {\"a\" => 1})\nputs empty.value.nil?\n",
            "the native build gives each field of a struct one type — Box.value is a Layer where one is made (at the top level) and a {String => Integer} where another is (at the top level) (#532)".to_string(),
        ),
        (
            "struct Pair\n  left\n  right\nend\nfirst = Pair.new(left: 1)\n",
            format!("{compiles} — Pair.new without right on line 5 is unbuilt (#443)"),
        ),
        (
            "struct Pair\n  left\nend\nfirst = Pair.new(left: 1)\nputs first < first\n",
            format!("{compiles} — '<' between structs on line 5 is unbuilt (#443)"),
        ),
        (
            "struct Pair\n  left\nend\nfirst = Pair.new(left: 1)\nother = first.with(right: 2)\n",
            format!("{compiles} — Pair.with handed right, which is not one of its fields on line 5 is unbuilt (#443)"),
        ),
        // A maybe outside the first step (#503).
        (
            "numbers = [1, 2]\nputs numbers[\"a\"]\n",
            format!("{compiles} — an index that is a String on line 2 is unbuilt (#443)"),
        ),
        (
            "rows = [[1], [2]]\nputs rows[0][0]\n",
            format!("{compiles} — an index into a [Integer]? on line 2 is unbuilt (#443)"),
        ),
        (
            "flags = [true]\nif flags[0]\n  puts 1\nend\n",
            format!("{compiles} — a condition that is a Boolean? on line 2 is unbuilt (#443)"),
        ),
        // A walk the core does not write is the floor's, and unbuilt; so is a
        // call of one it does write in a shape the method does not answer
        // (#525).
        (
            "numbers = [1, 2]\ntotal = numbers.sum { |number| number * 2 }\n",
            format!("{compiles} — a call with a dot, .sum on line 2 is unbuilt (#443)"),
        ),
        (
            "numbers = [1, 2]\np(numbers.find(42) { |number| number > 1 })\n",
            format!("{compiles} — a call with a dot, .find on line 2 is unbuilt (#443)"),
        ),
        // A block reaches past its own function with these (#493).
        // A block that leaves is written where nothing else is held (#523).
        (
            "def run\n  yield\n  1\nend\nvalue = run { break }\n",
            format!("{compiles} — a break in a block whose call is read for its value on line 5 is unbuilt (#443)"),
        ),
        (
            "def run\n  yield\n  1\nend\ndef first\n  2 + run { return 1 }\nend\nputs first\n",
            format!("{compiles} — a call handed a block that leaves, inside a larger expression, on line 6 is unbuilt (#443)"),
        ),
        (
            "def run\n  1 + yield\nend\ndef first\n  run { return 1 }\n  2\nend\nputs first\n",
            format!("{compiles} — a yield to a block that leaves, inside a larger expression, on line 2 is unbuilt (#443)"),
        ),
        (
            "def run\n  yield\nend\nrun { return 1 }\n",
            format!("{compiles} — a return in a block outside a def on line 4 is unbuilt (#443)"),
        ),
        (
            "def run\n  yield(1) + 1\nend\nputs(run do |number|\n  next if number == 1\n  number\nend)\n",
            format!("{compiles} — a next in a block that answers a value on line 5 is unbuilt (#443)"),
        ),
        (
            "def run\n  yield\nend\nrun { yield }\n",
            format!("{compiles} — a yield outside a def on line 4 is unbuilt (#443)"),
        ),
        (
            "def plain(number) = number + 1\nputs(plain(1) { 2 })\n",
            format!("{compiles} — a block handed to plain, which does not yield on line 2 is unbuilt (#443)"),
        ),
        (
            "def run\n  yield(1)\nend\nrun { |first, second| puts first }\n",
            format!("{compiles} — a block that names more than it is yielded on line 4 is unbuilt (#443)"),
        ),
        (
            "def twice\n  yield\n  yield\nend\nputs(twice { puts 1 })\n",
            "twice answers nothing, so there is no value to read from it on line 5".to_string(),
        ),
        (
            "def run\n  yield\nend\nrun\n",
            "the native build needs one type for every value — def run on line 1 has none: it yields, and one call hands it no block".to_string(),
        ),
        // A def is compiled once for each combination of types (#521), so two
        // calls need not agree; one with a type the build does not hold is
        // refused for that type, and a def with no end of combinations for that.
        (
            "def size_of(items) = items.length\nputs size_of([1])\nputs size_of([1.5])\n",
            format!("{compiles} — a parameter that is a [Float] on line 1 is unbuilt (#443)"),
        ),
        (
            "def grow(items) = grow([items])\n\nputs grow([1]).length\n",
            "the native build compiles a def once for each combination of types it is called with, and stopped at 48 — def grow on line 1 is called with a new one each time it is called".to_string(),
        ),
    ];
    let driver = format!(
        "{}/../compiler/intermediate.pdx",
        env!("CARGO_MANIFEST_DIR")
    );
    for (source, expected) in cases {
        let sample = std::env::temp_dir().join("intermediate_refusal_case.pdx");
        std::fs::write(&sample, source).expect("failed to write probe file");
        let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&driver)
            .arg(&sample)
            .output()
            .expect("failed to run pdx");
        assert!(!output.status.success(), "{source:?} should refuse");
        assert!(output.stdout.is_empty(), "{source:?} should write nothing");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains(&expected),
            "expected {expected:?}, got: {stderr}"
        );
    }
}

/// `build.pdx` — the native build's driver (#447): a program inside the
/// slice is written out as LLVM IR text, each def a function of machine
/// integers with its arithmetic checked for overflow.
#[test]
fn portland_build_writes_llvm_ir_for_a_program_inside_the_native_slice() {
    let sample = std::env::temp_dir().join("build_sample.pdx");
    let written = std::env::temp_dir().join("build_sample.ll");
    let _ = std::fs::remove_file(&written);
    std::fs::write(
        &sample,
        "def fib(n)\n  if n < 2\n    n\n  else\n    fib(n - 1) + fib(n - 2)\n  end\nend\n\ndef small?(number) = number < 10\n\nputs fib(30)\nflag = small?(3)\nputs \"café\"\n",
    )
    .unwrap();
    let driver = format!("{}/../compiler/build.pdx", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .arg(&written)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "build.pdx should run");
    let text = std::fs::read_to_string(&written).expect("build.pdx should write the IR");
    for expected in [
        "define i64 @\"portland.fib(Integer)\"(i64 %\"n.handed\") {",
        "define i1 @\"portland.small?(Integer)\"(i64 %\"number.handed\") {",
        "define i32 @main(i32 %\".count\", ptr %\".values\") {",
        "call {i64, i1} @llvm.sadd.with.overflow.i64(",
        "call void @portland.overflow(",
        "c\"%lld %s %lld overflows the 64-bit integers\\0A\\00\"",
        "call i32 (ptr, ...) @printf(ptr @.integer_line, i64 ",
        "{ i64 -1, i64 5, [5 x i8] c\"caf\\C3\\A9\" }",
        "call void @portland_puts_string(ptr @.text.",
    ] {
        assert!(text.contains(expected), "expected {expected:?} in:\n{text}");
    }
    assert!(
        !text.contains("target triple"),
        "the IR should name no target"
    );
}

/// A program the native build refuses writes nothing (#447): one outside
/// the slice in the build's own sentence, and one the checker refuses in
/// the checker's.
#[test]
fn portland_build_writes_nothing_when_it_refuses() {
    let cases = [
        (
            "puts 1 + 1.5\n",
            "the native build compiles integers, strings, comparisons, if, while, def, yield, and puts — '+' between an Integer and a Float on line 1 is unbuilt (#443)",
        ),
        ("count = 1\nputs missing\n", "'missing' is not defined"),
    ];
    let driver = format!("{}/../compiler/build.pdx", env!("CARGO_MANIFEST_DIR"));
    for (source, expected) in cases {
        let sample = std::env::temp_dir().join("build_refusal_case.pdx");
        let written = std::env::temp_dir().join("build_refusal_case.ll");
        let _ = std::fs::remove_file(&written);
        std::fs::write(&sample, source).expect("failed to write probe file");
        let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&driver)
            .arg(&sample)
            .arg(&written)
            .output()
            .expect("failed to run pdx");
        assert!(!output.status.success(), "{source:?} should refuse");
        assert!(!written.exists(), "{source:?} should write no IR");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains(expected),
            "expected {expected:?}, got: {stderr}"
        );
    }
}

/// The sentence a seed run refused with: the line its panic wrote, between
/// the line that says where and the note about backtraces.
fn seed_refusal_sentence(stderr: &str) -> String {
    stderr
        .lines()
        .skip_while(|line| !line.contains("panicked at"))
        .nth(1)
        .unwrap_or("")
        .to_string()
}

/// Builds a program with `script/build`, the seed under test running the
/// compiler, and answers the build's own output. `flags` go before the
/// program, as `--unoptimized` does.
fn native_build(program: &std::path::Path, flags: &[&str]) -> std::process::Output {
    let script = format!("{}/../script/build", env!("CARGO_MANIFEST_DIR"));
    Command::new(script)
        .args(flags)
        .arg(program)
        .env("PDX", env!("CARGO_BIN_EXE_pdx"))
        .output()
        .expect("failed to run script/build")
}

/// The native build is held to the seed (#448, ADR 0094): every program in
/// tests/native prints the same bytes and exits with the same status built
/// natively as run on the seed, and one the seed refuses says the seed's
/// sentence. A construct is native when its fixture is here and passes.
#[test]
fn every_native_fixture_matches_the_seed() {
    let directory = format!("{}/tests/native", env!("CARGO_MANIFEST_DIR"));
    let mut fixtures: Vec<_> = std::fs::read_dir(&directory)
        .expect("tests/native should exist")
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "pdx"))
        .collect();
    fixtures.sort();
    assert!(!fixtures.is_empty(), "tests/native should hold fixtures");
    for fixture in fixtures {
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&fixture)
            .output()
            .expect("failed to run pdx");
        // Both ways: optimized is what a build produces, and unoptimized
        // runs every check and every loop turn the compiler wrote.
        let builds: [&[&str]; 2] = [&[], &["--unoptimized"]];
        for flags in builds {
            let built = native_build(&fixture, flags);
            assert!(
                built.status.success(),
                "{} {flags:?} should build natively: {}",
                fixture.display(),
                String::from_utf8_lossy(&built.stderr)
            );
            let binary = String::from_utf8(built.stdout).unwrap().trim().to_string();
            let native = Command::new(&binary)
                .output()
                .expect("failed to run the native binary");
            assert_eq!(
                String::from_utf8_lossy(&native.stdout),
                String::from_utf8_lossy(&seed.stdout),
                "{} {flags:?} prints differently natively",
                fixture.display()
            );
            assert_eq!(
                native.status.code(),
                seed.status.code(),
                "{} {flags:?} exits differently natively",
                fixture.display()
            );
            if !seed.status.success() {
                assert_eq!(
                    String::from_utf8_lossy(&native.stderr).trim(),
                    seed_refusal_sentence(&String::from_utf8_lossy(&seed.stderr)),
                    "{} {flags:?} refuses in other words natively",
                    fixture.display()
                );
            }
        }
    }
}

/// The native build gathers a program's files into one (#530), where a
/// required file's locals would cross into the file that requires it,
/// which they do not on either interpreter. So a required file that
/// binds a local at its top level refuses at build, naming the file and
/// the local.
#[test]
fn a_required_file_that_binds_a_local_refuses_natively() {
    let directory = std::env::temp_dir().join("native_requires_probe");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("helper.pdx"),
        "def twice(value) = value * 2\ncounter = 5\n",
    )
    .unwrap();
    let entry = directory.join("entry.pdx");
    std::fs::write(&entry, "require_relative \"helper\"\nputs twice(4)\n").unwrap();
    let refused = native_build(&entry, &[]);
    assert!(
        !refused.status.success(),
        "a required file's local should refuse"
    );
    let stderr = String::from_utf8(refused.stderr).unwrap();
    assert!(
        stderr.contains("binds counter at its top level on line 2, and a required file's locals do not cross into the file that requires it (#530)"),
        "expected the gathering refusal, got: {stderr}"
    );
}

/// The compiler's own lexer builds natively (#511): `tokenize.pdx`, which
/// is the lexer and a loop that prints each token, compiled and run on
/// the lexer's own source, prints what the seed prints running the same
/// file.
#[test]
fn the_lexer_built_natively_lexes_itself_as_the_seed_does() {
    let compiler = format!("{}/../compiler", env!("CARGO_MANIFEST_DIR"));
    let program = std::path::PathBuf::from(format!("{compiler}/tokenize.pdx"));
    let built = native_build(&program, &[]);
    assert!(
        built.status.success(),
        "tokenize.pdx should build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let binary = String::from_utf8(built.stdout).unwrap().trim().to_string();
    let source = format!("{compiler}/lexer.pdx");
    let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&program)
        .arg(&source)
        .output()
        .expect("failed to run pdx");
    let native = Command::new(&binary)
        .arg(&source)
        .output()
        .expect("failed to run the native binary");
    assert!(native.status.success(), "the native lexer should run");
    assert!(
        native.stdout == seed.stdout,
        "the native lexer's tokens differ from the seed's"
    );
}

/// A native program reads its command line and a file (#534), and says
/// what the seed says: the arguments it was started with, the text of a
/// file one of them names, and the message after `or panic` where a file
/// cannot be read, with the seed's exit status.
#[test]
fn a_native_program_reads_its_command_line_and_a_file() {
    let directory = std::env::temp_dir().join("native_system_probe");
    std::fs::create_dir_all(&directory).unwrap();
    let program = directory.join("reader.pdx");
    std::fs::write(
        &program,
        "paths = System.arguments\np(paths)\npaths.each do |path|\n  source = System.read_file(path) or panic \"cannot read #{path}\"\n  puts source.length\n  puts source\nend\n",
    )
    .unwrap();
    let text = directory.join("text.txt");
    std::fs::write(&text, "caf\u{e9}\nsecond line\n").unwrap();
    let built = native_build(&program, &[]);
    assert!(
        built.status.success(),
        "the reader should build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let binary = String::from_utf8(built.stdout).unwrap().trim().to_string();
    let cases: [Vec<&std::path::Path>; 3] = [
        vec![],
        vec![&text],
        vec![&text, std::path::Path::new("/nonexistent/portland/file")],
    ];
    for arguments in cases {
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&program)
            .args(&arguments)
            .output()
            .expect("failed to run pdx");
        let native = Command::new(&binary)
            .args(&arguments)
            .output()
            .expect("failed to run the native binary");
        assert_eq!(
            String::from_utf8_lossy(&native.stdout),
            String::from_utf8_lossy(&seed.stdout),
            "{arguments:?} prints differently natively"
        );
        assert_eq!(
            native.status.code(),
            seed.status.code(),
            "{arguments:?} exits differently natively"
        );
        if !seed.status.success() {
            assert_eq!(
                String::from_utf8_lossy(&native.stderr).trim(),
                seed_refusal_sentence(&String::from_utf8_lossy(&seed.stderr)),
                "{arguments:?} refuses in other words natively"
            );
        }
    }
}

/// A program outside the native slice refuses at build (#448): the
/// sentence names what it met, and neither the IR nor a binary is left
/// under target/portland — a stale one from an earlier build included.
#[test]
fn a_native_build_that_refuses_leaves_nothing_behind() {
    let sample = std::env::temp_dir().join("native_refusal_probe.pdx");
    std::fs::write(&sample, "puts 1\n").unwrap();
    let built = native_build(&sample, &[]);
    assert!(
        built.status.success(),
        "the probe should build before it is broken"
    );
    let binary = std::path::PathBuf::from(String::from_utf8(built.stdout).unwrap().trim());
    let text = binary.with_extension("ll");
    assert!(
        binary.exists() && text.exists(),
        "the build should leave both files"
    );
    std::fs::write(&sample, "puts 1 + 1.5\n").unwrap();
    let refused = native_build(&sample, &[]);
    assert!(
        !refused.status.success(),
        "an Integer and a Float should refuse"
    );
    let stderr = String::from_utf8(refused.stderr).unwrap();
    assert!(
        stderr.contains("'+' between an Integer and a Float on line 1 is unbuilt (#443)"),
        "expected the native refusal, got: {stderr}"
    );
    // A refusal that names a type says it under the build's own driver
    // too, where the checker's helpers are loaded beside pinning's (#532).
    std::fs::write(
        &sample,
        "def size_of(items) = items.length\nputs size_of([1])\nputs size_of([1.5])\n",
    )
    .unwrap();
    let typed = native_build(&sample, &[]);
    let stderr = String::from_utf8(typed.stderr).unwrap();
    assert!(
        stderr.contains("a parameter that is a [Float] on line 1 is unbuilt (#443)"),
        "expected the refusal to name the type, got: {stderr}"
    );
    assert!(!text.exists(), "a refused build should leave no IR");
    assert!(!binary.exists(), "a refused build should leave no binary");
}

/// A def that dispatches on its parameter with `case/in` takes every type
/// an arm handles (#457): what an arm calls on the name is asked of the
/// value that arm matched, so it is no part of the parameter's contract.
/// A call outside any arm is still the contract.
#[test]
fn a_case_in_on_a_parameter_narrows_its_contract() {
    assert_both_print(
        "narrowed_contract.pdx",
        "def first_code(value)\n  case value\n  in Integer then value\n  in String then value.codepoints.first\n  else 0\n  end\nend\n\nputs first_code(65)\nputs first_code(\"A\")\n",
        "65\n65\n",
    );
    let sample = std::env::temp_dir().join("contract_outside_case.pdx");
    std::fs::write(
        &sample,
        "def shout(value)\n  case value\n  in Integer then value\n  else 0\n  end\n  value.upcase\nend\n\nputs shout(65)\n",
    )
    .unwrap();
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    let stderr = String::from_utf8(hosted.stderr).unwrap();
    assert!(
        stderr.contains("'65' is an Integer, but 'shout' needs '.upcase'"),
        "a call outside the case should still be the contract, got: {stderr}"
    );
}

/// An `in` test of a parameter narrows its contract as a `case/in` does
/// (#593): what an `if` asks of the name where the test holds, and what a
/// body asks below a guard that leaves where it does not, is asked of a
/// value the test matched, and not of every value the def is handed.
#[test]
fn an_in_test_of_a_parameter_narrows_its_contract() {
    assert_both_print(
        "narrowed_by_in.pdx",
        "struct Box\n  width\nend\n\nstruct Tag\nend\n\ndef width_of(value)\n  if value in Box\n    return value.width\n  end\n  0\nend\n\ndef doubled(value) = (value in Box) ? value.width * 2 : 0\n\ndef guarded(value)\n  return 0 unless value in Box\n  value.width + 1\nend\n\nputs width_of(Box.new(width: 3))\nputs width_of(Tag.new)\nputs doubled(Box.new(width: 3))\nputs doubled(Tag.new)\nputs guarded(Box.new(width: 3))\nputs guarded(Tag.new)\n",
        "3\n0\n6\n0\n4\n0\n",
    );
}

/// The core is carried in the binary (ADR 0093, #436): every file under
/// `core/` answers `System.core_source` with its own text, on the seed and
/// hosted, and a name the binary does not hold refuses on both.
#[test]
fn the_core_is_embedded_and_core_source_hands_it_over() {
    let directory = format!("{}/../core", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<String> = std::fs::read_dir(&directory)
        .expect("core/ should exist")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".pdx"))
        .collect();
    names.sort();
    assert!(
        names.contains(&"core.pdx".to_string()),
        "core/core.pdx is the entry file"
    );
    for name in &names {
        let text = std::fs::read_to_string(format!("{directory}/{name}")).unwrap();
        assert_both_print(
            "core_source.pdx",
            &format!("print System.core_source({name:?})\n"),
            &text,
        );
    }
    let cases = [
        (
            "System.core_source(\"missing.pdx\")\n",
            "System.core_source: the core has no file named \"missing.pdx\"",
        ),
        (
            "System.core_source(3)\n",
            "System.core_source takes a String, got 3",
        ),
        (
            "System.core_source\n",
            "System.core_source takes 1 argument, got 0",
        ),
    ];
    assert_both_oracles_refuse("core_source_refusal.pdx", None, &cases);
}

/// `putc` is written in Portland, in `core/kernel.pdx`, and loaded ahead of
/// the program by both implementations (ADR 0093, #436): an Integer's low
/// byte, a String's first code point, and the argument answered. A function
/// the core defines is as fixed as a builtin.
#[test]
fn a_function_the_core_defines_runs_on_both_oracles() {
    assert_both_print(
        "core_putc.pdx",
        "first = putc(65)\nputc(\"\\n\")\nputc(\"\u{e9}a\")\nputc(233)\nputc(321)\nputc(0 - 191)\nputc(\"\")\nputs \"\"\np first\np putc(\"word\")\n",
        "A\n\u{e9}\u{e9}AA\n65\nw\"word\"\n",
    );
    let cases = [
        (
            "putc(:sym)\n",
            "putc takes an integer or a string, got :sym",
        ),
        ("putc(1, 2)\n", "putc expects 1 argument, got 2"),
        (
            "def putc(value) = 7\n",
            "'putc' is a builtin — rename yours",
        ),
    ];
    assert_both_oracles_refuse("core_putc_refusal.pdx", None, &cases);
}

/// The debug runtime's two checks fire (#465, ADR 0095): a program that
/// ends still holding a String it made, and one that releases a String
/// more times than it was held, each stop with the runtime's sentence. The
/// programs are LLVM IR written by hand, since the compiler is meant never
/// to write either.
#[test]
fn the_debug_runtime_refuses_a_leak_and_a_release_too_many() {
    let root = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    let built = Command::new("cargo")
        .args(["build", "--quiet", "--package", "portland-runtime"])
        .current_dir(&root)
        .status()
        .expect("failed to build the runtime");
    assert!(built.success(), "the debug runtime should build");
    let runtime = format!("{root}/target/debug/libportland_runtime.a");
    let declarations = "declare ptr @portland_string_from_integer(i64)\ndeclare void @portland_release(ptr)\ndeclare void @portland_exit_check()\n";
    let cases = [
        (
            "runtime_leak",
            "  %made = call ptr @portland_string_from_integer(i64 7)\n",
            "1 String was still held when the program ended — the native build missed a release (#465)",
        ),
        (
            "runtime_release_too_many",
            "  %made = call ptr @portland_string_from_integer(i64 7)\n  call void @portland_release(ptr %made)\n  call void @portland_release(ptr %made)\n",
            "a String was released more times than it was held — the native build counted wrong (#465)",
        ),
    ];
    for (name, body, expected) in cases {
        let text = std::env::temp_dir().join(format!("{name}.ll"));
        let binary = std::env::temp_dir().join(name);
        std::fs::write(
            &text,
            format!("{declarations}define i32 @main() {{\n{body}  call void @portland_exit_check()\n  ret i32 0\n}}\n"),
        )
        .unwrap();
        let compiled = Command::new("xcrun")
            .args(["clang", "-Wno-override-module", "-o"])
            .arg(&binary)
            .arg(&text)
            .arg(&runtime)
            .output()
            .expect("failed to run clang");
        assert!(
            compiled.status.success(),
            "{name} should compile: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let ran = Command::new(&binary)
            .output()
            .expect("failed to run the binary");
        assert_eq!(
            ran.status.code(),
            Some(70),
            "{name} should stop with the runtime's status"
        );
        assert_eq!(String::from_utf8_lossy(&ran.stderr).trim(), expected);
    }
}

/// In the core, `class Array` is the builtin array (ADR 0093, #437): the
/// methods `core/array.pdx` and the trait it includes define are what an
/// array answers on both implementations, and a call they were not written
/// for goes on to the floor, whose refusal stands.
#[test]
fn a_method_the_core_defines_for_a_builtin_type_runs_on_both_oracles() {
    assert_both_print(
        "core_array_methods.pdx",
        "list = [1, 2, 3, 4]\np(list.map { |number| number * 2 })\np(list.collect { it + 1 })\np(list.select { |number| number > 2 })\np(list.filter { it > 3 })\np(list.find_all { it < 2 })\np(list.reject { it > 2 })\np(list.find { it > 2 })\np(list.detect { it > 9 })\np(list.empty?)\nempty = []\np(empty.empty?)\npairs = [[1, 2], [3, 4]]\np(pairs.map { |left, right| left + right })\nstopped = list.map do |number|\n  break if number == 3\n  number\nend\np(stopped)\n",
        "[2, 4, 6, 8]\n[2, 3, 4, 5]\n[3, 4]\n[4]\n[1]\n[1, 2]\n3\nnil\nfalse\ntrue\n[3, 7]\nnil\n",
    );
    let cases = [
        (
            "list = [1, 2]\np(list.select { it })\n",
            "select's block must answer true or false, got 1",
        ),
        (
            "list = [1, 2]\np(list.reject { it })\n",
            "reject's block must answer true or false, got 1",
        ),
        (
            "list = [1, 2]\np(list.find { it })\n",
            "find's block must answer true or false, got 1",
        ),
        (
            "list = [1, 2]\nskipped = list.map do |number|\n  next if number == 2\n  number\nend\n",
            "map's block produced no value — to run a block for each element without gathering, use each",
        ),
        (
            "list = [1, 2, 3]\np(list.find(42) { false })\n",
            "undefined block-taking method find",
        ),
    ];
    assert_both_oracles_refuse("core_array_refusal.pdx", None, &cases);
}

/// A misbehaving block is refused in one sentence per fault (#484),
/// wherever the method is written: the block is named as the method's,
/// a value prints as `inspect` prints it, and a gathering walk points
/// at `each`.
#[test]
fn a_misbehaving_block_is_refused_in_one_sentence_on_both_oracles() {
    let cases = [
        (
            "p([1, 2].select { 1 })\n",
            "select's block must answer true or false, got 1",
        ),
        (
            "p([1, 2].any? { \"yes\" })\n",
            "any?'s block must answer true or false, got \"yes\"",
        ),
        (
            "p({ a: 1 }.select { 1 })\n",
            "select's block must answer true or false, got 1",
        ),
        (
            "p([1, 2].count { nil })\n",
            "count's block must answer true or false, got nil",
        ),
        (
            "p([1, 2].all? { |number| puts number })\n",
            "all?'s block produced no value",
        ),
        (
            "p([1, 2].select { |number| puts number })\n",
            "select's block produced no value",
        ),
        (
            "p([1, 2].map { |number| puts number })\n",
            "map's block produced no value — to run a block for each element without gathering, use each",
        ),
        (
            "p([1, 2].collect { |number| puts number })\n",
            "collect's block produced no value — to run a block for each element without gathering, use each",
        ),
        (
            "p({ a: 1 }.map { |key, value| puts key })\n",
            "map's block produced no value — to run a block for each element without gathering, use each",
        ),
        (
            "p([1, 2].flat_map { |number| puts number })\n",
            "flat_map's block produced no value — to run a block for each element without gathering, use each",
        ),
        (
            "p([1, 2].sum { |number| puts number })\n",
            "sum's block produced no value",
        ),
        (
            "def twice\n  first = yield\n  first + yield\nend\np(twice { puts 1 })\n",
            "twice's block produced no value",
        ),
    ];
    assert_both_oracles_refuse("misbehaving_block_refusal.pdx", None, &cases);
}

/// The pointer to `each` is given by a method the language defines, and
/// by no other (#487). `use each` promises the receiver has one that does
/// what the writer wanted, which holds for the language's `map` and not
/// for a program's own method or def of that name. A struct that includes
/// `Enumerable` gets its `map` from the language, and keeps the pointer.
#[test]
fn the_pointer_to_each_is_given_only_by_a_method_the_language_defines() {
    let plain = "map's block produced no value";
    let pointing = "map's block produced no value — to run a block for each element without gathering, use each";
    let cases = [
        (
            "struct Grid\n  cells\n\n  def map\n    mutable gathered = []\n    gathered << yield(0)\n    gathered\n  end\nend\n\nGrid.new(cells: []).map { |row| puts row }\n",
            plain,
        ),
        (
            "def map\n  first = yield\n  first\nend\n\nmap { puts 1 }\n",
            plain,
        ),
        (
            "struct Basket\n  items\n\n  include Enumerable\n\n  def each\n    items.each { |item| yield(item) }\n  end\nend\n\nBasket.new(items: [1, 2]).map { |item| puts item }\n",
            pointing,
        ),
        ("p([1, 2].map { |number| puts number })\n", pointing),
        ("p({ a: 1 }.map { |key, value| puts key })\n", pointing),
    ];
    for (source, expected) in cases {
        let sample = std::env::temp_dir().join("each_pointer_case.pdx");
        std::fs::write(&sample, source).unwrap();
        let runs = [
            vec![sample.clone()],
            vec![std::path::PathBuf::from(portland_run()), sample.clone()],
        ];
        for arguments in runs {
            let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
                .args(&arguments)
                .output()
                .expect("failed to run pdx");
            assert!(!output.status.success(), "{source:?} should refuse");
            assert_eq!(
                seed_refusal_sentence(&String::from_utf8_lossy(&output.stderr)),
                expected,
                "{source:?} run as {arguments:?}"
            );
        }
    }
}

/// A method that calls another of its receiver's by its bare name hands
/// it the block written there (#490), on both implementations: a trait's
/// method walking with the `each` of the struct that includes it.
#[test]
fn a_bare_call_hands_its_block_to_the_receivers_own_method() {
    assert_both_print(
        "bare_call_with_a_block.pdx",
        "trait Walkable\n  def gathered\n    mutable found = []\n    each { |item| found << item }\n    found\n  end\nend\n\nstruct Basket\n  items\n\n  include Walkable\n\n  def each\n    items.each { |item| yield(item) }\n  end\nend\n\np(Basket.new(items: [1, 2]).gathered)\n",
        "[1, 2]\n",
    );
}

/// `format`'s `%s` and `%p` render a struct by its own `to_s` and
/// `inspect` (#372), as `puts` and `p` do (#282) and as Ruby's do: alone,
/// inside a collection, by name, and under a width. `printf` is `format`
/// printed.
#[test]
fn format_renders_a_struct_by_its_own_to_s_and_inspect() {
    assert_both_print(
        "format_struct_renderings.pdx",
        "struct Gadget\n  name\n\n  def inspect\n    \"ci\"\n  end\n\n  def to_s\n    \"cs\"\n  end\nend\n\nstruct Plain\n  name\nend\n\ngadget = Gadget.new(name: \"g\")\nputs format(\"%s and %p\", gadget, gadget)\nputs format(\"%s and %p\", [gadget], [gadget])\nputs format(\"%<item>s and %{item} and %<item>p\", item: gadget)\nputs format(\"[%5s] [%-5p]\", gadget, gadget)\nputs format(\"%s and %p\", Plain.new(name: \"p\"), Plain.new(name: \"p\"))\nputs sprintf(\"%s\", gadget)\nprintf(\"%s and %p\\n\", gadget, gadget)\n",
        "cs and ci\n[ci] and [ci]\ncs and cs and ci\n[   cs] [ci   ]\nPlain(name: \"p\") and Plain(name: \"p\")\ncs\ncs and ci\n",
    );
}

/// A `sub` or `gsub` block's answer is put in the match's place as its
/// `to_s` (#370), as Ruby converts it: a struct by its own, an Integer
/// and a Symbol as written, and an array in its source form, where it
/// was joined. Ruby 4.0.9 prints the same lines for a class in the
/// struct's place.
#[test]
fn a_replacement_blocks_answer_is_its_to_s() {
    assert_both_print(
        "replacement_block_answers.pdx",
        "struct Replacement\n  name\n\n  def to_s = name\nend\n\nputs \"hello\".gsub(/hello/) { Replacement.new(name: \"ok\") }\nputs \"hello\".sub(\"h\") { Replacement.new(name: \"H\") }\nputs \"hello\".gsub(/l/) { 7 }\nputs \"hello\".gsub(/l/) { :s }\nputs \"hello\".gsub(/l/) { [1, 2] }\nputs \"hello\".sub(\"h\") { [\"a\", \"b\"] }\nputs \"hello\".gsub(\"l\") { [] }\n",
        "ok\nHello\nhe77o\nhesso\nhe[1, 2][1, 2]o\n[\"a\", \"b\"]ello\nhe[][]o\n",
    );
    let cases = [(
        "puts \"hello\".gsub(/l/) { nil }\n",
        "nil has no method 'to_s' — handle the nil case first",
    )];
    assert_both_oracles_refuse("replacement_block_nil.pdx", None, &cases);
}

/// A program cannot reopen a core type (ADR 0093, #437): a struct named
/// for one refuses on both implementations, naming the closed runtime and
/// the rewrites. A struct of that name inside a module is another name.
#[test]
fn a_program_cannot_reopen_a_core_type() {
    assert_both_print(
        "core_type_in_a_module.pdx",
        "module Shapes\n  struct Array\n    items\n  end\nend\nputs Shapes::Array.new(items: 1).items\n",
        "1\n",
    );
    let cases = [
        (
            "class Array\n  def second = self[1]\nend\n",
            "'Array' is a core type, and the runtime is closed, so a program cannot reopen it — write a trait, a struct that holds an Array, or a function",
        ),
        (
            "struct Hash\n  pairs\nend\n",
            "'Hash' is a core type, and the runtime is closed, so a program cannot reopen it — write a trait, a struct that holds a Hash, or a function",
        ),
    ];
    assert_both_oracles_refuse("core_type_reopened.pdx", None, &cases);
}

/// `types.pdx` — inference's debug dump (#9 increment 3a, ADR 0040):
/// synthesis only, silent by doctrine, and this is the one place a type is
/// visible. The rendering is a tool surface, not ratified error vocabulary.
/// `pow`, `**`, and `fdiv` are typed by their argument as well as their
/// receiver (#294): a whole power keeps the base's kind, a complex on either
/// side answers a complex, and a pair whose answer depends on the values —
/// a root, a negative base to a fraction — is unknown.
#[test]
fn portland_types_reads_pow_and_fdiv_by_their_argument() {
    let sample = std::env::temp_dir().join("inference_power.pdx");
    std::fs::write(
        &sample,
        "whole = 2.pow(3)\nmodular = 2.pow(3, 5)\nrooted = 2.pow(0.5)\nfraction = 9.pow(Rational(1, 2))\nturned = 2.pow(Complex(1, 1))\nsquared = 1.5 ** 2\nhalved = Rational(1, 2) ** 2\nfloated = 2.0 ** 0.5\ndivided = 3.fdiv(2)\nspun = 2.5.fdiv(Complex(8, 2))\nrefused = 3.fdiv(Complex(8, 2))\n",
    )
    .unwrap();
    let driver = format!("{}/../compiler/types.pdx", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "types.pdx should run");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "whole: Integer\nmodular: Integer\nrooted: Unknown\nfraction: Unknown\nturned: Complex\nsquared: Float\nhalved: Rational\nfloated: Unknown\ndivided: Float\nspun: Complex\nrefused: Unknown\n"
    );
}

#[test]
fn portland_types_dumps_synthesized_bindings() {
    let sample = std::env::temp_dir().join("inference_sample.pdx");
    std::fs::write(
        &sample,
        "count = 42\nname = \"pdx\"\nscores = [1, 2, 3]\nfirst_score = scores.first\ntotal = count + 8\nshouted = \"#{name}!\"\n",
    )
    .unwrap();
    let driver = format!("{}/../compiler/types.pdx", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "types.pdx should run");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "count: Integer\nname: String\nscores: [Integer]\nfirst_score: Integer?\ntotal: Integer\nshouted: String\n"
    );
}

/// A type function's answer is the same on a plain call as behind `&.`
/// (#181): `Array.new(3)` is an array, `Integer.sqrt(9)` an integer,
/// `System.arguments` an array of strings, and a chain off any of them
/// reads as a chain off the value. A member no type function has stays
/// Unknown, never an error.
#[test]
fn portland_types_type_functions_in_plain_calls() {
    let sample = std::env::temp_dir().join("inference_type_functions.pdx");
    std::fs::write(
        &sample,
        "sized = Array.new(3)\nroot = Integer.sqrt(9)\nnames = System.arguments\nfirst = System.arguments.first\nsafe = Array&.new(2)\ncontent = System.read_file(\"haiku.txt\")\n",
    )
    .unwrap();
    let driver = format!("{}/../compiler/types.pdx", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "types.pdx should run");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "sized: [Unknown]\nroot: Integer\nnames: [String]\nfirst: String?\nsafe: [Unknown]\ncontent: Unknown\n"
    );
}

/// Increment 3b (#9): method returns read off bodies — defaults lend
/// their parameter types, early returns must agree with the last
/// statement, a missing else makes a maybe — block parameters bound from
/// receivers, an empty literal's element refined by its first append,
/// user calls flowing their computed returns, and the def lines carrying
/// ADR 0041's annotation echoed only on disagreement. Dump-only: the
/// lying annotation refuses nothing here; the error-voice session gates
/// the first refusals.
#[test]
fn portland_types_dumps_method_returns() {
    let sample = std::env::temp_dir().join("inference_3b_sample.pdx");
    std::fs::write(
        &sample,
        "def answer = 42 # -> Integer\ndef greet(name = \"friend\")\n  \"hi \" + name\nend\ndef pick(flag)\n  return \"left\" if flag\n  \"right\"\nend\ndef maybe_ran(flag)\n  \"ran\" if flag\nend\ndef liar = \"text\" # -> Integer\ndef last_of(values)\n  mutable result = nil\n  values.each do |value|\n    result = value\n  end\n  result\nend\nmutable box = []\nbox << 3\ndoubled = [1, 2].map { |n| n * 3 }\nevens = [1, 2, 3].select { |n| n.even? }\nlabel = 1 < 2 ? \"yes\" : \"no\"\npicked = pick(true)\nmutable mode = \"text\"\nif picked == \"left\"\n  mode = 1\nend\nstruct Order\n  size\n  def self.unit = Order.new(size: 1)\nend\nunit = Order.unit\nbigger = unit.with(size: 2)\ndef guarded(top = [1].first)\n  return 0 if top.nil?\n  top + 1\nend\ndef bailed(values = [1])\n  found = values.first or return 0\n  found\nend\ndef presence(top = [1].first) = top.some? ? top : 0\ndef compared(top = [1].first)\n  if top == nil then 0 else top end\nend\ndef matched(top = [1].first)\n  case top\n  in nil then 0\n  in present then present\n  end\nend\ndef negated(top = [1].first)\n  return 0 unless top.some?\n  top\nend\ndef both(top = [1].first, other = [2].first)\n  return 0 if top.nil? || other.nil?\n  top + other\nend\ndef safe(words = %w[a]) = words.first&.upcase\ndef unguarded(top = [1].first) = top + 1\ndef shout(word)\n  word.upcase + word.length.to_s\nend\ndef half(n) = n / 2\ndef head(list) = list[0]\n",
    )
    .unwrap();
    let driver = format!("{}/../compiler/types.pdx", env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(output.status.success(), "types.pdx should run");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        // `last_of` and `mode` are the forgetting rule: a name rebound inside
        // a block or a branch is unknown after it, never the type it started
        // as — `mutable result = nil` rebound in an `each` once read as Nil.
        // `guarded` through `safe` are the seven narrowing forms of ADR 0040
        // §3, each reading a plain Integer below its guard; `unguarded` is
        // the control — a maybe plus one is an opinion withheld.
        // Parameters (ADR 0048 step one): a default lends its type, otherwise
        // the body's contract — `shout`, `half`, and `head` are the three
        // demand kinds, a dotted call, an operator, an index.
        "box: [Integer]\ndoubled: [Integer]\nevens: [Integer]\nlabel: String\npicked: String\nmode: Unknown\nunit: Order\nbigger: Order\ndef answer # -> Integer\ndef greet(name: String) # -> String\ndef pick(flag: needs nothing) # -> String\ndef maybe_ran(flag: needs nothing) # -> String?\ndef liar # -> String (annotated Integer)\ndef last_of(values: needs '.each') # -> Unknown\ndef guarded(top: Integer?) # -> Integer\ndef bailed(values: [Integer]) # -> Integer\ndef presence(top: Integer?) # -> Integer\ndef compared(top: Integer?) # -> Integer\ndef matched(top: Integer?) # -> Integer\ndef negated(top: Integer?) # -> Integer\ndef both(top: Integer?, other: Integer?) # -> Integer\ndef safe(words: [String]) # -> String?\ndef unguarded(top: Integer?) # -> Unknown\ndef shout(word: needs '.upcase', '.length') # -> Unknown\ndef half(n: needs '/') # -> Unknown\ndef head(list: needs '[]') # -> Unknown\n"
    );
}

/// A struct's field named like a builtin is the field, not the builtin (#96):
/// hosted, a guest struct is a tagged host array, and `size` on one once
/// answered its three elements. The seed's order — methods, fields, then
/// the four every value answers — is the trio's now.
#[test]
fn portland_evaluator_matches_the_seed_on_fields_named_like_builtins() {
    assert_evaluator_matches_seed(
        "evaluator_field_shadow.pdx",
        "struct Box\n  size\n  first\n  keys\nend\nbox = Box.new(size: 1, first: \"a\", keys: [2])\nputs box.size\nputs box.first\nputs box.keys.size\nputs([1, 2, 3].size)\nputs box.to_s\nputs box.some?\n",
    );
}

/// Prefixed integer literals (#72, ADR 0050): `0x`, `0b`, `0o` in either
/// case, underscores between digits, and a folded unary minus — one value
/// on both oracles, and one S-expression, since the fold happens in each
/// parser at its literal choke point.
#[test]
fn portland_evaluator_matches_the_seed_on_prefixed_integer_literals() {
    assert_evaluator_matches_seed(
        "evaluator_prefixed_literals.pdx",
        "puts 0xff\nputs 0XFF_FF + 0b1010 + 0o17 + 0B1 + 0O7\nputs(-0x10)\nputs 0x7fff_ffff_ffff_ffff\nputs 0b1010.to_s\n",
    );
    let sample = std::env::temp_dir().join("parse_prefixed_literals.pdx");
    std::fs::write(&sample, "puts(-0x10 + 0b11)\n").unwrap();
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_parse())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert_eq!(
        String::from_utf8(hosted.stdout).unwrap(),
        "(call puts (+ -16 3))\n"
    );
}

/// Ruby's bare leading-zero octal is refused, not read (#72, ADR 0050):
/// `017` is fifteen in Ruby and a trap here, so both lexers name the two
/// readings — one sentence, the seed marking it a parse refusal.
#[test]
fn a_leading_zero_refuses_on_both_oracles() {
    let sample = std::env::temp_dir().join("leading_zero.pdx");
    std::fs::write(&sample, "puts 017\n").unwrap();
    let expected = "'017' has a leading zero — write 0o17 for octal or 17 for decimal";
    let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(!seed.status.success(), "the seed should refuse");
    let stderr = String::from_utf8(seed.stderr).unwrap();
    assert!(stderr.contains(expected), "the seed said: {stderr}");
    assert!(
        stderr.lines().any(|line| line == "refusal: parse"),
        "the seed should mark a parse refusal, got: {stderr}"
    );
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(!hosted.status.success(), "the hosted lexer should refuse");
    let stderr = String::from_utf8(hosted.stderr).unwrap();
    assert!(stderr.contains(expected), "the hosted lexer said: {stderr}");
}

/// The `%` literal family (ADR 0051): `%i[]` beside `%w[]`, each with
/// `[]`, `()`, or `{}`, ADR 0030's content rules keyed to the pair in use
/// — inside `%w{}` a `\]` keeps its backslash — and modulo untouched.
#[test]
fn portland_evaluator_matches_the_seed_on_the_percent_family() {
    assert_evaluator_matches_seed(
        "evaluator_percent_family.pdx",
        "p %i[rose city]\np %i()\np %w(a (b) c \\) d)\np %w{a {b} c \\} d \\] e}\np %i[a [b] c]\np %w(a\\ b c)\np(%i[paid pending].include?(:paid))\nputs %w(x y).join(\"-\")\nputs 10 % (3)\nputs 10%(3)\np %i{odd\\ name x}\n",
    );
}

/// Every declined member refuses by name on both oracles (ADR 0051), the
/// sentence in ADR 0047's voice and the same to the byte; the seed marks
/// each a parse refusal.
#[test]
fn the_declined_percent_members_refuse_on_both_oracles() {
    let cases = [
        (
            "x = %q(hi)\n",
            "'%q(' is not a Portland literal — write a quoted string or a heredoc",
        ),
        (
            "x = %Q{hi}\n",
            "'%Q{' is not a Portland literal — write a quoted string or a heredoc",
        ),
        (
            "x = %(hi)\n",
            "'%(' is not a Portland literal — write a quoted string or a heredoc",
        ),
        (
            "x = %s(name)\n",
            "'%s(' is not a Portland literal — write :name, or :\"odd name\" for a name with spaces",
        ),
        (
            "x = %W[a b]\n",
            "'%W[' is not a Portland literal — write %w[] when no word interpolates, or [\"#{a}\", \"b\"] when one does",
        ),
        (
            "x = %I[a b]\n",
            "'%I[' is not a Portland literal — write %i[] when no name interpolates, or [:\"#{a}\", :b] when one does",
        ),
        (
            "x = %x(ls)\n",
            "'%x(' is not a Portland literal — there is no shell execution",
        ),
        (
            "x = %w|a b|\n",
            "'%w|' is not a Portland delimiter — write %w[], %w(), or %w{}",
        ),
        (
            "x = %i<a>\n",
            "'%i<' is not a Portland delimiter — write %i[], %i(), or %i{}",
        ),
    ];
    assert_both_oracles_refuse("percent_declined.pdx", Some("refusal: parse"), &cases);
}

/// Both oracles refuse each program with the sentence, the seed marking a
/// parse refusal or the hosted checker saying it at build — either way the
/// same words.
fn assert_both_oracles_refuse(name: &str, marker: Option<&str>, cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let sample = std::env::temp_dir().join(name);
        std::fs::write(&sample, source).unwrap();
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&sample)
            .output()
            .expect("failed to run pdx");
        assert!(
            !seed.status.success(),
            "{source:?} should refuse on the seed"
        );
        let stderr = String::from_utf8(seed.stderr).unwrap();
        assert!(
            stderr.contains(expected),
            "the seed should say {expected:?}, got: {stderr}"
        );
        if let Some(marker) = marker {
            assert!(
                stderr.lines().any(|line| line == marker),
                "{source:?} should mark {marker:?} for the probe, got: {stderr}"
            );
        }
        let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(portland_run())
            .arg(&sample)
            .output()
            .expect("failed to run pdx");
        assert!(!hosted.status.success(), "{source:?} should refuse hosted");
        let stderr = String::from_utf8(hosted.stderr).unwrap();
        assert!(
            stderr.contains(expected),
            "hosted should say {expected:?}, got: {stderr}"
        );
    }
}

/// One definition per name (#70, ADR 0052) and constants (#97, ADR 0053):
/// every refusal, the same sentence on both oracles.
#[test]
fn one_definition_per_name_on_both_oracles() {
    let cases = [
        (
            "def apply\n  1\nend\ndef apply\n  2\nend\nputs apply\n",
            "'apply' is already defined — rename one",
        ),
        (
            "struct Token\n  kind\nend\nstruct Token\n  kind\n  text\nend\n",
            "'Token' is already defined — rename one",
        ),
        (
            "enum Status\n  :paid\nend\nenum Status\n  :paid\nend\n",
            "'Status' is already defined — rename one",
        ),
        (
            "trait Greets\n  def hi = 1\nend\ntrait Greets\n  def hi = 2\nend\n",
            "'Greets' is already defined — rename one",
        ),
        (
            "def old = 1\ndef other = 2\nalias other old\n",
            "'other' is already defined — rename one",
        ),
        (
            "module A\n  def x = 1\nend\nmodule A\n  def x = 2\nend\n",
            "'x' is already defined — rename one",
        ),
        (
            "def panic(reason)\n  puts reason\nend\n",
            "'panic' is a builtin — rename yours",
        ),
        (
            "LIMIT = 1\nLIMIT = 2\n",
            "'LIMIT' is a constant — it is bound once",
        ),
        (
            "LIMIT = 1\ndef bump\n  LIMIT = 2\nend\nbump\n",
            "'LIMIT' is a constant — it is bound once",
        ),
        (
            "module A\n  LIMIT = 1\n  LIMIT = 2\nend\n",
            "'LIMIT' is a constant — it is bound once",
        ),
        (
            "mutable LIMIT = 1\n",
            "'LIMIT' is a constant — a constant cannot be mutable",
        ),
        (
            "X = 1\n",
            "'X' is a single capital — spell a constant with two characters or more, a local in lowercase",
        ),
        (
            "LIMIT = 1\ndef LIMIT = 2\n",
            "'LIMIT' is already defined — rename one",
        ),
        (
            "def LIMIT = 2\nLIMIT = 1\n",
            "'LIMIT' is already defined — rename one",
        ),
    ];
    assert_both_oracles_refuse("redefinition.pdx", None, &cases);

    // The checker says it at build, with the second site's line beneath.
    let sample = std::env::temp_dir().join("redefinition_located.pdx");
    std::fs::write(&sample, "def apply\n  1\nend\ndef apply\n  2\nend\n").unwrap();
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    let stderr = String::from_utf8(hosted.stderr).unwrap();
    assert!(
        stderr.contains("'apply' is already defined — rename one\n  4 | def apply"),
        "the checker should point at the second def, got: {stderr}"
    );

    // Across a require: a required file's declarations count, and its
    // constant is a constant there too.
    let directory = std::env::temp_dir().join("redefinition_across");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("lib.pdx"), "LIMIT = 1\ndef helper = 2\n").unwrap();
    let again = directory.join("again.pdx");
    std::fs::write(&again, "require_relative \"lib\"\ndef helper = 4\n").unwrap();
    let rebound = directory.join("rebound.pdx");
    std::fs::write(&rebound, "require_relative \"lib\"\nLIMIT = 3\n").unwrap();
    for (program, expected) in [
        (&again, "'helper' is already defined — rename one"),
        (&rebound, "'LIMIT' is a constant — it is bound once"),
    ] {
        for arguments in [vec![], vec![portland_run()]] {
            let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
                .args(arguments)
                .arg(program)
                .output()
                .expect("failed to run pdx");
            assert!(
                !output.status.success(),
                "{} should refuse",
                program.display()
            );
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(
                stderr.contains(expected),
                "expected {expected:?}, got: {stderr}"
            );
        }
    }
}

/// Floats print Ruby's way at the scientific edges too (#102), through
/// every path that renders one: `p`, `puts`, `to_s`, interpolation, and an
/// array's inspect.
#[test]
fn portland_evaluator_matches_the_seed_on_float_printing() {
    assert_evaluator_matches_seed(
        "evaluator_float_printing.pdx",
        "p(1e20)\nputs 1e15\nputs 0.00001.to_s\nputs \"at #{1.5e-7}\"\np([1e16, 0.0001, 1e14])\np(-2.5e30)\nputs(10.0 ** 20)\n",
    );
}

/// Exponent literals (#100): Ruby's rule on both oracles — `e` or `E`, an
/// optional sign, digits, a float with or without a dot — and one sentence
/// per refusal.
#[test]
fn exponent_literals_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_exponents.pdx",
        "puts(1.2e-3 == 0.0012)\np(1e3)\np(5E+2)\np(1_000e3 == 1000000.0)\np(1e1_0 == 10000000000.0)\np(0e5)\np(-2.5e2)\n",
    );
    let cases = [
        ("x = 1e\n", "'1e' has no digits in its exponent"),
        ("x = 1e- 2\n", "'1e-' has no digits in its exponent"),
        (
            "x = 1e_3\n",
            "an underscore in a number sits between digits — 1e_3 has one loose",
        ),
        (
            "x = 1_e3\n",
            "an underscore in a number sits between digits — 1_e3 has one loose",
        ),
        ("x = 01e5\n", "'01e5' has a leading zero — write 1e5"),
    ];
    assert_both_oracles_refuse("exponent_refusal.pdx", Some("refusal: parse"), &cases);
}

/// A modifier after a `def` guards the definition (ADR 0090, #238): one
/// that fails defines nothing on either oracle, and a def under a
/// condition that holds is defined on both.
#[test]
fn a_guarded_def_is_defined_only_when_its_guard_holds() {
    assert_both_print(
        "guarded_def.pdx",
        "def eager = \"ran\" if true\nif true\n  def nested = \"nested\"\nend\nputs eager\nputs nested\n",
        "ran\nnested\n",
    );
    let cases = [
        (
            "def cautious = \"ran\" if false\nputs cautious\n",
            "'cautious' is not defined",
        ),
        (
            "def whole\n  \"ran\"\nend unless true\nputs whole\n",
            "'whole' is not defined",
        ),
    ];
    assert_both_oracles_refuse("guarded_def_refusal.pdx", None, &cases);
}

/// A match's slices (ADR 0091, #214): two values between brackets and a
/// range read its groups on both oracles, empty past either end; every
/// other receiver refuses two values, an array and a string naming `slice`.
#[test]
fn a_match_takes_two_values_between_brackets() {
    let found = "found = /(.)(.)(\\d+)(\\d)/.match(\"THX1138.\") or panic(\"no match\")\n";
    assert_both_print(
        "match_slices.pdx",
        &format!(
            "{found}p found[1, 2]\np found[6, 2]\np found[-30..2]\np found[3..]\np found.values_at(0..2, 4)\np found.values_at(3..6)\n"
        ),
        "[\"H\", \"X\"]\n[]\n[\"HX1138\", \"H\", \"X\"]\n[\"113\", \"8\"]\n[\"HX1138\", \"H\", \"X\", \"8\"]\n[\"113\", \"8\", nil, nil]\n",
    );
    let negative_length = format!("{found}p found[3, 0 - 1]\n");
    let named_start = format!("{found}p found[\"a\", 2]\n");
    let early_range = format!("{found}p found.values_at(-6..3)\n");
    let cases = [
        (
            negative_length.as_str(),
            "slice length must not be negative, got -1",
        ),
        (
            named_start.as_str(),
            "a match's [start, length] takes two integers, got \"a\" and 2",
        ),
        (early_range.as_str(), "-6..3 out of range"),
        (
            "list = [1, 2, 3]\np list[1, 2]\n",
            "an Array takes one index between brackets — with two, write slice(1, 2)",
        ),
        (
            "table = {\"a\" => 1}\np table[\"a\", 2]\n",
            "a Hash takes one index between brackets, got 2",
        ),
        (
            "struct Point\n  x\nend\npoint = Point.new(x: 1)\np point[1, 2]\n",
            "a Point takes one index between brackets, got 2",
        ),
    ];
    assert_both_oracles_refuse("match_slice_refusal.pdx", None, &cases);
}

/// `__END__` and `DATA` (ADR 0092, #360), on both oracles: the text after
/// the marker of the file that is run, empty when nothing follows it, and
/// each refusal in the same words. A required file's `__END__` only ends
/// it. The rows are ruby/spec's language/predefined/data_spec.rb, the ones
/// that need a program of their own.
#[test]
fn data_is_the_text_after_the_end_marker_of_the_file_that_is_run() {
    assert_both_print(
        "data_section.pdx",
        "puts DATA\nputs DATA.read.length\n__END__\nfirst\n\"second\n",
        "first\n\"second\n14\n",
    );
    assert_both_print("data_empty.pdx", "p DATA\n__END__\n", "\"\"\n");
    assert_both_print("data_no_newline.pdx", "p DATA\n__END__", "\"\"\n");
    let missing = "DATA is the text after an __END__ line, and the file that is run has none — end the program with __END__ and put the text below it";
    let cases = [
        ("puts DATA\n", missing),
        ("def show = DATA\nputs show\n", missing),
        (
            "DATA.rewind\nputs DATA.lines.first\n__END__\ndata 5\n",
            "DATA is a String, the text after __END__, with no cursor for 'rewind' to move — read it whole with DATA or DATA.read, or by line with DATA.lines or DATA.each_line",
        ),
        (
            "DATA = 1\n__END__\ndata\n",
            "'DATA' is a constant — it is bound once",
        ),
    ];
    assert_both_oracles_refuse("data_refusal.pdx", None, &cases);

    let directory = std::env::temp_dir().join("data_across_a_require");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("data4.pdx"),
        "# nothing\n\n__END__\ndata 4\n",
    )
    .unwrap();
    let program = directory.join("data2.pdx");
    std::fs::write(&program, "require_relative \"data4\"\n\nputs DATA\n").unwrap();
    for arguments in [vec![], vec![portland_run()]] {
        let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .args(arguments)
            .arg(&program)
            .output()
            .expect("failed to run pdx");
        assert!(!output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains(missing),
            "a required file's __END__ should define no DATA, got: {stderr}"
        );
    }
}

/// `sub` and `gsub` with a hash replacement (#311): a nil value refuses
/// as nil's `to_s` does, and a replacement that is neither text nor a hash
/// is the argument the refusal names, on both oracles.
#[test]
fn a_hash_replacement_refuses_by_the_argument_at_fault() {
    let cases = [
        (
            "puts \"hello\".gsub(/l/, {\"l\" => nil})\n",
            "nil has no method 'to_s' — handle the nil case first",
        ),
        (
            "puts \"hello\".gsub(/l/, 3)\n",
            "no implicit conversion of Integer into String",
        ),
        (
            "puts \"hello\".sub(\"l\", 3)\n",
            "no implicit conversion of Integer into String",
        ),
        (
            "puts \"hello\".gsub(3, \"x\")\n",
            "wrong argument type Integer (expected Regexp)",
        ),
    ];
    assert_both_oracles_refuse("hash_replacement_refusal.pdx", None, &cases);
}

/// A replacement beside a block refuses on both oracles (#312): Ruby
/// ignores the block, and a block beside an argument is checked here, not
/// ignored.
#[test]
fn a_replacement_beside_a_block_refuses_on_both_oracles() {
    let cases = [
        (
            "puts \"food\".gsub(/f/, \"g\") { \"w\" }\n",
            "'gsub' takes a replacement or a block, not both",
        ),
        (
            "puts \"food\".sub(\"f\", \"g\") { \"w\" }\n",
            "'sub' takes a replacement or a block, not both",
        ),
        (
            "puts \"food\".gsub { \"w\" }\n",
            "'gsub' takes 1 to 2 arguments, got 0",
        ),
    ];
    assert_both_oracles_refuse("replacement_beside_block.pdx", None, &cases);
}

/// A `/` after a literal with an `r` or `i` suffix divides (#308): a
/// suffixed number is an operand to both lexers, as any number is.
#[test]
fn a_slash_after_a_suffixed_literal_divides_on_both_oracles() {
    assert_both_print(
        "suffixed_division.pdx",
        "third = 1r / 3\np(third)\np(2i / 2)\np(3r / 2 / 3)\n",
        "(1/3)\n(0+1i)\n(1/2)\n",
    );
}

/// A literal with an `r` or `i` suffix starts a paren-less argument on
/// both oracles (#354), after a command and after a dotted call.
#[test]
fn a_suffixed_literal_starts_a_paren_less_argument() {
    assert_both_print(
        "suffixed_argument.pdx",
        "p 3r\np 2i\np 1.5r\nfound = [1, 2].include? 3r\np found\n",
        "(3/1)\n(0+2i)\n(3/2)\nfalse\n",
    );
}

/// `private_constant` among a struct's fields, before any def, is read as
/// the marker it is on both oracles (#301), and may hide a nested type.
#[test]
fn private_constant_sits_among_a_structs_fields() {
    assert_both_print(
        "private_constant_in_fields.pdx",
        "struct Token\n  kind\n  KINDS = %w[word mark]\n  private_constant :KINDS\n\n  def known? = KINDS.include?(kind)\nend\nmodule Config\n  struct Helper\n    name\n  end\n  private_constant :Helper\nend\nputs Token.new(kind: \"word\").known?\n",
        "true\n",
    );
}

/// A struct's fields sit anywhere before its first method (#302): after an
/// `include` or a nested type on both oracles, and a field after a def
/// refuses on both in one sentence.
#[test]
fn a_structs_fields_may_follow_an_include_or_a_nested_type() {
    assert_both_print(
        "fields_after_include.pdx",
        "trait Basic\n  def greet = \"hi\"\nend\nstruct Child\n  first\n  include Basic\n  second\n  enum Kind\n    :small\n  end\n  attr_reader :third\nend\nchild = Child.new(first: 1, second: 2, third: 3)\nputs child.greet\nputs child.first + child.second + child.third\n",
        "hi\n6\n",
    );
    let cases = [(
        "struct Child\n  def greet = \"hi\"\n  name\nend\n",
        "fields come before methods in struct Child",
    )];
    assert_both_oracles_refuse("field_after_method.pdx", None, &cases);
}

/// `inspect` escapes what does not print (#345): Ruby's named control
/// escapes, `\\uXXXX` for the rest, a CR LF as its two halves — the same
/// text on both oracles, inside a collection too.
#[test]
fn inspect_escapes_control_characters_on_both_oracles() {
    assert_both_print(
        "inspect_controls.pdx",
        "p \"a\\r\\nb\"\np 7.chr\np 27.chr\np 0.chr\np 127.chr\nputs inspect([1.chr, \"x\"])\np 8232.chr(Encoding::UTF_8)\n",
        "\"a\\r\\nb\"\n\"\\a\"\n\"\\e\"\n\"\\u0000\"\n\"\\u007F\"\n[\"\\u0001\", \"x\"]\n\"\\u2028\"\n",
    );
}

/// A trait name in a `case/in` pattern refuses on both oracles (#300):
/// no value is of a trait's type, so the arm could only ever miss.
#[test]
fn a_trait_name_as_a_pattern_refuses_on_both_oracles() {
    let cases = [(
        "trait Basic\n  def greet = \"hi\"\nend\nstruct Child\n  name\n  include Basic\nend\nanswer = case Child.new(name: \"x\")\nin Basic then \"basic\"\nelse \"other\"\nend\nputs answer\n",
        "'in Basic' names a trait, and no value is of a trait's type, so the arm would never match — name the structs that include Basic",
    )];
    assert_both_oracles_refuse("trait_pattern.pdx", None, &cases);
}

/// A capitalized name nothing declares, as a `case/in` pattern, refuses on
/// both oracles as a bare name does (#406), so a typo cannot make an arm
/// dead; a struct and a builtin type still match as before.
#[test]
fn an_undefined_name_as_a_pattern_refuses_on_both_oracles() {
    let cases = [(
        "x = 1\ncase x\nin Nonesuch then puts \"a\"\nelse puts \"b\"\nend\n",
        "'Nonesuch' is not defined",
    )];
    assert_both_oracles_refuse("undefined_pattern.pdx", None, &cases);
    assert_both_print(
        "declared_patterns.pdx",
        "struct Cat\n  name\nend\ncase Cat.new(name: \"t\")\nin Cat then puts \"cat\"\nelse puts \"b\"\nend\ncase 1\nin Integer then puts \"int\"\nelse puts \"b\"\nend\n",
        "cat\nint\n",
    );
}

/// An enum's name in a `case/in` pattern refuses on both oracles (#698):
/// its cases carry no enum at run time, so the arm could only ever miss.
#[test]
fn an_enum_name_as_a_pattern_refuses_on_both_oracles() {
    let cases = [(
        "enum Status\n  :paid\nend\ncase :paid\nin Status then puts \"enum\"\nelse puts \"no\"\nend\n",
        "'in Status' names an enum, and its cases carry no type at run time, so the arm would never match — name the cases, as in :first | :second",
    )];
    assert_both_oracles_refuse("enum_pattern.pdx", None, &cases);
}

/// A comparator block over a hash is handed two pairs, on both oracles
/// (#633): the hosted checker read them as one pair's key and value and
/// refused `<=>` between a Symbol and an Integer.
#[test]
fn a_hash_comparator_is_handed_two_pairs_on_both_oracles() {
    assert_both_print(
        "hash_comparators.pdx",
        "counts = { a: 1, b: 2 }\np(counts.max { |left, right| left <=> right })\np(counts.min { |left, right| left <=> right })\np(counts.minmax { |left, right| left <=> right })\np(counts.sort { |left, right| right <=> left })\n",
        "[:b, 2]\n[:a, 1]\n[[:a, 1], [:b, 2]]\n[[:b, 2], [:a, 1]]\n",
    );
}

/// A pattern argument takes the whole `when` rule on both oracles (#403):
/// a type tests the type, a set asks membership, and a struct that defines
/// `===` is asked, where each was compared by `==` and silently missed.
#[test]
fn a_pattern_argument_takes_the_whole_when_rule_on_both_oracles() {
    assert_both_print(
        "pattern_argument_when_rule.pdx",
        "struct Even\n  unused\n\n  def ===(value) = value.even?\nend\np([1, \"a\", 2.0].grep(Integer))\np([1, 2, 3].grep(Set[1, 2]))\np([1, \"a\"].grep_v(String))\np([1, 5].any?(Even.new(unused: 0)))\np([1, 4].grep(Even.new(unused: 0)))\np([1, 2, 3].grep(2..3))\n",
        "[1]\n[1, 2]\n[1]\nfalse\n[4]\n[2, 3]\n",
    );
}

/// A nested `it` is read per frame on both oracles (#353): an `it` inside a
/// block handed on is that block's, a body reading its own `it` beside a
/// nested one refuses, and a bare `yield` to an `it` block is counted.
#[test]
fn a_nested_it_is_read_per_frame_on_both_oracles() {
    assert_both_print(
        "nested_it.pdx",
        "[1].each { [2].each { p it } }\n[1].each { [2].each { p \"#{it}\" } }\n[1].each do\n  [2].each { p it }\nend\n",
        "2\n\"2\"\n2\n",
    );
    let cases = [
        (
            "[1].each { p it; [2].each { p it } }\n",
            "`it` is already a nested block's parameter — name your parameters",
        ),
        (
            "p([[1, 2]].map { it.map { it * 2 } })\n",
            "`it` is already a nested block's parameter — name your parameters",
        ),
        (
            "def go\n  yield\nend\ngo { p it }\n",
            "block expects 1 argument, got 0",
        ),
    ];
    assert_both_oracles_refuse("nested_it_refusal.pdx", None, &cases);
}

/// `begin`, `end`, and `offset` on a match refuse a negative index in
/// Ruby's words on both oracles (#392); `[]` still counts one back.
#[test]
fn a_matchs_positions_refuse_a_negative_index() {
    let found = "found = /(h)(e)/.match(\"hello\")\n";
    assert_both_print(
        "match_negative_index.pdx",
        &format!("{found}p found[-1]\np found.begin(2)\n"),
        "\"e\"\n1\n",
    );
    let cases = [
        (
            "found = /(h)(e)/.match(\"hello\")\np found.begin(-1)\n",
            "index -1 out of matches",
        ),
        (
            "found = /(h)(e)/.match(\"hello\")\np found.end(-1)\n",
            "index -1 out of matches",
        ),
        (
            "found = /(h)(e)/.match(\"hello\")\np found.offset(-2)\n",
            "index -2 out of matches",
        ),
    ];
    assert_both_oracles_refuse("match_negative_position.pdx", None, &cases);
}

/// A count given to `max` or `min` answers alike on both oracles, with or
/// without a comparator block (#332, #413): the hosted evaluator reads a
/// range's count as it does an array's. Both refused it until the count
/// form was built.
#[test]
fn a_count_to_max_or_min_answers_alike_on_both_oracles() {
    assert_both_print(
        "counted_extreme.pdx",
        "p((1..10).max(2))\np((1..10).min(2))\np((1..10).max(2) { |left, right| left <=> right })\np([3, 1].min(2) { |left, right| left <=> right })\n",
        "[10, 9]\n[1, 2]\n[10, 9]\n[1, 3]\n",
    );
}

/// A refusal about a guest value names it as the guest writes it on both
/// oracles (#330): the hosted evaluator says the seed's sentence before the
/// host could print a symbol's or a struct's tagged shape.
#[test]
fn refusals_render_guest_values_alike_on_both_oracles() {
    let cases = [
        (
            "struct Plain\n  name\nend\np Complex.rectangular(:sym)\n",
            "Complex.rectangular takes numbers, got :sym",
        ),
        (
            "struct Plain\n  name\nend\np Complex.polar(Plain.new(name: \"x\"))\n",
            "Complex.polar takes numbers, got Plain(name: \"x\")",
        ),
        (
            "struct Plain\n  name\nend\np Complex(20).fdiv(:sym)\n",
            "undefined method fdiv for (20+0i) with [:sym]",
        ),
        (
            "struct Plain\n  name\nend\np 3.gcd(:sym)\n",
            "undefined method gcd for 3 with [:sym]",
        ),
        (
            "struct Plain\n  name\nend\np \"a\".index(Plain.new(name: \"x\"))\n",
            "undefined method index for \"a\" with [Plain(name: \"x\")]",
        ),
        (
            "struct Plain\n  name\nend\np(Plain.new(name: \"x\") !~ /x/)\n",
            "undefined method !~ for Plain(name: \"x\") with [/x/]",
        ),
        (
            "struct Plain\n  name\nend\np 3.clamp(1, :b)\n",
            "cannot apply '<=>' to 1 and :b",
        ),
        (
            "struct Plain\n  name\nend\np Math.sqrt(:sym)\n",
            "can't convert Symbol into Float",
        ),
        (
            "struct Plain\n  name\nend\np \"a\".start_with?(:sym)\n",
            "no implicit conversion of Symbol into String",
        ),
        (
            "struct Plain\n  name\nend\np \"a\".sub(Plain.new(name: \"x\"), \"y\")\n",
            "wrong argument type Plain (expected Regexp)",
        ),
    ];
    assert_both_oracles_refuse("guest_value_refusal.pdx", None, &cases);
}

/// `all?`, `none?`, and `one?` with neither a block nor a pattern refuse on
/// both oracles in one sentence (#337): the hosted evaluator once handed
/// the missing pattern over as nil and answered.
#[test]
fn the_bare_predicates_refuse_on_both_oracles() {
    let cases = [
        (
            "p([true, true].all?)\n",
            "undefined method all? for [true, true] with []",
        ),
        (
            "p([true, true].none?)\n",
            "undefined method none? for [true, true] with []",
        ),
        (
            "p([true, false].one?)\n",
            "undefined method one? for [true, false] with []",
        ),
    ];
    assert_both_oracles_refuse("bare_predicates.pdx", None, &cases);
}

/// A block form neither implementation builds refuses on both in one
/// sentence (#336): the hosted evaluator once printed a notice, answered
/// nothing, and ran on.
#[test]
fn an_unbuilt_block_form_refuses_on_both_oracles() {
    let cases = [
        (
            "p([1, 2, 3, 4].uniq { it >= 2 ? 1 : 0 })\n",
            "undefined block-taking method uniq",
        ),
        (
            "p([1, 2, 3, 4].each_slice(2) { |slice| slice })\n",
            "undefined block-taking method each_slice",
        ),
        (
            "p([1, 1].tally { |item| item })\n",
            "undefined block-taking method tally",
        ),
        (
            "p([1, 2, 3].find(42) { false })\n",
            "undefined block-taking method find",
        ),
    ];
    assert_both_oracles_refuse("unbuilt_block_form.pdx", None, &cases);
}

/// A function's parameter named for a method refuses on both oracles
/// (#348), a default or a keyword parameter included; a struct method's
/// parameter is not asked, on either.
#[test]
fn a_parameter_named_for_a_method_refuses_on_both_oracles() {
    assert_both_print(
        "parameter_beside_struct_method.pdx",
        "def helper = 1\nstruct Point\n  size\n\n  def grow(helper) = helper\nend\np Point.new(size: 1).grow(2)\n",
        "2\n",
    );
    let cases = [
        (
            "def bar = 1\ndef foo(bar = bar())\n  bar\nend\np foo\n",
            "parameter bar shadows method bar — rename one",
        ),
        (
            "def bar = 1\ndef foo(bar)\n  bar\nend\np foo(2)\n",
            "parameter bar shadows method bar — rename one",
        ),
        (
            "def bar = 1\ndef foo(bar: 2)\n  bar\nend\np foo\n",
            "parameter bar shadows method bar — rename one",
        ),
        (
            "def run(puts) = puts\np run(1)\n",
            "parameter puts shadows method puts — rename one",
        ),
    ];
    assert_both_oracles_refuse("parameter_shadows_method.pdx", None, &cases);
}

/// A string whose first character is a combining mark or a zero-width
/// joiner lexes on both oracles (#322): a mark written after a quote, or
/// after an interpolation's closing brace, shares a character with it, and
/// the hosted lexer once lost the quote.
#[test]
fn a_string_may_begin_with_a_combining_mark_on_both_oracles() {
    assert_both_print(
        "combining_mark_string.pdx",
        "mark = \"\u{36f}\"\np mark.length\njoined = \"\u{200d}q\"\np joined.length\nsingle = '\u{36f}single'\np single.length\nname = \"pdx\"\nputs \"\u{36f}#{name}\u{36f}\"\np :\"\u{36f}s\"\np(/\u{36f}+x/i.match?(\"\u{36f}\u{36f}X\"))\np(%w[\u{36f} a].length)\n",
        "1\n2\n7\n\u{36f}pdx\u{36f}\n:\"\u{36f}s\"\ntrue\n2\n",
    );
}

/// `flat_map` opens one level of what the block answers and leaves a
/// struct whole, a bare `yield` gathers as nil, and a struct that defines
/// an implicit conversion refuses at the definition, on both oracles (#341).
#[test]
fn flat_map_a_bare_yield_and_a_defined_to_ary_agree_on_both_oracles() {
    assert_both_print(
        "flat_map_struct.pdx",
        "struct Thing\n  name\nend\nstruct Bare\n  first\n\n  include Enumerable\n\n  def each\n    yield\n    yield 1\n  end\nend\nthing = Thing.new(name: \"t\")\np([1, 2].flat_map { |number| number == 1 ? thing : [number] })\np([1, [2, [3]]].flat_map { it })\np(Bare.new(first: 1).to_a)\n",
        "[Thing(name: \"t\"), 2]\n[1, 2, [3]]\n[nil, 1]\n",
    );
    let cases = [
        (
            "struct Wrap\n  items\n\n  def to_ary = items\nend\n",
            "to_ary is Ruby's implicit conversion, which nothing here calls — define to_a",
        ),
        (
            "trait Texty\n  def to_str = \"t\"\nend\n",
            "to_str is Ruby's implicit conversion, which nothing here calls — define to_s",
        ),
    ];
    assert_both_oracles_refuse("defined_implicit_conversion.pdx", None, &cases);
}

/// A module body runs its statements where they are written, beside its
/// declarations, on both oracles (#429): a call there is made, and a name
/// nothing defines refuses.
#[test]
fn a_module_body_runs_its_statements_on_both_oracles() {
    assert_both_print(
        "module_body_statements.pdx",
        "module Tools\n  puts \"in body\"\n  def helper = 1\nend\nputs Tools.helper\n",
        "in body\n1\n",
    );
    let cases = [(
        "module Other\n  nonesuch 1\nend\nputs 2\n",
        "'nonesuch' is not defined",
    )];
    assert_both_oracles_refuse("module_body_undefined.pdx", None, &cases);
}

/// A builtin that takes a block, called without one, refuses in the seed's
/// sentence on both oracles (#475), not the hosted evaluator's own.
#[test]
fn a_blockless_builtin_refuses_alike_on_both_oracles() {
    let cases = [
        (
            "list = [1]\np(list.map)\n",
            "undefined method map for [1] with []",
        ),
        (
            "p([1].sort_by)\n",
            "undefined method sort_by for [1] with []",
        ),
        (
            "p({\"a\" => 1}.select)\n",
            "undefined method select for {\"a\" => 1} with []",
        ),
    ];
    assert_both_oracles_refuse("blockless_builtin.pdx", Some("refusal: arguments"), &cases);
}

/// A string reads two values between brackets as its `slice` does, and a
/// String pattern in either spelling answers the pattern or nil, on both
/// oracles (#314).
#[test]
fn a_string_takes_two_values_between_brackets() {
    assert_both_print(
        "string_two_value_index.pdx",
        "text = \"hello\"\np text[1, 2]\np text[/l(.)/, 1]\np text[9, 2]\np text[\"lo\"]\np text[\"xyz\"]\np text.slice(\"lo\")\n",
        "\"el\"\n\"l\"\n\"\"\n\"lo\"\nnil\n\"lo\"\n",
    );
}

/// The output functions write a struct's own `to_s`, and `p` its own
/// `inspect`, on both oracles (#282); one that answers something other
/// than a String refuses.
#[test]
fn output_uses_a_structs_own_to_s_and_inspect() {
    let gadget = "struct Gadget\n  name\n\n  def inspect\n    \"custom inspect\"\n  end\n\n  def to_s\n    \"custom to_s\"\n  end\nend\n\ngadget = Gadget.new(name: \"g\")\n";
    assert_both_print(
        "own_rendering.pdx",
        &format!("{gadget}puts gadget\nprint gadget\nputs \"\"\np gadget\n"),
        "custom to_s\ncustom to_s\ncustom inspect\n",
    );
    let cases = [(
        "struct Gadget\n  name\n\n  def to_s\n    1\n  end\nend\n\nputs Gadget.new(name: \"g\")\n",
        "'to_s' answers a String, got 1",
    )];
    assert_both_oracles_refuse("own_rendering_refusal.pdx", None, &cases);
}

/// A struct inside a collection or another struct renders by its own
/// `inspect`, and `join` by its own `to_s`, on both oracles (#285). The
/// rows are the issue's table: Ruby's output, except that `puts` of a
/// collection prints its inspect form (ADR 0060) and a struct's default
/// form is Portland's.
#[test]
fn a_nested_struct_renders_by_its_own_inspect_and_to_s() {
    let gadget = "struct Gadget\n  name\n\n  def inspect\n    \"ci\"\n  end\n\n  def to_s\n    \"cs\"\n  end\nend\n\nstruct Wrapper\n  inner\nend\n\ngadget = Gadget.new(name: \"g\")\n";
    assert_both_print(
        "nested_own_rendering.pdx",
        &format!(
            "{gadget}p([gadget])\np({{gadget => gadget}})\np Set[gadget]\np Wrapper.new(inner: gadget)\nputs inspect([gadget])\nputs \"#{{[gadget]}}\"\nputs([gadget])\np([gadget].join(\",\"))\n"
        ),
        "[ci]\n{ci => ci}\nSet[ci]\nWrapper(inner: ci)\n[ci]\n[ci]\n[ci]\n\"cs\"\n",
    );
    let cases = [(
        "struct Gadget\n  name\n\n  def inspect\n    1\n  end\nend\n\np([Gadget.new(name: \"g\")])\n",
        "'inspect' answers a String, got 1",
    )];
    assert_both_oracles_refuse("nested_own_rendering_refusal.pdx", None, &cases);
}

/// A capture with no block, or with an argument, refuses on both oracles
/// (#251): there is nothing to capture without the block's writes.
#[test]
fn a_capture_refuses_without_its_block() {
    let cases = [
        (
            "System.capture_standard_output\n",
            "System.capture_standard_output takes a block — the writes to capture go inside it",
        ),
        (
            "System.capture_standard_error\n",
            "System.capture_standard_error takes a block — the writes to capture go inside it",
        ),
        (
            "System.capture_standard_output(1) { puts \"x\" }\n",
            "System.capture_standard_output takes 0 arguments, got 1",
        ),
    ];
    assert_both_oracles_refuse("capture_refusal.pdx", None, &cases);
}

/// A keyword a builtin does not take refuses on both oracles rather than
/// being dropped (#264), on any receiver and on the builtin functions; the
/// builtins that take one still read it, `printf` among them.
#[test]
fn builtins_refuse_keywords_they_do_not_take() {
    let cases = [
        (
            "p([1, 2].first(bogus: 1))\n",
            "'first' takes no keyword arguments, got bogus:",
        ),
        (
            "p(\"ab\".upcase(bogus: 1))\n",
            "'upcase' takes no keyword arguments, got bogus:",
        ),
        (
            "p(Rational(1, 2).numerator(bogus: 1))\n",
            "'numerator' takes no keyword arguments, got bogus:",
        ),
        (
            "p(Set[1].size(bogus: 1))\n",
            "'size' takes no keyword arguments, got bogus:",
        ),
        (
            "p(/a/.match(\"a\", bogus: 1))\n",
            "'match' takes no keyword arguments, got bogus:",
        ),
        ("puts(\"a\", bogus: 1)\n", "puts takes no keyword arguments"),
    ];
    assert_both_oracles_refuse("keyword_refusal.pdx", None, &cases);
    assert_both_print(
        "keyword_taken.pdx",
        "printf(\"%<name>s\\n\", name: \"pdx\")\np([1, 2, 3].shuffle(random: Random.new(1)))\n",
        "pdx\n[1, 3, 2]\n",
    );
}

/// `Hash[...]` (ADR 0058, amended, #218) refuses as Ruby's
/// `rb_hash_s_create` raises, in its words, on both oracles.
#[test]
fn hash_brackets_refuse_in_rubys_words() {
    let cases = [
        ("p(Hash[1, 2, 3])\n", "odd number of arguments for Hash"),
        (
            "p(Hash[1, 2, {3 => 4}])\n",
            "odd number of arguments for Hash",
        ),
        (
            "p(Hash[[:a]])\n",
            "wrong element type Symbol at 0 (expected array)",
        ),
        (
            "p(Hash[[nil]])\n",
            "wrong element type nil at 0 (expected array)",
        ),
        (
            "p(Hash[[[:a, :b, :c]]])\n",
            "invalid number of elements (3 for 1..2)",
        ),
        (
            "p(Hash[[[:a, 1], [:b], 42, [:d, 2], [:e, 2, 3], []]])\n",
            "wrong element type Integer at 2 (expected array)",
        ),
    ];
    assert_both_oracles_refuse("hash_brackets_refusal.pdx", None, &cases);
}

/// A `return` or `break` leaving a block through a `yield` whose value is
/// consumed in place unwinds as Ruby's does (#208): an argument, a binary
/// operand, `<<`, an array element, a condition, a receiver. The seed had
/// refused `produced no value`; the hosted evaluator ran on past it.
#[test]
fn unwinding_through_a_yield_used_as_an_operand() {
    assert_both_print(
        "unwind_operands.pdx",
        "def note(value)\n  value\nend\n\
         def pushes\n  note(yield)\n  :pushes_done\nend\n\
         def adds\n  x = 1 + yield\n  :adds_done\nend\n\
         def appends\n  mutable notes = []\n  notes << yield\n  :appends_done\nend\n\
         def listed\n  x = [yield, :never]\n  :listed_done\nend\n\
         def tested\n  if yield then :yes else :no end\n  :tested_done\nend\n\
         def received\n  x = yield.to_s\n  :received_done\nend\n\
         def ret_arg = pushes { return 9 }\n\
         def ret_binary = adds { return 8 }\n\
         def ret_append = appends { return 7 }\n\
         def ret_listed = listed { return 6 }\n\
         def ret_tested = tested { return 5 }\n\
         def ret_received = received { return 4 }\n\
         p(ret_arg)\np(ret_binary)\np(ret_append)\np(ret_listed)\np(ret_tested)\np(ret_received)\n\
         p(pushes { break })\n",
        "9\n8\n7\n6\n5\n4\nnil\n",
    );
}

/// A float with no integer to give refuses where Ruby raises
/// FloatDomainError, and one past the 64-bit integers refuses where Ruby
/// would reach for a bignum — never a silent 0 or i64::MAX (#108).
#[test]
fn float_to_integer_refuses_what_has_no_integer() {
    assert_evaluator_matches_seed(
        "evaluator_float_to_integer.pdx",
        "p(2.5.to_i)\np(-2.5.to_i)\np(2.5.floor)\np(-2.5.ceil)\np(2.5.round)\np(-2.5.truncate)\np(9.2e18.to_i)\n",
    );
    let cases = [
        ("p((0.0 / 0.0).to_i)\n", "NaN.to_i has no integer answer"),
        (
            "p((1.0 / 0.0).floor)\n",
            "Infinity.floor has no integer answer",
        ),
        (
            "p((-1.0 / 0.0).ceil)\n",
            "-Infinity.ceil has no integer answer",
        ),
        ("p((0.0 / 0.0).round)\n", "NaN.round has no integer answer"),
        (
            "p(1.0e30.truncate)\n",
            "1.0e+30.truncate overflows the 64-bit integers",
        ),
    ];
    assert_both_oracles_refuse("float_to_integer_refusal.pdx", None, &cases);
}

/// Division by zero refuses in Ruby's words, ZeroDivisionError's message,
/// not the host's panic text — for `/` between integers and for `%`
/// always. A float `/` answers IEEE's infinity, as Ruby's does.
#[test]
fn integer_division_by_zero_refuses_in_rubys_words() {
    assert_evaluator_matches_seed(
        "evaluator_float_division_by_zero.pdx",
        "p(1 / 0.0)\np(-1.0 / 0)\n",
    );
    let cases = [
        ("p(1 / 0)\n", "divided by 0"),
        ("p(7 % 0)\n", "divided by 0"),
        ("mutable total = 4\ntotal /= 0\n", "divided by 0"),
        ("p(1.0 % 0.0)\n", "divided by 0"),
        ("p(1.0 % 0)\n", "divided by 0"),
        ("p(1 % 0.0)\n", "divided by 0"),
        ("p(1.0.modulo(0.0))\n", "divided by 0"),
    ];
    assert_both_oracles_refuse("integer_division_by_zero.pdx", None, &cases);
}

/// Unary plus (#108): a number's `+@` is itself, as in Ruby, a literal or
/// any operand; anything else refuses in unary minus's words. A string's
/// `+@` exists in Ruby to unfreeze, and values never mutate (ADR 0015).
#[test]
fn unary_plus_answers_the_number_itself() {
    assert_evaluator_matches_seed(
        "evaluator_unary_plus.pdx",
        "p(+34.56)\np(+-34.56)\np(-+34.56)\np(+0.0)\np(+-0.0)\nnumber = 5\np(+number)\np(+2 ** 2)\np(+number.abs)\np(3 + +2)\n",
    );
    // The seed names the value at run, the checker the type at build.
    let cases = [("p(+\"pdx\")\n", "cannot apply '+' to ")];
    assert_both_oracles_refuse("unary_plus_refusal.pdx", None, &cases);
}

/// `times`, `upto`, and `downto` without a block answer the finished
/// walk, ADR 0055's rule for whatever Ruby answers with an enumerator; a
/// Float endpoint walks to its floor going up and its ceiling going down,
/// as Ruby's does (4.0.9), and an endpoint with no integer — NaN, an
/// infinity — refuses, since an infinite walk waits on a real pull (#107).
#[test]
fn integer_walks_match_ruby() {
    assert_evaluator_matches_seed(
        "evaluator_integer_walks.pdx",
        "p(3.times.to_a)\np(0.times.to_a)\np(-2.times.to_a)\np(2.upto(5).to_a)\np(5.upto(4).to_a)\np(5.downto(2).to_a)\np(9.upto(13.3).to_a)\np(-5.upto(-1.3).to_a)\np(5.downto(2.5).to_a)\np(-1.downto(-3.7).to_a)\np(5.times.size)\np(5.upto(10).size)\nmutable seen = []\n9.upto(13.3) { seen = seen + [it] }\n-5.upto(-1.3) { seen = seen + [it] }\n5.downto(2.5) { seen = seen + [it] }\np seen\n",
    );
    let cases = [
        (
            "p(1.upto(1.0 / 0.0))\n",
            "Infinity.upto has no integer answer",
        ),
        (
            "p(1.downto(0.0 / 0.0))\n",
            "NaN.downto has no integer answer",
        ),
    ];
    assert_both_oracles_refuse("integer_walk_refusal.pdx", None, &cases);
}

/// An Integer's `to_i` is itself, as in Ruby (#107).
#[test]
fn integer_to_i_is_itself() {
    assert_evaluator_matches_seed(
        "evaluator_integer_to_i.pdx",
        "p(10.to_i)\np(-15.to_i)\np(9223372036854775807.to_i)\n",
    );
}

/// `next_float` and `prev_float` (#108): Ruby's `nextafter` toward the
/// infinities, one IEEE step, a zero's sign included (Ruby 4.0.9).
#[test]
fn float_steps_match_ruby() {
    assert_evaluator_matches_seed(
        "evaluator_float_steps.pdx",
        "p(0.0.next_float)\np(-0.0.next_float)\np(1.0.next_float)\np(-1.0.next_float)\np(1.0.prev_float)\np(0.0.prev_float)\np(Float::MAX.next_float)\np(-Float::INFINITY.next_float)\np(Float::INFINITY.prev_float)\np(Float::INFINITY.next_float)\np(-0.0.prev_float.next_float)\np(0.0.next_float.prev_float)\np(Float::NAN.next_float.nan?)\np(0.37.prev_float.next_float)\n",
    );
}

/// `==` between collections asks `==` of what they hold, as Ruby's does:
/// numbers cross (`[1] == [1.0]`), a hash's order is not its identity, and
/// its keys still match by `eql?`, so `{1 => :x}` is not `{1.0 => :x}`
/// (Ruby 4.0.9, the expected lines).
#[test]
fn collection_equality_asks_rubys_equality_of_members() {
    assert_both_print(
        "evaluator_collection_equality.pdx",
        "struct Point\n  x\n  y\nend\np([1] == [1.0])\np({a: 1} == {a: 1.0})\np([[1]] == [[1.0]])\np([1] != [1.0])\np({a: 1, b: 2} == {b: 2, a: 1})\np({a: 1, b: 2} != {b: 2, a: 1})\np({1 => :x} == {1.0 => :x})\np([1, 2] == [1.0, 2.5])\np([1] == [1, 1])\np(Point.new(x: 1, y: 2) == Point.new(x: 1.0, y: 2))\n",
        "true\ntrue\ntrue\nfalse\ntrue\nfalse\nfalse\nfalse\nfalse\ntrue\n",
    );
}

/// An Integer's rounding family (#107): with no precision, or one at or
/// above zero, the integer itself; below zero, to that many trailing
/// zeros — `floor` down, `ceil` up, `truncate` toward zero, `round` to the
/// nearest with a half going away from zero (Ruby 4.0.9, the expected
/// lines). An answer past the 64-bit integers refuses.
#[test]
fn integer_rounding_matches_ruby() {
    assert_both_print(
        "evaluator_integer_rounding.pdx",
        "p(2.floor)\np(-4.ceil)\np(7.round)\np(-9.truncate)\np(123.floor(0))\np(123.floor(10))\np(0.floor(-1))\np(123.floor(-1))\np(123.floor(-2))\np(123.floor(-3))\np(-123.floor(-1))\np(-123.floor(-2))\np(-123.floor(-3))\np(123.ceil(-1))\np(123.ceil(-3))\np(-123.ceil(-1))\np(-123.ceil(-3))\np(120.ceil(-1))\np(249.round(-2))\np(-249.round(-2))\np(250.round(-2))\np(-250.round(-2))\np(25.round(-1))\np(-25.round(-1))\np(123.truncate(-1))\np(-123.truncate(-1))\np(-123.truncate(-5))\np(123.round(-20))\np(-123.floor(-18))\np(123.ceil(-18))\np(9223372036854775807.floor(-1))\n",
        "2\n-4\n7\n-9\n123\n123\n0\n120\n100\n0\n-130\n-200\n-1000\n130\n1000\n-120\n0\n120\n200\n-200\n300\n-300\n30\n-30\n120\n-120\n0\n0\n-1000000000000000000\n1000000000000000000\n9223372036854775800\n",
    );
    let cases = [
        (
            "p(9223372036854775807.round(-1))\n",
            "9223372036854775807.round(-1) overflows the 64-bit integers",
        ),
        (
            "p(9223372036854775807.ceil(-1))\n",
            "9223372036854775807.ceil(-1) overflows the 64-bit integers",
        ),
        (
            "p((-9223372036854775807 - 1).floor(-1))\n",
            "-9223372036854775808.floor(-1) overflows the 64-bit integers",
        ),
        (
            "p(123.ceil(-19))\n",
            "123.ceil(-19) overflows the 64-bit integers",
        ),
        (
            "p(-123.floor(-19))\n",
            "-123.floor(-19) overflows the 64-bit integers",
        ),
    ];
    assert_both_oracles_refuse("integer_rounding_refusal.pdx", None, &cases);
}

/// A first run of Ruby's string methods (#106), the ones with no regex,
/// character set, or mutation in them, answering as Ruby 4.0.9's do (the
/// expected lines): padding, `chop`, `chr`, the prefix and suffix drops,
/// `succ`, `ord`, `partition`s, `rindex`, `casecmp`s, `each_char`,
/// `each_line`, `codepoints`, `bytes`, `bytesize`, `hex`, `oct`, `sub` and
/// `gsub` with a string pattern, and `upto`. Characters are graphemes
/// (ADR 0038), which these ASCII rows cannot tell from scalars.
#[test]
fn string_methods_first_run_match_ruby() {
    assert_both_print(
        "evaluator_string_first_run.pdx",
        "p(\"hello\".center(9, \"*\"))\np(\"hello\".center(10, \"ab\"))\np(\"hello\".center(3))\np(\"hello\".ljust(8))\np(\"hello\".ljust(8, \"12\"))\np(\"hello\".rjust(8, \"0\"))\np(\"hello\".chop)\np(\"\".chop)\np(\"hello\\n\".chop)\np(\"hello\".chr)\np(\"\".chr)\np(\"hello\".delete_prefix(\"he\"))\np(\"hello\".delete_prefix(\"lo\"))\np(\"hello\".delete_suffix(\"lo\"))\np(\"hello\".succ)\np(\"az\".succ)\np(\"zz\".succ)\np(\"a9\".succ)\np(\"Zz\".succ)\np(\"\".succ)\np(\"hello\".next)\np(\"a\".ord)\np(\"é\".ord)\np(\"hello\".partition(\"l\"))\np(\"hello\".partition(\"x\"))\np(\"hello\".rpartition(\"l\"))\np(\"hello\".rpartition(\"x\"))\np(\"hello\".rindex(\"l\"))\np(\"hello\".rindex(\"x\"))\np(\"hello\".rindex(\"l\", 2))\np(\"hello\".casecmp(\"HELLO\"))\np(\"hello\".casecmp(\"help\"))\np(\"hello\".casecmp?(\"HELLO\"))\np(\"hello\".casecmp?(\"help\"))\nmutable lines = []\n\"a\\nb\\n\".each_line { |line| lines = lines + [line] }\np(lines)\nmutable characters = []\n\"héy\".each_char { |character| characters = characters + [character] }\np(characters)\np(\"héllo\".codepoints)\np(\"hé\".bytes)\np(\"hé\".bytesize)\np(\"0x1f\".hex)\np(\"ff\".hex)\np(\"zz\".hex)\np(\"0o17\".oct)\np(\"17\".oct)\np(\"hello\".sub(\"l\", \"L\"))\np(\"hello\".gsub(\"l\", \"L\"))\np(\"hello\".sub(\"x\", \"L\"))\nmutable steps = []\n\"a\".upto(\"e\") { |step| steps = steps + [step] }\np(steps)\np(\"***\".succ)\np(\"a-9\".succ)\np(\"1999zzz\".succ)\np(\"ZZZ9999\".succ)\np(\"blablabla\".rindex(\"\"))\np(\"blablabla\".rindex(\"\", 10))\np(\"hello\".rindex(\"\", -6))\np(\"0d500\".oct)\np(\"-0d500\".oct)\np(\"ß\".casecmp?(\"SS\"))\np(\"ß\".casecmp(\"ss\"))\np(\"hello\".gsub(\"l\") { \"x\" })\np(\"hello\".sub(\"l\") { it.upcase })\np(\"hello\".gsub(\"\") { \"-\" })\np(\"hello\".sub(\"\") { \"-\" })\np(\"\".gsub(\"\") { \"x\" })\np(\"hello\".sub(\"x\") { \"y\" })\np(\"hello\".gsub(\"\", \"-\"))\np(\"hello\".sub(\"\", \"-\"))\np(\"hello\".split(\"\", -1))\np(\"hello\".split(\"\", 6))\np(\"hello\".split(\"\", 5))\nmutable short = []\n\"a\".upto(\"d\", true) { |step| short = short + [step] }\np(short)\nmutable codes = []\n\"9\".upto(\"A\") { |step| codes = codes + [step] }\np(codes)\nmutable padded = []\n\"08\".upto(\"11\") { |step| padded = padded + [step] }\np(padded)\nmutable none = []\n\"b\".upto(\"aa\") { |step| none = none + [step] }\np(none)\np(\"ß\".capitalize)\np(\"ßeT\".capitalize)\np(\"hello\".start_with?(\"x\", \"he\"))\np(\"hello\".start_with?(\"x\", \"y\"))\np(\"hello\".end_with?(\"x\", \"lo\"))\np(\"ab🇺🇸\".grapheme_clusters)\nmutable bytes = []\n\"hé\".each_byte { |byte| bytes = bytes + [byte] }\np(bytes)\nmutable codepoints = []\n\"hé\".each_codepoint { |codepoint| codepoints = codepoints + [codepoint] }\np(codepoints)\nmutable clusters = []\n\"ab🇺🇸\".each_grapheme_cluster { |cluster| clusters = clusters + [cluster] }\np(clusters)\np(\"hé\".each_byte { })\np(\"a\\rb\\tc\")\np(\"ab🏳️‍🌈\")\np(\"45.67 degrees\".to_f)\np(\"1_234.5_6e1_0\".to_f)\np(\"5.\".to_f)\np(\"1.e-2\".to_f)\np(\"-\".to_f)\np(\"-0\".to_f)\np(\"0x10\".to_f)\np(\" 1 2 \".split(\" \", 3))\np(\" 1 2 \".split(\" \", 2))\np(\" \".split(\" \", -1))\np(\"a　b\".split(\" \"))\np(\"hello there\".slice(-3, 2))\np(\"hello there\".slice(20, 3))\np(\"hello there\".slice(-20, 3))\np(\"#\" + \"{\")\np(\"#\" + \"$\")\np(\"#\" + \"@\")\np(\"#1\")\n",
        "\"**hello**\"\n\"abhelloaba\"\n\"hello\"\n\"hello   \"\n\"hello121\"\n\"000hello\"\n\"hell\"\n\"\"\n\"hello\"\n\"h\"\n\"\"\n\"llo\"\n\"hello\"\n\"hel\"\n\"hellp\"\n\"ba\"\n\"aaa\"\n\"b0\"\n\"AAa\"\n\"\"\n\"hellp\"\n97\n233\n[\"he\", \"l\", \"lo\"]\n[\"hello\", \"\", \"\"]\n[\"hel\", \"l\", \"o\"]\n[\"\", \"\", \"hello\"]\n3\nnil\n2\n0\n-1\ntrue\nfalse\n[\"a\\n\", \"b\\n\"]\n[\"h\", \"é\", \"y\"]\n[104, 233, 108, 108, 111]\n[104, 195, 169]\n3\n31\n255\n0\n15\n15\n\"heLlo\"\n\"heLLo\"\n\"hello\"\n[\"a\", \"b\", \"c\", \"d\", \"e\"]\n\"**+\"\n\"a-10\"\n\"2000aaa\"\n\"AAAA0000\"\n9\n9\nnil\n500\n-500\ntrue\n1\n\"hexxo\"\n\"heLlo\"\n\"-h-e-l-l-o-\"\n\"-hello\"\n\"x\"\n\"hello\"\n\"-h-e-l-l-o-\"\n\"-hello\"\n[\"h\", \"e\", \"l\", \"l\", \"o\", \"\"]\n[\"h\", \"e\", \"l\", \"l\", \"o\", \"\"]\n[\"h\", \"e\", \"l\", \"l\", \"o\"]\n[\"a\", \"b\", \"c\"]\n[\"9\", \":\", \";\", \"<\", \"=\", \">\", \"?\", \"@\", \"A\"]\n[\"08\", \"09\", \"10\", \"11\"]\n[]\n\"Ss\"\n\"Sset\"\ntrue\nfalse\ntrue\n[\"a\", \"b\", \"🇺🇸\"]\n[104, 195, 169]\n[104, 233]\n[\"a\", \"b\", \"🇺🇸\"]\n\"hé\"\n\"a\\rb\\tc\"\n\"ab🏳️‍🌈\"\n45.67\n12345600000000.0\n5.0\n0.01\n0.0\n-0.0\n0.0\n[\"1\", \"2\", \"\"]\n[\"1\", \"2 \"]\n[\"\"]\n[\"a　b\"]\n\"er\"\n\"\"\n\"\"\n\"\\#{\"\n\"\\#$\"\n\"\\#@\"\n\"#1\"\n",
    );
    let cases = [
        ("p(\"hello\".center(9, \"\"))\n", "zero width padding"),
        ("p(\"cool\" * -3)\n", "negative argument"),
        (
            "p(\"hello\".start_with?(\"x\", 1))\n",
            "no implicit conversion of Integer into String",
        ),
        (
            "p(\"hello\".sub(1, \"x\"))\n",
            "wrong argument type Integer (expected Regexp)",
        ),
    ];
    assert_both_oracles_refuse("string_first_run_refusal.pdx", None, &cases);
}

/// Ruby's Struct views and walks (#114) on a struct's fields in order, the
/// expected lines Ruby 4.0.9's for an equivalent `Struct.new` (the struct
/// itself renders as its constructor reads, ADR 0026): `to_h` bare and
/// through a block, `to_a` and `values`, `members`, `size` and `length`,
/// `each`, `each_pair`, `select`, and `filter`. A field named for a view
/// wins, as Ruby's accessor does; a block answer to `to_h` that is not a
/// pair refuses in Ruby's words.
#[test]
fn a_structs_views_and_walks_match_ruby() {
    assert_both_print(
        "evaluator_struct_views.pdx",
        "struct Car\n  make\n  model\n  year\nend\ncar = Car.new(make: \"Ford\", model: \"Ranger\", year: nil)\np(car.to_h)\np(car.to_a)\np(car.values)\np(car.members)\np(car.size)\np(car.length)\ncar.each { |value| p(value) }\ncar.each_pair { |key, value| p([key, value]) }\np(car.select { |value| value == \"Ford\" })\np(car.filter { |value| value.nil? })\np(car.to_h { |key, value| [key.to_s, value.nil? ? \"\" : value.downcase] })\np(car.each { })\np(car.each_pair { })\nstruct Sized\n  size\nend\np(Sized.new(size: 42).size)\n",
        "{make: \"Ford\", model: \"Ranger\", year: nil}\n[\"Ford\", \"Ranger\", nil]\n[\"Ford\", \"Ranger\", nil]\n[:make, :model, :year]\n3\n3\n\"Ford\"\n\"Ranger\"\nnil\n[:make, \"Ford\"]\n[:model, \"Ranger\"]\n[:year, nil]\n[\"Ford\"]\n[nil]\n{\"make\" => \"ford\", \"model\" => \"ranger\", \"year\" => \"\"}\nCar(make: \"Ford\", model: \"Ranger\", year: nil)\nCar(make: \"Ford\", model: \"Ranger\", year: nil)\n42\n",
    );
    let cases = [
        (
            "struct Pair\n  left\n  right\nend\np(Pair.new(left: 1, right: 2).to_h { |key, value| [key] })\n",
            "element has wrong array length (expected 2, was 1)",
        ),
        (
            "struct Pair\n  left\n  right\nend\np(Pair.new(left: 1, right: 2).to_h { |key, value| \"x\" })\n",
            "wrong element type String (expected array)",
        ),
    ];
    assert_both_oracles_refuse("struct_views_refusal.pdx", None, &cases);
}

/// Ruby's combinatorics, `cycle`, and binary search on arrays and ranges
/// (#104, #111), the expected lines Ruby 4.0.9's: `combination`,
/// `repeated_combination`, `permutation`, `repeated_permutation`, and
/// `product` answer their arrangements without a block and hand them over
/// with one; `cycle` takes a count; `bsearch` and `bsearch_index` run
/// Ruby's two modes; `Range.new` is the literal as a function (ADR 0058);
/// a symbol slices its name. The refusals name a count-less cycle, a
/// block answer of the wrong kind, and a non-integer range end.
#[test]
fn combinatorics_and_binary_search_match_ruby() {
    assert_both_print(
        "evaluator_combinatorics.pdx",
        "p([1, 2, 3].combination(2))\np([1, 2, 3, 4].combination(5))\np([1, 2, 3].combination(0))\np([1, 2, 3].permutation(2))\np([1, 2, 3].permutation.length)\np([].permutation)\np([1, 2].repeated_permutation(2))\np([1, 2, 3].repeated_combination(2))\np([1, 2].product([3, 4], [6, 8]))\np([1, 2].product)\np([1, 2].product([]))\np([1, 2, 3].cycle(2))\np([1, 2, 3].cycle(0))\np([].cycle(6))\np([0, 1, 3, 4].bsearch { |x| x >= 2 })\np([0, 1, 2, 3].bsearch { |x| x > 3 })\np([0, 1, 3, 4].bsearch { |x| x <=> 2 })\np([0, 4, 7, 10, 12].bsearch_index { |x| x >= 6 })\np([0, 4, 7, 10, 12].bsearch_index { |x| 1 - x / 4 })\np((0..4).bsearch { |x| x >= 2 })\np((0...3).bsearch { |x| x > 3 })\np((-2..4).bsearch { |x| x < 4 })\np((0...0).bsearch { true })\np((4..2).bsearch { 1 })\np(Range.new(1, 3))\np(Range.new(1, 3, true).to_a)\np(Range.new(nil, 1).begin)\np(:symbol.slice(1, 3))\np(:symbol.slice(-3, 2))\nmutable seen = []\n[1, 2, 3].combination(2) { |pair| seen = seen + [pair] }\np(seen)\np([1, 2].cycle(2) { })\np([1, 2].product([3]) { })\n",
        "[[1, 2], [1, 3], [2, 3]]\n[]\n[[]]\n[[1, 2], [1, 3], [2, 1], [2, 3], [3, 1], [3, 2]]\n6\n[[]]\n[[1, 1], [1, 2], [2, 1], [2, 2]]\n[[1, 1], [1, 2], [1, 3], [2, 2], [2, 3], [3, 3]]\n[[1, 3, 6], [1, 3, 8], [1, 4, 6], [1, 4, 8], [2, 3, 6], [2, 3, 8], [2, 4, 6], [2, 4, 8]]\n[[1], [2]]\n[]\n[1, 2, 3, 1, 2, 3]\n[]\n[]\n3\nnil\nnil\n2\n2\n2\nnil\n-2\nnil\nnil\n1..3\n[1, 2]\nnil\n\"ymb\"\n\"bo\"\n[[1, 2], [1, 3], [2, 3]]\nnil\n[1, 2]\n",
    );
    let cases = [
        ("p([1, 2].cycle)\n", "'cycle' takes 1 argument, got 0"),
        (
            "p([1, 2].cycle { it })\n",
            "'cycle' takes 1 argument, got 0",
        ),
        (
            "p([1].bsearch { \"1\" })\n",
            "wrong argument type String (must be numeric, true, false or nil)",
        ),
        // Two ends `<=>` cannot order (ADR 0081), Ruby's words.
        (
            "p(Range.new(1, \"c\"))\n",
            "bad value for range — <=> cannot order 1 and \"c\"",
        ),
    ];
    assert_both_oracles_refuse("combinatorics_refusal.pdx", None, &cases);
}

/// The removed Ruby spellings refuse with their rewrites (#135), on both
/// oracles: each sentence in ADR 0047's voice — the fact, a dash, the
/// rewrite its ledger page names — where a parser's words were. The lexer
/// refuses the words that were keywords, the heredoc openers, globals, the
/// block-pass and bitwise `&`, and the lambda arrow; the parser the splat
/// parameters; a name nothing defines and a method no value has answer the
/// rewrite before the seventh wording. Where the ledger names no rewrite,
/// the fact stands alone.
/// A paren-less call nested in another (#173): Ruby reads `p pair 1, 2`
/// as `p(pair(1, 2))`, a reader could see two arguments to `p`, so both
/// oracles refuse with the inner call parenthesized — the first argument
/// or a later one, after a bare name or a dot.
#[test]
fn nested_paren_less_calls_refuse_with_the_rewrite_on_both_oracles() {
    let pair = "def pair(a, b)\n  [a, b]\nend\n";
    let first = format!("{pair}p pair 1, 2\n");
    let strings = format!("{pair}puts pair \"a\", :b\n");
    let later = format!("{pair}p 0, pair 1, 2\n");
    let dotted = "x = [1]\nx.push pair 1\n".to_string();
    let cases = [
        (
            first.as_str(),
            "'p pair 1, 2' nests one paren-less call in another — parenthesize the inner one, 'p pair(1, 2)'",
        ),
        (
            strings.as_str(),
            "'puts pair \"a\", :b' nests one paren-less call in another — parenthesize the inner one, 'puts pair(\"a\", :b)'",
        ),
        (
            later.as_str(),
            "'p pair 1, 2' nests one paren-less call in another — parenthesize the inner one, 'p pair(1, 2)'",
        ),
        (
            dotted.as_str(),
            "'push pair 1' nests one paren-less call in another — parenthesize the inner one, 'push pair(1)'",
        ),
    ];
    assert_both_oracles_refuse("nested_command.pdx", None, &cases);
}

#[test]
fn removed_spellings_refuse_with_their_rewrites_on_both_oracles() {
    let cases = [
        (
            "for x in [1] do\nend\n",
            "'for' is not a Portland loop — walk the collection with 'each'",
        ),
        (
            "$x = 1\n",
            "'$x' is a global, which Portland does not have — pass the value in, or name a constant",
        ),
        (
            "BEGIN { }\n",
            "'BEGIN' has no Portland meaning — a program runs top to bottom; write the statements where they go",
        ),
        (
            "raise \"boom\"\n",
            "'raise' has no Portland meaning — return a failure; the caller handles it with 'or' or 'case/in'",
        ),
        (
            "begin\n  1\nrescue\n  2\nend\n",
            "'begin' has no Portland meaning — a fallible call answers a failure; handle it with 'or' or 'case/in'",
        ),
        (
            "p([1].fetch(0))\n",
            "'fetch' retires here — '[]' answers a maybe; write 'hash[key] or fallback'",
        ),
        (
            "p([1].push(2))\n",
            "'push' mutates its receiver, and values never mutate here (ADR 0015) — bind the new value to a name instead",
        ),
        (
            "p([2, 1].sort!)\n",
            "'sort!' mutates its receiver, and values never mutate here (ADR 0015) — 'sort' answers the new value; bind it",
        ),
        (
            "p(\"a\".freeze)\n",
            "'freeze' has nothing to do — values never mutate here (ADR 0015); drop the call",
        ),
        (
            "def f(*args)\n  args\nend\n",
            "'*args' is a splat, which is deferred (ADR 0014) — take the values by name, or as one array",
        ),
        (
            "def f(a, **rest)\n  a\nend\n",
            "'**rest' is a splat, which is deferred (ADR 0014) — take the values by name, or as one array",
        ),
        (
            "x = <<-EOS\nhi\n  EOS\np(x)\n",
            "'<<-EOS' is a dash heredoc — write '<<~EOS'; the content's common indentation is stripped",
        ),
        (
            "x = <<EOS\nhi\nEOS\np(x)\n",
            "'<<EOS' is a plain heredoc — write '<<~EOS'; the content's common indentation is stripped",
        ),
        (
            "Thread.new { }\n",
            "'Thread' has no Portland meaning — run independent work in a 'together' block",
        ),
        (
            "send(:p, 1)\n",
            "'send' has no Portland meaning — the runtime is closed; call the method by name",
        ),
        (
            "p(3 & 1)\n",
            "'&' is a bitwise operator, which is out of the grammar (ADR 0003) — write 'bit_and', or 'intersection' on arrays",
        ),
        (
            "def f(&block)\n  1\nend\n",
            "'&block' is a block parameter, which Portland does not have — a method's block is implicit; call it with 'yield'",
        ),
        (
            "p([1].map(&:to_s))\n",
            "'&:to_s' is a symbol-to-block, which Portland does not have — write the block, '{ it.to_s }'",
        ),
        (
            "f = -> { 1 }\n",
            "'->' is a lambda, which Portland does not have — hand a block to a method, and it calls the block with 'yield'",
        ),
        (
            "f = proc { 1 }\n",
            "'proc' has no Portland meaning — hand a block to a method, and it calls the block with 'yield'",
        ),
        (
            "struct Foo\n  attr_writer :x\nend\n",
            "'attr_writer' makes a setter, and values never mutate here (ADR 0015) — declare the field with 'attr_reader' or its bare name, and build changed values with 'with'",
        ),
        (
            "Object.new\n",
            "'Object' has no Portland meaning — there is no root class; a struct stands alone",
        ),
        (
            "alias_method :a, :b\n",
            "'alias_method' is spelled 'alias' here — 'alias new old', two bare names",
        ),
        ("retry\n", "'retry' has no Portland meaning"),
        ("p(defined?(x))\n", "'defined?' has no Portland meaning"),
        (
            "a, b = [1, 2]\n",
            "'a, b = …' is a multiple assignment, which Portland does not have — match the value instead: 'value => [a, b]'",
        ),
        (
            "def render(options)\n  options\nend\nrender :partial => \"x\"\n",
            "':partial => …' is a bare hash argument, which Portland does not have — write the keyword argument, 'partial: …'",
        ),
        (
            "def render(options)\n  options\nend\nrender(1, :partial => \"x\")\n",
            "':partial => …' is a bare hash argument, which Portland does not have — write the keyword argument, 'partial: …'",
        ),
        (
            "struct Foo\n  validates :email\nend\n",
            "'validates :email' is a call in a type body, where Portland only declares — nothing runs at definition time; move it into a def",
        ),
        (
            "module Helpers\n  extend self\nend\n",
            "'extend' has no Portland meaning — a module's def is already callable as 'Module.name' (ADR 0021)",
        ),
        ("p((1..3).begin)\n", "1"),
    ];
    assert_both_oracles_refuse(
        "removed_spellings_refusal.pdx",
        None,
        &cases[..cases.len() - 1],
    );
    assert_both_print("evaluator_range_begin.pdx", cases[cases.len() - 1].0, "1\n");
}

/// Ruby's Enumerable over runs and groups (#110), on both oracles, the
/// expected lines Ruby 4.0.9's: `chunk` with its nil, `:_separator`, and
/// `:_alone` answers; `chunk_while` and `slice_when` asked of each
/// neighbouring pair; `slice_before` and `slice_after`; `each_cons`
/// answering the finished array (ADR 0055); `group_by` in first-seen order;
/// `filter_map` dropping nil and false; `minmax_by`; a hash walking as its
/// pairs. The refusals are the seed's sentences, Ruby's where it has one.
#[test]
fn enumerable_runs_and_groups_match_ruby() {
    assert_both_print(
        "evaluator_runs_and_groups.pdx",
        "p([1, 2, 3, 2, 1].chunk { |x| x == 2 ? nil : 1 })\np([1, 2, 3, 2, 1].chunk { |x| x < 2 ? :_alone : false })\np([1, 2, 3, 3, 2, 1].chunk { |x| x == 2 ? :_separator : 1 })\np([1, 2, 3, 2, 3, 2, 1].chunk { |x| x < 3 })\np([10, 9, 7, 6, 4, 3, 2, 1].chunk_while { |left, right| left - 1 == right })\np([10, 9, 7, 6, 4, 3, 2, 1].slice_when { |left, right| left - 1 != right })\np([1].chunk_while { |left, right| false })\np([].slice_when { |left, right| true })\np([7, 6, 5, 4, 3, 2, 1].slice_before { |x| x == 6 || x == 2 })\np([7, 6, 5, 4, 3, 2, 1].slice_after { |x| x == 6 || x == 2 })\np([7, 6, 5].slice_after { |x| true })\np([4, 3, 2, 1].each_cons(3))\np([4, 3, 2, 1].each_cons(5))\np([\"foo\", \"bar\", \"baz\"].group_by { |word| word[0] })\np([].group_by { |x| x })\np([1, 2, 3, 4, 5, 6, 7, 8].filter_map { |x| x * 2 if x.even? })\np([1, 2].filter_map { |x| false })\np([\"1\", \"2\", \"3\"].minmax_by { |x| x.to_i })\np([].minmax_by { |x| x })\np({one: 1, two: 2, three: 3}.filter_map { |name, number| name if number.odd? })\nmutable seen = []\n[1, 2, 3].chunk_while { |left, right| seen = seen + [[left, right]]; true }\np(seen)\np((1..4).group_by { |x| x.odd? })\n",
        "[[1, [1]], [1, [3]], [1, [1]]]\n[[:_alone, [1]], [false, [2, 3, 2]], [:_alone, [1]]]\n[[1, [1]], [1, [3, 3]], [1, [1]]]\n[[true, [1, 2]], [false, [3]], [true, [2]], [false, [3]], [true, [2, 1]]]\n[[10, 9], [7, 6], [4, 3, 2, 1]]\n[[10, 9], [7, 6], [4, 3, 2, 1]]\n[[1]]\n[]\n[[7], [6, 5, 4, 3], [2, 1]]\n[[7, 6], [5, 4, 3, 2], [1]]\n[[7], [6], [5]]\n[[4, 3, 2], [3, 2, 1]]\n[]\n{\"f\" => [\"foo\"], \"b\" => [\"bar\", \"baz\"]}\n{}\n[4, 8, 12, 16]\n[]\n[\"1\", \"3\"]\n[nil, nil]\n[:one, :three]\n[[1, 2], [2, 3]]\n{true => [1, 3], false => [2, 4]}\n",
    );
    let cases = [
        (
            "p([1, 2].each_cons(0))\n",
            "each_cons takes a positive size, got 0",
        ),
        (
            "p([1].chunk { |x| :_bad })\n",
            "symbols beginning with an underscore are reserved",
        ),
        (
            "p([1, 2].chunk_while { |a, b| 5 })\n",
            "chunk_while's block must answer true or false, got 5",
        ),
    ];
    assert_both_oracles_refuse("runs_and_groups_refusal.pdx", None, &cases);
}

/// Pattern arguments take the `when` rule (ADR 0066), on both oracles, the
/// expected lines Ruby 4.0.9's: a range covers, anything else asks `==`,
/// through the predicates, grep, grep_v, and the slices; a pattern beside
/// a block refuses.
#[test]
fn pattern_arguments_match_ruby_on_both_oracles() {
    assert_both_print(
        "evaluator_pattern_arguments.pdx",
        "p([1, 2.0, 3].all?(1..3))\np([1, 2, 3].any?(2))\np([\"a\", \"b\"].grep(\"a\"))\np([1, 2, 3, 4, 5, 6, 7, 8].grep(3..7))\np([1, 2, 3, 4, 5, 6, 7, 8].grep(3..7) { |x| x + 1 })\np([1, 2, 3].grep_v(2))\np([1, 2, 3].grep_v(2) { |x| x * 10 })\np([7, 6, 5, 4, 3, 2, 1].slice_before(6))\np([7, 6, 5, 4, 3, 2, 1].slice_after(6))\np([7, 6, 5, 4, 3, 2, 1].slice_before(4..6))\np([1, 2, 3].none?(4..9))\np([1, 2, 2].one?(2))\np([].all?(1))\np([].one?(1))\np([:a, :b].grep(:a))\np({a: 1, b: 2}.any?([:a, 1]))\n",
        "true\ntrue\n[\"a\"]\n[3, 4, 5, 6, 7]\n[4, 5, 6, 7, 8]\n[1, 3]\n[10, 30]\n[[7], [6, 5, 4, 3, 2, 1]]\n[[7, 6], [5, 4, 3, 2, 1]]\n[[7], [6], [5], [4, 3, 2, 1]]\ntrue\nfalse\ntrue\nfalse\n[:a]\ntrue\n",
    );
    let cases = [(
        "p([1, 2].all?(1) { true })\n",
        "'all?' takes a pattern or a block, not both",
    )];
    assert_both_oracles_refuse("pattern_argument_refusal.pdx", None, &cases);
}

/// Randomness, Ruby's both (ADR 0065), on both oracles: every seeded
/// number CRuby's — `rand`, `rand(n)`, `rand(range)`, `shuffle` and
/// `sample` with `random:`, `srand` — and the refusals of a generator's
/// restrictive `rand` and a stray keyword.
#[test]
fn randomness_matches_cruby_on_both_oracles() {
    assert_both_print(
        "evaluator_random.pdx",
        "dice = Random.new(42)\np((1..5).map { dice.rand(10) })\np(Random.new(42).rand)\np(Random.new(42).rand(1.5))\np(Random.new(42).rand(1..6))\np(Random.new(1099511627776).rand(10))\np(Random.new(-42).rand(10))\np(%w[a b c].shuffle(random: Random.new(1)))\np((0..10).to_a.shuffle(random: Random.new(10)))\np([1, 2, 3, 4, 5].sample(random: Random.new(42)))\np([1, 2, 3, 4, 5].sample(3, random: Random.new(42)))\np([1, 2, 3, 4, 5].sample(5, random: Random.new(42)))\nsrand(123)\np(%w[a b c d e f g h i j k].shuffle)\np(srand(7))\np(Random.new(42) == Random.new(42))\np(inspect(Random.new(42)))\np([].sample)\np(rand(1.5))\n",
        "[6, 3, 7, 4, 6]\n0.3745401188473625\n0.5618101782710437\n4\n1\n6\n[\"a\", \"c\", \"b\"]\n[2, 6, 8, 5, 7, 10, 3, 1, 0, 4, 9]\n4\n[4, 1, 5]\n[4, 1, 5, 2, 3]\n[\"a\", \"e\", \"f\", \"h\", \"i\", \"j\", \"d\", \"b\", \"g\", \"k\", \"c\"]\n123\ntrue\n\"Random.new(42)\"\nnil\n0\n",
    );
    let cases = [
        ("p(Random.new(42).rand(0))\n", "invalid argument - 0"),
        ("p(Random.new(42).rand(-2.5))\n", "invalid argument - -2.5"),
        (
            "p([1, 2].shuffle(seed: 5))\n",
            "'shuffle' takes one keyword, random:, got seed:",
        ),
        (
            "p([1, 2].sample(random: 5))\n",
            "'random:' takes a Random, got 5",
        ),
        ("p([1, 2].sample(-1))\n", "negative sample number"),
    ];
    assert_both_oracles_refuse("random_refusal.pdx", None, &cases);
}

/// A hash has no default (ADR 0063): `Hash.new` bare is `{}` on both
/// oracles; a default value or block, and `default` and `default_proc`,
/// refuse naming the or-guard.
#[test]
fn hash_new_and_the_no_default_refusals_on_both_oracles() {
    assert_both_print(
        "evaluator_hash_new.pdx",
        "p(Hash.new)\np(Hash.new.size)\np(Hash.new == {})\n",
        "{}\n0\ntrue\n",
    );
    let cases = [
        (
            "p(Hash.new(0))\n",
            "'Hash.new(0)' gives a hash a default, which Portland does not have — a lookup answers a maybe; write 'hash[key] or 0'",
        ),
        (
            "p(Hash.new { |hash, key| 1 })\n",
            "'Hash.new { }' gives a hash a default, which Portland does not have — a lookup answers a maybe; write 'hash[key] or fallback'",
        ),
        (
            "p({a: 1}.default)\n",
            "'default' has no Portland meaning — a hash has no default (ADR 0063); a lookup answers a maybe, so write 'hash[key] or fallback'",
        ),
        ("p(Hash.new(1, 2))\n", "Hash.new takes no arguments, got 2"),
    ];
    assert_both_oracles_refuse("hash_default_refusal.pdx", None, &cases);
}

/// A struct's fields are names only (ADR 0062): indexing by name or
/// position, and `dig`, `values_at`, `deconstruct_keys`, refuse naming the
/// field spelling on both oracles; `to_h` carries the dynamic case.
#[test]
fn struct_fields_are_names_only_on_both_oracles() {
    let car =
        "struct Car\n  make\n  model\nend\ncar = Car.new(make: \"Honda\", model: \"Accord\")\n";
    assert_both_print(
        "evaluator_struct_to_h_lookup.pdx",
        &format!("{car}p(car.to_h[:make])\np(car.to_a[1])\n"),
        "\"Honda\"\n\"Accord\"\n",
    );
    let symbol = format!("{car}p(car[:make])\n");
    let text = format!("{car}p(car[\"make\"])\n");
    let position = format!("{car}p(car[0])\n");
    let dig = format!("{car}p(car.dig(:make))\n");
    let values_at = format!("{car}p(car.values_at(0))\n");
    let cases = [
        (
            symbol.as_str(),
            "a Car is read by its field names, not indexed — write '.make', or 'to_h[name]' for a name decided at runtime",
        ),
        (
            text.as_str(),
            "a Car is read by its field names, not indexed — write '.make', or 'to_h[name]' for a name decided at runtime",
        ),
        (
            position.as_str(),
            "a Car is read by its field names, not by position — write the field, or 'to_a[0]'",
        ),
        (
            dig.as_str(),
            "'dig' is not a Car's — its fields are read by their bare names; for a name decided at runtime, write 'to_h.dig'",
        ),
        (
            values_at.as_str(),
            "'values_at' is not a Car's — its fields are read by their bare names; for a name decided at runtime, write 'to_h.values_at'",
        ),
    ];
    assert_both_oracles_refuse("struct_lookup_refusal.pdx", None, &cases);
}

/// `to_i` by Ruby's rule (ADR 0061) on both oracles, the expected lines
/// Ruby 4.0.9's; an illegal base refuses in Ruby's words and a number past
/// 64 bits in the seed's.
#[test]
fn to_i_matches_ruby_and_refuses_on_both_oracles() {
    assert_both_print(
        "evaluator_to_i.pdx",
        "p(\"_123\".to_i)\np(\"1_2_3asdf\".to_i)\np(\"0_0_010\".to_i(2))\np(\"010__1\".to_i(2))\np(\" \\t\\n123\".to_i)\np(\"++2\".to_i)\np(\"+0d56\".to_i)\np(\"-hello_world\".to_i(32))\np(\"5e10\".to_i)\np(\"01778\".to_i(0))\np(\"-0b112\".to_i(0))\np(\"0xFAZ\".to_i(0))\np(\"0b11\".to_i(8))\np(\"0b11\".to_i(16))\np(\"0b-1\".to_i(2))\np(\"\".to_i)\np(\"-\".to_i)\np(\"1__2\".to_i)\np(\"12_\".to_i)\np(\"08\".to_i(0))\np(\"0_8\".to_i(8))\n",
        "0\n123\n2\n2\n123\n0\n56\n-18306744\n5\n127\n-3\n250\n0\n2833\n0\n0\n0\n1\n12\n0\n0\n",
    );
    let cases = [
        ("p(\"\".to_i(1))\n", "invalid radix 1"),
        ("p(\"\".to_i(37))\n", "invalid radix 37"),
        (
            "p(\"99999999999999999999\".to_i)\n",
            "to_i overflows a 64-bit integer on \"99999999999999999999\" — integers are 64-bit here (#156)",
        ),
    ];
    assert_both_oracles_refuse("to_i_refusal.pdx", None, &cases);
}

/// A collection's `to_s` is its `inspect` (ADR 0060), on both oracles, the
/// expected lines Ruby 4.0.9's; `join` still renders elements by their
/// own `to_s`.
#[test]
fn collection_to_s_is_inspect_on_both_oracles() {
    assert_both_print(
        "evaluator_collection_to_s.pdx",
        "p([1, \"two\", :a, nil, [2, \"x\"], {a: 1}].to_s)\np(\"#{{a: 1, \"b\" => 2}}\")\nputs([1, \"two\"].to_s)\nputs(\"got #{[1, \"two\"]}\")\np([1, [2, \"x\"]].join(\",\"))\n",
        "\"[1, \\\"two\\\", :a, nil, [2, \\\"x\\\"], {a: 1}]\"\n\"{a: 1, \\\"b\\\" => 2}\"\n[1, \"two\"]\ngot [1, \"two\"]\n\"1,2,x\"\n",
    );
}

/// Ruby's bit math as named methods (ADR 0003, locked by #157), the
/// expected lines Ruby 4.0.9's answers to the operator forms; a shift past
/// 64 bits, a negative bit_count, and the `^` and `>>` glyphs refuse on
/// both oracles.
#[test]
fn bit_methods_match_ruby_and_the_glyphs_refuse_on_both_oracles() {
    assert_both_print(
        "evaluator_bits.pdx",
        "p(256.bit_and(16))\np(-12.bit_and(-13))\np(-5.bit_or(3))\np(-1.bit_xor(1))\np(1221.bit_not)\np(1.shift_left(33))\np(-2.shift_left(-1))\np(-7.shift_left(-64))\np(-42.shift_right(2))\np(-1.shift_right(-1))\np(3.shift_right(64))\np(-3.shift_right(64))\np(-5.bit_length)\np(-0x101.bit_length)\np(0xff.bit_count)\np(-1[100])\np(5[-1])\np(0b101[2])\np(0b10000010.anybits?(0b00101100))\np(42.nobits?(42))\n",
        "0\n-16\n-5\n-2\n-1222\n8589934592\n-1\n-1\n-11\n-2\n0\n-1\n3\n9\n8\n1\n0\n1\nfalse\nfalse\n",
    );
    let cases = [
        (
            "p(1.shift_left(64))\n",
            "shift_left by 64 overflows a 64-bit integer — integers are 64-bit here (#156)",
        ),
        (
            "p(-1.bit_count)\n",
            "bit_count takes a non-negative integer, got -1",
        ),
        (
            "p(3 ^ 1)\n",
            "'^' is a bitwise operator, which is out of the grammar (ADR 0003) — write 'bit_xor'",
        ),
        (
            "p(8 >> 1)\n",
            "'>>' is a bitwise operator, which is out of the grammar (ADR 0003) — write 'shift_right'",
        ),
    ];
    assert_both_oracles_refuse("bits_refusal.pdx", None, &cases);
}

/// `eql?` on every value (ADR 0059), the expected lines Ruby 4.0.9's: same
/// kind and same value, no promotion, element by element; and `hash`
/// refusing with its sentence on both oracles.
#[test]
fn eql_matches_ruby_and_hash_refuses_on_both_oracles() {
    assert_both_print(
        "evaluator_eql.pdx",
        "p(1.eql?(1.0))\np(1.0.eql?(1.0))\np(0.0.eql?(-0.0))\np([1, 2].eql?([1, 2.0]))\np({1 => 1}.eql?({1.0 => 1}))\np((0..1).eql?(0..1))\np(\"a\".eql?(\"a\"))\np(:a.eql?(:a))\np(nil.eql?(nil))\np((1..).eql?(1..))\np((1..).eql?(1...))\np(1.eql?(1))\np((0.0 / 0.0).eql?(0.0 / 0.0))\np([1, [2]].eql?([1, [2]]))\np(true.eql?(true))\np(\"a\".eql?(:a))\n",
        "false\ntrue\ntrue\nfalse\nfalse\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\ntrue\nfalse\ntrue\ntrue\nfalse\n",
    );
    let cases = [(
        "p(\"a\".hash)\n",
        "'hash' has no Portland meaning — a value is a hash key by 'eql?', and its digest is never exposed (ADR 0059)",
    )];
    assert_both_oracles_refuse("hash_refusal.pdx", None, &cases);
}

/// `Integer#step` (#109) and Ruby 4.1's `Range#clamp` (#111) on both
/// oracles — the step rows Ruby 4.0.9's, the clamp rows upstream's spec —
/// and a symbol's inspect keeping its quotes beyond ASCII (#139).
#[test]
fn integer_step_and_range_clamp_match_ruby() {
    assert_both_print(
        "evaluator_step_clamp.pdx",
        "p(1.step(10, 3))\np(5.step(1, -2))\np(2.step(1))\np(1.step(5))\np(1.step(5, 2) { |x| puts(x) })\np((1..10).clamp(3, 7))\np((..10).clamp(3, 7))\np((1..5).clamp(3...7))\np((1...10).clamp(3, 10))\np((1..10).clamp(3...10))\np((0...).clamp(0, 10))\np((1..10).clamp(...7))\np((1...).clamp(3...))\np((1..10).clamp(3, 3))\np((1..10).clamp(20, 30))\np((1..10).clamp(-10, 0))\np((1..).clamp(..0))\np(inspect(:\"ê\"))\np(inspect(:fred?))\n",
        "[1, 4, 7, 10]\n[5, 3, 1]\n[]\n[1, 2, 3, 4, 5]\n1\n3\n5\n1\n3..7\n3..7\n3..5\n3...10\n3...10\n0..10\n1...7\n3...\n3..3\n20...20\n0...0\n0...0\n\":\\\"ê\\\"\"\n\":fred?\"\n",
    );
    let cases = [
        ("p(1.step(5, 0))\n", "step can't be 0"),
        (
            "p((1..3).clamp(2, 1))\n",
            "'clamp' takes the low bound first, got 2 then 1",
        ),
    ];
    assert_both_oracles_refuse("step_clamp_refusal.pdx", None, &cases);
}

/// `overlap?` (#111): whether two ranges share an element, Ruby's rule
/// (4.0.9, the expected lines) — an empty range overlaps nothing, an
/// excluded end does not reach, and an open end reaches everything on its
/// side. A non-range argument refuses in Ruby's words.
#[test]
fn range_overlap_matches_ruby() {
    assert_both_print(
        "evaluator_range_overlap.pdx",
        "p((0..2).overlap?(1..3))\np((1..3).overlap?(0..2))\np((0..2).overlap?(0..2))\np((0..3).overlap?(1..2))\np((0..4).overlap?(4..10))\np((0..2).overlap?(3..4))\np((0..2).overlap?(-4..-1))\np((0..2).overlap?(..3))\np((0..2).overlap?(..0))\np((0..2).overlap?(2..))\np((0..).overlap?(2..))\np((..0).overlap?(..2))\np((0...2).overlap?(2..4))\np((0..2).overlap?(2...2))\np((0...0).overlap?(0..1))\np((3..1).overlap?(0..5))\np((0..2).overlap?(1...1))\n",
        "true\ntrue\ntrue\ntrue\ntrue\nfalse\nfalse\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\nfalse\nfalse\nfalse\nfalse\n",
    );
    let cases = [(
        "p((0..2).overlap?(1))\n",
        "wrong argument type Integer (expected Range)",
    )];
    assert_both_oracles_refuse("range_overlap_refusal.pdx", None, &cases);
}

/// A range's own answers (#111), Ruby's (4.0.9, the expected lines):
/// `begin` and `end` — `end` legal after a dot, as `next` is — a maybe
/// where the range is open; `exclude_end?`; `cover?` and `member?` as
/// `include?`; `entries` as `to_a`; bare `first` and `last` the ends
/// themselves, so `(0...0).first` is 0; and `each`, `each_with_index`, and
/// `reverse_each` answering the range. A bare `first` of a beginless range
/// refuses in Ruby's words.
#[test]
fn a_ranges_own_answers_match_ruby() {
    assert_both_print(
        "evaluator_range_own.pdx",
        "p((1..5).exclude_end?)\np((1...5).exclude_end?)\np((1..5).begin)\np((1..5).end)\np((1...5).end)\np((1..).end)\np((..5).begin)\np((1..5).cover?(3))\np((1..5).cover?(6))\np((1..5).member?(5))\np((1..5).entries)\np((1..3).reverse_each { |number| number })\np((1..3).each_with_index { |number, index| number })\np((1..3).each { |number| number })\np((0...0).first)\np((5..1).last)\np((1..5).first)\np((1..5).last)\n",
        "false\ntrue\n1\n5\n5\nnil\nnil\ntrue\nfalse\ntrue\n[1, 2, 3, 4, 5]\n1..3\n1..3\n1..3\n0\n1\n1\n5\n",
    );
    let cases = [
        (
            "p((..1).first)\n",
            "cannot get the first element of beginless range",
        ),
        (
            "p((1..).last)\n",
            "cannot get the last element of endless range",
        ),
    ];
    assert_both_oracles_refuse("range_ends_refusal.pdx", None, &cases);
}

/// A hash's pairs by lookup and as a list, and the subset comparisons
/// (#105): `assoc` and `rassoc` ask Ruby's `==` and answer a maybe pair,
/// `flatten` lays the pairs out to a depth, and `<=`, `<`, `>=`, `>` ask
/// whether one hash's pairs all sit in the other (Ruby 4.0.9, the expected
/// lines). A comparison against a non-hash refuses as any mismatched
/// operator does.
#[test]
fn hash_pairs_and_subsets_match_ruby() {
    assert_both_print(
        "evaluator_hash_pairs_subsets.pdx",
        "table = {apple: :green, orange: :orange, grape: :green, banana: :yellow}\np(table.assoc(:grape))\np(table.assoc(:banana))\np(table.assoc(:green))\np({1.0 => :value}.assoc(1))\np(table.rassoc(:green))\np(table.rassoc(:yellow))\np(table.rassoc(:banana))\np({key: 1.0}.rassoc(1))\np({plato: :greek, witgenstein: [:austrian, :british], russell: :welsh}.flatten)\np({plato: :greek, witgenstein: [:austrian, :british], russell: :welsh}.flatten(2))\np({}.flatten)\np({a: 1} <= {a: 1, b: 2})\np({a: 1} < {a: 1, b: 2})\np({a: 1} < {a: 1})\np({a: 1} <= {a: 1})\np({a: 1, b: 2} >= {a: 1})\np({a: 1, b: 2} > {a: 1})\np({a: 1} > {a: 1})\np({a: 1} <= {a: 2})\np({a: 1} <= {b: 1})\np({a: 1.0} <= {a: 1})\n",
        "[:grape, :green]\n[:banana, :yellow]\nnil\n[1.0, :value]\n[:apple, :green]\n[:banana, :yellow]\nnil\n[:key, 1.0]\n[:plato, :greek, :witgenstein, [:austrian, :british], :russell, :welsh]\n[:plato, :greek, :witgenstein, :austrian, :british, :russell, :welsh]\n[]\ntrue\ntrue\nfalse\ntrue\ntrue\ntrue\nfalse\nfalse\nfalse\ntrue\n",
    );
    let cases = [("p({a: 1} < 1)\n", "cannot apply '<' to ")];
    assert_both_oracles_refuse("hash_subset_refusal.pdx", None, &cases);
}

/// Symbols order by their names, as Ruby's do (4.0.9, the expected lines),
/// on both implementations — the seed had refused `:a <=> :b` while the
/// hosted evaluator ordered its tagged-array shape, so an array of
/// symbol-keyed pairs sorted on one and not the other (#105).
#[test]
fn symbols_order_by_name() {
    assert_both_print(
        "evaluator_symbol_ordering.pdx",
        "p(:a <=> :b)\np(:b <=> :a)\np(:a <=> :a)\np([:b, :a, :c].sort)\np(:a < :b)\np(:b >= :a)\np([[:b, 2], [:a, 1]].sort)\np([:b, :a].min)\n",
        "-1\n1\n0\n[:a, :b, :c]\ntrue\ntrue\n[[:a, 1], [:b, 2]]\n:a\n",
    );
}

/// A hash's own methods (#105), answering as Ruby's do (4.0.9, the
/// expected lines): `select`, `filter`, and `reject` answer a hash and hand
/// a one-parameter block the key; `transform_keys` and `transform_values`
/// rewrite one side; `to_h` with a block rebuilds from pairs; `invert`,
/// `compact`, `slice`, `except`, `has_value?`/`value?`, `key`, `values_at`,
/// `each_key`, and `each_value`.
#[test]
fn a_hashs_own_methods_match_ruby() {
    assert_both_print(
        "evaluator_hash_own.pdx",
        "table = {\"a\" => 1, \"b\" => 2, \"c\" => 3}\np(table.select { |key, value| value > 1 })\np(table.filter { |key, value| value < 3 })\np(table.reject { |key, value| value > 1 })\np(table.select { |pair| pair == \"a\" })\np(table.transform_values { |value| value * 10 })\np(table.transform_keys { |key| key.upcase })\np(table.invert)\np(table.to_h)\np(table.to_h { |key, value| [value, key] })\np(table.compact)\np({\"a\" => nil, \"b\" => 1}.compact)\np(table.slice(\"a\", \"c\", \"z\"))\np(table.except(\"b\"))\np(table.has_value?(2))\np(table.value?(9))\np(table.key(2))\np(table.key(9))\np(table.values_at(\"c\", \"a\", \"z\"))\np(table.each_key { |key| key })\np(table.each_value { |value| value })\ntable.each_key { |key| puts(key) }\ntable.each_value { |value| puts(value) }\np({}.select { |key, value| true })\n",
        "{\"b\" => 2, \"c\" => 3}\n{\"a\" => 1, \"b\" => 2}\n{\"a\" => 1}\n{\"a\" => 1}\n{\"a\" => 10, \"b\" => 20, \"c\" => 30}\n{\"A\" => 1, \"B\" => 2, \"C\" => 3}\n{1 => \"a\", 2 => \"b\", 3 => \"c\"}\n{\"a\" => 1, \"b\" => 2, \"c\" => 3}\n{1 => \"a\", 2 => \"b\", 3 => \"c\"}\n{\"a\" => 1, \"b\" => 2, \"c\" => 3}\n{\"b\" => 1}\n{\"a\" => 1, \"c\" => 3}\n{\"a\" => 1, \"c\" => 3}\ntrue\nfalse\n\"b\"\nnil\n[3, 1, nil]\n{\"a\" => 1, \"b\" => 2, \"c\" => 3}\n{\"a\" => 1, \"b\" => 2, \"c\" => 3}\na\nb\nc\n1\n2\n3\n{}\n",
    );
}

/// A hash walks as its pairs (#105): Ruby's Enumerable over a hash yields
/// `[key, value]`, spread by a two-parameter block (ADR 0057), and
/// `each_with_index` and `reverse_each` answer the hash itself, as Ruby's
/// do (4.0.9, the expected lines). Arrays take `count` with a block too.
#[test]
fn a_hash_walks_as_its_pairs() {
    assert_both_print(
        "evaluator_hash_walks.pdx",
        "table = {\"a\" => 1, \"b\" => 2, \"c\" => 3}\np(table.map { |key, value| \"#{key}=#{value}\" })\np(table.flat_map { |key, value| [key, value] })\np(table.any? { |key, value| value > 2 })\np(table.all? { |key, value| value > 0 })\np(table.none? { |key, value| value > 5 })\np(table.one? { |key, value| value == 2 })\np(table.find { |key, value| value == 2 })\np(table.detect { |key, value| value == 9 })\np(table.find_all { |key, value| value > 1 })\np(table.count)\np(table.count { |key, value| value.odd? })\np(table.sum { |key, value| value })\np(table.min_by { |key, value| -value })\np(table.max_by { |key, value| value })\np(table.sort_by { |key, value| -value })\np(table.partition { |key, value| value > 1 })\np(table.first)\np(table.first(2))\np(table.sort)\np(table.min)\np(table.max)\np(table.take(1))\np(table.drop(2))\np(table.take_while { |key, value| value < 3 })\np(table.zip([7, 8, 9]))\np(table.reduce(0) { |total, pair| total + pair.last })\np(table.uniq)\np(table.minmax)\np(table.each_with_index { |pair, index| pair })\np(table.reverse_each { |key, value| key })\ntable.each_with_index { |pair, index| puts(\"#{pair.first}#{index}\") }\ntable.reverse_each { |key, value| puts(key) }\np([1, 2, 3].count { it.odd? })\n",
        "[\"a=1\", \"b=2\", \"c=3\"]\n[\"a\", 1, \"b\", 2, \"c\", 3]\ntrue\ntrue\ntrue\ntrue\n[\"b\", 2]\nnil\n[[\"b\", 2], [\"c\", 3]]\n3\n2\n6\n[\"c\", 3]\n[\"c\", 3]\n[[\"c\", 3], [\"b\", 2], [\"a\", 1]]\n[[[\"b\", 2], [\"c\", 3]], [[\"a\", 1]]]\n[\"a\", 1]\n[[\"a\", 1], [\"b\", 2]]\n[[\"a\", 1], [\"b\", 2], [\"c\", 3]]\n[\"a\", 1]\n[\"c\", 3]\n[[\"a\", 1]]\n[[\"c\", 3]]\n[[\"a\", 1], [\"b\", 2]]\n[[[\"a\", 1], 7], [[\"b\", 2], 8], [[\"c\", 3], 9]]\n6\n[[\"a\", 1], [\"b\", 2], [\"c\", 3]]\n[[\"a\", 1], [\"c\", 3]]\n{\"a\" => 1, \"b\" => 2, \"c\" => 3}\n{\"a\" => 1, \"b\" => 2, \"c\" => 3}\na0\nb1\nc2\nc\nb\na\n2\n",
    );
}

/// The builtin types carry Ruby's type functions (ADR 0058, #159):
/// `Array.new` bare, by count, by count and fill, by count and block, or
/// from an array; `Integer.sqrt` exactly, past where a float would round
/// (Ruby 4.0.9, the expected lines). A negative count or a negative
/// radicand refuses in Ruby's words; a fill beside a block, or an argument
/// of the wrong kind, refuses naming it.
#[test]
fn builtin_type_functions_match_ruby() {
    assert_both_print(
        "evaluator_builtin_type_functions.pdx",
        "p(Array.new)\np(Array.new(3))\np(Array.new(3, 0))\np(Array.new(2, \"x\"))\np(Array.new(3) { |index| index * 2 })\np(Array.new(0) { 1 })\np(Array.new([4, 5, 6]))\np(Integer.sqrt(24))\np(Integer.sqrt(25))\np(Integer.sqrt(0))\np(Integer.sqrt(9223372036854775807))\n",
        "[]\n[nil, nil, nil]\n[0, 0, 0]\n[\"x\", \"x\"]\n[0, 2, 4]\n[]\n[4, 5, 6]\n4\n5\n0\n3037000499\n",
    );
    let cases = [
        ("p(Array.new(-1))\n", "negative array size"),
        (
            "p(Integer.sqrt(-1))\n",
            "Numerical argument is out of domain - \"isqrt\"",
        ),
        (
            "p(Array.new(\"a\"))\n",
            "Array.new takes a count or an array, got \"a\"",
        ),
        (
            "p(Integer.sqrt(2.5))\n",
            "Integer.sqrt takes an Integer, got 2.5",
        ),
        (
            "p(Array.new(2, 0) { 1 })\n",
            "Array.new takes a fill or a block, not both",
        ),
    ];
    assert_both_oracles_refuse("builtin_type_function_refusal.pdx", None, &cases);
}

/// `System.arguments` (ADR 0068, #176), the floor's first member: the
/// strings the program was started with, on both oracles — the hosted run
/// is handed them after the program's own path, and answers the same list
/// the seed does. Handed none, the list is empty; handed an argument, the
/// member refuses by count. The bare `argv` placeholder is retired, and
/// names the member in its refusal on both oracles.
#[test]
fn system_arguments_on_both_oracles() {
    let sample = std::env::temp_dir().join("system_arguments.pdx");
    std::fs::write(
        &sample,
        "p(System.arguments)\np(System.arguments.first)\np(System.arguments.length)\n",
    )
    .unwrap();
    let expected = "[\"alpha\", \"beta\"]\n\"alpha\"\n2\n";
    let direct = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&sample)
        .arg("alpha")
        .arg("beta")
        .output()
        .expect("failed to run pdx");
    assert!(direct.status.success(), "the seed failed to run");
    assert_eq!(String::from_utf8(direct.stdout).unwrap(), expected);
    let hosted = within_seconds(20, "system_arguments.pdx", || {
        Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(portland_run())
            .arg(&sample)
            .arg("alpha")
            .arg("beta")
            .output()
            .expect("failed to run pdx")
    });
    assert!(hosted.status.success(), "the hosted run failed");
    assert_eq!(String::from_utf8(hosted.stdout).unwrap(), expected);

    assert_both_print("system_arguments_none.pdx", "p(System.arguments)\n", "[]\n");
    assert_both_oracles_refuse(
        "system_arguments_refusal.pdx",
        None,
        &[
            (
                "p(System.arguments(1))\n",
                "System.arguments takes 0 arguments, got 1",
            ),
            ("p(System)\n", "'System' is not defined"),
            (
                "p(argv)\n",
                "'argv' is spelled 'System.arguments' here — the floor module's first member (ADR 0068)",
            ),
        ],
    );
    // A local may wear the retired name; only the bare call is gone.
    assert_both_print("argv_as_a_local.pdx", "argv = 3\np(argv)\n", "3\n");
}

/// `System.read_file` (ADR 0068, #176): one whole file as a string, or a
/// failure naming the path and the OS's reason (ADR 0027), on both oracles.
/// The wrong count or kind of argument refuses naming it, where the bare
/// placeholder only ever said the name was undefined.
#[test]
fn system_read_file_on_both_oracles() {
    let haiku = std::env::temp_dir().join("system_read_file_haiku.txt");
    std::fs::write(&haiku, "rose city\nteal carpet\n").unwrap();
    let source = format!(
        "p(System.read_file({haiku:?}))\np(System.read_file(\"/nonexistent/file.txt\"))\np(System.read_file(\"/nonexistent/file.txt\").failure?)\n"
    );
    assert_both_print(
        "system_read_file.pdx",
        &source,
        "\"rose city\\nteal carpet\\n\"\nfailure(\"System.read_file \\\"/nonexistent/file.txt\\\": No such file or directory (os error 2)\")\ntrue\n",
    );
    assert_both_oracles_refuse(
        "system_read_file_refusal.pdx",
        None,
        &[
            (
                "p(System.read_file)\n",
                "System.read_file takes 1 argument, got 0",
            ),
            (
                "p(System.read_file(1))\n",
                "System.read_file takes a String, got 1",
            ),
            (
                "p(read_file(\"haiku.txt\"))\n",
                "'read_file' is spelled 'System.read_file' here — the floor module's second member (ADR 0068)",
            ),
        ],
    );
}

/// `System.write_file` (ADR 0068, #176): the whole file replaced, answering
/// the bytes written as Ruby's `File.write` does (4.0.9: 11 for "teal
/// carpet"), or a failure naming the path and the OS's reason — so `or`
/// reads the same on a write as on a read, where the bare placeholder
/// produced no value on success and broke the or-guard. Both oracles.
#[test]
fn system_write_file_on_both_oracles() {
    let target = std::env::temp_dir().join("system_write_file_target.txt");
    let _ = std::fs::remove_file(&target);
    let source = format!(
        "p(System.write_file({target:?}, \"teal carpet\"))\np(System.read_file({target:?}))\nwritten = System.write_file({target:?}, \"rose\") or panic \"unreachable\"\np(written)\np(System.read_file({target:?}))\np(System.write_file(\"/nonexistent/dir/file.txt\", \"x\"))\np(System.write_file(\"/nonexistent/dir/file.txt\", \"x\").failure?)\n"
    );
    assert_both_print(
        "system_write_file.pdx",
        &source,
        "11\n\"teal carpet\"\n4\n\"rose\"\nfailure(\"System.write_file \\\"/nonexistent/dir/file.txt\\\": No such file or directory (os error 2)\")\ntrue\n",
    );
    assert_both_oracles_refuse(
        "system_write_file_refusal.pdx",
        None,
        &[
            (
                "p(System.write_file(\"a\"))\n",
                "System.write_file takes 2 arguments, got 1",
            ),
            (
                "p(System.write_file(1, \"a\"))\n",
                "System.write_file takes two Strings, got 1 and \"a\"",
            ),
            (
                "write_file(\"a.txt\", \"x\")\n",
                "'write_file' is spelled 'System.write_file' here — the floor module's third member (ADR 0068)",
            ),
        ],
    );
}

/// `System.write_standard_output` and `System.write_standard_error` (ADR
/// 0068, #176): the text as given, no newline added, answering the bytes
/// written, on both oracles — and the hosted `puts` and `p` are now spelled
/// over the first, so a guest's output is still byte-identical to the seed's.
#[test]
fn system_standard_streams_on_both_oracles() {
    assert_both_print(
        "system_standard_streams.pdx",
        "System.write_standard_output(\"rose \")\nSystem.write_standard_output(\"city\\n\")\np(System.write_standard_output(\"teal\\n\"))\np(System.write_standard_error(\"\"))\nputs\nputs \"after\"\n",
        "rose city\nteal\n5\n0\n\nafter\n",
    );
    let sample = std::env::temp_dir().join("system_standard_error.pdx");
    std::fs::write(
        &sample,
        "count = System.write_standard_error(\"to stderr\\n\")\nputs count\n",
    )
    .unwrap();
    for hosted in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pdx"));
        if hosted {
            command.arg(portland_run());
        }
        let output = command.arg(&sample).output().expect("failed to run pdx");
        assert!(output.status.success(), "hosted {hosted}: failed to run");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "10\n",
            "hosted {hosted}: stdout"
        );
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "to stderr\n",
            "hosted {hosted}: stderr"
        );
    }
    assert_both_oracles_refuse(
        "system_standard_streams_refusal.pdx",
        None,
        &[
            (
                "System.write_standard_output(1)\n",
                "System.write_standard_output takes a String, got 1",
            ),
            (
                "System.write_standard_error\n",
                "System.write_standard_error takes 1 argument, got 0",
            ),
        ],
    );
}

/// The rest of the first wave (ADR 0064, ADR 0068, #176) on both oracles:
/// the two clocks in whole nanoseconds — the wall clock past 2023 and the
/// monotonic clock never stepping back — entropy as integers 0–255 in the
/// count asked for (past getentropy's 256-per-call ceiling too), and
/// `append_file` adding to a file's end, creating it, answering the bytes.
#[test]
fn system_first_wave_on_both_oracles() {
    assert_both_print(
        "system_clocks_and_entropy.pdx",
        "p(System.wall_clock_time > 1700000000000000000)\nbefore = System.monotonic_time\nafter = System.monotonic_time\np(after >= before)\np(after > 0)\nbytes = System.entropy(16)\np(bytes.length)\np(bytes.all? { it >= 0 && it <= 255 })\np(System.entropy(0))\np(System.entropy(300).length)\n",
        "true\ntrue\ntrue\n16\ntrue\n[]\n300\n",
    );
    // The sample empties the file itself, since both oracles run it in turn.
    let target = std::env::temp_dir().join("system_append_file_target.txt");
    let source = format!(
        "System.write_file({target:?}, \"\")\np(System.append_file({target:?}, \"rose\\n\"))\np(System.append_file({target:?}, \"city\\n\"))\np(System.read_file({target:?}))\np(System.append_file(\"/nonexistent/dir/file.txt\", \"x\"))\n"
    );
    assert_both_print(
        "system_append_file.pdx",
        &source,
        "5\n5\n\"rose\\ncity\\n\"\nfailure(\"System.append_file \\\"/nonexistent/dir/file.txt\\\": No such file or directory (os error 2)\")\n",
    );
    assert_both_oracles_refuse(
        "system_first_wave_refusal.pdx",
        None,
        &[
            (
                "p(System.wall_clock_time(1))\n",
                "System.wall_clock_time takes 0 arguments, got 1",
            ),
            (
                "p(System.monotonic_time(1))\n",
                "System.monotonic_time takes 0 arguments, got 1",
            ),
            (
                "p(System.entropy(\"a\"))\n",
                "System.entropy takes an Integer, got \"a\"",
            ),
            (
                "p(System.entropy(-1))\n",
                "System.entropy takes a byte count of 0 or more, got -1",
            ),
            (
                "p(System.entropy)\n",
                "System.entropy takes 1 argument, got 0",
            ),
            (
                "p(System.append_file(\"a\"))\n",
                "System.append_file takes 2 arguments, got 1",
            ),
            (
                "p(System.append_file(1, \"a\"))\n",
                "System.append_file takes two Strings, got 1 and \"a\"",
            ),
        ],
    );
}

/// Formatting is a function (ADR 0067, #172): `format` and `sprintf` with
/// The five pattern-matching gaps (ADR 0080) on both oracles: hash patterns
/// in every shape, `unless` guards, the AS pattern at any depth,
/// `_`-prefixed names that never bind, and a pin reading a name bound to
/// its left; a duplicate key and a non-symbol key refuse.
#[test]
fn pattern_gaps_on_both_oracles() {
    assert_both_print(
        "pattern_gaps.pdx",
        "config = {name: \"pdx\", port: 8080, tls: true}\n\
         case config\nin {name:, port: Integer => port_number, **rest} then p([name, port_number, rest])\nend\n\
         case config\nin {name: \"other\"} then puts \"no\"\nin {tls: true, **nil} then puts \"closed\"\nin {tls: true} then puts \"open\"\nend\n\
         case {}\nin {} then puts \"empty\"\nend\n\
         case {a: 1}\nin {} then puts \"no\"\nelse puts \"not empty\"\nend\n\
         case [1, 1]\nin [n, ^n] then p n\nend\n\
         case [1, 2]\nin [m, ^m] then puts \"same\"\nelse puts \"differ\"\nend\n\
         case [0, 1, 2]\nin [0, _x, _x] then puts \"wild\"\nend\n\
         case 5\nin Integer => five unless five > 9 then p five\nend\n\
         case [1, [2, 3]]\nin [1, Array => inner] then p inner\nend\n\
         p({k: 1} in {k:})\np k\n",
        "[\"pdx\", 8080, {tls: true}]\nopen\nempty\nnot empty\n1\ndiffer\nwild\n5\n[2, 3]\ntrue\n1\n",
    );
    assert_both_oracles_refuse(
        "pattern_gaps_refusal.pdx",
        None,
        &[
            (
                "case {a: 1}\nin {a: 1, b: 2, a: 3} then 1\nend\n",
                "duplicate key a in a hash pattern",
            ),
            (
                "case {a: 1}\nin {\"a\" => 1} then 1\nend\n",
                "hash patterns take symbol keys",
            ),
        ],
    );
}

/// Rational and Complex on both oracles (ADR 0085, #198): the constructors
/// and the `r` and `i` suffixes, Ruby's contagion, the reduced and
/// canonical answers, `inspect` as Ruby spells it, and the refusals — a
/// zero denominator in Ruby's words, a conversion a complex cannot make.
#[test]
fn rational_and_complex_on_both_oracles() {
    assert_both_print(
        "tower.pdx",
        "p(Rational(6, 4))\np(1.5r)\np(2i)\np(Rational(1, 3) + 1)\np(Rational(1, 3) + 1.0)\np(2 ** -1)\np(1.quo(2))\n\
         p(0.75.to_r)\np(0.333.rationalize(Rational(1, 100)))\np(Rational(5, 2).round)\n\
         p(Complex(1, 2) * Complex(3, 4))\np(Complex(1, 2) / Complex(3, 4))\np(Complex(1, 2) ** -1)\np(Complex(1, 2) ** 0.5)\n\
         p((-8.0) ** (1.0 / 3))\np(Complex(3, 4).abs)\np(Complex(3, 4).polar)\np(Complex(1, Rational(-1, 2)))\n\
         p(Complex(1, 0) == 1)\np(Rational(1, 2) == 0.5)\np([Rational(1, 2), Rational(1, 3)].sum)\np(Complex::I)\n",
        "(3/2)\n(3/2)\n(0+2i)\n(4/3)\n1.3333333333333333\n(1/2)\n(1/2)\n(3/4)\n(1/3)\n3\n(-5+10i)\n((11/25)+(2/25)*i)\n((1/5)-(2/5)*i)\n(1.272019649514069+0.7861513777574233i)\n(1.0+1.7320508075688772i)\n5.0\n[5.0, 0.9272952180016122]\n(1-(1/2)*i)\ntrue\ntrue\n(5/6)\n(0+1i)\n",
    );
    assert_both_oracles_refuse(
        "tower_refusal.pdx",
        None,
        &[
            ("x = Rational(1, 0)\n", "divided by 0"),
            ("x = Rational(1, 3) / 0\n", "divided by 0"),
            (
                "x = Complex(1, 2).to_r\n",
                "can't convert 1+2i into Rational",
            ),
            ("x = Rational()\n", "Rational takes 1 or 2 arguments, got 0"),
            ("x = Complex(\"a\")\n", "Complex takes numbers, got \"a\""),
            (
                "x = 1e3r\n",
                "'1e3r' has an exponent — a rational or imaginary literal takes digits and a point",
            ),
        ],
    );
}

/// `require "name"` on both oracles (ADR 0077, #190): the fixtures' own
/// `lib/` is on the load path, `-I` puts a directory at the front on both
/// drivers, two files answering one name refuse, a name found nowhere
/// refuses naming the path, and a require inside a def or with a computed
/// name refuses naming the top of the file.
#[test]
fn require_by_name_on_both_oracles() {
    let library = format!("{}/tests/fixtures/lib", env!("CARGO_MANIFEST_DIR"));
    let sample = std::env::temp_dir().join("requires_with_flag.pdx");
    std::fs::write(
        &sample,
        "require \"greeting\"\nputs greeting\np require(\"nested/part\")\n",
    )
    .unwrap();
    let direct = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg("-I")
        .arg(&library)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg("-I")
        .arg(&library)
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(
        direct.status.success(),
        "the seed should run with -I: {}",
        String::from_utf8_lossy(&direct.stderr)
    );
    assert!(
        hosted.status.success(),
        "the hosted run should run with -I: {}",
        String::from_utf8_lossy(&hosted.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&direct.stdout),
        "hello by name\ntrue\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&hosted.stdout),
        "hello by name\ntrue\n"
    );

    // Two files answer to `require "twin"` in the fixtures' lib — twin.pdx
    // and twin.rb — so the require refuses and names both (ADR 0077 §2).
    let twin = std::env::temp_dir().join("requires_twin.pdx");
    std::fs::write(&twin, "require \"twin\"\nputs twin\n").unwrap();
    let twin = twin.display().to_string();
    for command in [
        vec!["-I".to_string(), library.clone(), twin.clone()],
        vec![
            portland_run(),
            "-I".to_string(),
            library.clone(),
            twin.clone(),
        ],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .args(&command)
            .output()
            .expect("failed to run pdx");
        assert!(
            !output.status.success(),
            "two files answering 'twin' should refuse"
        );
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(
            said.contains("cannot load 'twin' — both")
                && said.contains("twin.pdx")
                && said.contains("twin.rb"),
            "should name both twins, got: {said}"
        );
    }

    assert_both_oracles_refuse(
        "require_refusal.pdx",
        None,
        &[
            (
                "require \"nope\"\n",
                "cannot load 'nope' — not found on the load path (",
            ),
            (
                "p require_relative(\"nope\")\n",
                "cannot load 'nope' — not found beside ",
            ),
            (
                "def load_it = require \"json\"\nload_it\n",
                "'require' belongs at the top of the file — a program is its require closure, known at build (ADR 0049); move it there",
            ),
            (
                "name = \"json\"\nrequire name\n",
                "'require' takes a string literal — write require \"name\" at the top of the file, so the build sees every file it links",
            ),
        ],
    );
}

/// A refusal that is the checker's alone (ADR 0076 §7): the seed, with no
/// checker, runs the program; `check.pdx` refuses it with the sentence.
fn assert_checker_refuses(name: &str, source: &str, expected: &str) {
    let sample = std::env::temp_dir().join(name);
    std::fs::write(&sample, source).unwrap();
    let direct = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(
        direct.status.success(),
        "{name}: the seed should run {source:?}, got: {}",
        String::from_utf8_lossy(&direct.stderr)
    );
    let checked = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(format!(
            "{}/../compiler/check.pdx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(
        !checked.status.success(),
        "{name}: the checker should refuse {source:?}"
    );
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    assert!(
        said.contains(expected),
        "{name}: the checker should say {expected:?}, got: {said}"
    );
}

/// ADR 0007's never-guess refusals (#219), the checker's alone: `||` on a
/// `Boolean?` names the three states and the two spellings that each say
/// one thing, and `||` on a left that is never absent names the right side
/// as dead, `||=` too. The seed runs each with Ruby's answer.
#[test]
fn the_checker_refuses_or_where_it_would_guess() {
    assert_checker_refuses(
        "or_boolean_maybe.pdx",
        "flags = [true, false]\nready = flags.first\np(ready || false)\n",
        "'ready' is Boolean?, which is true, false, or nil, so 'or' cannot tell which no it means — test 'ready.nil?' for absence, or 'ready == true'",
    );
    assert_checker_refuses(
        "or_dead_right_side.pdx",
        "name = \"pdx\"\np(name or \"anon\")\n",
        "'name' is a String, never absent, so the right side of 'or' never runs — drop it",
    );
    assert_checker_refuses(
        "or_assign_dead_right_side.pdx",
        "mutable count = 10\ncount ||= 20\np(count)\n",
        "'count' is an Integer, never absent, so the right side of 'or' never runs — drop it",
    );
}

/// Visibility on both oracles (ADR 0076, #189): `private`, `protected`,
/// and `public` sections, `private def`, a trait's sections carried into
/// its struct, and `private_constant` all run the same; the calls that
/// break them are the checker's refusals — the seed accepts every call.
#[test]
fn visibility_on_both_oracles() {
    assert_both_print(
        "visibility.pdx",
        "struct Box\n  contents\n\n  def open = reveal\n  def peek = self.reveal\n  def same?(other) = secret_code == other.secret_code\n\n  private\n\n  def reveal = contents\n\n  protected\n\n  def secret_code = contents * 7\n\n  public\n\n  def label = \"box\"\n\n  private def quiet = \"shh\"\n\n  def loud = quiet.upcase\nend\n\
         trait Greeting\n  def greet = \"hi #{salute}\"\n\n  private\n\n  def salute = \"friend\"\nend\n\
         struct Host\n  include Greeting\nend\n\
         module Config\n  LIMIT = 3\n  private_constant :LIMIT\n\n  def limit = LIMIT\nend\n\
         box = Box.new(contents: 1)\np box.open\np box.peek\np box.same?(Box.new(contents: 1))\np box.label\np box.loud\np Host.new.greet\np Config.limit\n",
        "1\n1\ntrue\n\"box\"\n\"SHH\"\n\"hi friend\"\n3\n",
    );
    assert_checker_refuses(
        "visibility_private.pdx",
        "struct Box\n  contents\n\n  private\n\n  def reveal = contents\nend\nbox = Box.new(contents: 1)\np box.reveal\n",
        "'reveal' is private to Box",
    );
    assert_checker_refuses(
        "visibility_private_def.pdx",
        "struct Box\n  contents\n\n  private def quiet = 1\nend\np Box.new(contents: 1).quiet\n",
        "'quiet' is private to Box",
    );
    assert_checker_refuses(
        "visibility_protected.pdx",
        "struct Box\n  contents\n\n  protected\n\n  def code = contents\nend\np Box.new(contents: 1).code\n",
        "'code' is protected — only Box's own methods may call it on another Box",
    );
    assert_checker_refuses(
        "visibility_constant.pdx",
        "module Config\n  LIMIT = 3\n  private_constant :LIMIT\nend\np Config::LIMIT\n",
        "'LIMIT' is private to Config",
    );
    assert_both_oracles_refuse(
        "visibility_refusal.pdx",
        None,
        &[
            (
                "module M\n  module_function\n  def go = 1\nend\n",
                "'module_function' has no Portland meaning — a module's def is already a module function (ADR 0021); write def self.name for a type function",
            ),
            (
                "struct Box\n  contents\n  def foo = 1\n  private :foo\nend\n",
                "'private :foo' marks a method after its def — write private above the def, or private def foo",
            ),
            (
                "module M\n  private\n  def go = 1\nend\n",
                "'private' outside a type body has nothing to mark — a module's defs are module functions (ADR 0021), and a mixin is a trait, where private marks its methods",
            ),
        ],
    );
}

/// A range's ends are any two values `<=>` orders on both oracles (ADR
/// 0081, #194): membership, the extremes, equality, inspect, clamp, `when`,
/// and `in` by `<=>`; a float range's `rand` draw is CRuby's; `bsearch`
/// searches floats and open ranges; iteration stays integer, `1..2.5`
/// walking to the floor and a float start refusing in Ruby's words.
#[test]
fn orderable_ranges_on_both_oracles() {
    assert_both_print(
        "orderable_ranges.pdx",
        "p((\"a\"..\"f\").cover?(\"aa\"))\np((0.5..2.4).include?(2))\np((1..10).cover?(\"a\"))\n\
         p((\"f\"..\"l\").max)\np((\"z\"..\"l\").min)\np((1...10).max)\np((1.5..2.5).minmax)\n\
         p((0..1) == (0..1.0))\np((0..1).eql?(0..1.0))\np((\"A\"..\"Z\"))\nputs((\"a\"..\"b\"))\n\
         p(2.0.clamp(1.5..2.5))\np(\"b\".clamp(\"c\"..\"f\"))\np((1..2.5).to_a)\np([1, 2, 3][1.0..2])\n\
         p((0.0..100.0).bsearch { it >= 33.3 })\np((0..).bsearch { it >= 1000 })\np((..10).bsearch { it >= 2 })\n\
         p(Random.new(42).rand(0.0..1.0))\np(Random.new(42).rand(0.0...1.0))\n\
         case \"m\"\nwhen \"a\"..\"f\" then puts \"early\"\nwhen \"g\"..\"z\" then puts \"late\"\nend\n\
         answer = case 2.5\nin 1.5..3.0 then \"in\"\nelse \"out\"\nend\np answer\n\
         p(Range.new(\"a\", \"c\"))\n",
        "true\ntrue\nfalse\n\"l\"\nnil\n9\n[1.5, 2.5]\ntrue\nfalse\n\"A\"..\"Z\"\na..b\n2.0\n\"c\"\n[1, 2]\n[2, 3]\n33.3\n1000\n2\n0.3745401144950984\n0.3745401188473625\nlate\n\"in\"\n\"a\"..\"c\"\n",
    );
    assert_both_oracles_refuse(
        "orderable_ranges_refusal.pdx",
        None,
        &[
            ("x = (1.5..2.5).each { it }\n", "can't iterate from Float"),
            (
                "x = (\"a\"..\"e\").to_a\n",
                "a string range is not walked here — Ruby's succ walk (\"a\"..\"e\") waits for a pull; write the strings out",
            ),
            (
                "x = (1.5...2.5).max\n",
                "cannot exclude non Integer end value",
            ),
            (
                "x = (..1).min\n",
                "cannot get the minimum of beginless range",
            ),
            (
                "x = Range.new(1, \"a\")\n",
                "bad value for range — <=> cannot order 1 and \"a\"",
            ),
        ],
    );
}

/// `Set` is a builtin immutable value on both oracles (ADR 0082, #195):
/// `Set.new`, `Set[...]`, and `to_set` build one; `add` and `delete`
/// answer a new one; the algebra rides the word names and `+`/`-`; the
/// walks that answer their receiver answer the set; `when` is membership.
/// The mutators refuse naming the spelling that answers a new set.
#[test]
fn sets_on_both_oracles() {
    assert_both_print(
        "sets.pdx",
        "seen = Set.new([\"a\", \"b\"])\n\
         p seen.add(\"c\")\np seen\n\
         p seen.union(Set[\"b\", \"d\"])\np seen + [\"z\"]\np seen - Set[\"a\"]\n\
         p([\"x\", \"x\", \"y\"].to_set)\n\
         p Set[1, 2, 3] == Set[3, 2, 1]\np Set[1, 2] <= Set[1, 2, 3]\np Set[1, 2] <=> Set[1, 2, 3]\n\
         p Set[1, 2, 3].select { it.odd? }\np Set[1, 2, 3].map { it * 2 }\n\
         p Set[1, Set[2, Set[3]]].flatten\n\
         p Set[\"one\", \"two\", \"three\"].classify { it.length }\n\
         p Set.new([1, 2, 3]) { it * it }\n\
         case 2\nwhen Set[1, 2] then puts \"member\"\nend\n\
         p Set[1].class\n",
        "Set[\"a\", \"b\", \"c\"]\nSet[\"a\", \"b\"]\nSet[\"a\", \"b\", \"d\"]\nSet[\"a\", \"b\", \"z\"]\nSet[\"b\"]\nSet[\"x\", \"y\"]\ntrue\ntrue\n-1\nSet[1, 3]\n[2, 4, 6]\nSet[1, 2, 3]\n{3 => Set[\"one\", \"two\"], 5 => Set[\"three\"]}\nSet[1, 4, 9]\nmember\nSet\n",
    );
    assert_both_oracles_refuse(
        "sets_refusal.pdx",
        None,
        &[
            (
                "x = Set[1].add?(2)\n",
                "'add?' mutates its receiver, and values never mutate here (ADR 0015) — 'add' answers the new set; bind it",
            ),
            (
                "mutable held = Set[1]\nheld << 2\n",
                "'<<' adds to a set in place, and values never mutate here (ADR 0015) — write held = held.add(value)",
            ),
            (
                "x = Set[1].merge([2])\n",
                "'merge' mutates its receiver, and values never mutate here (ADR 0015) — 'union' answers the new set; bind it",
            ),
            (
                "x = Set[1].subset?([1])\n",
                "'subset?' takes a Set, got [1]",
            ),
            (
                "x = Set.new(1, 2)\n",
                "Set.new takes 0 or 1 argument, got 2",
            ),
        ],
    );
}

/// Four places the hosted compiler had drifted from the seed (#201, #202,
/// #203, #205), each now the seed's refusal: a rocket with a symbol key,
/// a parse refusal inside a paren-less call's arguments reported before the
/// call's arity, positional struct construction and `with`, and two
/// adjacent string literals — which must also refuse before anything runs.
#[test]
fn hosted_drifts_refuse_as_the_seed_does() {
    assert_both_oracles_refuse(
        "hosted_drifts.pdx",
        None,
        &[
            (
                "p({:s => 3})\n",
                "write s: instead of :s => — the shorthand is the only symbol-key spelling",
            ),
            (
                "def build(name:) = name\nbuild :name => 1\n",
                "':name => …' is a bare hash argument, which Portland does not have — write the keyword argument, 'name: …'",
            ),
            (
                "struct Point\n  x\n  y\nend\np Point.new(1, 2)\n",
                "Point.new takes keyword arguments, not positional ones",
            ),
            (
                "struct Point\n  x\nend\np Point.new(x: 1).with(2)\n",
                "Point.with takes keyword arguments, not positional ones",
            ),
            ("p 'it' 's'\n", "newline after statement, got"),
        ],
    );
    // The adjacent literals refuse before the first statement runs: nothing
    // reaches standard output on either oracle.
    let sample = std::env::temp_dir().join("adjacent_literals.pdx");
    std::fs::write(&sample, "p 'it'\np 'it' 's'\n").unwrap();
    for driver in [None, Some(portland_run())] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pdx"));
        if let Some(driver) = driver {
            command.arg(driver);
        }
        let output = command.arg(&sample).output().expect("failed to run pdx");
        assert!(!output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "",
            "a parse refusal must stop the program before its first statement runs"
        );
    }
}

/// `Math` on both oracles (ADR 0083): Ruby's module functions, Ruby's
/// answers — the hosted evaluator hands each call to the host's own — with
/// domain errors as failures in Ruby's sentence and the wrong argument
/// refusing in Ruby's words.
#[test]
fn math_on_both_oracles() {
    assert_both_print(
        "math.pdx",
        "p Math.sqrt(4), Math.cbrt(-27), Math.hypot(3, 4), Math.log(8, 2), Math.log2(8), Math.log10(1000), Math.log(0)\n\
         p Math.exp(1), Math.sin(0), Math.atan2(1, 1), Math.gamma(5), Math.gamma(23), Math.lgamma(5), Math.frexp(1234), Math.ldexp(0.6025390625, 11)\n\
         p Math.erf(1), Math.erfc(1), Math.atanh(1), Math.log(8, 1).nan?, Math.sqrt(0.0 / 0.0).nan?, Math.gamma(-0.0)\n\
         p Math::PI, Math::E, Math.acos(-1) == Math::PI\n\
         p Math.sqrt(-1), Math.log(8, -2), Math.gamma(-1), Math.acosh(0.5), Math.log1p(-2), Math.lgamma(-1.0 / 0.0)\n",
        "2.0\n-3.0\n5.0\n3.0\n3.0\n3.0\n-Infinity\n\
         2.718281828459045\n0.0\n0.7853981633974483\n24.0\n1.1240007277776077e+21\n[3.1780538303479453, 1]\n[0.6025390625, 11]\n1234.0\n\
         0.8427007929497148\n0.15729920705028516\nInfinity\ntrue\ntrue\n-Infinity\n\
         3.141592653589793\n2.718281828459045\ntrue\n\
         failure(\"Numerical argument is out of domain - sqrt\")\nfailure(\"Numerical argument is out of domain - log\")\nfailure(\"Numerical argument is out of domain - gamma\")\nfailure(\"Numerical argument is out of domain - acosh\")\nfailure(\"Numerical argument is out of domain - log1p\")\nfailure(\"Numerical argument is out of domain - lgamma\")\n",
    );
    assert_both_oracles_refuse(
        "math_refusal.pdx",
        None,
        &[
            ("p Math.sqrt(\"1\")\n", "can't convert String into Float"),
            ("p Math.sqrt(nil)\n", "can't convert nil into Float"),
            (
                "p Math.hypot(1)\n",
                "wrong number of arguments (given 1, expected 2)",
            ),
            (
                "p Math.sqrt(1, 2)\n",
                "wrong number of arguments (given 2, expected 1)",
            ),
            (
                "p Math.ldexp(1.0, \"2\")\n",
                "no implicit conversion of String into Integer",
            ),
            (
                "struct Box\n  side\n  include Math\nend\np Box.new(side: 4)\n",
                "Math is a namespace, not a trait — namespaces are never injected; write Math.method(...)",
            ),
        ],
    );
}

/// `Name = Data.define(:a, :b)` declares `struct Name` (ADR 0084) on both
/// oracles — at the top level, in a module, with a `do … end` body of
/// methods — and `Data.define` anywhere else, or with anything but symbols,
/// refuses by name.
#[test]
fn data_define_on_both_oracles() {
    assert_both_print(
        "data_define.pdx",
        "Point = Data.define(:x, :y)\nmodule Shop\n  Price = Data.define(:cents)\nend\nMovie = Data.define(:title, :year) do\n  def label = \"#{title} (#{year})\"\n\n  def self.classic = Movie.new(title: \"Metropolis\", year: 1927)\nend\nEmpty = Data.define()\n\
         p Point.new(x: 1, y: 2)\np Point.new(x: 1, y: 2).with(y: 5)\np Shop::Price.new(cents: 68)\nputs Movie.new(title: \"Matrix\", year: 1999).label\np Movie.classic\np Empty.new\np Point.new(x: 1, y: 2) == Point.new(x: 1, y: 2)\np Point.new(x: 1, y: 2).to_h\n",
        "Point(x: 1, y: 2)\nPoint(x: 1, y: 5)\nShop::Price(cents: 68)\nMatrix (1999)\nMovie(title: \"Metropolis\", year: 1927)\nEmpty()\ntrue\n{x: 1, y: 2}\n",
    );
    assert_both_oracles_refuse(
        "data_define_refusal.pdx",
        None,
        &[
            (
                "point_class = Data.define(:x)\n",
                "'Data.define' builds a type at runtime, which Portland does not do — write 'Name = Data.define(:a, :b)' at the top level, which declares 'struct Name' (ADR 0084)",
            ),
            (
                "Point = Data.define(\"x\", \"y\")\n",
                "Data.define takes field names as symbols — write Data.define(:x, :y)",
            ),
        ],
    );
}

/// `value.class` answers the type (ADR 0074) on both oracles: a struct's
/// qualified name or a builtin's, with `name`, `new`, and the type functions
/// reachable through it, `==` by identity, and a bare type name as the same
/// value; nil, an enum case, and a type itself have no class.
#[test]
fn value_class_on_both_oracles() {
    assert_both_print(
        "value_class.pdx",
        "module Shop\n  struct Token\n    text\n    def twin = self.class.new(text: text)\n    def self.blank = Shop::Token.new(text: \"\")\n  end\nend\n\
         struct Plain\n  a\n  def self.new(a:)\n    fields(a: a + 1)\n  end\nend\n\
         token = Shop::Token.new(text: \"x\")\np token.class\np token.class.name\np token.class == Shop::Token\np token.class == token.twin.class\np token.twin\np token.class.blank\np Plain.new(a: 1).class.new(a: 5)\n\
         p 1.class, \"a\".class, :s.class, [1].class, 1.5.class, true.class, {a: 1}.class, (1..2).class\np 1.class.name, [1].class.new(2, 0), 9.class.sqrt(16)\nputs token.class\np inspect(token.class)\np({token.class => 1}[Shop::Token.new(text: \"y\").class])\nkind = Plain\np kind.new(a: 1)\np kind == Plain\n",
        "Shop::Token\n\"Shop::Token\"\ntrue\ntrue\nShop::Token(text: \"x\")\nShop::Token(text: \"\")\nPlain(a: 6)\nInteger\nString\nSymbol\nArray\nFloat\nBoolean\nHash\nRange\n\"Integer\"\n[0, 0]\n4\nShop::Token\n\"Shop::Token\"\n1\nPlain(a: 2)\ntrue\n",
    );
    assert_both_oracles_refuse(
        "value_class_refusal.pdx",
        None,
        &[
            (
                "x = nil\np x.class\n",
                "nil has no method 'class' — handle the nil case first",
            ),
            (
                "enum Status\n  :paid\n  :pending(on:)\nend\np :pending(on: 1).class\n",
                ":pending is an enum case, which has no class — match it with case/in",
            ),
            (
                "struct Token\n  text\nend\np Token.new(text: \"x\").class.class\n",
                "Token is a type, which has no class",
            ),
        ],
    );
}

/// `attr_reader :size, :label` is a spelling of the field list (ADR 0075)
/// on both oracles, mixing with bare lines; outside a type body, and with
/// anything but symbols after it, it refuses in one sentence.
#[test]
fn attr_reader_on_both_oracles() {
    assert_both_print(
        "attr_reader.pdx",
        "class Token\n  attr_reader :kind, :text\n  line\n\n  def shout = text.upcase\nend\n\
         token = Token.new(kind: \"word\", text: \"hi\", line: 3)\np token\nputs token.shout\np token.line\np token.to_h\np Token.new(kind: \"a\", text: \"b\", line: 1) == Token.new(kind: \"a\", text: \"b\", line: 1)\n",
        "Token(kind: \"word\", text: \"hi\", line: 3)\nHI\n3\n{kind: \"word\", text: \"hi\", line: 3}\ntrue\n",
    );
    assert_both_oracles_refuse(
        "attr_reader_refusal.pdx",
        None,
        &[
            (
                "attr_reader :x\n",
                "'attr_reader' declares fields, so it belongs in a struct or class body — a field is read by its bare name",
            ),
            (
                "struct Foo\n  attr_reader x\nend\n",
                "attr_reader takes field names as symbols — write attr_reader :size, :label",
            ),
        ],
    );
}

/// `{name:, port:}` and `build(name:, port:)` read as Ruby 3.1 reads them
/// (ADR 0078) on both oracles — a key or label with no value takes the
/// name's own — and the one line-ending Ruby reads two ways refuses.
#[test]
fn omitted_values_on_both_oracles() {
    assert_both_print(
        "omitted_values.pdx",
        "name = \"pdx\"\nport = 8080\ndef build(name:, port:) = \"#{name}:#{port}\"\n\
         p({name:, port:})\np({port:, name: \"other\"})\np({name:,\n   port:})\n\
         puts build(name:, port:)\nputs build(name: \"x\", port:)\nputs build(name:,\n  port:)\n\
         p build(port:\n  1, name:)\np({name:\n})\n",
        "{name: \"pdx\", port: 8080}\n{port: 8080, name: \"other\"}\n{name: \"pdx\", port: 8080}\npdx:8080\nx:8080\npdx:8080\n\"pdx:1\"\n{name: \"pdx\"}\n",
    );
    assert_both_oracles_refuse(
        "omitted_value_at_line_end.pdx",
        None,
        &[(
            "name = 1\nputs name:\np 1\n",
            "'name:' at the end of a line is ambiguous — write 'name: name', or put the value on this line",
        )],
    );
}

/// Ruby's optional `do` after a `while` or `until` condition is declined
/// (ADR 0079) on both oracles, with the rewrite named.
#[test]
fn while_do_refuses_on_both_oracles() {
    assert_both_oracles_refuse(
        "while_do.pdx",
        None,
        &[
            (
                "mutable i = 0\nwhile i < 3 do\n  i += 1\nend\np i\n",
                "'do' after a while condition is a newline here",
            ),
            (
                "mutable i = 0\nuntil i == 3 do\n  i += 1\nend\np i\n",
                "'do' after an until condition is a newline here",
            ),
        ],
    );
}

/// JSON on both oracles (ADR 0072): the seed's hand-written `json.rs` and the
/// compiler's Portland twin `json.pdx` answer what Ruby's json gem 3.1.0
/// answers — verified against Ruby 4.0.9 on 2026-11-03 and recorded in
/// #182 — byte for byte: `null` as nil told apart from a missing key, the
/// gem's float spellings, its escapes, its pretty form, and every failure in
/// its sentence with its position.
#[test]
fn json_on_both_oracles() {
    assert_both_print(
        "json_parse.pdx",
        "document = JSON.parse(\"{\\\"a\\\":null,\\\"b\\\":[1,2.5,\\\"x\\\",true],\\\"c\\\":{\\\"d\\\":\\\"\\\\u00e9\\\\n\\\"}}\")\n\
         p document\n\
         p document[\"a\"]\n\
         p document[\"missing\"]\n\
         p document.key?(\"a\")\n\
         p JSON.parse(\"{\\\"a\\\":{\\\"b\\\":1}}\", symbolize_names: true)\n\
         p JSON.parse(\" 2 \"), JSON.parse(\"\\\"x\\\"\"), JSON.parse(\"null\")\n\
         p JSON.parse(\"[-0, -0.0, 1E2, 1e+2, 1e-2, 0.5, 1e400, 1e-400]\")\n\
         p JSON.parse(\"\\\"\\\\uD83D\\\\uDE00 \\\\/ \\\\\\\"\\\"\")\n\
         p JSON.parse(\"\")\n\
         p JSON.parse(\"[1,]\")\n\
         p JSON.parse(\"{a:1}\")\n\
         p JSON.parse(\"NaN\")\n\
         p JSON.parse(\"{\\\"a\\\":1,\\\"a\\\":2}\")\n\
         p JSON.parse(\"{\\\"x\\\":{\\\"a\\\":1,\\\"a\\\":2}}\")\n\
         p JSON.parse(\"{\\\"a\\\":1} x\")\n\
         p JSON.parse(\"\\\"\\\\ud83d\\\"\")\n\
         p JSON.parse(\"\\\"\\\\ud83d\\\\u0041\\\"\")\n\
         p JSON.parse(\"\\\"\\\\udc00\\\"\")\n\
         p JSON.parse(\"\\\"\\\\u12\\\"\")\n\
         p JSON.parse(\"\\\"\\\\q\\\"\")\n\
         p JSON.parse(\"\\\"a\\tb\\\"\")\n\
         p JSON.parse(\"\\\"abc\")\n\
         p JSON.parse(\"[1 2]\")\n\
         p JSON.parse(\"{\\\"a\\\" 1}\")\n\
         p JSON.parse(\"{\\\"a\\\":1,}\")\n\
         p JSON.parse(\"{\\\"a\\\":1 \\\"b\\\":2}\")\n\
         p JSON.parse(\"01\")\n\
         p JSON.parse(\"[1]\\n\\n x\")\n\
         p JSON.parse(\"{\\\"é\\\":1} x\")\n\
         p JSON.parse(\"99999999999999999999\")\n\
         p JSON.parse(\"[1,xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx]\")\n\
         p JSON.parse(\"/* c */ 1\")\n\
         p JSON.parse(\"\".ljust(101, \"[\") + \"\".ljust(101, \"]\")).length\n\
         p JSON.parse(\"\".ljust(101, \"[\") + \"1\" + \"\".ljust(101, \"]\"))\n",
        "{\"a\" => nil, \"b\" => [1, 2.5, \"x\", true], \"c\" => {\"d\" => \"é\\n\"}}\n\
         some(nil)\n\
         nil\n\
         true\n\
         {a: {b: 1}}\n\
         2\n\
         \"x\"\n\
         nil\n\
         [0, -0.0, 100.0, 100.0, 0.01, 0.5, Infinity, 0.0]\n\
         \"😀 / \\\"\"\n\
         failure(\"unexpected end of input at line 1 column 1\")\n\
         failure(\"unexpected character: ']' at line 1 column 4\")\n\
         failure(\"expected object key, got 'a:1}' at line 1 column 2\")\n\
         failure(\"unexpected token 'NaN' at line 1 column 1\")\n\
         failure(\"duplicate key \\\"a\\\" at line 1 column 1\")\n\
         failure(\"duplicate key \\\"a\\\" at line 1 column 6\")\n\
         failure(\"unexpected token at end of stream 'x' at line 1 column 9\")\n\
         failure(\"incomplete surrogate pair at '\\\\ud83d\\\"' at line 1 column 2\")\n\
         failure(\"invalid surrogate pair at '\\\\ud83d\\\\u0041\\\"' at line 1 column 2\")\n\
         failure(\"unpaired trailing surrogate at '\\\\udc00\\\"' at line 1 column 2\")\n\
         failure(\"incomplete unicode character escape sequence at '\\\\u12\\\"' at line 1 column 2\")\n\
         failure(\"invalid escape character in string: '\\\\q\\\"' at line 1 column 2\")\n\
         failure(\"invalid ASCII control character in string: \\tb\\\" at line 1 column 3\")\n\
         failure(\"unexpected end of input, expected closing \\\" at line 1 column 5\")\n\
         failure(\"expected ',' or ']' after array value at line 1 column 4\")\n\
         failure(\"expected ':' after object key at line 1 column 6\")\n\
         failure(\"expected object key, got: '}' at line 1 column 8\")\n\
         failure(\"expected ',' or '}' after object value, got: '\\\"b\\\":2}' at line 1 column 8\")\n\
         failure(\"invalid number: '01' at line 1 column 1\")\n\
         failure(\"unexpected token at end of stream 'x' at line 3 column 2\")\n\
         failure(\"unexpected token at end of stream 'x' at line 1 column 9\")\n\
         failure(\"99999999999999999999 overflows the 64-bit integers at line 1 column 1\")\n\
         failure(\"unexpected character: 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx' at line 1 column 4\")\n\
         failure(\"unexpected token '/*' at line 1 column 1\")\n\
         1\n\
         failure(\"nesting of 101 is too deep\")\n",
    );
    assert_both_print(
        "json_generate.pdx",
        "p JSON.generate([1, 1.0, 1e20, 0.1, -0.0, 1.5e-7, 1e-5, 100.0, 1234567.0, 123456789012345680.0, 1e-10, 5e-324, 0.30000000000000004])\n\
         puts JSON.generate(\"é\\n\\t\\\"\\\\/\u{1}\u{7f}\u{2028}\")\n\
         p JSON.generate({a: 1, 1 => 2, 1.5 => 3, nil => 4, true => 5, [1, \"a\"] => 6, 1e20 => 7})\n\
         p JSON.generate(:sym), JSON.generate(nil), JSON.generate([[], {}, [[]], {\"a\" => {}}])\n\
         p JSON.generate(0.0 / 0.0), JSON.generate([1, 1.0 / 0.0]), JSON.generate(-1.0 / 0.0)\n\
         puts JSON.pretty_generate({\"a\" => [1, {\"b\" => nil}], \"e\" => [], \"f\" => {}})\n\
         puts JSON.pretty_generate(1), JSON.pretty_generate([])\n\
         mutable deep = []\n\
         99.times { deep = [deep] }\n\
         p JSON.generate(deep).length\n\
         p JSON.generate([deep])\n",
        "\"[1,1.0,1e+20,0.1,-0.0,0.00000015,0.00001,100.0,1234567.0,1.2345678901234568e+17,1e-10,5e-324,0.30000000000000004]\"\n\
         \"é\\n\\t\\\"\\\\/\\u0001\u{7f}\u{2028}\"\n\
         \"{\\\"a\\\":1,\\\"1\\\":2,\\\"1.5\\\":3,\\\"\\\":4,\\\"true\\\":5,\\\"[1, \\\\\\\"a\\\\\\\"]\\\":6,\\\"1.0e+20\\\":7}\"\n\
         \"\\\"sym\\\"\"\n\
         \"null\"\n\
         \"[[],{},[[]],{\\\"a\\\":{}}]\"\n\
         failure(\"NaN not allowed in JSON\")\n\
         failure(\"Infinity not allowed in JSON\")\n\
         failure(\"-Infinity not allowed in JSON\")\n\
         {\n\
         \x20 \"a\": [\n\
         \x20   1,\n\
         \x20   {\n\
         \x20     \"b\": null\n\
         \x20   }\n\
         \x20 ],\n\
         \x20 \"e\": [],\n\
         \x20 \"f\": {}\n\
         }\n\
         1\n\
         []\n\
         200\n\
         failure(\"nesting of 101 is too deep. Did you try to serialize objects with circular references?\")\n",
    );
    assert_both_oracles_refuse(
        "json_refusal.pdx",
        None,
        &[
            (
                "p JSON.parse(nil)\n",
                "no implicit conversion of nil into String",
            ),
            (
                "p JSON.parse(1)\n",
                "no implicit conversion of Integer into String",
            ),
            (
                "p JSON.parse(\"1\", \"2\")\n",
                "JSON.parse takes 1 argument, got 2",
            ),
            (
                "p JSON.parse(\"1\", max_nesting: 5)\n",
                "JSON.parse does not take max_nesting: yet — symbolize_names: is its one keyword (ADR 0072)",
            ),
            (
                "p JSON.generate(1..3)\n",
                "a Range is not JSON — generate its 'to_a'",
            ),
            (
                "struct Token\n  text\nend\np JSON.generate([Token.new(text: \"x\")])\n",
                "a Token is not JSON — generate its 'to_h'",
            ),
            (
                "p JSON.generate(1, 2)\n",
                "JSON.generate takes 1 argument, got 2",
            ),
        ],
    );
}

/// A symbol made from text (ADR 0071) on both oracles: `to_sym`, `intern`,
/// a symbol's own `to_sym`, an interpolated symbol with the string's
/// escapes, and the one refusal — an interpolated symbol where a pattern
/// wants a name.
#[test]
fn symbols_from_text_on_both_oracles() {
    assert_both_print(
        "symbols_from_text.pdx",
        "name = \"pending\"\n\
         p name.to_sym\n\
         p \"odd key\".intern\n\
         p :paid.to_sym\n\
         p :\"prefix_#{name}_#{1 + 1}\"\n\
         p :\"a\\\"b\\tc\"\n\
         p({pending: 1}[(\"pend\" + \"ing\").to_sym])\n\
         case name.to_sym\n\
         in :pending then puts \"matched\"\n\
         else puts \"missed\"\n\
         end\n",
        ":pending\n\
         :\"odd key\"\n\
         :paid\n\
         :prefix_pending_2\n\
         :\"a\\\"b\\tc\"\n\
         1\n\
         matched\n",
    );
    assert_both_oracles_refuse(
        "symbol_pattern_from_text.pdx",
        None,
        &[(
            "name = \"a\"\ncase :a\nin :\"#{name}\" then puts 1\nelse puts 2\nend\n",
            ":\"#{name}\" is a symbol made from text, which has no name until it runs — bind it to a local and pin that: ^name",
        )],
    );
}

/// Ruby's directives whole, on both oracles — the seed's engine and the
/// hosted walk that hands it one directive at a time agree byte for byte,
/// and the answers are Ruby 4.0.9's, near-tie rounding included. Every
/// refusal is Ruby's sentence; `"%d" % x` names the function.
#[test]
fn format_on_both_oracles() {
    assert_both_print(
        "format_directives.pdx",
        "puts format(\"%b %o %x %X %d|%b %o %x %X|%#b %#x %#o|%010b|%010x\", 10, 87, 196, 196, -112, -10, -87, -196, -1, 10, -196, 87, -10, -196)\n\
         puts format(\"% d %+d %-6d|%06d|%5.3d|%.0d|%*d|\", 112, 112, 112, -5, 7, 0, 5, 7) + format(\"%1$*2$d|%2$s %1$s\", 3, 4)\n\
         puts format(\"%e %E %f %g %G %a %A|%.2f %.2f %.0f %.0f %.3f %.2e\", 109.52, 0.10952, 10.952, 0.0000123456, 1234567, 196, 0.01, 2.675, 1.005, 0.5, 1.5, 0.0025, 2.675)\n\
         puts format(\"%#.0f %#g %#.0g %.10g|%f %+e % g %010f %f\", 123.4, 123.4, 123.4, 12.1234, 1.0 / 0.0, 1.0 / 0.0, 0.0 / 0.0, -1.0 / 0.0, -0.0)\n\
         puts format(\"%c%c%c|%p %p %s %s|%.3s|%-3.3s|%6s|%4.6s|%4.6s|%.2s|%%|%%d\", 97, \"abc\", \"あいう\", nil, :sym, nil, [1, \"a\"], \"hello\", \"hello\", \"abc\", \"abc\", nil, \"été\")\n\
         puts format(\"%<foo>d|%+20.10<foo>f|%<foo>+15.5f\", foo: 10.952) + format(\"|%{bar}|%{bar}d|%-8.3{bar}|%{baz}|\", bar: \"123456789\", baz: nil)\n\
         puts format(\"%d %d %d %d|%f %f|%d %d\", \"0b1010\", \"0127\", \"0xc4\", \" -0x1f \", 3, \"1_000.5\", 3.99, -3.99)\n\
         puts sprintf(\"%05.2f|%-10s|%+d\", 3.14159, \"pdx\", 5)\n",
        "1010 127 c4 C4 -112|..10110 ..7651 ..f3c ..F|0b1010 0x..f3c 0127|..11110110|..ffffff3c\n\
         \x20112 +112 112   |-00005|  007||    7|   3|4 3\n\
         1.095200e+02 1.095200E-01 10.952000 1.23456e-05 1.23457E+06 0x1.88p+7 0X1.47AE147AE147BP-7|2.68 1.00 0 2 0.002 2.68e+00\n\
         123. 123.400 1.e+02 12.1234|Inf +Inf  NaN       -Inf -0.000000\n\
         aaあ|nil :sym  [1, \"a\"]|hel|hel|   abc| abc|    |ét|%|%d\n\
         10|      +10.9520000000|      +10.95200|123456789|123456789d|123     ||\n\
         10 87 196 -31|3.000000 1000.500000|3 -3\n\
         03.14|pdx       |+5\n",
    );
    assert_both_oracles_refuse(
        "format_refusal.pdx",
        None,
        &[
            ("format(\"%d %d\", 1)\n", "too few arguments"),
            ("format(\"%4$d\", 1, 2, 3)\n", "too few arguments"),
            (
                "format(\"%1$d %d\", 1, 2)\n",
                "unnumbered(1) mixed with numbered",
            ),
            (
                "format(\"%d %1$d\", 1, 2)\n",
                "numbered(1) after unnumbered(1)",
            ),
            (
                "format(\"%d %<foo>d\", 1, foo: 2)\n",
                "named<foo> after unnumbered(1)",
            ),
            (
                "format(\"%<foo>d %d\", 1, foo: 2)\n",
                "unnumbered(1) mixed with named",
            ),
            ("format(\"%*10d\", 10, 112)\n", "width given twice"),
            ("format(\"%5 d\", 3)\n", "flag after width"),
            ("format(\"%.-1f\", 3.14)\n", "flag after precision"),
            ("format(\"%.5.3d\", 3)\n", "precision given twice"),
            ("format(\"%q\", 1)\n", "malformed format string - %q"),
            (
                "format(\"%\")\n",
                "incomplete format specifier; use %% (double %) instead",
            ),
            ("format(\" % \")\n", "malformed format string"),
            (
                "format(\"hello %1$\", \"foo\")\n",
                "malformed format string",
            ),
            ("format(\"%5%\")\n", "invalid format character - %"),
            ("format(\"%<foo>s\", bar: 1)\n", "key<foo> not found"),
            ("format(\"%{foo}\", bar: 1)\n", "key{foo} not found"),
            ("format(\"%d\", nil)\n", "can't convert nil into Integer"),
            ("format(\"%d\", [1])\n", "can't convert Array into Integer"),
            (
                "format(\"%d\", :sym)\n",
                "can't convert Symbol into Integer",
            ),
            ("format(\"%f\", true)\n", "can't convert true into Float"),
            (
                "format(\"%d\", \"abc\")\n",
                "invalid value for Integer(): \"abc\"",
            ),
            (
                "format(\"%f\", \"abc\")\n",
                "invalid value for Float(): \"abc\"",
            ),
            (
                "format(\"%c\", [])\n",
                "no implicit conversion of Array into Integer",
            ),
            (
                "format(\"%c\", nil)\n",
                "no implicit conversion from nil to integer",
            ),
            ("format(\"%c\", -1)\n", "invalid character"),
            (
                "format(\"%*d\", \"5\", 1)\n",
                "no implicit conversion of String into Integer",
            ),
            ("format(\"%d\", 1.0 / 0.0)\n", "Infinity"),
            ("format()\n", "too few arguments"),
            (
                "format(1)\n",
                "no implicit conversion of Integer into String",
            ),
            (
                "p(\"%d\" % 1)\n",
                "'%' on a string is formatting, which is spelled 'format(\"%d\", x)' here",
            ),
        ],
    );
}

/// Block parameters spread a yielded array (ADR 0057, #158): a block taking
/// two or more parameters that is handed exactly one array binds them from
/// its elements, extra elements dropped, as Ruby's does (4.0.9, the
/// expected lines). Where Ruby would fill a missing parameter with nil —
/// an array too short, or no array at all — Portland refuses.
#[test]
fn block_parameters_spread_a_yielded_array() {
    assert_both_print(
        "evaluator_block_spread.pdx",
        "pairs = [[1, 2], [3, 4]]\npairs.each { |left, right| puts(left + right) }\np(pairs.map { |key, value| \"#{key}=#{value}\" })\np([[1, 2, 3]].map { |first, second| first + second })\np(pairs.select { |key, value| value > 2 })\np([[1, \"a\"], [2, \"b\"]].to_h { |number, letter| [letter, number] })\np([1, 2].zip([3, 4]).map { |left, right| left * right })\np({a: 1}.to_a.map { |key, value| value })\np(pairs.sort_by { |key, value| -value })\np([[1, 2]].sum { |left, right| left + right })\np([[1, 2]].flat_map { |left, right| [right, left] })\np(pairs.reduce(0) { |total, pair| total + pair.last })\n",
        "3\n7\n[\"1=2\", \"3=4\"]\n[3]\n[[3, 4]]\n{\"a\" => 1, \"b\" => 2}\n[3, 8]\n[1]\n[[3, 4], [1, 2]]\n3\n[2, 1]\n6\n",
    );
    let cases = [
        (
            "[[1], [2, 3]].each { |left, right| p(left) }\n",
            "block expects 2 arguments — [1] has 1 element to spread",
        ),
        (
            "[[1, 2], :a].each { |left, right| p(left) }\n",
            "block expects 2 arguments, got 1",
        ),
    ];
    assert_both_oracles_refuse("block_spread_refusal.pdx", None, &cases);
}

/// `join` (#104): a nested array joins into the same string with the same
/// separator, as Ruby's does — it had been spliced in as its inspect form —
/// and a nil element refuses as interpolating one does, since nil has no
/// `to_s` (ADR 0005), where it had joined as the word "nil". `join(nil)`
/// is `join`, Ruby's reading of a nil separator.
#[test]
fn join_flattens_nested_arrays_and_refuses_nil() {
    assert_both_print(
        "evaluator_join.pdx",
        "p([1, [2, [3, 4], 5], 6].join(\":\"))\np([1, 2, 3].join(nil))\np([].join)\np([[\"a\", [\"b\"]], \"c\"].join)\np([1, :a, 2.5].join(\"-\"))\n",
        "\"1:2:3:4:5:6\"\n\"123\"\n\"\"\n\"abc\"\n\"1-a-2.5\"\n",
    );
    let cases = [(
        "p([1, nil].join(\"-\"))\n",
        "nil has no method 'to_s' — handle the nil case first",
    )];
    assert_both_oracles_refuse("join_nil_refusal.pdx", None, &cases);
}

/// `reduce` and `inject` take their start explicitly (ADR 0036): with a
/// block and none, both oracles refuse by name (#485), over an array, a
/// hash, and a range. The compiler ran them from nil.
#[test]
fn reduce_without_a_start_refuses_on_both_oracles() {
    let cases = [
        (
            "p([1, 2, 3].reduce { |sum, number| sum + number })\n",
            "undefined block-taking method reduce",
        ),
        (
            "p([1, 2].inject { |sum, number| sum + number })\n",
            "undefined block-taking method inject",
        ),
        (
            "p({ a: 1 }.reduce { |kept, pair| kept })\n",
            "undefined block-taking method reduce",
        ),
        (
            "p((1..4).reduce { |product, number| product * number })\n",
            "undefined block-taking method reduce",
        ),
    ];
    assert_both_oracles_refuse("reduce_without_a_start.pdx", None, &cases);
}

/// A block read as true or false refuses by the method's name as written
/// (#485, ADR 0036), on both oracles: `filter` is not called `select` in
/// its own refusal. And `index` is an array's alone, so a hash's and a
/// range's refuse it by name, where the compiler walked them by
/// `find_index`.
#[test]
fn a_verdict_block_refuses_by_the_name_written() {
    let cases = [
        (
            "p([1, 2].index { 1 })\n",
            "index's block must answer true or false, got 1",
        ),
        (
            "p([1].filter { 1 })\n",
            "filter's block must answer true or false, got 1",
        ),
        (
            "p({ a: 1 }.filter { |key, value| 1 })\n",
            "filter's block must answer true or false, got 1",
        ),
        (
            "p([1].detect { 1 })\n",
            "detect's block must answer true or false, got 1",
        ),
        (
            "p({ a: 1 }.index { true })\n",
            "undefined block-taking method index",
        ),
        (
            "p((1..3).index { true })\n",
            "undefined block-taking method index",
        ),
    ];
    assert_both_oracles_refuse("verdict_by_name.pdx", None, &cases);
}

/// A comparison block that answers nothing refuses as answering nothing
/// (#485), on both oracles: the compiler read the missing answer as nil.
#[test]
fn a_comparison_block_that_answers_nothing_says_so() {
    let cases = [
        (
            "p([1, 2].sort { puts 0 })\n",
            "'sort' block answers -1, 0, or 1, got nothing",
        ),
        (
            "p([1, 2].min { puts 0 })\n",
            "'min' block answers -1, 0, or 1, got nothing",
        ),
        (
            "p([1, 2].max { puts 0 })\n",
            "'max' block answers -1, 0, or 1, got nothing",
        ),
        (
            "p([1, 2].minmax { puts 0 })\n",
            "'minmax' block answers -1, 0, or 1, got nothing",
        ),
    ];
    assert_both_oracles_refuse("comparison_nothing.pdx", None, &cases);
}

/// `max(n)` and `min(n)` (#413): that many, the greatest or the least
/// first, by `<=>` or by a comparator block, over an array, a range, a
/// hash's pairs, and a set's members. A range of integers is counted from
/// an end, so an open start is no matter and a long range is not walked.
/// A count that is no Integer, or is negative, refuses. Ruby 4.0.9 prints
/// the same lines.
#[test]
fn max_and_min_take_a_count() {
    assert_both_print(
        "max_and_min_counted.pdx",
        "p([3, 1, 2].max(2), [3, 1, 2].min(2), [3, 1, 2].max(5), [3, 1, 2].max(0), [].max(2))\np((1..10).max(2), (1...10).min(2), (100..10).max(2), (..1).max(2), (1..).min(2))\np((0...4611686018427387903).max(2))\np([3, 1, 2].max(2) { |left, right| left <=> right }, [3, 1, 2].min(2) { |left, right| right <=> left })\np({ a: 1, b: 2 }.max(1), { a: 1, b: 2 }.min(2))\np(Set[3, 1, 2].max(2), [1, 3, 3, 2].max(2), [\"b\", \"a\", \"c\"].min(2))\n",
        "[3, 2]\n[1, 2]\n[3, 2, 1]\n[]\n[]\n[10, 9]\n[1, 2]\n[]\n[1, 0]\n[1, 2]\n[4611686018427387902, 4611686018427387901]\n[3, 2]\n[3, 2]\n[[:b, 2]]\n[[:a, 1], [:b, 2]]\n[3, 2]\n[3, 3]\n[\"a\", \"b\"]\n",
    );
    let cases = [
        ("p([1].max(-1))\n", "negative size (-1)"),
        (
            "p([1, 2].min(nil) { |left, right| left <=> right })\n",
            "undefined method min for [1, 2] with [nil]",
        ),
        (
            "p([1, 2].max(nil))\n",
            "undefined method max for [1, 2] with [nil]",
        ),
        (
            "p((1..).max(2))\n",
            "cannot get the maximum of endless range",
        ),
        (
            "p((..1).min(2))\n",
            "cannot get the minimum of beginless range",
        ),
    ];
    assert_both_oracles_refuse("max_and_min_counted_refusals.pdx", None, &cases);
}

/// An expression read for a value it did not produce refuses on both
/// oracles (#473, #624), named as the program wrote it: as an element, an
/// argument, a receiver, an interpolation, and an operand. The compiler
/// read the missing value as nil and ran on.
#[test]
fn an_expression_that_produced_no_value_refuses_on_both_oracles() {
    let cases = [
        ("list = [puts(1)]\n", "puts produced no value"),
        ("p(puts(1))\n", "puts produced no value"),
        ("x = \"#{puts(1)}\"\n", "puts produced no value"),
        ("p(puts(1).length)\n", "puts produced no value"),
        ("x = 1 + puts(1)\n", "puts produced no value"),
        ("def show = puts(1)\np([show])\n", "show produced no value"),
        (
            "def go = yield\np([go { puts 1 }])\n",
            "go produced no value",
        ),
        (
            "def twice\n  1 + yield\nend\np(twice { puts 1 })\n",
            "twice's block produced no value",
        ),
    ];
    assert_both_oracles_refuse("produced_no_value.pdx", None, &cases);
}

/// A def with an empty body could never produce a value, so by ADR 0012's
/// dividing rule reading it refuses, on both oracles, rather than answering
/// Ruby's nil (#420).
#[test]
fn an_empty_def_produces_no_value_on_both_oracles() {
    let cases = [
        ("def foo\nend\n\np foo\n", "foo produced no value"),
        ("def foo\nend\n\np(foo)\n", "foo produced no value"),
        (
            "def foo\nend\n\nx = foo\n",
            "assignment to x produced no value",
        ),
    ];
    assert_both_oracles_refuse("empty_def.pdx", None, &cases);
}

/// A method handed a block and asked of nil refuses as one without a
/// block does (#592): by the method's name, with the way forward, on both
/// oracles. It said only that the block method was undefined, naming no
/// receiver.
#[test]
fn a_block_method_asked_of_nil_refuses_as_a_plain_one_does() {
    let cases = [
        (
            "groups = [[\"a\"]]\ngroups[4].each do |word|\n  puts word\nend\n",
            "nil has no method 'each' — handle the nil case first",
        ),
        (
            "groups = [[\"a\"]]\np(groups[4].map { it })\n",
            "nil has no method 'map' — handle the nil case first",
        ),
    ];
    assert_both_oracles_refuse("block_method_of_nil.pdx", None, &cases);
}

/// A comparator block's rebindings carry from one comparison to the next
/// on both implementations, in Ruby's call order — the hosted evaluator
/// had kept each inside its comparison — and `min`/`max` order arrays of
/// arrays element by element (#104; Ruby 4.0.9, the expected lines).
#[test]
fn comparators_carry_their_rebindings_and_arrays_order() {
    assert_both_print(
        "evaluator_stateful_comparator.pdx",
        "mutable counter = -2\np([11, 12, 22, 33].min { |left, right| counter += 1 })\np(counter)\nmutable calls = 0\nsorted = [3, 1, 2].sort { |left, right|\n  calls += 1\n  left <=> right\n}\np(sorted)\np(calls > 0)\np([[1, 2], [3, 4, 5], [6, 7, 8, 9]].max)\np([[1, 2], [3, 4, 5], [6, 7, 8, 9]].min)\np([[2], [1, 9]].minmax)\n",
        "12\n1\n[1, 2, 3]\ntrue\n[6, 7, 8, 9]\n[1, 2]\n[[1, 9], [2]]\n",
    );
}

/// `sum` is Ruby's `rb_ary_sum` (#104): integers exactly, then from the
/// first float Kahan–Babuska compensated summation, so `[0.1, 0.2,
/// 0.3].sum` is 0.6 — the naive running total's 0.6000000000000001 was a
/// silent divergence — and anything else through `+`, with an init and a
/// block as Ruby's take them (Ruby 4.0.9, the expected lines).
#[test]
fn array_sum_matches_ruby() {
    assert_both_print(
        "evaluator_array_sum.pdx",
        "p([1, 2, 3].sum)\np([1, 2, 3].sum { |number| number * 10 })\np([1, 2, 3].sum(1) { |number| number * 10 })\np([2.7800000000000002, 5.0, 2.5, 4.44, 3.89, 3.89, 4.44, 7.78, 5.0, 2.7800000000000002, 5.0, 2.5].sum)\np([0.1, 0.2, 0.3].sum)\np([1, 0.1, 0.2].sum)\np([0.1, 0.2, 0.3].sum(1))\np([1, 2].sum(0.5))\np([1.0, 1.0 / 0.0].sum)\np([1.0 / 0.0, -1.0 / 0.0].sum.nan?)\np([].sum(-1))\np([].sum)\np([1, 2, 3].sum(10))\np([\"a\", \"b\", \"c\"].sum(\"\"))\np([[1], [2]].sum([]))\np([0.1, 0.2, 0.3].sum { |number| number * 2 })\nhalves = [1, 2].sum { it * 0.5 }\np(halves.nan?)\nshifted = [1].sum(0.5)\np(shifted.nan?)\n",
        "6\n60\n61\n50.0\n0.6\n1.3\n1.6\n3.5\nInfinity\ntrue\n-1\n0\n16\n\"abc\"\n[1, 2]\n1.2\nfalse\nfalse\n",
    );
}

/// A builtin handed `nil` sees `nil`, on both implementations: the hosted
/// evaluator had passed its arguments through `first`, whose answer for a
/// nil argument is the present nil ADR 0005 keeps apart from absence — so
/// `[1, nil].include?(nil)` was false hosted, true on the seed and in Ruby.
#[test]
fn a_builtin_handed_nil_sees_nil() {
    assert_both_print(
        "evaluator_nil_argument.pdx",
        "p([1, nil].include?(nil))\np([1, nil].index(nil))\np([1, nil].count(nil))\np({nil => 1}.key?(nil))\np([[\"a\", 1], [nil, nil]].assoc(nil))\n",
        "true\n1\n1\ntrue\n[nil, nil]\n",
    );
}

/// `at`, `dig`, `assoc`, `rassoc`, `transpose`, `to_h`, `rfind`, and
/// `reverse_each` (#104), Ruby's answers (4.0.9, the expected lines).
/// `at` and `dig` answer maybes as `[]` does; `dig` walks arrays and
/// hashes alike; a ragged `transpose` and a `to_h` element that is not a
/// pair refuse in Ruby's words.
#[test]
fn array_lookups_and_reshapes_match_ruby() {
    assert_both_print(
        "evaluator_array_lookups_reshapes.pdx",
        "p([1, 2, 3].at(0))\np([1, 2, 3].at(-1))\np([1, 2, 3].at(5))\np([[1, [2, 3]]].dig(0, 1, 0))\np([[1, 2]].dig(0, 5))\np([1, {a: [7]}].dig(1, :a, 0))\np([[1, :one], [2, :two]].assoc(2))\np([[1, :one], [2, :two]].assoc(3))\np([[1, :one], [2, :two]].rassoc(:one))\np([[1, :one], [2, :two]].rassoc(:three))\np([[1, 2], [3, 4], [5, 6]].transpose)\np([].transpose)\np([[1, :a], [2, :b]].to_h)\np([1, 2].to_h { |number| [number, number * 10] })\np([1, 2, 3].rfind { |number| number < 3 })\np([1, 2, 3].rfind { |number| number > 5 })\nmutable seen = []\nanswer = [1, 2, 3].reverse_each { |number| seen = seen + [number] }\np(seen)\np(answer)\n",
        "1\n3\nnil\n2\nnil\n7\n[2, :two]\nnil\n[1, :one]\nnil\n[[1, 3, 5], [2, 4, 6]]\n[]\n{1 => :a, 2 => :b}\n{1 => 10, 2 => 20}\n2\nnil\n[3, 2, 1]\n[1, 2, 3]\n",
    );
    let cases = [
        (
            "p([[1, 2], [3]].transpose)\n",
            "element size differs (1 should be 2)",
        ),
        (
            "p([1].to_h)\n",
            "wrong element type Integer at 0 (expected array)",
        ),
        (
            "p([[1]].to_h)\n",
            "wrong array length at 0 (expected 2, was 1)",
        ),
        (
            "p([[1, 2]].dig(0, 0, 1))\n",
            "Integer does not have #dig method",
        ),
    ];
    assert_both_oracles_refuse("array_lookups_reshapes_refusal.pdx", None, &cases);
}

/// Array's set arithmetic (#104): `-` and its named twin `difference`,
/// `union`, `intersection`, and `intersect?`, matching elements by `eql?`
/// as Ruby's do — so `[1, 1.0] - [1]` keeps the float (Ruby 4.0.9, the
/// expected lines). `|` and `&` stay out of the grammar (ADR 0003); the
/// named methods are the spelling.
#[test]
fn array_set_arithmetic_matches_ruby() {
    assert_both_print(
        "evaluator_array_set_arithmetic.pdx",
        "p([1, 2, 2, 3] - [2])\np([1, 1.0] - [1])\np([1, 2, 3].difference([2], [3]))\np([1, 2, 3].difference)\np([1, 2].union([2, 3], [3, 4]))\np([1, 1].union)\np([1, 2, 2, 3].intersection([2, 3, 4], [3, 2]))\np([1, 1.0].intersection([1.0]))\np([1, 2].intersect?([2, 3]))\np([1, 2].intersect?([3]))\np([].union([]))\nmutable left = [1, 2, 3]\nleft -= [2]\np(left)\n",
        "[1, 3]\n[1.0]\n[1]\n[1, 2, 3]\n[1, 2, 3, 4]\n[1]\n[2, 3]\n[1.0]\ntrue\nfalse\n[]\n[1, 3]\n",
    );
}

/// `partition`, `one?`, and `minmax` (#104), Ruby's answers (4.0.9, the
/// expected lines): `minmax` is `min` and `max` together — maybes, a
/// comparator block included — and the other two take a true-or-false
/// block, as `select` does.
#[test]
fn array_partition_one_minmax_match_ruby() {
    assert_both_print(
        "evaluator_array_partition_minmax.pdx",
        "p([1, 2, 3, 4].partition { it.even? })\np([].partition { true })\np([1, 2, 3].one? { it > 2 })\np([1, 2, 3].one? { it > 1 })\np([].one? { true })\np([3, 1, 2].minmax)\np([].minmax)\np([\"b\", \"a\"].minmax)\np([3, 1, 2].minmax { |left, right| right <=> left })\np([1, 2.5].minmax)\np((1..4).minmax)\n",
        "[[2, 4], [1, 3]]\n[[], []]\ntrue\nfalse\nfalse\n[1, 3]\n[nil, nil]\n[\"a\", \"b\"]\n[3, 1]\n[1, 2.5]\n[1, 4]\n",
    );
    let cases = [
        (
            "p([1, 2].partition { 1 })\n",
            "partition's block must answer true or false",
        ),
        (
            "p([1, 2].one? { nil })\n",
            "one?'s block must answer true or false",
        ),
    ];
    assert_both_oracles_refuse("array_partition_refusal.pdx", None, &cases);
}

/// `rotate`, `values_at`, and `each_index` (#104), Ruby's answers (4.0.9,
/// the expected lines): `values_at` pads what lies past the end with nil,
/// a range's too, and a range starting before the array refuses in Ruby's
/// words.
#[test]
fn array_rotate_values_at_each_index_match_ruby() {
    assert_both_print(
        "evaluator_array_rotate_values_at.pdx",
        "p([1, 2, 3].rotate)\np([1, 2, 3].rotate(2))\np([1, 2, 3].rotate(-1))\np([1, 2, 3].rotate(7))\np([].rotate(3))\np([1, 2, 3, 4, 5].values_at)\np([1, 2, 3, 4, 5].values_at(1, 0, 5, -1, -8, 10))\np([1, 2, 3, 4, 5].values_at(0..2, 1...3, 2..-2))\np([1, 2, 3, 4, 5].values_at(6..4))\np([0, 1].values_at(0..3))\np([0, 1].values_at(2..4))\np([].values_at(1..3))\np([1, 2, 3, 4].values_at(1..))\np([1, 2, 3, 4].values_at(..2))\np([1, 2, 3, 4].values_at(...2))\nmutable seen = []\nanswer = [5, 6].each_index { |index| seen = seen + [index] }\np(seen)\np(answer)\n",
        "[2, 3, 1]\n[3, 1, 2]\n[3, 1, 2]\n[2, 3, 1]\n[]\n[]\n[2, 1, nil, 5, nil, nil]\n[1, 2, 3, 2, 3, 3, 4]\n[]\n[0, 1, nil, nil]\n[nil, nil, nil]\n[nil, nil, nil]\n[2, 3, 4]\n[1, 2, 3]\n[1, 2]\n[0, 1]\n[5, 6]\n",
    );
    let cases = [("p([1, 2, 3].values_at(-5..1))\n", "-5..1 out of range")];
    assert_both_oracles_refuse("array_values_at_refusal.pdx", None, &cases);
}

/// The index family (#104): `index` and its twin `find_index` by value or
/// by a true-or-false block, and `rindex` from the far end, each a maybe
/// (ADR 0010) that asks Ruby's `==` of a value (Ruby 4.0.9, the expected
/// lines).
#[test]
fn array_index_family_matches_ruby() {
    assert_both_print(
        "evaluator_array_index_family.pdx",
        "p([3, 1, 2].find_index(1))\np([3, 1, 2].find_index { it < 3 })\np([3, 1, 2].index { it > 5 })\np([1, 2, 1].rindex(1))\np([1, 2, 1].rindex { it == 2 })\np([1, 2, 1].rindex(9))\np([1, 2, 3].rindex { it > 1 })\np([].rindex(1))\np([1, 2.0].rindex(2))\n",
        "1\n1\nnil\n2\n1\nnil\n2\nnil\n1\n",
    );
    let cases = [(
        "p([1, 2].rindex { 1 })\n",
        "rindex's block must answer true or false",
    )];
    assert_both_oracles_refuse("array_index_family_refusal.pdx", None, &cases);
}

/// `take`, `drop`, `take_while`, and `drop_while` (#104): the ends of an
/// array by count or by a true-or-false block, answering new arrays (Ruby
/// 4.0.9, the expected lines). A negative count refuses in Ruby's words,
/// and a block answering anything but true or false refuses as `select`'s
/// does.
#[test]
fn array_take_and_drop_match_ruby() {
    assert_both_print(
        "evaluator_array_take_drop.pdx",
        "p([1, 2, 3].take(2))\np([1, 2].take(99))\np([1].take(0))\np([].take(3))\np([1, 2, 3, 4, 5].drop(2))\np([1, 2].drop(2))\np([].drop(0))\np([1, 2].drop(0))\np([1, 2].drop(3))\np([1, 2, 3].take_while { it < 3 })\np([1, 2, 3, 4].drop_while { it < 4 })\np([5, 1].take_while { it > 9 })\np([1, 2].drop_while { true })\n",
        "[1, 2]\n[1, 2]\n[]\n[]\n[3, 4, 5]\n[]\n[]\n[1, 2]\n[]\n[1, 2]\n[4]\n[]\n[]\n",
    );
    let cases = [
        ("p([1].take(-3))\n", "attempt to take negative size"),
        ("p([1, 2].drop(-3))\n", "attempt to drop negative size"),
        (
            "p([1, 2].take_while { 1 })\n",
            "take_while's block must answer true or false",
        ),
        (
            "p([1, 2].drop_while { nil })\n",
            "drop_while's block must answer true or false",
        ),
    ];
    assert_both_oracles_refuse("array_take_drop_refusal.pdx", None, &cases);
}

/// A struct may have no fields — Ruby's empty Struct, and a class that is
/// only methods — on both implementations; the seed had refused one the
/// compiler already built.
#[test]
fn a_struct_may_have_no_fields() {
    assert_both_print(
        "evaluator_fieldless_struct.pdx",
        "struct Empty\nend\nclass Greeter\n  def hello = \"hi\"\nend\np(Empty.new)\np(Empty.new == Empty.new)\np(Greeter.new.hello)\nputs(Empty.new.to_s)\n",
        "Empty()\ntrue\n\"hi\"\nEmpty()\n",
    );
}

/// `digits`, `ord`, and `size` (#107): place values least significant
/// first in any radix from 2 up, an Integer's `ord` is itself, and its
/// `size` is the 8 bytes Ruby reports for a 64-bit machine integer (Ruby
/// 4.0.9, the expected lines). A bad radix or a negative self refuses in
/// Ruby's words.
#[test]
fn integer_digits_ord_size_match_ruby() {
    assert_both_print(
        "evaluator_integer_digits.pdx",
        "p(12345.digits)\np(12345.digits(7))\np(0.digits)\np(0.digits(7))\np(1234.digits(16))\np(1234.digits(100))\np(980099.digits(100))\np(20.ord)\np(-10.ord)\np(-1.size)\np(4091.size)\np(9223372036854775807.digits.size)\n",
        "[5, 4, 3, 2, 1]\n[4, 6, 6, 0, 5]\n[0]\n[0]\n[2, 13, 4]\n[34, 12]\n[99, 0, 98]\n20\n-10\n8\n8\n19\n",
    );
    let cases = [
        ("p(12345.digits(1))\n", "invalid radix 1"),
        ("p(12345.digits(0))\n", "invalid radix 0"),
        ("p(12345.digits(-2))\n", "negative radix"),
        ("p(-12345.digits(7))\n", "out of domain"),
        ("p(-12345.digits)\n", "out of domain"),
    ];
    assert_both_oracles_refuse("integer_digits_refusal.pdx", None, &cases);
}

/// `gcd`, `lcm`, and `gcdlcm` (#107): magnitudes, never a sign, a zero
/// giving the other side's magnitude to `gcd` and zero to `lcm` (Ruby
/// 4.0.9, the expected lines). An answer past the 64-bit integers refuses.
#[test]
fn integer_divisors_match_ruby() {
    assert_both_print(
        "evaluator_integer_divisors.pdx",
        "p(1.lcm(1))\np(398.lcm(398))\np(200.lcm(2001))\np(99.lcm(90))\np(-12.lcm(6))\np(12.lcm(-6))\np(-100.lcm(-100))\np(0.lcm(5))\np(1.gcdlcm(1))\np(-12.gcdlcm(6))\np(0.gcdlcm(0))\np(10.gcdlcm(5))\np(-12.gcd(18))\np((-9223372036854775807 - 1).gcd(2))\n",
        "1\n398\n400200\n990\n12\n12\n100\n0\n[1, 1]\n[6, 12]\n[0, 0]\n[5, 10]\n6\n2\n",
    );
    let cases = [
        (
            "p(3037000500.lcm(3037000501))\n",
            "3037000500.lcm(3037000501) overflows the 64-bit integers",
        ),
        (
            "p((-9223372036854775807 - 1).gcd(0))\n",
            "-9223372036854775808.gcd(0) overflows the 64-bit integers",
        ),
    ];
    assert_both_oracles_refuse("integer_divisors_refusal.pdx", None, &cases);
}

/// An array's membership questions ask Ruby's `==` of each element, as
/// Ruby's do — `include?`, `member?`, `index`, and `count` of a value — so
/// `[1, 2].include?(1.0)` is true (Ruby 4.0.9, the expected lines).
#[test]
fn array_membership_asks_rubys_equality() {
    assert_both_print(
        "evaluator_array_membership.pdx",
        "p([1, 2].include?(1.0))\np([1, 2].index(2.0))\np([1, 1.0, 2].count(1))\np([[1]].include?([1.0]))\np([1, 2].member?(2.0))\np([1, 2].include?(3))\np([\"a\"].index(\"b\"))\n",
        "true\n1\n2\ntrue\ntrue\nfalse\nnil\n",
    );
}

/// `div`, `remainder`, and `ceildiv` (ADR 0018, #107): `div` is Ruby's
/// `(x / y).floor`, `remainder` keeps the dividend's sign, and `ceildiv`
/// rounds the quotient up; any zero divisor refuses, a float one too
/// (Ruby 4.0.9).
#[test]
fn integer_quotients_match_ruby() {
    assert_evaluator_matches_seed(
        "evaluator_integer_quotients.pdx",
        "p(2.div(2))\np(8192.div(-10))\np(-8192.div(10))\np(-8192.div(-10))\np(5.div(2.0))\np(1.div(0.2))\np(1.div(0.16))\np(1.div(0.169))\np(-1.div(50.4))\np(5.5.div(2))\np(-5.5.div(2))\np(7.remainder(3))\np(-7.remainder(3))\np(7.remainder(-3))\np(5.remainder(3.0))\np(5.remainder(3.3))\np(7.5.remainder(2))\np(-7.remainder(2.5))\np(13.remainder(4.0))\np(5.remainder(-(1.0 / 0.0)))\np(-5.0.remainder(1.0 / 0.0))\np(0.ceildiv(3))\np(1.ceildiv(3))\np(4.ceildiv(3))\np(4.ceildiv(-3))\np(-4.ceildiv(3))\np(-4.ceildiv(-3))\np(3.ceildiv(1.2))\n",
    );
    let cases = [
        ("p(13.div(0))\n", "divided by 0"),
        ("p(0.div(0.0))\n", "divided by 0"),
        ("p(5.remainder(0))\n", "divided by 0"),
        ("p(5.remainder(0.0))\n", "divided by 0"),
        ("p(5.ceildiv(0))\n", "divided by 0"),
        (
            "p((0.0 / 0.0).div(1))\n",
            "NaN.div(1) has no integer quotient",
        ),
    ];
    assert_both_oracles_refuse("integer_quotient_refusal.pdx", None, &cases);
}

/// A float `%` is Ruby's `flomod`: a zero keeps its sign, an infinite
/// modulus answers the dividend or its own infinity, and NaN spreads
/// (Ruby 4.0.9).
#[test]
fn float_modulo_matches_ruby() {
    assert_evaluator_matches_seed(
        "evaluator_float_modulo.pdx",
        "p(-0.0 % 42)\np(4.2 % -(1.0 / 0.0))\np(4.2 % (1.0 / 0.0))\np((0.0 / 0.0) % 42)\np((1.0 / 0.0) % 42)\np(4.2 % (0.0 / 0.0))\np(-0.0 % (1.0 / 0.0))\np(6543.21 % 137.24)\np(-7.5 % 2)\np(7.5 % -2)\np(-1.0 % 1)\n",
    );
}

/// Ruby's named division (ADR 0018, #108): `fdiv` and Float's `quo` divide
/// as floats, `modulo` is `%`, and `divmod` answers the floored quotient and
/// the remainder together — Ruby's `flodivmod` once a float is involved, so
/// a zero's sign and an infinite divisor answer as Ruby's do (4.0.9).
#[test]
fn named_division_matches_ruby() {
    assert_evaluator_matches_seed(
        "evaluator_named_division.pdx",
        "p(1.0.fdiv(2))\np(7.fdiv(2))\np(1.fdiv(0))\np(-1.fdiv(0.0))\np(0.fdiv(0).nan?)\np(2.5.quo(2))\np(7.modulo(3))\np(-7.modulo(3))\np(3.14.modulo(2))\np(-2.5.modulo(1))\np(7.divmod(2))\np(-7.divmod(2))\np(7.divmod(-2))\np(3.14.divmod(2))\np(-1.0.divmod(1))\np(0.59.divmod(7.761021455128987e-11).first)\np(1.0.divmod(1.0 / 0.0))\np(-1.0.divmod(1.0 / 0.0))\np(7.divmod(2.5))\np(-0.0.divmod(1))\n",
    );
    let cases = [
        (
            "p((0.0 / 0.0).divmod(1))\n",
            "NaN.divmod(1) has no integer quotient",
        ),
        (
            "p(1.0.divmod(0.0 / 0.0))\n",
            "1.0.divmod(NaN) has no integer quotient",
        ),
        (
            "p((1.0 / 0.0).divmod(1))\n",
            "Infinity.divmod(1) has no integer quotient",
        ),
        ("p(1.divmod(0))\n", "divided by 0"),
        ("p(1.0.divmod(0))\n", "divided by 0"),
        ("p(1.divmod(0.0))\n", "divided by 0"),
        ("p(7.modulo(0))\n", "divided by 0"),
        (
            "p(1e30.divmod(1))\n",
            "1.0e+30.divmod(1) overflows the 64-bit integers",
        ),
    ];
    assert_both_oracles_refuse("named_division_refusal.pdx", None, &cases);
}

/// Past the 64-bit integers Ruby reaches for a bignum; Portland has none,
/// so every integer operation refuses there rather than wrapping — a
/// release build's silent `i64::MAX + 1 == i64::MIN` is the divergence.
#[test]
fn integer_overflow_refuses_rather_than_wrapping() {
    let biggest = "9223372036854775807";
    let smallest = "(-9223372036854775807 - 1)";
    assert_evaluator_matches_seed(
        "evaluator_integer_edges.pdx",
        &format!(
            "p({biggest})\np({smallest})\np({biggest} - 1 + 1)\np(-{biggest})\nzero = 0.0\np(-zero)\np({smallest} % -1)\np({smallest}.remainder(-1))\np({smallest}.divmod(1))\n"
        ),
    );
    let cases = [
        (
            format!("p({smallest} / -1)\n"),
            "-9223372036854775808 / -1 overflows the 64-bit integers",
        ),
        (
            format!("p({smallest}.divmod(-1))\n"),
            "-9223372036854775808 / -1 overflows the 64-bit integers",
        ),
        (
            format!("p({biggest} + 1)\n"),
            "9223372036854775807 + 1 overflows the 64-bit integers",
        ),
        (
            format!("p({smallest} - 1)\n"),
            "-9223372036854775808 - 1 overflows the 64-bit integers",
        ),
        (
            "p(4611686018427387904 * 2)\n".to_string(),
            "4611686018427387904 * 2 overflows the 64-bit integers",
        ),
        (
            format!("x = {smallest}\np(-x)\n"),
            "-(-9223372036854775808) overflows the 64-bit integers",
        ),
        (
            format!("p({smallest}.abs)\n"),
            "-9223372036854775808.abs overflows the 64-bit integers",
        ),
        (
            format!("p({biggest}.succ)\n"),
            "9223372036854775807.succ overflows the 64-bit integers",
        ),
        (
            format!("p([{biggest}, 1].sum)\n"),
            "9223372036854775807 + 1 overflows the 64-bit integers",
        ),
        (
            format!("mutable total = {biggest}\ntotal += 1\n"),
            "9223372036854775807 + 1 overflows the 64-bit integers",
        ),
    ];
    let cases: Vec<(&str, &str)> = cases
        .iter()
        .map(|(source, expected)| (source.as_str(), *expected))
        .collect();
    assert_both_oracles_refuse("integer_overflow.pdx", None, &cases);
}

/// `class` is a spelling of `struct` (ADR 0056, #127): the same values on
/// both oracles, and the three Ruby shapes it has no Portland meaning for —
/// inheritance, `class << self`, and instance variables — refuse with the
/// rewrite named, the same sentence on both.
#[test]
fn class_is_a_spelling_of_struct_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_class.pdx",
        "class Point\n  x\n  y\n  def sum = x + y\n  class Label\n    text\n  end\nend\np Point.new(x: 1, y: 2)\nputs Point.new(x: 1, y: 2).sum\np Point::Label.new(text: \"origin\")\n",
    );
    let cases = [
        (
            "class Token < Node\n  text\nend\n",
            "'class Token < Node' inherits, and Portland has no inheritance — move Node's shared methods into a trait and 'include' it",
        ),
        (
            "struct Token < Node\n  text\nend\n",
            "'struct Token < Node' inherits, and Portland has no inheritance — move Node's shared methods into a trait and 'include' it",
        ),
        (
            "class << self\n  def build = 1\nend\n",
            "'class << self' has no Portland meaning — write each method as 'def self.name' in the type's body",
        ),
        (
            "class Counter\n  count\n  def bump = @count + 1\nend\n",
            "'@count' is an instance variable, which Portland does not have — a field is read by its bare name, 'count'",
        ),
        (
            "@@total = 0\n",
            "'@@total' is a class variable, which Portland does not have — a value lives in a local, a field, or a constant",
        ),
    ];
    assert_both_oracles_refuse("class_refusal.pdx", None, &cases);
}

/// `;` ends a statement where a newline would (#136) — Ruby's separator,
/// which no ADR removes — at the top level, in a def, a type body, and a
/// block; inside a string it is just a character.
#[test]
fn semicolons_separate_statements_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_semicolons.pdx",
        "a = 1; b = 2; p a + b\ndef five; 5; end\np five\nclass Pair; left; right; end\np Pair.new(left: 1, right: 2)\n[1, 2].each { |number| doubled = number * 2; p doubled }\nputs \"a; b\"\n",
    );
}

/// A backslash before a newline joins the two lines (#137), as in Ruby;
/// anywhere else outside a string it still refuses, naming where it may go.
#[test]
fn backslash_continues_a_line_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_continuation.pdx",
        "total = 1 + \\\n  2\np total\nputs \\\n  \"hi\"\nputs \"a \\\\ b\"\n",
    );
    let cases = [(
        "x = 1 \\ 2\n",
        "a backslash outside a string continues a line, so a newline must follow it",
    )];
    assert_both_oracles_refuse("continuation_refusal.pdx", None, &cases);
}

/// A file saved with Windows line endings reads as Ruby reads it (#138):
/// every `\r\n` is a newline, inside strings and heredocs too.
#[test]
fn crlf_line_endings_read_as_newlines_on_both_oracles() {
    let source = "x = \"a\r\nb\"\r\np x\r\ny = <<~EOS\r\n  hi\r\nEOS\r\np y\r\ntotal = 1 + \\\r\n  2\r\np total\r\n";
    assert_evaluator_matches_seed("evaluator_crlf.pdx", source);
    // Both agreeing is not enough — both keeping the `\r` would agree too.
    // Ruby 4.0.9 prints this for the same bytes.
    let sample = std::env::temp_dir().join("crlf_against_ruby.pdx");
    std::fs::write(&sample, source).unwrap();
    let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert_eq!(
        String::from_utf8(seed.stdout).unwrap(),
        "\"a\\nb\"\n\"hi\\n\"\n3\n"
    );
}

/// Newlines inside brackets, and after an operator that ends a line, don't
/// end the statement (#143) — Ruby's rule. Trailing commas close as Ruby
/// allows them.
#[test]
fn newlines_inside_brackets_and_after_operators_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_multiline.pdx",
        "numbers = [\n  1,\n  2,\n]\np numbers\nsettings = {\n  color: \"red\",\n  \"size\" => 3,\n}\np settings\ndef add(left, right) = left + right\np add(\n  1,\n  2,\n)\ntotal = 1 +\n  2 *\n  3\np total\nready = true &&\n  false ||\n  true\np ready\nsame = 1 ==\n  1\np same\ngrouped = (\n  4 - 1\n)\np grouped\n",
    );
}

/// The first published gem to load unmodified: htmldog 1.0.0's
/// `lib/htmldog.rb`, byte for byte as rubygems.org serves it, on both
/// implementations, answering what Ruby 4.0.9 answers for the same driver
/// (found by ruby_research's first-gem-candidates report). A differential
/// check alone would pass if both agreed on something Ruby doesn't say.
#[test]
fn htmldog_loads_unmodified_on_both_oracles() {
    let ruby_says = "\"1.0.0\"\n78\n[\"a\", \"abbr\", \"acronym\"]\n[\"h1\", \"h2\", \"h3\", \"h4\", \"h5\", \"h6\"]\n\"h1h2h3h4h5h6\"\ntrue\n71\n";
    let driver = format!(
        "{}/tests/fixtures/gems/htmldog-1.0.0/load.pdx",
        env!("CARGO_MANIFEST_DIR")
    );
    let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .output()
        .expect("failed to run pdx");
    assert_eq!(String::from_utf8(seed.stdout).unwrap(), ruby_says);
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&driver)
        .output()
        .expect("failed to run pdx");
    assert_eq!(String::from_utf8(hosted.stdout).unwrap(), ruby_says);
}

/// A leading `::` names the top-level constant or type (#147), a second
/// spelling of the bare name since no-shadow allows no other reading; an
/// attached `::` still reaches inside a namespace.
#[test]
fn leading_colons_name_the_top_level_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_leading_colons.pdx",
        "TOP = 1\np ::TOP\nmodule Config\n  LIMIT = 4\n  def self.twice = LIMIT * 2\nend\nx = ::Config::LIMIT\np x\np(::TOP + 1)\np ::Config.twice\n",
    );
    let cases = [(
        "p ::nope\n",
        "a leading '::' names a top-level constant or type — write '::Name'",
    )];
    assert_both_oracles_refuse("leading_colons_refusal.pdx", None, &cases);
}

/// The compact nested form, `class Deck::Card` (#146), is `module Deck`
/// holding `class Card`, as `module A::B` is its nested blocks (ADR 0021).
#[test]
fn compact_nested_types_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_compact_types.pdx",
        "module Deck\nend\nclass Deck::Card\n  rank\n  def label = \"card #{rank}\"\nend\nstruct Game::Table::Seat\n  number\nend\np Deck::Card.new(rank: 7).label\np Game::Table::Seat.new(number: 2)\nmodule Formats\n  trait Loud\n    def shout = label.upcase\n  end\nend\nclass Sign\n  label\n  include Formats::Loud\nend\np Sign.new(label: \"open\").shout\n",
    );
    let cases = [(
        "class Deck::Card < Base\n  rank\nend\n",
        "'class Deck::Card < Base' inherits, and Portland has no inheritance — move Base's shared methods into a trait and 'include' it",
    )];
    assert_both_oracles_refuse("compact_type_refusal.pdx", None, &cases);
}

/// A type body holds constants (#145), ADR 0053's rules in a third home:
/// `Token::KINDS` from outside, bare from the type's own methods and type
/// functions, bound once.
#[test]
fn constants_in_a_type_body_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_type_constants.pdx",
        "class Token\n  KINDS = %i[word space]\n  LIMIT = 3\n  ALL = KINDS.length + LIMIT\n  text\n  def known? = KINDS.length == 2\n  def self.limit = LIMIT\nend\np Token::KINDS\np Token::ALL\np Token.new(text: \"a\").known?\np Token.limit\nmodule Shop\n  struct Price\n    CURRENCY = \"USD\"\n    cents\n    def label = \"#{cents} #{CURRENCY}\"\n  end\nend\np Shop::Price::CURRENCY\np Shop::Price.new(cents: 5).label\n",
    );
    let cases = [(
        "class Token\n  LIMIT = 3\n  LIMIT = 4\n  text\nend\n",
        "'LIMIT' is a constant — it is bound once",
    )];
    assert_both_oracles_refuse("type_constant_refusal.pdx", None, &cases);
}

/// `yield` hands values to the block (#144), paren-less or in parens, as
/// Ruby does: named parameters take them, and `it` takes a lone one.
#[test]
fn yield_passes_values_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_yield_values.pdx",
        "def each_pair\n  yield 1, 2\n  yield(3, 4)\nend\neach_pair { |left, right| p left + right }\ndef configure\n  yield \"config\"\nend\nconfigure { p it }\ndef doubled\n  value = yield(21)\n  value * 2\nend\np(doubled { |number| number })\ndef guarded\n  yield if true\nend\nguarded { p \"bare\" }\n",
    );
}

/// A character outside ASCII, outside a string or comment, refuses with one
/// sentence on both oracles (#139) — the seed had panicked slicing inside it,
/// and the compiler had read `café` as `caf`.
#[test]
fn non_ascii_outside_a_string_refuses_on_both_oracles() {
    let cases = [(
        "café = 1\n",
        "'é' is outside a string or comment, where Portland reads only ASCII",
    )];
    assert_both_oracles_refuse("non_ascii_refusal.pdx", None, &cases);
}

/// A symbol answers Ruby's text queries about its name (#112), as Ruby 4.0.9
/// answers them, and indexes its name as text.
#[test]
fn symbol_text_queries_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_symbol_text.pdx",
        "p :abc.length\np :abc.size\np :\"\".empty?\np :abc.start_with?(\"a\")\np :abc.end_with?(\"bc\")\np :abc.name\np :abc.id2name\np :abc[1]\np :abc[0..1]\np :abc[9]\np :\"céréale\".length\n",
    );
}

/// Case equality (#150, #151): `case/when` and the `===` operator match a
/// type name by type, a range by the numbers it covers, a struct by its own
/// `def ===`, and anything else by equality — where `when` had compared by
/// equality alone, so `when 1..9` silently missed.
#[test]
fn case_equality_on_both_oracles() {
    assert_evaluator_matches_seed(
        "evaluator_case_equality.pdx",
        "x = 5\ncase x\nwhen 1..9 then p \"range\"\nelse p \"no\"\nend\ncase x\nwhen Integer then p \"type\"\nelse p \"no\"\nend\ncase 2.5\nwhen 1..3 then p \"float in range\"\nend\ncase \"a\"\nwhen Integer then p \"int\"\nwhen String then p \"string\"\nend\nstruct Even\n  unused\n  def ===(other) = other % 2 == 0\nend\ncase 4\nwhen Even.new(unused: 0) then p \"even\"\nelse p \"odd\"\nend\nstruct Point\n  x\nend\ncase Point.new(x: 1)\nwhen Point then p \"point\"\nend\np(true === true)\np(Integer === 5)\np((1..3) === 2)\np(String === 5)\ncase 1.0\nwhen 1 then p \"one\"\nend\np(1.0 === 1)\n",
    );
    let cases = [(
        "struct Odd\n  unused\n  def ===(other) = 1\nend\np(Odd.new(unused: 0) === 3)\n",
        "'===' answers true or false, got 1",
    )];
    assert_both_oracles_refuse("case_equality_refusal.pdx", None, &cases);
}

/// `clamp` by a range (#101): an exclusive range with an end has no top to
/// clamp to, and a range given backwards refuses as two bounds do.
#[test]
fn clamp_range_refusals_on_both_oracles() {
    let cases = [
        (
            "p 5.clamp(1...3)\n",
            "'clamp' cannot take an exclusive range — write 'low..high'",
        ),
        (
            "p 5.clamp(3..1)\n",
            "'clamp' takes the low bound first, got 3 then 1",
        ),
    ];
    assert_both_oracles_refuse("clamp_range_refusal.pdx", None, &cases);
}

/// A comparator block answering anything but an integer refuses (#99), in
/// ADR 0054's words for `<=>`, on both oracles.
#[test]
fn comparator_block_refusals_on_both_oracles() {
    let cases = [
        (
            "list = [1, 2]\np list.sort { |a, b| \"x\" }\n",
            "'sort' block answers -1, 0, or 1, got \"x\"",
        ),
        (
            "list = [1, 2]\np list.max { |a, b| true }\n",
            "'max' block answers -1, 0, or 1, got true",
        ),
    ];
    assert_both_oracles_refuse("comparator_refusal.pdx", None, &cases);
}

/// Three corrections to ADR 0054's build, each caught by an upstream
/// ruby/spec example: NaN does not order, backwards clamp bounds refuse
/// (on a Comparable struct too), and the two zeros are equal under `<=>`.
#[test]
fn ordering_refusals_on_both_oracles() {
    let cases = [
        (
            "puts((0.0 / 0.0) <=> 1.0)\n",
            "cannot apply '<=>' to NaN and 1.0",
        ),
        (
            "puts 5.clamp(9, 1)\n",
            "'clamp' takes the low bound first, got 9 then 1",
        ),
        (
            "struct Box\n  size\n  include Comparable\n  def <=>(other) = size <=> other.size\nend\nputs Box.new(size: 5).clamp(Box.new(size: 9), Box.new(size: 1)).size\n",
            "'clamp' takes the low bound first, got Box(size: 9) then Box(size: 1)",
        ),
    ];
    assert_both_oracles_refuse("ordering_refusal.pdx", None, &cases);
    assert_evaluator_matches_seed(
        "evaluator_zero_ordering.pdx",
        "puts(-0.0 <=> 0.0)\nputs(-0.0 <=> 0)\nputs(0.0 <=> 0)\nputs 5.clamp(5, 5)\n",
    );
}

/// Constants (ADR 0053): a def's reach — inside defs, struct methods, and
/// blocks, beside a module's constant of the same name — on both oracles.
#[test]
fn portland_evaluator_matches_the_seed_on_constants() {
    assert_evaluator_matches_seed(
        "evaluator_constants.pdx",
        "LIMIT = 9\nNAMES = %w[a b]\ndef over?(count) = count > LIMIT\nstruct Box\n  size\n  def full? = size >= LIMIT\nend\nmodule Config\n  LIMIT = 3\n  def scaled = LIMIT * 2\nend\nputs over?(10)\nputs Box.new(size: 9).full?\nputs NAMES.length\np([1].map { LIMIT + it })\nputs Config::LIMIT\nputs Config.scaled\nputs LIMIT\nx = 1\nputs x\n",
    );
}

/// Enumerable (#110), the second builtin trait: a struct that defines `each`
/// and includes it answers Ruby's Enumerable names through what its `each`
/// yields, a yield of several values packed as one array; the walks that
/// answer their receiver answer the struct; and the include without an
/// `each` refuses at the include, as Comparable's does without a `<=>`.
#[test]
fn enumerable_trait_on_both_oracles() {
    assert_both_print(
        "enumerable_trait.pdx",
        "struct Numerous\n  list\n  include Enumerable\n  def each\n    list.each { |item| yield item }\n  end\nend\nstruct Pairs\n  include Enumerable\n  def each\n    yield 1, 2\n    yield 3, 4, 5\n  end\nend\nnumerous = Numerous.new(list: [2, 5, 3, 6, 1, 4])\nnumerous.each { |item| p(item) }\np(numerous.map { |item| item * 2 })\np(numerous.to_a)\np(numerous.sort)\np(numerous.first)\np(numerous.first(2))\np(numerous.min)\np(numerous.include?(3))\np(numerous.count)\np(numerous.inject(0) { |sum, item| sum + item })\np(numerous.each_with_index { |item, index| } == numerous)\np(numerous.reverse_each { |item| } == numerous)\np(numerous.tally)\np(Pairs.new.to_a)\np(Pairs.new.first)\n",
        "2\n5\n3\n6\n1\n4\n[4, 10, 6, 12, 2, 8]\n[2, 5, 3, 6, 1, 4]\n[1, 2, 3, 4, 5, 6]\n2\n[2, 5]\n1\ntrue\n6\n21\ntrue\ntrue\n{2 => 1, 5 => 1, 3 => 1, 6 => 1, 1 => 1, 4 => 1}\n[[1, 2], [3, 4, 5]]\n[1, 2]\n",
    );
    let cases = [(
        "struct NoEach\n  include Enumerable\nend\n",
        "NoEach includes Enumerable but defines no 'each' — define it",
    )];
    assert_both_oracles_refuse("enumerable_refusal.pdx", None, &cases);
}

/// A refusal the renderer has no sentence for panics in its own words,
/// with the refusal written out (#678): a struct has no `inspect` method,
/// so the panic writes it with `inspect(value)`.
#[test]
fn portland_refusals_name_a_refusal_with_no_sentence() {
    let library = format!("{}/../compiler/refusals", env!("CARGO_MANIFEST_DIR"));
    let driver = std::env::temp_dir().join("refusals_unknown_driver.pdx");
    std::fs::write(
        &driver,
        format!(
            "require_relative \"{library}\"\n\
             struct StrayRefusal\n\
             \x20 name\n\
             end\n\
             puts render_refusal(StrayRefusal.new(name: \"x\"))\n"
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .output()
        .expect("failed to run pdx");
    assert!(
        !output.status.success(),
        "a refusal with no sentence should panic"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("refusals: no sentence for StrayRefusal(name: \"x\")"),
        "the panic should name the refusal:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `refusals.pdx` — the one place the checker's voice lives (ADR 0047 §4).
/// Every sentence shape the ADR pins, rendered from its tagged refusal, plus
/// the rulings the renderer owns: the dump's type spelling, fact–dash–hint
/// with the hint only where one exists, single quotes on source spellings,
/// the article by first letter, the plural by count, and truncation inside
/// the quotes. The pinned text is the ADR's — no oracle produces it.
#[test]
fn portland_refusals_render_the_house_voice() {
    let library = format!("{}/../compiler/refusals", env!("CARGO_MANIFEST_DIR"));
    let driver = std::env::temp_dir().join("refusals_driver.pdx");
    std::fs::write(
        &driver,
        format!(
            "require_relative \"{library}\"\n\
             puts render_refusal(ConditionRefusal.new(construct: \"if\", spelling: \"name\", type: StringType.new))\n\
             puts render_refusal(ConditionRefusal.new(construct: \"if\", spelling: \"user\", type: MaybeType.new(inner: StructType.new(name: \"User\"))))\n\
             puts render_refusal(ConditionRefusal.new(construct: \"if\", spelling: nil, type: MaybeType.new(inner: IntegerType.new)))\n\
             puts render_refusal(ConditionRefusal.new(construct: \"while\", spelling: nil, type: IntegerType.new))\n\
             puts render_refusal(OperandRefusal.new(operator: \"&&\", type: StringType.new))\n\
             puts render_refusal(NoMethodRefusal.new(name: \"knd\", spelling: \"token\", type: StructType.new(name: \"Token\")))\n\
             puts render_refusal(NoMethodRefusal.new(name: \"knd\", spelling: \"count\", type: IntegerType.new))\n\
             puts render_refusal(NoMethodRefusal.new(name: \"knd\", spelling: \"\\\"Shane\\\"\", type: StringType.new))\n\
             puts render_refusal(NoMethodRefusal.new(name: \"knd\", spelling: \"\\\"Lorem ipsum dolor sit amet, consectetur adipiscing elit\\\"\", type: StringType.new))\n\
             puts render_refusal(NoMethodRefusal.new(name: \"knd\", spelling: \"orders.select.map.first.second.third.fourth.fifth\", type: StringType.new))\n\
             puts render_refusal(UnhandledMaybeRefusal.new(name: \"upcase\", spelling: \"users.first\", type: MaybeType.new(inner: StringType.new)))\n\
             puts render_refusal(OperatorRefusal.new(left: StringType.new, operator: \"+\", right: IntegerType.new))\n\
             puts render_refusal(UnaryRefusal.new(operand: StringType.new, operator: \"-\"))\n\
             puts render_refusal(AnnotationRefusal.new(computed: IntegerType.new, name: \"handle\", written: \"String\"))\n\
             puts render_refusal(ArityRefusal.new(expected: \"1\", got: 0, name: \"greet\"))\n\
             puts render_refusal(ArityRefusal.new(expected: \"1 to 2\", got: 0, name: \"greet\"))\n\
             puts render_refusal(CoverageRefusal.new(missing: \"nil\"))\n\
             puts render_refusal(CoverageRefusal.new(missing: \"the present case\"))\n\
             puts render_refusal(ContractRefusal.new(def_name: \"greet\", spelling: \"token\", type: StructType.new(name: \"Token\"), wanted: WantedDemands.new(demands: [\".upcase\", \"+\"])))\n\
             puts render_refusal(ContractRefusal.new(def_name: \"show\", spelling: \"box\", type: StructType.new(name: \"Box\"), wanted: WantedTrait.new(name: \"Describable\")))\n\
             puts render_refusal(AliasRefusal.new(name: \"to_int\", survivor: \"to_i\"))\n\
             puts render_location(Location.new(file: nil, line: 12, text: \"puts name.knd\"))\n\
             puts render_report([Found.new(location: Location.new(file: nil, line: 3, text: \"case top\"), refusal: CoverageRefusal.new(missing: \"nil\")), Found.new(location: nil, refusal: ArityRefusal.new(expected: \"1\", got: 0, name: \"greet\"))])\n\
             puts render_refusal(UndefinedRefusal.new(name: \"SOME_SIGNIFICANT_NUMBER\"))\n\
             nodes = parse_program(lex(\"users.first.name\\nitems[0]\\nx&.y\\n\\\"hi\\\"\\ngreet(1)\\n\"))\n\
             nodes.each do |node|\n\
             \x20 spelling = spell_node(node) or \"nil\"\n\
             \x20 puts spelling\n\
             end\n"
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&driver)
        .output()
        .expect("failed to run pdx");
    assert!(
        output.status.success(),
        "the refusals driver should run:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "'if' condition must be true or false, got String\n\
         'if' condition must be true or false, got User? — write 'user.some?'\n\
         'if' condition must be true or false, got Integer?\n\
         'while' condition must be true or false, got Integer\n\
         '&&' needs true or false, got String\n\
         'token' is a Token, which has no method 'knd'\n\
         'count' is an Integer, which has no method 'knd'\n\
         '\"Shane\"' is a String, which has no method 'knd'\n\
         '\"Lorem ipsum dolor sit amet, consectetu…\"' is a String, which has no method 'knd'\n\
         'orders.select.map.first.second.third.fo…' is a String, which has no method 'knd'\n\
         'users.first' is a String? — handle the nil case before '.upcase'\n\
         cannot apply '+' to String and Integer\n\
         cannot apply '-' to String\n\
         'handle' answers Integer, not the annotated String — change one\n\
         greet expects 1 argument, got 0\n\
         greet expects 1 to 2 arguments, got 0\n\
         case/in does not cover nil — add the arm, or an else\n\
         case/in does not cover the present case — add the arm, or an else\n\
         'token' is a Token, but 'greet' needs '.upcase', '+'\n\
         'box' is a Box, but 'show' needs Describable\n\
         to_int is spelled to_i here\n\
         \x20 12 | puts name.knd\n\
         case/in does not cover nil — add the arm, or an else\n\
         \x20 3 | case top\n\
         \n\
         greet expects 1 argument, got 0\n\
         \n\
         2 refusals\n\
         'SOME_SIGNIFICANT_NUMBER' is not defined\n\
         users.first.name\n\
         items[0]\n\
         x&.y\n\
         \"hi\"\n\
         nil\n"
    );
}

/// The whole-program door (#94, ADR 0049): a program is its entry file and
/// everything `require_relative` pulls in, each file checked once with the
/// declarations of its requires in view. The first program is the one the
/// per-file checker used to refuse — an enum declared in the required file —
/// and now runs; the second calls across the boundary with the wrong count
/// and refuses, the location naming the file.
#[test]
fn the_checker_follows_requires() {
    let directory = std::env::temp_dir().join("checker_door");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("lib.pdx"),
        "def helper = 2\nstruct Box\n  size\nend\nenum Status\n  :pending\n  :paid(on:)\nend\n",
    )
    .unwrap();
    let good = directory.join("good.pdx");
    std::fs::write(
        &good,
        "require_relative \"lib\"\nputs helper\nputs :paid(on: 1).nil?\n",
    )
    .unwrap();
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&good)
        .output()
        .expect("failed to run pdx");
    assert!(
        hosted.status.success(),
        "a program using its require's declarations should run: {}",
        String::from_utf8_lossy(&hosted.stderr)
    );
    assert_eq!(String::from_utf8(hosted.stdout).unwrap(), "2\nfalse\n");

    let bad = directory.join("bad.pdx");
    std::fs::write(&bad, "require_relative \"lib\"\nputs helper(1, 2)\n").unwrap();
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&bad)
        .output()
        .expect("failed to run pdx");
    assert!(
        !hosted.status.success(),
        "the cross-file miss should refuse"
    );
    let stderr = String::from_utf8(hosted.stderr).unwrap();
    let expected = format!(
        "helper expects 0 arguments, got 2\n  {}:2 | puts helper(1, 2)",
        bad.display()
    );
    assert!(
        stderr.contains(&expected),
        "the checker should say {expected:?}, got: {stderr}"
    );
}

/// A required file's locals stay in it (#95, ruled 2026-09-24). Defs, structs,
/// enums, traits, and namespace constants cross a require; a bare local does
/// not, in either direction — a require is not a paste. Both oracles say so:
/// the checker at build with the line beneath, the seed at runtime, in ADR
/// 0047's seventh wording.
#[test]
fn locals_do_not_cross_a_require() {
    let directory = std::env::temp_dir().join("require_locals");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("lib.pdx"),
        "helper_local = 41\ndef helper = 2\nmodule Limits\n  MOST = 3\nend\n",
    )
    .unwrap();
    let reader = directory.join("reader.pdx");
    std::fs::write(
        &reader,
        "require_relative \"lib\"\nputs helper\nputs Limits::MOST\nputs helper_local\n",
    )
    .unwrap();
    let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&reader)
        .output()
        .expect("failed to run pdx");
    assert!(!seed.status.success(), "the seed should refuse the local");
    assert_eq!(
        String::from_utf8(seed.stdout).unwrap(),
        "2\n3\n",
        "the def and the namespace constant should cross"
    );
    let stderr = String::from_utf8(seed.stderr).unwrap();
    assert!(
        stderr.contains("'helper_local' is not defined"),
        "the seed said: {stderr}"
    );
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&reader)
        .output()
        .expect("failed to run pdx");
    assert!(
        !hosted.status.success(),
        "the checker should refuse the local"
    );
    let stderr = String::from_utf8(hosted.stderr).unwrap();
    let expected = format!(
        "'helper_local' is not defined\n  {}:4 | puts helper_local",
        reader.display()
    );
    assert!(
        stderr.contains(&expected),
        "the checker should say {expected:?}, got: {stderr}"
    );

    // And the other way: the required file does not see the requirer's local.
    std::fs::write(directory.join("peeks.pdx"), "puts requirer_local\n").unwrap();
    let requirer = directory.join("requirer.pdx");
    std::fs::write(
        &requirer,
        "requirer_local = 1\nrequire_relative \"peeks\"\n",
    )
    .unwrap();
    let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(&requirer)
        .output()
        .expect("failed to run pdx");
    assert!(!seed.status.success(), "the seed should refuse the peek");
    let stderr = String::from_utf8(seed.stderr).unwrap();
    assert!(
        stderr.contains("'requirer_local' is not defined"),
        "the seed said: {stderr}"
    );
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&requirer)
        .output()
        .expect("failed to run pdx");
    assert!(
        !hosted.status.success(),
        "the checker should refuse the peek"
    );
    let stderr = String::from_utf8(hosted.stderr).unwrap();
    let expected = format!(
        "'requirer_local' is not defined\n  {}:1 | puts requirer_local",
        directory.join("peeks.pdx").display()
    );
    assert!(
        stderr.contains(&expected),
        "the checker should say {expected:?}, got: {stderr}"
    );
}

/// Sharpening (ADR 0048 ruling 4, ADR 0049 §4): in run mode a parameter
/// every caller passes the same type is read at that type inside the def,
/// so the ordinary shapes reach the body. Callers that disagree leave it
/// unknown, and `check.pdx` — which may be handed a library — never
/// sharpens at all.
#[test]
fn run_mode_sharpens_the_entrys_parameters() {
    let sample = std::env::temp_dir().join("sharpen_agree.pdx");
    std::fs::write(
        &sample,
        "def label(count)\n  if count\n    \"some\"\n  end\nend\nputs \"start\"\nif false\n  label(1)\n  label(2)\nend\n",
    )
    .unwrap();
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(
        !hosted.status.success(),
        "run mode should sharpen and refuse"
    );
    let stderr = String::from_utf8(hosted.stderr).unwrap();
    assert!(
        stderr.contains("'if' condition must be true or false, got Integer\n  2 | if count"),
        "the body should refuse under the sharpened type, got: {stderr}"
    );
    let checked = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(format!(
            "{}/../compiler/check.pdx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(
        checked.status.success(),
        "check.pdx never sharpens, got: {}",
        String::from_utf8_lossy(&checked.stderr)
    );

    let disagreeing = std::env::temp_dir().join("sharpen_disagree.pdx");
    std::fs::write(
        &disagreeing,
        "def label(flag)\n  if flag\n    \"some\"\n  end\nend\nputs label(true)\nif false\n  label(1)\nend\n",
    )
    .unwrap();
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&disagreeing)
        .output()
        .expect("failed to run pdx");
    assert!(
        hosted.status.success(),
        "disagreeing callers leave the parameter unknown, got: {}",
        String::from_utf8_lossy(&hosted.stderr)
    );
    assert_eq!(String::from_utf8(hosted.stdout).unwrap(), "some\n");

    // A def called by its bare name is a caller too (#585): it parses as a
    // name, and passed over, the one call that hands `line` an Integer
    // would be every caller, and `line or 1` would refuse as never absent.
    let bare = std::env::temp_dir().join("sharpen_bare_name.pdx");
    std::fs::write(
        &bare,
        "def doubled(number)\n  number * 2\nend\n\ndef twice_placed(line: nil)\n  doubled(line or 1)\nend\n\nputs twice_placed\nputs twice_placed(line: 9)\n",
    )
    .unwrap();
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&bare)
        .output()
        .expect("failed to run pdx");
    assert!(
        hosted.status.success(),
        "a call by a bare name leaves the default in play, got: {}",
        String::from_utf8_lossy(&hosted.stderr)
    );
    assert_eq!(String::from_utf8(hosted.stdout).unwrap(), "2\n18\n");
}

/// Every refusal at once (the ruling of 2026-09-24): the checker collects
/// what it finds and refuses once, in source order, one block per refusal
/// with a blank line between and a count when there is more than one.
#[test]
fn the_checker_reports_every_refusal_at_once() {
    let sample = std::env::temp_dir().join("refusal_report.pdx");
    std::fs::write(
        &sample,
        "count = 5\ndef greet(name)\n  \"hi \" + name.upcase\nend\nname = \"pdx\"\nputs \"start\"\nif false\n  greet(5)\n  if count\n    puts name.knd\n  end\nend\n",
    )
    .unwrap();
    let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(portland_run())
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(!hosted.status.success(), "the checker should refuse");
    let stderr = String::from_utf8(hosted.stderr).unwrap();
    let expected = "'5' is an Integer, but 'greet' needs '.upcase'\n  8 | greet(5)\n\n'if' condition must be true or false, got Integer\n  9 | if count\n\n'name' is a String, which has no method 'knd'\n  10 | puts name.knd\n\n3 refusals";
    assert!(
        stderr.contains(expected),
        "the checker should report all three in source order, got: {stderr}"
    );
}

/// A refusal points at its line (#89): the number and the source line
/// beneath the sentence, from the first token that begins the node — a
/// heredoc above keeps the count honest, and a desugar with no token in
/// hand prints no location rather than a wrong one.
#[test]
fn refusals_point_at_their_line() {
    let cases = [
        (
            "name = \"pdx\"\nnote = <<~EOS\n  one\n  two\nEOS\nif false\n  puts name.knd\nend\n",
            "'name' is a String, which has no method 'knd'\n  7 | puts name.knd",
        ),
        (
            "count = 5\nif false\n  if count\n    puts 1\n  end\nend\n",
            "'if' condition must be true or false, got Integer\n  3 | if count",
        ),
        (
            "def greet(name)\n  \"hi \" + name.upcase\nend\nif false\n  greet(5)\nend\n",
            "'5' is an Integer, but 'greet' needs '.upcase'\n  5 | greet(5)",
        ),
        // Every node kind carries its line (#362): an arm that can never
        // match points at the arm, not at the `case` above it, and a path
        // to a private constant points at the read.
        (
            "value = 3\nresult = case value\nin 1 then \"one\"\nin other then \"any\"\nin 2 then \"two\"\nend\nputs result\n",
            "this arm can never match — the capture above binds every subject\n  5 | in 2 then \"two\"",
        ),
        (
            "enum Status\n  :paid\n  :due\nend\nstate = :paid\nlabel = case state\nin :paid then \"p\"\nin :paid then \"again\"\nin :due then \"d\"\nend\nputs label\n",
            "in :paid can never match — an arm above already matches :paid\n  8 | in :paid then \"again\"",
        ),
        (
            "module Config\n  LIMIT = 1\n  private_constant :LIMIT\nend\nputs Config::LIMIT\n",
            "'LIMIT' is private to Config\n  5 | puts Config::LIMIT",
        ),
    ];
    for (source, expected) in cases {
        let sample = std::env::temp_dir().join("refusal_location.pdx");
        std::fs::write(&sample, source).unwrap();
        let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(portland_run())
            .arg(&sample)
            .output()
            .expect("failed to run pdx");
        assert!(!hosted.status.success(), "the checker should refuse");
        let stderr = String::from_utf8(hosted.stderr).unwrap();
        assert!(
            stderr.contains(expected),
            "the checker should say {expected:?} with its location, got: {stderr}"
        );
    }
}

/// The seed marks each kind of refusal with a machine line before its
/// sentence (#88), so the probe that derives the builtin table reads a
/// signal rather than prose. One program per kind.
#[test]
fn the_seed_marks_its_refusals_for_the_probe() {
    let cases = [
        ("x = \"pdx\".knd\n", "refusal: missing"),
        ("x = \"pdx\".include?\n", "refusal: arity"),
        ("x = \"pdx\".include?(1)\n", "refusal: arguments"),
        ("x = 5.to_int\n", "refusal: alias"),
        ("x = 5.then\n", "refusal: parse"),
        ("x = [1].knd { it }\n", "refusal: missing"),
    ];
    for (source, marker) in cases {
        let sample = std::env::temp_dir().join("refusal_marker.pdx");
        std::fs::write(&sample, source).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&sample)
            .output()
            .expect("failed to run pdx");
        assert!(!output.status.success(), "{source:?} should refuse");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.lines().any(|line| line == marker),
            "{source:?} should mark {marker:?}, got: {stderr}"
        );
    }
}

/// `check.pdx` — the checker's own door: silence-then-ok on a clean
/// program, nothing evaluated.
#[test]
fn portland_check_passes_a_clean_program_without_running_it() {
    let sample = std::env::temp_dir().join("checker_clean.pdx");
    std::fs::write(
        &sample,
        "enum Status\n  :paid(on:)\nend\nputs \"side effect\"\n",
    )
    .unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(format!(
            "{}/../compiler/check.pdx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    assert!(checked.status.success());
    assert_eq!(
        String::from_utf8(checked.stdout).unwrap(),
        "ok\n",
        "check must not evaluate the program"
    );
}

/// What `check.pdx` says of a sample, standard output and error together,
/// and whether it passed.
fn checked_sample(name: &str, source: &str) -> (bool, String) {
    let sample = std::env::temp_dir().join(name);
    std::fs::write(&sample, source).unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg(format!(
            "{}/../compiler/check.pdx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .arg(&sample)
        .output()
        .expect("failed to run pdx");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    (checked.status.success(), said)
}

/// A file's top level runs in order (#514), so a line that reads a def, a
/// constant, a struct, a module, or a trait written below it refuses when
/// it runs. The checker says so first, in the run's words, at the line
/// that reads it, through any def that line calls. A def's body that reads
/// a name written below it is fine where it is called after that name.
#[test]
fn the_checker_refuses_a_name_read_above_where_it_is_written() {
    let cases = [
        (
            "struct Point\n  horizontal\n\n  include Labelled\nend\n\ntrait Labelled\n  def label = \"point #{horizontal}\"\nend\n",
            "undefined trait Labelled\n  1 | struct Point",
        ),
        (
            "BIGGER = LIMIT * 2\nLIMIT = 10\n",
            "'LIMIT' is not defined\n  1 | BIGGER = LIMIT * 2",
        ),
        (
            "BIGGER = doubled(10)\n\ndef doubled(number) = number * 2\n",
            "'doubled' is not defined\n  1 | BIGGER = doubled(10)",
        ),
        (
            "p Point.new(x: 1)\nstruct Point\n  x\nend\n",
            "undefined struct Point\n  1 | p Point.new(x: 1)",
        ),
        (
            "def first = second\np first\ndef second = 1\n",
            "'second' is not defined\n  2 | p first",
        ),
        (
            "[1].each { p doubled(it) }\ndef doubled(number) = number * 2\n",
            "'doubled' is not defined\n  1 | [1].each { p doubled(it) }",
        ),
    ];
    for (source, expected) in cases {
        let (passed, said) = checked_sample("written_order.pdx", source);
        assert!(!passed, "the checker should refuse {source:?}");
        assert!(
            said.contains(expected),
            "the checker should say {expected:?}, got: {said}"
        );
        let sentence = expected.lines().next().unwrap();
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(std::env::temp_dir().join("written_order.pdx"))
            .output()
            .expect("failed to run pdx");
        assert!(
            String::from_utf8_lossy(&seed.stderr).contains(sentence),
            "the seed should say {sentence:?} of {source:?}, got: {}",
            String::from_utf8_lossy(&seed.stderr)
        );
    }
    let passing = [
        "def go = doubled(2)\ndef doubled(number) = number * 2\np go\n",
        "def count_down(number) = number == 0 ? 0 : count_down(number - 1)\np count_down(3)\n",
        "def show(size) = size\np show(1)\ndef size = 3\n",
        "[1].each { |size| p size }\ndef size = 3\n",
        "LIMIT = 10\nBIGGER = LIMIT * 2\np BIGGER\n",
        "struct Box\n  item\n  def late = LATER\nend\nLATER = 2\np Box.new(item: 1).late\n",
    ];
    for source in passing {
        let (passed, said) = checked_sample("written_order_passes.pdx", source);
        assert!(passed, "the checker should pass {source:?}, got: {said}");
    }
}

/// ADR 0018: the compiler delegates `/` and `%` to the host, so Ruby's
/// floored semantics must reach hosted programs unchanged.
#[test]
fn portland_evaluator_matches_the_seed_on_floored_division() {
    assert_evaluator_matches_seed(
        "evaluator_floored_division.pdx",
        "p(-7 / 2)\np(7 / -2)\np(-7 / -2)\np(-6 / 2)\np(-7 % 2)\np(7 % -2)\np(-7 % -2)\np(-6 % 2)\np(7 / 2)\np(10 % 3)\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_branchless_branches() {
    assert_evaluator_matches_seed(
        "evaluator_branchless.pdx",
        "x = if false\n  5\nend\np x\ny = if true\nelse\n  5\nend\np y\ngreeting = if false\n  \"gm\"\nend\nputs greeting or \"hello\"\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_keyword_arguments() {
    assert_evaluator_matches_seed(
        "evaluator_kwargs.pdx",
        "def greet(name:, greeting: \"hi\")\n  \"#{greeting} #{name}\"\nend\nputs greet(name: \"pdx\")\nputs greet(greeting: \"yo\", name: \"pdx\")\ndef tag(word, separator: \"-\")\n  word + separator + word\nend\nputs tag(\"go\")\nputs tag(\"go\", separator: \"+\")\ndef shout(word:)\n  puts word.upcase\nend\nshout word: \"pdx\"\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_case_in() {
    assert_evaluator_matches_seed(
        "evaluator_case_in.pdx",
        "struct ReturnNode\n  value\nend\nstruct BreakNode\n  label\nend\nnode = ReturnNode.new(value: nil)\ncase node\nin ReturnNode(value: nil) then puts \"(return)\"\nin ReturnNode(value:) then puts value\nend\nother = ReturnNode.new(value: 7)\ncase other\nin ReturnNode(value: nil) then puts \"(return)\"\nin ReturnNode(value:) then puts value\nend\ncase BreakNode.new(label: \"b\")\nin ReturnNode then puts \"return\"\nin BreakNode(label:) then puts label\nend\ncase 2\nin 1 | 2 then puts \"few\"\nelse\n  puts \"many\"\nend\nexpected = 5\ncase 5\nin ^expected then puts \"pinned\"\nelse\n  puts \"no\"\nend\ncase 50\nin score if score > 10 then puts \"big\"\nin score then puts \"small\"\nend\ncase [1, 2, 3]\nin [first, *rest] then puts first + rest.length\nend\ncase [].first\nin nil then puts \"empty\"\nin x then puts x\nend\n",
    );
}

/// Yield delegation (#49): a `yield` inside a yielded block reaches the
/// block of its *writer's* method, never itself — the seed used to loop
/// forever here while the compiler delegated correctly. The accumulator runs
/// through both layers because the handed block is shared, not copied, so
/// a delegated yield's write-back lands where the writer will look.
#[test]
fn portland_evaluator_matches_the_seed_on_yield_delegation() {
    assert_evaluator_matches_seed(
        "evaluator_yield_delegation.pdx",
        "def inner_apply\n  yield\n  \"inner's answer\"\nend\ndef outer_apply\n  inner_apply do\n    yield\n  end\n  \"outer's answer\"\nend\ndef two_layers\n  outer_apply do\n    \"the block's value\"\n  end\nend\nputs two_layers\ndef accumulating\n  mutable count = 0\n  outer_apply do\n    count += 1\n  end\n  outer_apply do\n    count += 10\n  end\n  count\nend\nputs accumulating\ndef returning_through_two\n  outer_apply do\n    return \"through both layers\"\n  end\n  \"never\"\nend\nputs returning_through_two\ndef twice\n  yield\n  yield\n  \"twice done\"\nend\ndef delegate_twice\n  mutable log = []\n  twice do\n    inner_apply do\n      log << \"ran\"\n    end\n  end\n  log.length\nend\nputs delegate_twice\n",
    );
}

/// `together` (ADR 0029, #11): serial fork-join — task names bind at the
/// join, plain lines interleave, a failed task is a bound failure, and
/// plain-line locals die at end. Only promised semantics appear here, so
/// this differential survives the parallel build unchanged.
#[test]
fn portland_evaluator_matches_the_seed_on_together() {
    assert_evaluator_matches_seed(
        "evaluator_together.pdx",
        "def fetch_user(id)\n  \"user-#{id}\"\nend\ndef recent_orders(id)\n  return failure(\"orders down\") if id == 0\n  [\"order-a\", \"order-b\"]\nend\ntogether do\n  greeting = \"hello\"\n  ~ user = fetch_user(7)\n  meanwhile orders = recent_orders(7)\n  puts \"#{greeting} from a plain line\"\nend\nputs user\nputs orders.length\ntogether do\n  ~ sad_orders = recent_orders(0)\nend\nputs sad_orders.failure?\np(sad_orders or \"no orders today\")\n",
    );
}

/// Traits (ADR 0028, #60): stateless method bundles, included with Ruby's
/// verb, merged at registration; trait methods reach the carrier's fields
/// and its own methods, and a module-nested trait resolves outward.
#[test]
fn portland_evaluator_matches_the_seed_on_traits() {
    assert_evaluator_matches_seed(
        "evaluator_traits.pdx",
        "trait Sexpable\n  def sexp_list(nodes)\n    nodes.map { it.sexp }.join(\" \")\n  end\nend\ntrait Countable\n  def size_note\n    \"#{elements.length} elements\"\n  end\nend\nstruct ArrayNode\n  elements\n\n  include Sexpable\n  include Countable\n\n  def sexp\n    \"(array #{sexp_list(elements)})\"\n  end\nend\nstruct Leaf\n  value\n\n  def sexp\n    \"#{value}\"\n  end\nend\nnode = ArrayNode.new(elements: [Leaf.new(value: 1), Leaf.new(value: 2)])\nputs node.sexp\nputs node.size_note\nmodule Rendering\n  trait Framed\n    def framed\n      \"[#{label}]\"\n    end\n  end\n\n  struct Badge\n    label\n\n    include Framed\n  end\nend\nputs Rendering::Badge.new(label: \"pdx\").framed\n",
    );
}

/// Typed results (ADR 0027, #59): `failure` boxes a reason, `failure?` is
/// universal, `or` unwraps-or-else, patterns are transparent to the box,
/// Failures return early at the write site — through blocks like any
/// return — and `read_file` answers a failure for a missing path.
#[test]
fn portland_evaluator_matches_the_seed_on_failures() {
    assert_evaluator_matches_seed(
        "evaluator_failures.pdx",
        "sad = failure(\"out of roses\")\np sad\nputs sad.failure?\nputs 5.failure?\nputs nil.failure?\nputs sad.some?\nputs sad.nil?\nputs(sad or \"fallback\")\nputs([\"present\"].first or \"unused\")\nanswer = case sad\nin reason then \"reason was #{reason}\"\nend\nputs answer\nstruct ParseFailed\n  line\nend\ntyped = failure(ParseFailed.new(line: 7))\nshaped = case typed\nin ParseFailed(line:) then \"failed on line #{line}\"\nin content then \"parsed #{content}\"\nend\nputs shaped\np inspect(typed)\ndef risky(flag)\n  return failure(\"flagged\") if flag\n  \"fine\"\nend\ndef guarded(flag)\n  value = risky(flag)\n  return value if value.failure?\n  \"got #{value}\"\nend\nputs guarded(false)\np guarded(true)\ndef through_a_block(flag)\n  [1, 2].each do |n|\n    checked = risky(flag)\n    return checked if checked.failure?\n    puts checked\n  end\n  \"walked\"\nend\nputs through_a_block(false)\np through_a_block(true)\nmissing = System.read_file(\"/tmp/portland-definitely-missing\") or \"default config\"\nputs missing\nputs System.read_file(\"/tmp/portland-definitely-missing\").failure?\n",
    );
}

/// The legal side of ADR 0001's line, through the compiler (#45): everything
/// here must RUN, because enforcement that over-refuses is worse than none.
/// A failed guard discards its captures so the next branch binds them fresh;
/// while-loop iterations are fresh scopes for their own locals; a block
/// parameter shadow-and-restores an outer local; a capture rebinds an outer
/// mutable; and a wrong-shaped subject misses an array or struct pattern
/// rather than crashing.
#[test]
fn portland_evaluator_matches_the_seed_on_binding_rules() {
    assert_evaluator_matches_seed(
        "evaluator_binding_rules.pdx",
        "answer = case 5\nin score if score > 10 then \"big\"\nin score then \"small #{score}\"\nend\nputs answer\nmutable i = 0\nwhile i < 3\n  doubled = i * 2\n  i += 1\nend\nputs i\nx = 1\n[2].each do |x|\n  puts x\nend\nputs x\nmutable found = 0\ncase 5\nin found then puts found\nend\nputs found\n[1].each do\n  temp = 2\nend\ntemp = 3\nputs temp\nstruct Node\n  kind\nend\nshape = case 7\nin [inner] then \"array\"\nin Node(kind:) then \"node\"\nin other then \"other #{other}\"\nend\nputs shape\n",
    );
}

/// `inspect(value)` (ADR 0026): p's rendering as a string, composable, nil
/// included.
#[test]
fn portland_evaluator_matches_the_seed_on_inspect() {
    assert_evaluator_matches_seed(
        "evaluator_inspect.pdx",
        "puts inspect(\"rose\")\nputs inspect(nil)\nputs inspect(:paid)\nputs inspect({name: \"pdx\"})\nputs inspect([1, \"two\"])\nputs inspect(some(nil))\nputs \"got #{inspect(nil)} and #{inspect(\"x\")}\"\nstruct Badge\n  label\nend\nputs inspect(Badge.new(label: \"pdx\"))\n",
    );
}

/// Rendering parity (#39): the compiler's tagged guest shapes — symbols,
/// structs, enum cases — used to print raw (`{[__symbol__, name] => 1}`),
/// so any program that displayed a symbol-keyed hash diverged. The compiler now
/// carries the seed's Display and inspect rules, so every printing path —
/// `p`, `puts`, `to_s`, `join`, interpolation — agrees byte for byte.
#[test]
fn portland_evaluator_matches_the_seed_on_rendering() {
    assert_evaluator_matches_seed(
        "evaluator_rendering.pdx",
        "enum Status\n  :pending\n  :paid(on:)\nend\nstruct Token\n  kind\n  text\nend\nconfig = {name: \"pdx\", port: 8080}\np config\nputs config\nodd = {:\"odd key\" => 1, \"plain\" => 2, 3 => :three}\np odd\nputs odd\np :paid\nputs :paid\nputs :paid.to_s\npaid = :paid(on: \"tuesday\")\np paid\nputs paid\ntoken = Token.new(kind: \"integer\", text: \"42\")\np token\nputs token\np([:paid, token, {a: 1}])\nputs([:paid, 1, \"two\"])\nputs([:paid, :pending].join(\"-\"))\nputs \"#{:paid} and #{config}\"\np some(nil)\nputs \"#{some(nil)}\"\nnested = {outer: {inner: :deep}}\np nested\np([1, [2, [3]]])\np \"quotes \\\" and \\\\ and\\nnewline\"\np({sym: nil})\np 1..5\nputs 1..5\n",
    );
}

/// Block interrupts, through the compiler (#41, #42, ADR 0025): `break` stops
/// the iteration and the call answers nil (ADR 0012); `return` unwinds to
/// the method its block was *written* in — through a builtin's block, and
/// through any method that merely yielded to it, whose own body stops and
/// whose own result never happens. A valueless `map` pass refuses rather
/// than inventing a nil. None of these shapes appeared in any fixture,
/// which is how both promises broke silently.
#[test]
fn portland_evaluator_matches_the_seed_on_block_interrupts() {
    assert_evaluator_matches_seed(
        "evaluator_block_interrupts.pdx",
        "def broken_out\n  [1, 2].each do\n    break\n  end\nend\np broken_out\ndef through_blocks\n  [1, 2, 3].each do\n    return \"unwound\"\n  end\n  \"never reached\"\nend\nputs through_blocks\ndef stopped_map\n  [1, 2, 3].map do |n|\n    break if n == 2\n    n * 10\n  end\nend\np stopped_map\ndef early_from_select\n  [1, 2, 3, 4].select do |n|\n    return \"left early\" if n == 3\n    n.odd?\n  end\nend\np early_from_select\ndef counted\n  mutable ticks = 0\n  5.times do\n    break if ticks == 2\n    ticks += 1\n  end\n  ticks\nend\np counted\ndef apply\n  yield\n  puts \"apply continued\"\n  \"apply's own\"\nend\ndef outer\n  from_apply = apply do\n    return \"unwound through yield\"\n  end\n  puts from_apply\n  \"after\"\nend\nputs outer\ndef mixed\n  apply do\n    [1, 2].each do |n|\n      return \"from each inside a yielded block\" if n == 2\n    end\n  end\n  \"after helper\"\nend\nputs mixed\ndef or_guarded\n  apply do\n    found = [].first or return \"guarded through yield\"\n    found\n  end\n  \"after\"\nend\nputs or_guarded\nmutable seen = []\n1.upto(9) do |n|\n  break if n > 3\n  seen << n\nend\np seen\n",
    );
}

/// Range patterns, through the compiler (#40): membership not equality, both
/// dot counts, beginless and endless ends, negative bounds, a non-integer
/// subject missing rather than erroring, and the one-line form. No fixture
/// matched on a range before this, which is how the compiler shipped without
/// them and stayed green.
#[test]
fn portland_evaluator_matches_the_seed_on_range_patterns() {
    assert_evaluator_matches_seed(
        "evaluator_range_patterns.pdx",
        "def bucket(value)\n  case value\n  in ..-1  then \"low\"\n  in 0...10 then \"single\"\n  in 10..  then \"high\"\n  end\nend\nputs bucket(0 - 5)\nputs bucket(5)\nputs bucket(50)\ncase \"text\"\nin 1..9 then puts \"range hit\"\nelse\n  puts \"a string misses\"\nend\nputs 7 in 1..9 | 20..29\nputs 15 in 1..9 | 20..29\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_one_line_patterns() {
    assert_evaluator_matches_seed(
        "evaluator_one_line_patterns.pdx",
        "hit = 5 in 1 | 5\nputs hit\nputs 5 in nil\npair = [1, 2]\npair => [a, b]\nputs a + b\nstruct Token\n  kind\n  text\nend\ntoken = Token.new(kind: \"plus\", text: \"+\")\nif token in Token(kind: \"plus\")\n  puts \"plus\"\nend\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_append_and_index_assignment() {
    // Guest hashes are host hashes now, so whole-hash rendering matches too.
    assert_evaluator_matches_seed(
        "evaluator_rebinding_sugar.pdx",
        "mutable config = {\"theme\" => \"teal\"}\nconfig[\"digest\"] = nil\nconfig[\"theme\"] = \"grey\"\np config\np config[\"theme\"]\np config[\"digest\"]\np config[\"missing\"]\nmutable line = \"port\"\nline << \"land\"\nputs line\nmutable list = [1]\nlist << 2\np list.length\nconfig.each do |key, value|\n  puts key\nend\nmutable spots = [1, 2, 3]\naliased = spots\nspots[0] = 9\nspots[0 - 1] = 7\nspots[3] = 4\np spots\np aliased\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_struct_methods_and_type_patterns() {
    assert_evaluator_matches_seed(
        "evaluator_struct_methods.pdx",
        "struct Token\n  kind\n  text\n\n  def integer?\n    kind == \"integer\"\n  end\n\n  def describe\n    \"#{kind}: #{text}\"\n  end\n\n  def loud\n    describe.upcase\n  end\n\n  def mirror\n    self\n  end\nend\ntoken = Token.new(kind: \"integer\", text: \"42\")\nputs token.integer?\nputs token.describe\nputs token.loud\nputs token.mirror == token\nrenamed = token.with(text: \"7\")\nputs renamed.describe\nputs token.describe\nputs renamed.with(kind: \"string\", text: \"go\").describe\ncase 5\nin String then puts \"text\"\nin Integer then puts \"number\"\nend\nputs([] in Array)\nputs(token in Array)\nputs(\"x\" in String)\n",
    );
}

/// Symbols, hash shorthand, and enums through the compiler (ADRs 0022, 0023).
///
/// The fixture covers the same ground, but this pins the pieces separately
/// so a regression names which one broke.
#[test]
fn portland_evaluator_matches_the_seed_on_symbols_and_enums() {
    assert_evaluator_matches_seed(
        "evaluator_enums.pdx",
        "struct Purchase\n  status\n\n  enum Status\n    :pending\n    :paid(on:)\n  end\n\n  def paid?\n    status in :paid(on:)\n  end\nend\n\nputs(Purchase.new(status: :paid(on: \"tuesday\")).paid?)\nconfig = {name: \"pdx\", port: 8080}\nputs(config[:name])\nputs(config[:port].to_s)\nmixed = {\"s\" => 1, sym: 2}\nputs(mixed[:sym].to_s)\nsame = :paid == :paid\nputs(same.to_s)\ndiffer = :paid == :pending\nputs(differ.to_s)\ncase Purchase.new(status: :paid(on: \"tuesday\")).status\nin :pending then puts(\"no\")\nin :paid(on:) then puts(on)\nend\ncase :pending\nin :paid(on:) then puts(on)\nin :pending then puts(\"bare case\")\nend\n",
    );
}

/// A block rebinds the caller's `mutable`, and the rebinding outlives the
/// block — ADR 0001's accumulator pattern, through the compiler.
///
/// Smallest case that pins the block-scope gap: a `yield`ed block that
/// counts. Nothing about `yield` is under test here beyond its scope
/// threading, which is why the count is the only thing printed.
#[test]
fn portland_evaluator_matches_the_seed_on_a_block_that_accumulates() {
    assert_evaluator_matches_seed(
        "evaluator_accumulator.pdx",
        "def twice\n  yield\n  yield\nend\n\nmutable count = 0\n\ntwice do\n  count += 1\nend\n\nputs(count)\n",
    );
}

/// The same accumulator, through a builtin's block rather than `yield` —
/// `times` here, standing in for the dozen arms of `evaluate_block_call`.
#[test]
fn portland_evaluator_matches_the_seed_on_a_builtin_block_that_accumulates() {
    assert_evaluator_matches_seed(
        "evaluator_accumulator_builtin.pdx",
        "mutable count = 0\n\n3.times do\n  count += 1\nend\n\nputs(count)\n",
    );
}

/// `yield`, through the compiler.
#[test]
fn portland_evaluator_matches_the_seed_on_yield() {
    assert_evaluator_matches_seed(
        "evaluator_yield.pdx",
        "def twice\n  yield\n  yield\nend\n\ndef around\n  puts(\"before\")\n  yield\n  puts(\"after\")\nend\n\ntwice do\n  puts(\"body\")\nend\n\naround do\n  puts(\"inside\")\nend\n",
    );
}

#[test]
fn portland_evaluator_runs_the_fixture_suite() {
    // The summit of #19: Portland programs running on the Portland
    // evaluator, byte-identical to the seed.
    for fixture in [
        "hello",
        "regex",
        "arithmetic",
        "fizzbuzz",
        "showcase",
        "blocks",
        "tour",
        "patterns",
        "namespaces",
        "enums",
        "value_methods",
        "requires_library",
        "requires_by_name",
    ] {
        let path = format!(
            "{}/tests/fixtures/{fixture}.pdx",
            env!("CARGO_MANIFEST_DIR")
        );
        let direct = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&path)
            .output()
            .expect("failed to run pdx");
        let hosted = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(portland_run())
            .arg(&path)
            .output()
            .expect("failed to run pdx");
        assert!(
            direct.status.success() && hosted.status.success(),
            "{fixture} failed"
        );
        assert_eq!(
            String::from_utf8(direct.stdout).unwrap(),
            String::from_utf8(hosted.stdout).unwrap(),
            "{fixture} diverged from the seed"
        );
    }
}

#[test]
fn portland_evaluator_matches_the_seed_on_literals() {
    assert_evaluator_matches_seed(
        "eval_rung0.pdx",
        "puts 42\nputs \"rose city\"\nputs \"line\\nbreak\"\nputs true\nputs\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_variables() {
    assert_evaluator_matches_seed(
        "eval_rung2.pdx",
        "mutable x = 40 + 2\nputs x\nx = x + 1\nputs x\nmutable total = 0\ntotal += 5\ntotal *= 3\nputs total\nname = \"rose\"\nputs name + \" city\"\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_interpolation() {
    assert_evaluator_matches_seed(
        "eval_rung3.pdx",
        "name = \"portland\"\nputs \"hello #{name}!\"\nputs \"sum: #{1 + 2 * 3}\"\nputs 'literal #{nope} and \\n stays'\nputs \"a#{1}b#{2}c\"\nanswer = 42\nputs \"#{answer}\"\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_control_flow() {
    assert_evaluator_matches_seed(
        "eval_rung4.pdx",
        "mutable n = 3\nwhile n > 0\n  puts n\n  n -= 1\nend\nmutable count = 0\nwhile true\n  count += 1\n  next if count == 2\n  puts count\n  break if count > 3\nend\nif 1 < 2\n  puts \"yes\"\nelse\n  puts \"no\"\nend\nlabel = if 2 > 1\n  \"big\"\nelse\n  \"small\"\nend\nputs label\nputs \"guard\" if true\ncase 5\nwhen 1 then puts \"one\"\nwhen 5 then puts \"five\"\nelse\n  puts \"many\"\nend\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_methods() {
    assert_evaluator_matches_seed(
        "eval_rung5.pdx",
        "def greet(name = \"stranger\")\n  \"hello, #{name}!\"\nend\nputs greet(\"pdx\")\nputs greet()\nputs greet\ndef factorial(n)\n  return 1 if n <= 1\n  n * factorial(n - 1)\nend\nputs factorial(10)\ndef pair(base, twice = base * 2)\n  base + twice\nend\nputs pair(5)\ndef shout(word)\n  puts word + \"!\"\nend\nshout \"go\"\n",
    );
}

#[test]
fn portland_evaluator_matches_the_seed_on_operators() {
    assert_evaluator_matches_seed(
        "eval_rung1.pdx",
        "puts 1 + 2 * 3\nputs((1 + 2) * 3)\nputs 10 % 3\nputs 7 / 2\nputs 1 + 1 == 2\nputs 3 > 2 && 2 > 1\nputs false || true\nputs !false\nputs(-5)\nputs \"port\" + \"land\"\nputs 10 - 2 - 3\n",
    );
}

fn run_repl(input: &str) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to start pdx repl");
    child
        .stdin
        .as_mut()
        .expect("no stdin")
        .write_all(input.as_bytes())
        .expect("failed to write to repl");
    child.wait_with_output().expect("failed to run pdx repl")
}

#[test]
fn repl_evaluates_lines() {
    let output = run_repl("1 + 1\nvalue = 20\nvalue * 2 + 2\n");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "=> 2\n=> 20\n=> 42\n"
    );
}

#[test]
fn repl_inspects_string_results() {
    let output = run_repl("\"port\" + \"land\"\n");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "=> \"portland\"\n"
    );
}

#[test]
fn repl_buffers_multiline_definitions() {
    let output = run_repl("def double(number)\n  number * 2\nend\ndouble(21)\n");
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "=> 42\n");
}

#[test]
fn repl_buffers_multiline_strings() {
    let output = run_repl("value = \"port\nland\"\nvalue.length\n");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "=> \"port\\nland\"\n=> 9\n"
    );
}

#[test]
fn repl_reports_errors_and_continues() {
    let output = run_repl("nope\n1 + 1\n");
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "=> 2\n");
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("'nope' is not defined")
    );
}

/// Every multi-line construct has to keep the REPL reading rather than
/// giving up after the first line.
#[test]
fn repl_keeps_reading_through_multi_line_constructs() {
    let heredoc = run_repl("x = <<~SQL\n  select 1\nSQL\n");
    assert_eq!(
        String::from_utf8(heredoc.stdout).unwrap(),
        "=> \"select 1\\n\"\n"
    );

    let braced = run_repl("[1, 2].map { |n|\n  n * 2\n}\n");
    assert_eq!(String::from_utf8(braced.stdout).unwrap(), "=> [2, 4]\n");

    let definition = run_repl("def greet(name)\n  \"hi #{name}\"\nend\ngreet(\"pdx\")\n");
    assert_eq!(
        String::from_utf8(definition.stdout).unwrap(),
        "=> \"hi pdx\"\n"
    );
}

/// `_` is the last printed value — a REPL affordance, not a language one.
#[test]
fn repl_binds_the_last_value_to_underscore() {
    let output = run_repl("40 + 2\n_ + 1\n_ * 2\n");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "=> 42\n=> 43\n=> 86\n"
    );
}

/// An unfinished entry is otherwise inescapable — every further line just
/// extends it.
#[test]
fn repl_cancels_an_entry_in_progress() {
    let output = run_repl("def broken\n:cancel\n1 + 1\n");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "cancelled 1 line(s)\n=> 2\n"
    );
}

/// Every spelling a hand might reach for, since none of them is a
/// Portland builtin and nothing is shadowed by claiming them.
#[test]
fn repl_quits_on_command() {
    for spelling in ["quit", "exit", ":quit", ":exit", "quit()", "exit()"] {
        let output = run_repl(&format!("{spelling}\n1 + 1\n"));
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "",
            "{spelling} should quit before evaluating anything"
        );
    }
}

#[test]
fn fails_on_a_missing_file() {
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg("no_such_file.pdx")
        .output()
        .expect("failed to run pdx");
    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("cannot read")
    );
}

/// `pdx --parse <file>` — parse and exit, without evaluating (#35).
///
/// Exists so `script/docs/check` can verify that every code sample in the
/// docs is at least syntactically real. Parsing is the right depth: it
/// catches invented syntax without caring that a sample references
/// `lookup(id)` or `article` without defining them, which running would.
fn parse_only(source: &str, name: &str) -> std::process::Output {
    let sample = std::env::temp_dir().join(name);
    std::fs::write(&sample, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg("--parse")
        .arg(&sample)
        .output()
        .expect("failed to run pdx")
}

/// One file fails the way many do: its line, with the refusal. A lone file
/// had printed only the panic's report, which a tool reading the lines took
/// for a pass.
#[test]
fn parse_only_names_a_lone_failing_file() {
    let output = parse_only("x = )\n", "parse_only_lone_failure.pdx");
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("parse_only_lone_failure.pdx does not parse: unexpected token"),
        "got: {stderr}"
    );
}

#[test]
fn parse_only_accepts_valid_portland() {
    let output = parse_only("x = 1 + 2\nputs x\n", "parse_only_valid.pdx");
    assert!(output.status.success());
}

#[test]
fn parse_only_does_not_evaluate() {
    // The whole point: a sample may reference names it never defines, and
    // may print. Neither should happen.
    let output = parse_only(
        "puts \"should not run\"\nundefined_call(missing_name)\n",
        "parse_only_no_eval.pdx",
    );
    assert!(
        output.status.success(),
        "parsing should not run the program"
    );
    assert!(
        String::from_utf8(output.stdout).unwrap().is_empty(),
        "--parse printed something, so it evaluated"
    );
}

// The invented-syntax test lived here from the day docs/language.md wrote
// three forms from memory before they existed. All three became real —
// one-line if/then/else (ADR 0042), endless methods (#82), and finally the
// ternary (#83) — so the test retired with its last row.

#[test]
fn parse_only_needs_a_file() {
    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg("--parse")
        .output()
        .expect("failed to run pdx");
    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("needs a file")
    );
}

/// Parse-only takes many files in one process, naming each that fails and
/// exiting 1 if any did — what lets the gate parse thousands of ruby/spec
/// stubs in under a second.
#[test]
fn parse_only_takes_many_files_and_names_the_failures() {
    let directory = std::env::temp_dir().join("parse_only_many");
    std::fs::create_dir_all(&directory).unwrap();
    let good = directory.join("good.pdx");
    let bad = directory.join("bad.pdx");
    std::fs::write(&good, "x = 1\n").unwrap();
    std::fs::write(&bad, "x = )\n").unwrap();

    let clean = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg("--parse")
        .args([&good, &good])
        .output()
        .expect("failed to run pdx");
    assert!(clean.status.success(), "two good files should parse");

    let mixed = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg("--parse")
        .args([&good, &bad, &good])
        .output()
        .expect("failed to run pdx");
    assert!(!mixed.status.success(), "a bad file should fail the run");
    let stderr = String::from_utf8(mixed.stderr).unwrap();
    assert!(
        stderr.contains(&format!("{} does not parse", bad.display())),
        "the failure should be named, got: {stderr}"
    );
    assert!(
        stderr.contains("1 of 3 files do not parse"),
        "got: {stderr}"
    );
    // One line per failing file, carrying its refusal, so a tool reading a
    // corpus's worth of these can rank refusals (ruby_research#9); the
    // panic's own report is not printed beside it.
    let failures: Vec<&str> = stderr
        .lines()
        .filter(|line| line.contains("does not parse"))
        .collect();
    assert_eq!(failures.len(), 1, "got: {stderr}");
    assert!(
        failures[0].starts_with(&format!(
            "pdx --parse: {} does not parse: unexpected token",
            bad.display()
        )),
        "got: {stderr}"
    );
    assert!(!stderr.contains("panicked"), "got: {stderr}");
}

/// The ruby/spec stubs (spec/ruby/, written by script/ruby_spec_stubs) are
/// parsed, never run: every example in them is a pending, which cannot fail,
/// so running them would prove only that they parse. They all parse, in one
/// process, and there are as many as the generator's index says.
#[test]
fn the_ruby_spec_stubs_parse() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec/ruby");
    let mut stubs = Vec::new();
    ruby_spec_stubs(&root, &mut stubs);
    stubs.sort();
    assert!(!stubs.is_empty(), "no stubs under spec/ruby/");

    let output = Command::new(env!("CARGO_BIN_EXE_pdx"))
        .arg("--parse")
        .args(&stubs)
        .output()
        .expect("failed to run pdx");
    assert!(
        output.status.success(),
        "stubs that do not parse — regenerate with script/ruby_spec_stubs:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let index = std::fs::read_to_string(root.join("pendings.yml")).expect("spec/ruby/pendings.yml");
    let recorded = index
        .lines()
        .find_map(|line| line.strip_prefix("stubs: "))
        .and_then(|count| count.parse::<usize>().ok())
        .expect("pendings.yml records a stub count");
    assert_eq!(
        recorded,
        stubs.len(),
        "pendings.yml is stale — regenerate with script/ruby_spec_stubs"
    );
}

fn ruby_spec_stubs(directory: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("failed to read spec/ruby") {
        let path = entry.expect("failed to read a spec/ruby entry").path();
        if path.is_dir() {
            ruby_spec_stubs(&path, found);
        } else if path.to_string_lossy().ends_with("_spec.pdx") {
            found.push(path);
        }
    }
}

/// The seed and the compiler must implement the same builtin methods, and every
/// one of them must appear in a hosted fixture.
///
/// This exists because an audit found nine methods the compiler simply did not
/// have — `positive?`, `keys`, `reduce`, `upto` and friends — and the
/// differential harness was green throughout, because no fixture used them.
/// Twenty-one of the forty-two documented methods had never run through the
/// compiler at all.
///
/// Relying on someone remembering to add a fixture is what failed. These two
/// checks read the implementations instead, so a method added to the seed
/// tomorrow is picked up without anyone deciding to look.
///
/// Both directions are deliberately one-sided. Absence from the compiler's
/// dispatch, or from every fixture, is conclusive; presence is only evidence.
/// A method could appear in a fixture inside a comment and count as covered —
/// a false negative, which is the safe direction. A check that cries wolf
/// gets deleted, and then there is no check at all.
fn seed_builtin_methods() -> Vec<String> {
    let source = include_str!("../src/interpreter.rs");
    let mut names: Vec<String> = source
        .match_indices(", \"")
        .filter_map(|(at, _)| {
            let rest = &source[at + 3..];
            let end = rest.find('"')?;
            let name = &rest[..end];
            // A dispatch arm is `(receiver, "name", [args])`.
            if !rest[end..].starts_with("\", [") {
                return None;
            }
            let plain = name
                .chars()
                .all(|character| character.is_ascii_lowercase() || "_?!".contains(character));
            (plain && !name.is_empty()).then(|| name.to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn the_compiler_implements_every_builtin_the_seed_does() {
    let evaluator = std::fs::read_to_string(format!(
        "{}/../compiler/evaluator.pdx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("failed to read evaluator.pdx");

    let missing: Vec<String> = seed_builtin_methods()
        .into_iter()
        .filter(|name| !evaluator.contains(&format!("when \"{name}\"")))
        .collect();

    assert!(
        missing.is_empty(),
        "the seed implements these and compiler/evaluator.pdx does not: {}.\n\
         The compiler's dispatch treats an unknown method as a struct-field read, so \
         these fail with an unrelated error rather than saying no such method.",
        missing.join(", ")
    );
}

#[test]
fn every_builtin_appears_in_a_hosted_fixture() {
    let fixtures: String =
        std::fs::read_dir(format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR")))
            .expect("failed to read the fixture directory")
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                (path.extension()? == "pdx").then(|| std::fs::read_to_string(path).ok())?
            })
            .collect();

    let untested: Vec<String> = seed_builtin_methods()
        .into_iter()
        .filter(|name| !fixtures.contains(name.as_str()))
        .collect();

    assert!(
        untested.is_empty(),
        "no fixture mentions these, so the differential harness never runs them: {}.\n\
         Add them to a fixture — green is not covered.",
        untested.join(", ")
    );
}

/// A `break` written in a block belongs to the call that was handed the
/// block (#166): a yielding method of the program's own answers nil, as a
/// builtin walk does (ADR 0012), through any loop, walk, or delegating
/// `yield` on the way; a bare `break` in a method body still refuses.
#[test]
fn break_through_a_yield_on_both_oracles() {
    assert_both_print(
        "break_through_a_yield",
        r#"
def yielder
  yield
  :after
end

def breaks_out
  yielder { break }
end

def twice
  yield 1
  yield 2
  :done
end

def yielding_in_while
  mutable index = 0
  while index < 5
    yield index
    index += 1
  end
  :loop_finished
end

def break_through_while
  yielding_in_while { |index| break if index == 1 }
end

def inner
  yield
  :inner_finished
end

def outer
  inner { yield }
  :outer_finished
end

def break_through_delegation
  outer { break }
end

def walks
  [1, 2].each { break }
  yield
  :walked
end

def yielding_in_each
  [1, 2, 3].each { |number| yield number }
  :each_finished
end

def break_through_each
  yielding_in_each { |number| break if number == 2 }
end

def assigns
  result = yield
  [:assigned, result]
end

def break_before_assignment
  assigns { break }
end

p(breaks_out)
p(twice { |number| break if number == 2 })
p(break_through_while)
p(break_through_delegation)
p(walks { :block })
p([1, 2].each { yielder { break } })
p(break_through_each)
p(break_before_assignment)
p(assigns { 4 })
"#,
        "nil\nnil\nnil\nnil\n:walked\n[1, 2]\nnil\nnil\n[:assigned, 4]\n",
    );
    assert_both_oracles_refuse(
        "bare_break_in_a_yielding_method",
        None,
        &[(
            "def yielder\n  yield\n  break\nend\nyielder { 1 }\n",
            "break outside of a loop",
        )],
    );
}

/// `<<` runs its right side first on both oracles, so a call there whose
/// block rebinds the very name being appended to — the accumulator pattern
/// (ADR 0001) — appends to what the block left, not to a stale read.
#[test]
fn append_reads_its_name_after_the_right_side_on_both_oracles() {
    assert_both_print(
        "append_after_a_rebinding_block",
        r#"
def yielding(given)
  yield
  :after
end

def with_argument
  mutable notes = [:a]
  notes << yielding(notes) { notes << :b }
  notes
end

def broken
  mutable notes = [:a]
  notes << yielding(notes) {
    notes << :b
    break
  }
  notes
end

p(with_argument)
p(broken)
"#,
        "[:a, :b, :after]\n[:a, :b, nil]\n",
    );
}

/// A symbol's text is UTF-8 like every string's (ADR 0069, #112).
#[test]
fn symbol_encoding_on_both_oracles() {
    assert_both_print(
        "symbol_encoding",
        "p(:foo.encoding)\np(:foo.to_s.encoding)\np(:\"\".encoding)\n",
        "\"UTF-8\"\n\"UTF-8\"\n\"UTF-8\"\n",
    );
}

/// The tower's edges on a float (#108): NaN and the infinities have no
/// rational, so `numerator` answers the float itself and `denominator` 1,
/// as Ruby's do; `to_r` and `rationalize` refuse in Ruby's one word; and
/// the hosted compiler checks a float builtin's arity as the seed does, and
/// its checker types a flattened array by its innermost elements.
#[test]
fn float_tower_edges_on_both_oracles() {
    assert_both_print(
        "float_tower_edges",
        "p([[1.5, [2.5]], [3.5]].flatten.map { it.floor })\np((1.0 / 0).denominator)\np((0.0 / 0.0).denominator)\np((0.0 / 0.0).numerator.nan?)\np((1.0 / 0).numerator)\np((-1.0 / 0).numerator)\np(1.4592.denominator)\np(29871.2722891.numerator)\np(3382729202.92822.rationalize)\np(0.3.rationalize(0.05))\np(0.3.rationalize(0.001))\n",
        "[1, 2, 3]\n1\n1\ntrue\nInfinity\n-Infinity\n1125899906842624\n2052738201145529\n(4806858197361/1421)\n(1/3)\n(3/10)\n",
    );
    assert_both_oracles_refuse(
        "float_tower_refusals",
        None,
        &[
            ("p((1.0 / 0).to_r)\n", "Infinity"),
            ("p((0.0 / 0.0).rationalize)\n", "NaN"),
            (
                "p(0.3.rationalize(0.1, 0.1))\n",
                "'rationalize' takes 0 to 1 arguments, got 2",
            ),
            ("p(1.5.floor(1, 2))\n", "'floor' takes 0 arguments, got 2"),
        ],
    );
}

/// Ruby's output wrappers over the floor's two streams (ADR 0068, #185):
/// `print`, `putc`, `pp`, `printf`, and `warn` join `puts` and `p`; a line
/// already ending in a newline gets no second one from `puts`; `p` answers
/// nil with nothing to show and an array of several arguments.
#[test]
fn output_wrappers_on_both_oracles() {
    assert_both_print(
        "output_wrappers",
        "puts \"a\\n\"\nputs \"b\"\np(p)\np(p(1, 2))\np(pp([1, [2]]))\np(print(\"x\", 1, :y, \"\\n\"))\np(putc(65))\nputc(\"\\n\")\np(putc(0x2441))\np(putc(\"Ruby\"))\nputc(\"\\n\")\np(printf(\"%d-%s\\n\", 3, \"x\"))\np(warn(\"to standard error\", [\"each\", \"line\"]))\np(warn)\n",
        "a\nb\nnil\n1\n2\n[1, 2]\n[1, [2]]\n[1, [2]]\nx1y\nnil\nA65\n\nA9281\nR\"Ruby\"\n\n3-x\nnil\nnil\nnil\n",
    );
    assert_both_oracles_refuse(
        "output_wrapper_refusals",
        None,
        &[
            ("putc(nil)\n", "putc takes an integer or a string, got nil"),
            // `putc` is a def in the core (ADR 0093), so its count is refused
            // in the sentence every def's is.
            ("putc(1, 2)\n", "putc expects 1 argument, got 2"),
            ("print(nil)\n", "print got nil — handle the nil case first"),
            ("warn(nil)\n", "warn got nil — handle the nil case first"),
            ("x = puts(\"a\")\n", "assignment to x produced no value"),
        ],
    );
}

/// `Rational` and `Complex` read a complex argument as Ruby's do (#185): an
/// exact-zero imaginary part is the real part, two complexes are
/// `a + b * i`, and `Rational(1, 2+1i)` is the quotient itself; `eql?` on a
/// rational or a complex matches their parts; a non-number refuses with its
/// guest rendering on both oracles.
#[test]
fn tower_constructors_with_complex_arguments_on_both_oracles() {
    assert_both_print(
        "tower_constructors_complex",
        "p(Rational(Complex(1, 0)))\np(Rational(1, Complex(2, 0)))\np(Rational(1, Complex(2, 1)))\np(Complex(Complex(3, 4), Complex(5, 6)))\np(Complex(Complex(1.5, 2), Complex(-5, 6.3)))\np(Complex(Complex(1, 2)))\np(Complex(1, Complex(2, 3)))\np(Rational(1).eql?(Rational(1, 1)))\np(Complex(1, 2).eql?(Complex(1, 2)))\np(Complex(1, 2).eql?(Complex(1.0, 2)))\n",
        "(1/1)\n(1/2)\n((2/5)-(1/5)*i)\n(-3+9i)\n(-4.8-3.0i)\n(1+2i)\n(-2+2i)\ntrue\ntrue\nfalse\n",
    );
    assert_both_oracles_refuse(
        "tower_constructor_refusals",
        None,
        &[
            (
                "p(Rational(Complex(1, 2)))\n",
                "can't convert 1+2i into Rational",
            ),
            ("p(Rational(:sym))\n", "Rational takes numbers, got :sym"),
            ("p(Complex(0, :sym))\n", "Complex takes numbers, got :sym"),
            (
                "p(Complex(\"79+4i\"))\n",
                "Complex takes numbers, got \"79+4i\"",
            ),
        ],
    );
}

/// Regex (ADR 0086): Ruby's literals over Onigmo's pattern language, a
/// match as a value, grapheme positions, and Ruby's replacement escapes —
/// the fixture runs on both oracles, every answer pinned against Ruby
/// 4.0.9 except the two grapheme positions it records as different.
#[test]
fn runs_regex_pdx() {
    let output = run_fixture("regex.pdx");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        r#"#<MatchData "2024-01-15" year:"2024" month:"01" day:"15">
"2024"
"2024-01-15"
"15"
["2024", "01", "15"]
{"year" => "2024", "month" => "01", "day" => "15"}
["year", "month", "day"]
"today is "
""
9
[9, 13]
["2024-01-15", "2024", "01", "15"]
["2024", "15"]
4
#<MatchData "ab" 1:"a" 2:"b" 3:nil>
/ab/i
"(?i-mx:ab)"
"(?-mix:ab)"
"(?mix:ab)"
/a\/b/
"a/b"
1
7
/a\.b|(?i-mx:c)|d/
/(?!)/
"a\\.b\\*c\\?\\[d\\]\\ e"
["a", "b", "c"]
["a", "1", "b", "2", "c"]
["a", "b", "c"]
["a", "b2c3"]
["a", "b", "c", ""]
["a", "c"]
[]
["1", "22", "333"]
[["a", "1"], ["b", "22"]]
[]
"hell0 w0rld"
"heLLo"
"07/11/2026"
"<a>b"
"abb"
"-a-a-a-"
"XaXXcX"
"helllo"
"ll"
"e"
nil
2
3
3
2
1
true
false
["he", "ll", "o"]
["hel", "l", "o"]
["hello", "", ""]
#<MatchData "ll">
2
1
1
true
false
true
true
false
true
true
nil
#<MatchData "b">
true
true
#<MatchData "a">
/a/i
/a/i
/a/i
/a/mx
false
["x", "y"]
[]
Hello
World
""
"aab"
"Hello World"
comment
3
"a2b4"
["1", "2"]
/ab\/cd/
/x2y/i
#<MatchData "a/b">
"a.b"
Regexp
MatchData
true
true
"#
    );
}

/// The regex refusals (ADR 0086) in the same words on both oracles: the
/// match globals name the rewrite, a pattern glued to a name's argument is
/// ambiguous, a string is no pattern for `=~`, a bad pattern refuses in
/// the engine's words with the source, the `o` flag is not spelled, and
/// `%r` takes the family's delimiters.
#[test]
fn regex_refusals_on_both_oracles() {
    assert_both_oracles_refuse(
        "regex_refusals",
        None,
        &[
            (
                "p($1)\n",
                "'$1' is a match global, which Portland does not have — bind the match",
            ),
            (
                "p($~)\n",
                "'$~' is a match global, which Portland does not have — bind the match",
            ),
            (
                "puts /x/\n",
                "ambiguous without parens — write puts(/.../) to pass a pattern or puts / ... to divide",
            ),
            ("p(\"a\" =~ \"a\")\n", "type mismatch: String given"),
            ("p(Regexp.new(\"(\"))\n", ": /(/"),
            (
                "x = /a/o\n",
                "the 'o' flag interpolates a pattern once, which Portland does not spell",
            ),
            (
                "x = %r|a|\n",
                "'%r|' is not a Portland delimiter — write %r[], %r(), or %r{}",
            ),
            (
                "p(Regexp.last_match)\n",
                "'Regexp.last_match' is a match global",
            ),
            (
                "p(Regexp.linear_time?(/a/, 1))\n",
                "Regexp.linear_time? takes flags only beside a string",
            ),
        ],
    );
}

/// `tr`, `tr_s`, `delete`, and `squeeze` read their characters literally
/// (ADR 0088): Ruby's three set spellings — a range, a negation, an escape
/// — refuse on both oracles, each naming the pattern that says the same,
/// and a list that is not a string refuses in Ruby's words.
#[test]
fn character_list_refusals_on_both_oracles() {
    assert_both_oracles_refuse(
        "character_list_refusals",
        None,
        &[
            (
                "p(\"hello\".tr(\"a-y\", \"b-z\"))\n",
                "'a-y' is a character range, which tr does not read here — its characters are literal; use a pattern: gsub(/[a-y]/) { ... }",
            ),
            (
                "p(\"hello\".tr_s(\"^aeiou\", \"*\"))\n",
                "'^aeiou' is a negated character set, which tr_s does not read here",
            ),
            (
                "p(\"a-b\".tr(\"a\\\\-b\", \"123\"))\n",
                "is an escaped character set, which tr does not read here",
            ),
            (
                "p(\"hello\".delete(\"ej-m\"))\n",
                "'ej-m' is a character range, which delete does not read here — its characters are literal; use a pattern: gsub(/[ej-m]/, \"\")",
            ),
            (
                "p(\"aaabbb\".squeeze(\"a-b\"))\n",
                "'a-b' is a character range, which squeeze does not read here — its characters are literal; use a pattern: gsub(/([a-b])\\1+/, '\\1')",
            ),
            (
                "p(\"hello\".tr(:e, \"a\"))\n",
                "no implicit conversion of Symbol into String",
            ),
        ],
    );
}

/// Unicode's normalization forms (ADR 0087): an unknown form, or a form
/// spelled as a string, refuses in Ruby's words on both oracles, and the
/// bang form is a mutator, which does not exist (ADR 0015).
#[test]
fn unicode_normalization_refusals_on_both_oracles() {
    assert_both_oracles_refuse(
        "unicode_normalization_refusals",
        None,
        &[
            (
                "p(\"a\".unicode_normalize(:bogus))\n",
                "Invalid normalization form bogus.",
            ),
            (
                "p(\"a\".unicode_normalize(\"nfd\"))\n",
                "Invalid normalization form nfd.",
            ),
            (
                "p(\"a\".unicode_normalized?(:bogus))\n",
                "Invalid normalization form bogus.",
            ),
            (
                "p(\"a\".unicode_normalize!)\n",
                "which has no method 'unicode_normalize!'",
            ),
        ],
    );
}

/// `String#to_r` and `#to_c` (ADR 0085, #106): a zero denominator refuses
/// as `1 / 0` does, in Ruby's words, and a part past the 64-bit integers
/// refuses where Ruby would answer a bignum (ADR 0070), on both oracles.
#[test]
fn string_to_r_and_to_c_refusals_on_both_oracles() {
    assert_both_oracles_refuse(
        "string_to_r_and_to_c_refusals",
        None,
        &[
            ("p(\"1/0\".to_r)\n", "divided by 0"),
            (
                "p(\"99999999999999999999\".to_r)\n",
                "overflows the 64-bit integers",
            ),
            (
                "p(\"99999999999999999999\".to_c)\n",
                "overflows the 64-bit integers",
            ),
        ],
    );
}

/// The refusals the integer tower, `chr`, and the string pattern ports
/// cannot assert as spec rows, in the same words on both oracles: Ruby's
/// sentences where Ruby has them (ADRs 0069, 0085, 0086).
#[test]
fn integer_chr_and_string_pattern_refusals_on_both_oracles() {
    assert_both_oracles_refuse(
        "integer_chr_and_string_pattern_refusals",
        None,
        &[
            ("p(-1.chr)\n", "-1 out of char range"),
            ("p(256.chr)\n", "256 out of char range"),
            (
                "p(128.chr)\n",
                "128.chr is a single byte, which is not UTF-8 text here (ADR 0069)",
            ),
            (
                "p(2206368128.chr(Encoding::UTF_8))\n",
                "2206368128 out of char range",
            ),
            (
                "p(0xD800.chr(Encoding::UTF_8))\n",
                "invalid codepoint 0xD800 in UTF-8",
            ),
            ("p(287.to_r(2))\n", "'to_r' takes 0 arguments, got 1"),
            (
                "p(1.rationalize(0.1, 0.1))\n",
                "'rationalize' takes 0 to 1 arguments, got 2",
            ),
            (
                "p(\"cruel world\".scan(5))\n",
                "wrong argument type Integer (expected Regexp)",
            ),
            (
                "p(\"hello\".match(10))\n",
                "wrong argument type Integer (expected Regexp)",
            ),
            (
                "p(\"hello\".match(:ell))\n",
                "wrong argument type Symbol (expected Regexp)",
            ),
        ],
    );
}
