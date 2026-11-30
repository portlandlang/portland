//! Stage 0 seed compiler for Portland.
//!
//! Crude and disposable on purpose — it never has to be good, it has to exist.
//! Retired at Stage 2, when the compiler written in Portland compiles itself.

pub mod ast;
pub mod builtins;
pub mod core_source;
pub mod format;
pub mod heredoc;
pub mod interpreter;
pub mod json;
pub mod lexer;
pub mod math;
pub mod parser;
pub mod random;
pub mod regex;
pub mod regexp;
pub mod tower;
pub mod unicode_version;
pub mod value;
