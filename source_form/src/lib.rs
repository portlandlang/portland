//! How a value is written back out as source (#507): what `inspect` and
//! `p` show for a String, a Symbol, and a Float.
//!
//! One copy, on purpose. The seed prints with it, and so does the runtime
//! every native program is linked with (ADR 0095). Each once had its own,
//! and an escape added to one and not the other would have had a native
//! program and an interpreted one write a String differently.

/// Ruby's float rendering: a float always shows its point (`1.0`, never
/// `1`), and the infinities spell out (ADR 0018). It is `to_s` and
/// `inspect` both.
pub fn float_source(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".to_string()
        } else {
            "Infinity".to_string()
        };
    }
    // Ruby's `Float#to_s` (#102): the shortest digits that round-trip, in
    // fixed notation while the decimal point sits at most 15 places to
    // their right or less than 4 to their left, scientific past that.
    // Rust's `{:e}` gives those same shortest digits and the exponent.
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("`{:e}` always writes an exponent");
    let exponent: i32 = exponent.parse().expect("the exponent is an integer");
    // Where the point falls, counted from the first digit: 1e14 has it
    // 15 places along, 0.0001 has it 3 places before.
    let point = exponent + 1;
    if value == 0.0 || (-4 < point && point <= 15) {
        // Rust's Debug is fixed across this whole range, and keeps the
        // point on whole numbers.
        return format!("{value:?}");
    }
    let mantissa = if mantissa.contains('.') {
        mantissa.to_string()
    } else {
        format!("{mantissa}.0")
    };
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exponent.abs())
}

/// A string as source: the closed escape set (docs/ruby/string-escapes.md)
/// written back out — `\\`, `\"`, `\n`, `\r`, `\t`, and `\#` where a `#`
/// would otherwise open an interpolation (before `{`, `$`, or `@`, as
/// Ruby's `inspect` escapes it) — and every other character raw, as Ruby's
/// `inspect` leaves a zero-width joiner or a flag's variation selector
/// alone. Rust's `{:?}` would write those as `\u{200d}`, which no Portland
/// literal can spell.
pub fn quoted(text: &str) -> String {
    let mut result = String::from("\"");
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' => result.push_str("\\\\"),
            '"' => result.push_str("\\\""),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            // Ruby's named control escapes, then every other character
            // that does not print — the controls and the two Unicode line
            // separators — as `\uXXXX`, so an inspected string is readable
            // whatever it holds (#345).
            '\u{7}' => result.push_str("\\a"),
            '\u{8}' => result.push_str("\\b"),
            '\u{b}' => result.push_str("\\v"),
            '\u{c}' => result.push_str("\\f"),
            '\u{1b}' => result.push_str("\\e"),
            '#' if matches!(characters.peek(), Some('{' | '$' | '@')) => result.push_str("\\#"),
            other if other.is_control() || matches!(other, '\u{2028}' | '\u{2029}') => {
                result.push_str(&format!("\\u{:04X}", other as u32));
            }
            other => result.push(other),
        }
    }
    result.push('"');
    result
}

/// How a symbol is written back out: `:paid`, or `:"odd key"` when the
/// name is not identifier-shaped.
/// A symbol as source: bare when its name is identifier-shaped — a
/// letter or underscore, then letters, digits, and underscores, with a
/// `?` or `!` allowed last — and quoted otherwise, so `:"9"` keeps its
/// quotes as Ruby's does.
pub fn symbol_source(name: &str) -> String {
    let mut characters = name.chars().enumerate().peekable();
    // A bare name is ASCII (#139), so a symbol with any other character
    // keeps its quotes — the spelling that lexes here, which Ruby's
    // bare `:ê` would not.
    let starts_like_a_name = matches!(
        characters.peek(),
        Some((_, character)) if character.is_ascii_alphabetic() || *character == '_'
    );
    let plain = starts_like_a_name
        && characters.all(|(index, character)| {
            character.is_ascii_alphanumeric()
                || character == '_'
                || (index + 1 == name.len() && matches!(character, '?' | '!'))
        });

    if plain {
        format!(":{name}")
    } else {
        format!(":{}", quoted(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_string_is_written_between_quotes_with_the_closed_escape_set() {
        let cases = [
            ("ada", "\"ada\""),
            ("say \"hi\"", "\"say \\\"hi\\\"\""),
            ("back\\slash", "\"back\\\\slash\""),
            ("line\nbreak\r\ttab", "\"line\\nbreak\\r\\ttab\""),
            (
                "caf\u{e9} \u{1F1FA}\u{1F1F8}",
                "\"caf\u{e9} \u{1F1FA}\u{1F1F8}\"",
            ),
            ("joined\u{200d}", "\"joined\u{200d}\""),
        ];
        for (text, source) in cases {
            assert_eq!(quoted(text), source, "{text:?}");
        }
    }

    /// The arms no Portland literal can reach, since it cannot spell the
    /// character (#304): the named controls, and `\uXXXX` for every other
    /// character that does not print.
    #[test]
    fn a_character_that_does_not_print_is_written_as_its_escape() {
        let cases = [
            ("\u{7}", "\"\\a\""),
            ("\u{8}", "\"\\b\""),
            ("\u{b}", "\"\\v\""),
            ("\u{c}", "\"\\f\""),
            ("\u{1b}", "\"\\e\""),
            ("\u{0}", "\"\\u0000\""),
            ("\u{7f}", "\"\\u007F\""),
            ("\u{85}", "\"\\u0085\""),
            ("\u{2028}\u{2029}", "\"\\u2028\\u2029\""),
        ];
        for (text, source) in cases {
            assert_eq!(quoted(text), source, "{text:?}");
        }
    }

    #[test]
    fn a_hash_is_escaped_only_where_it_would_open_an_interpolation() {
        assert_eq!(quoted("#{x} #$y #@z"), "\"\\#{x} \\#$y \\#@z\"");
        assert_eq!(quoted("# plain #1 #"), "\"# plain #1 #\"");
    }

    #[test]
    fn a_symbol_is_bare_when_its_name_is_identifier_shaped() {
        let cases = [
            ("paid", ":paid"),
            ("_private", ":_private"),
            ("ready?", ":ready?"),
            ("save!", ":save!"),
            ("A1", ":A1"),
            ("odd key", ":\"odd key\""),
            ("9lives", ":\"9lives\""),
            ("re?ady", ":\"re?ady\""),
            ("caf\u{e9}", ":\"caf\u{e9}\""),
            ("", ":\"\""),
        ];
        for (name, source) in cases {
            assert_eq!(symbol_source(name), source, "{name:?}");
        }
    }

    /// #102: Ruby's `Float#to_s`, each expectation taken from Ruby 4.0.9's
    /// own output. Fixed notation while the decimal point sits within 15
    /// places left of it or 4 right; scientific past that, with a fractional
    /// digit always, a signed exponent, and at least two exponent digits.
    #[test]
    fn floats_print_the_way_ruby_prints_them() {
        let cases = [
            (1e20, "1.0e+20"),
            (1e16, "1.0e+16"),
            (1e15, "1.0e+15"),
            (1e14, "100000000000000.0"),
            (123456789012345.0, "123456789012345.0"),
            (1234567890123456.0, "1.234567890123456e+15"),
            (0.0001, "0.0001"),
            (0.00012, "0.00012"),
            (0.00001, "1.0e-05"),
            (1.5e-7, "1.5e-07"),
            (-2.5e30, "-2.5e+30"),
            (1.0e100, "1.0e+100"),
            (5e-324, "5.0e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (0.1, "0.1"),
            (100.0, "100.0"),
            (0.0, "0.0"),
            (-0.0, "-0.0"),
        ];
        for (value, expected) in cases {
            assert_eq!(float_source(value), expected, "{value:?}");
        }
    }
}
