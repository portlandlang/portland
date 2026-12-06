//! The methods of a String and of an array that a native program calls
//! by name (#560): each is what the seed answers, written over the same
//! crates, and held to the seed by a fixture.
//!
//! Every function here borrows what it is handed: the compiled program
//! holds its arguments and lets go of them after the call. What a
//! function answers is new and held once.

use super::*;
use unicode_segmentation::UnicodeSegmentation;

/// A String's text.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
unsafe fn text_of<'text>(text: *const StringBlock) -> &'text str {
    unsafe { std::str::from_utf8_unchecked(bytes_of(text)) }
}

/// A new String holding this text, held once.
fn string_of(text: &str) -> *mut StringBlock {
    string_from(&[text.as_bytes()])
}

/// A new array of new Strings, held once.
fn strings_of<'piece>(pieces: impl Iterator<Item = &'piece str>) -> *mut ArrayBlock {
    let mut array = array_with(STRINGS, SMALLEST_ROOM);
    for piece in pieces {
        array = unsafe { portland_array_append(array, string_of(piece) as i64, STRINGS) };
    }
    array
}

/// Where a run starts and how long it is, by the seed's `slice(start,
/// length)`: a negative start counts from the end, a start past either
/// end is a run of nothing, and a negative length refuses.
fn run_of(count: usize, start: i64, length: i64) -> (usize, usize) {
    let length = usize::try_from(length).unwrap_or_else(|_| {
        refuse_program(&format!("slice length must not be negative, got {length}"))
    });
    let start = if start < 0 {
        start + count as i64
    } else {
        start
    };
    match usize::try_from(start) {
        Ok(start) if start <= count => (start, length.min(count - start)),
        _ => (count, 0),
    }
}

/// `array.drop(count)`: a new array without its first `count` elements.
///
/// # Safety
/// `array` is null or points at a live array.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_array_drop(
    array: *mut ArrayBlock,
    count: i64,
) -> *mut ArrayBlock {
    if count < 0 {
        refuse_program(&format!("attempt to drop negative size, got {count}"));
    }
    unsafe { portland_array_slice(array, count, i64::MAX) }
}

/// `array.include?(value)`: whether an element equals the value, by the
/// equality its kind has: a String's, and an array's and a struct's by
/// what they hold (#579, #560).
///
/// # Safety
/// `array` is null or points at a live array, and `value` is a word of
/// its kind.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_array_include(array: *mut ArrayBlock, value: i64) -> bool {
    unsafe {
        if array.is_null() {
            return false;
        }
        let elements = std::slice::from_raw_parts(elements_of(array), (*array).length as usize);
        let kind = (*array).kind;
        elements
            .iter()
            .any(|element| words_equal(kind, *element, value))
    }
}

/// `array.join`: the Strings of an array as one.
///
/// # Safety
/// `array` is null or points at a live array of Strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_array_join(array: *mut ArrayBlock) -> *mut StringBlock {
    unsafe { joined(array, "") }
}

/// `array.join(separator)`: the Strings of an array with the separator
/// between each two.
///
/// # Safety
/// `array` is null or points at a live array of Strings, and `separator`
/// points at a live String.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_array_join_with(
    array: *mut ArrayBlock,
    separator: *const StringBlock,
) -> *mut StringBlock {
    unsafe { joined(array, text_of(separator)) }
}

/// # Safety
/// `array` is null or points at a live array of Strings or of Integers.
unsafe fn joined(array: *mut ArrayBlock, separator: &str) -> *mut StringBlock {
    unsafe {
        if array.is_null() {
            return string_of("");
        }
        let elements = std::slice::from_raw_parts(elements_of(array), (*array).length as usize);
        // An Integer is joined as it is written out, as the seed joins
        // one; the array's kind says which it holds.
        let pieces: Vec<String> = if (*array).kind == INTEGERS {
            elements.iter().map(|element| element.to_string()).collect()
        } else {
            elements
                .iter()
                .map(|element| text_of(*element as *const StringBlock).to_string())
                .collect()
        };
        string_of(&pieces.join(separator))
    }
}

/// `array.slice(start, length)`: a new array of the run, each element
/// held once more.
///
/// # Safety
/// `array` is null or points at a live array.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_array_slice(
    array: *mut ArrayBlock,
    start: i64,
    length: i64,
) -> *mut ArrayBlock {
    unsafe {
        if array.is_null() {
            return array_with(INTEGERS, SMALLEST_ROOM);
        }
        let kind = (*array).kind;
        let (start, length) = run_of((*array).length as usize, start, length);
        let mut run = array_with(kind, length.max(SMALLEST_ROOM));
        for index in start..start + length {
            let word = elements_of(array).add(index).read();
            hold_word(kind, word, true);
            run = portland_array_append(run, word, kind);
        }
        run
    }
}

/// `text.bytesize`.
///
/// # Safety
/// `text` points at a live String.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_bytesize(text: *const StringBlock) -> i64 {
    unsafe { bytes_of(text).len() as i64 }
}

/// `text.chars`: its characters, each a grapheme cluster, as the seed
/// counts them.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_chars(text: *const StringBlock) -> *mut ArrayBlock {
    unsafe { strings_of(text_of(text).graphemes(true)) }
}

/// `text.lines`: each line with the newline that ends it, by Ruby's rule
/// (#581).
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_lines(text: *const StringBlock) -> *mut ArrayBlock {
    unsafe { strings_of(portland_ruby_rules::lines(text_of(text)).into_iter()) }
}

/// `text.chop`: without its last character.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_chop(text: *const StringBlock) -> *mut StringBlock {
    unsafe {
        let mut characters: Vec<&str> = text_of(text).graphemes(true).collect();
        characters.pop();
        string_of(&characters.concat())
    }
}

/// `text.chr`: its first character, or the empty String.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_chr(text: *const StringBlock) -> *mut StringBlock {
    unsafe { string_of(text_of(text).graphemes(true).next().unwrap_or("")) }
}

/// `text.codepoints`: each code point as an Integer.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_codepoints(text: *const StringBlock) -> *mut ArrayBlock {
    unsafe {
        let mut array = array_with(INTEGERS, SMALLEST_ROOM);
        for character in text_of(text).chars() {
            array = portland_array_append(array, character as i64, INTEGERS);
        }
        array
    }
}

/// `text.downcase`.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_downcase(text: *const StringBlock) -> *mut StringBlock {
    unsafe { string_of(&text_of(text).to_lowercase()) }
}

/// `text.end_with?(suffix)`.
///
/// # Safety
/// Both point at live Strings, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_end_with(
    text: *const StringBlock,
    suffix: *const StringBlock,
) -> bool {
    unsafe { portland_ruby_rules::ends_with(text_of(text), text_of(suffix)) }
}

/// `text.include?(needle)`: the needle's bytes, or its canonical text, by
/// the seed's rule (#355).
///
/// # Safety
/// Both point at live Strings, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_include(
    text: *const StringBlock,
    needle: *const StringBlock,
) -> bool {
    unsafe { portland_ruby_rules::contains(text_of(text), text_of(needle)) }
}

/// `text.index(needle)`: how many characters come before the first place
/// the needle is, or `i64::MIN` where it is nowhere, which the compiled
/// program reads as nothing.
///
/// # Safety
/// Both point at live Strings, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_index(
    text: *const StringBlock,
    needle: *const StringBlock,
) -> i64 {
    unsafe {
        portland_ruby_rules::find(text_of(text), text_of(needle))
            .map_or(i64::MIN, |position| position as i64)
    }
}

/// `text.rindex(needle)`: how many characters come before the last place
/// the needle is, or `i64::MIN` where it is nowhere, which the compiled
/// program reads as nothing. The rule is the seed's.
///
/// # Safety
/// Both point at live Strings, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_rindex(
    text: *const StringBlock,
    needle: *const StringBlock,
) -> i64 {
    unsafe {
        portland_ruby_rules::rindex(text_of(text), text_of(needle), None)
            .map_or(i64::MIN, |position| position as i64)
    }
}

/// `text.slice(start, length)`: the run of characters, which is empty
/// past either end.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_slice(
    text: *const StringBlock,
    start: i64,
    length: i64,
) -> *mut StringBlock {
    unsafe {
        let characters: Vec<&str> = text_of(text).graphemes(true).collect();
        let (start, length) = run_of(characters.len(), start, length);
        string_of(&characters[start..start + length].concat())
    }
}

/// `text.split(separator)`.
///
/// # Safety
/// Both point at live Strings, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_split(
    text: *const StringBlock,
    separator: *const StringBlock,
) -> *mut ArrayBlock {
    unsafe { portland_string_split_limit(text, separator, 0) }
}

/// `text.split(separator, limit)`.
///
/// # Safety
/// Both point at live Strings, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_split_limit(
    text: *const StringBlock,
    separator: *const StringBlock,
    limit: i64,
) -> *mut ArrayBlock {
    unsafe {
        let pieces = portland_ruby_rules::split(text_of(text), Some(text_of(separator)), limit);
        strings_of(pieces.iter().map(String::as_str))
    }
}

/// `text.start_with?(prefix)`.
///
/// # Safety
/// Both point at live Strings, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_start_with(
    text: *const StringBlock,
    prefix: *const StringBlock,
) -> bool {
    unsafe { portland_ruby_rules::starts_with(text_of(text), text_of(prefix)) }
}

/// `text.strip`: without the whitespace and the NULs at either end.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_strip(text: *const StringBlock) -> *mut StringBlock {
    unsafe { string_of(text_of(text).trim_matches(portland_ruby_rules::strippable)) }
}

/// `text.chomp`: without one line ending at its end, by the seed's rule.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_chomp(text: *const StringBlock) -> *mut StringBlock {
    unsafe { string_of(portland_ruby_rules::chomp(text_of(text))) }
}

/// `text.lstrip`: without the whitespace and the NULs at its start, by
/// Ruby's rule (#581).
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_lstrip(text: *const StringBlock) -> *mut StringBlock {
    unsafe { string_of(text_of(text).trim_start_matches(portland_ruby_rules::strippable)) }
}

/// `text.upcase`.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_upcase(text: *const StringBlock) -> *mut StringBlock {
    unsafe { string_of(&text_of(text).to_uppercase()) }
}

/// Where a range starts and ends in a collection of this length, as the
/// seed's `slice_bounds` reads one: a negative end counts from the far
/// end, everything past either end is brought in, and a range that runs
/// backwards holds nothing. `mode` says whether the range leaves its last
/// place out (1), has no end (2), or both.
fn bounds_of(length: usize, start: i64, end: i64, mode: i64) -> (usize, usize) {
    let length = length as i64;
    let resolve = |bound: i64| if bound < 0 { length + bound } else { bound };
    let from = resolve(start).clamp(0, length);
    let to = if mode & 2 != 0 {
        length
    } else {
        let bound = resolve(end);
        (if mode & 1 != 0 {
            bound
        } else {
            bound.saturating_add(1)
        })
        .clamp(0, length)
    };
    (from as usize, to.max(from) as usize)
}

/// `array[start..end]`: a new array of the run, each element held once
/// more.
///
/// # Safety
/// `array` is null or points at a live array.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_array_range(
    array: *mut ArrayBlock,
    start: i64,
    end: i64,
    mode: i64,
) -> *mut ArrayBlock {
    unsafe {
        if array.is_null() {
            return array_with(INTEGERS, SMALLEST_ROOM);
        }
        let (from, to) = bounds_of((*array).length as usize, start, end, mode);
        portland_array_slice(array, from as i64, (to - from) as i64)
    }
}

/// `text[index]`: the character there, counting from the end where the
/// index is negative, or nothing past either end.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_character(
    text: *const StringBlock,
    index: i64,
) -> *mut StringBlock {
    unsafe {
        let characters: Vec<&str> = text_of(text).graphemes(true).collect();
        let place = if index < 0 {
            index + characters.len() as i64
        } else {
            index
        };
        match usize::try_from(place)
            .ok()
            .and_then(|place| characters.get(place))
        {
            Some(character) => string_of(character),
            None => std::ptr::null_mut(),
        }
    }
}

/// `text[start..end]`: the run of characters.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_range(
    text: *const StringBlock,
    start: i64,
    end: i64,
    mode: i64,
) -> *mut StringBlock {
    unsafe {
        let characters: Vec<&str> = text_of(text).graphemes(true).collect();
        let (from, to) = bounds_of(characters.len(), start, end, mode);
        string_of(&characters[from..to].concat())
    }
}

/// `left + right` between arrays: a new array of the first's elements and
/// then the second's, each held once more.
///
/// # Safety
/// Each is null or points at a live array, and the two are of one kind.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_array_concat(
    left: *mut ArrayBlock,
    right: *mut ArrayBlock,
) -> *mut ArrayBlock {
    unsafe {
        // The kind is read off an array that holds something: an empty
        // literal is one array shared by every type, and says nothing of
        // what it would hold.
        let kind = [left, right]
            .into_iter()
            .find(|array| !array.is_null() && (**array).length > 0)
            .map_or(INTEGERS, |array| (*array).kind);
        let mut joined = array_with(kind, SMALLEST_ROOM);
        for array in [left, right] {
            if array.is_null() {
                continue;
            }
            for index in 0..(*array).length as usize {
                let word = elements_of(array).add(index).read();
                hold_word(kind, word, true);
                joined = portland_array_append(joined, word, kind);
            }
        }
        joined
    }
}

/// `text.count(character)`: how many of its characters are that one, by
/// the equality a String has. More than one character refuses, in the
/// seed's sentence.
///
/// # Safety
/// Both point at live Strings, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_count(
    text: *const StringBlock,
    needle: *const StringBlock,
) -> i64 {
    use unicode_normalization::UnicodeNormalization;
    unsafe {
        let needle = text_of(needle);
        if needle.graphemes(true).count() != 1 {
            refuse_program(
                "count takes a single character — Ruby's multi-character count is a character set, not a substring, and Portland does not guess",
            );
        }
        text_of(text)
            .graphemes(true)
            .filter(|character| *character == needle || character.nfc().eq(needle.nfc()))
            .count() as i64
    }
}

/// `code.chr`: the character of an ASCII code. A byte above that is not
/// UTF-8 text and refuses, naming the encoding, in the seed's sentence.
#[unsafe(no_mangle)]
pub extern "C" fn portland_integer_chr(code: i64) -> *mut StringBlock {
    match u8::try_from(code) {
        Ok(byte) if byte.is_ascii() => string_of(&char::from(byte).to_string()),
        Ok(_) => refuse_program(&format!(
            "{code}.chr is a single byte, which is not UTF-8 text here (ADR 0069) — write 'chr(Encoding::UTF_8)' for the character"
        )),
        Err(_) => refuse_program(&format!("{code} out of char range")),
    }
}

/// `code.chr(Encoding::UTF_8)`: the character of any scalar value, in
/// the seed's sentences at the edges.
///
/// # Safety
/// `encoding` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_integer_chr_encoded(
    code: i64,
    encoding: *const StringBlock,
) -> *mut StringBlock {
    let encoding = unsafe { text_of(encoding) };
    if !encoding.eq_ignore_ascii_case("UTF-8") && !encoding.eq_ignore_ascii_case("CP65001") {
        refuse_program(&format!(
            "'chr' takes Encoding::UTF_8, the one encoding a string has (ADR 0069), got {encoding:?}"
        ));
    }
    let scalar = u32::try_from(code)
        .ok()
        .filter(|scalar| *scalar <= 0x10FFFF)
        .unwrap_or_else(|| refuse_program(&format!("{code} out of char range")));
    match char::from_u32(scalar) {
        Some(character) => string_of(&character.to_string()),
        None => refuse_program(&format!("invalid codepoint 0x{scalar:X} in UTF-8")),
    }
}

/// Whether two words of one kind are equal: a String by the equality a
/// String has, an array or a struct by what it holds, and anything else
/// as the word it is.
///
/// # Safety
/// Each is a word of that kind, and a pointer among them is null or
/// points at a live block.
unsafe fn words_equal(kind: i64, left: i64, right: i64) -> bool {
    unsafe {
        match kind {
            STRINGS => {
                portland_string_equal(left as *const StringBlock, right as *const StringBlock)
            }
            ARRAYS => portland_array_equal(left as *mut ArrayBlock, right as *mut ArrayBlock),
            STRUCTS => portland_struct_equal(left as *mut StructBlock, right as *mut StructBlock),
            _ => left == right,
        }
    }
}

/// `left == right` between arrays (#579): as long as each other, and each
/// element equal to the one at its place. An array not yet bound is the
/// empty one.
///
/// # Safety
/// Each is null or points at a live array, and the two are of one kind.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_array_equal(
    left: *mut ArrayBlock,
    right: *mut ArrayBlock,
) -> bool {
    unsafe {
        let length = |array: *mut ArrayBlock| if array.is_null() { 0 } else { (*array).length };
        if length(left) != length(right) {
            return false;
        }
        if length(left) == 0 {
            return true;
        }
        let kind = (*left).kind;
        (0..length(left) as usize).all(|index| {
            words_equal(
                kind,
                elements_of(left).add(index).read(),
                elements_of(right).add(index).read(),
            )
        })
    }
}

/// `left == right` between structs (#579): the same type, and each field
/// equal to the other's. A field that may not be there is equal where
/// neither is, or where both are and their values are equal.
///
/// # Safety
/// Each points at a live struct whose fields are what its shape says.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_struct_equal(
    left: *mut StructBlock,
    right: *mut StructBlock,
) -> bool {
    unsafe {
        if left == right {
            return true;
        }
        let shape = (*left).shape;
        if !std::ptr::eq(shape, (*right).shape) {
            return false;
        }
        let (mut first, mut second) = (fields_of(left), fields_of(right));
        for index in 0..(*shape).fields as usize {
            let (kind, _) = field_of(shape, index);
            let same = if kind >= MAYBE {
                let (there, also) = (first.read() != 0, second.read() != 0);
                there == also
                    && (!there
                        || words_equal(kind - MAYBE, first.add(1).read(), second.add(1).read()))
            } else {
                words_equal(kind, first.read(), second.read())
            };
            if !same {
                return false;
            }
            first = first.add(words_of(kind));
            second = second.add(words_of(kind));
        }
        true
    }
}

/// What a rule the runtime shares with the seed answered (#581), or the
/// refusal it answered with, made as a native program makes one.
fn refused<Answer>(answered: Result<Answer, String>) -> Answer {
    answered.unwrap_or_else(|sentence| refuse_program(&sentence))
}

/// `text.to_i`: the Integer a String begins with, by Ruby's rule, which
/// the seed shares.
///
/// # Safety
/// `text` points at a live String, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_to_i(text: *const StringBlock) -> i64 {
    unsafe { refused(portland_ruby_rules::to_i(text_of(text), 10)) }
}

/// `text.rjust(width, padding)`: the text with `padding` repeated on its
/// left until it is `width` characters, by the rule the seed shares.
///
/// # Safety
/// Both point at live Strings, whose bytes are UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn portland_string_rjust(
    text: *const StringBlock,
    width: i64,
    padding: *const StringBlock,
) -> *mut StringBlock {
    unsafe {
        string_of(&refused(portland_ruby_rules::padded(
            text_of(text),
            width,
            text_of(padding),
            "rjust",
        )))
    }
}

/// `number.gcd(other)`: what the two share, by the rule the seed shares.
#[unsafe(no_mangle)]
pub extern "C" fn portland_integer_gcd(number: i64, other: i64) -> i64 {
    refused(portland_ruby_rules::gcd(number, other))
}

/// `number.to_s(base)`: the Integer written in a base, by the rule the
/// seed shares.
#[unsafe(no_mangle)]
pub extern "C" fn portland_integer_to_s_base(number: i64, base: i64) -> *mut StringBlock {
    string_of(&refused(portland_ruby_rules::in_base(number, base)))
}

/// `base ** exponent` between Integers, by the rule the seed shares. A
/// negative exponent answers a Rational on the seed, which a native
/// program does not hold, so it refuses here.
#[unsafe(no_mangle)]
pub extern "C" fn portland_integer_power(base: i64, exponent: i64) -> i64 {
    if exponent < 0 {
        refuse_program(&format!(
            "{base} ** {exponent} is a Rational, which a native program does not hold"
        ));
    }
    refused(portland_ruby_rules::power(base, exponent))
}
