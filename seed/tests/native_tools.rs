//! The compiler's tools built natively and held to the seed (#600): the
//! checker, the linter, the parser, and the report, each compiled from scratch and run
//! beside the seed running the same file.
//!
//! Each build is minutes of the seed working out the front end's types,
//! so these are a step of their own: `script/test --native`, which CI
//! runs and the default `script/test` does not. A commit may be made
//! without them; a pull request does not merge with one failing.

use std::process::Command;

/// The checker builds natively (#591): `check.pdx`, which is the
/// compiler's lexer, parser, inference, and checker, compiled and run,
/// says what the seed says running the same file. Over the compiler's own
/// source and the fixtures, which pass, in one run as the whole-suite test
/// runs them, and over programs it refuses, where the two refuse with the
/// same sentence and the same status.
#[test]
fn the_checker_built_natively_checks_as_the_seed_does() {
    let root = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    let program = format!("{root}/compiler/check.pdx");
    let built = Command::new(format!("{root}/script/build"))
        .arg(&program)
        .env("PDX", env!("CARGO_BIN_EXE_pdx"))
        .output()
        .expect("failed to run script/build");
    assert!(
        built.status.success(),
        "check.pdx should build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let binary = String::from_utf8(built.stdout).unwrap().trim().to_string();

    let mut clean: Vec<_> = [
        format!("{root}/compiler"),
        format!("{root}/seed/tests/fixtures"),
    ]
    .iter()
    .flat_map(|directory| std::fs::read_dir(directory).unwrap())
    .map(|entry| entry.unwrap().path())
    .filter(|path| path.extension().is_some_and(|extension| extension == "pdx"))
    .collect();
    clean.sort();

    let directory = std::env::temp_dir().join("native_check_probe");
    std::fs::create_dir_all(&directory).unwrap();
    let refused = [
        (
            "undefined.pdx",
            "def broken = undefined_thing\nputs broken\n",
        ),
        ("operator.pdx", "puts 1 + \"one\"\n"),
        (
            "pattern.pdx",
            "case 1\nin Nonesuch then puts \"no\"\nelse puts \"yes\"\nend\n",
        ),
        ("order.pdx", "puts later\n\ndef later = 1\n"),
    ];
    let mut runs: Vec<Vec<std::path::PathBuf>> = vec![clean];
    for (name, source) in refused {
        let path = directory.join(name);
        std::fs::write(&path, source).unwrap();
        runs.push(vec![path]);
    }

    for files in runs {
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&program)
            .args(&files)
            .output()
            .expect("failed to run pdx");
        let native = Command::new(&binary)
            .args(&files)
            .output()
            .expect("failed to run the native checker");
        assert_eq!(
            String::from_utf8_lossy(&native.stdout),
            String::from_utf8_lossy(&seed.stdout),
            "the native checker says differently over {files:?}"
        );
        assert_eq!(
            native.status.code(),
            seed.status.code(),
            "the native checker leaves differently over {files:?}"
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stderr).trim_end(),
            seed_refusal(&String::from_utf8_lossy(&seed.stderr)),
            "the native checker refuses differently over {files:?}"
        );
    }
}

/// What a seed run refused with: the lines its panic wrote, between the
/// line that says where and the note about backtraces. Empty where it
/// did not refuse.
fn seed_refusal(stderr: &str) -> String {
    stderr
        .lines()
        .skip_while(|line| !line.contains("panicked at"))
        .skip(1)
        .take_while(|line| !line.starts_with("note: run with"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The linter builds natively (#572, #511): `lint.pdx`, which is the
/// compiler's lexer, its parser, the tree walk, and the rules, compiled
/// and run, says what the seed says running the same file. Over the
/// compiler's own source and the core, which lint clean, and over files
/// that break each kind of rule, where the two must find the same things
/// in the same words and leave with the same status.
///
/// It lives here because the build is the slow part: pinning the whole
/// front end's types takes the seed minutes.
#[test]
fn the_linter_built_natively_lints_as_the_seed_does() {
    let root = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    let program = format!("{root}/compiler/lint.pdx");
    let built = Command::new(format!("{root}/script/build"))
        .arg(&program)
        .env("PDX", env!("CARGO_BIN_EXE_pdx"))
        .output()
        .expect("failed to run script/build");
    assert!(
        built.status.success(),
        "lint.pdx should build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let binary = String::from_utf8(built.stdout).unwrap().trim().to_string();

    let mut clean: Vec<_> = [format!("{root}/compiler"), format!("{root}/core")]
        .iter()
        .flat_map(|directory| std::fs::read_dir(directory).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "pdx"))
        .collect();
    clean.sort();

    let directory = std::env::temp_dir().join("native_lint_probe");
    std::fs::create_dir_all(&directory).unwrap();
    let broken = [
        (
            "order.pdx",
            "def zebra = 1\n\nALPHA = 2\n\nstruct Point\n  x\n\n  def wide = x\n  def area = x * x\nend\n\ndef apple = ALPHA\nrequire_relative \"nothing\"\n",
        ),
        (
            "margin.pdx",
            "def total(numbers)\n  mutable sum = 0\nnumbers.each do |number|\n    sum += number\n  end\n  sum\nend\n",
        ),
        ("parse.pdx", "def broken(\n  x = \nend\nputs [1, 2\n"),
        ("constants.pdx", "B = 1\nA = B + 1\nC = 3\n"),
    ];
    let mut runs: Vec<Vec<std::path::PathBuf>> = vec![clean];
    for (name, source) in broken {
        let path = directory.join(name);
        std::fs::write(&path, source).unwrap();
        runs.push(vec![path]);
    }

    for files in runs {
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&program)
            .args(&files)
            .output()
            .expect("failed to run pdx");
        let native = Command::new(&binary)
            .args(&files)
            .output()
            .expect("failed to run the native linter");
        assert_eq!(
            String::from_utf8_lossy(&native.stdout),
            String::from_utf8_lossy(&seed.stdout),
            "the native linter finds differently over {files:?}"
        );
        assert_eq!(
            native.status.code(),
            seed.status.code(),
            "the native linter leaves differently over {files:?}"
        );
    }
}

/// The parser builds natively and writes the trees the seed does (#572):
/// `parse.pdx`, which parses a file and writes each statement's tree out
/// by its `sexp`, compiled and run over the compiler's own source and the
/// core, writes what the seed writes running the same file. The whole
/// tree is compared, and writing it calls a method on a value that is
/// one of several structs at every node.
#[test]
fn the_parser_built_natively_writes_the_trees_the_seed_does() {
    let root = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    let program = format!("{root}/compiler/parse.pdx");
    let built = Command::new(format!("{root}/script/build"))
        .arg(&program)
        .env("PDX", env!("CARGO_BIN_EXE_pdx"))
        .output()
        .expect("failed to run script/build");
    assert!(
        built.status.success(),
        "parse.pdx should build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let binary = String::from_utf8(built.stdout).unwrap().trim().to_string();

    let mut files: Vec<_> = [format!("{root}/compiler"), format!("{root}/core")]
        .iter()
        .flat_map(|directory| std::fs::read_dir(directory).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "pdx"))
        .collect();
    files.sort();
    assert!(files.len() > 5, "the compiler directory should hold files");

    for file in files {
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&program)
            .arg(&file)
            .output()
            .expect("failed to run pdx");
        let native = Command::new(&binary)
            .arg(&file)
            .output()
            .expect("failed to run the native parser");
        assert!(
            native.status.success(),
            "the native parser should read {}",
            file.display()
        );
        assert!(
            native.stdout == seed.stdout,
            "the native parser's tree differs from the seed's for {}",
            file.display()
        );
    }
}

/// The report builds natively (#30): `report.pdx`, compiled and run over
/// the compiler's own source and the core, reads back what the seed
/// reads back running the same file, with every concern and with each
/// one named.
#[test]
fn the_report_built_natively_reads_back_what_the_seed_does() {
    let root = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    let program = format!("{root}/compiler/report.pdx");
    let built = Command::new(format!("{root}/script/build"))
        .arg(&program)
        .env("PDX", env!("CARGO_BIN_EXE_pdx"))
        .output()
        .expect("failed to run script/build");
    assert!(
        built.status.success(),
        "report.pdx should build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let binary = String::from_utf8(built.stdout).unwrap().trim().to_string();

    let mut files: Vec<String> = [format!("{root}/compiler"), format!("{root}/core")]
        .iter()
        .flat_map(|directory| std::fs::read_dir(directory).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "pdx"))
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    files.sort();

    for concern in [None, Some("panic"), Some("mutable"), Some("together")] {
        let arguments: Vec<&str> = concern
            .into_iter()
            .chain(files.iter().map(String::as_str))
            .collect();
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&program)
            .args(&arguments)
            .output()
            .expect("failed to run pdx");
        let native = Command::new(&binary)
            .args(&arguments)
            .output()
            .expect("failed to run the native report");
        assert!(native.status.success(), "the native report should run");
        assert!(
            native.stdout == seed.stdout,
            "the native report differs from the seed's for {concern:?}"
        );
    }
}

/// Builds one of the compiler's drivers with `script/build` and answers
/// the binary's path.
fn built_driver(name: &str) -> String {
    let root = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    let built = Command::new(format!("{root}/script/build"))
        .arg(format!("{root}/compiler/{name}.pdx"))
        .env("PDX", env!("CARGO_BIN_EXE_pdx"))
        .output()
        .expect("failed to run script/build");
    assert!(
        built.status.success(),
        "{name}.pdx should build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    String::from_utf8(built.stdout).unwrap().trim().to_string()
}

/// The `.pdx` files directly inside each directory named, sorted.
fn sources_in(directories: &[&str]) -> Vec<std::path::PathBuf> {
    let root = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = directories
        .iter()
        .flat_map(|directory| std::fs::read_dir(format!("{root}/{directory}")).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "pdx"))
        .collect();
    files.sort();
    files
}

/// Each file run through a driver on the seed and through its native
/// build, which must write the same and leave with the same status.
fn holds_to_the_seed(name: &str, files: &[std::path::PathBuf]) {
    let root = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    let binary = built_driver(name);
    for file in files {
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(format!("{root}/compiler/{name}.pdx"))
            .arg(file)
            .output()
            .expect("failed to run pdx");
        let native = Command::new(&binary)
            .arg(file)
            .output()
            .expect("failed to run the native driver");
        assert_eq!(
            native.status.code(),
            seed.status.code(),
            "native {name} leaves differently over {}: {}",
            file.display(),
            String::from_utf8_lossy(&native.stderr)
        );
        assert!(
            native.stdout == seed.stdout,
            "native {name} writes differently over {}",
            file.display()
        );
    }
}

/// The tokenizer builds natively (#712): `tokenize.pdx`, over the
/// compiler's own source and the core, writes the tokens the seed does.
#[test]
fn the_tokenizer_built_natively_writes_the_tokens_the_seed_does() {
    holds_to_the_seed("tokenize", &sources_in(&["compiler", "core"]));
}

/// The inference dump builds natively (#712): `types.pdx`, over the
/// fixtures, writes the types the seed does.
#[test]
fn the_inference_dump_built_natively_writes_the_types_the_seed_does() {
    holds_to_the_seed("types", &sources_in(&["seed/tests/fixtures"]));
}

/// The build builds itself (#709): `build.pdx`, which is the checker,
/// pinning, lowering, and the LLVM writer, compiled and handed a program,
/// writes the LLVM text the seed writes running the same file, byte for
/// byte, and leaves with the same status.
#[test]
fn the_build_built_natively_writes_what_the_seed_writes() {
    let root = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    let program = format!("{root}/compiler/build.pdx");
    let built = Command::new(format!("{root}/script/build"))
        .arg(&program)
        .env("PDX", env!("CARGO_BIN_EXE_pdx"))
        .output()
        .expect("failed to run script/build");
    // Probe only (#710): where the build refuses, what pinning made of
    // the defs that lay bindings over others.
    if !built.status.success() {
        let pinned = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(format!("{root}/compiler/pin.pdx"))
            .arg(&program)
            .output()
            .expect("failed to run pin.pdx");
        for line in String::from_utf8_lossy(&pinned.stdout).lines() {
            if line.contains("relayered")
                || line.contains("with_bindings(")
                || line.contains("Nothing]")
            {
                eprintln!("pinned: {line}");
            }
        }
        eprintln!("pin.pdx said: {}", String::from_utf8_lossy(&pinned.stderr));
    }
    assert!(
        built.status.success(),
        "build.pdx should build: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let binary = String::from_utf8(built.stdout).unwrap().trim().to_string();

    let directory = std::env::temp_dir().join("native_build_probe");
    std::fs::create_dir_all(&directory).unwrap();
    for name in [
        "fib",
        "blocks",
        "structs",
        "maybes",
        "hashes",
        "string_building",
    ] {
        let fixture = format!("{root}/seed/tests/native/{name}.pdx");
        let seed_text = directory.join(format!("{name}.seed.ll"));
        let native_text = directory.join(format!("{name}.native.ll"));
        let seed = Command::new(env!("CARGO_BIN_EXE_pdx"))
            .arg(&program)
            .arg(&fixture)
            .arg(&seed_text)
            .output()
            .expect("failed to run pdx");
        let native = Command::new(&binary)
            .arg(&fixture)
            .arg(&native_text)
            .output()
            .expect("failed to run the native build");
        assert_eq!(
            native.status.code(),
            seed.status.code(),
            "the native build leaves differently over {name}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert!(
            std::fs::read(&native_text).unwrap() == std::fs::read(&seed_text).unwrap(),
            "the native build writes differently over {name}"
        );
    }
}
