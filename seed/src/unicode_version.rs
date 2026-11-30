//! Portland names one Unicode version, the reference Ruby's, in
//! `.unicode-version` at the root (#456). Each of the seed's three Unicode
//! sources carries it: the segmenter, which says what a character is; the
//! normalizer, which says when two strings are equal (ADR 0038); and the
//! regex engine's tables, which say what `\p{…}` and case folding match.
//! Where one carries another, a string's length, its equality, and what a
//! pattern matches in it can disagree. They move together, when the
//! reference Ruby moves.

#[cfg(test)]
mod tests {
    const NAMED: &str = include_str!("../../.unicode-version");

    const REGEX_TABLES: &str = include_str!("regex/unicode_tables.rs");

    fn named() -> &'static str {
        NAMED.trim()
    }

    // The segmenter writes its version in u64s, the normalizer in u8s.
    fn written<Part: std::fmt::Display>((major, minor, update): (Part, Part, Part)) -> String {
        format!("{major}.{minor}.{update}")
    }

    #[test]
    fn the_segmenter_carries_the_named_unicode_version() {
        assert_eq!(written(unicode_segmentation::UNICODE_VERSION), named());
    }

    #[test]
    fn the_normalizer_carries_the_named_unicode_version() {
        assert_eq!(written(unicode_normalization::UNICODE_VERSION), named());
    }

    // The tables are generated from CRuby's `enc/unicode/<version>/`, and
    // their first line names the folder they were made from.
    #[test]
    fn the_regex_tables_carry_the_named_unicode_version() {
        let header = REGEX_TABLES.lines().next().unwrap_or_default();
        let folder = format!("enc/unicode/{}/", named());
        assert!(
            header.contains(&folder),
            "the regex tables were made from another Unicode version than {}: {header}",
            named()
        );
    }
}
