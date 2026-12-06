//! A tree-walking interpreter — the reference semantics for the Stage 0
//! subset before any codegen exists. Crude in the seed: type errors panic.

/// The interpreter's tables, each keyed by a name. They hash with FNV-1a
/// where the standard table hashes with SipHash: a program's names are
/// short and are looked up on every read and every call, and nothing
/// here is keyed by text an adversary picked, which is what SipHash is
/// the guard against.
type HashMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<NameHasher>>;

/// The names a nested scope opened with: each written after the last in
/// `names`, and where each one stops in `ends`.
struct OpenedScope {
    names: String,
    ends: Vec<usize>,
}

impl OpenedScope {
    fn holds(&self, name: &str) -> bool {
        let mut start = 0;
        self.ends.iter().any(|end| {
            let held = &self.names[start..*end];
            start = *end;
            held == name
        })
    }
}

/// FNV-1a over the bytes of a name.
pub struct NameHasher(u64);

impl Default for NameHasher {
    fn default() -> Self {
        NameHasher(0xcbf2_9ce4_8422_2325)
    }
}

impl std::hash::Hasher for NameHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

use crate::ast::{
    BinaryOperator, Block, Expression, GuardAction, LogicalOperator, Parameter, Pattern, Program,
    Statement, TogetherLine, UnaryOperator,
};
use crate::parser;
use crate::value::Value;
use unicode_segmentation::UnicodeSegmentation;

/// A range's ends, borrowed, and whether the end is excluded.
fn range_ends(range: &Value) -> (Option<&Value>, Option<&Value>, bool) {
    let Value::Range {
        end,
        exclusive,
        start,
    } = range
    else {
        unreachable!("called with a range")
    };
    (start.as_deref(), end.as_deref(), *exclusive)
}

/// The ends as integers, where every present end is one — the shape the
/// integer paths (slicing, `Range#clamp`, `values_at`) keep.
fn integer_ends(range: &Value) -> Option<(Option<i64>, Option<i64>, bool)> {
    let (start, end, exclusive) = range_ends(range);
    let as_integer = |end: Option<&Value>| match end {
        None => Some(None),
        Some(Value::Integer(number)) => Some(Some(*number)),
        Some(_) => None,
    };
    Some((as_integer(start)?, as_integer(end)?, exclusive))
}

/// `max(n)` and `min(n)` of a range of integers (#413): the greatest
/// counted down from its last, or the least counted up from its start,
/// stopping at the other end. An endless range has no greatest and a
/// beginless one no least, in Ruby's words.
fn integer_range_extremes(
    start: Option<i64>,
    end: Option<i64>,
    exclusive: bool,
    which: &str,
    count: usize,
) -> Vec<Value> {
    let last = end.map(|end| i128::from(end) - i128::from(exclusive));
    let (from, step, stop) = if which == "max" {
        let Some(last) = last else {
            panic!("cannot get the maximum of endless range");
        };
        (last, -1, start.map(i128::from))
    } else {
        let Some(start) = start else {
            panic!("cannot get the minimum of beginless range");
        };
        (i128::from(start), 1, last)
    };
    let mut answered = Vec::new();
    let mut current = from;
    while answered.len() < count {
        let past = match stop {
            Some(stop) => (step < 0 && current < stop) || (step > 0 && current > stop),
            None => false,
        };
        let Ok(value) = i64::try_from(current) else {
            break;
        };
        if past {
            break;
        }
        answered.push(Value::Integer(value));
        current += step;
    }
    answered
}

/// A range of integers, either end open.
fn integer_range(start: Option<i64>, end: Option<i64>, exclusive: bool) -> Value {
    Value::Range {
        end: end.map(|end| Box::new(Value::Integer(end))),
        exclusive,
        start: start.map(|start| Box::new(Value::Integer(start))),
    }
}

/// Whether `<=>` orders the two (ADR 0054): numbers with numbers, two
/// strings, two symbols, two arrays, two structs of one type — the pairs a
/// range may hold as its ends (ADR 0081), and probe for membership.
fn comparable_pair(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (
            Value::Integer(_) | Value::Float(_) | Value::Rational { .. },
            Value::Integer(_) | Value::Float(_) | Value::Rational { .. },
        ) => true,
        (Value::String(_), Value::String(_))
        | (Value::Symbol(_), Value::Symbol(_))
        | (Value::Array(_), Value::Array(_)) => true,
        (Value::Struct { name: left, .. }, Value::Struct { name: right, .. }) => left == right,
        _ => false,
    }
}

/// A range from its ends (ADR 0081): two values `<=>` orders, or one with
/// an open side. Ruby raises `bad value for range` when it runs; here the
/// sentence is said where the range is written — by the checker where the
/// types are known, by this build otherwise.
fn build_range(start: Option<Value>, end: Option<Value>, exclusive: bool) -> Value {
    if let (Some(start), Some(end)) = (&start, &end)
        && !comparable_pair(start, end)
    {
        panic!(
            "bad value for range — <=> cannot order {} and {}",
            start.shown(),
            end.shown()
        );
    }
    for end in [&start, &end].into_iter().flatten() {
        if !comparable_pair(end, end) {
            panic!(
                "bad value for range — {} is not a value <=> orders",
                end.shown()
            );
        }
    }
    Value::Range {
        end: end.map(Box::new),
        exclusive,
        start: start.map(Box::new),
    }
}

/// What a walk needs (ADR 0081 §3): an integer start, and an end that is
/// an integer, a float — walked to its floor, as Ruby walks `1..2.5` —
/// or absent. Any other start refuses in Ruby's words; a string range
/// names the `succ` walk not taken.
fn walkable_ends(range: &Value) -> (Option<i64>, Option<i64>) {
    let (start, end, exclusive) = range_ends(range);
    let refuse = |end: &Value| -> ! {
        match end {
            Value::String(_) => panic!(
                "a string range is not walked here — Ruby's succ walk (\"a\"..\"e\") waits for a pull; write the strings out"
            ),
            other => panic!("can't iterate from {}", other.type_name()),
        }
    };
    let start = match start {
        None => None,
        Some(Value::Integer(number)) => Some(*number),
        Some(other) => refuse(other),
    };
    let last = match end {
        None => None,
        Some(Value::Integer(number)) => Some(if exclusive { number - 1 } else { *number }),
        Some(Value::Float(number)) => {
            let floor = number.floor();
            let whole = floor == *number;
            Some(if exclusive && whole {
                floor as i64 - 1
            } else {
                floor as i64
            })
        }
        Some(other) => refuse(other),
    };
    (start, last)
}

/// The integers a range covers. Endless and beginless ranges have no
/// element list, so asking for one is an error rather than a hang.
fn range_elements(range: &Value) -> Vec<Value> {
    let (start, last) = walkable_ends(range);
    let (Some(start), Some(last)) = (start, last) else {
        panic!("a range without both ends has no elements to walk — give it a start and an end");
    };
    (start..=last).map(Value::Integer).collect()
}

/// Ruby's Numeric#step over integers (#109): from `start` toward `limit`
/// by `stride`, the limit included when the stride lands on it; a stride
/// of zero refuses in Ruby's words.
fn integer_steps(start: i64, limit: i64, stride: i64) -> Vec<Value> {
    if stride == 0 {
        panic!("step can't be 0");
    }
    let mut steps = Vec::new();
    let mut current = start;
    while (stride > 0 && current <= limit) || (stride < 0 && current >= limit) {
        steps.push(Value::Integer(current));
        current += stride;
    }
    steps
}

/// The values a range's `step` walks between two numbers (#333), Ruby's:
/// by one when no stride is given, downward when the stride is negative,
/// and through floats when the stride or either end is one. `None` where
/// the ends or the stride are something else, so the arms that walk a
/// range's elements, and their refusals, still answer. A zero stride
/// refuses in Ruby's words.
fn range_steps(range: &Value, strides: &[Value]) -> Option<Vec<Value>> {
    let stride = match strides {
        [] => Value::Integer(1),
        [stride @ (Value::Integer(_) | Value::Float(_))] => stride.clone(),
        _ => return None,
    };
    let (start, end, exclusive) = range_ends(range);
    let (start, end) = match (start, end) {
        (
            Some(start @ (Value::Integer(_) | Value::Float(_))),
            Some(end @ (Value::Integer(_) | Value::Float(_))),
        ) => (start, end),
        _ => return None,
    };
    if matches!(stride, Value::Integer(0)) || matches!(stride, Value::Float(zero) if zero == 0.0) {
        panic!("step can't be 0");
    }
    if let (Value::Integer(start), Value::Integer(end), Value::Integer(stride)) =
        (start, end, &stride)
    {
        let mut steps = Vec::new();
        let mut current = *start;
        loop {
            let inside = match (*stride > 0, exclusive) {
                (true, false) => current <= *end,
                (true, true) => current < *end,
                (false, false) => current >= *end,
                (false, true) => current > *end,
            };
            if !inside {
                break;
            }
            steps.push(Value::Integer(current));
            match current.checked_add(*stride) {
                Some(next) => current = next,
                None => break,
            }
        }
        return Some(steps);
    }
    Some(
        float_steps(
            crate::tower::to_f64(start),
            crate::tower::to_f64(end),
            crate::tower::to_f64(&stride),
            exclusive,
        )
        .into_iter()
        .map(Value::Float)
        .collect(),
    )
}

/// Ruby's float stepping (`ruby_float_step` in numeric.c), step for step:
/// the count comes from the span over the stride with an error allowance,
/// so a sum of inexact strides cannot add or lose a last value, and each
/// value is `start + index * stride`, pinned to the end where it would
/// pass it. The multiply and add are fused, as CRuby's are on Apple
/// silicon, which is what makes `(-2.0..0).step(0.1)` read
/// `-1.0999999999999999` at its tenth value and not `-1.1`.
fn float_steps(start: f64, end: f64, stride: f64, exclusive: bool) -> Vec<f64> {
    let mut count = (end - start) / stride;
    let error =
        ((start.abs() + end.abs() + (end - start).abs()) / stride.abs() * f64::EPSILON).min(0.5);
    if stride.is_infinite() {
        let reached = if stride > 0.0 {
            start <= end
        } else {
            start >= end
        };
        return if reached { vec![start] } else { Vec::new() };
    }
    if exclusive {
        if count <= 0.0 {
            return Vec::new();
        }
        count = if count < 1.0 {
            0.0
        } else {
            (count - error).floor()
        };
        let next = (count + 1.0).mul_add(stride, start);
        if (start < end && next < end) || (start > end && next > end) {
            count += 1.0;
        }
    } else {
        if count < 0.0 {
            return Vec::new();
        }
        count = (count + error).floor();
    }
    (0..=count as u64)
        .map(|index| {
            let value = (index as f64).mul_add(stride, start);
            let passed = if stride >= 0.0 {
                end < value
            } else {
                value < end
            };
            if passed { end } else { value }
        })
        .collect()
}

/// Ruby 4.1's Range#clamp (#111): each end held inside the bounds, an
/// absent end or bound leaving the other side alone; the answer excludes
/// its end when the end it kept was excluded by whichever side supplied
/// it. A range wholly below the bounds collapses to the low bound, wholly
/// above to the high one, as an empty exclusive range. Bounds given
/// backwards refuse, as clamp's do everywhere.
fn range_clamped(
    start: Option<i64>,
    end: Option<i64>,
    exclusive: bool,
    low: Option<i64>,
    high: Option<i64>,
    high_exclusive: bool,
) -> Value {
    if let (Some(low), Some(high)) = (low, high)
        && low > high
    {
        panic!("'clamp' takes the low bound first, got {low} then {high}");
    }
    let empty_at = |point: i64| integer_range(Some(point), Some(point), true);
    if let (Some(end), Some(low)) = (end, low)
        && end < low
    {
        return empty_at(low);
    }
    if let (Some(start), Some(high)) = (start, high)
        && start > high
    {
        return empty_at(high);
    }
    let kept_start = match (start, low) {
        (Some(start), Some(low)) => Some(start.max(low)),
        (Some(start), None) => Some(start),
        (None, low) => low,
    };
    let kept_end = match (end, high) {
        (Some(end), Some(high)) => Some(end.min(high)),
        (Some(end), None) => Some(end),
        (None, high) => high,
    };
    let kept_exclusive = (end == kept_end && exclusive) || (high == kept_end && high_exclusive);
    integer_range(kept_start, kept_end, kept_exclusive)
}

/// The names Ruby's Enumerable gives a struct that defines `each` (#110),
/// as far as the array arms carry them. Not the array's own — `length`,
/// `join`, `[]`, `flatten`, the combinatorics — which Enumerable lacks.
/// The refusal for a program's struct named for a core type (ADR 0093).
fn core_type_sentence(name: &str) -> String {
    let article = Value::article_for(name);
    format!(
        "'{name}' is a core type, and the runtime is closed, so a program cannot reopen it — write a trait, a struct that holds {article} {name}, or a function"
    )
}

fn enumerable_name(name: &str) -> bool {
    matches!(
        name,
        "all?"
            | "any?"
            | "chunk"
            | "chunk_while"
            | "collect"
            | "collect_concat"
            | "compact"
            | "count"
            | "cycle"
            | "detect"
            | "drop"
            | "drop_while"
            | "each_cons"
            | "each_slice"
            | "each_with_index"
            | "entries"
            | "filter"
            | "filter_map"
            | "find"
            | "find_all"
            | "find_index"
            | "first"
            | "flat_map"
            | "grep"
            | "grep_v"
            | "group_by"
            | "include?"
            | "inject"
            | "map"
            | "max"
            | "max_by"
            | "member?"
            | "min"
            | "min_by"
            | "minmax"
            | "minmax_by"
            | "none?"
            | "one?"
            | "partition"
            | "reduce"
            | "reject"
            | "reverse_each"
            | "select"
            | "slice_after"
            | "slice_before"
            | "slice_when"
            | "sort"
            | "sort_by"
            | "sum"
            | "take"
            | "take_while"
            | "tally"
            | "to_a"
            | "to_h"
            | "uniq"
            | "zip"
    )
}

/// The names a set answers the way an array does (ADR 0082): Ruby's
/// Enumerable, `each` itself, and the three counting names a set shares.
fn set_shares_with_array(name: &str) -> bool {
    enumerable_name(name) || matches!(name, "each" | "empty?" | "join" | "length" | "size")
}

/// The spelling that answers a new set, for each mutator Ruby's Set has
/// (ADR 0082 §3) — the bang names say theirs through `retired_sentence`.
fn set_mutator_spelling(name: &str) -> Option<&'static str> {
    Some(match name {
        "add?" => "'add' answers the new set; bind it",
        "delete?" => "'delete' answers the new set; bind it",
        "merge" => "'union' answers the new set; bind it",
        "subtract" => "'difference' answers the new set; bind it",
        "clear" => "write Set[] for the empty set",
        "replace" => "bind the other set to the name instead",
        "keep_if" => "'select' answers the new set; bind it",
        "delete_if" => "'reject' answers the new set; bind it",
        _ => return None,
    })
}

/// The members an enumerable lends a set (ADR 0082): an array's elements,
/// a set's members, a range's integers, a hash's pairs — Ruby's reading of
/// each. Anything else refuses, `context` leading the sentence.
fn set_operand(value: &Value, context: &str) -> Vec<Value> {
    match value {
        Value::Array(elements) => elements.as_ref().clone(),
        Value::Set(members) => members.as_ref().clone(),
        Value::Range { .. } => range_elements(value),
        Value::Hash(pairs) => pairs
            .iter()
            .map(|(key, value)| Value::array(vec![key.clone(), value.clone()]))
            .collect(),
        other => panic!(
            "{context} takes an enumerable — a Set, an Array, a Range, a Hash, or a struct that includes Enumerable — got {}",
            other.shown()
        ),
    }
}

/// The subset family compares sets only, as Ruby's does.
fn set_argument<'a>(value: &'a Value, name: &str) -> &'a Vec<Value> {
    match value {
        Value::Set(members) => members,
        other => panic!("'{name}' takes a Set, got {}", other.shown()),
    }
}

fn set_union(members: &[Value], other: Vec<Value>) -> Value {
    let mut grown = members.to_vec();
    grown.extend(other);
    Value::set(grown)
}

fn set_intersection(members: &[Value], other: &[Value]) -> Value {
    Value::set(
        members
            .iter()
            .filter(|member| other.contains(member))
            .cloned()
            .collect(),
    )
}

fn set_difference(members: &[Value], other: &[Value]) -> Value {
    Value::set(
        members
            .iter()
            .filter(|member| !other.contains(member))
            .cloned()
            .collect(),
    )
}

fn set_subset(members: &[Value], other: &[Value]) -> bool {
    members.iter().all(|member| other.contains(member))
}

fn set_intersects(members: &[Value], other: &[Value]) -> bool {
    members.iter().any(|member| other.contains(member))
}

/// Every nested set opened into its members, all the way down — Ruby's
/// `Set#flatten`; arrays inside stay arrays.
fn set_flattened(members: &[Value]) -> Vec<Value> {
    let mut flattened = Vec::new();
    for member in members {
        match member {
            Value::Set(inner) => flattened.extend(set_flattened(inner)),
            other => flattened.push(other.clone()),
        }
    }
    flattened
}

/// A set on an operator's left (ADR 0082): `+` and `-` are union and
/// difference over any enumerable; the four orderings are the subset
/// family over a set; `<=>` is 0, -1, 1, or nil by the same relations, nil
/// too for anything not a set. `None` leaves the operator to `apply_binary`
/// — equality, and the refusals.
fn set_binary(members: &[Value], operator: BinaryOperator, right: &Value) -> Option<Value> {
    let glyph = operator.glyph();
    Some(match operator {
        BinaryOperator::Add => {
            set_union(members, set_operand(right, &format!("'{glyph}' on a set")))
        }
        BinaryOperator::Subtract => {
            set_difference(members, &set_operand(right, &format!("'{glyph}' on a set")))
        }
        BinaryOperator::LessOrEqual => {
            Value::Boolean(set_subset(members, set_argument(right, glyph)))
        }
        BinaryOperator::GreaterOrEqual => {
            Value::Boolean(set_subset(set_argument(right, glyph), members))
        }
        BinaryOperator::Less => {
            let other = set_argument(right, glyph);
            Value::Boolean(members.len() < other.len() && set_subset(members, other))
        }
        BinaryOperator::Greater => {
            let other = set_argument(right, glyph);
            Value::Boolean(other.len() < members.len() && set_subset(other, members))
        }
        BinaryOperator::Spaceship => match right {
            Value::Set(other) => {
                let forward = set_subset(members, other);
                let backward = set_subset(other, members);
                match (forward, backward) {
                    (true, true) => Value::Integer(0),
                    (true, false) => Value::Integer(-1),
                    (false, true) => Value::Integer(1),
                    (false, false) => Value::Nil,
                }
            }
            _ => Value::Nil,
        },
        _ => return None,
    })
}

/// Every way to choose `size` elements from `elements` in order (#104):
/// Ruby's `combination`, or with `repeating` its `repeated_combination`.
/// A size below zero or, without repeats, above the length chooses
/// nothing; size zero chooses the empty arrangement once.
fn combinations(elements: &[Value], size: i64, repeating: bool) -> Vec<Value> {
    let Ok(size) = usize::try_from(size) else {
        return Vec::new();
    };
    if !repeating && size > elements.len() {
        return Vec::new();
    }
    if size > 0 && elements.is_empty() {
        return Vec::new();
    }
    let mut chosen: Vec<usize> = Vec::new();
    let mut found = Vec::new();
    choose_in_order(elements, size, repeating, 0, &mut chosen, &mut found);
    found
}

fn choose_in_order(
    elements: &[Value],
    size: usize,
    repeating: bool,
    from: usize,
    chosen: &mut Vec<usize>,
    found: &mut Vec<Value>,
) {
    if chosen.len() == size {
        found.push(Value::array(
            chosen
                .iter()
                .map(|&position| elements[position].clone())
                .collect(),
        ));
        return;
    }
    for position in from..elements.len() {
        chosen.push(position);
        let next = if repeating { position } else { position + 1 };
        choose_in_order(elements, size, repeating, next, chosen, found);
        chosen.pop();
    }
}

/// Every ordering of `size` elements from `elements` (#104), by position
/// in Ruby's order: `permutation`, or with `repeating` its
/// `repeated_permutation`.
fn permutations(elements: &[Value], size: i64, repeating: bool) -> Vec<Value> {
    let Ok(size) = usize::try_from(size) else {
        return Vec::new();
    };
    if !repeating && size > elements.len() {
        return Vec::new();
    }
    if size > 0 && elements.is_empty() {
        return Vec::new();
    }
    let mut chosen: Vec<usize> = Vec::new();
    let mut found = Vec::new();
    arrange(elements, size, repeating, &mut chosen, &mut found);
    found
}

fn arrange(
    elements: &[Value],
    size: usize,
    repeating: bool,
    chosen: &mut Vec<usize>,
    found: &mut Vec<Value>,
) {
    if chosen.len() == size {
        found.push(Value::array(
            chosen
                .iter()
                .map(|&position| elements[position].clone())
                .collect(),
        ));
        return;
    }
    for position in 0..elements.len() {
        if !repeating && chosen.contains(&position) {
            continue;
        }
        chosen.push(position);
        arrange(elements, size, repeating, chosen, found);
        chosen.pop();
    }
}

/// `product` (#104): every way to take one element from this array and
/// one from each of the others, in order. An argument that is not an
/// array refuses in Ruby's words.
fn product(elements: &[Value], others: &[Value]) -> Vec<Value> {
    let mut combined: Vec<Vec<Value>> = elements
        .iter()
        .map(|element| vec![element.clone()])
        .collect();
    for other in others {
        let Value::Array(choices) = other else {
            panic!("no implicit conversion of {} into Array", other.type_name());
        };
        combined = combined
            .iter()
            .flat_map(|prefix| {
                choices.iter().map(move |choice| {
                    let mut longer = prefix.clone();
                    longer.push(choice.clone());
                    longer
                })
            })
            .collect();
    }
    combined.into_iter().map(Value::array).collect()
}

/// `cycle(count)` (#104): the elements repeated `count` times over; a
/// count at or below zero walks nothing.
fn cycled(elements: &[Value], count: i64) -> Vec<Value> {
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    elements
        .iter()
        .cloned()
        .cycle()
        .take(elements.len() * count)
        .collect()
}

/// Resolve a range against a collection length into clamped `[from, to)`
/// offsets (ADR 0019 §2). Negative bounds count from the end; everything
/// out of range clamps, so a slice is always a collection.
pub(crate) fn slice_bounds(range: &Value, length: usize) -> (usize, usize) {
    let (start, end, exclusive) = range_ends(range);
    // A position is an integer; a float truncates to one, as Ruby's does.
    let position = |end: &Value| match end {
        Value::Integer(number) => *number,
        Value::Float(number) => number.trunc() as i64,
        other => panic!(
            "no implicit conversion of {} into Integer",
            other.type_name()
        ),
    };
    let length = length as i64;
    let resolve = |bound: i64| if bound < 0 { length + bound } else { bound };
    let from = start
        .map(position)
        .map(resolve)
        .unwrap_or(0)
        .clamp(0, length);
    let to = match end {
        None => length,
        Some(bound) => {
            let bound = resolve(position(bound));
            let bound = if exclusive { bound } else { bound + 1 };
            bound.clamp(0, length)
        }
    };
    // A reversed or inverted range is empty, not an error.
    (from as usize, to.max(from) as usize)
}

/// Widen a numeric value for mixed arithmetic (ADR 0018).
fn as_float(value: &Value) -> f64 {
    match value {
        Value::Float(number) => *number,
        Value::Integer(number) => *number as f64,
        Value::Rational { .. } => crate::tower::to_f64(value),
        other => panic!("expected a number, got {other:?}"),
    }
}

/// The survivor a false alias refuses toward (ADR 0036, revised): every
/// *pure* synonym whose survivor exists ships as a twin, so what remains
/// here is Ruby's implicit-conversion protocol — names that look like
/// spellings of the conversions but carry duck-typing semantics Portland
/// does not have. The migrating intent still maps cleanly, so the refusal
/// names the real conversion.
/// A machine-readable line before a refusal's sentence, for tools that run
/// the seed and need to know *what kind* of refusal happened without
/// reading its prose (#88's probe): `refusal: missing`, `refusal: arity`,
/// `refusal: arguments`, `refusal: alias`, `refusal: parse`. The sentence
/// stays the human's; this rides beside it the way the spec harness's
/// `===` marker rides beside a spec's output.
pub fn refusal(kind: &str) {
    eprintln!("refusal: {kind}");
}

fn alias_survivor(name: &str) -> Option<&'static str> {
    match name {
        "to_ary" => Some("to_a"),
        "to_int" => Some("to_i"),
        "to_str" => Some("to_s"),
        _ => None,
    }
}

/// `DATA` (ADR 0092): the name of the text after `__END__`.
const DATA_NAME: &str = "DATA";

/// What Ruby's `DATA`, a File, answers by moving or reading its cursor.
/// Portland's is a String (ADR 0092), so each refuses by name.
const DATA_CURSOR_NAMES: [&str; 10] = [
    "close",
    "eof",
    "eof?",
    "gets",
    "lineno",
    "pos",
    "readline",
    "readlines",
    "rewind",
    "seek",
];

fn data_cursor_sentence(name: &str) -> String {
    format!(
        "DATA is a String, the text after __END__, with no cursor for '{name}' to move — read it whole with DATA or DATA.read, or by line with DATA.lines or DATA.each_line"
    )
}

/// `DATA` where the file that is run has no `__END__` line (ADR 0092).
fn missing_data_sentence() -> &'static str {
    "DATA is the text after an __END__ line, and the file that is run has none — end the program with __END__ and put the text below it"
}

/// The constants every program starts with (#152): `Float`'s, Ruby's values
/// for an IEEE 754 double, under their qualified names, so `Float::MAX` reads
/// like `Config::LIMIT`, and sit with every other constant.
fn builtin_constants() -> HashMap<String, Value> {
    let float_constants = [
        ("DIG", Value::Integer(15)),
        ("EPSILON", Value::Float(f64::EPSILON)),
        ("INFINITY", Value::Float(f64::INFINITY)),
        ("MANT_DIG", Value::Integer(53)),
        ("MAX", Value::Float(f64::MAX)),
        ("MAX_10_EXP", Value::Integer(308)),
        ("MAX_EXP", Value::Integer(1024)),
        ("MIN", Value::Float(f64::MIN_POSITIVE)),
        ("MIN_10_EXP", Value::Integer(-307)),
        ("MIN_EXP", Value::Integer(-1021)),
        ("NAN", Value::Float(f64::NAN)),
        ("RADIX", Value::Integer(2)),
    ];
    let mut constants: HashMap<String, Value> = float_constants
        .into_iter()
        .map(|(name, value)| (format!("Float::{name}"), value))
        .collect();
    // The one encoding a string has (ADR 0069), spelled as Ruby spells it so
    // `text.encoding == Encoding::UTF_8` ports verbatim.
    constants.insert(
        "Encoding::UTF_8".to_string(),
        Value::String("UTF-8".to_string()),
    );
    // `Math`'s two constants (ADR 0083), Ruby's values.
    constants.insert("Math::PI".to_string(), Value::Float(std::f64::consts::PI));
    // The imaginary unit (ADR 0085).
    constants.insert(
        "Complex::I".to_string(),
        crate::tower::complex(Value::Integer(0), Value::Integer(1)),
    );
    constants.insert("Math::E".to_string(), Value::Float(std::f64::consts::E));
    constants
}

/// Ruby's slice_before and slice_after by a pattern (ADR 0065): runs cut
/// before, or after, each element the pattern matches.
fn sliced_runs(
    elements: &[Value],
    before: bool,
    mut matches: impl FnMut(&Value) -> bool,
) -> Vec<Value> {
    let mut runs: Vec<Vec<Value>> = Vec::new();
    let mut open = false;
    for element in elements.iter().cloned() {
        let matched = matches(&element);
        if before {
            if matched || runs.is_empty() {
                runs.push(vec![element]);
            } else {
                runs.last_mut().expect("a run exists").push(element);
            }
        } else {
            if open {
                runs.last_mut().expect("a run exists").push(element);
            } else {
                runs.push(vec![element]);
            }
            open = !matched;
        }
    }
    runs.into_iter().map(Value::array).collect()
}

fn split_value(text: &str, separator: Option<&str>, limit: i64) -> Value {
    Value::array(
        portland_ruby_rules::split(text, separator, limit)
            .into_iter()
            .map(Value::String)
            .collect(),
    )
}

/// `flatten`'s walk: arrays open, everything else lands (Ruby's one-call,
/// all-depths rule).
fn flatten_into(elements: &[Value], flat: &mut Vec<Value>) {
    for element in elements {
        match element {
            Value::Array(inner) => flatten_into(inner, flat),
            other => flat.push(other.clone()),
        }
    }
}

/// Integer division, floored — Ruby's rule, not Rust's truncation
/// (ADR 0018): `-7 / 2` is `-4`, because the quotient rounds toward
/// negative infinity rather than toward zero.
/// Integer `**` and `pow` (ADR 0033) for a non-negative exponent — a
/// negative one is the tower's rational (ADR 0085), taken before this.
/// Past-i64 results refuse the way past-i64 literals do.
fn integer_power(left: i64, right: i64) -> Value {
    if right < 0 {
        return crate::tower::binary(
            &Value::Integer(left),
            BinaryOperator::Power,
            &Value::Integer(right),
        )
        .expect("a negative power is the tower's");
    }
    Value::Integer(refused(portland_ruby_rules::power(left, right)))
}

/// A float's integer, already rounded by `method`'s rule. NaN and the
/// infinities have none (Ruby's FloatDomainError), and past the 64-bit
/// integers Ruby would reach for a bignum, which Portland has not — both
/// refuse rather than answer `as i64`'s silent 0 or i64::MAX (#108).
fn float_to_integer(original: f64, rounded: f64, method: &str) -> Value {
    let shown = Value::Float(original).shown();
    if !rounded.is_finite() {
        panic!("{shown}.{method} has no integer answer");
    }
    // 2^63 is exactly representable; every float below it and at or above
    // -2^63 converts without saturating.
    let limit = -(i64::MIN as f64);
    if rounded >= limit || rounded < -limit {
        panic!("{shown}.{method} overflows the 64-bit integers");
    }
    Value::Integer(rounded as i64)
}

/// `%` once a float is involved: Ruby's `flomod`, step for step. The host's
/// remainder is C's `fmod`, taking the divisor's sign after; a zero keeps
/// its sign, an infinite modulus answers the dividend, and a zero modulus
/// refuses as Ruby's does, even between floats.
fn float_modulo(left: f64, right: f64) -> f64 {
    if right.is_nan() {
        return right;
    }
    if right == 0.0 {
        panic!("divided by 0");
    }
    let mut remainder = if left == 0.0 || (right.is_infinite() && !left.is_infinite()) {
        left
    } else {
        left % right
    };
    if right * remainder < 0.0 {
        remainder += right;
    }
    remainder
}

/// `divmod` once a float is involved: Ruby's `flodivmod`, step for step,
/// so a zero keeps its sign and an infinite divisor answers as Ruby's does.
/// The quotient is an Integer; where there is none — NaN or an infinity —
/// it refuses where Ruby raises FloatDomainError (#108).
fn float_divmod(receiver: &Value, argument: &Value) -> Value {
    let (left, right) = (as_float(receiver), as_float(argument));
    let written = || format!("{}.divmod({})", receiver.shown(), argument.shown());
    if right == 0.0 {
        panic!("divided by 0");
    }
    let mut remainder = if left == 0.0 || (right.is_infinite() && !left.is_infinite()) {
        left
    } else {
        left % right
    };
    let mut quotient = if left.is_infinite() && !right.is_infinite() {
        left
    } else {
        ((left - remainder) / right).round()
    };
    if right * remainder < 0.0 {
        remainder += right;
        quotient -= 1.0;
    }
    Value::array(vec![
        Value::Integer(integer_quotient(quotient, written)),
        Value::Float(remainder),
    ])
}

/// A float quotient as the Integer Ruby answers, or its refusal: NaN or an
/// infinity has none (Ruby's FloatDomainError), and past the 64-bit
/// integers Portland has no bignum to reach for. `written` quotes the call.
fn integer_quotient(quotient: f64, written: impl Fn() -> String) -> i64 {
    if !quotient.is_finite() {
        panic!("{} has no integer quotient", written());
    }
    let limit = -(i64::MIN as f64);
    if quotient >= limit || quotient < -limit {
        panic!("{} overflows the 64-bit integers", written());
    }
    quotient as i64
}

/// `div` (ADR 0018, #107): floored division between integers, and Ruby's
/// `(x / y).floor` once a float is involved — which is not always
/// `divmod`'s quotient (`1.div(0.2)` is 5, `1.0.divmod(0.2)` starts 4).
/// Any zero divisor refuses, a float one too, as Ruby's does.
fn integer_divide(receiver: &Value, argument: &Value) -> Value {
    if let (Value::Integer(left), Value::Integer(right)) = (receiver, argument) {
        return Value::Integer(floored_divide(*left, *right));
    }
    let (left, right) = (as_float(receiver), as_float(argument));
    if right == 0.0 {
        panic!("divided by 0");
    }
    let written = || format!("{}.div({})", receiver.shown(), argument.shown());
    Value::Integer(integer_quotient((left / right).floor(), written))
}

/// `remainder` (#107): Ruby's `num_remainder`, the dividend's sign kept —
/// `%`, then, where the two signs differ, the divisor taken back off (an
/// infinite divisor leaves the dividend whole).
fn remainder(receiver: &Value, argument: &Value) -> Value {
    let modulo = apply_binary(receiver.clone(), &BinaryOperator::Modulo, argument.clone());
    let (left, right) = (as_float(receiver), as_float(argument));
    let signs_differ = (left < 0.0 && right > 0.0) || (left > 0.0 && right < 0.0);
    if as_float(&modulo) == 0.0 || !signs_differ {
        return modulo;
    }
    if right.is_infinite() {
        return receiver.clone();
    }
    apply_binary(modulo, &BinaryOperator::Subtract, argument.clone())
}

/// An Integer's `floor`, `ceil`, `round`, or `truncate` to `digits` (#107):
/// at or above zero the integer itself; below zero, to a multiple of
/// ten to the `-digits` — `round` taking a half away from zero, Ruby's
/// default. Worked in 128 bits, where every i64 and its neighbouring
/// multiples fit; an answer past the 64-bit integers refuses.
fn round_integer(number: i64, digits: i64, method: &str) -> Value {
    if digits >= 0 {
        return Value::Integer(number);
    }
    let written = || format!("{number}.{method}({digits})");
    // Ten to the 39th already passes i128; far past that every answer is
    // zero, or past the edge.
    let power = 10_i128.checked_pow(u32::try_from(-digits).unwrap_or(u32::MAX).min(39));
    let value = number as i128;
    let answer = match power {
        None => match method {
            "floor" if value < 0 => panic!("{} overflows the 64-bit integers", written()),
            "ceil" if value > 0 => panic!("{} overflows the 64-bit integers", written()),
            _ => 0,
        },
        Some(power) => {
            let floored = value - value.rem_euclid(power);
            match method {
                "floor" => floored,
                "ceil" if floored == value => value,
                "ceil" => floored + power,
                "truncate" => value - value % power,
                _ => {
                    let magnitude = value.abs();
                    let below = magnitude - magnitude % power;
                    let rounded = if (magnitude - below) * 2 >= power {
                        below + power
                    } else {
                        below
                    };
                    rounded * value.signum()
                }
            }
        }
    };
    match i64::try_from(answer) {
        Ok(answer) => Value::Integer(answer),
        Err(_) => panic!("{} overflows the 64-bit integers", written()),
    }
}

/// `rindex` (#106): the last grapheme position where `needle` starts, at
/// or before `from` when given (counted from the end if negative), a
/// maybe. The rule is shared with the runtime's.
fn last_position_of(text: &str, needle: &str, from: Option<i64>) -> Value {
    portland_ruby_rules::rindex(text, needle, from).map_or(Value::Nil, |position| {
        Value::present(Value::Integer(position as i64))
    })
}

/// Ruby's `String#succ` (#106), the rule `rb_str_succ` follows: the
/// rightmost alphanumeric steps up — digit to digit, letter to letter of
/// the same case — and a wrap carries leftward into the next alphanumeric.
/// A carry crosses a non-alphanumeric only into one of the same kind
/// (digit to digit, letter to letter), which is why `"a-9"` steps to
/// `"a-10"` while `"1999zzz"` steps to `"2000aaa"`; a carry with nowhere
/// to go inserts a `1`, `a`, or `A` just left of where it started. A
/// string with no alphanumerics steps its last character up.
fn string_successor(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut characters: Vec<char> = text.chars().collect();
    if !characters.iter().any(char::is_ascii_alphanumeric) {
        let last = characters.len() - 1;
        if let Some(stepped) = char::from_u32(characters[last] as u32 + 1) {
            characters[last] = stepped;
        }
        return characters.into_iter().collect();
    }
    let mut index = characters.len();
    let mut carry: Option<char> = None;
    let mut carry_position = 0;
    let mut crossed_gap = false;
    let mut last_wrapped: Option<char> = None;
    while index > 0 {
        index -= 1;
        let character = characters[index];
        if !character.is_ascii_alphanumeric() {
            if carry.is_some() {
                crossed_gap = true;
            }
            continue;
        }
        if let Some(wrapped) = last_wrapped
            && crossed_gap
            && wrapped.is_ascii_digit() != character.is_ascii_digit()
        {
            break;
        }
        let (stepped, wraps, extra) = match character {
            '9' => ('0', true, '1'),
            'z' => ('a', true, 'a'),
            'Z' => ('A', true, 'A'),
            other => ((other as u8 + 1) as char, false, other),
        };
        characters[index] = stepped;
        if !wraps {
            carry = None;
            break;
        }
        carry = Some(extra);
        carry_position = index;
        last_wrapped = Some(character);
        crossed_gap = false;
    }
    if let Some(extra) = carry {
        characters.insert(carry_position, extra);
    }
    characters.into_iter().collect()
}

/// An argument to `tr`, `tr_s`, `delete`, or `squeeze` as its list of
/// characters (ADR 0088): each grapheme stands for itself, and the three
/// spellings Ruby reads as set syntax — a range `a-z`, a leading `^` with
/// more after it, an escape — refuse, naming the pattern that says it.
fn literal_characters(method: &str, argument: &Value) -> Vec<String> {
    let Value::String(list) = argument else {
        panic!(
            "no implicit conversion of {} into String",
            argument.type_name()
        );
    };
    let characters: Vec<String> = list.graphemes(true).map(str::to_string).collect();
    let rewrite = match method {
        "delete" => format!("gsub(/[{list}]/, \"\")"),
        "squeeze" => format!("gsub(/([{list}])\\1+/, '\\1')"),
        _ => format!("gsub(/[{list}]/) {{ ... }}"),
    };
    let refuse = |what: &str| -> ! {
        panic!(
            "'{list}' is {what}, which {method} does not read here — its characters are literal; use a pattern: {rewrite}"
        )
    };
    if characters.len() > 1 && characters[0] == "^" {
        refuse("a negated character set");
    }
    if characters.iter().any(|character| character == "\\") {
        refuse("an escaped character set");
    }
    if characters.len() > 2
        && characters[1..characters.len() - 1]
            .iter()
            .any(|character| character == "-")
    {
        refuse("a character range");
    }
    characters
}

/// Whether a list of characters holds one, compared canonically.
fn lists(characters: &[String], grapheme: &str) -> bool {
    characters
        .iter()
        .any(|character| crate::value::canonically_equal(character, grapheme))
}

/// `tr` and `tr_s` (ADR 0088), Ruby's rules over literal lists: the last
/// occurrence of a character in `from` wins, `to` is padded with its last
/// character, an empty `to` deletes, and `tr_s` squeezes the runs it
/// translated into one character.
fn translated(text: &str, from: &[String], to: &[String], squeeze: bool) -> String {
    if from.is_empty() {
        return text.to_string();
    }
    let mut result = String::new();
    let mut last_translated: Option<&str> = None;
    for grapheme in text.graphemes(true) {
        let found = from
            .iter()
            .rposition(|character| crate::value::canonically_equal(character, grapheme));
        let Some(position) = found else {
            result.push_str(grapheme);
            last_translated = None;
            continue;
        };
        let Some(last) = to.last() else {
            continue;
        };
        let replacement = to.get(position).unwrap_or(last).as_str();
        if squeeze && last_translated == Some(replacement) {
            continue;
        }
        result.push_str(replacement);
        last_translated = Some(replacement);
    }
    result
}

/// `squeeze` (ADR 0088): a run of one character becomes one, for every
/// character, or only those every list holds.
fn squeezed(text: &str, sets: &[Vec<String>]) -> String {
    let mut result = String::new();
    let mut previous: Option<&str> = None;
    for grapheme in text.graphemes(true) {
        let repeated =
            previous.is_some_and(|before| crate::value::canonically_equal(before, grapheme));
        if repeated && sets.iter().all(|set| lists(set, grapheme)) {
            continue;
        }
        result.push_str(grapheme);
        previous = Some(grapheme);
    }
    result
}

/// `unicode_normalize` (ADR 0087): text in one of Unicode's four forms,
/// named by Ruby's symbols; any other form refuses in Ruby's words.
fn normalized(text: &str, form: &Value) -> String {
    use unicode_normalization::UnicodeNormalization;
    match form {
        Value::Symbol(name) if name == "nfc" => text.nfc().collect(),
        Value::Symbol(name) if name == "nfd" => text.nfd().collect(),
        Value::Symbol(name) if name == "nfkc" => text.nfkc().collect(),
        Value::Symbol(name) if name == "nfkd" => text.nfkd().collect(),
        other => panic!("Invalid normalization form {other}."),
    }
}

/// `hex` and the prefixed half of `oct` (#106): a sign, an optional
/// prefix, then digits of the base with underscores between, read as far
/// as they go; anything else is 0, as Ruby's are.
fn parsed_in_base(text: &str, base: u32) -> i64 {
    let trimmed = text.trim_start();
    let (negative, rest) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    let prefix = match base {
        16 => "0x",
        10 => "0d",
        8 => "0o",
        2 => "0b",
        _ => "",
    };
    let rest = rest
        .strip_prefix(prefix)
        .or_else(|| rest.strip_prefix(&prefix.to_uppercase()))
        .unwrap_or(rest);
    let mut value: i64 = 0;
    let mut previous_underscore = true;
    for character in rest.chars() {
        if character == '_' && !previous_underscore {
            previous_underscore = true;
            continue;
        }
        let Some(digit) = character.to_digit(base) else {
            break;
        };
        value = value
            .saturating_mul(base as i64)
            .saturating_add(digit as i64);
        previous_underscore = false;
    }
    if negative { -value } else { value }
}

/// `String#to_f` by Ruby's rule (#106), which never fails: the longest
/// leading run that reads as a decimal number is the answer, and 0.0 when
/// there is none. Leading whitespace goes; then a sign; digits with a
/// single underscore allowed between two of them; a fraction only when a
/// digit follows the point, so `"5."` is 5.0; an exponent only when a
/// digit follows its sign, so `"5e"` is 5.0 and `"1.2e__3"` is 1.2. No
/// base prefixes (`"0x10"` is 0.0), no `Infinity` or `NaN`, and a bare
/// sign keeps its sign: `"-0".to_f` is -0.0.
fn ruby_to_f(text: &str) -> f64 {
    let bytes = text.trim_start().as_bytes();
    let mut at = 0;
    let mut number = String::new();
    if at < bytes.len() && (bytes[at] == b'+' || bytes[at] == b'-') {
        if bytes[at] == b'-' {
            number.push('-');
        }
        at += 1;
    }
    // A run of digits, underscores allowed only between two digits; answers
    // how many bytes it spanned and whether it held a digit at all.
    let digits = |from: usize, into: &mut String| -> usize {
        let mut position = from;
        let mut seen_digit = false;
        while position < bytes.len() {
            let byte = bytes[position];
            if byte.is_ascii_digit() {
                into.push(byte as char);
                seen_digit = true;
                position += 1;
            } else if byte == b'_'
                && seen_digit
                && position + 1 < bytes.len()
                && bytes[position + 1].is_ascii_digit()
            {
                position += 1;
            } else {
                break;
            }
        }
        if seen_digit { position } else { from }
    };
    let after_whole = digits(at, &mut number);
    let had_whole = after_whole > at;
    at = after_whole;
    if at < bytes.len() && bytes[at] == b'.' {
        let mut fraction = String::new();
        let after_fraction = digits(at + 1, &mut fraction);
        if after_fraction > at + 1 {
            if !had_whole {
                number.push('0');
            }
            number.push('.');
            number.push_str(&fraction);
            at = after_fraction;
        } else if had_whole && at + 1 < bytes.len() && matches!(bytes[at + 1], b'e' | b'E') {
            // A bare point before an exponent is Ruby's (4.0) `"1.e-2"`,
            // which is 0.01.
            at += 1;
        }
    }
    // A sign with no digits after it is nothing, not a signed zero: only
    // `"-0"` is -0.0.
    let has_digits = number.bytes().any(|byte| byte.is_ascii_digit());
    if !has_digits {
        return 0.0;
    }
    if at < bytes.len() && (bytes[at] == b'e' || bytes[at] == b'E') {
        let mut exponent = String::new();
        let mut start = at + 1;
        if start < bytes.len() && (bytes[start] == b'+' || bytes[start] == b'-') {
            if bytes[start] == b'-' {
                exponent.push('-');
            }
            start += 1;
        }
        let after_exponent = digits(start, &mut exponent);
        if after_exponent > start {
            number.push('e');
            number.push_str(&exponent);
        }
    }
    number.parse().unwrap_or(0.0)
}

/// The steps of `String#upto` (#106), Ruby's `rb_str_upto_each` rule by
/// rule: two single ASCII characters walk by character code, so `"9"`
/// reaches `"A"` through the punctuation between; two strings of digits
/// walk as numbers, padded to the first's width; anything else walks by
/// `succ` from a start no later than the end, until the end is passed or
/// a step outgrows it. `exclusive` leaves the end out.
fn string_steps(first: &str, last: &str, exclusive: bool) -> Vec<String> {
    let mut steps = Vec::new();
    let single = |text: &str| text.len() == 1 && text.is_ascii();
    if single(first) && single(last) {
        let start = first.as_bytes()[0];
        let end = last.as_bytes()[0];
        if start > end || (exclusive && start == end) {
            return steps;
        }
        let stop = if exclusive { end - 1 } else { end };
        for code in start..=stop {
            steps.push((code as char).to_string());
        }
        return steps;
    }
    let all_digits =
        |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    if all_digits(first) && all_digits(last) {
        let width = first.len();
        let (Ok(start), Ok(end)) = (first.parse::<i64>(), last.parse::<i64>()) else {
            return steps;
        };
        let mut number = start;
        while number < end || (number == end && !exclusive) {
            steps.push(format!("{number:0width$}"));
            number += 1;
        }
        return steps;
    }
    if first > last || (exclusive && first == last) {
        return steps;
    }
    let after_end = string_successor(last);
    let mut current = first.to_string();
    while current != after_end {
        let has_next = exclusive || current != last;
        steps.push(current.clone());
        if !has_next {
            break;
        }
        current = string_successor(&current);
        if exclusive && current == last {
            break;
        }
        if current.len() > last.len() || current.is_empty() {
            break;
        }
    }
    steps
}

/// Where a pattern lands in a string, as byte spans — the first only, or
/// every one — for `sub` and `gsub` (#106). An empty pattern lands at every
/// character boundary, both ends included, a character being a grapheme
/// (ADR 0038): `"ab".gsub("", "-")` is `"-a-b-"`.
fn matched_spans(text: &str, pattern: &str, all: bool) -> Vec<(usize, usize)> {
    let spans: Vec<(usize, usize)> = if pattern.is_empty() {
        text.grapheme_indices(true)
            .map(|(at, _)| (at, at))
            .chain(std::iter::once((text.len(), text.len())))
            .collect()
    } else {
        text.match_indices(pattern)
            .map(|(at, found)| (at, at + found.len()))
            .collect()
    };
    if all {
        spans
    } else {
        spans.into_iter().take(1).collect()
    }
}

/// `oct` (#106): octal unless a prefix says otherwise — `0x`, `0d`, `0b`,
/// or `0o` — as Ruby's does.
fn parsed_octal(text: &str) -> i64 {
    let unsigned = text
        .trim_start()
        .trim_start_matches(['-', '+'])
        .to_ascii_lowercase();
    let base = if unsigned.starts_with("0x") {
        16
    } else if unsigned.starts_with("0d") {
        10
    } else if unsigned.starts_with("0b") {
        2
    } else {
        8
    };
    parsed_in_base(text, base)
}

/// Ruby's `casecmp?` folds case fully — `downcase(:fold)` — so `"ß"` and
/// `"ss"` agree. Rust's standard library has no fold; up then down lands
/// on the same answers for the folds Ruby's spec pins (`ß` → `SS` → `ss`,
/// `ﬁ` → `FI` → `fi`, a final sigma to the plain one).
fn case_folded(text: &str) -> String {
    text.to_uppercase().to_lowercase()
}

/// `flatten` to a depth, Ruby's: each level opens the arrays one deep; a
/// negative depth opens them all.
fn flattened_to_depth(elements: &[Value], depth: i64) -> Vec<Value> {
    if depth == 0 {
        return elements.to_vec();
    }
    let mut opened = Vec::new();
    for element in elements {
        match element {
            Value::Array(inner) => opened.extend(flattened_to_depth(inner, depth - 1)),
            other => opened.push(other.clone()),
        }
    }
    opened
}

/// Ruby's subset comparisons between hashes (#105): `left <= right` when
/// every pair of `left` sits in `right` — the key by `eql?`, as a lookup
/// finds it, the value by `==` — and `<` when `right` has more besides.
fn hash_subset(left: &[(Value, Value)], right: &[(Value, Value)]) -> bool {
    left.iter().all(|(key, value)| {
        right
            .iter()
            .any(|(other_key, other_value)| other_key == key && value.ruby_equals(other_value))
    })
}

/// Whether a hash answers `name` by walking its pairs as an array (#105).
/// With a block, every Enumerable walk but the ones a hash owns (`each`
/// yields two values; `select` and kin answer a hash) or Ruby's Hash lacks
/// (`index` and its kin, `each_slice`'s self-answer). Without one, the
/// handful of Enumerable answers Ruby gives over the pairs.
fn hash_walks_as_pairs(name: &str, with_block: bool) -> bool {
    if with_block {
        return !matches!(
            name,
            "each"
                | "each_pair"
                | "each_key"
                | "each_value"
                | "each_slice"
                | "each_index"
                | "select"
                | "filter"
                | "reject"
                | "to_h"
                | "transform_keys"
                | "transform_values"
                | "index"
                | "rindex"
                | "rfind"
                | "bsearch"
                | "bsearch_index"
                | "combination"
                | "permutation"
                | "repeated_combination"
                | "repeated_permutation"
                | "product"
        );
    }
    matches!(
        name,
        "count"
            | "cycle"
            | "sum"
            | "first"
            | "sort"
            | "min"
            | "max"
            | "minmax"
            | "take"
            | "drop"
            | "zip"
            | "tally"
            | "uniq"
    )
}

/// `Integer.sqrt` (ADR 0058): the integer square root, exact to the 64-bit
/// edge, where a float's root would round past 2^53. A negative radicand
/// refuses in Ruby's words.
/// `Hash[...]` (ADR 0058, amended, #218), Ruby's `rb_hash_s_create`: no
/// members is `{}`; one hash is a copy; one array is its pairs, a
/// one-element pair taking nil; otherwise keys and values alternate. A
/// repeated key keeps its first position and its last value, as a
/// literal's does. The refusals are Ruby's words.
fn hash_from_brackets(arguments: Vec<Value>) -> Value {
    let mut pairs: Vec<(Value, Value)> = Vec::new();
    let mut insert =
        |key: Value, value: Value| match pairs.iter_mut().find(|(existing, _)| *existing == key) {
            Some(pair) => pair.1 = value,
            None => pairs.push((key, value)),
        };
    match arguments.as_slice() {
        [Value::Hash(existing)] => return Value::hash(existing.as_ref().clone()),
        [Value::Array(elements)] => {
            for (index, element) in elements.iter().enumerate() {
                let Value::Array(pair) = element else {
                    panic!(
                        "wrong element type {} at {index} (expected array)",
                        element.type_name()
                    );
                };
                match pair.as_slice() {
                    [key] => insert(key.clone(), Value::Nil),
                    [key, value] => insert(key.clone(), value.clone()),
                    other => panic!("invalid number of elements ({} for 1..2)", other.len()),
                }
            }
        }
        _ if arguments.len() % 2 == 1 => panic!("odd number of arguments for Hash"),
        _ => {
            for pair in arguments.chunks(2) {
                insert(pair[0].clone(), pair[1].clone());
            }
        }
    }
    Value::hash(pairs)
}

/// `Range.new(first, last)` and `Range.new(first, last, true)` (#111, ADR
/// 0058): the literal's two spellings as a function. Either end may be
/// nil, as the literal's may; the third argument is a Boolean, true
/// leaving the end out. The ends are any two values `<=>` orders (ADR
/// 0081), checked as the literal's are.
fn range_new(arguments: &[Value]) -> Value {
    let (first, last, exclusive) = match arguments {
        [first, last] => (first, last, false),
        [first, last, Value::Boolean(exclusive)] => (first, last, *exclusive),
        [_, _, other] => panic!(
            "Range.new takes true or false for exclusive, got {}",
            other.shown()
        ),
        _ => {
            refusal("arity");
            panic!("Range.new takes 2 or 3 arguments, got {}", arguments.len())
        }
    };
    let end_of = |value: &Value| match value {
        Value::Nil => None,
        other => Some(other.clone()),
    };
    build_range(end_of(first), end_of(last), exclusive)
}

/// Ruby's shift (ADR 0003): left by a positive count, right by a negative
/// one, arithmetic either way, so a negative number keeps its sign and a
/// right shift past every bit answers 0 or -1. Integers are 64-bit here
/// (#156), so a left shift past that refuses rather than wrapping.
fn shifted(number: i64, count: i64) -> i64 {
    if count >= 0 {
        if number == 0 {
            return 0;
        }
        if count >= 64 {
            panic!(
                "shift_left by {count} overflows a 64-bit integer — integers are 64-bit here (#156)"
            );
        }
        let wide = i128::from(number) << count;
        i64::try_from(wide).unwrap_or_else(|_| {
            panic!(
                "shift_left by {count} overflows a 64-bit integer — integers are 64-bit here (#156)"
            )
        })
    } else if count <= -64 {
        if number < 0 { -1 } else { 0 }
    } else {
        number >> -count
    }
}

/// The refusal for indexing a struct (ADR 0062): a field is read by its
/// bare name, and a name decided at runtime goes through `to_h`.
fn struct_lookup_sentence(struct_name: &str, key: &Value) -> String {
    match key {
        Value::Symbol(field) | Value::String(field) => format!(
            "a {struct_name} is read by its field names, not indexed — write '.{field}', or 'to_h[name]' for a name decided at runtime"
        ),
        Value::Integer(_) => format!(
            "a {struct_name} is read by its field names, not by position — write the field, or 'to_a[{}]'",
            key.shown()
        ),
        other => format!(
            "a {struct_name} is read by its field names, not indexed with {}",
            other.shown()
        ),
    }
}

/// Ruby's `Integer#[]`: the bit at a position, two's complement, so a
/// position past the top answers the sign bit; a negative position is 0.
fn bit_at(number: i64, position: i64) -> i64 {
    if position < 0 {
        return 0;
    }
    if position >= 64 {
        return if number < 0 { 1 } else { 0 };
    }
    (number >> position) & 1
}

/// `Random.new(seed)` (ADR 0065): a generator seeded as Ruby seeds one — a
/// float seed truncated, no seed drawn from entropy.
fn random_new(arguments: &[Value]) -> Value {
    let seed = match arguments {
        [] => crate::random::entropy_seed(),
        [Value::Integer(seed)] => *seed,
        [Value::Float(seed)] => seed.trunc() as i64,
        [other] => panic!("Random.new takes an integer seed, got {}", other.shown()),
        _ => panic!("Random.new takes 0 or 1 argument, got {}", arguments.len()),
    };
    Value::Random(std::rc::Rc::new(std::cell::RefCell::new(
        crate::random::Mt::new(seed),
    )))
}

/// `rand(bound)` by Ruby's two rules (ADR 0065). A generator's own
/// `rand` is restrictive: a bound of 0 or below refuses in Ruby's words. The
/// bare `rand` is Kernel's: a float bound is truncated to an integer, 0
/// falls back to a float in [0, 1), and a negative bound counts as its
/// magnitude. A range draws an integer within it.
fn random_rand(generator: &mut crate::random::Mt, bound: &Value, restrictive: bool) -> Value {
    match bound {
        Value::Range { .. } => {
            let (start, end, exclusive) = range_ends(bound);
            let (Some(start), Some(end)) = (start, end) else {
                panic!("invalid argument - {}", bound.shown());
            };
            match (start, end) {
                (Value::Integer(start), Value::Integer(end)) => {
                    let last = if exclusive { end - 1 } else { *end };
                    if last < *start {
                        panic!("invalid argument - {}", bound.shown());
                    }
                    let span = (last - start) as u64;
                    Value::Integer(start + generator.limited(span) as i64)
                }
                // A float at either end draws a float (ADR 0081), CRuby's
                // way: `start + r * (end - start)`, `r` the inclusive
                // 53-bit draw for `..` and the exclusive one for `...`; a
                // span of nothing draws nothing.
                (Value::Integer(_) | Value::Float(_), Value::Integer(_) | Value::Float(_)) => {
                    let low = as_float(start);
                    let span = as_float(end) - low;
                    if span < 0.0 || (span == 0.0 && exclusive) {
                        panic!("invalid argument - {}", bound.shown());
                    }
                    if span == 0.0 {
                        return Value::Float(low);
                    }
                    let drawn = if exclusive {
                        generator.real()
                    } else {
                        generator.real_inclusive()
                    };
                    Value::Float(low + drawn * span)
                }
                _ => panic!("invalid argument - {}", bound.shown()),
            }
        }
        Value::Float(limit) if restrictive => {
            if *limit < 0.0 {
                panic!("invalid argument - {}", bound.shown());
            }
            if *limit == 0.0 {
                panic!("invalid argument - {}", bound.shown());
            }
            Value::Float(limit * generator.real())
        }
        Value::Float(limit) => random_rand(generator, &Value::Integer(limit.trunc() as i64), false),
        Value::Integer(limit) => {
            let limit = if restrictive {
                if *limit <= 0 {
                    panic!("invalid argument - {limit}");
                }
                *limit
            } else {
                if *limit == 0 {
                    return Value::Float(generator.real());
                }
                limit.abs()
            };
            Value::Integer(generator.limited(limit as u64 - 1) as i64)
        }
        other => panic!(
            "rand takes a count, a float, or a range, got {}",
            other.shown()
        ),
    }
}

/// `Hash.new` (ADR 0063): the empty hash, as a type function for migrating
/// code (ADR 0058). A default value or block refuses naming the or-guard —
/// a hash has no default here; a lookup answers a maybe.
fn hash_new(arguments: &[Value], with_block: bool) -> Value {
    if with_block {
        panic!(
            "'Hash.new {{ }}' gives a hash a default, which Portland does not have — a lookup answers a maybe; write 'hash[key] or fallback'"
        );
    }
    match arguments {
        [] => Value::hash(Vec::new()),
        [default] => panic!(
            "'Hash.new({})' gives a hash a default, which Portland does not have — a lookup answers a maybe; write 'hash[key] or {}'",
            default.shown(),
            default.shown()
        ),
        _ => panic!("Hash.new takes no arguments, got {}", arguments.len()),
    }
}

/// `System.read_file` (ADR 0068): one whole file as a string, or a failure
/// (ADR 0027) naming the path and the OS's reason. One crossing — open, read
/// to the end, close — the coarse floor ADR 0064 drew.
fn read_file_value(path: &str) -> Value {
    match std::fs::read_to_string(path) {
        Ok(content) => Value::String(content),
        Err(error) => Value::Failure(Box::new(Value::String(format!(
            "System.read_file {path:?}: {error}"
        )))),
    }
}

/// `System.write_file` (ADR 0068): the whole file replaced with `content`,
/// answering the bytes written as Ruby's `File.write` does — so the call has
/// a value on both branches and `or panic` reads the same as a read's — or a
/// failure naming the path and the OS's reason. One crossing: open, write,
/// close.
fn write_file_value(path: &str, content: &str) -> Value {
    match std::fs::write(path, content) {
        Ok(()) => Value::Integer(content.len() as i64),
        Err(error) => Value::Failure(Box::new(Value::String(format!(
            "System.write_file {path:?}: {error}"
        )))),
    }
}

/// `System.write_standard_error` (ADR 0068): the text as given to fd 2,
/// answering the bytes written — `warn` and a logger's default output are
/// this crossing with a newline.
fn write_standard_error(text: &str) -> Value {
    use std::io::Write;
    match std::io::stderr().write_all(text.as_bytes()) {
        Ok(()) => Value::Integer(text.len() as i64),
        Err(error) => Value::Failure(Box::new(Value::String(format!(
            "System.write_standard_error: {error}"
        )))),
    }
}

/// The two clocks (ADR 0068), each one `clock_gettime(2)` call answering
/// whole nanoseconds: `System.wall_clock_time` is `CLOCK_REALTIME`, since
/// the Unix epoch, what `Time.now` is spelled over; `System.monotonic_time`
/// is `CLOCK_MONOTONIC`, from an arbitrary start that never goes backwards,
/// what a benchmark subtracts. 64 bits of nanoseconds reach the year 2262.
fn clock_nanoseconds(clock: libc::clockid_t) -> i64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid, writable timespec for the call's duration,
    // and the clock ids used are the two Darwin defines.
    let status = unsafe { libc::clock_gettime(clock, &mut now) };
    assert_eq!(status, 0, "clock_gettime failed");
    now.tv_sec * 1_000_000_000 + now.tv_nsec
}

/// `System.entropy(byte_count)` (ADR 0068): bytes from the kernel's random
/// source via `getentropy(2)`, which hands out at most 256 per call, as an
/// array of integers 0–255, the shape a string's `bytes` answer too; a
/// bytes type is #183. What `SecureRandom` is spelled over, and the seed an
/// unseeded `Random` draws.
pub fn entropy_bytes(count: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; count];
    for chunk in bytes.chunks_mut(256) {
        // SAFETY: `chunk` is a valid, writable buffer of `chunk.len()` bytes,
        // and 256 is getentropy's documented ceiling per call.
        let status = unsafe { libc::getentropy(chunk.as_mut_ptr().cast(), chunk.len()) };
        assert_eq!(status, 0, "getentropy failed");
    }
    bytes
}

/// `System.append_file` (ADR 0068): `content` added at the file's end, the
/// file created if it was not there, answering the bytes written or a
/// failure naming the path — one crossing: open with `O_APPEND`, write,
/// close. What a logger writing to a file is spelled over, one call a line.
fn append_file_value(path: &str, content: &str) -> Value {
    use std::io::Write;
    let appended = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .and_then(|mut file| file.write_all(content.as_bytes()));
    match appended {
        Ok(()) => Value::Integer(content.len() as i64),
        Err(error) => Value::Failure(Box::new(Value::String(format!(
            "System.append_file {path:?}: {error}"
        )))),
    }
}

fn integer_sqrt(arguments: &[Value]) -> Value {
    let number = match arguments {
        [Value::Integer(number)] => *number,
        [other] => panic!("Integer.sqrt takes an Integer, got {}", other.shown()),
        _ => panic!("Integer.sqrt takes 1 argument, got {}", arguments.len()),
    };
    if number < 0 {
        panic!("Numerical argument is out of domain - \"isqrt\"");
    }
    let radicand = number as i128;
    let mut root = (number as f64).sqrt() as i128;
    while root * root > radicand {
        root -= 1;
    }
    while (root + 1) * (root + 1) <= radicand {
        root += 1;
    }
    Value::Integer(root as i64)
}

/// Ruby's spread (ADR 0057): a block of two or more parameters handed
/// exactly one array binds them from its elements, extra ones dropped. An
/// array too short refuses where Ruby would fill the rest with nil.
fn spread_for_block(parameters: &[String], arguments: Vec<Value>) -> Vec<Value> {
    if parameters.len() < 2 || arguments.len() != 1 {
        return arguments;
    }
    let Value::Array(elements) = &arguments[0] else {
        return arguments;
    };
    if elements.len() < parameters.len() {
        let word = if elements.len() == 1 {
            "element"
        } else {
            "elements"
        };
        panic!(
            "block expects {} arguments — {} has {} {word} to spread",
            parameters.len(),
            arguments[0].shown(),
            elements.len()
        );
    }
    elements.iter().take(parameters.len()).cloned().collect()
}

/// What `strip`, `lstrip`, and `rstrip` take off an end: Ruby's rule, one
/// copy with the runtime's (#581).
fn strippable(character: char) -> bool {
    portland_ruby_rules::strippable(character)
}

/// An enum named where a pattern goes (#698): its cases are values with
/// no enum name about them at run time, so the arm could never match.
fn enum_pattern_sentence(name: &str) -> String {
    format!(
        "'in {name}' names an enum, and its cases carry no type at run time, so the arm would never match — name the cases, as in :first | :second"
    )
}

/// A trait named where a pattern goes (#300): no value is of a trait's
/// type, so the arm could never match.
fn trait_pattern_sentence(name: &str) -> String {
    format!(
        "'in {name}' names a trait, and no value is of a trait's type, so the arm would never match — name the structs that include {name}"
    )
}

/// The pieces `lines` and `each_line` cut a string into, given a separator
/// or `chomp:` (#313): each ends with the separator — a line feed by
/// default — unless `chomp:` takes it off, a carriage return before a line
/// feed going with it. Ruby's paragraph mode, an empty separator, is
/// unbuilt and refuses by name.
fn separated_lines(
    text: &str,
    name: &str,
    arguments: &[Value],
    keyword_arguments: &[(String, Value)],
) -> Vec<String> {
    let separator = match arguments {
        [] => None,
        [Value::String(separator)] => Some(separator.as_str()),
        [other] => panic!(
            "'{name}' takes a String for its separator, got {}",
            other.shown()
        ),
        _ => {
            refusal("arity");
            panic!("'{name}' takes 0 to 1 arguments, got {}", arguments.len())
        }
    };
    let mut chomp = false;
    for (label, value) in keyword_arguments {
        match (label.as_str(), value) {
            ("chomp", Value::Boolean(flag)) => chomp = *flag,
            ("chomp", other) => panic!(
                "'{name}' takes true or false for chomp:, got {}",
                other.shown()
            ),
            (other, _) => panic!("'{name}' does not take {other}: — chomp: is its one keyword"),
        }
    }
    if separator == Some("") {
        panic!(
            "'{name}' with an empty separator is Ruby's paragraph mode, which is unbuilt — split on the blank lines: split(/\\n{{2,}}/)"
        );
    }
    let pieces: Vec<&str> = match separator {
        Some(separator) => text.split_inclusive(separator).collect(),
        None => text.split_inclusive('\n').collect(),
    };
    pieces
        .into_iter()
        .map(|piece| {
            if !chomp {
                return piece.to_string();
            }
            match separator {
                Some(separator) => piece.strip_suffix(separator).unwrap_or(piece).to_string(),
                None => {
                    let line = piece.strip_suffix('\n').unwrap_or(piece);
                    line.strip_suffix('\r').unwrap_or(line).to_string()
                }
            }
        })
        .collect()
}

/// `sum`, Ruby's `rb_ary_sum` step for step (#104): integers add exactly
/// while they last; from the first float — or a float init — the rest go
/// through Kahan–Babuska compensated summation, so `[0.1, 0.2, 0.3].sum` is
/// 0.6 as Ruby's is, not the running total's 0.6000000000000001; and
/// anything else, or an init that is not a number, adds through `+`.
fn ruby_sum(addends: &[Value], initial: Value) -> Value {
    if addends.is_empty() {
        return initial;
    }
    // A rational or complex anywhere sums exactly through `+` (ADR 0085),
    // as Ruby's does — the float compensation below is for floats alone.
    let tower = |value: &Value| matches!(value, Value::Rational { .. } | Value::Complex { .. });
    if tower(&initial) || addends.iter().any(tower) {
        return added_through_plus(initial, addends);
    }
    let float_initial = match initial {
        Value::Float(number) => Some(number),
        _ => None,
    };
    let mut exact = match (&initial, float_initial) {
        (_, Some(_)) => 0,
        (Value::Integer(number), None) => *number,
        _ => return added_through_plus(initial, addends),
    };
    let mut position = 0;
    while let Some(Value::Integer(addend)) = addends.get(position) {
        exact = match exact.checked_add(*addend) {
            Some(total) => total,
            None => panic!("{exact} + {addend} overflows the 64-bit integers"),
        };
        position += 1;
    }
    if position == addends.len() {
        return match float_initial {
            Some(number) => Value::Float(number + exact as f64),
            None => Value::Integer(exact),
        };
    }
    let starts_float = float_initial.is_some() || matches!(addends[position], Value::Float(_));
    if !starts_float {
        return added_through_plus(Value::Integer(exact), &addends[position..]);
    }
    let (mut total, mut compensation) = (exact as f64, 0.0);
    if let Some(number) = float_initial {
        kahan_step(&mut total, &mut compensation, number);
    }
    for (offset, addend) in addends[position..].iter().enumerate() {
        let number = match addend {
            Value::Float(number) => *number,
            Value::Integer(number) => *number as f64,
            // Ruby drops the compensation here, taking what it has so far.
            _ => return added_through_plus(Value::Float(total), &addends[position + offset..]),
        };
        kahan_step(&mut total, &mut compensation, number);
    }
    Value::Float(total + compensation)
}

/// One addend of Kahan–Babuska summation, NaN and the infinities as Ruby's
/// `rb_ary_sum` takes them.
fn kahan_step(total: &mut f64, compensation: &mut f64, addend: f64) {
    if total.is_nan() {
        return;
    }
    if addend.is_nan() {
        *total = addend;
        return;
    }
    if addend.is_infinite() {
        *total = if total.is_infinite() && addend.is_sign_negative() != total.is_sign_negative() {
            f64::NAN
        } else {
            addend
        };
        return;
    }
    if total.is_infinite() {
        return;
    }
    let next = *total + addend;
    if total.abs() >= addend.abs() {
        *compensation += (*total - next) + addend;
    } else {
        *compensation += (addend - next) + *total;
    }
    *total = next;
}

/// `sum`'s last resort, Ruby's too: each addend through `+`.
fn added_through_plus(initial: Value, addends: &[Value]) -> Value {
    addends.iter().fold(initial, |total, addend| {
        apply_binary(total, &BinaryOperator::Add, addend.clone())
    })
}

/// One step of `dig` (#104): `[]` on an array by position or a hash by
/// key, a maybe either way; anything else refuses in Ruby's words.
fn dig_step(container: &Value, key: &Value) -> Value {
    match container {
        Value::Array(_) if matches!(key, Value::Integer(_)) => index_read(container, key),
        Value::Hash(pairs) => pairs
            .iter()
            .find(|(existing, _)| existing == key)
            .map_or(Value::Nil, |(_, value)| Value::present(value.clone())),
        Value::Some(inner) => dig_step(inner, key),
        other => panic!("{} does not have #dig method", other.type_name()),
    }
}

/// An array's pairs as a hash, as `to_h` builds one (#104): each element
/// a two-element array, a later key replacing an earlier one's value.
fn array_pairs_to_hash(pairs: impl Iterator<Item = Value>) -> Value {
    let mut hash: Vec<(Value, Value)> = Vec::new();
    for (position, pair) in pairs.enumerate() {
        let Value::Array(pair) = pair else {
            panic!(
                "wrong element type {} at {position} (expected array)",
                pair.type_name()
            );
        };
        if pair.len() != 2 {
            panic!(
                "wrong array length at {position} (expected 2, was {})",
                pair.len()
            );
        }
        let (key, value) = (pair[0].clone(), pair[1].clone());
        match hash.iter_mut().find(|(existing, _)| *existing == key) {
            Some(entry) => entry.1 = value,
            None => hash.push((key, value)),
        }
    }
    Value::hash(hash)
}

/// The arrays a set method was handed, refusing anything else (#104).
fn arrays_of<'a>(values: &'a [Value], name: &str) -> Vec<&'a std::rc::Rc<Vec<Value>>> {
    values
        .iter()
        .map(|value| match value {
            Value::Array(elements) => elements,
            other => panic!("{name} takes arrays, got {}", other.shown()),
        })
        .collect()
}

/// `rotate` (#104): the array turned `count` places, wrapping either way.
fn rotated(elements: &[Value], count: i64) -> Value {
    if elements.is_empty() {
        return Value::array(Vec::new());
    }
    let turn = count.rem_euclid(elements.len() as i64) as usize;
    let mut turned = elements[turn..].to_vec();
    turned.extend_from_slice(&elements[..turn]);
    Value::array(turned)
}

/// The refusal for `receiver[first, second]` on anything but a match or a
/// string (ADR 0091, #314): an array is pointed at `slice`, which takes
/// the same two values.
fn two_value_index_sentence(receiver: &Value, arguments: &[Value]) -> String {
    let type_name = receiver.type_name();
    let article = Value::article_for(&type_name);
    match receiver {
        Value::Array(_) | Value::String(_) => format!(
            "{article} {type_name} takes one index between brackets — with two, write slice({}, {})",
            arguments[0].shown(),
            arguments[1].shown()
        ),
        _ => format!("{article} {type_name} takes one index between brackets, got 2"),
    }
}

/// `slice(start, length)`: the run of `length` elements from `start`. A
/// negative start counts from the end, as Ruby's does; a start past either
/// end answers no elements, never nil (ADR 0019).
pub(crate) fn run_from(elements: &[Value], start: i64, length: i64) -> Vec<Value> {
    let length = usize::try_from(length)
        .unwrap_or_else(|_| panic!("slice length must not be negative, got {length}"));
    let start = if start < 0 {
        start + elements.len() as i64
    } else {
        start
    };
    match usize::try_from(start) {
        Ok(start) => elements.iter().skip(start).take(length).cloned().collect(),
        Err(_) => Vec::new(),
    }
}

/// One `values_at` argument (#104), Ruby's `rb_range_component_beg_len`
/// with its end unclamped: an integer picks one element, nil past either
/// end; a range picks its run, padding with nil past the end. A range
/// starting before the array refuses in Ruby's words.
pub(crate) fn values_at_position(elements: &[Value], position: &Value, picked: &mut Vec<Value>) {
    let length = elements.len() as i64;
    let element_at = |index: i64| {
        if (0..length).contains(&index) {
            elements[index as usize].clone()
        } else {
            Value::Nil
        }
    };
    match position {
        Value::Integer(index) => {
            let index = if *index < 0 { index + length } else { *index };
            picked.push(element_at(index));
        }
        Value::Range { .. } => {
            let Some((start, end, exclusive)) = integer_ends(position) else {
                panic!(
                    "values_at takes positions or ranges of integers, got {}",
                    position.shown()
                );
            };
            let mut from = start.unwrap_or(0);
            if from < 0 {
                from += length;
                if from < 0 {
                    panic!("{} out of range", position.shown());
                }
            }
            let mut to = end.unwrap_or(length);
            if to < 0 {
                to += length;
            }
            if !exclusive && end.is_some() {
                to += 1;
            }
            for index in from..to.max(from) {
                picked.push(element_at(index));
            }
        }
        other => panic!("values_at takes positions or ranges, got {}", other.shown()),
    }
}

/// `digits` (#107): place values, least significant first, in any radix
/// from 2 up, refusing in Ruby's words where it raises — a radix below 2,
/// and a negative self, which has no digits in Ruby's sense.
fn integer_digits(number: i64, radix: i64) -> Value {
    if radix < 0 {
        panic!("negative radix");
    }
    if radix < 2 {
        panic!("invalid radix {radix}");
    }
    if number < 0 {
        panic!("out of domain");
    }
    let mut remaining = number;
    let mut places = vec![Value::Integer(remaining % radix)];
    remaining /= radix;
    while remaining > 0 {
        places.push(Value::Integer(remaining % radix));
        remaining /= radix;
    }
    Value::array(places)
}

/// What a rule the seed shares with the runtime answered (#581), or the
/// refusal it answered with, made here as the seed makes every refusal.
fn refused<Answer>(answered: Result<Answer, String>) -> Answer {
    answered.unwrap_or_else(|sentence| panic!("{sentence}"))
}

/// `gcd`, by the rule the runtime shares.
fn integer_gcd(number: i64, other: i64) -> Value {
    Value::Integer(refused(portland_ruby_rules::gcd(number, other)))
}

/// `lcm` (#107): a magnitude, zero beside a zero, refused past the edge.
fn integer_lcm(number: i64, other: i64) -> Value {
    if number == 0 || other == 0 {
        return Value::Integer(0);
    }
    let divisor = portland_ruby_rules::magnitude_gcd(number, other) as u128;
    let multiple = number.unsigned_abs() as u128 / divisor * other.unsigned_abs() as u128;
    match i64::try_from(multiple) {
        Ok(multiple) => Value::Integer(multiple),
        Err(_) => panic!("{number}.lcm({other}) overflows the 64-bit integers"),
    }
}

/// Where `upto` or `downto` stops (#107): an Integer endpoint is itself; a
/// Float walks to its floor going up and its ceiling going down, as Ruby's
/// does, and one with no integer — NaN, an infinity — refuses, since an
/// infinite walk waits on a real pull (ADR 0055).
fn walk_endpoint(endpoint: &Value, name: &str) -> i64 {
    let rounded = match (endpoint, name) {
        (Value::Integer(number), _) => return *number,
        (Value::Float(number), "upto") => float_to_integer(*number, number.floor(), name),
        (Value::Float(number), _) => float_to_integer(*number, number.ceil(), name),
        (other, _) => panic!("{name} needs a number to walk to, got {}", other.shown()),
    };
    let Value::Integer(number) = rounded else {
        unreachable!()
    };
    number
}

/// The integers `upto` or `downto` walks, in order (#107).
fn walk(from: i64, endpoint: &Value, name: &str) -> Vec<i64> {
    let to = walk_endpoint(endpoint, name);
    if name == "upto" {
        (from..=to).collect()
    } else {
        (to..=from).rev().collect()
    }
}

/// Refuses a zero divisor in Ruby's words, ZeroDivisionError's message,
/// before the host's own panic can speak.
fn refuse_zero_divisor(right: i64) {
    if right == 0 {
        panic!("divided by 0");
    }
}

fn floored_divide(left: i64, right: i64) -> i64 {
    refuse_zero_divisor(right);
    // The one quotient past the edge: the smallest integer over -1, a
    // bignum in Ruby.
    let Some(quotient) = left.checked_div(right) else {
        panic!("{left} / {right} overflows the 64-bit integers");
    };
    if left % right != 0 && (left < 0) != (right < 0) {
        quotient - 1
    } else {
        quotient
    }
}

/// Modulo whose result takes the sign of the divisor — Ruby's rule
/// (ADR 0018): `-7 % 2` is `1`, and `7 % -2` is `-1`.
fn floored_modulo(left: i64, right: i64) -> i64 {
    refuse_zero_divisor(right);
    // The smallest integer over -1 divides evenly, though its quotient
    // is past the edge.
    let remainder = left.checked_rem(right).unwrap_or(0);
    if remainder != 0 && (remainder < 0) != (right < 0) {
        remainder + right
    } else {
        remainder
    }
}

/// The read half of `[]` — shared by Index and SlotCompound so the compound
/// family cannot drift from plain indexing.
fn index_read(receiver: &Value, index: &Value) -> Value {
    match (receiver, index) {
        // `text[/pattern/]` is the match's text or nil, and `found[1]`,
        // `found[:name]` a match's group (ADR 0086).
        (Value::String(_), Value::Regex(_)) | (Value::MatchData(_), _) => {
            crate::regexp::method(receiver, "[]", std::slice::from_ref(index))
                .expect("the regex module answers [] for these")
        }
        (Value::Array(elements), Value::Integer(index)) => {
            // Partial operations return maybes (ADR 0010): negative
            // indices stay Ruby-style, out of range is nil.
            let length = elements.len() as i64;
            let position = if *index < 0 { length + index } else { *index };
            if position < 0 || position >= length {
                return Value::Nil;
            }
            Value::present(elements[position as usize].clone())
        }
        // `text["needle"]` is the needle where the string holds it, nil
        // where it does not (#314).
        (Value::String(text), Value::String(needle)) => {
            if text.contains(needle.as_str()) {
                Value::present(Value::String(needle.clone()))
            } else {
                Value::Nil
            }
        }
        (Value::String(text), Value::Integer(index)) => {
            // Indexing a string yields a one-character string.
            let length = text.chars().count() as i64;
            let position = if *index < 0 { length + index } else { *index };
            if position < 0 || position >= length {
                return Value::Nil;
            }
            let character = text.chars().nth(position as usize).unwrap();
            Value::String(character.to_string())
        }
        // A slice is always a collection, never a maybe (ADR 0019 §2): the
        // start clamps the way Ruby already clamps the end, so out of range
        // is empty, not nil.
        (Value::Array(elements), Value::Range { .. }) => {
            let (from, to) = slice_bounds(index, elements.len());
            Value::array(elements[from..to].to_vec())
        }
        (Value::String(text), Value::Range { .. }) => {
            let graphemes: Vec<&str> = text.graphemes(true).collect();
            let (from, to) = slice_bounds(index, graphemes.len());
            Value::String(graphemes[from..to].concat())
        }
        (Value::Hash(pairs), key) => pairs
            .iter()
            .find(|(existing, _)| existing == key)
            .map_or(Value::Nil, |(_, value)| Value::present(value.clone())),
        // A symbol indexes its name, answering text (#112).
        (Value::Symbol(text), Value::Integer(_) | Value::Range { .. }) => {
            index_read(&Value::String(text.clone()), index)
        }
        // An integer indexes its bits (ADR 0003, #157), as Ruby's does.
        (Value::Integer(number), Value::Integer(position)) => {
            Value::Integer(bit_at(*number, *position))
        }
        // A struct's fields are names only (ADR 0062): read by the bare
        // name, never by a runtime name or a position.
        (Value::Struct { name, .. }, key) => panic!("{}", struct_lookup_sentence(name, key)),
        _ => panic!("cannot index {receiver:?} with {index:?}"),
    }
}

/// The application half of a binary operator — shared by Binary and
/// SlotCompound so `h[k] += v` cannot drift from `h[k] + v`.
/// Ruby's shape for `<=>` (ADR 0054): -1, 0, or 1.
/// A double as a key that orders like the double (Ruby's bsearch trick):
/// the bit pattern for a non-negative double, its negation for a negative
/// one, so the keys run from the most negative to the most positive.
fn ordered_float_key(number: f64) -> i64 {
    let bits = number.to_bits() as i64;
    if bits < 0 { -(bits & i64::MAX) } else { bits }
}

fn float_from_ordered_key(key: i64) -> f64 {
    if key < 0 {
        f64::from_bits(((-key) as u64) | (1u64 << 63))
    } else {
        f64::from_bits(key as u64)
    }
}

fn ordering_value(ordering: std::cmp::Ordering) -> i64 {
    match ordering {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// `<=>` and the four orderings — what a struct's own `<=>` answers for.
fn ordering_operator(operator: BinaryOperator) -> bool {
    matches!(
        operator,
        BinaryOperator::Spaceship
            | BinaryOperator::Less
            | BinaryOperator::LessOrEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterOrEqual
    )
}

/// What `<=>` orders: numbers, strings, and structs (by their own `<=>`).
fn orderable(value: &Value) -> bool {
    matches!(
        value,
        Value::Integer(_)
            | Value::Float(_)
            | Value::Rational { .. }
            | Value::String(_)
            | Value::Struct { .. }
    )
}

/// An integer operation's answer, or its refusal past the 64-bit integers,
/// where Ruby reaches for a bignum and Portland has none — never the host's
/// wrap, which a release build does silently. `written` names the operation
/// the way the refusal quotes it.
fn checked_integer(answer: Option<i64>, written: impl FnOnce() -> String) -> Value {
    match answer {
        Some(answer) => Value::Integer(answer),
        None => panic!("{} overflows the 64-bit integers", written()),
    }
}

fn apply_binary(left: Value, operator: &BinaryOperator, right: Value) -> Value {
    // The tower (ADR 0085): a rational or complex on either side, an
    // integer to a negative power, a negative base to a fractional power.
    if let Some(answer) = crate::tower::binary(&left, *operator, &right) {
        return answer;
    }
    match (left, operator, right) {
        (Value::Integer(left), BinaryOperator::Add, Value::Integer(right)) => {
            checked_integer(left.checked_add(right), || format!("{left} + {right}"))
        }
        (Value::Integer(left), BinaryOperator::Divide, Value::Integer(right)) => {
            Value::Integer(floored_divide(left, right))
        }
        (Value::Integer(left), BinaryOperator::Modulo, Value::Integer(right)) => {
            Value::Integer(floored_modulo(left, right))
        }
        (Value::Integer(left), BinaryOperator::Multiply, Value::Integer(right)) => {
            checked_integer(left.checked_mul(right), || format!("{left} * {right}"))
        }
        (Value::Integer(left), BinaryOperator::Power, Value::Integer(right)) => {
            integer_power(left, right)
        }
        (Value::Integer(left), BinaryOperator::Subtract, Value::Integer(right)) => {
            checked_integer(left.checked_sub(right), || format!("{left} - {right}"))
        }
        // Mixed arithmetic promotes to float, Ruby's rule
        // (ADR 0018). `/` is real division once a float is
        // involved — only integer `/` integer floors. Equality
        // compares across the two numeric types, so `1.0 == 1`.
        (ref left_value, _, ref right_value)
            if matches!(
                (left_value, right_value),
                (Value::Float(_), Value::Float(_))
                    | (Value::Float(_), Value::Integer(_))
                    | (Value::Integer(_), Value::Float(_))
            ) =>
        {
            let (left, right) = (as_float(left_value), as_float(right_value));
            match operator {
                BinaryOperator::Add => Value::Float(left + right),
                BinaryOperator::Divide => Value::Float(left / right),
                BinaryOperator::Modulo => Value::Float(float_modulo(left, right)),
                BinaryOperator::Multiply => Value::Float(left * right),
                BinaryOperator::Power => Value::Float(left.powf(right)),
                BinaryOperator::Subtract => Value::Float(left - right),
                BinaryOperator::Greater => Value::Boolean(left > right),
                BinaryOperator::GreaterOrEqual => Value::Boolean(left >= right),
                BinaryOperator::Less => Value::Boolean(left < right),
                BinaryOperator::LessOrEqual => Value::Boolean(left <= right),
                BinaryOperator::Equals => Value::Boolean(left == right),
                BinaryOperator::NotEquals => Value::Boolean(left != right),
                // `partial_cmp`, not `total_cmp`: the two zeros are equal
                // (Ruby's answer), and NaN has no order at all, so it
                // refuses where Ruby would answer nil.
                BinaryOperator::Spaceship => match left.partial_cmp(&right) {
                    Some(ordering) => Value::Integer(ordering_value(ordering)),
                    None => panic!(
                        "cannot apply '<=>' to {} and {}",
                        left_value.shown(),
                        right_value.shown()
                    ),
                },
            }
        }
        (Value::String(left), BinaryOperator::Add, Value::String(right)) => {
            Value::String(left + &right)
        }
        // Strings order by canonical text (ADR 0054), the four and `<=>`.
        (Value::String(left), BinaryOperator::Spaceship, Value::String(right)) => Value::Integer(
            ordering_value(crate::value::canonical_ordering(&left, &right)),
        ),
        // Hashes compare as sets of pairs (#105), Ruby's subset rule.
        (Value::Hash(left), BinaryOperator::LessOrEqual, Value::Hash(right)) => {
            Value::Boolean(hash_subset(&left, &right))
        }
        (Value::Hash(left), BinaryOperator::Less, Value::Hash(right)) => {
            Value::Boolean(left.len() < right.len() && hash_subset(&left, &right))
        }
        (Value::Hash(left), BinaryOperator::GreaterOrEqual, Value::Hash(right)) => {
            Value::Boolean(hash_subset(&right, &left))
        }
        (Value::Hash(left), BinaryOperator::Greater, Value::Hash(right)) => {
            Value::Boolean(right.len() < left.len() && hash_subset(&right, &left))
        }
        // Symbols order by their names, byte by byte, as Ruby's do (#105):
        // what lets an array of symbol-keyed pairs sort.
        (Value::Symbol(left), BinaryOperator::Spaceship, Value::Symbol(right)) => {
            Value::Integer(ordering_value(left.cmp(&right)))
        }
        (Value::Symbol(left), BinaryOperator::Less, Value::Symbol(right)) => {
            Value::Boolean(left < right)
        }
        (Value::Symbol(left), BinaryOperator::LessOrEqual, Value::Symbol(right)) => {
            Value::Boolean(left <= right)
        }
        (Value::Symbol(left), BinaryOperator::Greater, Value::Symbol(right)) => {
            Value::Boolean(left > right)
        }
        (Value::Symbol(left), BinaryOperator::GreaterOrEqual, Value::Symbol(right)) => {
            Value::Boolean(left >= right)
        }
        (Value::String(left), BinaryOperator::Less, Value::String(right)) => {
            Value::Boolean(crate::value::canonical_ordering(&left, &right).is_lt())
        }
        (Value::String(left), BinaryOperator::LessOrEqual, Value::String(right)) => {
            Value::Boolean(crate::value::canonical_ordering(&left, &right).is_le())
        }
        (Value::String(left), BinaryOperator::Greater, Value::String(right)) => {
            Value::Boolean(crate::value::canonical_ordering(&left, &right).is_gt())
        }
        (Value::String(left), BinaryOperator::GreaterOrEqual, Value::String(right)) => {
            Value::Boolean(crate::value::canonical_ordering(&left, &right).is_ge())
        }
        (Value::Integer(left), BinaryOperator::Spaceship, Value::Integer(right)) => {
            Value::Integer(ordering_value(left.cmp(&right)))
        }
        (Value::Array(left), BinaryOperator::Add, Value::Array(right)) => {
            let mut combined = left.as_ref().clone();
            combined.extend(right.iter().cloned());
            Value::array(combined)
        }
        // Every element the right side lacks, matched by `eql?` as Ruby's
        // are (#104).
        (Value::Array(left), BinaryOperator::Subtract, Value::Array(right)) => Value::array(
            left.iter()
                .filter(|element| !right.contains(element))
                .cloned()
                .collect(),
        ),
        // A negative count refuses in Ruby's words.
        (Value::String(text), BinaryOperator::Multiply, Value::Integer(count)) => {
            let count = usize::try_from(count).unwrap_or_else(|_| panic!("negative argument"));
            Value::String(text.repeat(count))
        }
        (Value::Array(elements), BinaryOperator::Multiply, Value::Integer(count)) => {
            let count = usize::try_from(count).unwrap_or_else(|_| panic!("negative argument"));
            let mut repeated = Vec::with_capacity(elements.len() * count);
            for _ in 0..count {
                repeated.extend(elements.iter().cloned());
            }
            Value::array(repeated)
        }
        (Value::Integer(left), BinaryOperator::Greater, Value::Integer(right)) => {
            Value::Boolean(left > right)
        }
        (Value::Integer(left), BinaryOperator::GreaterOrEqual, Value::Integer(right)) => {
            Value::Boolean(left >= right)
        }
        (Value::Integer(left), BinaryOperator::Less, Value::Integer(right)) => {
            Value::Boolean(left < right)
        }
        (Value::Integer(left), BinaryOperator::LessOrEqual, Value::Integer(right)) => {
            Value::Boolean(left <= right)
        }
        // Equality is defined for every value pair; mixed types are just
        // unequal. It is Ruby's `==`, which asks `==` of what a collection
        // holds — not the `eql?` a hash key matches by.
        (left, BinaryOperator::Equals, right) => Value::Boolean(left.ruby_equals(&right)),
        (left, BinaryOperator::NotEquals, right) => Value::Boolean(!left.ruby_equals(&right)),
        // `%` stays arithmetic (ADR 0067): Ruby's formatting operator names
        // the function that does the same job here.
        (Value::String(_), BinaryOperator::Modulo, _) => {
            panic!("'%' on a string is formatting, which is spelled 'format(\"%d\", x)' here")
        }
        (left, operator, right) => {
            panic!(
                "cannot apply '{}' to {} and {}",
                operator.glyph(),
                left.shown(),
                right.shown()
            )
        }
    }
}

#[derive(Clone)]
struct Method {
    body: Vec<Statement>,
    /// The namespace this method was written in (ADR 0021). Bare names in
    /// its body resolve outward from here.
    home: Vec<String>,
    keyword_parameters: Vec<Parameter>,
    parameters: Vec<Parameter>,
}

/// A `return`, `break`, or `next` in flight, unwinding to whatever handles it.
enum Pending {
    /// A `break` leaves the loop or the block it is written in. Written in
    /// a block, it belongs to the call that was handed the block (#166):
    /// the yield that ran the block aims it at the yielding method's frame,
    /// and that call answers nil (ADR 0012). Unaimed, it is a loop's.
    Break {
        target: Option<usize>,
    },
    Next,
    /// A `return` belongs to the method its block was written in (ADR 0025),
    /// so it carries the call depth of that frame and unwinds until it gets
    /// there — through any method that merely yielded to the block.
    Return {
        target: usize,
        value: Option<Value>,
    },
}

/// Deep enough for real programs, shallow enough to fail as a clean Portland
/// error before the Rust stack runs out (overflow hangs rather than crashes
/// on macOS 26).
const MAXIMUM_CALL_DEPTH: usize = 10_000;
const MAXIMUM_EXPRESSION_DEPTH: usize = 100_000;

pub struct Interpreter<W: std::io::Write = std::io::Stdout> {
    /// True while the core's own files run (ADR 0093): a `require_relative`
    /// then names a file in the binary, and a def is the core's to make.
    loading_core: bool,
    /// The defs the core made, by qualified name: as fixed as a builtin.
    core_names: std::collections::HashSet<String>,
    /// The methods the core gave a builtin type (ADR 0093): `class Array`
    /// in a core file is the builtin array, and what it defines there is
    /// what an array answers, ahead of the floor's own arms.
    core_types: HashMap<String, HashMap<String, std::rc::Rc<Method>>>,
    arguments: Vec<String>,
    call_depth: usize,
    /// The call depth a `return` executed right now would belong to: the
    /// current frame ordinarily, and the *writing* frame while a block runs
    /// (ADR 0025) — a block written inside another block keeps its writer's.
    home_depth: usize,
    /// The file currently executing; `require_relative` resolves against it.
    current_file: Option<std::path::PathBuf>,
    /// The program's entry file, whose `lib/` is on the load path (ADR
    /// 0077), and the `-I` directories as written.
    entry_file: Option<std::path::PathBuf>,
    /// Whether the file that is run has an `__END__` line (ADR 0092), and
    /// so whether `DATA` is the predefined constant holding its text.
    has_data: bool,
    load_path: Vec<String>,
    /// How many branch, loop, and block bodies deep the run is — zero at a
    /// file's top level and in a module body, where a require belongs.
    nesting: usize,
    expression_depth: usize,
    loaded: std::collections::HashSet<std::path::PathBuf>,
    methods: HashMap<String, std::rc::Rc<Method>>,
    /// The namespace currently being defined or executed (ADR 0021).
    module_path: Vec<String>,
    /// Constants (ADR 0053): SCREAMING_CASE names bound once at the top of
    /// a file, with a def's reach — read from inside every frame, and from
    /// every file that requires this one. A namespace's and a type's
    /// constants live here too under their qualified names (ADR 0021,
    /// #145), as do `Float`'s (#152), so no call copies them into its
    /// scope (#153).
    constants: HashMap<String, Value>,
    /// The REPL redefines on purpose; a program never does (ADR 0052).
    redefinable: bool,
    output: W,
    /// The open `System.capture_standard_output` and
    /// `System.capture_standard_error` blocks (#251), innermost last: a write
    /// to a stream lands in its innermost capture, or on the stream when
    /// there is none.
    standard_output_captures: Vec<String>,
    standard_error_captures: Vec<String>,
    pending: Option<Pending>,
    /// The receiver while a struct method runs: `(struct name, instance)`.
    self_receiver: Option<(String, Value)>,
    /// The block handed to the method currently running, reached by `yield`,
    /// together with the scope it was *written* in. A method body gets a
    /// fresh scope, so yielding into the method's own scope would hide the
    /// caller's locals — a block closes over where it was written, not where
    /// it is run. Saved and restored around each call, like `self_receiver`.
    ///
    /// Shared (`Rc<RefCell>`) rather than owned, because the same handed
    /// block is reachable from two places at once — the frame that received
    /// it, and the closure of any block written in that frame (#49) — and a
    /// `yield`'s scope write-back must land in the one canonical copy, or an
    /// accumulator stops accumulating the moment a yield delegates.
    current_block: Option<std::rc::Rc<std::cell::RefCell<HandedBlock>>>,
    /// What a gathering block has been yielded so far (#110).
    collected: Vec<Value>,
    /// The ambient generator (ADR 0065): what bare `rand`, `sample`, and
    /// `shuffle` draw from, seeded from entropy until `srand` reseeds it.
    random: crate::random::Mt,
    enums: HashMap<String, EnumInfo>,
    structs: HashMap<String, StructInfo>,
    /// Method bundles waiting to be included (ADR 0028).
    traits: HashMap<String, TraitInfo>,
    variables: HashMap<String, Binding>,
    /// While a defined `new` runs (ADR 0031), the qualified name of the
    /// struct whose raw constructor `fields(...)` builds. Cleared across
    /// every other call boundary — `fields` is legal only inside
    /// `def self.new`, not in anything it calls.
    fields_target: Option<String>,
    /// Set by the defined-`new` dispatch for exactly one `call`, which moves
    /// it into `fields_target` as it enters the body.
    pending_fields: Option<String>,
}

/// A trait: methods only, no state (ADR 0028). Merged into a struct's
/// method table at that struct's registration.
struct TraitInfo {
    methods: HashMap<String, std::rc::Rc<Method>>,
}

#[derive(Clone)]
struct StructInfo {
    /// `include Comparable` (ADR 0054): the four orderings, `between?`,
    /// and `clamp` derive from the struct's own `<=>`.
    comparable: bool,
    /// `include Enumerable` (#110): the walks and views derive from the
    /// struct's own `each`.
    enumerable: bool,
    fields: Vec<String>,
    methods: HashMap<String, std::rc::Rc<Method>>,
}

/// A closed vocabulary (ADR 0022): each case name with its payload labels.
///
/// Membership checking and exhaustiveness are *static* and belong to #9, so
/// the seed records the declaration and checks only what a value can answer
/// for itself — that a payload names the labels its case declared.
#[derive(Clone)]
struct EnumInfo {
    cases: Vec<(String, Vec<String>)>,
}

/// A named binding: immutable unless declared `mutable` (ADR 0001).
#[derive(Clone)]
struct Binding {
    mutable: bool,
    value: Value,
}

/// A block in flight: the block itself and its closure — the scope, frame
/// (ADR 0025), and handed block (#49) of the method that *wrote* it.
struct HandedBlock {
    block: Block,
    /// A block that only gathers what is yielded to it (#110): how an
    /// Enumerable struct's `each` is read into elements.
    collects: bool,
    home: usize,
    /// The method this block was handed to, for a refusal to name, and
    /// whether the language defines that method (#487): one written in the
    /// core, and not a program's own def or a struct's own method.
    method: String,
    language: bool,
    /// The writer's own handed block — what a `yield` inside this block
    /// reaches, the way Ruby's `yield` always means the lexically enclosing
    /// method's block.
    outer: Option<std::rc::Rc<std::cell::RefCell<HandedBlock>>>,
    scope: HashMap<String, Binding>,
}

impl Interpreter {
    pub fn new() -> Self {
        Self::with_output(std::io::stdout())
    }
}

impl<W: std::io::Write> Interpreter<W> {
    pub fn with_output(output: W) -> Self {
        let mut interpreter = Self::without_core(output);
        interpreter.load_core();
        interpreter
    }

    /// Portland's core (ADR 0093), run before any program: the entry file
    /// and whatever it requires, from the files baked into this binary.
    /// What they define is then as fixed as a builtin, and a program that
    /// defines one of the names is told so.
    fn load_core(&mut self) {
        self.loading_core = true;
        self.load_core_file(crate::core_source::ENTRY);
        self.loading_core = false;
        self.core_names = self.methods.keys().cloned().collect();
    }

    /// One core file, once, with the scope a required file gets.
    fn load_core_file(&mut self, name: &str) -> bool {
        let key = std::path::PathBuf::from(format!("core:{name}"));
        if self.loaded.contains(&key) {
            return false;
        }
        let source = crate::core_source::text_of(name)
            .unwrap_or_else(|| panic!("cannot load '{name}' — the core has no such file"));
        self.loaded.insert(key);
        let program = parser::parse(&crate::lexer::normalize_line_endings(source.to_string()));
        let mut scope = HashMap::default();
        std::mem::swap(&mut self.variables, &mut scope);
        self.run_body(&program.statements);
        std::mem::swap(&mut self.variables, &mut scope);
        true
    }

    fn without_core(output: W) -> Self {
        Self {
            loading_core: false,
            core_names: std::collections::HashSet::new(),
            core_types: HashMap::default(),
            arguments: Vec::new(),
            call_depth: 0,
            home_depth: 0,
            current_file: None,
            entry_file: None,
            has_data: false,
            load_path: Vec::new(),
            nesting: 0,
            loaded: std::collections::HashSet::new(),
            expression_depth: 0,
            methods: HashMap::default(),
            module_path: Vec::new(),
            constants: builtin_constants(),
            redefinable: false,
            output,
            standard_output_captures: Vec::new(),
            standard_error_captures: Vec::new(),
            pending: None,
            self_receiver: None,
            current_block: None,
            collected: Vec::new(),
            random: crate::random::Mt::new(crate::random::entropy_seed()),
            enums: HashMap::default(),
            structs: HashMap::default(),
            traits: HashMap::default(),
            variables: HashMap::default(),
            fields_target: None,
            pending_fields: None,
        }
    }

    /// Command-line arguments exposed to the program via `System.arguments`.
    /// The path of the file being run, for `require_relative` resolution.
    /// The `-I` directories (ADR 0077), as written on the command line.
    pub fn set_load_path(&mut self, directories: Vec<String>) {
        self.load_path = directories;
    }

    pub fn set_current_file(&mut self, path: std::path::PathBuf) {
        // The first file set is the program's entry, whose `lib/` is on
        // the load path (ADR 0077); the requires that follow move the
        // current file, never the entry.
        if self.entry_file.is_none() {
            self.entry_file = Some(path.clone());
        }
        self.current_file = Some(path);
    }

    pub fn set_arguments(&mut self, arguments: Vec<String>) {
        self.arguments = arguments;
    }

    /// `DATA` (ADR 0092): the text after the `__END__` line of the file
    /// that is run, bound as a top-level constant before its first line
    /// runs. A required file's text is never handed here, so its `__END__`
    /// only ends it.
    pub fn set_data(&mut self, text: String) {
        self.has_data = true;
        self.constants
            .insert(DATA_NAME.to_string(), Value::String(text));
    }

    /// `DATA.read` is `DATA`, Ruby's commonest spelling of it, and a name
    /// that moves a File's cursor refuses: the text is a String and has no
    /// cursor (ADR 0092). `None` where the call is anything else, or where
    /// `DATA` is not the predefined constant.
    fn data_call(&self, receiver: &Expression, name: &str, bare: bool) -> Option<Value> {
        let Expression::Variable(receiver_name) = receiver else {
            return None;
        };
        if !self.has_data
            || receiver_name != DATA_NAME
            || !bare
            || self.variables.contains_key(DATA_NAME)
        {
            return None;
        }
        if name == "read" {
            return self.constants.get(DATA_NAME).cloned();
        }
        if DATA_CURSOR_NAMES.contains(&name) {
            panic!("{}", data_cursor_sentence(name));
        }
        None
    }

    /// `<=>` and the four orderings on a struct (ADR 0054): `<=>` calls the
    /// struct's own; the four need `include Comparable` and derive from it.
    fn compare_struct(&mut self, left: Value, operator: BinaryOperator, right: Value) -> Value {
        let Value::Struct {
            name: struct_name, ..
        } = &left
        else {
            unreachable!("only a struct reaches here")
        };
        let struct_name = struct_name.clone();
        let found = Self::resolve(&self.module_path, &struct_name, &self.structs)
            .map(|(_, info)| (info.comparable, info.methods.get("<=>").cloned()));
        let Some((comparable, Some(spaceship))) = found else {
            panic!(
                "cannot apply '{}' to {} and {}",
                operator.glyph(),
                left.shown(),
                right.shown()
            );
        };
        if operator != BinaryOperator::Spaceship && !comparable {
            panic!(
                "cannot apply '{}' to {} and {} — include Comparable in {struct_name}",
                operator.glyph(),
                left.shown(),
                right.shown()
            );
        }
        let answer = self.call_struct_method(
            struct_name,
            left.clone(),
            spaceship,
            vec![right.clone()],
            Vec::new(),
        );
        let Some(Value::Integer(ordering)) = answer else {
            let got = answer.map_or("nothing".to_string(), |value| value.shown());
            panic!("'<=>' answers -1, 0, or 1, got {got}");
        };
        match operator {
            BinaryOperator::Spaceship => Value::Integer(ordering.signum()),
            BinaryOperator::Less => Value::Boolean(ordering < 0),
            BinaryOperator::LessOrEqual => Value::Boolean(ordering <= 0),
            BinaryOperator::Greater => Value::Boolean(ordering > 0),
            _ => Value::Boolean(ordering >= 0),
        }
    }

    /// -1, 0, or 1 for any two values `<=>` orders: builtins by the value
    /// table, structs by their own method, arrays element by element.
    fn ordering_of(&mut self, left: &Value, right: &Value) -> i64 {
        if let (Value::Array(left_elements), Value::Array(right_elements)) = (left, right) {
            return self.compare_arrays(&left_elements[..], &right_elements[..]);
        }
        let answer = if matches!(left, Value::Struct { .. }) {
            self.compare_struct(left.clone(), BinaryOperator::Spaceship, right.clone())
        } else {
            apply_binary(left.clone(), &BinaryOperator::Spaceship, right.clone())
        };
        match answer {
            Value::Integer(ordering) => ordering,
            _ => unreachable!("<=> answers an integer"),
        }
    }

    /// Ruby's array ordering: the first differing pair decides, and a
    /// shorter array sorts first when every pair agrees.
    fn compare_arrays(&mut self, left: &[Value], right: &[Value]) -> i64 {
        for (left_element, right_element) in left.iter().zip(right.iter()) {
            let ordering = self.ordering_of(left_element, right_element);
            if ordering != 0 {
                return ordering;
            }
        }
        ordering_value(left.len().cmp(&right.len()))
    }

    /// The uniform arrays that sort and pick extremes under `<=>` rather
    /// than the number and string fast paths: structs by their own,
    /// arrays element by element, symbols by name (#105).
    fn orders_by_spaceship(elements: &[Value]) -> bool {
        Self::all_structs(elements) || Self::all_arrays(elements) || Self::all_symbols(elements)
    }

    fn all_symbols(elements: &[Value]) -> bool {
        !elements.is_empty()
            && elements
                .iter()
                .all(|element| matches!(element, Value::Symbol(_)))
    }

    fn all_arrays(elements: &[Value]) -> bool {
        !elements.is_empty()
            && elements
                .iter()
                .all(|element| matches!(element, Value::Array(_)))
    }

    fn all_structs(elements: &[Value]) -> bool {
        !elements.is_empty()
            && elements
                .iter()
                .all(|element| matches!(element, Value::Struct { .. }))
    }

    /// `sort` over structs: by their `<=>`, stable, an insertion at a time.
    fn sort_by_spaceship(&mut self, elements: &[Value]) -> Value {
        let mut sorted: Vec<Value> = Vec::with_capacity(elements.len());
        for element in elements.iter().cloned() {
            let mut position = sorted.len();
            while position > 0 && self.ordering_of(&sorted[position - 1], &element) > 0 {
                position -= 1;
            }
            sorted.insert(position, element);
        }
        Value::array(sorted)
    }

    /// `min`/`max` over structs: by their `<=>`, the first of equals.
    fn extreme_by_spaceship(&mut self, elements: &[Value], which: &str) -> Value {
        let mut chosen: Option<Value> = None;
        for element in elements {
            let better = match &chosen {
                None => true,
                Some(best) => {
                    let ordering = self.ordering_of(element, best);
                    if which == "min" {
                        ordering < 0
                    } else {
                        ordering > 0
                    }
                }
            };
            if better {
                chosen = Some(element.clone());
            }
        }
        match chosen {
            Some(value) => Value::present(value),
            None => Value::Nil,
        }
    }

    /// The REPL's exemption from one-definition-per-name (ADR 0052):
    /// redefining `greet` mid-session is the point of a session.
    pub fn allow_redefinition(&mut self) {
        self.redefinable = true;
    }

    /// A SCREAMING_CASE name (ADR 0053): two characters or more, starting
    /// with a capital, all capitals, digits, and underscores.
    fn constant_name(name: &str) -> bool {
        parser::constant_name(name)
    }

    fn lone_capital(name: &str) -> bool {
        name.len() == 1 && name.starts_with(|character: char| character.is_ascii_uppercase())
    }

    /// One definition per name (#70, ADR 0052): a builtin is never
    /// redefined, and a def, struct, enum, trait, alias, or constant is
    /// defined once — except in the REPL, where redefining is the point.
    fn refuse_redefinition(&self, name: &str) {
        // What the core defines is as fixed as what the floor does.
        if !self.loading_core && self.core_names.contains(&self.qualified(name)) {
            panic!("'{name}' is a builtin — rename yours");
        }
        if !self.loading_core
            && (Self::builtin_name(name) || name == "Comparable" || name == "Enumerable")
        {
            panic!("'{name}' is a builtin — rename yours");
        }
        if self.redefinable {
            return;
        }
        let qualified = self.qualified(name);
        if self.methods.contains_key(&qualified)
            || self.structs.contains_key(&qualified)
            || self.enums.contains_key(&qualified)
            || self.traits.contains_key(&qualified)
            || (self.module_path.is_empty() && self.constants.contains_key(name))
        {
            panic!("'{name}' is already defined — rename one");
        }
    }

    /// A bare name qualified by the namespace being defined (ADR 0021).
    fn qualified(&self, name: &str) -> String {
        if self.module_path.is_empty() {
            return name.to_string();
        }
        format!("{}::{name}", self.module_path.join("::"))
    }

    /// Resolve a name outward from a namespace: innermost first, then each
    /// enclosing level, then the top (ADR 0021). Lexical scope always
    /// includes every enclosing level, however the namespace was declared —
    /// which is what makes `module A::B` and nested blocks identical.
    fn resolve<'a, T>(
        home: &[String],
        name: &str,
        table: &'a HashMap<String, T>,
    ) -> Option<(String, &'a T)> {
        for depth in (1..=home.len()).rev() {
            let candidate = format!("{}::{name}", home[..depth].join("::"));
            if let Some(found) = table.get(&candidate) {
                return Some((candidate, found));
            }
        }
        // The top level is asked by the name as it is: no String is made
        // for a name that is not there, which is most of the asking.
        table.get(name).map(|found| (name.to_string(), found))
    }

    /// A method reachable from where we stand — own namespace first, then
    /// outward, then the top level (ADR 0021).
    fn lookup_method(&self, name: &str) -> Option<std::rc::Rc<Method>> {
        Self::resolve(&self.module_path, name, &self.methods).map(|(_, found)| found.clone())
    }

    /// Is this name (or path) a namespace rather than a value? Used to tell
    /// `Statistics.mean(x)` from `receiver.method(x)`.
    fn is_namespace(&self, path: &str) -> bool {
        let prefix = format!("{path}::");
        self.methods.keys().any(|name| name.starts_with(&prefix))
            || self.structs.keys().any(|name| name.starts_with(&prefix))
            || self.constants.keys().any(|name| name.starts_with(&prefix))
    }

    /// The namespace a receiver expression names, if it names one. A local
    /// of the same name wins — values beat namespaces.
    fn namespace_receiver(&self, receiver: &Expression) -> Option<String> {
        let written = match receiver {
            Expression::Variable(name) => {
                if self.variables.contains_key(name) {
                    return None;
                }
                name.clone()
            }
            Expression::Path(path) => path.join("::"),
            _ => return None,
        };
        for depth in (0..=self.module_path.len()).rev() {
            let candidate = if depth == 0 {
                written.clone()
            } else {
                format!("{}::{written}", self.module_path[..depth].join("::"))
            };
            if self.is_namespace(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    /// Bind `_` to the last value the REPL printed. Mutable, so re-binding
    /// each entry is legal under ADR 0001 rather than an immutable clash.
    pub fn set_last_value(&mut self, value: Value) {
        self.variables.insert(
            "_".to_string(),
            Binding {
                mutable: true,
                value,
            },
        );
    }

    pub fn program(&mut self, program: &Program) -> Option<Value> {
        // A caught panic (REPL) unwinds past the decrements; start fresh.
        self.call_depth = 0;
        self.expression_depth = 0;
        let last = self.run_body(&program.statements);
        match self.pending.take() {
            None => last,
            Some(Pending::Break { .. }) => panic!("break outside of a loop"),
            Some(Pending::Next) => panic!("next outside of a loop"),
            Some(Pending::Return { .. }) => panic!("return outside of a method"),
        }
    }

    /// The names bound as a nested scope opens (#537), written end to end
    /// in one piece with where each stops. A block runs for every element
    /// of every walk, and remembering the names as a set of copies, each
    /// allocated and hashed, was a large share of the compiler's run.
    fn open_scope(&self) -> OpenedScope {
        let mut names = String::new();
        let mut ends = Vec::with_capacity(self.variables.len());
        for name in self.variables.keys() {
            names.push_str(name);
            ends.push(names.len());
        }
        OpenedScope { names, ends }
    }

    /// A nested scope closes: the names first bound inside it go, and the
    /// ones it opened with stay. Nothing bound outside can be unbound
    /// inside, so as many names as before are the same names, which is
    /// what nearly every block and loop turn ends with.
    fn close_scope(&mut self, opened: OpenedScope) {
        if self.variables.len() == opened.ends.len() {
            return;
        }
        self.variables.retain(|name, _| opened.holds(name));
    }

    /// Run statements until done or a `return`/`break` starts unwinding.
    /// A body below the file's top level — a branch's, a loop's, a block's
    /// — where a require is out of place (ADR 0077 §3).
    fn run_nested(&mut self, statements: &[Statement]) -> Option<Value> {
        self.nesting += 1;
        let result = self.run_body(statements);
        self.nesting -= 1;
        result
    }

    fn run_body(&mut self, statements: &[Statement]) -> Option<Value> {
        let mut last = None;
        for statement in statements {
            last = self.statement(statement);
            if self.pending.is_some() {
                break;
            }
        }
        last
    }

    fn statement(&mut self, statement: &Statement) -> Option<Value> {
        match statement {
            Statement::Assignment {
                mutable,
                name,
                value,
            } => {
                let Some(value) = self.expression(value) else {
                    if self.pending.is_some() {
                        // An or-guard diverted (`x = f() or return`): no
                        // binding happens; the pending signal unwinds.
                        return None;
                    }
                    // A `yield` whose block answered nothing is the
                    // block's doing, and is said so (#484).
                    if matches!(value, Expression::Yield(_)) {
                        panic!("{}", self.no_value_sentence(value));
                    }
                    panic!("assignment to {name} produced no value");
                };
                let top_level = self.module_path.is_empty() && self.call_depth == 0;
                // A SCREAMING_CASE name at the top level is a constant
                // (ADR 0053): bound once, never mutable, a def's reach.
                if top_level && Self::constant_name(name) {
                    if *mutable {
                        panic!("'{name}' is a constant — a constant cannot be mutable");
                    }
                    if self.constants.contains_key(name) && !self.redefinable {
                        panic!("'{name}' is a constant — it is bound once");
                    }
                    if self.lookup_method(name).is_some() || Self::builtin_name(name) {
                        panic!("'{name}' is already defined — rename one");
                    }
                    self.constants.insert(name.clone(), value.clone());
                } else if top_level && Self::lone_capital(name) {
                    panic!(
                        "'{name}' is a single capital — spell a constant with two characters or more, a local in lowercase"
                    );
                } else if self.module_path.is_empty() || self.call_depth > 0 {
                    // A binding written directly in a module body is a
                    // constant of that namespace (ADR 0021): `Foo::LIMIT`.
                    // Inside a method the module path is the method's home,
                    // but locals there are ordinary — only top-of-body
                    // bindings qualify.
                    self.assign(name, value.clone(), *mutable);
                } else {
                    let qualified = self.qualified(name);
                    if self.constants.contains_key(&qualified) && !self.redefinable {
                        panic!("'{name}' is a constant — it is bound once");
                    }
                    self.constants.insert(qualified, value.clone());
                }
                Some(value)
            }
            Statement::Expression(expression) => self.expression(expression),
            Statement::MethodDefinition {
                body,
                keyword_parameters,
                name,
                parameters,
            } => {
                if self.variables.contains_key(name) {
                    panic!("method {name} shadows local {name} — rename one");
                }
                self.refuse_redefinition(name);
                let method = Method {
                    body: body.clone(),
                    home: self.module_path.clone(),
                    keyword_parameters: keyword_parameters.clone(),
                    parameters: parameters.clone(),
                };
                self.methods
                    .insert(self.qualified(name), std::rc::Rc::new(method));
                None
            }
            // A second name for an existing method (ADR 0039): the same Rc
            // inserted twice, so "one body, two names" is the memory layout,
            // not a promise. The target must already exist — the seed reads
            // top to bottom, and an alias of nothing is a typo, not a plan.
            Statement::Alias { new_name, old_name } => {
                if self.variables.contains_key(new_name) {
                    panic!("method {new_name} shadows local {new_name} — rename one");
                }
                self.refuse_redefinition(new_name);
                let method = self.lookup_method(old_name).unwrap_or_else(|| {
                    panic!("alias points at nothing — no method {old_name} defined yet")
                });
                self.methods.insert(self.qualified(new_name), method);
                None
            }
            Statement::Break => {
                self.pending = Some(Pending::Break { target: None });
                None
            }
            Statement::Next => {
                self.pending = Some(Pending::Next);
                None
            }
            Statement::Return { value } => {
                let value = value.as_ref().map(|expression| self.value_of(expression));
                self.pending = Some(Pending::Return {
                    target: self.home_depth,
                    value,
                });
                None
            }
            // Namespaces are flattened at definition time into qualified
            // names (ADR 0021): `module Foo` holding `struct Bar` registers
            // `Foo::Bar`. Both declaration spellings land here identically.
            Statement::ModuleDefinition { body, path } => {
                let depth = self.module_path.len();
                self.module_path.extend(path.iter().cloned());
                self.run_body(body);
                self.module_path.truncate(depth);
                None
            }
            // Flattened to a qualified name at definition time, exactly as
            // structs and modules are (ADR 0021), so `Purchase::Status` and a
            // top-level `Ordering` need no separate lookup path.
            Statement::EnumDefinition { cases, name } => {
                self.refuse_redefinition(name);
                let qualified = self.qualified(name);
                self.enums.insert(
                    qualified,
                    EnumInfo {
                        cases: cases.clone(),
                    },
                );
                None
            }
            // `trait Name ... end` — registered like a struct's method table,
            // waiting to be included (ADR 0028). Each method keeps this
            // module as its home, so bare names resolve from where the trait
            // was written.
            Statement::TraitDefinition { methods, name } => {
                let mut method_table = HashMap::default();
                for method in methods {
                    let Statement::MethodDefinition {
                        body,
                        keyword_parameters,
                        name: method_name,
                        parameters,
                    } = method
                    else {
                        unreachable!()
                    };
                    method_table.insert(
                        method_name.clone(),
                        std::rc::Rc::new(Method {
                            body: body.clone(),
                            home: self.module_path.clone(),
                            keyword_parameters: keyword_parameters.clone(),
                            parameters: parameters.clone(),
                        }),
                    );
                }
                self.refuse_redefinition(name);
                self.traits.insert(
                    self.qualified(name),
                    TraitInfo {
                        methods: method_table,
                    },
                );
                None
            }
            Statement::StructDefinition {
                constants,
                fields,
                includes,
                methods,
                name,
                nested,
                type_functions,
            } => {
                let mut method_table = HashMap::default();
                for method in methods {
                    let Statement::MethodDefinition {
                        body,
                        keyword_parameters,
                        name: method_name,
                        parameters,
                    } = method
                    else {
                        unreachable!()
                    };
                    method_table.insert(
                        method_name.clone(),
                        std::rc::Rc::new(Method {
                            body: body.clone(),
                            home: self.module_path.clone(),
                            keyword_parameters: keyword_parameters.clone(),
                            parameters: parameters.clone(),
                        }),
                    );
                }
                // Included traits merge here, at registration (ADR 0028), so
                // dispatch and bare-name resolution need no new rungs — and
                // every collision is a refusal naming both owners, never
                // Ruby's silent last-include-wins.
                let mut origin: HashMap<String, String> = HashMap::default();
                let mut comparable = false;
                let mut enumerable = false;
                // In the core, a struct named for a builtin type is that
                // type (ADR 0093), and a trait it includes is the core's own.
                let core_type = self.loading_core && Self::core_type_named(name);
                for written in includes {
                    // `Comparable` and `Enumerable` are the two builtin traits
                    // (ADR 0054, #110). They carry no methods of their own:
                    // the four orderings, `between?`, and `clamp` derive from
                    // the struct's `<=>`, and the walks and views from its
                    // `each`, which must therefore exist.
                    if written == "Comparable" && !core_type {
                        if !method_table.contains_key("<=>") {
                            panic!("{name} includes Comparable but defines no '<=>' — define it");
                        }
                        comparable = true;
                        continue;
                    }
                    if written == "Enumerable" && !core_type {
                        if !method_table.contains_key("each") {
                            panic!("{name} includes Enumerable but defines no 'each' — define it");
                        }
                        enumerable = true;
                        continue;
                    }
                    let Some((_, info)) = Self::resolve(&self.module_path, written, &self.traits)
                    else {
                        if Self::resolve(&self.module_path, written, &self.structs).is_some() {
                            panic!(
                                "{written} is a struct, not a trait — a struct is a value; hold one in a field"
                            );
                        }
                        // A namespace holds methods, locals, or constants under
                        // its name — `Math::PI` makes `Math` one (ADR 0083).
                        if self
                            .methods
                            .keys()
                            .any(|key| key.starts_with(&format!("{written}::")))
                            || self
                                .variables
                                .keys()
                                .any(|key| key.starts_with(&format!("{written}::")))
                            || self
                                .constants
                                .keys()
                                .any(|key| key.starts_with(&format!("{written}::")))
                        {
                            panic!(
                                "{written} is a namespace, not a trait — namespaces are never injected; write {written}.method(...)"
                            );
                        }
                        panic!("undefined trait {written}");
                    };
                    let carried: Vec<(String, std::rc::Rc<Method>)> = info
                        .methods
                        .iter()
                        .map(|(method_name, method)| (method_name.clone(), method.clone()))
                        .collect();
                    for (method_name, method) in carried {
                        if fields.contains(&method_name) {
                            panic!(
                                "{method_name} is a field of {name} and a method of {written} — a name is a field or a method, never both"
                            );
                        }
                        if let Some(earlier) = origin.get(&method_name) {
                            panic!(
                                "{method_name} is declared by both {earlier} and {written} — {name} must not include both, or one renames"
                            );
                        }
                        if method_table.contains_key(&method_name) {
                            panic!(
                                "{name} defines {method_name} and includes it from {written} — one of them renames"
                            );
                        }
                        origin.insert(method_name.clone(), written.clone());
                        method_table.insert(method_name, method);
                    }
                }
                if core_type {
                    // Its values are the floor's, so it has no fields, and
                    // what it does not define stays a floor arm.
                    if !fields.is_empty() {
                        panic!(
                            "{name} is a builtin type, whose values are the floor's — it takes no fields"
                        );
                    }
                    self.core_types.insert(name.clone(), method_table);
                    return None;
                }
                // A program cannot reopen a core type (ADR 0093): Ruby's
                // `class Array` in any file opens the one Array, and here
                // only the core says what a builtin type answers.
                if self.module_path.is_empty() && Self::core_type_named(name) {
                    panic!("{}", core_type_sentence(name));
                }
                self.refuse_redefinition(name);
                self.structs.insert(
                    self.qualified(name),
                    StructInfo {
                        comparable,
                        enumerable,
                        fields: fields.clone(),
                        methods: method_table,
                    },
                );
                // Type functions (ADR 0031) register as ordinary methods
                // under the struct's namespace — `Token::of` — so the
                // existing namespace rung dispatches `Token.of(...)` with no
                // new machinery. Their home is the struct itself: bare names
                // inside resolve outward from `Token::`, sibling type
                // functions included.
                for type_function in type_functions {
                    let Statement::MethodDefinition {
                        body,
                        keyword_parameters,
                        name: function_name,
                        parameters,
                    } = type_function
                    else {
                        unreachable!()
                    };
                    let mut home = self.module_path.clone();
                    home.push(name.clone());
                    self.methods.insert(
                        format!("{}::{function_name}", self.qualified(name)),
                        std::rc::Rc::new(Method {
                            body: body.clone(),
                            home,
                            keyword_parameters: keyword_parameters.clone(),
                            parameters: parameters.clone(),
                        }),
                    );
                }
                // The type's constants (#145) live under it, `Token::KINDS`,
                // bound once like a module's (ADR 0021, ADR 0053), each
                // computed with the ones before it in reach.
                self.module_path.push(name.clone());
                for (constant, value) in constants {
                    let value = self.value_of(value);
                    let qualified = self.qualified(constant);
                    if self.constants.contains_key(&qualified) && !self.redefinable {
                        panic!("'{constant}' is a constant — it is bound once");
                    }
                    self.constants.insert(qualified, value);
                }
                // A type nested in a type lives under it: `Outer::Inner`.
                self.run_body(nested);
                self.module_path.pop();
                None
            }
            // `together do ... end` (ADR 0029): serial, and the oracle
            // the parallel build must match on everything promised. Task
            // expressions run in line order; names bind at the join; nothing
            // unwinds across it; no outer mutable moves inside a task.
            Statement::Together { lines } => {
                let preexisting: std::collections::HashSet<String> =
                    self.variables.keys().cloned().collect();
                let mut joined: Vec<(String, Value)> = Vec::new();
                for line in lines {
                    match line {
                        TogetherLine::Plain(statement) => {
                            self.statement(statement);
                            if self.pending.is_some() {
                                panic!("nothing unwinds out of together — the join comes first");
                            }
                        }
                        TogetherLine::Task { name, value } => {
                            let mutable_before: Vec<(String, Value)> = self
                                .variables
                                .iter()
                                .filter(|(_, binding)| binding.mutable)
                                .map(|(held, binding)| (held.clone(), binding.value.clone()))
                                .collect();
                            let result = self.expression(value);
                            if self.pending.is_some() {
                                panic!(
                                    "a task cannot unwind across the join — bind a name and handle it after end"
                                );
                            }
                            let Some(result) = result else {
                                panic!("task {name} produced no value");
                            };
                            for (held, before) in &mutable_before {
                                if let Some(binding) = self.variables.get(held)
                                    && binding.value != *before
                                {
                                    panic!(
                                        "a task cannot rebind an outer mutable — bind a name and combine after the join"
                                    );
                                }
                            }
                            joined.push((name.clone(), result));
                        }
                    }
                }
                // Plain-line locals die at the end, like any block's.
                self.variables.retain(|name, _| preexisting.contains(name));
                for (name, value) in joined {
                    self.assign(&name, value, false);
                }
                None
            }
            Statement::While { body, condition } => {
                loop {
                    let condition = self.value_of(condition);
                    let Value::Boolean(condition) = condition else {
                        panic!(
                            "'while' condition must be true or false, got {}",
                            condition.shown()
                        )
                    };
                    if !condition {
                        break;
                    }
                    // Each iteration is a fresh scope for its own locals
                    // (the block rule of ADR 0001, applied to loops): names
                    // first assigned inside the body die at iteration end,
                    // so plain immutable bindings work per-iteration.
                    let opened = self.open_scope();
                    self.run_nested(body);
                    self.close_scope(opened);
                    match self.pending {
                        None => {}
                        Some(Pending::Break { target: None }) => {
                            self.pending = None;
                            break;
                        }
                        Some(Pending::Next) => self.pending = None,
                        // A return keeps unwinding to the enclosing method,
                        // and so does a break aimed at a yielding call's
                        // frame (#166): it left a block, not this loop.
                        Some(Pending::Return { .. }) | Some(Pending::Break { target: Some(_) }) => {
                            return None;
                        }
                    }
                }
                // A finished while is nil, always (ADR 0012, Ruby's rule).
                Some(Value::Nil)
            }
        }
    }

    fn expression(&mut self, expression: &Expression) -> Option<Value> {
        self.expression_depth += 1;
        if self.expression_depth > MAXIMUM_EXPRESSION_DEPTH {
            panic!("expression evaluation deeper than {MAXIMUM_EXPRESSION_DEPTH} levels");
        }
        let result = self.expression_inner(expression);
        self.expression_depth -= 1;
        result
    }

    fn expression_inner(&mut self, expression: &Expression) -> Option<Value> {
        match expression {
            Expression::ArrayLiteral(elements) => {
                let values: Vec<Value> = elements
                    .iter()
                    .map_while(|element| self.operand(element))
                    .collect();
                if self.pending.is_some() {
                    return None;
                }
                Some(Value::array(values))
            }
            Expression::Boolean(value) => Some(Value::Boolean(*value)),
            Expression::Float(value) => Some(Value::Float(*value)),
            // `Foo::BAR` names a constant; `Foo::Bar` names a type, which as
            // a receiver is handled before we get here (ADR 0021) and on its
            // own is the type as a value (ADR 0074), what `value.class`
            // answers — so `token.class == Shop::Token` compares two of them.
            Expression::Path(path) => {
                let joined = path.join("::");
                if let Some(value) = self.constants.get(&joined) {
                    return Some(value.clone());
                }
                if self.structs.contains_key(&joined) {
                    return Some(Value::Type(joined));
                }
                panic!("undefined name {joined}");
            }
            Expression::Range {
                end,
                exclusive,
                start,
            } => {
                // Evaluated left to right, like every other binary form;
                // the ends are any two values `<=>` orders (ADR 0081).
                let start = start.as_ref().map(|side| self.value_of(side));
                let end = end.as_ref().map(|side| self.value_of(side));
                Some(build_range(start, end, *exclusive))
            }
            Expression::Nil => Some(Value::Nil),
            Expression::SelfValue => {
                let (_, receiver) = self
                    .self_receiver
                    .as_ref()
                    .unwrap_or_else(|| panic!("self only exists inside a struct method"));
                Some(receiver.clone())
            }
            Expression::Append { name, value } => {
                // The right side runs first: it may read the name being
                // appended to (`line << line.length`), and taking the binding
                // below leaves nil in its place.
                let value = self.operand(value)?;
                let current = self.take_for_update(name);
                match (current, value) {
                    (Value::String(mut base), Value::String(suffix)) => {
                        base.push_str(&suffix);
                        Some(Value::String(base))
                    }
                    (Value::Array(mut elements), element) => {
                        std::rc::Rc::make_mut(&mut elements).push(element);
                        Some(Value::Array(elements))
                    }
                    // A set's `<<` waits on #103 with the other mutators
                    // (ADR 0082 §3); `add` answers the new set meanwhile.
                    (current @ Value::Set(_), _) => {
                        self.restore(name, current);
                        panic!(
                            "'<<' adds to a set in place, and values never mutate here (ADR 0015) — write {name} = {name}.add(value)"
                        )
                    }
                    (current, value) => {
                        let message = format!(
                            "cannot append {value:?} to {current:?} — << takes a string or an array on the left"
                        );
                        self.restore(name, current);
                        panic!("{message}")
                    }
                }
            }
            Expression::IndexUpdate { index, name, value } => {
                // Both sides first, for the same reason as Append above.
                let index = self.value_of(index);
                let value = self.value_of(value);
                self.write_slot(name, index, value)
            }
            // `name[index] += v` / `name[index] ||= v` (ADR 0043): the
            // compound family on a slot. Its own node so the index runs
            // once. The read is plain Index, the or-form follows the
            // Logical arm's rules (short-circuit included), the write is
            // IndexUpdate's.
            Expression::SlotCompound {
                index,
                name,
                operator,
                right,
            } => {
                let index = self.value_of(index);
                // Read before taking (Append's both-sides-first rule): the
                // right side may mention the same name.
                let current = {
                    let binding = self
                        .variables
                        .get(name)
                        .unwrap_or_else(|| panic!("undefined variable {name}"));
                    index_read(&binding.value, &index)
                };
                let value = match operator {
                    Some(operator) => {
                        let right = self.value_of(right);
                        apply_binary(current, operator, right)
                    }
                    None => match current {
                        Value::Nil | Value::Failure(_) => self.value_of(right),
                        // Present-but-wrapped: unwrap one layer — a stored
                        // nil beats the default, exactly fetch's rule
                        // (ADR 0010).
                        Value::Some(inner) => *inner,
                        Value::Boolean(true) => Value::Boolean(true),
                        Value::Boolean(false) => Value::Boolean(self.boolean_of(right, "'||'")),
                        present => present,
                    },
                };
                self.write_slot(name, index, value)
            }
            // Only reached when an or-guard's left side was absent: divert
            // control and produce no value; the unwinding machinery takes over.
            Expression::Guard(action) => {
                match action {
                    GuardAction::Break => self.pending = Some(Pending::Break { target: None }),
                    GuardAction::Next => self.pending = Some(Pending::Next),
                    GuardAction::Return(value) => {
                        let value = value.as_ref().map(|expression| self.value_of(expression));
                        self.pending = Some(Pending::Return {
                            target: self.home_depth,
                            value,
                        });
                    }
                }
                None
            }
            Expression::MatchAssert { pattern, subject } => {
                let subject = self.value_of(subject);
                let Some(captures) = self.match_pattern(pattern, &subject) else {
                    panic!(
                        "pattern mismatch: {} — the => form panics when it can't destructure",
                        subject.inspect()
                    );
                };
                self.bind_captures(captures);
                Some(Value::Nil)
            }
            Expression::MatchTest { pattern, subject } => {
                let subject = self.value_of(subject);
                match self.match_pattern(pattern, &subject) {
                    Some(captures) => {
                        self.bind_captures(captures);
                        Some(Value::Boolean(true))
                    }
                    None => Some(Value::Boolean(false)),
                }
            }
            Expression::CaseIn {
                branches,
                else_body,
                subject,
            } => {
                let subject = self.value_of(subject);
                for branch in branches {
                    let Some(captures) = self.match_pattern(&branch.pattern, &subject) else {
                        continue;
                    };
                    // Captures bind into the enclosing scope and persist,
                    // Ruby-style — fenced by the assignment rules (ADR 0013
                    // §3). They bind before the guard runs so the guard can
                    // see them — but a failed guard rolls its captures back
                    // (tidier than Ruby's leak, and immutability needs it).
                    let saved: Vec<(String, Option<Binding>)> = captures
                        .iter()
                        .map(|(name, _)| (name.clone(), self.variables.get(name).cloned()))
                        .collect();
                    self.bind_captures(captures);
                    if let Some(guard) = &branch.guard
                        && !self.boolean_of(guard, "pattern guard")
                    {
                        for (name, original) in saved {
                            match original {
                                Some(binding) => self.variables.insert(name, binding),
                                None => self.variables.remove(&name),
                            };
                        }
                        continue;
                    }
                    if branch.body.is_empty() {
                        return Some(Value::Nil);
                    }
                    return self.run_nested(&branch.body);
                }
                if else_body.is_empty() {
                    // The runtime preview of compile-checked exhaustiveness
                    // (ADR 0013 §1): the checker (#9) refuses to build this.
                    panic!(
                        "no pattern matched {} — add an in branch or an else",
                        subject.inspect()
                    );
                }
                self.run_nested(else_body)
            }
            // `pattern === subject` (#150): the test `case/when` runs.
            Expression::CaseEqual { pattern, subject } => {
                let subject = self.value_of(subject);
                Some(Value::Boolean(self.case_matches(pattern, &subject)))
            }
            Expression::Case {
                branches,
                else_body,
                subject,
            } => {
                let subject = self.value_of(subject);
                for branch in branches {
                    for value in &branch.values {
                        if self.case_matches(value, &subject) {
                            return self.run_nested(&branch.body);
                        }
                    }
                }
                self.run_nested(else_body)
            }
            Expression::HashLiteral(entries) => {
                let mut pairs: Vec<(Value, Value)> = Vec::new();
                for (key_expression, value_expression) in entries {
                    let key = self.operand(key_expression)?;
                    let value = self.operand(value_expression)?;
                    // Ruby rule: a duplicate key keeps its position, last value wins.
                    match pairs.iter_mut().find(|(existing, _)| *existing == key) {
                        Some(pair) => pair.1 = value,
                        None => pairs.push((key, value)),
                    }
                }
                Some(Value::hash(pairs))
            }
            Expression::Index { index, receiver } => {
                let receiver = self.operand(receiver)?;
                let index = self.operand(index)?;
                Some(index_read(&receiver, &index))
            }
            Expression::If {
                condition,
                else_body,
                then_body,
            } => {
                let condition = self.operand(condition)?;
                // Strict booleans, no truthiness — Portland has no nil to be falsy.
                let Value::Boolean(condition) = condition else {
                    panic!(
                        "'if' condition must be true or false, got {}",
                        condition.shown()
                    )
                };
                let body = if condition { then_body } else { else_body };
                if body.is_empty() {
                    // A branch that doesn't happen produces nil (ADR 0012).
                    return Some(Value::Nil);
                }
                self.run_nested(body)
            }
            Expression::Integer(value) => Some(Value::Integer(*value)),
            // The tower's literals (ADR 0085).
            Expression::Rational {
                denominator,
                numerator,
            } => Some(crate::tower::rational(*numerator, *denominator)),
            Expression::Imaginary(inner) => {
                let imaginary = self.value_of(inner);
                Some(crate::tower::complex(Value::Integer(0), imaginary))
            }
            Expression::String(value) => Some(Value::String(value.clone())),
            // A regex literal (ADR 0086): its source, interpolated, compiled
            // with its flags each time it is reached.
            Expression::Regex { flags, source } => {
                let source = match self.value_of(source) {
                    Value::String(text) => text,
                    other => panic!("a regex source must be a String, got {}", other.shown()),
                };
                Some(Value::Regex(crate::regexp::Pattern::new(
                    &source,
                    flags.contains('i'),
                    flags.contains('m'),
                    flags.contains('x'),
                )))
            }
            Expression::Symbol(name) => Some(Value::Symbol(name.clone())),
            Expression::EnumCase { name, payload } => {
                let values: Vec<(String, Value)> = payload
                    .iter()
                    .map_while(|(label, expression)| {
                        Some((label.clone(), self.operand(expression)?))
                    })
                    .collect();
                if self.pending.is_some() {
                    return None;
                }
                self.check_payload_labels(name, &values);
                Some(Value::EnumCase {
                    name: name.clone(),
                    payload: values,
                })
            }
            Expression::Binary {
                left,
                operator,
                right,
            } => {
                let left = self.operand(left)?;
                let right = self.operand(right)?;
                // A struct orders by its own `<=>` (ADR 0054), which is a
                // call, so it cannot ride the value-only table below.
                if matches!(left, Value::Struct { .. }) && ordering_operator(*operator) {
                    return Some(self.compare_struct(left, *operator, right));
                }
                // Arrays order element by element under `<=>` alone (ADR
                // 0054) — the shape `[major, minor] <=> [o.major, o.minor]`
                // — and an element may be a struct.
                if let (
                    Value::Array(left_elements),
                    BinaryOperator::Spaceship,
                    Value::Array(right_elements),
                ) = (&left, operator, &right)
                {
                    let ordering = self.compare_arrays(&left_elements[..], &right_elements[..]);
                    return Some(Value::Integer(ordering));
                }
                // A set's algebra and its subset orderings (ADR 0082).
                if let Value::Set(members) = &left
                    && let Some(answer) = {
                        let lent =
                            if matches!(operator, BinaryOperator::Add | BinaryOperator::Subtract) {
                                self.lent_to_a_set(&right)
                            } else {
                                right.clone()
                            };
                        set_binary(members, *operator, &lent)
                    }
                {
                    return Some(answer);
                }
                Some(apply_binary(left, operator, right))
            }
            Expression::MethodCall {
                arguments,
                block,
                keyword_arguments,
                name,
                receiver,
                safe,
            } => {
                let bare = arguments.is_empty() && keyword_arguments.is_empty() && block.is_none();
                if let Some(answer) = self.data_call(receiver, name, bare) {
                    return Some(answer);
                }
                // The builtin types carry Ruby's type functions (ADR 0058):
                // `Array.new`, `Integer.sqrt`. The name is not a value, and
                // a struct or local wearing it wins, as everywhere. `System`
                // is the floor module (ADR 0068) and `JSON` is core (ADR
                // 0072), the same shape.
                if let Expression::Variable(type_name) = receiver.as_ref()
                    && matches!(
                        type_name.as_str(),
                        "Array"
                            | "Hash"
                            | "Integer"
                            | "JSON"
                            | "Math"
                            | "Random"
                            | "Range"
                            | "Set"
                            | "System"
                            | "Complex"
                            | "Rational"
                            | "Regexp"
                    )
                    && !self.variables.contains_key(type_name)
                    && Self::resolve(&self.module_path, type_name, &self.structs).is_none()
                {
                    let arguments: Vec<Value> = arguments
                        .iter()
                        .map_while(|argument| self.operand(argument))
                        .collect();
                    let keyword_arguments: Vec<(String, Value)> = keyword_arguments
                        .iter()
                        .map_while(|(label, value)| Some((label.clone(), self.operand(value)?)))
                        .collect();
                    if self.pending.is_some() {
                        return None;
                    }
                    return self.builtin_type_function(
                        type_name,
                        name,
                        arguments,
                        keyword_arguments,
                        block.as_ref(),
                    );
                }
                // `Name.new(...)` constructs a struct through its written
                // name. Any other receiver — `self.class.new`, a local holding
                // a type (ADR 0074) — is a value, dispatched below.
                let names_a_type = match receiver.as_ref() {
                    Expression::Variable(written) => !self.variables.contains_key(written),
                    Expression::Path(_) => true,
                    _ => false,
                };
                if name == "new" && names_a_type {
                    // A defined `new` replaces the raw constructor everywhere
                    // (ADR 0031): while it runs, `fields(...)` is the raw
                    // layer, and only there — the target is cleared across
                    // every other call boundary.
                    if let Some((struct_name, qualified_new)) = self.defined_new(receiver) {
                        let arguments: Vec<Value> = arguments
                            .iter()
                            .map_while(|argument| self.operand(argument))
                            .collect();
                        let keyword_arguments: Vec<(String, Value)> = keyword_arguments
                            .iter()
                            .map_while(|(label, expression)| {
                                Some((label.clone(), self.operand(expression)?))
                            })
                            .collect();
                        if self.pending.is_some() {
                            return None;
                        }
                        self.pending_fields = Some(struct_name);
                        return self.call(&qualified_new, arguments, keyword_arguments);
                    }
                    return Some(self.construct_struct(receiver, arguments, keyword_arguments));
                }
                // `Statistics.mean(x)` — the receiver names a namespace, so
                // this invokes a function inside it rather than dispatching
                // on a value (ADR 0021).
                if let Some(namespace) = self.namespace_receiver(receiver) {
                    let qualified = format!("{namespace}::{name}");
                    if self.methods.contains_key(&qualified) {
                        let arguments: Vec<Value> = arguments
                            .iter()
                            .map_while(|argument| self.operand(argument))
                            .collect();
                        let keyword_arguments: Vec<(String, Value)> = keyword_arguments
                            .iter()
                            .map_while(|(label, expression)| {
                                Some((label.clone(), self.operand(expression)?))
                            })
                            .collect();
                        if self.pending.is_some() {
                            return None;
                        }
                        return self.call(&qualified, arguments, keyword_arguments);
                    }
                    panic!("{namespace} has no {name}");
                }
                let receiver = self.operand(receiver)?;
                // `&.`: an absent receiver short-circuits — arguments never run.
                if *safe && matches!(receiver, Value::Nil) {
                    return Some(Value::Nil);
                }
                let arguments: Vec<Value> = arguments
                    .iter()
                    .map_while(|argument| self.operand(argument))
                    .collect();
                let keyword_arguments: Vec<(String, Value)> = keyword_arguments
                    .iter()
                    .map_while(|(label, expression)| {
                        Some((label.clone(), self.operand(expression)?))
                    })
                    .collect();
                if self.pending.is_some() {
                    return None;
                }
                self.method_call(receiver, name, arguments, keyword_arguments, block.as_ref())
            }
            Expression::Logical {
                left,
                operator,
                right,
            } => {
                // Typed `or` (ADR 0007): booleans get logical or; a maybe gets
                // unwrap-or-else. Short-circuit either way — the right side
                // only runs when it can matter. The static halves (dead right
                // sides, the Boolean? never-guess) are out of the seed's reach.
                let left = self.operand(left)?;
                match (operator, left) {
                    (LogicalOperator::Or, Value::Nil) => self.expression(right),
                    // A failure takes the fallback too (ADR 0027): failure is
                    // absence with a reason, and `or` is its unwrap-or-else.
                    (LogicalOperator::Or, Value::Failure(_)) => self.expression(right),
                    // Present-but-wrapped: unwrap one layer — a stored nil
                    // beats the default, exactly fetch's rule (ADR 0010).
                    (LogicalOperator::Or, Value::Some(inner)) => Some(*inner),
                    (LogicalOperator::Or, Value::Boolean(true)) => Some(Value::Boolean(true)),
                    (LogicalOperator::Or, Value::Boolean(false)) => {
                        Some(Value::Boolean(self.boolean_of(right, "'||'")))
                    }
                    (LogicalOperator::Or, present) => Some(present),
                    (LogicalOperator::And, Value::Boolean(false)) => Some(Value::Boolean(false)),
                    (LogicalOperator::And, Value::Boolean(true)) => {
                        Some(Value::Boolean(self.boolean_of(right, "'&&'")))
                    }
                    (LogicalOperator::And, other) => {
                        panic!("'&&' needs true or false, got {}", other.shown())
                    }
                }
            }
            Expression::Unary { operand, operator } => {
                let operand = self.operand(operand)?;
                match (operator, operand) {
                    (UnaryOperator::Negate, Value::Integer(value)) => {
                        Some(checked_integer(value.checked_neg(), || {
                            format!("-({value})")
                        }))
                    }
                    (UnaryOperator::Negate, Value::Float(value)) => Some(Value::Float(-value)),
                    (
                        UnaryOperator::Negate,
                        value @ (Value::Rational { .. } | Value::Complex { .. }),
                    ) => crate::tower::negate(&value),
                    (
                        UnaryOperator::Plus,
                        number @ (Value::Rational { .. } | Value::Complex { .. }),
                    ) => Some(number),
                    (UnaryOperator::Not, Value::Boolean(value)) => Some(Value::Boolean(!value)),
                    (UnaryOperator::Plus, number @ (Value::Integer(_) | Value::Float(_))) => {
                        Some(number)
                    }
                    (operator, operand) => {
                        panic!("cannot apply '{}' to {}", operator.glyph(), operand.shown())
                    }
                }
            }
            Expression::Variable(name) => {
                // A bare name is a local if one exists, otherwise a
                // zero-argument call — unambiguous because shadowing is an error.
                if let Some(binding) = self.variables.get(name) {
                    Some(binding.value.clone())
                } else if let Some(value) = self.constants.get(name) {
                    // A top-level constant (ADR 0053), from any frame.
                    Some(value.clone())
                } else if let Some((_, value)) =
                    Self::resolve(&self.module_path, name, &self.constants)
                {
                    // A constant of an enclosing namespace (ADR 0021).
                    Some(value.clone())
                } else if let Some(value) = self.own_type_constant(name) {
                    // A constant of the receiver's own type (#145), read
                    // bare from its instance methods.
                    Some(value)
                } else if let Some(method) = self.own_struct_method(name) {
                    // Bare own-method calls inside a struct method (#27).
                    let (struct_name, receiver) = self.self_receiver.clone().unwrap();
                    self.call_struct_method(struct_name, receiver, method, Vec::new(), Vec::new())
                } else if matches!(name.as_str(), "Complex" | "Rational")
                    && self.lookup_method(name).is_none()
                {
                    // The two constructors double as type names (ADR 0085):
                    // bare, each is the type as a value, as `Integer` is.
                    Some(Value::Type(name.clone()))
                } else if self.lookup_method(name).is_some() || Self::builtin_name(name) {
                    self.call(name, Vec::new(), Vec::new())
                } else if let Some((qualified, _)) =
                    Self::resolve(&self.module_path, name, &self.structs)
                {
                    // A type's name on its own is the type as a value (ADR
                    // 0074), what `value.class` answers.
                    Some(Value::Type(qualified))
                } else if matches!(
                    name.as_str(),
                    "Array"
                        | "Boolean"
                        | "Float"
                        | "Hash"
                        | "Integer"
                        | "Random"
                        | "Range"
                        | "Set"
                        | "String"
                        | "Symbol"
                        | "Complex"
                        | "Rational"
                        | "Regexp"
                        | "MatchData"
                ) {
                    Some(Value::Type(name.clone()))
                } else {
                    // ADR 0047's seventh wording (ratified 2026-09-24, #98):
                    // the checker says it at build; this is its runtime row.
                    // A removed Ruby spelling names its rewrite instead (#135).
                    if let Some(sentence) = crate::lexer::retired_sentence(name) {
                        panic!("{sentence}");
                    }
                    if name == DATA_NAME {
                        panic!("{}", missing_data_sentence());
                    }
                    panic!("'{name}' is not defined")
                }
            }
            Expression::Call {
                arguments,
                block,
                keyword_arguments,
                name,
            } => {
                // A require takes a string literal (ADR 0077 §3), so the
                // build sees every file it links.
                if matches!(name.as_str(), "require" | "require_relative")
                    && !matches!(arguments.as_slice(), [Expression::String(_)])
                {
                    panic!(
                        "'{name}' takes a string literal — write {name} \"name\" at the top of the file, so the build sees every file it links"
                    );
                }
                let arguments: Vec<Value> = arguments
                    .iter()
                    .map_while(|argument| self.operand(argument))
                    .collect();
                let keyword_arguments: Vec<(String, Value)> = keyword_arguments
                    .iter()
                    .map_while(|(label, expression)| {
                        Some((label.clone(), self.operand(expression)?))
                    })
                    .collect();
                if self.pending.is_some() {
                    return None;
                }
                // The block belongs to the call being made, so it is swapped
                // in for the duration and put back after — the same shape as
                // `self_receiver`, and for the same reason: a nested call
                // must not see its caller's block.
                //
                // The closure snapshot is three things: the writer's scope,
                // the writer's frame (ADR 0025), and the writer's own handed
                // block, which is what a `yield` written inside this block
                // reaches (#49).
                let handed = block.clone().map(|block| {
                    std::rc::Rc::new(std::cell::RefCell::new(HandedBlock {
                        block,
                        collects: false,
                        method: name.to_string(),
                        language: false,
                        home: self.home_depth,
                        outer: self.current_block.clone(),
                        scope: self.variables.clone(),
                    }))
                });
                let outer = std::mem::replace(&mut self.current_block, handed.clone());
                let result = self.call(name, arguments, keyword_arguments);
                // What the block rebound belongs to the caller, not to the
                // method that yielded — `call` has just restored the caller's
                // scope, so the block's version of it goes back on top. Read
                // from our own handle: shared, so delegated yields' write-
                // backs are already in it.
                if let Some(handed) = handed {
                    self.variables = handed.borrow().scope.clone();
                }
                self.current_block = outer;
                result
            }
            // `yield` — run the block this method was handed, in the scope,
            // frame, and block context that block was written in.
            Expression::Yield(values) => {
                let Some(handed) = self.current_block.clone() else {
                    panic!("yield without a block — this method was called without one");
                };
                // The values are the yielding method's, evaluated in its
                // scope before the block's scope takes over (#144).
                let arguments: Vec<Value> = values
                    .iter()
                    .map_while(|value| self.operand(value))
                    .collect();
                if self.pending.is_some() {
                    return None;
                }
                // A gathering block (#110) keeps what it is handed — one value
                // as itself, several as an array, as Ruby's Enumerable packs
                // them — and answers nil.
                if handed.borrow().collects {
                    // A bare `yield` hands over nothing, which gathers as
                    // nil, Ruby's reading (#341).
                    let item = match arguments.len() {
                        0 => Value::Nil,
                        1 => arguments.into_iter().next().unwrap_or(Value::Nil),
                        _ => Value::array(arguments),
                    };
                    self.collected.push(item);
                    return Some(Value::Nil);
                }
                let (block, written_in, home, written_under) = {
                    let handed = handed.borrow();
                    (
                        handed.block.clone(),
                        handed.scope.clone(),
                        handed.home,
                        handed.outer.clone(),
                    )
                };
                let here = std::mem::replace(&mut self.variables, written_in);
                // The block runs in its writer's frame for `return` purposes
                // (ADR 0025), exactly as it runs in its writer's scope — and
                // under its writer's block, so a `yield` inside it delegates
                // instead of re-entering itself (#49).
                let yielding_home = std::mem::replace(&mut self.home_depth, home);
                let yielding_block = std::mem::replace(&mut self.current_block, written_under);
                let result = self.run_block(&block, arguments);
                self.current_block = yielding_block;
                self.home_depth = yielding_home;
                // A `break` leaving the block belongs to the call that was
                // handed it — the yielding method's own frame, which is the
                // frame this yield is written in (#166). Aimed, it unwinds
                // through any loop or walk on the way to that frame.
                if let Some(Pending::Break { target: None }) = self.pending {
                    self.pending = Some(Pending::Break {
                        target: Some(yielding_home),
                    });
                }
                // Whatever the block rebound stays rebound: blocks rebind
                // outer mutables, which is the accumulator pattern (ADR
                // 0001). The write-back lands in the shared cell, where the
                // writer's frame will find it too.
                let after = std::mem::replace(&mut self.variables, here);
                handed.borrow_mut().scope = after;
                result
            }
        }
    }

    /// `Name.new(field: value, ...)` — validate against the definition and
    /// build the value with fields in definition order.
    /// `Array.new` and `Integer.sqrt` (ADR 0058), answering as Ruby's do:
    /// an array bare, by count (nil-filled, as Ruby's), by count and fill,
    /// by count and a block handed each index, or copied from an array;
    /// an integer square root taken exactly, where a float would round
    /// past 2^53. The refusals are Ruby's words where Ruby has them.
    /// `System.arguments` (ADR 0068) is the floor's first member: the
    /// strings the process was started with, `ARGV`'s underneath.
    fn builtin_type_function(
        &mut self,
        type_name: &str,
        name: &str,
        arguments: Vec<Value>,
        keyword_arguments: Vec<(String, Value)>,
        block: Option<&Block>,
    ) -> Option<Value> {
        // `JSON.parse` takes the one keyword; no other type function takes any.
        if let Some((label, _)) = keyword_arguments.first()
            && (type_name, name) != ("JSON", "parse")
        {
            panic!("{type_name}.{name} takes no keyword arguments, got {label}:");
        }
        // A type's `name` is its spelling (ADR 0074); the function
        // namespaces `System`, `JSON`, and `Math` are not types.
        if name == "name"
            && arguments.is_empty()
            && !matches!(type_name, "JSON" | "Math" | "System")
        {
            return Some(Value::String(type_name.to_string()));
        }
        // `Math` is Ruby's, with domain errors as failures (ADR 0083).
        if type_name == "Math" {
            return Some(crate::math::call(name, &arguments));
        }
        match (type_name, name) {
            // JSON is core, written by hand (ADR 0072): a document in, its
            // value or a failure out; a value in, the json gem's text out.
            ("JSON", "parse") => {
                let mut symbolize_names = false;
                for (label, value) in &keyword_arguments {
                    match (label.as_str(), value) {
                        ("symbolize_names", Value::Boolean(flag)) => symbolize_names = *flag,
                        ("symbolize_names", other) => panic!(
                            "JSON.parse takes true or false for symbolize_names:, got {}",
                            other.shown()
                        ),
                        (other, _) => panic!(
                            "JSON.parse does not take {other}: yet — symbolize_names: is its one keyword (ADR 0072)"
                        ),
                    }
                }
                match arguments.as_slice() {
                    [Value::String(text)] => Some(crate::json::parse(text, symbolize_names)),
                    [other] => panic!(
                        "no implicit conversion of {} into String",
                        other.type_name()
                    ),
                    _ => panic!("JSON.parse takes 1 argument, got {}", arguments.len()),
                }
            }
            ("JSON", "generate") => match arguments.as_slice() {
                [value] => Some(crate::json::generate(value)),
                _ => panic!("JSON.generate takes 1 argument, got {}", arguments.len()),
            },
            ("JSON", "pretty_generate") => match arguments.as_slice() {
                [value] => Some(crate::json::pretty_generate(value)),
                _ => panic!(
                    "JSON.pretty_generate takes 1 argument, got {}",
                    arguments.len()
                ),
            },
            ("Array", "new") => self.array_new(arguments, block),
            ("Hash", "new") => Some(hash_new(&arguments, block.is_some())),
            ("Integer", "sqrt") => Some(integer_sqrt(&arguments)),
            ("Random", "new") => Some(random_new(&arguments)),
            // `Regexp.new`, `Regexp.escape`, and `Regexp.union` (ADR 0086);
            // `Regexp.last_match` is the match global by another name.
            ("Regexp", "new") => match arguments.as_slice() {
                [Value::String(source)] => Some(Value::Regex(
                    crate::regexp::Pattern::from_options(source, None),
                )),
                [Value::String(source), options] => Some(Value::Regex(
                    crate::regexp::Pattern::from_options(source, Some(options)),
                )),
                [Value::Regex(pattern)] => Some(Value::Regex(pattern.clone())),
                [other, ..] => panic!("Regexp.new takes a String, got {}", other.shown()),
                [] => panic!("Regexp.new takes 1 to 2 arguments, got 0"),
            },
            ("Regexp", "escape" | "quote") => match arguments.as_slice() {
                [Value::String(text)] | [Value::Symbol(text)] => {
                    Some(Value::String(crate::regexp::escape(text)))
                }
                [other] => panic!(
                    "no implicit conversion of {} into String",
                    other.type_name()
                ),
                _ => panic!("Regexp.{name} takes 1 argument, got {}", arguments.len()),
            },
            ("Regexp", "union") => Some(Value::Regex(crate::regexp::union(&arguments))),
            // `Regexp.linear_time?` (ADR 0086): whether the match cache
            // covers the pattern. A pattern's own flags are already set, so
            // flags beside one refuse where Ruby warns them away.
            ("Regexp", "linear_time?") => match arguments.as_slice() {
                [Value::Regex(pattern)] => Some(Value::Boolean(pattern.linear_time())),
                [Value::String(source)] => Some(Value::Boolean(
                    crate::regexp::Pattern::from_options(source, None).linear_time(),
                )),
                [Value::String(source), options] => Some(Value::Boolean(
                    crate::regexp::Pattern::from_options(source, Some(options)).linear_time(),
                )),
                [Value::Regex(_), _] => panic!(
                    "Regexp.linear_time? takes flags only beside a string — a pattern's flags are its own; drop the second argument"
                ),
                [other, ..] => panic!(
                    "no implicit conversion of {} into String",
                    other.type_name()
                ),
                [] => panic!("Regexp.linear_time? takes 1 to 2 arguments, got 0"),
            },
            ("Regexp", "last_match") => panic!(
                "'Regexp.last_match' is a match global, which Portland does not have — bind the match: found = text =~ /.../, then read found[1], found.pre_match, found.post_match"
            ),
            // `Complex.polar` and `Complex.rectangular` (ADR 0085).
            ("Complex", _) => Some(
                crate::tower::complex_type_function(name, &arguments)
                    .unwrap_or_else(|| panic!("Complex has no {name}")),
            ),
            // `Set.new(enumerable)` and `Set[a, b]` (ADR 0082): the members
            // in order, repeats dropped; a block maps each member first, as
            // Ruby's does.
            ("Set", "new") => self.set_new(arguments, block),
            ("Set", "[]") => Some(Value::set(arguments)),
            // `Array[a, b]` and `Hash[...]` (ADR 0058, amended, #218).
            ("Array", "[]") => Some(Value::array(arguments)),
            ("Hash", "[]") => Some(hash_from_brackets(arguments)),
            ("Range", "new") => Some(range_new(&arguments)),
            ("System", "arguments") => {
                if !arguments.is_empty() {
                    panic!(
                        "System.arguments takes 0 arguments, got {}",
                        arguments.len()
                    );
                }
                Some(self.process_arguments())
            }
            // One core file's text, as this binary carries it (ADR 0093):
            // what the compiler reads to give a hosted program the same
            // core the seed gives it.
            ("System", "core_source") => match arguments.as_slice() {
                [Value::String(name)] => match crate::core_source::text_of(name) {
                    Some(text) => Some(Value::String(text.to_string())),
                    None => panic!("System.core_source: the core has no file named {name:?}"),
                },
                [other] => panic!("System.core_source takes a String, got {}", other.shown()),
                _ => panic!(
                    "System.core_source takes 1 argument, got {}",
                    arguments.len()
                ),
            },
            ("System", "read_file") => match arguments.as_slice() {
                [Value::String(path)] => Some(read_file_value(path)),
                [other] => panic!("System.read_file takes a String, got {}", other.shown()),
                _ => panic!("System.read_file takes 1 argument, got {}", arguments.len()),
            },
            ("System", "write_file") => match arguments.as_slice() {
                [Value::String(path), Value::String(content)] => {
                    Some(write_file_value(path, content))
                }
                [path, content] => panic!(
                    "System.write_file takes two Strings, got {} and {}",
                    path.shown(),
                    content.shown()
                ),
                _ => panic!(
                    "System.write_file takes 2 arguments, got {}",
                    arguments.len()
                ),
            },
            ("System", "write_standard_output") => match arguments.as_slice() {
                [Value::String(text)] => Some(self.write_standard_output(text)),
                [other] => panic!(
                    "System.write_standard_output takes a String, got {}",
                    other.shown()
                ),
                _ => panic!(
                    "System.write_standard_output takes 1 argument, got {}",
                    arguments.len()
                ),
            },
            ("System", "write_standard_error") => match arguments.as_slice() {
                [Value::String(text)] => Some(self.emit_standard_error(text)),
                [other] => panic!(
                    "System.write_standard_error takes a String, got {}",
                    other.shown()
                ),
                _ => panic!(
                    "System.write_standard_error takes 1 argument, got {}",
                    arguments.len()
                ),
            },
            ("System", "capture_standard_output" | "capture_standard_error") => {
                self.capture_stream(name, &arguments, block)
            }
            ("System", "wall_clock_time") => {
                if !arguments.is_empty() {
                    panic!(
                        "System.wall_clock_time takes 0 arguments, got {}",
                        arguments.len()
                    );
                }
                Some(Value::Integer(clock_nanoseconds(libc::CLOCK_REALTIME)))
            }
            ("System", "monotonic_time") => {
                if !arguments.is_empty() {
                    panic!(
                        "System.monotonic_time takes 0 arguments, got {}",
                        arguments.len()
                    );
                }
                Some(Value::Integer(clock_nanoseconds(libc::CLOCK_MONOTONIC)))
            }
            ("System", "entropy") => match arguments.as_slice() {
                [Value::Integer(count)] if *count >= 0 => Some(Value::array(
                    entropy_bytes(*count as usize)
                        .into_iter()
                        .map(|byte| Value::Integer(i64::from(byte)))
                        .collect(),
                )),
                [Value::Integer(count)] => {
                    panic!("System.entropy takes a byte count of 0 or more, got {count}")
                }
                [other] => panic!("System.entropy takes an Integer, got {}", other.shown()),
                _ => panic!("System.entropy takes 1 argument, got {}", arguments.len()),
            },
            ("System", "append_file") => match arguments.as_slice() {
                [Value::String(path), Value::String(content)] => {
                    Some(append_file_value(path, content))
                }
                [path, content] => panic!(
                    "System.append_file takes two Strings, got {} and {}",
                    path.shown(),
                    content.shown()
                ),
                _ => panic!(
                    "System.append_file takes 2 arguments, got {}",
                    arguments.len()
                ),
            },
            _ => panic!("{type_name} has no {name}"),
        }
    }

    /// `System.write_standard_output` (ADR 0068): the text as given, no
    /// newline added, to the interpreter's output — stdout for `pdx`, a
    /// buffer under test — answering the bytes written. `puts` and `p` are
    /// this crossing with a rendering and a newline in front of it.
    fn write_standard_output(&mut self, text: &str) -> Value {
        match self.emit_standard_output(text) {
            Ok(()) => Value::Integer(text.len() as i64),
            Err(error) => Value::Failure(Box::new(Value::String(format!(
                "System.write_standard_output: {error}"
            )))),
        }
    }

    /// Every write to standard output goes through here — `puts`, `print`,
    /// `p`, `pp`, `putc`, `printf`, and `System.write_standard_output` — so
    /// an open capture takes it (#251).
    fn emit_standard_output(&mut self, text: &str) -> std::io::Result<()> {
        match self.standard_output_captures.last_mut() {
            Some(captured) => {
                captured.push_str(text);
                Ok(())
            }
            None => self.output.write_all(text.as_bytes()),
        }
    }

    /// Every write to standard error goes through here — `warn` and
    /// `System.write_standard_error` — so an open capture takes it (#251).
    fn emit_standard_error(&mut self, text: &str) -> Value {
        match self.standard_error_captures.last_mut() {
            Some(captured) => {
                captured.push_str(text);
                Value::Integer(text.len() as i64)
            }
            None => write_standard_error(text),
        }
    }

    /// `System.capture_standard_output { … }` and
    /// `System.capture_standard_error { … }` (ADR 0068, amended for #251):
    /// run the block with a capture open on the stream, and answer the text
    /// it took. The block's own value is dropped. A `break` or `return` out
    /// of the block closes the capture and drops its text, so the writes
    /// after it reach the capture outside, or the stream.
    fn capture_stream(
        &mut self,
        name: &str,
        arguments: &[Value],
        block: Option<&Block>,
    ) -> Option<Value> {
        if !arguments.is_empty() {
            panic!("System.{name} takes 0 arguments, got {}", arguments.len());
        }
        let Some(block) = block else {
            panic!("System.{name} takes a block — the writes to capture go inside it");
        };
        let error = name == "capture_standard_error";
        if error {
            self.standard_error_captures.push(String::new());
        } else {
            self.standard_output_captures.push(String::new());
        }
        self.run_block(block, Vec::new());
        let captured = if error {
            self.standard_error_captures.pop()
        } else {
            self.standard_output_captures.pop()
        }
        .expect("a capture closes only the capture it opened");
        if let Some(interrupted) = self.block_interrupt() {
            return interrupted;
        }
        Some(Value::String(captured))
    }

    /// The process's arguments as an array of strings — what `System.arguments`
    /// answers (ADR 0068).
    fn process_arguments(&self) -> Value {
        let arguments = self
            .arguments
            .iter()
            .map(|argument| Value::String(argument.clone()))
            .collect();
        Value::array(arguments)
    }

    /// `sample` and `shuffle` (ADR 0065), drawing from the generator named
    /// by `random:` or, without one, from the ambient generator — CRuby's
    /// walks, so a seeded answer is Ruby's. A single `sample` is a maybe:
    /// an empty array has nothing to draw.
    fn drawn_from(
        &mut self,
        elements: &[Value],
        name: &str,
        arguments: &[Value],
        keyword_arguments: &[(String, Value)],
    ) -> Value {
        let mut named = None;
        for (label, value) in keyword_arguments {
            if label != "random" {
                panic!("'{name}' takes one keyword, random:, got {label}:");
            }
            match value {
                Value::Random(generator) => named = Some(generator.clone()),
                other => panic!("'random:' takes a Random, got {}", other.shown()),
            }
        }
        let draw = |generator: &mut crate::random::Mt| match (name, arguments) {
            ("shuffle", []) => Value::array(crate::random::shuffled(elements, generator)),
            ("sample", []) => {
                if elements.is_empty() {
                    Value::Nil
                } else {
                    let index = generator.upto(elements.len());
                    Value::present(elements[index].clone())
                }
            }
            ("sample", [Value::Integer(count)]) => {
                let count =
                    usize::try_from(*count).unwrap_or_else(|_| panic!("negative sample number"));
                Value::array(crate::random::sampled(elements, count, generator))
            }
            ("sample", [other]) => panic!("sample takes a count, got {}", other.shown()),
            _ => panic!("'{name}' takes 0 arguments, got {}", arguments.len()),
        };
        match named {
            Some(generator) => draw(&mut generator.borrow_mut()),
            None => draw(&mut self.random),
        }
    }

    /// The elements an Enumerable struct's own `each` yields (#110),
    /// gathered by handing `each` a block that only keeps what it is given:
    /// one value yielded lands as itself, several as an array, as Ruby's
    /// Enumerable packs them.
    fn enumerable_elements(&mut self, receiver: &Value) -> Vec<Value> {
        let Value::Struct {
            name: struct_name, ..
        } = receiver
        else {
            unreachable!("called with a struct")
        };
        let each = self
            .structs
            .get(struct_name)
            .and_then(|info| info.methods.get("each"))
            .cloned()
            .unwrap_or_else(|| {
                panic!("{struct_name} includes Enumerable but defines no 'each' — define it")
            });
        let gatherer = std::rc::Rc::new(std::cell::RefCell::new(HandedBlock {
            block: Block {
                body: Vec::new().into(),
                parameters: Vec::new().into(),
            },
            collects: true,
            home: self.home_depth,
            method: "each".to_string(),
            language: false,
            outer: self.current_block.clone(),
            scope: self.variables.clone(),
        }));
        let outer_block = self.current_block.replace(gatherer);
        let outer_collected = std::mem::take(&mut self.collected);
        self.call_struct_method(
            struct_name.clone(),
            receiver.clone(),
            each,
            Vec::new(),
            Vec::new(),
        );
        self.current_block = outer_block;
        std::mem::replace(&mut self.collected, outer_collected)
    }

    /// Ruby's binary search (#104, #111) over `count` positions, the element
    /// at each read by `element_at`: the block answering true, false, or
    /// nil finds the first position it accepts; answering a number finds a
    /// position it calls zero, a negative sending the search left and a
    /// positive right. Anything else refuses in Ruby's words. `Err` carries
    /// a block interrupt out.
    fn binary_search(
        &mut self,
        count: usize,
        element_at: impl Fn(usize) -> Value,
        block: &Block,
    ) -> Result<Option<usize>, Option<Value>> {
        let mut low = 0;
        let mut high = count;
        let mut satisfied = false;
        while low < high {
            let middle = low + (high - low) / 2;
            let verdict = self.run_block(block, vec![element_at(middle)]);
            if let Some(interrupted) = self.block_interrupt() {
                return Err(interrupted);
            }
            let smaller = match verdict {
                Some(Value::Boolean(true)) => {
                    satisfied = true;
                    true
                }
                Some(Value::Boolean(false)) | Some(Value::Nil) | None => false,
                Some(Value::Integer(0)) => return Ok(Some(middle)),
                Some(Value::Integer(number)) => number < 0,
                Some(Value::Float(number)) => {
                    if number == 0.0 {
                        return Ok(Some(middle));
                    }
                    number < 0.0
                }
                Some(other) => panic!(
                    "wrong argument type {} (must be numeric, true, false or nil)",
                    other.type_name()
                ),
            };
            if smaller {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        if satisfied { Ok(Some(low)) } else { Ok(None) }
    }

    /// Ruby's Struct views and walks (#114) over the fields in definition
    /// order: `to_h` bare, or through a block answering a pair; `to_a` and
    /// `values`; `members`; `size` and `length`; `each` over the values;
    /// `each_pair` over symbol and value; and `select` and `filter`
    /// answering an array. `None` for any other name — the miss sentence's.
    fn struct_builtin(
        &mut self,
        receiver: &Value,
        name: &str,
        block: Option<&Block>,
    ) -> Option<Option<Value>> {
        let Value::Struct { fields, .. } = receiver else {
            return None;
        };
        let fields: Vec<(String, Value)> = fields.as_ref().clone();
        let answer = match (name, block) {
            ("to_h", None) => Value::hash(
                fields
                    .into_iter()
                    .map(|(field, value)| (Value::Symbol(field), value))
                    .collect(),
            ),
            ("to_a" | "values", None) => {
                Value::array(fields.into_iter().map(|(_, value)| value).collect())
            }
            ("members", None) => Value::array(
                fields
                    .into_iter()
                    .map(|(field, _)| Value::Symbol(field))
                    .collect(),
            ),
            ("size" | "length", None) => Value::Integer(fields.len() as i64),
            ("each", Some(block)) => {
                for (_, value) in fields {
                    self.run_block(block, vec![value]);
                    if let Some(interrupted) = self.block_interrupt() {
                        return Some(interrupted);
                    }
                }
                receiver.clone()
            }
            ("each_pair", Some(block)) => {
                for (field, value) in fields {
                    self.run_block(block, vec![Value::Symbol(field), value]);
                    if let Some(interrupted) = self.block_interrupt() {
                        return Some(interrupted);
                    }
                }
                receiver.clone()
            }
            ("select" | "filter", Some(block)) => {
                let mut kept = Vec::new();
                for (_, value) in fields {
                    let verdict = self.run_block(block, vec![value.clone()]);
                    if let Some(interrupted) = self.block_interrupt() {
                        return Some(interrupted);
                    }
                    match verdict {
                        Some(Value::Boolean(true)) => kept.push(value),
                        Some(Value::Boolean(false)) => {}
                        other => self.refuse_verdict(name, other),
                    }
                }
                Value::array(kept)
            }
            // The block's answer must be a pair; the refusals are Ruby's words.
            ("to_h", Some(block)) => {
                let mut pairs = Vec::new();
                for (field, value) in fields {
                    let answer = self.run_block(block, vec![Value::Symbol(field), value]);
                    if let Some(interrupted) = self.block_interrupt() {
                        return Some(interrupted);
                    }
                    match answer {
                        Some(Value::Array(pair)) if pair.len() == 2 => {
                            pairs.push((pair[0].clone(), pair[1].clone()))
                        }
                        Some(Value::Array(pair)) => panic!(
                            "element has wrong array length (expected 2, was {})",
                            pair.len()
                        ),
                        Some(other) => {
                            panic!("wrong element type {} (expected array)", other.type_name())
                        }
                        None => panic!("{}", Self::silent_block_sentence("to_h")),
                    }
                }
                Value::hash(pairs)
            }
            _ => return None,
        };
        Some(Some(answer))
    }

    /// `Array.new` in Ruby's arities: bare, by count (nil-filled, as
    /// Ruby's), by count and fill, by count and a block handed each index,
    /// or copied from an array.
    /// `Set.new`, `Set.new(enumerable)`, and either with a block (ADR 0082).
    /// What a value lends a set where a set takes any enumerable (#340,
    /// docs/ruby/sets.md): a struct that includes Enumerable stands for the
    /// elements its `each` yields, and anything else for itself.
    fn lent_to_a_set(&mut self, value: &Value) -> Value {
        if let Value::Struct { name, .. } = value
            && self.structs.get(name).is_some_and(|info| info.enumerable)
        {
            return Value::array(self.enumerable_elements(value));
        }
        value.clone()
    }

    fn set_new(&mut self, arguments: Vec<Value>, block: Option<&Block>) -> Option<Value> {
        let arguments: Vec<Value> = arguments
            .iter()
            .map(|argument| self.lent_to_a_set(argument))
            .collect();
        let candidates = match arguments.as_slice() {
            [] => Vec::new(),
            [source] => set_operand(source, "Set.new"),
            _ => panic!("Set.new takes 0 or 1 argument, got {}", arguments.len()),
        };
        self.mapped_set(candidates, block)
    }

    /// The set of `candidates`, each mapped through the block when there is
    /// one — `map`'s own walk, so a `break` inside it answers as it does
    /// there.
    fn mapped_set(&mut self, candidates: Vec<Value>, block: Option<&Block>) -> Option<Value> {
        let Some(block) = block else {
            return Some(Value::set(candidates));
        };
        let mapped = self.method_call(
            Value::array(candidates),
            "map",
            Vec::new(),
            Vec::new(),
            Some(block),
        )?;
        Some(match mapped {
            Value::Array(elements) => Value::set(elements.as_ref().clone()),
            interrupted => interrupted,
        })
    }

    /// A set's own surface (ADR 0082): membership by `eql?`, `add` and
    /// `delete` answering a new set, Ruby's algebra under its word names,
    /// the subset family, and Ruby 4's `join`, `flatten`, and `classify`.
    /// Enumerable's names walk the members as an array's do, and the walks
    /// that answer their receiver answer the set, as Ruby's do. A mutator
    /// names the spelling that answers a new set. `None` leaves the name to
    /// the general arms and the table's refusal.
    fn set_method(
        &mut self,
        members: &std::rc::Rc<Vec<Value>>,
        name: &str,
        arguments: &[Value],
        block: Option<&Block>,
    ) -> Option<Option<Value>> {
        if let Some(spelling) = set_mutator_spelling(name) {
            refusal("missing");
            panic!(
                "'{name}' mutates its receiver, and values never mutate here (ADR 0015) — {spelling}"
            );
        }
        // A block beside a name that takes none is the block arms' refusal,
        // as it is on an array.
        let own = matches!(
            name,
            "add"
                | "delete"
                | "difference"
                | "disjoint?"
                | "flatten"
                | "include?"
                | "intersect?"
                | "intersection"
                | "member?"
                | "proper_subset?"
                | "proper_superset?"
                | "subset?"
                | "superset?"
                | "union"
        );
        if own && block.is_some() {
            return None;
        }
        let answer = match (name, arguments) {
            ("add", [member]) => {
                let mut grown = members.as_ref().clone();
                if !grown.contains(member) {
                    grown.push(member.clone());
                }
                Value::Set(std::rc::Rc::new(grown))
            }
            ("delete", [member]) => Value::Set(std::rc::Rc::new(
                members
                    .iter()
                    .filter(|held| *held != member)
                    .cloned()
                    .collect(),
            )),
            ("include?" | "member?", [needle]) => Value::Boolean(members.contains(needle)),
            ("to_set", []) => Value::Set(members.clone()),
            ("union", [other]) => set_union(members, set_operand(other, "'union' on a set")),
            ("intersection", [other]) => {
                set_intersection(members, &set_operand(other, "'intersection' on a set"))
            }
            ("difference", [other]) => {
                set_difference(members, &set_operand(other, "'difference' on a set"))
            }
            ("subset?", [other]) => Value::Boolean(set_subset(members, set_argument(other, name))),
            ("superset?", [other]) => {
                Value::Boolean(set_subset(set_argument(other, name), members))
            }
            ("proper_subset?", [other]) => {
                let other = set_argument(other, name);
                Value::Boolean(members.len() < other.len() && set_subset(members, other))
            }
            ("proper_superset?", [other]) => {
                let other = set_argument(other, name);
                Value::Boolean(other.len() < members.len() && set_subset(other, members))
            }
            ("intersect?", [other]) => Value::Boolean(set_intersects(
                members,
                &set_operand(other, "'intersect?' on a set"),
            )),
            ("disjoint?", [other]) => Value::Boolean(!set_intersects(
                members,
                &set_operand(other, "'disjoint?' on a set"),
            )),
            ("flatten", []) => Value::set(set_flattened(members)),
            // The members grouped by the block's answer, each group a set,
            // in the order the answers were first seen.
            ("classify", []) if block.is_some() => {
                let block = block.expect("checked above");
                let mut groups: Vec<(Value, Vec<Value>)> = Vec::new();
                for member in members.iter().cloned() {
                    let key = self.run_block(block, vec![member.clone()]);
                    if let Some(interrupted) = self.block_interrupt() {
                        return Some(interrupted);
                    }
                    let key = key
                        .unwrap_or_else(|| panic!("{}", Self::silent_block_sentence("classify")));
                    match groups.iter_mut().find(|(held, _)| *held == key) {
                        Some((_, group)) => group.push(member),
                        None => groups.push((key, vec![member])),
                    }
                }
                Value::hash(
                    groups
                        .into_iter()
                        .map(|(key, group)| (key, Value::set(group)))
                        .collect(),
                )
            }
            (name, _) if set_shares_with_array(name) => {
                let walked = self.method_call(
                    Value::Array(members.clone()),
                    name,
                    arguments.to_vec(),
                    Vec::new(),
                    block,
                );
                let Some(walked) = walked else {
                    return Some(None);
                };
                match (name, walked) {
                    ("each" | "each_with_index" | "reverse_each", Value::Array(_)) => {
                        Value::Set(members.clone())
                    }
                    ("select" | "filter" | "find_all" | "reject", Value::Array(kept))
                        if block.is_some() =>
                    {
                        Value::set(kept.as_ref().clone())
                    }
                    (_, answer) => answer,
                }
            }
            _ => return None,
        };
        Some(Some(answer))
    }

    /// Whether a range holds a value (ADR 0081): Ruby's `cover?`, which is
    /// what `include?`, `member?`, and `===` ask too — by `<=>`, each open
    /// end reaching everything on its side. A value `<=>` cannot order
    /// against the ends is simply not inside.
    fn range_covers(&mut self, range: &Value, probe: &Value) -> bool {
        let (start, end, exclusive) = range_ends(range);
        let above = match start {
            None => true,
            Some(start) => comparable_pair(start, probe) && self.ordering_of(start, probe) <= 0,
        };
        if !above {
            return false;
        }
        match end {
            None => true,
            Some(end) => {
                comparable_pair(end, probe) && {
                    let ordering = self.ordering_of(probe, end);
                    if exclusive {
                        ordering < 0
                    } else {
                        ordering <= 0
                    }
                }
            }
        }
    }

    /// A pattern argument's match (ADR 0066): the whole `when` rule applied
    /// to a value (#403) — a type tests the type, a set asks membership, a
    /// struct that defines `===` is asked, a range covers, a regex matches a
    /// string or a symbol (#298), and anything else asks `==`.
    fn pattern_matches(&mut self, pattern: &Value, element: &Value) -> bool {
        self.case_equal(pattern, element)
    }

    /// `min` on a range (ADR 0081): its start, unless the range is empty —
    /// a start past its end, or at an excluded end — or beginless, which
    /// refuses in Ruby's words.
    fn range_minimum(&mut self, range: &Value) -> Value {
        let (start, end, exclusive) = range_ends(range);
        let Some(start) = start else {
            panic!("cannot get the minimum of beginless range");
        };
        if let Some(end) = end {
            let ordering = self.ordering_of(start, end);
            if ordering > 0 || (exclusive && ordering == 0) {
                return Value::Nil;
            }
        }
        Value::present(start.clone())
    }

    /// `max` on a range: its end, unless the range is empty or endless; an
    /// excluded integer end steps back one, and an excluded end of any
    /// other kind has no maximum to name — Ruby's words for both.
    fn range_maximum(&mut self, range: &Value) -> Value {
        let (start, end, exclusive) = range_ends(range);
        let Some(end) = end else {
            panic!("cannot get the maximum of endless range");
        };
        let top = if exclusive {
            // Ruby finds an excluded string end's maximum by walking
            // `succ`, which is unbuilt; that is the sentence a string
            // range's other walks give (#333).
            if matches!(end, Value::String(_)) {
                panic!(
                    "a string range is not walked here — Ruby's succ walk (\"a\"..\"e\") waits for a pull; write the strings out"
                );
            }
            let Value::Integer(end) = end else {
                panic!("cannot exclude non Integer end value");
            };
            Value::Integer(end - 1)
        } else {
            end.clone()
        };
        if let Some(start) = start
            && self.ordering_of(start, &top) > 0
        {
            return Value::Nil;
        }
        Value::present(top)
    }

    /// Ruby's `Range#overlap?` (#111) over any ends `<=>` orders: an empty
    /// range overlaps nothing, an excluded end does not reach, an open end
    /// reaches everything on its side.
    fn ranges_overlap(&mut self, left: &Value, right: &Value) -> bool {
        let (left_start, left_end, left_exclusive) = range_ends(left);
        let (right_start, right_end, right_exclusive) = range_ends(right);
        let empty = |this: &mut Self,
                     start: Option<&Value>,
                     end: Option<&Value>,
                     exclusive: bool| match (start, end) {
            (Some(start), Some(end)) => {
                let ordering = this.ordering_of(start, end);
                if exclusive {
                    ordering >= 0
                } else {
                    ordering > 0
                }
            }
            _ => false,
        };
        if empty(self, left_start, left_end, left_exclusive)
            || empty(self, right_start, right_end, right_exclusive)
        {
            return false;
        }
        // A start reaches an end when nothing bounds it, or when it sits at
        // or before the end — before only, where the end is excluded.
        let reaches = |this: &mut Self,
                       start: Option<&Value>,
                       end: Option<&Value>,
                       exclusive: bool| match (start, end) {
            (Some(start), Some(end)) => {
                let ordering = this.ordering_of(start, end);
                if exclusive {
                    ordering < 0
                } else {
                    ordering <= 0
                }
            }
            _ => true,
        };
        reaches(self, left_start, right_end, right_exclusive)
            && reaches(self, right_start, left_end, left_exclusive)
    }

    /// `bsearch` over a range (#111, ADR 0081): the integers of a bounded
    /// integer range; the doubles of a float range, searched over their
    /// ordered bit patterns as Ruby's is; and an open range probed outward
    /// in doubling strides until the answer is bracketed, then searched.
    fn range_bsearch(&mut self, range: &Value, block: &Block) -> Option<Value> {
        let (start, end, exclusive) = range_ends(range);
        let floats = matches!(start, Some(Value::Float(_))) || matches!(end, Some(Value::Float(_)));
        let key_of = |end: &Value| -> i64 {
            match end {
                Value::Integer(number) if floats => ordered_float_key(*number as f64),
                Value::Integer(number) => *number,
                Value::Float(number) => ordered_float_key(*number),
                other => panic!("can't do binary search for {}", other.type_name()),
            }
        };
        let value_of_key = move |key: i64| -> Value {
            if floats {
                Value::Float(float_from_ordered_key(key))
            } else {
                Value::Integer(key)
            }
        };
        let low = start.map(key_of);
        let high = end.map(|end| {
            if exclusive {
                key_of(end) - 1
            } else {
                key_of(end)
            }
        });
        let (low, high) = match (low, high) {
            (Some(low), Some(high)) => (low, high),
            (Some(low), None) => {
                // Probe upward until the block is satisfied at or past
                // some key, which bounds the search.
                let mut stride: i64 = 1;
                let mut high = low;
                loop {
                    match self.bsearch_direction(block, &value_of_key(high)) {
                        Err(interrupted) => return interrupted,
                        Ok(true) => break,
                        Ok(false) => {}
                    }
                    high = low.saturating_add(stride);
                    // A saturated stride has reached the key line's edge.
                    if stride == i64::MAX {
                        break;
                    }
                    stride = stride.saturating_mul(2);
                }
                (low, high)
            }
            (None, Some(high)) => {
                // Probe downward until the block is unsatisfied before
                // some key.
                let mut stride: i64 = 1;
                let mut low = high;
                loop {
                    match self.bsearch_direction(block, &value_of_key(low)) {
                        Err(interrupted) => return interrupted,
                        Ok(false) => break,
                        Ok(true) => {}
                    }
                    low = high.saturating_sub(stride);
                    if stride == i64::MAX {
                        break;
                    }
                    stride = stride.saturating_mul(2);
                }
                (low, high)
            }
            (None, None) => {
                panic!("a range without both ends cannot be searched — give it a start and an end")
            }
        };
        if high < low {
            return Some(Value::Nil);
        }
        // The span may run most of the key line, so it is counted wide.
        let count = (i128::from(high) - i128::from(low) + 1) as usize;
        let key_at = |position: usize| (i128::from(low) + position as i128) as i64;
        let found = self.binary_search(count, |position| value_of_key(key_at(position)), block);
        match found {
            Err(interrupted) => interrupted,
            Ok(None) => Some(Value::Nil),
            Ok(Some(position)) => Some(Value::present(value_of_key(key_at(position)))),
        }
    }

    /// One probe of a `bsearch` block: true when the answer lies at or
    /// before this element (a true, a zero, or a negative number), false
    /// when it lies after (a false, a nil, or a positive number).
    fn bsearch_direction(&mut self, block: &Block, element: &Value) -> Result<bool, Option<Value>> {
        let verdict = self.run_block(block, vec![element.clone()]);
        if let Some(interrupted) = self.block_interrupt() {
            return Err(interrupted);
        }
        Ok(match verdict {
            Some(Value::Boolean(true)) => true,
            Some(Value::Boolean(false)) | Some(Value::Nil) | None => false,
            Some(Value::Integer(number)) => number <= 0,
            Some(Value::Float(number)) => number <= 0.0,
            Some(other) => panic!(
                "wrong argument type {} (must be numeric, true, false or nil)",
                other.type_name()
            ),
        })
    }

    fn array_new(&mut self, arguments: Vec<Value>, block: Option<&Block>) -> Option<Value> {
        match arguments.as_slice() {
            [] => Some(Value::array(Vec::new())),
            [Value::Array(elements)] => Some(Value::array(elements.as_ref().clone())),
            [Value::Integer(count)] | [Value::Integer(count), _] => {
                if *count < 0 {
                    panic!("negative array size");
                }
                let count = *count as usize;
                if let Some(block) = block {
                    if arguments.len() == 2 {
                        panic!("Array.new takes a fill or a block, not both");
                    }
                    let mut built = Vec::with_capacity(count);
                    for index in 0..count {
                        let value = self.run_block(block, vec![Value::Integer(index as i64)]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        built.push(value.unwrap_or_else(|| {
                            panic!("{}", Self::silent_block_sentence("Array.new"))
                        }));
                    }
                    return Some(Value::array(built));
                }
                let fill = arguments.get(1).cloned().unwrap_or(Value::Nil);
                Some(Value::array(vec![fill; count]))
            }
            [_, _, _, ..] => panic!("Array.new takes 0 to 2 arguments, got {}", arguments.len()),
            [other, ..] => panic!("Array.new takes a count or an array, got {}", other.shown()),
        }
    }

    fn construct_struct(
        &mut self,
        receiver: &Expression,
        arguments: &[Expression],
        keyword_arguments: &[(String, Expression)],
    ) -> Value {
        // A struct name is either bare (resolved outward from where we
        // stand) or a `::` path (already absolute) — ADR 0021.
        let written = match receiver {
            Expression::Variable(name) => name.clone(),
            Expression::Path(path) => path.join("::"),
            other => panic!("new needs a struct name receiver, got {other:?}"),
        };
        let (struct_name, info) = Self::resolve(&self.module_path, &written, &self.structs)
            .map(|(found, info)| (found, info.clone()))
            .unwrap_or_else(|| {
                // `Thread.new`, `Object.new` (#135): the rewrite, not a
                // missing struct.
                if let Some(sentence) = crate::lexer::retired_sentence(&written) {
                    panic!("{sentence}");
                }
                panic!("undefined struct {written}")
            });
        let struct_name = &struct_name;
        let fields = info.fields.clone();
        if !arguments.is_empty() {
            panic!("{struct_name}.new takes keyword arguments, not positional ones");
        }
        let provided: Vec<(String, Value)> = keyword_arguments
            .iter()
            .map_while(|(label, expression)| Some((label.clone(), self.operand(expression)?)))
            .collect();
        // An argument that unwound (#208): the caller sees the pending signal.
        if self.pending.is_some() {
            return Value::Nil;
        }
        Self::fill_fields(struct_name, &fields, provided)
    }

    /// The raw kwargs-in-fields-out layer, shared by `new` on a plain struct
    /// and `fields(...)` inside a defined one (ADR 0031).
    fn fill_fields(struct_name: &str, fields: &[String], provided: Vec<(String, Value)>) -> Value {
        for (label, _) in &provided {
            if !fields.contains(label) {
                panic!("{struct_name} has no field {label}");
            }
        }
        let ordered: Vec<(String, Value)> = fields
            .iter()
            .map(|field| {
                let value = provided
                    .iter()
                    .find(|(label, _)| label == field)
                    .unwrap_or_else(|| panic!("{struct_name}.new is missing field {field}"))
                    .1
                    .clone();
                (field.clone(), value)
            })
            .collect();
        Value::Struct {
            fields: std::rc::Rc::new(ordered),
            name: struct_name.to_string(),
        }
    }

    /// The struct this `new` receiver resolves to, when that struct defined
    /// its own `new` (ADR 0031): `(qualified struct, qualified function)`.
    /// What `value.class` answers (ADR 0074): a struct's qualified name, a
    /// builtin's type name. An enum case, a wrapper, and a type itself have
    /// no class to answer and say so.
    fn class_of(value: &Value) -> Value {
        match value {
            Value::Struct { name, .. } => Value::Type(name.clone()),
            Value::EnumCase { name, .. } => {
                panic!(":{name} is an enum case, which has no class — match it with case/in")
            }
            Value::Type(name) => panic!("{name} is a type, which has no class"),
            Value::Some(_) | Value::Failure(_) => {
                panic!("{} has no class — unwrap it first", value.inspect())
            }
            other => Value::Type(other.type_name()),
        }
    }

    /// A method on a type value: `name`, `new`, and the type's own functions —
    /// what the written name `Token` answers, reached through a value.
    fn type_receiver_call(
        &mut self,
        type_name: &str,
        name: &str,
        arguments: Vec<Value>,
        keyword_arguments: Vec<(String, Value)>,
        block: Option<&Block>,
    ) -> Option<Value> {
        if name == "name" && arguments.is_empty() {
            return Some(Value::String(type_name.to_string()));
        }
        if matches!(
            type_name,
            "Array"
                | "Boolean"
                | "Float"
                | "Hash"
                | "Integer"
                | "JSON"
                | "Random"
                | "Range"
                | "Set"
                | "String"
                | "Symbol"
                | "System"
                | "Complex"
                | "Rational"
                | "Regexp"
        ) {
            return self.builtin_type_function(
                type_name,
                name,
                arguments,
                keyword_arguments,
                block,
            );
        }
        if name == "new" {
            // A defined `new` replaces the raw constructor (ADR 0031), as it
            // does on the written name.
            let qualified_new = format!("{type_name}::new");
            if self.methods.contains_key(&qualified_new) {
                self.pending_fields = Some(type_name.to_string());
                return self.call(&qualified_new, arguments, keyword_arguments);
            }
            let fields = Self::resolve(&self.module_path, type_name, &self.structs)
                .map(|(_, info)| info.fields.clone())
                .unwrap_or_else(|| panic!("undefined struct {type_name}"));
            if !arguments.is_empty() {
                panic!("{type_name}.new takes keyword arguments, not positional ones");
            }
            return Some(Self::fill_fields(type_name, &fields, keyword_arguments));
        }
        let qualified = format!("{type_name}::{name}");
        if self.methods.contains_key(&qualified) {
            return self.call(&qualified, arguments, keyword_arguments);
        }
        panic!("{type_name} has no {name}");
    }

    fn defined_new(&self, receiver: &Expression) -> Option<(String, String)> {
        let written = match receiver {
            Expression::Variable(name) => {
                if self.variables.contains_key(name) {
                    return None;
                }
                name.clone()
            }
            Expression::Path(path) => path.join("::"),
            _ => return None,
        };
        let (struct_name, _) = Self::resolve(&self.module_path, &written, &self.structs)?;
        let qualified_new = format!("{struct_name}::new");
        if self.methods.contains_key(&qualified_new) {
            return Some((struct_name, qualified_new));
        }
        None
    }

    /// Built-in methods on values — read-only on purpose; mutation is a
    /// language-design decision the seed doesn't get to make.
    fn method_call(
        &mut self,
        receiver: Value,
        name: &str,
        arguments: Vec<Value>,
        keyword_arguments: Vec<(String, Value)>,
        block: Option<&Block>,
    ) -> Option<Value> {
        // A keyword a builtin does not take refuses before any arm can
        // answer without reading it (#264). A struct's own methods and
        // `with`, a type's functions, and the builtins that take one —
        // `sample(random:)`, `shuffle(random:)`,
        // `named_captures(symbolize_names:)` — read their own.
        if let Some((label, _)) = keyword_arguments.first()
            && !matches!(receiver, Value::Struct { .. } | Value::Type(_))
            && !(matches!(receiver, Value::Array(_)) && matches!(name, "sample" | "shuffle"))
            && !(matches!(receiver, Value::MatchData(_)) && name == "named_captures")
            && !(matches!(receiver, Value::String(_)) && matches!(name, "each_line" | "lines"))
        {
            panic!("'{name}' takes no keyword arguments, got {label}:");
        }
        // `minmax` is `min` and `max` together (#104), each a maybe, and a
        // comparator block goes to both, refused by the name written (#485).
        if let Some(block) = block
            && name == "minmax"
            && arguments.is_empty()
            && matches!(receiver, Value::Array(_) | Value::Range { .. })
        {
            let elements: Vec<Value> = match &receiver {
                Value::Array(elements) => elements.iter().cloned().collect(),
                _ => range_elements(&receiver),
            };
            let low = match self.block_extreme(elements.clone(), block, name, false) {
                Ok(best) => best,
                Err(interrupted) => return interrupted,
            };
            let high = match self.block_extreme(elements, block, name, true) {
                Ok(best) => best,
                Err(interrupted) => return interrupted,
            };
            return Some(Value::array(vec![
                low.map_or(Value::Nil, Value::present),
                high.map_or(Value::Nil, Value::present),
            ]));
        }
        if name == "minmax"
            && arguments.is_empty()
            && matches!(receiver, Value::Array(_) | Value::Range { .. })
        {
            let low = self.method_call(receiver.clone(), "min", Vec::new(), Vec::new(), block);
            if self.pending.is_some() {
                return None;
            }
            let high = self.method_call(receiver, "max", Vec::new(), Vec::new(), block);
            if self.pending.is_some() {
                return None;
            }
            return Some(Value::array(vec![
                low.unwrap_or(Value::Nil),
                high.unwrap_or(Value::Nil),
            ]));
        }
        // `max(n)` and `min(n)` (#413): that many, the greatest or the
        // least first, by `<=>` or by a comparator block — the sort, cut
        // short. An array's elements, a range's, a hash's pairs, and a
        // set's members alike, as Ruby's.
        if matches!(name, "max" | "min")
            && let [Value::Integer(count)] = arguments.as_slice()
            && matches!(
                receiver,
                Value::Array(_) | Value::Range { .. } | Value::Hash(_) | Value::Set(_)
            )
        {
            if *count < 0 {
                panic!("negative size ({count})");
            }
            let count = *count as usize;
            // A range of integers is counted from its end, or its start,
            // walking only what it answers: an open end on the other side
            // is no matter, and a range too long to walk is not walked.
            if block.is_none()
                && matches!(receiver, Value::Range { .. })
                && let Some((start, end, exclusive)) = integer_ends(&receiver)
            {
                return Some(Value::array(integer_range_extremes(
                    start, end, exclusive, name, count,
                )));
            }
            let elements = Value::array(set_operand(&receiver, &format!("'{name}'")));
            let sorted = self.method_call(elements, "sort", Vec::new(), Vec::new(), block);
            if self.pending.is_some() {
                return None;
            }
            let Some(Value::Array(sorted)) = sorted else {
                unreachable!("sort answers an array");
            };
            let ordered: Vec<Value> = if name == "max" {
                sorted.iter().rev().cloned().collect()
            } else {
                sorted.iter().cloned().collect()
            };
            return Some(Value::array(ordered.into_iter().take(count).collect()));
        }
        // `value.class` answers the type (ADR 0074) — the static kind of
        // reflection: a name with `new`, its type functions, and `name`. A
        // nil receiver falls through to nil's own refusal.
        if name == "class"
            && arguments.is_empty()
            && block.is_none()
            && !matches!(receiver, Value::Nil)
        {
            return Some(Self::class_of(&receiver));
        }
        // `lines` and `each_line` with a separator or `chomp:` (#313), Ruby's:
        // each piece ends with the separator unless `chomp:` takes it off.
        // With a block the pieces are handed over and the string comes
        // back; without one they are the answer.
        // `lines` takes no block: one beside it falls through to the
        // general refusal, never run and never ignored.
        if let Value::String(text) = &receiver
            && matches!(name, "each_line" | "lines")
            && (!arguments.is_empty() || !keyword_arguments.is_empty())
            && (block.is_none() || name == "each_line")
        {
            let pieces = separated_lines(text, name, &arguments, &keyword_arguments);
            let Some(block) = block else {
                return Some(Value::array(
                    pieces.into_iter().map(Value::String).collect(),
                ));
            };
            for piece in pieces {
                self.run_block(block, vec![Value::String(piece)]);
                if let Some(interrupted) = self.block_interrupt() {
                    return interrupted;
                }
            }
            return Some(receiver);
        }
        // `split` with a block (#318), Ruby's: each piece the blockless
        // call would answer is handed over, and the string comes back.
        if let (Value::String(_), "split", Some(block)) = (&receiver, name, block) {
            let pieces =
                self.method_call(receiver.clone(), name, arguments.clone(), Vec::new(), None);
            if let Some(Value::Array(pieces)) = pieces {
                for piece in pieces.iter().cloned() {
                    self.run_block(block, vec![piece]);
                    if let Some(interrupted) = self.block_interrupt() {
                        return interrupted;
                    }
                }
                return Some(receiver);
            }
        }
        // The tower's methods (ADR 0085): a rational's and a complex's own,
        // and the names every real answers — before the integer and float
        // arms, so `1.quo(2)` is a rational and `3.to_r` exists.
        if block.is_none()
            && let Some(answer) = crate::tower::method(&receiver, name, &arguments)
        {
            return Some(answer);
        }
        // `match` with a block (#215), Ruby's: the block runs only on a
        // match, given it, and the call answers the block's result — a maybe,
        // nil when nothing matched and the block never ran. A pattern, a
        // string, and a symbol all take it (#319).
        // Arguments `match` does not take fall through to the general
        // refusals, as they do without a block.
        if let Some(block) = block
            && matches!(
                receiver,
                Value::Regex(_) | Value::String(_) | Value::Symbol(_)
            )
            && name == "match"
            && let Some(found) = crate::regexp::method(&receiver, name, &arguments)
        {
            if matches!(found, Value::Nil) {
                return Some(Value::Nil);
            }
            let result = self.run_block(block, vec![found]);
            if let Some(interrupted) = self.block_interrupt() {
                return interrupted;
            }
            return Some(Value::present(result.unwrap_or(Value::Nil)));
        }
        // `named_captures(symbolize_names:)` (#215): symbol keys, made from
        // the group names as ADR 0071 allows. The flag is a Boolean, as
        // JSON.parse's is — no truthiness to read "truly" or nil by.
        if let Value::MatchData(_) = &receiver
            && name == "named_captures"
            && !keyword_arguments.is_empty()
        {
            let mut symbolize_names = false;
            for (label, value) in &keyword_arguments {
                match (label.as_str(), value) {
                    ("symbolize_names", Value::Boolean(flag)) => symbolize_names = *flag,
                    ("symbolize_names", other) => panic!(
                        "named_captures takes true or false for symbolize_names:, got {}",
                        other.shown()
                    ),
                    (other, _) => panic!(
                        "named_captures does not take {other}: — symbolize_names: is its one keyword"
                    ),
                }
            }
            let captures = crate::regexp::method(&receiver, name, &arguments)
                .unwrap_or_else(|| panic!("named_captures takes 0 arguments"));
            if !symbolize_names {
                return Some(captures);
            }
            let Value::Hash(pairs) = captures else {
                unreachable!("named_captures answers a hash")
            };
            return Some(Value::hash(
                pairs
                    .iter()
                    .map(|(key, value)| match key {
                        Value::String(text) => (Value::Symbol(text.clone()), value.clone()),
                        other => (other.clone(), value.clone()),
                    })
                    .collect(),
            ));
        }
        // A pattern's, a match's, and a string's regex-taking names (ADR
        // 0086), before the string arms so a pattern argument is never
        // mistaken for a missing string.
        if block.is_none()
            && let Some(answer) = crate::regexp::method(&receiver, name, &arguments)
        {
            return Some(answer);
        }
        // A set's own names (ADR 0082), then Ruby's Enumerable through its
        // members; any other name falls through to the general arms and the
        // table's refusal.
        if let Value::Set(members) = &receiver {
            let members = members.clone();
            let arguments = if matches!(
                name,
                "difference" | "disjoint?" | "intersect?" | "intersection" | "union"
            ) {
                arguments
                    .iter()
                    .map(|argument| self.lent_to_a_set(argument))
                    .collect()
            } else {
                arguments.clone()
            };
            if let Some(answered) = self.set_method(&members, name, &arguments, block) {
                return answered;
            }
        }
        // The names every value answers — `to_s`, the presence predicates,
        // `eql?` — stay the general arms' below.
        if let Value::Type(type_name) = &receiver
            && !matches!(name, "to_s" | "eql?" | "failure?" | "nil?" | "some?")
        {
            let type_name = type_name.clone();
            return self.type_receiver_call(&type_name, name, arguments, keyword_arguments, block);
        }
        // A symbol answers Ruby's text queries about its name (#112), and
        // `to_sym` answers itself (ADR 0071).
        if let Value::Symbol(text) = &receiver
            && block.is_none()
        {
            if matches!(name, "name" | "id2name") && arguments.is_empty() {
                return Some(Value::String(text.clone()));
            }
            if matches!(name, "to_sym" | "intern") && arguments.is_empty() {
                return Some(receiver.clone());
            }
            // A symbol's text is UTF-8 like every string's (ADR 0069).
            if name == "encoding" && arguments.is_empty() {
                return Some(Value::String("UTF-8".to_string()));
            }
            // The case changers and `succ` answer a symbol of the changed
            // name, as Ruby's do — the string's answer, made a symbol again.
            if matches!(
                name,
                "capitalize" | "downcase" | "next" | "succ" | "swapcase" | "upcase"
            ) && arguments.is_empty()
            {
                return self
                    .method_call(
                        Value::String(text.clone()),
                        name,
                        arguments,
                        keyword_arguments,
                        None,
                    )
                    .map(|answer| match answer {
                        Value::String(changed) => Value::Symbol(changed),
                        other => other,
                    });
            }
            if matches!(
                name,
                "empty?" | "end_with?" | "length" | "size" | "slice" | "start_with?"
            ) {
                return self.method_call(
                    Value::String(text.clone()),
                    name,
                    arguments,
                    keyword_arguments,
                    None,
                );
            }
        }
        // `with` builds an updated copy of an immutable struct.
        if name == "with" {
            let Value::Struct { fields, name } = receiver else {
                panic!("with is only for structs, got {receiver:?}")
            };
            if !arguments.is_empty() {
                panic!("{name}.with takes keyword arguments, not positional ones");
            }
            for (label, _) in &keyword_arguments {
                if !fields.iter().any(|(field, _)| field == label) {
                    panic!("{name} has no field {label}");
                }
            }
            let updated = fields
                .iter()
                .map(|(field, value)| {
                    let value = keyword_arguments
                        .iter()
                        .find(|(label, _)| label == field)
                        .map(|(_, new_value)| new_value.clone())
                        .unwrap_or_else(|| value.clone());
                    (field.clone(), value)
                })
                .collect();
            return Some(Value::Struct {
                fields: std::rc::Rc::new(updated),
                name,
            });
        }
        // What the core defined for a builtin type answers before the
        // floor's own arm for it (ADR 0093), run as a struct's method is:
        // `self` is the value, and a block is handed over the same way.
        // It answers the calls it was written for: one with a count of
        // arguments it does not take goes on to the floor, whose refusal
        // for that shape stands.
        if let Some(type_name) = Self::core_type_of(&receiver)
            && let Some(method) = self
                .core_types
                .get(type_name)
                .and_then(|methods| methods.get(name))
                .cloned()
            && arguments.len() <= method.parameters.len()
            && arguments.len()
                >= method
                    .parameters
                    .iter()
                    .take_while(|parameter| parameter.default.is_none())
                    .count()
            && block.is_some() == Self::method_yields(&method)
        {
            let handed = block.map(|block| {
                std::rc::Rc::new(std::cell::RefCell::new(HandedBlock {
                    block: block.clone(),
                    collects: false,
                    method: name.to_string(),
                    language: true,
                    home: self.home_depth,
                    outer: self.current_block.clone(),
                    scope: self.variables.clone(),
                }))
            });
            let outer = std::mem::replace(&mut self.current_block, handed.clone());
            let result = self.call_struct_method(
                type_name.to_string(),
                receiver,
                method,
                arguments,
                keyword_arguments,
            );
            if let Some(handed) = handed {
                self.variables = handed.borrow().scope.clone();
            }
            self.current_block = outer;
            return result;
        }
        // Struct methods dispatch before field access (#27): token.integer?
        if let Value::Struct {
            name: struct_name, ..
        } = &receiver
        {
            let method = self
                .structs
                .get(struct_name)
                .and_then(|info| info.methods.get(name))
                .cloned();
            if let Some(method) = method {
                let struct_name = struct_name.clone();
                // A block handed to a struct's own method (#110) is swapped
                // in for the call and put back after, as a top-level call's
                // is: its `yield` reaches it, and what the block rebound
                // belongs to the caller.
                let handed = block.map(|block| {
                    std::rc::Rc::new(std::cell::RefCell::new(HandedBlock {
                        block: block.clone(),
                        collects: false,
                        method: name.to_string(),
                        language: false,
                        home: self.home_depth,
                        outer: self.current_block.clone(),
                        scope: self.variables.clone(),
                    }))
                });
                let outer = std::mem::replace(&mut self.current_block, handed.clone());
                let result = self.call_struct_method(
                    struct_name,
                    receiver,
                    method,
                    arguments,
                    keyword_arguments,
                );
                if let Some(handed) = handed {
                    self.variables = handed.borrow().scope.clone();
                }
                self.current_block = outer;
                return result;
            }
        }
        // `sample(random:)` and `shuffle(random:)` (ADR 0065): the one
        // keyword a builtin takes, naming the generator to draw from.
        if let Value::Array(elements) = &receiver
            && matches!(name, "sample" | "shuffle")
            && !keyword_arguments.is_empty()
        {
            let elements = elements.clone();
            return Some(self.drawn_from(&elements, name, &arguments, &keyword_arguments));
        }
        if !keyword_arguments.is_empty() {
            panic!("keyword arguments are only for struct new, with, and struct methods so far");
        }
        if let Value::Struct { fields, .. } = &receiver
            && arguments.is_empty()
        {
            if block.is_none()
                && let Some((_, value)) = fields.iter().find(|(field, _)| field == name)
            {
                return Some(value.clone());
            }
            // An Enumerable struct's elements come before the Struct views
            // (#110): its `to_a` is what its `each` yields.
            if let Value::Struct {
                name: struct_name, ..
            } = &receiver
                && enumerable_name(name)
                && self
                    .structs
                    .get(struct_name)
                    .is_some_and(|info| info.enumerable)
            {
                let elements = self.enumerable_elements(&receiver);
                let answer = self.method_call(
                    Value::array(elements),
                    name,
                    arguments,
                    keyword_arguments,
                    block,
                )?;
                // The walks that answer their receiver answer the struct,
                // as Ruby's Enumerable does — not the gathered array.
                if block.is_some() && matches!(name, "each_with_index" | "reverse_each") {
                    return Some(receiver);
                }
                return Some(answer);
            }
            // Ruby's Struct views and walks (#114), after the struct's own
            // methods and fields, so a field named `size` still wins — as
            // Ruby's accessor does.
            if let Some(answer) = self.struct_builtin(&receiver, name, block) {
                return answer;
            }
        }
        // An Enumerable struct (#110) answers Ruby's Enumerable through its
        // own `each`: the elements it yields, then the array's arm — after
        // its own methods and fields, which came first above.
        if let Value::Struct {
            name: struct_name, ..
        } = &receiver
            && enumerable_name(name)
            && self
                .structs
                .get(struct_name)
                .is_some_and(|info| info.enumerable)
        {
            let elements = self.enumerable_elements(&receiver);
            return self.method_call(
                Value::array(elements),
                name,
                arguments,
                keyword_arguments,
                block,
            );
        }
        if let Value::Struct {
            name: struct_name, ..
        } = &receiver
            && arguments.is_empty()
            && block.is_none()
        {
            // to_s and the three predicates fall through to the generic arms —
            // `failure?` included, since `return value if value.failure?` is
            // the propagation toolkit (ADR 0044) and a struct is the commonest
            // thing a fallible def answers (#92).
            if !matches!(name, "eql?" | "failure?" | "nil?" | "some?" | "to_s") {
                // Ruby's Struct lookups by a runtime name (ADR 0062): the
                // fields are names only, and `to_h` carries the dynamic case.
                if matches!(name, "dig" | "values_at" | "deconstruct_keys") {
                    panic!(
                        "'{name}' is not a {struct_name}'s — its fields are read by their bare names; for a name decided at runtime, write 'to_h.{name}'"
                    );
                }
                // A removed Ruby method names its rewrite (#135).
                if let Some(sentence) = crate::lexer::retired_sentence(name) {
                    panic!("{sentence}");
                }
                panic!(
                    "{} is {} {struct_name}, which has no method '{name}'",
                    receiver.shown(),
                    Value::article_for(struct_name)
                );
            }
        }
        // A range behaves as its elements do: `(1..n).each` is the counted
        // loop (ADR 0019). `include?` answers without walking, so endless
        // and beginless ranges can answer it too.
        if let Value::Range { .. } = &receiver {
            let (start, end, exclusive) = range_ends(&receiver);
            // A range's own answers (#111): its ends, each a maybe where
            // the range is open; whether the end is excluded; and bare
            // `first`/`last`, which are its ends, so `(0...0).first` is 0
            // as in Ruby, an open end refusing in Ruby's words.
            if arguments.is_empty() && block.is_none() {
                match name {
                    "exclude_end?" => return Some(Value::Boolean(exclusive)),
                    "begin" => {
                        return Some(
                            start.map_or(Value::Nil, |start| Value::present(start.clone())),
                        );
                    }
                    "end" => {
                        return Some(end.map_or(Value::Nil, |end| Value::present(end.clone())));
                    }
                    "first" => {
                        return Some(start.cloned().unwrap_or_else(|| {
                            panic!("cannot get the first element of beginless range")
                        }));
                    }
                    "last" => {
                        return Some(end.cloned().unwrap_or_else(|| {
                            panic!("cannot get the last element of endless range")
                        }));
                    }
                    _ => {}
                }
            }
            // Whether two ranges share an element (#111), Ruby's rule: an
            // empty range overlaps nothing, an excluded end does not reach,
            // an open end reaches everything on its side.
            if name == "overlap?" && block.is_none() {
                return Some(match arguments.as_slice() {
                    [other @ Value::Range { .. }] => {
                        let other = other.clone();
                        Value::Boolean(self.ranges_overlap(&receiver, &other))
                    }
                    [other] => panic!("wrong argument type {} (expected Range)", other.type_name()),
                    _ => {
                        refusal("arity");
                        panic!("'overlap?' takes 1 argument, got {}", arguments.len())
                    }
                });
            }
            // `cover?` and `member?` ask what `include?` asks: a range of
            // integers has no gap between the two.
            if matches!(name, "include?" | "cover?" | "member?")
                && let [probe] = arguments.as_slice()
            {
                let probe = probe.clone();
                return Some(Value::Boolean(self.range_covers(&receiver, &probe)));
            }
            if matches!(name, "to_a" | "entries") && arguments.is_empty() {
                return Some(Value::array(range_elements(&receiver)));
            }
            // `step` with a block (#333): each value handed over and the
            // range answered, as Ruby's does — asked here, before the walk
            // below turns the range into its elements, which a float
            // range has none of.
            if let Some(block) = block
                && name == "step"
                && let Some(steps) = range_steps(&receiver, &arguments)
            {
                for value in steps {
                    self.run_block(block, vec![value]);
                    if let Some(interrupted) = self.block_interrupt() {
                        return interrupted;
                    }
                }
                return Some(receiver);
            }
            // The walks that answer the range itself, as Ruby's do.
            if let Some(block) = block
                && matches!(name, "each" | "each_with_index" | "reverse_each")
                && arguments.is_empty()
            {
                let mut elements = range_elements(&receiver);
                if name == "reverse_each" {
                    elements.reverse();
                }
                for (index, element) in elements.into_iter().enumerate() {
                    let handed = if name == "each_with_index" {
                        vec![element, Value::Integer(index as i64)]
                    } else {
                        vec![element]
                    };
                    self.run_block(block, handed);
                    if let Some(interrupted) = self.block_interrupt() {
                        return interrupted;
                    }
                }
                return Some(receiver);
            }
            // A range walks as its array — except `index`, `rindex`,
            // `each_index`, and `rfind`, which Ruby's Range lacks (its
            // Enumerable has `find_index` and `find`), and the array's own
            // combinatorics and `bsearch_index` (#104); `cycle` is
            // Enumerable's, with or without a block.
            if (block.is_some()
                && !matches!(
                    name,
                    "index"
                        | "rindex"
                        | "each_index"
                        | "rfind"
                        | "bsearch"
                        | "bsearch_index"
                        | "combination"
                        | "permutation"
                        | "repeated_combination"
                        | "repeated_permutation"
                        | "product"
                ))
                || matches!(
                    name,
                    "length" | "size" | "count" | "sum" | "first" | "last" | "cycle"
                )
            {
                let elements = range_elements(&receiver);
                return self.method_call(
                    Value::array(elements),
                    name,
                    arguments,
                    Vec::new(),
                    block,
                );
            }
        }
        // A hash walks as its pairs (#105): Ruby's Enumerable over a hash
        // yields `[key, value]`, which a two-parameter block spreads (ADR
        // 0057). The names a hash answers for itself — `each`, `select`,
        // `reject`, and kin, which yield two values or answer a hash — stay
        // its own; the two Enumerable walks that answer the hash itself are
        // run here so they do.
        if let Value::Hash(pairs) = &receiver
            && hash_walks_as_pairs(name, block.is_some())
        {
            let elements: Vec<Value> = pairs
                .iter()
                .map(|(key, value)| Value::array(vec![key.clone(), value.clone()]))
                .collect();
            if let Some(block) = block
                && matches!(name, "each_with_index" | "reverse_each")
            {
                if !arguments.is_empty() {
                    refusal("arity");
                    panic!("'{name}' takes 0 arguments, got {}", arguments.len());
                }
                let ordered: Vec<Value> = if name == "reverse_each" {
                    elements.into_iter().rev().collect()
                } else {
                    elements
                };
                for (index, pair) in ordered.into_iter().enumerate() {
                    let handed = if name == "each_with_index" {
                        vec![pair, Value::Integer(index as i64)]
                    } else {
                        vec![pair]
                    };
                    self.run_block(block, handed);
                    if let Some(interrupted) = self.block_interrupt() {
                        return interrupted;
                    }
                }
                return Some(receiver);
            }
            return self.method_call(Value::array(elements), name, arguments, Vec::new(), block);
        }
        if let Some(block) = block {
            return match (&receiver, name, arguments.as_slice()) {
                // A string's walks (#106): its characters — graphemes (ADR
                // 0038) — its lines with their newlines, and `upto`, its
                // successors up to and including the end. Each answers the
                // string.
                (Value::String(text), "each_char" | "each_grapheme_cluster" | "each_line", []) => {
                    let pieces: Vec<String> = if name == "each_line" {
                        text.split_inclusive('\n').map(str::to_string).collect()
                    } else {
                        text.graphemes(true).map(str::to_string).collect()
                    };
                    for piece in pieces {
                        self.run_block(block, vec![Value::String(piece)]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                // The byte and codepoint walks (#106), each answering the
                // string, as `bytes` and `codepoints` answer the arrays.
                (Value::String(text), "each_byte" | "each_codepoint", []) => {
                    let numbers: Vec<i64> = if name == "each_byte" {
                        text.bytes().map(|byte| byte as i64).collect()
                    } else {
                        text.chars().map(|character| character as i64).collect()
                    };
                    for number in numbers {
                        self.run_block(block, vec![Value::Integer(number)]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                // `sub`, `gsub`, and `scan` with a pattern and a block (ADR
                // 0086): the block receives the matched text — `scan`'s the
                // groups as an array when the pattern has any — and the two
                // replacers answer the new string, `scan` its receiver.
                (Value::String(text), "sub" | "gsub", [Value::Regex(pattern)]) => {
                    let mut result = String::new();
                    let mut copied_to = 0;
                    let matches = if name == "gsub" {
                        pattern.all(text)
                    } else {
                        pattern.search(text).into_iter().collect()
                    };
                    for found in matches {
                        let (start, end) = found.spans[0].expect("a match has a whole");
                        result.push_str(&text[copied_to..start]);
                        let matched = Value::String(found.matched().to_string());
                        let answer = self.run_block(block, vec![matched]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let answer = answer
                            .unwrap_or_else(|| panic!("{}", Self::silent_block_sentence(name)));
                        result.push_str(&self.replacement_text(answer));
                        copied_to = end;
                    }
                    result.push_str(&text[copied_to..]);
                    Some(Value::String(result))
                }
                (Value::String(text), "scan", [pattern @ (Value::Regex(_) | Value::String(_))]) => {
                    let pattern = match pattern {
                        Value::Regex(pattern) => pattern.clone(),
                        Value::String(needle) => crate::regexp::literal_pattern(needle),
                        _ => unreachable!(),
                    };
                    for found in pattern.all(text) {
                        self.run_block(block, vec![crate::regexp::scan_item(&found)]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                // `sub` and `gsub` with a block (#106): the block's answer, as
                // text, replaces the first match or every one; an empty
                // pattern matches at every character boundary, as Ruby's does.
                (Value::String(text), "sub" | "gsub", [Value::String(pattern)]) => {
                    let mut result = String::new();
                    let mut copied_to = 0;
                    for (start, end) in matched_spans(text, pattern, name == "gsub") {
                        result.push_str(&text[copied_to..start]);
                        let matched = Value::String(text[start..end].to_string());
                        let answer = self.run_block(block, vec![matched]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let answer = answer
                            .unwrap_or_else(|| panic!("{}", Self::silent_block_sentence(name)));
                        result.push_str(&self.replacement_text(answer));
                        copied_to = end;
                    }
                    result.push_str(&text[copied_to..]);
                    Some(Value::String(result))
                }
                // A second argument of `true` stops short of the end, as Ruby's
                // `upto(last, exclusive)` does.
                (Value::String(text), "upto", [Value::String(last)])
                | (Value::String(text), "upto", [Value::String(last), Value::Boolean(_)]) => {
                    let exclusive = matches!(arguments.last(), Some(Value::Boolean(true)));
                    for step in string_steps(text, last, exclusive) {
                        self.run_block(block, vec![Value::String(step)]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                (Value::Array(elements), "each", []) => {
                    for element in elements.iter().cloned() {
                        self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                (Value::Hash(pairs), "each" | "each_pair", []) => {
                    for (key, value) in pairs.iter().cloned() {
                        self.run_block(block, vec![key, value]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                // The pairs the block keeps, or the rest, as a hash (#105).
                // The block is handed the key and the value, so a
                // one-parameter block sees the key, as Ruby's does.
                (Value::Hash(pairs), "select" | "filter" | "reject", []) => {
                    let keeping = name != "reject";
                    let mut kept = Vec::new();
                    for (key, value) in pairs.iter().cloned() {
                        let verdict = self.run_block(block, vec![key.clone(), value.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(answer)) => {
                                if answer == keeping {
                                    kept.push((key, value));
                                }
                            }
                            other => self.refuse_verdict(name, other),
                        }
                    }
                    Some(Value::hash(kept))
                }
                (Value::Hash(pairs), "each_key" | "each_value", []) => {
                    for (key, value) in pairs.iter().cloned() {
                        let handed = if name == "each_key" { key } else { value };
                        self.run_block(block, vec![handed]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                // One side rewritten by the block; keys that collide after
                // the rewrite keep the later value, as Ruby's do.
                (Value::Hash(pairs), "transform_keys" | "transform_values", []) => {
                    let mut rewritten = Vec::new();
                    for (key, value) in pairs.iter().cloned() {
                        let handed = if name == "transform_keys" {
                            key.clone()
                        } else {
                            value.clone()
                        };
                        let answer = self.run_block(block, vec![handed]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let answer = answer
                            .unwrap_or_else(|| panic!("{}", Self::silent_block_sentence(name)));
                        rewritten.push(if name == "transform_keys" {
                            Value::array(vec![answer, value])
                        } else {
                            Value::array(vec![key, answer])
                        });
                    }
                    Some(array_pairs_to_hash(rewritten.into_iter()))
                }
                // Each pair as the block answers it, into a new hash.
                (Value::Hash(pairs), "to_h", []) => {
                    let mut built = Vec::new();
                    for (key, value) in pairs.iter().cloned() {
                        let pair = self.run_block(block, vec![key, value]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        built.push(
                            pair.unwrap_or_else(|| {
                                panic!("{}", Self::silent_block_sentence("to_h"))
                            }),
                        );
                    }
                    Some(array_pairs_to_hash(built.into_iter()))
                }
                // Twins share their survivor's arm (ADR 0036): one body, two
                // names, drift impossible.
                (Value::Array(elements), "map" | "collect", []) => {
                    let mut results = Vec::new();
                    for element in elements.iter().cloned() {
                        let result = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let result = result
                            .unwrap_or_else(|| panic!("{}", Self::silent_block_sentence("map")));
                        results.push(result);
                    }
                    Some(Value::array(results))
                }
                // `to_set { }` (ADR 0082) maps each element first, as Ruby's.
                (Value::Array(_) | Value::Hash(_) | Value::Range { .. }, "to_set", []) => {
                    let elements = set_operand(&receiver, "'to_set'");
                    self.mapped_set(elements, Some(block))
                }
                (Value::Array(elements), "each_with_index", []) => {
                    for (index, element) in elements.iter().cloned().enumerate() {
                        self.run_block(block, vec![element, Value::Integer(index as i64)]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                // Each element from the far end, answering the array (#104).
                (Value::Array(elements), "reverse_each", []) => {
                    for element in elements.iter().rev().cloned() {
                        self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                // `find` from the far end, a maybe (Ruby 4.0, #104).
                (Value::Array(elements), "rfind", []) => {
                    for element in elements.iter().rev().cloned() {
                        let verdict = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => return Some(Value::present(element)),
                            Some(Value::Boolean(false)) => {}
                            other => self.refuse_verdict("rfind", other),
                        }
                    }
                    Some(Value::Nil)
                }
                // The block's answers summed as `sum` sums (#104).
                (Value::Array(elements), "sum", [] | [_]) => {
                    let mut addends = Vec::new();
                    for element in elements.iter().cloned() {
                        let addend = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        addends.push(
                            addend.unwrap_or_else(|| {
                                panic!("{}", Self::silent_block_sentence("sum"))
                            }),
                        );
                    }
                    let initial = arguments.first().cloned().unwrap_or(Value::Integer(0));
                    Some(ruby_sum(&addends, initial))
                }
                // Each element's pair, as the block answers it (#104).
                (Value::Array(elements), "to_h", []) => {
                    let mut pairs = Vec::new();
                    for element in elements.iter().cloned() {
                        let pair = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        pairs.push(
                            pair.unwrap_or_else(|| {
                                panic!("{}", Self::silent_block_sentence("to_h"))
                            }),
                        );
                    }
                    Some(array_pairs_to_hash(pairs.into_iter()))
                }
                // Each position, answering the array (#104).
                (Value::Array(elements), "each_index", []) => {
                    for index in 0..elements.len() {
                        self.run_block(block, vec![Value::Integer(index as i64)]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                (Value::Array(elements), "reduce" | "inject", [initial]) => {
                    let mut accumulator = initial.clone();
                    for element in elements.iter().cloned() {
                        let result = self.run_block(block, vec![accumulator.clone(), element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        accumulator = result
                            .unwrap_or_else(|| panic!("{}", Self::silent_block_sentence("reduce")));
                    }
                    Some(accumulator)
                }
                (Value::Array(elements), "reject", []) => {
                    let mut kept = Vec::new();
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => {}
                            Some(Value::Boolean(false)) => kept.push(element),
                            other => self.refuse_verdict("reject", other),
                        }
                    }
                    Some(Value::array(kept))
                }
                // The leading run a true-or-false block keeps, or the rest
                // once it first says false (#104).
                // Ruby's combinatorics with a block (#104): each arrangement
                // handed over in turn, the array answered; `cycle` answers nil,
                // as Ruby's does.
                (
                    Value::Array(elements),
                    "combination"
                    | "repeated_combination"
                    | "permutation"
                    | "repeated_permutation"
                    | "product"
                    | "cycle",
                    others,
                ) => {
                    let arrangements = match (name, others) {
                        ("combination", [Value::Integer(size)]) => {
                            combinations(elements, *size, false)
                        }
                        ("repeated_combination", [Value::Integer(size)]) => {
                            combinations(elements, *size, true)
                        }
                        ("permutation", []) => permutations(elements, elements.len() as i64, false),
                        ("permutation", [Value::Integer(size)]) => {
                            permutations(elements, *size, false)
                        }
                        ("repeated_permutation", [Value::Integer(size)]) => {
                            permutations(elements, *size, true)
                        }
                        ("product", others) => product(elements, others),
                        ("cycle", [Value::Integer(count)]) => cycled(elements, *count),
                        // The table's sentence (#88): `cycle/1&`, so a cycle
                        // with no count — which never ends — refuses here.
                        (_, others) => {
                            refusal("arity");
                            panic!("'{name}' takes 1 argument, got {}", others.len())
                        }
                    };
                    for arrangement in arrangements {
                        self.run_block(block, vec![arrangement]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    if name == "cycle" {
                        return Some(Value::Nil);
                    }
                    Some(receiver)
                }
                // Binary search (#104, #111), Ruby's two modes by what the
                // block answers: true, false, or nil finds the first element
                // the block accepts; a number finds any element the block
                // calls zero, a negative sending the search left.
                (Value::Array(elements), "bsearch" | "bsearch_index", []) => {
                    let elements = elements.as_ref().clone();
                    let found = self.binary_search(
                        elements.len(),
                        |position| elements[position].clone(),
                        block,
                    );
                    match found {
                        Err(interrupted) => interrupted,
                        Ok(None) => Some(Value::Nil),
                        Ok(Some(position)) if name == "bsearch_index" => {
                            Some(Value::present(Value::Integer(position as i64)))
                        }
                        Ok(Some(position)) => Some(Value::present(elements[position].clone())),
                    }
                }
                (Value::Range { .. }, "bsearch", []) => self.range_bsearch(&receiver, block),
                (Value::Array(elements), "take_while" | "drop_while", []) => {
                    let mut split = elements.len();
                    for (position, element) in elements.iter().enumerate() {
                        let verdict = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => {}
                            Some(Value::Boolean(false)) => {
                                split = position;
                                break;
                            }
                            other => self.refuse_verdict(name, other),
                        }
                    }
                    let (taken, dropped) = elements.split_at(split);
                    let kept = if name == "take_while" { taken } else { dropped };
                    Some(Value::array(kept.to_vec()))
                }
                // The kept and the rest, as two arrays (#104).
                (Value::Array(elements), "partition", []) => {
                    let (mut kept, mut rest) = (Vec::new(), Vec::new());
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => kept.push(element),
                            Some(Value::Boolean(false)) => rest.push(element),
                            other => self.refuse_verdict("partition", other),
                        }
                    }
                    Some(Value::array(vec![Value::array(kept), Value::array(rest)]))
                }
                // How many elements the block says true of (#105).
                (Value::Array(elements), "count", []) => {
                    let mut counted = 0;
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => counted += 1,
                            Some(Value::Boolean(false)) => {}
                            other => self.refuse_verdict("count", other),
                        }
                    }
                    Some(Value::Integer(counted))
                }
                // Exactly one element the block says true of (#104).
                (Value::Array(elements), "one?", []) => {
                    let mut found = 0;
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => found += 1,
                            Some(Value::Boolean(false)) => {}
                            other => self.refuse_verdict("one?", other),
                        }
                        if found > 1 {
                            return Some(Value::Boolean(false));
                        }
                    }
                    Some(Value::Boolean(found == 1))
                }
                (Value::Array(elements), "select" | "filter" | "find_all", []) => {
                    let mut kept = Vec::new();
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => kept.push(element),
                            Some(Value::Boolean(false)) => {}
                            // By the name written (#485): one behavior,
                            // many spellings (ADR 0036).
                            other => self.refuse_verdict(name, other),
                        }
                    }
                    Some(Value::array(kept))
                }
                (Value::Array(elements), "any?", []) => {
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => return Some(Value::Boolean(true)),
                            Some(Value::Boolean(false)) => {}
                            other => self.refuse_verdict("any?", other),
                        }
                    }
                    Some(Value::Boolean(false))
                }
                (Value::Array(elements), "all?", []) => {
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => {}
                            Some(Value::Boolean(false)) => return Some(Value::Boolean(false)),
                            other => self.refuse_verdict("all?", other),
                        }
                    }
                    Some(Value::Boolean(true))
                }
                (Value::Array(elements), "none?", []) => {
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => return Some(Value::Boolean(false)),
                            Some(Value::Boolean(false)) => {}
                            other => self.refuse_verdict("none?", other),
                        }
                    }
                    Some(Value::Boolean(true))
                }
                // The first hit — a maybe, like every partial lookup.
                (Value::Array(elements), "find" | "detect", []) => {
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => return Some(Value::present(element)),
                            Some(Value::Boolean(false)) => {}
                            other => self.refuse_verdict(name, other),
                        }
                    }
                    Some(Value::Nil)
                }
                // Where a true-or-false block first says true — from the
                // front, or with `rindex` from the far end — a maybe (#104).
                (Value::Array(elements), "index" | "find_index" | "rindex", []) => {
                    let positions: Vec<usize> = if name == "rindex" {
                        (0..elements.len()).rev().collect()
                    } else {
                        (0..elements.len()).collect()
                    };
                    for position in positions {
                        let verdict = self.run_block(block, vec![elements[position].clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match verdict {
                            Some(Value::Boolean(true)) => {
                                return Some(Value::Integer(position as i64));
                            }
                            Some(Value::Boolean(false)) => {}
                            other => self.refuse_verdict(name, other),
                        }
                    }
                    Some(Value::Nil)
                }
                // A comparator block (#99): `|a, b|` answers an integer that
                // orders them, as `<=>` would. Stable — equal elements keep
                // their order — an insertion at a time.
                (Value::Array(elements), "sort", []) => {
                    let mut sorted: Vec<Value> = Vec::with_capacity(elements.len());
                    for element in elements.iter().cloned() {
                        let mut position = sorted.len();
                        while position > 0 {
                            let ordering = match self.block_ordering(
                                block,
                                &sorted[position - 1],
                                &element,
                                "sort",
                            ) {
                                Ok(ordering) => ordering,
                                Err(interrupted) => return interrupted,
                            };
                            if ordering <= 0 {
                                break;
                            }
                            position -= 1;
                        }
                        sorted.insert(position, element);
                    }
                    Some(Value::array(sorted))
                }
                // A count that is no Integer beside the comparator block is
                // the same wrong count it is without one, in the same
                // sentence (#332, #413): an Integer one is answered above.
                (Value::Array(_), "min" | "max", counted) if !counted.is_empty() => {
                    refusal("arguments");
                    let shown: Vec<String> =
                        counted.iter().map(|argument| argument.shown()).collect();
                    panic!(
                        "undefined method {name} for {} with [{}]",
                        receiver.shown(),
                        shown.join(", ")
                    )
                }
                // `min`/`max` by a comparator block (#99): the first of
                // equals, and absent for an empty array, as without one.
                (Value::Array(elements), "min" | "max", []) => {
                    let elements: Vec<Value> = elements.iter().cloned().collect();
                    match self.block_extreme(elements, block, name, name == "max") {
                        Ok(best) => Some(best.map_or(Value::Nil, Value::present)),
                        Err(interrupted) => interrupted,
                    }
                }
                // `min_by`/`max_by` (#99): the element whose block answer
                // is least or greatest under `<=>`, the first of equals.
                (Value::Array(elements), "min_by" | "max_by", []) => {
                    let mut best: Option<(Value, Value)> = None;
                    for element in elements.iter().cloned() {
                        let key = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let key =
                            key.unwrap_or_else(|| panic!("{}", Self::silent_block_sentence(name)));
                        let replaces = match &best {
                            None => true,
                            Some((best_key, _)) => {
                                let ordering = self.ordering_of(&key, best_key);
                                if name == "max_by" {
                                    ordering > 0
                                } else {
                                    ordering < 0
                                }
                            }
                        };
                        if replaces {
                            best = Some((key, element));
                        }
                    }
                    Some(best.map_or(Value::Nil, |(_, element)| Value::present(element)))
                }
                // Sorts by the block's answers, which take `sort`'s rule:
                // uniform, all integers or all strings.
                (Value::Array(elements), "sort_by", []) => {
                    let mut keyed = Vec::new();
                    for element in elements.iter().cloned() {
                        let key = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let key = key.unwrap_or_else(|| {
                            panic!("{}", Self::silent_block_sentence("sort_by"))
                        });
                        keyed.push((key, element));
                    }
                    if keyed
                        .iter()
                        .all(|(key, _)| matches!(key, Value::Integer(_)))
                    {
                        keyed.sort_by_key(|(key, _)| match key {
                            Value::Integer(number) => *number,
                            _ => unreachable!("all keys are integers"),
                        });
                    } else if keyed.iter().all(|(key, _)| matches!(key, Value::String(_))) {
                        keyed.sort_by(|(left, _), (right, _)| match (left, right) {
                            (Value::String(left), Value::String(right)) => left.cmp(right),
                            _ => unreachable!("all keys are strings"),
                        });
                    } else {
                        let offender = keyed
                            .iter()
                            .map(|(key, _)| key)
                            .find(|key| !matches!(key, Value::Integer(_)))
                            .expect("a non-integer key exists");
                        panic!(
                            "sort_by keys must be all integers or all strings, found {offender:?}"
                        );
                    }
                    Some(Value::array(
                        keyed.into_iter().map(|(_, element)| element).collect(),
                    ))
                }
                // One level opens, Ruby's rule: an array splices, any other
                // value lands whole.
                (Value::Array(elements), "flat_map" | "collect_concat", []) => {
                    let mut results = Vec::new();
                    for element in elements.iter().cloned() {
                        let result = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match result {
                            Some(Value::Array(inner)) => results.extend(inner.iter().cloned()),
                            Some(other) => results.push(other),
                            None => panic!("{}", Self::silent_block_sentence("flat_map")),
                        }
                    }
                    Some(Value::array(results))
                }
                // `grep` and `grep_v` with a block (ADR 0065): the matches
                // handed over, their answers gathered. A pattern beside a
                // block on the predicates refuses rather than letting one
                // silently win, as Ruby's warning-then-pattern does.
                (Value::Array(elements), "grep" | "grep_v", [pattern]) => {
                    let wanted = name == "grep";
                    let mut results = Vec::new();
                    for element in elements.iter().cloned() {
                        if self.pattern_matches(pattern, &element) != wanted {
                            continue;
                        }
                        let result = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        results
                            .push(result.unwrap_or_else(|| {
                                panic!("{}", Self::silent_block_sentence(name))
                            }));
                    }
                    Some(Value::array(results))
                }
                (
                    Value::Array(_),
                    "all?" | "any?" | "none?" | "one?" | "slice_before" | "slice_after",
                    [_],
                ) => panic!("'{name}' takes a pattern or a block, not both"),
                // Ruby's filter_map (#110): the block's answers, less nil
                // and false — Ruby's cut, a nil meaning "skip this one".
                (Value::Array(elements), "filter_map", []) => {
                    let mut results = Vec::new();
                    for element in elements.iter().cloned() {
                        let result = self.run_block(block, vec![element]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        match result {
                            Some(Value::Nil) | Some(Value::Boolean(false)) => {}
                            Some(value) => results.push(value),
                            None => panic!("{}", Self::silent_block_sentence("filter_map")),
                        }
                    }
                    Some(Value::array(results))
                }
                // Ruby's group_by (#110): a hash from each block answer to
                // the elements that answered it, keys in first-seen order.
                (Value::Array(elements), "group_by", []) => {
                    let mut groups: Vec<(Value, Vec<Value>)> = Vec::new();
                    for element in elements.iter().cloned() {
                        let key = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let key = key.unwrap_or_else(|| {
                            panic!("{}", Self::silent_block_sentence("group_by"))
                        });
                        match groups.iter_mut().find(|(existing, _)| *existing == key) {
                            Some((_, members)) => members.push(element),
                            None => groups.push((key, vec![element])),
                        }
                    }
                    Some(Value::hash(
                        groups
                            .into_iter()
                            .map(|(key, members)| (key, Value::array(members)))
                            .collect(),
                    ))
                }
                // Ruby's chunk_while and slice_when (#110): runs of adjacent
                // elements, the block asked of each neighbouring pair —
                // true keeps them together under chunk_while, apart under
                // slice_when. A single element is one run, unasked.
                (Value::Array(elements), "chunk_while" | "slice_when", []) => {
                    let mut runs: Vec<Vec<Value>> = Vec::new();
                    for (position, element) in elements.iter().cloned().enumerate() {
                        if position == 0 {
                            runs.push(vec![element]);
                            continue;
                        }
                        let previous = elements[position - 1].clone();
                        let verdict = self.run_block(block, vec![previous, element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let together = match verdict {
                            Some(Value::Boolean(answer)) => {
                                if name == "chunk_while" {
                                    answer
                                } else {
                                    !answer
                                }
                            }
                            other => self.refuse_verdict(name, other),
                        };
                        if together {
                            runs.last_mut().expect("a run exists").push(element);
                        } else {
                            runs.push(vec![element]);
                        }
                    }
                    Some(Value::array(runs.into_iter().map(Value::array).collect()))
                }
                // Ruby's slice_before and slice_after (#110): runs cut
                // before, or after, each element the block says true of.
                (Value::Array(elements), "slice_before" | "slice_after", []) => {
                    let mut runs: Vec<Vec<Value>> = Vec::new();
                    let mut open = false;
                    for element in elements.iter().cloned() {
                        let verdict = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let matched = match verdict {
                            Some(Value::Boolean(answer)) => answer,
                            other => self.refuse_verdict(name, other),
                        };
                        if name == "slice_before" {
                            if matched || runs.is_empty() {
                                runs.push(vec![element]);
                            } else {
                                runs.last_mut().expect("a run exists").push(element);
                            }
                        } else {
                            if open {
                                runs.last_mut().expect("a run exists").push(element);
                            } else {
                                runs.push(vec![element]);
                            }
                            open = !matched;
                        }
                    }
                    Some(Value::array(runs.into_iter().map(Value::array).collect()))
                }
                // Ruby's chunk (#110): adjacent elements with equal block
                // answers, as `[answer, run]` pairs. A nil or :_separator
                // answer drops the element, :_alone keeps it in a run of
                // its own, and any other underscore symbol is reserved.
                (Value::Array(elements), "chunk", []) => {
                    let mut runs: Vec<(Value, Vec<Value>)> = Vec::new();
                    let mut open = false;
                    for element in elements.iter().cloned() {
                        let key = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let key = key
                            .unwrap_or_else(|| panic!("{}", Self::silent_block_sentence("chunk")));
                        match &key {
                            Value::Nil => {
                                open = false;
                                continue;
                            }
                            Value::Symbol(name) if name == "_separator" => {
                                open = false;
                                continue;
                            }
                            Value::Symbol(name) if name == "_alone" => {
                                runs.push((key.clone(), vec![element]));
                                open = false;
                                continue;
                            }
                            Value::Symbol(name) if name.starts_with('_') => {
                                panic!("symbols beginning with an underscore are reserved")
                            }
                            _ => {}
                        }
                        match runs.last_mut() {
                            Some((existing, run)) if open && *existing == key => run.push(element),
                            _ => {
                                runs.push((key, vec![element]));
                                open = true;
                            }
                        }
                    }
                    Some(Value::array(
                        runs.into_iter()
                            .map(|(key, run)| Value::array(vec![key, Value::array(run)]))
                            .collect(),
                    ))
                }
                // Ruby's minmax_by (#110): the elements whose block answers
                // order least and greatest, the first of a tie; nils when
                // there are none.
                (Value::Array(elements), "minmax_by", []) => {
                    let mut least: Option<(Value, Value)> = None;
                    let mut most: Option<(Value, Value)> = None;
                    for element in elements.iter().cloned() {
                        let key = self.run_block(block, vec![element.clone()]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                        let key = key.unwrap_or_else(|| {
                            panic!("{}", Self::silent_block_sentence("minmax_by"))
                        });
                        let replaces_least = match &least {
                            None => true,
                            Some((best_key, _)) => self.ordering_of(&key, best_key) < 0,
                        };
                        if replaces_least {
                            least = Some((key.clone(), element.clone()));
                        }
                        let replaces_most = match &most {
                            None => true,
                            Some((best_key, _)) => self.ordering_of(&key, best_key) > 0,
                        };
                        if replaces_most {
                            most = Some((key, element));
                        }
                    }
                    Some(Value::array(vec![
                        least.map_or(Value::Nil, |(_, element)| element),
                        most.map_or(Value::Nil, |(_, element)| element),
                    ]))
                }
                (Value::Integer(count), "times", []) => {
                    for index in 0..*count {
                        self.run_block(block, vec![Value::Integer(index)]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                // Ruby's Numeric#step with a block (#109): each step handed
                // over, the receiver answered.
                (Value::Integer(start), "step", [Value::Integer(limit)]) => {
                    for value in integer_steps(*start, *limit, 1) {
                        self.run_block(block, vec![value]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                (
                    Value::Integer(start),
                    "step",
                    [Value::Integer(limit), Value::Integer(stride)],
                ) => {
                    for value in integer_steps(*start, *limit, *stride) {
                        self.run_block(block, vec![value]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                (
                    Value::Integer(from),
                    "downto" | "upto",
                    [endpoint @ (Value::Integer(_) | Value::Float(_))],
                ) => {
                    for current in walk(*from, endpoint, name) {
                        self.run_block(block, vec![Value::Integer(current)]);
                        if let Some(interrupted) = self.block_interrupt() {
                            return interrupted;
                        }
                    }
                    Some(receiver)
                }
                // A replacement beside a block (#312): Ruby ignores the
                // block silently, so the pair refuses rather than letting
                // one win, as a pattern beside a block does (ADR 0066).
                (Value::String(_), "sub" | "gsub", [_, _]) => {
                    panic!("'{name}' takes a replacement or a block, not both")
                }
                (Value::String(_), "sub" | "gsub", []) => {
                    refusal("arity");
                    panic!("'{name}' takes 1 to 2 arguments, got 0")
                }
                // Nil handed a block refuses as nil without one does
                // (#592): by the method's name, with the way forward.
                (Value::Nil, name, _) => {
                    panic!("nil has no method '{name}' — handle the nil case first")
                }
                (receiver, name, _) => {
                    if let Some(survivor) = alias_survivor(name) {
                        refusal("alias");
                        panic!("{name} is spelled {survivor} here");
                    }
                    // The name alone: a receiver walked as an array by now
                    // is not the value the program wrote, and the hosted
                    // evaluator says the same sentence (#336).
                    let _ = receiver;
                    refusal("missing");
                    panic!("undefined block-taking method {name}")
                }
            };
        }

        Some(match (&receiver, name, arguments.as_slice()) {
            // The maybe predicates (ADR 0006/0009) come first: they are the
            // one thing callable on any value including nil, because
            // statically they belong to the maybe, not to nil.
            (_, "nil?", []) => Value::Boolean(matches!(receiver, Value::Nil)),
            (_, "some?", []) => Value::Boolean(!matches!(receiver, Value::Nil)),
            // `failure?` is universal for the same reason (ADR 0027): it asks
            // which side of the sad line a value sits on, and every value has
            // an answer.
            (_, "failure?", []) => Value::Boolean(matches!(receiver, Value::Failure(_))),
            // `eql?` is universal too (ADR 0059): the equality a hash key
            // matches by — same kind, same value, no promotion between
            // numbers, element by element through collections and structs —
            // which is what `PartialEq` on a value already is.
            (_, "eql?", [other]) => Value::Boolean(&receiver == other),
            (Value::Nil, name, _) => {
                panic!("nil has no method '{name}' — handle the nil case first")
            }
            // A failure answers the predicates above and renders under
            // `inspect`/`p`; everything else waits for the handler.
            (Value::Failure(_), name, _) => {
                panic!("a failure has no method {name} — handle the failure case first")
            }
            (Value::Array(elements), "empty?", []) => Value::Boolean(elements.is_empty()),
            (Value::Array(elements), "first", []) => {
                elements.first().cloned().map_or(Value::Nil, Value::present)
            }
            // No separator joins with nothing between, as Ruby's does (#142),
            // and a nil one is none (#104).
            (Value::Array(elements), "join", [] | [Value::Nil]) => {
                Value::String(self.joined(elements, ""))
            }
            (Value::Array(elements), "join", [Value::String(separator)]) => {
                Value::String(self.joined(elements, separator))
            }
            (Value::Array(elements), "last", []) => {
                elements.last().cloned().map_or(Value::Nil, Value::present)
            }
            // `size` shares `length`'s arm everywhere (ADR 0036).
            (Value::Array(elements), "length" | "size", []) => {
                Value::Integer(elements.len() as i64)
            }
            (Value::Hash(pairs), "empty?", []) => Value::Boolean(pairs.is_empty()),
            // Four spellings, one question (ADR 0036) — Ruby's Hash
            // membership family all asks about keys.
            (Value::Hash(pairs), "key?" | "has_key?" | "include?" | "member?", [key]) => {
                Value::Boolean(pairs.iter().any(|(existing, _)| existing == key))
            }
            (Value::Hash(pairs), "keys", []) => {
                Value::array(pairs.iter().map(|(key, _)| key.clone()).collect())
            }
            // A hash's own answers (#105): keys match by `eql?` as a lookup's
            // do, values by Ruby's `==`.
            (hash @ Value::Hash(_), "to_h", []) => hash.clone(),
            // The first pair whose key — or with `rassoc`, whose value — is
            // the argument under Ruby's `==`, a maybe (#105).
            (Value::Hash(pairs), "assoc" | "rassoc", [needle]) => pairs
                .iter()
                .find(|(key, value)| {
                    let side = if name == "assoc" { key } else { value };
                    side.ruby_equals(needle)
                })
                .map_or(Value::Nil, |(key, value)| {
                    Value::present(Value::array(vec![key.clone(), value.clone()]))
                }),
            // The pairs laid out flat, one level by default, deeper on
            // request: `flatten(2)` opens array values too (#105).
            (Value::Hash(pairs), "flatten", [] | [Value::Integer(_)]) => {
                let depth = match arguments.first() {
                    Some(Value::Integer(depth)) => *depth,
                    _ => 1,
                };
                let laid_out: Vec<Value> = pairs
                    .iter()
                    .map(|(key, value)| Value::array(vec![key.clone(), value.clone()]))
                    .collect();
                Value::array(flattened_to_depth(&laid_out, depth))
            }
            (Value::Hash(_), "flatten", [other]) => {
                panic!("flatten takes a depth, got {}", other.shown())
            }
            // Bare `any?` asks whether the hash holds a pair, as Ruby's
            // does — every pair counts, so no truthiness is asked of one.
            (Value::Hash(pairs), "any?", []) => Value::Boolean(!pairs.is_empty()),
            (Value::Hash(pairs), "invert", []) => array_pairs_to_hash(
                pairs
                    .iter()
                    .map(|(key, value)| Value::array(vec![value.clone(), key.clone()])),
            ),
            (Value::Hash(pairs), "compact", []) => Value::hash(
                pairs
                    .iter()
                    .filter(|(_, value)| !matches!(value, Value::Nil))
                    .cloned()
                    .collect(),
            ),
            (Value::Hash(pairs), "slice", wanted) => Value::hash(
                wanted
                    .iter()
                    .filter_map(|key| pairs.iter().find(|(existing, _)| existing == key).cloned())
                    .collect(),
            ),
            (Value::Hash(pairs), "except", unwanted) => Value::hash(
                pairs
                    .iter()
                    .filter(|(key, _)| !unwanted.contains(key))
                    .cloned()
                    .collect(),
            ),
            (Value::Hash(pairs), "has_value?" | "value?", [needle]) => {
                Value::Boolean(pairs.iter().any(|(_, value)| value.ruby_equals(needle)))
            }
            (Value::Hash(pairs), "key", [needle]) => pairs
                .iter()
                .find(|(_, value)| value.ruby_equals(needle))
                .map_or(Value::Nil, |(key, _)| Value::present(key.clone())),
            (Value::Hash(pairs), "values_at", wanted) => Value::array(
                wanted
                    .iter()
                    .map(|key| {
                        pairs
                            .iter()
                            .find(|(existing, _)| existing == key)
                            .map_or(Value::Nil, |(_, value)| value.clone())
                    })
                    .collect(),
            ),
            // The functional update writ large: the right side wins
            // collisions in place, new keys append in the right's order, and
            // both originals stay untouched (values never mutate, ADR 0015).
            (Value::Hash(pairs), "merge", [Value::Hash(additions)]) => {
                let mut merged = pairs.as_ref().clone();
                for (key, value) in additions.iter() {
                    match merged.iter_mut().find(|(existing, _)| existing == key) {
                        Some(collision) => collision.1 = value.clone(),
                        None => merged.push((key.clone(), value.clone())),
                    }
                }
                Value::hash(merged)
            }
            // A maybe at every step, each step exactly `[]`: a miss answers
            // nil, a found nil short-circuits the rest, and a found
            // non-hash mid-chain refuses the way any dig on it would.
            // Arrays and hashes alike (#104), each step exactly `[]`.
            (Value::Hash(_) | Value::Array(_), "dig", [first, rest @ ..]) => {
                let mut current = dig_step(&receiver, first);
                for key in rest {
                    if matches!(current, Value::Nil) {
                        break;
                    }
                    current = dig_step(&current, key);
                }
                current
            }
            // One element by position, a maybe as `[]` is (#104).
            (Value::Array(_), "at", [index @ Value::Integer(_)]) => index_read(&receiver, index),
            // The first pair whose first element is the key — or with
            // `rassoc`, whose second is — `==` asked, a maybe (#104).
            (Value::Array(elements), "assoc" | "rassoc", [key]) => {
                let side = if name == "assoc" { 0 } else { 1 };
                elements
                    .iter()
                    .find(|element| match element {
                        Value::Array(pair) => {
                            pair.get(side).is_some_and(|value| value.ruby_equals(key))
                        }
                        _ => false,
                    })
                    .map_or(Value::Nil, |pair| Value::present(pair.clone()))
            }
            // Rows become columns; every row the same length (#104).
            (Value::Array(rows), "transpose", []) => {
                let rows: Vec<&std::rc::Rc<Vec<Value>>> = rows
                    .iter()
                    .map(|row| match row {
                        Value::Array(row) => row,
                        other => {
                            panic!("transpose takes an array of arrays, got {}", other.shown())
                        }
                    })
                    .collect();
                let width = rows.first().map_or(0, |row| row.len());
                for row in &rows {
                    if row.len() != width {
                        panic!("element size differs ({} should be {width})", row.len());
                    }
                }
                Value::array(
                    (0..width)
                        .map(|column| {
                            Value::array(rows.iter().map(|row| row[column].clone()).collect())
                        })
                        .collect(),
                )
            }
            // An array of pairs as a hash, a later key winning (#104).
            (Value::Array(elements), "to_h", []) => array_pairs_to_hash(elements.iter().cloned()),
            (Value::Hash(pairs), "to_a" | "entries", []) => Value::array(
                pairs
                    .iter()
                    .map(|(key, value)| Value::array(vec![key.clone(), value.clone()]))
                    .collect(),
            ),
            (Value::Hash(pairs), "length" | "size", []) => Value::Integer(pairs.len() as i64),
            (Value::Hash(pairs), "values", []) => {
                Value::array(pairs.iter().map(|(_, value)| value.clone()).collect())
            }
            // Membership asks Ruby's `==`, so `[1].include?(1.0)` holds.
            // `to_set` on the collections (ADR 0082): an array's elements, a
            // hash's pairs, a range's integers, repeats dropped.
            (Value::Array(_) | Value::Hash(_) | Value::Range { .. }, "to_set", []) => {
                Value::set(set_operand(&receiver, "'to_set'"))
            }
            (Value::Array(elements), "include?" | "member?", [needle]) => {
                Value::Boolean(elements.iter().any(|element| element.ruby_equals(needle)))
            }
            // The extremes are maybes (ADR 0010) and answer the element
            // itself, strings included. Structs and arrays order by `<=>`
            // (ADR 0054), an array element by element (#104).
            (Value::Array(elements), "max", []) if Self::orders_by_spaceship(elements) => {
                self.extreme_by_spaceship(elements, "max")
            }
            (Value::Array(elements), "min", []) if Self::orders_by_spaceship(elements) => {
                self.extreme_by_spaceship(elements, "min")
            }
            (Value::Array(elements), "max", []) => Self::extreme(elements, "max"),
            (Value::Array(elements), "min", []) => Self::extreme(elements, "min"),
            // An array already is one — the harmless end of Ruby's rule.
            (receiver @ Value::Array(_), "to_a" | "entries", []) => receiver.clone(),
            // Counts into a hash, keys in first-seen order.
            // Ruby's pattern arguments (ADR 0065): the `when` rule on each
            // element — a range covers, anything else asks `==`.
            (Value::Array(elements), "all?", [pattern]) => Value::Boolean(
                elements
                    .iter()
                    .all(|element| self.pattern_matches(pattern, element)),
            ),
            (Value::Array(elements), "any?", [pattern]) => Value::Boolean(
                elements
                    .iter()
                    .any(|element| self.pattern_matches(pattern, element)),
            ),
            (Value::Array(elements), "none?", [pattern]) => Value::Boolean(
                !elements
                    .iter()
                    .any(|element| self.pattern_matches(pattern, element)),
            ),
            (Value::Array(elements), "one?", [pattern]) => Value::Boolean(
                elements
                    .iter()
                    .filter(|element| self.pattern_matches(pattern, element))
                    .count()
                    == 1,
            ),
            (Value::Array(elements), "grep", [pattern]) => Value::array(
                elements
                    .iter()
                    .filter(|element| self.pattern_matches(pattern, element))
                    .cloned()
                    .collect(),
            ),
            (Value::Array(elements), "grep_v", [pattern]) => Value::array(
                elements
                    .iter()
                    .filter(|element| !self.pattern_matches(pattern, element))
                    .cloned()
                    .collect(),
            ),
            (Value::Array(elements), "slice_before" | "slice_after", [pattern]) => {
                Value::array(sliced_runs(elements, name == "slice_before", |element| {
                    self.pattern_matches(pattern, element)
                }))
            }
            // A range walks its elements for the pattern forms (ADR 0066,
            // #402), as an array of them would answer.
            (
                Value::Range { .. },
                "all?" | "any?" | "none?" | "one?" | "grep" | "grep_v" | "slice_before"
                | "slice_after",
                [pattern],
            ) => {
                return self.method_call(
                    Value::array(range_elements(&receiver)),
                    name,
                    vec![pattern.clone()],
                    Vec::new(),
                    None,
                );
            }
            // A hash walks its pairs for the pattern forms, as for the rest
            // of Ruby's Enumerable (#105).
            (
                Value::Hash(pairs),
                "all?" | "any?" | "none?" | "one?" | "grep" | "grep_v" | "slice_before"
                | "slice_after",
                [pattern],
            ) => {
                let elements: Vec<Value> = pairs
                    .iter()
                    .map(|(key, value)| Value::array(vec![key.clone(), value.clone()]))
                    .collect();
                return self.method_call(
                    Value::array(elements),
                    name,
                    vec![pattern.clone()],
                    Vec::new(),
                    None,
                );
            }
            // `sample` and `shuffle` from the ambient generator (ADR 0065);
            // the `random:` keyword forms arrive through `drawn_from`.
            (Value::Array(elements), "sample" | "shuffle", []) => {
                let elements = elements.clone();
                self.drawn_from(&elements, name, &[], &[])
            }
            (Value::Array(elements), "sample", [Value::Integer(_)]) => {
                let elements = elements.clone();
                self.drawn_from(&elements, name, &arguments, &[])
            }
            // A generator's own draws (ADR 0065): `rand` with no bound, a
            // count, a float, or a range, and the seed it was built from.
            (Value::Random(generator), "rand", []) => Value::Float(generator.borrow_mut().real()),
            (Value::Random(generator), "rand", [bound]) => {
                let mut generator = generator.borrow_mut();
                random_rand(&mut generator, bound, true)
            }
            (Value::Random(generator), "seed", []) => Value::Integer(generator.borrow().seed),
            (Value::Array(elements), "tally", []) => {
                let mut counts: Vec<(Value, i64)> = Vec::new();
                for element in elements.iter() {
                    match counts.iter_mut().find(|(seen, _)| seen == element) {
                        Some(entry) => entry.1 += 1,
                        None => counts.push((element.clone(), 1)),
                    }
                }
                Value::hash(
                    counts
                        .into_iter()
                        .map(|(element, count)| (element, Value::Integer(count)))
                        .collect(),
                )
            }
            // Pairs walked to the left side's length; a short right side
            // fills with nil, Ruby's rule.
            (Value::Array(elements), "zip", [Value::Array(others)]) => Value::array(
                elements
                    .iter()
                    .enumerate()
                    .map(|(position, element)| {
                        Value::array(vec![
                            element.clone(),
                            others.get(position).cloned().unwrap_or(Value::Nil),
                        ])
                    })
                    .collect(),
            ),
            (Value::Array(elements), "each_slice", [Value::Integer(size)]) => {
                let width = usize::try_from(*size)
                    .ok()
                    .filter(|width| *width > 0)
                    .unwrap_or_else(|| panic!("each_slice takes a positive size, got {size}"));
                Value::array(
                    elements
                        .chunks(width)
                        .map(|chunk| Value::array(chunk.to_vec()))
                        .collect(),
                )
            }
            // Ruby's each_cons (#110): every run of `size` neighbours, as
            // each_slice answers its slices — the finished array (ADR 0055).
            (Value::Array(elements), "each_cons", [Value::Integer(size)]) => {
                let width = usize::try_from(*size)
                    .ok()
                    .filter(|width| *width > 0)
                    .unwrap_or_else(|| panic!("each_cons takes a positive size, got {size}"));
                Value::array(
                    elements
                        .windows(width)
                        .map(|window| Value::array(window.to_vec()))
                        .collect(),
                )
            }
            // Strides and extremes walk the same elements `each` walks, so a
            // range without both ends refuses with the same words. The
            // extremes are maybes: an empty range has neither.
            // A range between two numbers steps as Ruby's does (#333): by
            // one with no stride, downward by a negative one, through
            // floats where one is involved.
            (range @ Value::Range { .. }, "step", strides)
                if range_steps(range, strides).is_some() =>
            {
                Value::array(range_steps(range, strides).expect("checked by the guard"))
            }
            (range @ Value::Range { .. }, "step", [Value::Integer(stride)]) => {
                if *stride <= 0 {
                    panic!("step takes a positive stride, got {stride}");
                }
                Value::array(
                    range_elements(range)
                        .into_iter()
                        .step_by(*stride as usize)
                        .collect(),
                )
            }
            // Ruby's Numeric#step on an integer (#109): the walk from the
            // receiver to the limit by the stride — one by default — as the
            // finished array (ADR 0055), the way a range's step answers.
            (Value::Integer(start), "step", [Value::Integer(limit)]) => {
                Value::array(integer_steps(*start, *limit, 1))
            }
            (Value::Integer(start), "step", [Value::Integer(limit), Value::Integer(stride)]) => {
                Value::array(integer_steps(*start, *limit, *stride))
            }
            // Ruby 4.1's Range#clamp (#111): the range with its ends held
            // inside two bounds, or inside a range of them.
            (range @ Value::Range { .. }, "clamp", [Value::Integer(low), Value::Integer(high)]) => {
                let (start, end, exclusive) = integer_ends(range).unwrap_or_else(|| {
                    panic!(
                        "'clamp' on a range takes integer ends here, got {}",
                        range.shown()
                    )
                });
                range_clamped(start, end, exclusive, Some(*low), Some(*high), false)
            }
            (range @ Value::Range { .. }, "clamp", [bounds @ Value::Range { .. }]) => {
                let (start, end, exclusive) = integer_ends(range).unwrap_or_else(|| {
                    panic!(
                        "'clamp' on a range takes integer ends here, got {}",
                        range.shown()
                    )
                });
                let (low, high, high_exclusive) = integer_ends(bounds).unwrap_or_else(|| {
                    panic!(
                        "'clamp' on a range takes integer bounds here, got {}",
                        bounds.shown()
                    )
                });
                range_clamped(start, end, exclusive, low, high, high_exclusive)
            }
            // The extremes by `<=>` (ADR 0081), walking nothing.
            (range @ Value::Range { .. }, "min", []) => {
                let range = range.clone();
                self.range_minimum(&range)
            }
            (range @ Value::Range { .. }, "max", []) => {
                let range = range.clone();
                self.range_maximum(&range)
            }
            // A negative start counts from the end, as Ruby's does; a start
            // past either end answers the empty array, never nil (ADR 0019).
            (Value::Array(elements), "slice", [Value::Integer(start), Value::Integer(length)]) => {
                Value::array(run_from(elements, *start, *length))
            }
            // `sort` takes a uniform array — all integers or all strings —
            // and refuses a mix, naming the first element that broke it.
            // Sorts a uniform array — all strings, or any mix of numbers —
            // and answers the elements themselves, so `[1, 2.5]` keeps its
            // Integer where a float key would have rewritten it (Ruby's
            // shape). A mix of kinds refuses, naming what broke it.
            // Structs and arrays sort by `<=>` (ADR 0054), an array element
            // by element — a hash's pairs, for one (#105).
            (Value::Array(elements), "sort", []) if Self::orders_by_spaceship(elements) => {
                self.sort_by_spaceship(elements)
            }
            (Value::Array(elements), "sort", []) => {
                if Self::all_strings(elements) {
                    let mut sorted: Vec<String> = elements
                        .iter()
                        .map(|element| match element {
                            Value::String(text) => text.clone(),
                            _ => unreachable!("all elements are strings"),
                        })
                        .collect();
                    sorted.sort_unstable();
                    Value::array(sorted.into_iter().map(Value::String).collect())
                } else {
                    let keys = Self::numbers_of(elements, "sort");
                    let mut ordered: Vec<(f64, Value)> = keys
                        .into_iter()
                        .zip(elements.iter().cloned())
                        .collect::<Vec<_>>();
                    ordered.sort_by(|(left, _), (right, _)| left.total_cmp(right));
                    Value::array(ordered.into_iter().map(|(_, element)| element).collect())
                }
            }
            (Value::Array(elements), "reverse", []) => {
                Value::array(elements.iter().rev().cloned().collect())
            }
            (Value::Array(elements), "uniq", []) => {
                let mut kept: Vec<Value> = Vec::new();
                for element in elements.iter() {
                    if !kept.contains(element) {
                        kept.push(element.clone());
                    }
                }
                Value::array(kept)
            }
            // All the way down, Ruby's rule — one call, no depth argument.
            (Value::Array(elements), "flatten", []) => {
                let mut flat = Vec::new();
                flatten_into(elements, &mut flat);
                Value::array(flat)
            }
            // `flatten(level)` opens that many levels, Ruby's: none at
            // zero, all of them below it (#338).
            (Value::Array(elements), "flatten", [Value::Integer(depth)]) => {
                Value::array(flattened_to_depth(elements, *depth))
            }
            // A blockless `each_with_index` answers the finished collection
            // (docs/ruby/enumerators.md): each element beside its index.
            (Value::Array(elements), "each_with_index", []) => Value::array(
                elements
                    .iter()
                    .enumerate()
                    .map(|(index, element)| {
                        Value::array(vec![element.clone(), Value::Integer(index as i64)])
                    })
                    .collect(),
            ),
            (Value::Array(elements), "compact", []) => Value::array(
                elements
                    .iter()
                    .filter(|element| !matches!(element, Value::Nil))
                    .cloned()
                    .collect(),
            ),
            // The first `count` elements, or all but them, as new arrays —
            // a count past the end answers what there is (#104).
            (Value::Array(elements), "take" | "drop", [Value::Integer(count)]) => {
                if *count < 0 {
                    panic!("attempt to {name} negative size");
                }
                let split = (*count as usize).min(elements.len());
                let (taken, dropped) = elements.split_at(split);
                let kept = if name == "take" { taken } else { dropped };
                Value::array(kept.to_vec())
            }
            (Value::Array(elements), "count", []) => Value::Integer(elements.len() as i64),
            (Value::Array(elements), "count", [needle]) => Value::Integer(
                elements
                    .iter()
                    .filter(|element| element.ruby_equals(needle))
                    .count() as i64,
            ),
            // First position of a value — a maybe, like every partial lookup.
            // `find_index` is its twin (#104).
            (Value::Array(elements), "index" | "find_index", [needle]) => elements
                .iter()
                .position(|element| element.ruby_equals(needle))
                .map_or(Value::Nil, |position| Value::Integer(position as i64)),
            // Set arithmetic by `eql?`, Ruby's (#104): `difference` is `-`
            // across any number of arrays, `union` joins them keeping the
            // first of each, `intersection` keeps what every one holds.
            // `|` and `&` stay out of the grammar (ADR 0003).
            (Value::Array(elements), "difference", others) => {
                let others = arrays_of(others, name);
                Value::array(
                    elements
                        .iter()
                        .filter(|element| !others.iter().any(|other| other.contains(element)))
                        .cloned()
                        .collect(),
                )
            }
            (Value::Array(elements), "union", others) => {
                let mut joined: Vec<Value> = Vec::new();
                for element in elements.iter().chain(
                    arrays_of(others, name)
                        .iter()
                        .flat_map(|other| other.iter()),
                ) {
                    if !joined.contains(element) {
                        joined.push(element.clone());
                    }
                }
                Value::array(joined)
            }
            (Value::Array(elements), "intersection", others) => {
                let others = arrays_of(others, name);
                let mut kept: Vec<Value> = Vec::new();
                for element in elements.iter() {
                    if others.iter().all(|other| other.contains(element)) && !kept.contains(element)
                    {
                        kept.push(element.clone());
                    }
                }
                Value::array(kept)
            }
            (Value::Array(elements), "intersect?", [Value::Array(other)]) => {
                Value::Boolean(elements.iter().any(|element| other.contains(element)))
            }
            // The array turned by a count, the front's elements going to
            // the back — backward for a negative count (#104).
            // Ruby's combinatorics (#104): without a block each answers the
            // arrays, as a walk without a block answers an array (ADR 0055).
            (Value::Array(elements), "combination", [Value::Integer(size)]) => {
                Value::array(combinations(elements, *size, false))
            }
            (Value::Array(elements), "repeated_combination", [Value::Integer(size)]) => {
                Value::array(combinations(elements, *size, true))
            }
            (Value::Array(elements), "permutation", []) => {
                Value::array(permutations(elements, elements.len() as i64, false))
            }
            (Value::Array(elements), "permutation", [Value::Integer(size)]) => {
                Value::array(permutations(elements, *size, false))
            }
            (Value::Array(elements), "repeated_permutation", [Value::Integer(size)]) => {
                Value::array(permutations(elements, *size, true))
            }
            (Value::Array(elements), "product", others) => Value::array(product(elements, others)),
            // `cycle` takes a count here (`cycle/1&` in the table): a cycle
            // with no count never ends, so the unbounded form refuses on its
            // arity rather than hang. A negative or zero count walks
            // nothing, as Ruby's does.
            (Value::Array(elements), "cycle", [Value::Integer(count)]) => {
                Value::array(cycled(elements, *count))
            }
            (Value::Array(_), "bsearch" | "bsearch_index", []) => {
                refusal("arguments");
                panic!("{name} needs a block — there are no enumerators to hand back")
            }
            (Value::Range { .. }, "bsearch", []) => {
                refusal("arguments");
                panic!("bsearch needs a block — there are no enumerators to hand back")
            }
            (Value::Array(elements), "rotate", []) => rotated(elements, 1),
            (Value::Array(elements), "rotate", [Value::Integer(count)]) => {
                rotated(elements, *count)
            }
            // The elements at each position, nil past the end (#104).
            (Value::Array(elements), "values_at", positions) => {
                let mut picked = Vec::new();
                for position in positions {
                    values_at_position(elements, position, &mut picked);
                }
                Value::array(picked)
            }
            // `Integer#chr`: a codepoint's character. Bare, Ruby answers a
            // one-byte string up to 255, which above 127 is a byte and not
            // UTF-8 text (ADR 0069), so that half refuses naming the
            // encoding; with `Encoding::UTF_8` any scalar value answers, in
            // Ruby's words at the edges.
            (Value::Integer(code), "chr", []) => match u8::try_from(*code) {
                Ok(byte) if byte.is_ascii() => Value::String(char::from(byte).to_string()),
                Ok(_) => panic!(
                    "{code}.chr is a single byte, which is not UTF-8 text here (ADR 0069) — write 'chr(Encoding::UTF_8)' for the character"
                ),
                Err(_) => panic!("{code} out of char range"),
            },
            // The name is read as `Encoding.find` reads it (#223): UTF-8's
            // two names, `UTF-8` and `CP65001`, in any case.
            (Value::Integer(code), "chr", [Value::String(encoding)]) => {
                if !encoding.eq_ignore_ascii_case("UTF-8")
                    && !encoding.eq_ignore_ascii_case("CP65001")
                {
                    panic!(
                        "'chr' takes Encoding::UTF_8, the one encoding a string has (ADR 0069), got {encoding:?}"
                    );
                }
                let scalar = u32::try_from(*code)
                    .ok()
                    .filter(|scalar| *scalar <= 0x10FFFF)
                    .unwrap_or_else(|| panic!("{code} out of char range"));
                match char::from_u32(scalar) {
                    Some(character) => Value::String(character.to_string()),
                    None => panic!("invalid codepoint 0x{scalar:X} in UTF-8"),
                }
            }
            // The last position of a value, from the far end (#104).
            (Value::Array(elements), "rindex", [needle]) => elements
                .iter()
                .rposition(|element| element.ruby_equals(needle))
                .map_or(Value::Nil, |position| Value::Integer(position as i64)),
            // The counted ends answer arrays, clamped at the edges — asking
            // for more than there is answers what there is (Ruby's rule).
            (Value::Array(elements), "first", [Value::Integer(count)]) => {
                let wanted =
                    usize::try_from(*count).unwrap_or_else(|_| panic!("negative array size"));
                Value::array(elements.iter().take(wanted).cloned().collect())
            }
            (Value::Array(elements), "last", [Value::Integer(count)]) => {
                let wanted =
                    usize::try_from(*count).unwrap_or_else(|_| panic!("negative array size"));
                let skipped = elements.len().saturating_sub(wanted);
                Value::array(elements.iter().skip(skipped).cloned().collect())
            }
            // Ruby's `rb_ary_sum` (#104): see `ruby_sum`.
            (Value::Array(elements), "sum", []) => ruby_sum(elements, Value::Integer(0)),
            (Value::Array(elements), "sum", [initial]) => ruby_sum(elements, initial.clone()),
            (Value::Integer(number), "abs" | "magnitude", []) => {
                checked_integer(number.checked_abs(), || format!("{number}.{name}"))
            }
            // The neighbors — synonyms for `+ 1` and `- 1`, kept on purpose
            // (principle 3: one behavior may have many spellings; #79).
            (Value::Integer(number), "succ" | "next", []) => {
                checked_integer(number.checked_add(1), || format!("{number}.{name}"))
            }
            (Value::Integer(number), "pred", []) => {
                checked_integer(number.checked_sub(1), || format!("{number}.pred"))
            }
            // Ruby's named division (ADR 0018, #108). `fdiv` divides as
            // floats whatever the operands; `quo` is its Float-only twin,
            // since Ruby's Integer#quo answers a Rational, which Portland has
            // not. `modulo` is `%` by another name.
            (
                Value::Integer(_) | Value::Float(_),
                "fdiv",
                [Value::Integer(_) | Value::Float(_)],
            )
            | (Value::Float(_), "quo", [Value::Integer(_) | Value::Float(_)]) => {
                Value::Float(as_float(&receiver) / as_float(&arguments[0]))
            }
            (
                Value::Integer(_) | Value::Float(_),
                "modulo",
                [argument @ (Value::Integer(_) | Value::Float(_))],
            ) => apply_binary(receiver.clone(), &BinaryOperator::Modulo, argument.clone()),
            (
                Value::Integer(_) | Value::Float(_),
                "div",
                [argument @ (Value::Integer(_) | Value::Float(_))],
            ) => integer_divide(&receiver, argument),
            (
                Value::Integer(_) | Value::Float(_),
                "remainder",
                [argument @ (Value::Integer(_) | Value::Float(_))],
            ) => remainder(&receiver, argument),
            // Ruby's `-div(-other)`: the quotient rounded up (#107).
            (Value::Integer(_), "ceildiv", [argument @ (Value::Integer(_) | Value::Float(_))]) => {
                let negated = match argument {
                    Value::Integer(number) => {
                        checked_integer(number.checked_neg(), || format!("-({number})"))
                    }
                    Value::Float(number) => Value::Float(-number),
                    _ => unreachable!(),
                };
                let Value::Integer(floored) = integer_divide(&receiver, &negated) else {
                    unreachable!()
                };
                checked_integer(floored.checked_neg(), || format!("-({floored})"))
            }
            // Whole numbers divide as whole numbers; a float anywhere takes
            // Ruby's float path.
            (Value::Integer(left), "divmod", [Value::Integer(right)]) => Value::array(vec![
                Value::Integer(floored_divide(*left, *right)),
                Value::Integer(floored_modulo(*left, *right)),
            ]),
            (
                Value::Integer(_) | Value::Float(_),
                "divmod",
                [argument @ (Value::Integer(_) | Value::Float(_))],
            ) => float_divmod(&receiver, argument),
            // Euclid on magnitudes — the answer never carries a sign, and a
            // zero yields the other side's magnitude (Ruby 4.0.9, probed).
            // Ruby's bit math as named methods (ADR 0003, locked by #157):
            // the operators stay out of the grammar, the capability stays.
            (Value::Integer(number), "bit_and", [Value::Integer(other)]) => {
                Value::Integer(number & other)
            }
            (Value::Integer(number), "bit_or", [Value::Integer(other)]) => {
                Value::Integer(number | other)
            }
            (Value::Integer(number), "bit_xor", [Value::Integer(other)]) => {
                Value::Integer(number ^ other)
            }
            (Value::Integer(number), "bit_not", []) => Value::Integer(!number),
            (Value::Integer(number), "shift_left", [Value::Integer(count)]) => {
                Value::Integer(shifted(*number, *count))
            }
            (Value::Integer(number), "shift_right", [Value::Integer(count)]) => {
                Value::Integer(shifted(*number, -count))
            }
            (Value::Integer(number), "allbits?", [Value::Integer(mask)]) => {
                Value::Boolean(number & mask == *mask)
            }
            (Value::Integer(number), "anybits?", [Value::Integer(mask)]) => {
                Value::Boolean(number & mask != 0)
            }
            (Value::Integer(number), "nobits?", [Value::Integer(mask)]) => {
                Value::Boolean(number & mask == 0)
            }
            // The position of the highest bit that differs from the sign
            // bit, as Ruby's: 0 for 0 and -1, 8 for 0xff and -0x100.
            (Value::Integer(number), "bit_length", []) => {
                let flipped = if *number < 0 { !number } else { *number };
                Value::Integer(64 - i64::from(flipped.leading_zeros()))
            }
            (Value::Integer(number), "bit_count", []) => {
                if *number < 0 {
                    panic!("bit_count takes a non-negative integer, got {number}");
                }
                Value::Integer(i64::from(number.count_ones()))
            }
            (Value::Integer(number), "gcd", [Value::Integer(other)]) => {
                integer_gcd(*number, *other)
            }
            // The least common multiple, a magnitude like `gcd`'s, and zero
            // beside a zero (#107).
            (Value::Integer(number), "lcm", [Value::Integer(other)]) => {
                integer_lcm(*number, *other)
            }
            (Value::Integer(number), "gcdlcm", [Value::Integer(other)]) => Value::array(vec![
                integer_gcd(*number, *other),
                integer_lcm(*number, *other),
            ]),
            // `to_s` with a base, 2 through 36, lowercase digits, the sign
            // out front — Ruby's shapes, including the refusal's bounds.
            (Value::Integer(number), "to_s", [Value::Integer(base)]) => {
                Value::String(refused(portland_ruby_rules::in_base(*number, *base)))
            }
            // `pow` is `**`'s named twin (ADR 0033), one arity; the modular
            // second argument waits to be pulled for.
            (Value::Integer(base), "pow", [Value::Integer(exponent)]) => {
                integer_power(*base, *exponent)
            }
            (Value::Integer(base), "pow", [Value::Float(exponent)]) => {
                Value::Float((*base as f64).powf(*exponent))
            }
            (Value::Float(base), "pow", [Value::Integer(exponent)]) => {
                Value::Float(base.powf(*exponent as f64))
            }
            (Value::Float(base), "pow", [Value::Float(exponent)]) => {
                Value::Float(base.powf(*exponent))
            }
            // Raw `%` here, not `floored_modulo` — deliberately, and safely.
            // Portland's `%` is floored (ADR 0018) while Rust's truncates, so
            // `-7 % 2` is 1 there and -1 here. The two differ only in *sign*,
            // never in zero-ness, and these arms only ever compare against
            // zero. Verified against Ruby 4.0.9 on negatives. Anywhere the
            // sign is observable, use `floored_modulo`.
            (Value::Integer(number), "even?", []) => Value::Boolean(number % 2 == 0),
            (Value::Integer(number), "negative?", []) => Value::Boolean(*number < 0),
            (Value::Integer(number), "odd?", []) => Value::Boolean(number % 2 != 0),
            (Value::Integer(number), "positive?", []) => Value::Boolean(*number > 0),
            (Value::Integer(number), "zero?", []) => Value::Boolean(*number == 0),
            // Ruby's rule (#108): neither zero is either sign, and NaN is
            // neither.
            (Value::Float(number), "negative?", []) => Value::Boolean(*number < 0.0),
            (Value::Float(number), "positive?", []) => Value::Boolean(*number > 0.0),
            // A character is a grapheme cluster (ADR 0038): `chars`,
            // `length`, `reverse`, `slice`, and `index` all count what a
            // human sees — one flag, one é, however encoded.
            (Value::String(text), "chars" | "grapheme_clusters", []) => Value::array(
                text.graphemes(true)
                    .map(|grapheme| Value::String(grapheme.to_string()))
                    .collect(),
            ),
            (Value::String(text), "downcase", []) => Value::String(text.to_lowercase()),
            (Value::String(text), "empty?", []) => Value::Boolean(text.is_empty()),
            // `start_with?` and `end_with?` take any number of candidates and
            // answer whether one matches, as Ruby's do; a candidate that is
            // not a string refuses in Ruby's words.
            (Value::String(text), "end_with?", suffixes) => {
                Value::Boolean(suffixes.iter().any(|suffix| match suffix {
                    Value::String(suffix) => portland_ruby_rules::ends_with(text, suffix),
                    other => panic!(
                        "no implicit conversion of {} into String",
                        other.type_name()
                    ),
                }))
            }
            // Canonical search (ADR 0038, #355): the bytes, or the canonical
            // text, as the rule shared with the runtime says.
            (Value::String(text), "include?", [Value::String(needle)]) => {
                Value::Boolean(portland_ruby_rules::contains(text, needle))
            }
            (Value::String(text), "length" | "size", []) => {
                Value::Integer(text.graphemes(true).count() as i64)
            }
            (Value::String(text), "reverse", []) => {
                Value::String(text.graphemes(true).rev().collect())
            }
            // A negative start counts from the end, as Ruby's does; a start
            // past either end answers the empty string, never nil (ADR
            // 0019 — a slice is a collection, never a maybe).
            // A String pattern (#314): the pattern itself where the string
            // holds it, nil where it does not, Ruby's reading.
            (Value::String(text), "slice" | "[]", [Value::String(needle)]) => {
                if text.contains(needle.as_str()) {
                    Value::present(Value::String(needle.clone()))
                } else {
                    Value::Nil
                }
            }
            // `text[start, length]` reads as `slice(start, length)` does
            // (#314).
            (
                Value::String(text),
                "slice" | "[]",
                [Value::Integer(start), Value::Integer(length)],
            ) => {
                let length = usize::try_from(*length)
                    .unwrap_or_else(|_| panic!("slice length must not be negative, got {length}"));
                let count = text.graphemes(true).count() as i64;
                let start = if *start < 0 { start + count } else { *start };
                let taken: String = match usize::try_from(start) {
                    Ok(start) => text.graphemes(true).skip(start).take(length).collect(),
                    Err(_) => String::new(),
                };
                Value::String(taken)
            }
            // Ruby's rules, all of them (#142): see `portland_ruby_rules::split`.
            (Value::String(text), "split", []) => split_value(text, None, 0),
            (Value::String(text), "split", [Value::String(separator)]) => {
                split_value(text, Some(separator), 0)
            }
            (Value::String(text), "split", [Value::String(separator), Value::Integer(limit)]) => {
                split_value(text, Some(separator), *limit)
            }
            (Value::String(text), "start_with?", prefixes) => {
                Value::Boolean(prefixes.iter().any(|prefix| match prefix {
                    Value::String(prefix) => portland_ruby_rules::starts_with(text, prefix),
                    other => panic!(
                        "no implicit conversion of {} into String",
                        other.type_name()
                    ),
                }))
            }
            // `to_i` by Ruby's rule (ADR 0061): leading digits count, garbage
            // is 0, and a base may be named.
            (Value::String(text), "to_i", []) => {
                Value::Integer(refused(portland_ruby_rules::to_i(text, 10)))
            }
            (Value::String(text), "to_i", [Value::Integer(base)]) => {
                Value::Integer(refused(portland_ruby_rules::to_i(text, *base)))
            }
            (Value::String(text), "to_f", []) => Value::Float(ruby_to_f(text)),
            // A symbol may be made from text (ADR 0071): a Symbol of no
            // declared vocabulary, `intern` its twin (ADR 0036).
            (Value::String(text), "to_sym" | "intern", []) => Value::Symbol(text.clone()),
            (Value::Integer(number), "to_f", []) => Value::Float(*number as f64),
            (Value::Integer(number), "to_i", []) => Value::Integer(*number),
            // An Integer's `ord` is itself, and its `size` the bytes of a
            // 64-bit machine integer, what Ruby reports (#107).
            (Value::Integer(number), "ord", []) => Value::Integer(*number),
            (Value::Integer(_), "size", []) => Value::Integer(8),
            (Value::Integer(number), "digits", []) => integer_digits(*number, 10),
            (Value::Integer(number), "digits", [Value::Integer(radix)]) => {
                integer_digits(*number, *radix)
            }
            (Value::Integer(number), "floor" | "ceil" | "round" | "truncate", []) => {
                Value::Integer(*number)
            }
            (
                Value::Integer(number),
                "floor" | "ceil" | "round" | "truncate",
                [Value::Integer(digits)],
            ) => round_integer(*number, *digits, name),
            // Without a block, the finished walk — ADR 0055's rule for
            // whatever Ruby answers with an enumerator (#107).
            (Value::Integer(count), "times", []) => {
                Value::array((0..*count).map(Value::Integer).collect())
            }
            (
                Value::Integer(from),
                "downto" | "upto",
                [endpoint @ (Value::Integer(_) | Value::Float(_))],
            ) => Value::array(
                walk(*from, endpoint, name)
                    .into_iter()
                    .map(Value::Integer)
                    .collect(),
            ),
            (Value::Float(number), "to_f", []) => Value::Float(*number),
            // Ruby's Float#to_i truncates toward zero — it is not the
            // floored division of ADR 0018.
            (Value::Float(number), "to_i", []) => float_to_integer(*number, number.trunc(), "to_i"),
            (Value::Float(number), "abs" | "magnitude", []) => Value::Float(number.abs()),
            (Value::Float(number), "zero?", []) => Value::Boolean(*number == 0.0),
            (Value::Float(number), "nan?", []) => Value::Boolean(number.is_nan()),
            (Value::Float(number), "finite?", []) => Value::Boolean(number.is_finite()),
            // One IEEE step toward either infinity — Ruby's `nextafter`,
            // which the host's `next_up` and `next_down` are (#108).
            (Value::Float(number), "next_float", []) => Value::Float(number.next_up()),
            (Value::Float(number), "prev_float", []) => Value::Float(number.next_down()),
            // A predicate proper, answering true/false — not Ruby's nil/1/-1,
            // which reads as a predicate and answers a direction (recorded in
            // the ledger; nil is not falsy here, so Ruby's shape is unusable).
            (Value::Float(number), "infinite?", []) => Value::Boolean(number.is_infinite()),
            // The rounding family answers Integers, Ruby's shapes verified on
            // 4.0.9: `round` goes half away from zero (Rust's f64::round
            // agrees), `truncate` toward it, `floor`/`ceil` by their names.
            (Value::Float(number), "floor", []) => {
                float_to_integer(*number, number.floor(), "floor")
            }
            (Value::Float(number), "ceil", []) => float_to_integer(*number, number.ceil(), "ceil"),
            (Value::Float(number), "round", []) => {
                float_to_integer(*number, number.round(), "round")
            }
            (Value::Float(number), "truncate", []) => {
                float_to_integer(*number, number.trunc(), "truncate")
            }
            // Ruby's string methods, first run (#106): padding, ends,
            // succession, partitions, the byte and codepoint views, the
            // number parses, and string-pattern substitution. Widths and
            // positions count graphemes (ADR 0038).
            (Value::String(text), "center" | "ljust" | "rjust", [Value::Integer(width)]) => {
                Value::String(refused(portland_ruby_rules::padded(
                    text, *width, " ", name,
                )))
            }
            (
                Value::String(text),
                "center" | "ljust" | "rjust",
                [Value::Integer(width), Value::String(padding)],
            ) => Value::String(refused(portland_ruby_rules::padded(
                text, *width, padding, name,
            ))),
            (Value::String(text), "chop", []) => {
                let mut graphemes: Vec<&str> = text.graphemes(true).collect();
                graphemes.pop();
                Value::String(graphemes.concat())
            }
            (Value::String(text), "chr", []) => {
                Value::String(text.graphemes(true).next().unwrap_or("").to_string())
            }
            (Value::String(text), "delete_prefix", [Value::String(prefix)]) => Value::String(
                text.strip_prefix(prefix.as_str())
                    .unwrap_or(text)
                    .to_string(),
            ),
            (Value::String(text), "delete_suffix", [Value::String(suffix)]) => Value::String(
                text.strip_suffix(suffix.as_str())
                    .unwrap_or(text)
                    .to_string(),
            ),
            (Value::String(text), "succ" | "next", []) => Value::String(string_successor(text)),
            (Value::String(text), "ord", []) => match text.chars().next() {
                Some(character) => Value::Integer(character as i64),
                None => panic!("empty string"),
            },
            (Value::String(text), "partition", [Value::String(separator)]) => {
                match text.find(separator.as_str()) {
                    Some(at) => Value::array(vec![
                        Value::String(text[..at].to_string()),
                        Value::String(separator.clone()),
                        Value::String(text[at + separator.len()..].to_string()),
                    ]),
                    None => Value::array(vec![
                        Value::String(text.clone()),
                        Value::String(String::new()),
                        Value::String(String::new()),
                    ]),
                }
            }
            (Value::String(text), "rpartition", [Value::String(separator)]) => {
                match text.rfind(separator.as_str()) {
                    Some(at) => Value::array(vec![
                        Value::String(text[..at].to_string()),
                        Value::String(separator.clone()),
                        Value::String(text[at + separator.len()..].to_string()),
                    ]),
                    None => Value::array(vec![
                        Value::String(String::new()),
                        Value::String(String::new()),
                        Value::String(text.clone()),
                    ]),
                }
            }
            (Value::String(text), "rindex", [Value::String(needle)]) => {
                last_position_of(text, needle, None)
            }
            (Value::String(text), "rindex", [Value::String(needle), Value::Integer(from)]) => {
                last_position_of(text, needle, Some(*from))
            }
            // `casecmp` folds ASCII case only, as Ruby's does; `casecmp?`
            // folds all of Unicode.
            (Value::String(text), "casecmp", [Value::String(other)]) => Value::Integer(
                ordering_value(text.to_ascii_lowercase().cmp(&other.to_ascii_lowercase())),
            ),
            (Value::String(text), "casecmp?", [Value::String(other)]) => {
                Value::Boolean(case_folded(text) == case_folded(other))
            }
            (Value::String(text), "codepoints", []) => Value::array(
                text.chars()
                    .map(|character| Value::Integer(character as i64))
                    .collect(),
            ),
            (Value::String(text), "bytes", []) => Value::array(
                text.bytes()
                    .map(|byte| Value::Integer(byte as i64))
                    .collect(),
            ),
            (Value::String(text), "bytesize", []) => Value::Integer(text.len() as i64),
            // A string is UTF-8, always (ADR 0069): there is one encoding to
            // answer, and no sequence a string can hold is invalid in it.
            (Value::String(_), "encoding", []) => Value::String("UTF-8".to_string()),
            (Value::String(_), "valid_encoding?", []) => Value::Boolean(true),
            (Value::String(text), "hex", []) => Value::Integer(parsed_in_base(text, 16)),
            // Ruby's character-list methods over literal characters (ADR
            // 0088): the set spellings refuse inside `literal_characters`.
            (Value::String(text), "tr" | "tr_s", [from, to]) => {
                let from = literal_characters(name, from);
                let to = literal_characters(name, to);
                Value::String(translated(text, &from, &to, name == "tr_s"))
            }
            (Value::String(text), "delete", sets) if !sets.is_empty() => {
                let sets: Vec<Vec<String>> = sets
                    .iter()
                    .map(|set| literal_characters(name, set))
                    .collect();
                Value::String(
                    text.graphemes(true)
                        .filter(|grapheme| !sets.iter().all(|set| lists(set, grapheme)))
                        .collect(),
                )
            }
            (Value::String(text), "squeeze", sets) => {
                let sets: Vec<Vec<String>> = sets
                    .iter()
                    .map(|set| literal_characters(name, set))
                    .collect();
                Value::String(squeezed(text, &sets))
            }
            // Unicode's four normalization forms, Ruby's (ADR 0087): the
            // text rewritten, or whether rewriting would change nothing.
            (Value::String(text), "unicode_normalize", []) => {
                Value::String(normalized(text, &Value::Symbol("nfc".to_string())))
            }
            (Value::String(text), "unicode_normalize", [form]) => {
                Value::String(normalized(text, form))
            }
            (Value::String(text), "unicode_normalized?", []) => {
                Value::Boolean(normalized(text, &Value::Symbol("nfc".to_string())) == *text)
            }
            (Value::String(text), "unicode_normalized?", [form]) => {
                Value::Boolean(normalized(text, form) == *text)
            }
            // The leading number as a rational or a complex (ADR 0085),
            // Ruby's own lenient readers ported (#106).
            (Value::String(text), "to_r", []) => crate::tower::string_to_r(text),
            (Value::String(text), "to_c", []) => crate::tower::string_to_c(text),
            (Value::String(text), "oct", []) => Value::Integer(parsed_octal(text)),
            // A replacement reads Ruby's escapes (ADR 0086, #161) with a
            // string pattern too: `\0` and `\&` the match, a group empty.
            (
                Value::String(text),
                "sub" | "gsub",
                [Value::String(pattern), Value::String(replacement)],
            ) => {
                let mut result = String::new();
                let mut copied_to = 0;
                for (start, end) in matched_spans(text, pattern, name == "gsub") {
                    result.push_str(&text[copied_to..start]);
                    let found = crate::regexp::literal_found(text, start, end);
                    result.push_str(&crate::regexp::expand_replacement(replacement, &found));
                    copied_to = end;
                }
                result.push_str(&text[copied_to..]);
                Value::String(result)
            }
            // A hash replacement (#311): each match's text is looked up and
            // its value's `to_s` written; a match no key holds is replaced
            // with nothing, Ruby's rule, and a nil value refuses as nil's
            // `to_s` does.
            (
                Value::String(text),
                "sub" | "gsub",
                [
                    pattern @ (Value::Regex(_) | Value::String(_)),
                    Value::Hash(replacement),
                ],
            ) => {
                let spans: Vec<(usize, usize)> = match pattern {
                    Value::Regex(pattern) => {
                        let matches = if name == "gsub" {
                            pattern.all(text)
                        } else {
                            pattern.search(text).into_iter().collect()
                        };
                        matches
                            .iter()
                            .map(|found| found.spans[0].expect("a match has a whole"))
                            .collect()
                    }
                    Value::String(needle) => matched_spans(text, needle, name == "gsub"),
                    _ => unreachable!(),
                };
                let mut result = String::new();
                let mut copied_to = 0;
                for (start, end) in spans {
                    result.push_str(&text[copied_to..start]);
                    let matched = Value::String(text[start..end].to_string());
                    if let Some((_, value)) = replacement.iter().find(|(key, _)| *key == matched) {
                        if matches!(value, Value::Nil) {
                            panic!("nil has no method 'to_s' — handle the nil case first");
                        }
                        result.push_str(&value.to_string());
                    }
                    copied_to = end;
                }
                result.push_str(&text[copied_to..]);
                Value::String(result)
            }
            // A pattern beside a replacement that is neither text nor a
            // hash: the replacement is the argument at fault, in Ruby's
            // words.
            (
                Value::String(_),
                "sub" | "gsub",
                [Value::Regex(_) | Value::String(_), replacement],
            ) => panic!(
                "no implicit conversion of {} into String",
                replacement.type_name()
            ),
            (Value::String(_), "sub" | "gsub", [other, _]) => panic!(
                "wrong argument type {} (expected Regexp)",
                other.type_name()
            ),
            (Value::String(text), "upcase", []) => Value::String(text.to_uppercase()),
            // NUL strips with the whitespace, as in Ruby (#344).
            (Value::String(text), "strip", []) => {
                Value::String(text.trim_matches(strippable).to_string())
            }
            (Value::String(text), "lstrip", []) => {
                Value::String(text.trim_start_matches(strippable).to_string())
            }
            (Value::String(text), "rstrip", []) => {
                Value::String(text.trim_end_matches(strippable).to_string())
            }
            // One trailing line ending comes off — `\r\n` as a unit, else one
            // `\n` or `\r` — and a string without one passes through whole.
            // The rule is shared with the runtime's.
            (Value::String(text), "chomp", []) => {
                Value::String(portland_ruby_rules::chomp(text).to_string())
            }
            // `chomp(separator)` (#343), Ruby's three readings: a line feed
            // asks what the bare form asks, an empty string takes every
            // trailing line ending off, and anything else comes off once
            // where the string ends with it.
            (Value::String(text), "chomp", [Value::String(separator)]) => {
                let trimmed = match separator.as_str() {
                    "\n" => portland_ruby_rules::chomp(text),
                    "" => {
                        let mut rest = text.as_str();
                        while let Some(shorter) = rest
                            .strip_suffix("\r\n")
                            .or_else(|| rest.strip_suffix('\n'))
                        {
                            rest = shorter;
                        }
                        rest
                    }
                    other => text.strip_suffix(other).unwrap_or(text),
                };
                Value::String(trimmed.to_string())
            }
            (Value::String(text), "ascii_only?", []) => Value::Boolean(text.is_ascii()),
            // Ruby's capitalize moves both ways: the first character up, all
            // the rest down. The first goes to titlecase, so where upcasing
            // one character makes several — ß to SS — only the first stays
            // upper: `"ß".capitalize` is `"Ss"`.
            (Value::String(text), "capitalize", []) => {
                let mut characters = text.chars();
                match characters.next() {
                    None => Value::String(String::new()),
                    Some(first) => {
                        let mut upper = first.to_uppercase();
                        let head: String = upper.next().into_iter().collect();
                        let expansion = upper.collect::<String>().to_lowercase();
                        Value::String(head + &expansion + &characters.as_str().to_lowercase())
                    }
                }
            }
            (Value::String(text), "swapcase", []) => Value::String(
                text.chars()
                    .map(|character| {
                        if character.is_uppercase() {
                            character.to_lowercase().collect::<String>()
                        } else if character.is_lowercase() {
                            character.to_uppercase().collect::<String>()
                        } else {
                            character.to_string()
                        }
                    })
                    .collect::<String>(),
            ),
            // Ruby's rule, one copy with the runtime's (#581).
            (Value::String(text), "lines", []) => Value::array(
                portland_ruby_rules::lines(text)
                    .into_iter()
                    .map(|line| Value::String(line.to_string()))
                    .collect(),
            ),
            // Where a substring starts — a maybe, counted in characters the
            // way `length` counts them.
            (Value::String(text), "index", [Value::String(needle)]) => {
                portland_ruby_rules::find(text, needle)
                    .map_or(Value::Nil, |position| Value::Integer(position as i64))
            }
            // From a start position, counted in characters and from the end
            // when negative, as the Regexp form reads one (#316); a position
            // outside the string finds nothing.
            (Value::String(text), "index", [Value::String(needle), Value::Integer(from)]) => {
                let boundaries: Vec<usize> = text
                    .grapheme_indices(true)
                    .map(|(at, _)| at)
                    .chain(std::iter::once(text.len()))
                    .collect();
                let count = boundaries.len() as i64 - 1;
                let position = if *from < 0 { count + from } else { *from };
                if position < 0 || position > count {
                    Value::Nil
                } else {
                    let start = boundaries[position as usize];
                    text[start..]
                        .find(needle.as_str())
                        .map_or(Value::Nil, |byte_position| {
                            Value::Integer(
                                text[..start + byte_position].graphemes(true).count() as i64
                            )
                        })
                }
            }
            // One character only: Ruby's multi-character count is a
            // character-set count, not a substring count, and following it
            // quietly would be principle 5's exact shape — so more refuses.
            (Value::String(text), "count", [Value::String(needle)]) => {
                if needle.graphemes(true).count() != 1 {
                    panic!(
                        "count takes a single character — Ruby's multi-character count is a character set, not a substring, and Portland does not guess"
                    );
                }
                Value::Integer(
                    text.graphemes(true)
                        .filter(|grapheme| crate::value::canonically_equal(grapheme, needle))
                        .count() as i64,
                )
            }
            (receiver, "to_s", []) => Value::String(self.rendered(receiver)),
            // `between?` and `clamp` (ADR 0054): on anything `<=>` orders.
            (receiver, "between?", [low, high]) if orderable(receiver) => {
                let above_low = self.ordering_of(receiver, low) >= 0;
                let below_high = self.ordering_of(receiver, high) <= 0;
                Value::Boolean(above_low && below_high)
            }
            // One range for both bounds (#101), endless and beginless too,
            // over anything `<=>` orders (ADR 0081); an exclusive range
            // with an end has no top to clamp to.
            (receiver, "clamp", [bounds @ Value::Range { .. }]) if orderable(receiver) => {
                let bounds = bounds.clone();
                let (low, high, exclusive) = range_ends(&bounds);
                if exclusive && high.is_some() {
                    panic!("'clamp' cannot take an exclusive range — write 'low..high'");
                }
                if let (Some(low), Some(high)) = (low, high)
                    && self.ordering_of(low, high) > 0
                {
                    panic!(
                        "'clamp' takes the low bound first, got {} then {}",
                        low.shown(),
                        high.shown()
                    );
                }
                if let Some(low) = low
                    && self.ordering_of(receiver, low) < 0
                {
                    low.clone()
                } else if let Some(high) = high
                    && self.ordering_of(receiver, high) > 0
                {
                    high.clone()
                } else {
                    receiver.clone()
                }
            }
            (receiver, "clamp", [low, high]) if orderable(receiver) => {
                // Bounds given backwards refuse, as Ruby raises for them,
                // rather than answering whichever bound was checked first.
                if self.ordering_of(low, high) > 0 {
                    panic!(
                        "'clamp' takes the low bound first, got {} then {}",
                        low.shown(),
                        high.shown()
                    );
                }
                if self.ordering_of(receiver, low) < 0 {
                    low.clone()
                } else if self.ordering_of(receiver, high) > 0 {
                    high.clone()
                } else {
                    receiver.clone()
                }
            }
            (receiver, name, arguments) => {
                // Two values between brackets read a match's groups and a
                // string's slice (ADR 0091, #314); an array spells the same
                // slice by name.
                if name == "[]" && arguments.len() == 2 {
                    refusal("arguments");
                    panic!("{}", two_value_index_sentence(receiver, arguments));
                }
                if let Some(survivor) = alias_survivor(name) {
                    refusal("alias");
                    panic!("{name} is spelled {survivor} here");
                }
                // The table (#88) tells three things apart here: no such
                // method — ADR 0047 shape 2's runtime row; a real method with
                // the wrong count — the arity sentence, ratified 2026-09-23;
                // and a real method given arguments it cannot take, which has
                // no wording yet and keeps the catch-all's.
                let signature = receiver
                    .type_tag()
                    .and_then(|tag| crate::builtins::signature(tag, name));
                match (receiver.type_tag(), signature) {
                    (Some(_), None) => {
                        refusal("missing");
                        // A removed Ruby method names its rewrite (#135):
                        // `fetch`, `push`, `freeze`, `send`, and kin.
                        if let Some(sentence) = crate::lexer::retired_sentence(name) {
                            panic!("{sentence}");
                        }
                        let type_name = receiver.type_name();
                        panic!(
                            "{} is {} {type_name}, which has no method '{name}'",
                            receiver.shown(),
                            Value::article_for(&type_name)
                        )
                    }
                    (Some(_), Some((low, high)))
                        if arguments.len() < low || arguments.len() > high =>
                    {
                        refusal("arity");
                        // An open-ended count (`dig/1+`) has no upper bound to
                        // name (#338).
                        let expected = if low == high {
                            low.to_string()
                        } else if high == usize::MAX {
                            format!("{low} or more")
                        } else {
                            format!("{low} to {high}")
                        };
                        panic!(
                            "'{name}' takes {expected} {}, got {}",
                            Value::arguments_word(&expected),
                            arguments.len()
                        )
                    }
                    (Some(_), Some(_)) => {
                        refusal("arguments");
                        let shown: Vec<String> =
                            arguments.iter().map(|argument| argument.shown()).collect();
                        panic!(
                            "undefined method {name} for {} with [{}]",
                            receiver.shown(),
                            shown.join(", ")
                        )
                    }
                    (None, _) => {
                        refusal("missing");
                        // Ruby's Struct lookups by a runtime name (ADR 0062):
                        // the fields are names only, and `to_h` carries the
                        // dynamic case.
                        if let Value::Struct {
                            name: struct_name, ..
                        } = &receiver
                            && matches!(name, "dig" | "values_at" | "deconstruct_keys")
                        {
                            panic!(
                                "'{name}' is not a {struct_name}'s — its fields are read by their bare names; for a name decided at runtime, write 'to_h.{name}'"
                            );
                        }
                        let shown: Vec<String> =
                            arguments.iter().map(|argument| argument.shown()).collect();
                        panic!(
                            "undefined method {name} for {} with [{}]",
                            receiver.shown(),
                            shown.join(", ")
                        )
                    }
                }
            }
        })
    }

    fn builtin_name(name: &str) -> bool {
        matches!(
            name,
            "Complex"
                | "Rational"
                | "failure"
                | "format"
                | "inspect"
                | "p"
                | "panic"
                | "pp"
                | "print"
                | "printf"
                | "puts"
                | "rand"
                | "require"
                | "require_relative"
                | "some"
                | "sprintf"
                | "srand"
                | "warn"
        )
    }

    /// A require sits at a file's top level (ADR 0077 §3): inside a method
    /// or a block it refuses, naming the rewrite — the checker says this
    /// first on the compiler side; the seed says it when the line runs.
    fn refuse_nested_require(&self, name: &str) {
        if self.call_depth > 0 || self.nesting > 0 {
            panic!(
                "'{name}' belongs at the top of the file — a program is its require closure, known at build (ADR 0049); move it there"
            );
        }
    }

    /// Load another Portland file, Ruby-style: the path is resolved against
    /// the requiring file's directory, `.pdx` is implied, and a file loads
    /// only once (returns false when already loaded).
    fn require_relative(&mut self, path: &str) -> bool {
        self.refuse_nested_require("require_relative");
        // Inside the core, a file names its neighbors in the binary.
        if self.loading_core {
            let name = if path.ends_with(".pdx") {
                path.to_string()
            } else {
                format!("{path}.pdx")
            };
            return self.load_core_file(&name);
        }
        let base = self
            .current_file
            .as_ref()
            .and_then(|file| file.parent())
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let mut resolved = base.join(path);
        if resolved.extension().is_none() {
            resolved.set_extension("pdx");
        }
        let Ok(resolved) = resolved.canonicalize() else {
            let beside = self
                .current_file
                .as_ref()
                .map_or(".".to_string(), |file| file.display().to_string());
            panic!("cannot load '{path}' — not found beside {beside}");
        };
        self.load_file(resolved)
    }

    /// The load path (ADR 0077 §1): the `-I` directories in order, then the
    /// program's own `lib/` — beside the entry file, and under the directory
    /// `pdx` runs from — each once, as written.
    fn load_path_directories(&self) -> Vec<String> {
        let mut directories = self.load_path.clone();
        let beside_entry = self
            .entry_file
            .as_ref()
            .and_then(|file| file.parent())
            .map(|directory| {
                let shown = directory.display().to_string();
                if shown.is_empty() {
                    "lib".to_string()
                } else {
                    format!("{shown}/lib")
                }
            })
            .unwrap_or_else(|| "lib".to_string());
        for directory in [beside_entry, "lib".to_string()] {
            if !directories.contains(&directory) {
                directories.push(directory);
            }
        }
        directories
    }

    /// `require "name"` (ADR 0077): a core name is a quiet no-op answering
    /// false; otherwise the first directory on the load path holding
    /// `name.pdx` or `name.rb` — both at once refuses, never picks — and a
    /// name found nowhere refuses naming the path searched.
    fn require(&mut self, name: &str) -> bool {
        self.refuse_nested_require("require");
        if matches!(name, "json" | "set") {
            return false;
        }
        let directories = self.load_path_directories();
        let has_extension = name
            .rsplit('/')
            .next()
            .is_some_and(|last| last.contains('.'));
        for directory in &directories {
            let joined = std::path::Path::new(directory).join(name);
            let candidates: Vec<std::path::PathBuf> = if has_extension {
                vec![joined]
            } else {
                vec![joined.with_extension("pdx"), joined.with_extension("rb")]
            };
            let hits: Vec<std::path::PathBuf> = candidates
                .into_iter()
                .filter(|candidate| candidate.is_file())
                .collect();
            match hits.as_slice() {
                [] => continue,
                [found] => {
                    let resolved = found
                        .canonicalize()
                        .unwrap_or_else(|error| panic!("cannot load '{name}' — {error}"));
                    return self.load_file(resolved);
                }
                _ => {
                    let shown: Vec<String> =
                        hits.iter().map(|hit| hit.display().to_string()).collect();
                    panic!(
                        "cannot load '{name}' — both {} are on the load path; keep one",
                        shown.join(" and ")
                    );
                }
            }
        }
        panic!(
            "cannot load '{name}' — not found on the load path ({})",
            directories.join(", ")
        );
    }

    /// Run one resolved file once, in a scope of its own (#95): its
    /// declarations cross, its locals do not. Answers false for a file
    /// already loaded. Shared by `require` and `require_relative`.
    fn load_file(&mut self, resolved: std::path::PathBuf) -> bool {
        if self.loaded.contains(&resolved) {
            return false;
        }
        self.loaded.insert(resolved.clone());
        let source = std::fs::read_to_string(&resolved)
            .unwrap_or_else(|error| panic!("cannot load '{}' — {error}", resolved.display()));
        let source = crate::lexer::normalize_line_endings(source);
        let program = parser::parse(&source);
        let previous_file = self.current_file.replace(resolved);
        // A required file gets the scope a method call gets (#95): bare
        // locals do not cross, in either direction. Its defs, structs,
        // enums, traits, and constants live in their own tables and cross
        // on their own.
        let mut scope = HashMap::default();
        std::mem::swap(&mut self.variables, &mut scope);
        self.run_body(&program.statements);
        std::mem::swap(&mut self.variables, &mut scope);
        self.current_file = previous_file;
        true
    }

    /// Every element as an f64, for comparing and totalling across the
    /// integer/float line (ADR 0018). The values themselves are answered
    /// from the originals, so this is a key, never a replacement.
    fn numbers_of(elements: &[Value], method: &str) -> Vec<f64> {
        elements
            .iter()
            .map(|element| match element {
                Value::Integer(value) => *value as f64,
                Value::Float(value) => *value,
                Value::Rational { .. } => crate::tower::to_f64(element),
                other => panic!("{method} needs an array of numbers, found {other:?}"),
            })
            .collect()
    }

    fn all_strings(elements: &[Value]) -> bool {
        !elements.is_empty()
            && elements
                .iter()
                .all(|element| matches!(element, Value::String(_)))
    }

    /// `min`/`max` over a uniform array — strings alphabetically, numbers
    /// numerically — answering the element itself. Empty is absence, like
    /// every other partial lookup (ADR 0010).
    fn extreme(elements: &[Value], which: &str) -> Value {
        if elements.is_empty() {
            return Value::Nil;
        }
        if Self::all_strings(elements) {
            let chosen = elements
                .iter()
                .map(|element| match element {
                    Value::String(text) => text,
                    _ => unreachable!("all elements are strings"),
                })
                .fold(None, |best: Option<&String>, text| match best {
                    None => Some(text),
                    Some(best) if (which == "min") == (text < best) => Some(text),
                    Some(best) => Some(best),
                })
                .expect("the array is not empty");
            return Value::present(Value::String(chosen.clone()));
        }
        let keys = Self::numbers_of(elements, which);
        let mut chosen = 0;
        for (position, key) in keys.iter().enumerate() {
            let better = if which == "min" {
                key.total_cmp(&keys[chosen]).is_lt()
            } else {
                key.total_cmp(&keys[chosen]).is_gt()
            };
            if better {
                chosen = position;
            }
        }
        Value::present(elements[chosen].clone())
    }

    /// After a block ran: `Some(outcome)` when the iteration must stop now.
    /// A comparator block's answer for `left` against `right` (#99): an
    /// integer compared with 0, as Ruby reads one, refused otherwise in ADR
    /// 0054's words for `<=>`. `Err` carries a `break` or `return` out, as
    /// `block_interrupt` hands it.
    /// The least or the greatest of the elements by a comparator block
    /// (#99), the first of equals, or none for no elements. `name` is the
    /// method written, which a block answering other than an Integer is
    /// refused by (#485). `Err` carries a `break` or `return` out.
    fn block_extreme(
        &mut self,
        elements: Vec<Value>,
        block: &Block,
        name: &str,
        greatest: bool,
    ) -> Result<Option<Value>, Option<Value>> {
        let mut best: Option<Value> = None;
        for element in elements {
            let replaces = match &best {
                None => true,
                Some(current) => {
                    let ordering = self.block_ordering(block, &element, current, name)?;
                    if greatest { ordering > 0 } else { ordering < 0 }
                }
            };
            if replaces {
                best = Some(element);
            }
        }
        Ok(best)
    }

    fn block_ordering(
        &mut self,
        block: &Block,
        left: &Value,
        right: &Value,
        name: &str,
    ) -> Result<i64, Option<Value>> {
        let answer = self.run_block(block, vec![left.clone(), right.clone()]);
        if let Some(interrupted) = self.block_interrupt() {
            return Err(interrupted);
        }
        match answer {
            Some(Value::Integer(ordering)) => Ok(ordering.signum()),
            other => {
                let got = other.map_or("nothing".to_string(), |value| value.shown());
                panic!("'{name}' block answers -1, 0, or 1, got {got}")
            }
        }
    }

    /// A `break` is consumed here and the call produces nil (ADR 0012);
    /// a `return` stays pending and unwinds to the enclosing method, as
    /// does a `break` already aimed at a yielding call's frame (#166).
    fn block_interrupt(&mut self) -> Option<Option<Value>> {
        match self.pending {
            None => None,
            Some(Pending::Break { target: None }) => {
                self.pending = None;
                Some(Some(Value::Nil))
            }
            _ => Some(None),
        }
    }

    /// Run a block as a closure: it sees the enclosing scope; its parameters
    /// are block-local (shadowed, then restored), and names first assigned
    /// inside the block die at `end` (ADR 0001's third closure rule).
    fn run_block(&mut self, block: &Block, arguments: Vec<Value>) -> Option<Value> {
        let arguments = spread_for_block(&block.parameters, arguments);
        if block.parameters.len() > arguments.len() {
            let expected = block.parameters.len().to_string();
            panic!(
                "block expects {expected} {}, got {}",
                Value::arguments_word(&expected),
                arguments.len()
            );
        }
        let opened = self.open_scope();
        let shadowed: Vec<(String, Option<Binding>)> = block
            .parameters
            .iter()
            .map(|parameter| (parameter.clone(), self.variables.get(parameter).cloned()))
            .collect();
        for (parameter, argument) in block.parameters.iter().zip(arguments) {
            if self.methods.contains_key(parameter) || Self::builtin_name(parameter) {
                panic!("block parameter {parameter} shadows method {parameter} — rename one");
            }
            // ADR 0017: `it` is implicit, so a collision with an existing
            // local is confusing rather than merely shadowing. Named
            // parameters keep the ordinary shadow-and-restore rule.
            if parameter == "it" && self.variables.contains_key("it") {
                panic!("`it` is a local here and a block parameter there — rename one");
            }
            self.variables.insert(
                parameter.clone(),
                Binding {
                    mutable: false,
                    value: argument,
                },
            );
        }
        let result = self.run_nested(&block.body);
        // `next` ends just this invocation of the block; `break` and `return`
        // stay pending for the iterating caller to handle.
        if matches!(self.pending, Some(Pending::Next)) {
            self.pending = None;
        }
        // The parameters go back to what they hid, or go; then fresh
        // block-locals die at end, and outer bindings survive.
        for (parameter, original) in shadowed {
            match original {
                Some(binding) => self.variables.insert(parameter, binding),
                None => self.variables.remove(&parameter),
            };
        }
        self.close_scope(opened);
        result
    }

    /// The one enum check a *runtime* can make: a payload names the labels
    /// its case declared.
    ///
    /// Membership ("is `:pendign` a case of this enum?") and exhaustiveness
    /// are static — they need to know which enum a position expects, and the
    /// seed has no types — so both are the compiler's checker's. This one is
    /// answerable because the value carries its own case name.
    ///
    /// Enums are looked up by case name across every declaration, since a
    /// bare `:paid` says nothing about which vocabulary it came from. Two
    /// enums may share a case name; they must then agree on its labels, or
    /// the seed cannot tell which was meant.
    fn check_payload_labels(&self, case: &str, payload: &[(String, Value)]) {
        let declarations: Vec<&Vec<String>> = self
            .enums
            .values()
            .filter_map(|info| {
                info.cases
                    .iter()
                    .find(|(name, _)| name == case)
                    .map(|(_, labels)| labels)
            })
            .collect();

        let Some(labels) = declarations.first() else {
            panic!("no enum declares a case :{case}");
        };
        if declarations.iter().any(|other| other != labels) {
            panic!(
                "two enums declare :{case} with different payloads — the seed cannot tell them apart"
            );
        }

        let given: Vec<&String> = payload.iter().map(|(label, _)| label).collect();
        let expected: Vec<&String> = labels.iter().collect();
        if given != expected {
            let wanted = expected
                .iter()
                .map(|label| format!("{label}:"))
                .collect::<Vec<_>>()
                .join(", ");
            panic!("`:{case}` takes ({wanted})");
        }
    }

    /// Take a binding's value out for an in-place update, leaving nil behind.
    ///
    /// The caller is about to rebind the name, so the hole is temporary — but
    /// taking rather than cloning is the whole point. Cloning a `Value` clones
    /// its `Rc`, leaving a refcount of 2, so `Rc::make_mut` would copy the
    /// entire collection on every append. That is what made `<<` quadratic:
    /// `tokens << token` over 20,000 tokens copied ~200M elements (#34).
    ///
    /// Taking makes us the sole owner, so `make_mut` mutates in place — and
    /// immutability is preserved *because* the refcount says nobody else can
    /// see the value. Where the value is genuinely shared (`other = list`),
    /// the refcount is 2 and `make_mut` copies, which is exactly right.
    ///
    /// Immutable bindings are cloned instead: `assign` is about to reject the
    /// rebind, and the REPL keeps running after catching that panic, so the
    /// binding has to survive intact.
    fn take_for_update(&mut self, name: &str) -> Value {
        let binding = self
            .variables
            .get_mut(name)
            .unwrap_or_else(|| panic!("undefined variable {name}"));

        if binding.mutable {
            std::mem::replace(&mut binding.value, Value::Nil)
        } else {
            binding.value.clone()
        }
    }

    /// The write half of `name[index] = value` — shared by IndexUpdate and
    /// SlotCompound: arrays replace in range (or append at the end), hashes
    /// replace or add the pair.
    fn write_slot(&mut self, name: &str, index: Value, value: Value) -> Option<Value> {
        let current = self.take_for_update(name);
        match (current, index) {
            (Value::Array(mut elements), Value::Integer(index)) => {
                let length = elements.len() as i64;
                let position = if index < 0 { length + index } else { index };
                if position == length {
                    std::rc::Rc::make_mut(&mut elements).push(value);
                } else if position >= 0 && position < length {
                    std::rc::Rc::make_mut(&mut elements)[position as usize] = value;
                } else {
                    self.restore(name, Value::Array(elements));
                    panic!("index {index} out of range for assignment to {name}");
                }
                Some(Value::Array(elements))
            }
            (Value::Hash(mut pairs), key) => {
                let entries = std::rc::Rc::make_mut(&mut pairs);
                match entries.iter_mut().find(|(existing, _)| *existing == key) {
                    Some(pair) => pair.1 = value,
                    None => entries.push((key, value)),
                }
                Some(Value::Hash(pairs))
            }
            (current, index) => {
                let message = format!("cannot index-assign {current:?} with {index:?}");
                self.restore(name, current);
                panic!("{message}")
            }
        }
    }

    /// Put a taken value back, on a path that is about to panic. The REPL
    /// survives panics, so a failed append must not leave nil behind.
    fn restore(&mut self, name: &str, value: Value) {
        if let Some(binding) = self.variables.get_mut(name) {
            binding.value = value;
        }
    }

    /// Bind or rebind a name, enforcing ADR 0001: `mutable` declares a new
    /// rebindable name exactly once; a bare assignment creates an immutable
    /// binding or rebinds an existing mutable one.
    fn assign(&mut self, name: &str, value: Value, declare_mutable: bool) {
        // A constant is bound once, from anywhere (ADR 0053).
        if self.constants.contains_key(name) && !self.redefinable {
            panic!("'{name}' is a constant — it is bound once");
        }
        // The no-shadow rule: a name is a local or a method, never both.
        if self.lookup_method(name).is_some() || Self::builtin_name(name) {
            panic!("local {name} shadows method {name} — rename one");
        }
        if declare_mutable {
            if self.variables.contains_key(name) {
                panic!("{name} is already declared — mutable declares a new name once");
            }
            self.variables.insert(
                name.to_string(),
                Binding {
                    mutable: true,
                    value,
                },
            );
            return;
        }
        match self.variables.get(name) {
            Some(binding) if !binding.mutable => {
                panic!(
                    "{name} is immutable — declare it `mutable {name} = ...` if it needs to change"
                );
            }
            Some(_) => {
                self.variables.insert(
                    name.to_string(),
                    Binding {
                        mutable: true,
                        value,
                    },
                );
            }
            None => {
                self.variables.insert(
                    name.to_string(),
                    Binding {
                        mutable: false,
                        value,
                    },
                );
            }
        }
    }

    /// Bind pattern captures into the enclosing scope: same rules as a bare
    /// assignment (immutable clash = error, suggesting the ^ pin).
    fn bind_captures(&mut self, captures: Vec<(String, Value)>) {
        for (name, value) in captures {
            self.assign(&name, value, false);
        }
    }

    /// Try one pattern against a value: `Some(captures)` on a match (empty
    /// for literal patterns), `None` on a miss.
    fn match_pattern(
        &mut self,
        pattern: &Pattern,
        subject: &Value,
    ) -> Option<Vec<(String, Value)>> {
        self.match_pattern_with(pattern, subject, &[])
    }

    /// The names a pattern has bound so far plus these — what a pin to the
    /// right reads (ADR 0080): `in [n, ^n]`.
    fn bound_so_far(
        earlier: &[(String, Value)],
        captures: &[(String, Value)],
    ) -> Vec<(String, Value)> {
        let mut all = earlier.to_vec();
        all.extend(captures.iter().cloned());
        all
    }

    fn match_pattern_with(
        &mut self,
        pattern: &Pattern,
        subject: &Value,
        earlier: &[(String, Value)],
    ) -> Option<Vec<(String, Value)>> {
        // A failure is transparent to patterns (ADR 0027): its whole use is
        // carrying the reason to a handler whose tool is the pattern, so
        // `in ReadFailed(reason:)` matches the payload and a capture binds
        // it. (A some-box stays opaque — its whole use is distinguishability.)
        let mut subject = subject;
        while let Value::Failure(inner) = subject {
            subject = inner;
        }
        match pattern {
            Pattern::Alternative(options) => options
                .iter()
                .find_map(|option| self.match_pattern_with(option, subject, earlier)),
            // `pattern => name` (ADR 0080): the inner pattern must match, and
            // the whole value binds under the name.
            Pattern::Binding { name, pattern } => {
                let mut captures = self.match_pattern_with(pattern, subject, earlier)?;
                captures.push((name.clone(), subject.clone()));
                Some(captures)
            }
            // `{a: 0, b:}` (ADR 0080): a hash with symbol keys, each named
            // key present and matching; partial unless `**nil` or the bare
            // `{}` closes it; `**rest` binds the pairs not named.
            Pattern::Hash { pairs, rest } => {
                let Value::Hash(entries) = subject else {
                    return None;
                };
                let mut captures = Vec::new();
                for (label, sub_pattern) in pairs {
                    let value = entries
                        .iter()
                        .find(|(key, _)| matches!(key, Value::Symbol(name) if name == label))
                        .map(|(_, value)| value)?;
                    match sub_pattern {
                        None => captures.push((label.clone(), value.clone())),
                        Some(sub_pattern) => {
                            let so_far = Self::bound_so_far(earlier, &captures);
                            captures.extend(self.match_pattern_with(sub_pattern, value, &so_far)?)
                        }
                    }
                }
                let named = |key: &Value| matches!(key, Value::Symbol(name) if pairs.iter().any(|(label, _)| label == name));
                match rest {
                    crate::ast::HashRest::Open => {}
                    crate::ast::HashRest::Closed => {
                        if entries.iter().any(|(key, _)| !named(key)) {
                            return None;
                        }
                    }
                    crate::ast::HashRest::Bind(name) => {
                        let remaining: Vec<(Value, Value)> = entries
                            .iter()
                            .filter(|(key, _)| !named(key))
                            .cloned()
                            .collect();
                        captures.push((name.clone(), Value::hash(remaining)));
                    }
                }
                Some(captures)
            }
            // `in :paid(on:)` — the case name must match, then each named
            // label binds or matches deeper (ADR 0022 §1).
            Pattern::EnumCase { name, payload } => {
                let Value::EnumCase {
                    name: case,
                    payload: values,
                } = subject
                else {
                    return None;
                };
                if case != name {
                    return None;
                }
                let mut captures = Vec::new();
                for (label, inner) in payload {
                    let value = values
                        .iter()
                        .find(|(given, _)| given == label)
                        .map(|(_, value)| value)?;
                    match inner {
                        // `on:` alone binds a name of the same name.
                        None => captures.push((label.clone(), value.clone())),
                        Some(pattern) => {
                            let so_far = Self::bound_so_far(earlier, &captures);
                            captures.extend(self.match_pattern_with(pattern, value, &so_far)?)
                        }
                    }
                }
                Some(captures)
            }
            // A range pattern tests membership, not equality (ADR 0019 §1),
            // over any ends `<=>` orders (ADR 0081).
            Pattern::Range {
                end,
                exclusive,
                start,
            } => {
                let start = start.as_ref().map(|side| self.value_of(side));
                let end = end.as_ref().map(|side| self.value_of(side));
                let range = build_range(start, end, *exclusive);
                self.range_covers(&range, subject).then(Vec::new)
            }
            Pattern::Array { elements, rest } => {
                let Value::Array(values) = subject else {
                    return None;
                };
                match rest {
                    None if values.len() != elements.len() => return None,
                    Some(_) if values.len() < elements.len() => return None,
                    _ => {}
                }
                let mut captures = Vec::new();
                for (element, value) in elements.iter().zip(values.iter()) {
                    let so_far = Self::bound_so_far(earlier, &captures);
                    captures.extend(self.match_pattern_with(element, value, &so_far)?);
                }
                if let Some(Some(name)) = rest {
                    let remainder = values[elements.len()..].to_vec();
                    captures.push((name.clone(), Value::array(remainder)));
                }
                Some(captures)
            }
            // A `_`-prefixed name matches anything and binds nothing (ADR
            // 0080), so it may appear any number of times.
            Pattern::Capture(name) if name.starts_with('_') => Some(Vec::new()),
            Pattern::Capture(name) => Some(vec![(name.clone(), subject.clone())]),
            // A pin reads a name bound to its left in the same pattern
            // first (ADR 0080), then the variables.
            Pattern::Pin(name) => {
                let value = earlier
                    .iter()
                    .rev()
                    .find(|(bound, _)| bound == name)
                    .map(|(_, value)| value.clone())
                    .unwrap_or_else(|| {
                        self.variables
                            .get(name)
                            .unwrap_or_else(|| panic!("undefined variable {name} in a ^ pin"))
                            .value
                            .clone()
                    });
                // A pin tests by `===`, as Ruby's does (#257): a type
                // type-tests (#255), a range covers, a pattern matches, a
                // set holds, a struct answers its own `===`, and anything
                // else compares by `==`.
                self.case_equal(&value, subject).then(Vec::new)
            }
            Pattern::Literal(expression) => {
                if self.value_of(expression) == *subject {
                    Some(Vec::new())
                } else {
                    None
                }
            }
            Pattern::Struct {
                fields: pattern_fields,
                name,
            } => {
                // Builtin type patterns (#27): `in String`, `in Integer`, …
                // — the type predicate, pattern-flavored, the same names
                // `when` matches by. No reflection API.
                if matches!(
                    name.as_str(),
                    "Array"
                        | "Boolean"
                        | "Float"
                        | "Hash"
                        | "Integer"
                        | "Random"
                        | "Range"
                        | "Set"
                        | "String"
                        | "Symbol"
                        | "Complex"
                        | "Rational"
                        | "Regexp"
                        | "MatchData"
                ) {
                    if !pattern_fields.is_empty() {
                        panic!("the builtin type pattern {name} takes no fields");
                    }
                    let matched = matches!(
                        (name.as_str(), subject),
                        ("Array", Value::Array(_))
                            | ("Boolean", Value::Boolean(_))
                            | ("Hash", Value::Hash(_))
                            | ("Float", Value::Float(_))
                            | ("Integer", Value::Integer(_))
                            | ("Random", Value::Random(_))
                            | ("Range", Value::Range { .. })
                            | ("Set", Value::Set(_))
                            | ("String", Value::String(_))
                            | ("Symbol", Value::Symbol(_))
                            | ("Regexp", Value::Regex(_))
                            | ("MatchData", Value::MatchData(_))
                            | ("Complex", Value::Complex { .. })
                            | ("Rational", Value::Rational { .. })
                    );
                    return if matched { Some(Vec::new()) } else { None };
                }
                // A trait is not a type a value has, so as a pattern it
                // would match nothing, silently; it refuses instead (#300).
                if Self::resolve(&self.module_path, name, &self.structs).is_none()
                    && Self::resolve(&self.module_path, name, &self.traits).is_some()
                {
                    panic!("{}", trait_pattern_sentence(name));
                }
                // So is an enum's (#698): its cases do not say which enum
                // they belong to.
                if Self::resolve(&self.module_path, name, &self.structs).is_none()
                    && Self::resolve(&self.module_path, name, &self.enums).is_some()
                {
                    panic!("{}", enum_pattern_sentence(name));
                }
                // A name nothing declares would match nothing, silently, and
                // a typo would make the arm dead; it refuses as a bare name
                // does (#406, #98).
                if Self::resolve(&self.module_path, name, &self.structs).is_none()
                    && Self::resolve(&self.module_path, name, &self.traits).is_none()
                    && Self::resolve(&self.module_path, name, &self.enums).is_none()
                {
                    panic!("'{name}' is not defined");
                }
                let Value::Struct {
                    fields,
                    name: struct_name,
                } = subject
                else {
                    return None;
                };
                if struct_name != name {
                    return None;
                }
                let mut captures = Vec::new();
                for (label, sub_pattern) in pattern_fields {
                    let value = fields
                        .iter()
                        .find(|(field, _)| field == label)
                        .unwrap_or_else(|| panic!("{name} has no field {label}"))
                        .1
                        .clone();
                    match sub_pattern {
                        // `field:` shorthand binds under the field's name.
                        None => captures.push((label.clone(), value)),
                        Some(sub_pattern) => {
                            let so_far = Self::bound_so_far(earlier, &captures);
                            captures.extend(self.match_pattern_with(
                                sub_pattern,
                                &value,
                                &so_far,
                            )?)
                        }
                    }
                }
                Some(captures)
            }
        }
    }

    /// Ruby's case equality, as `case/when` reads it (#151,
    /// docs/ruby/pattern-matching.md): a type name matches a value of that
    /// type, a range the numbers it covers, a struct defining `===` answers
    /// for itself, and anything else matches by equality.
    fn case_matches(&mut self, pattern: &Expression, subject: &Value) -> bool {
        if let Expression::Variable(name) = pattern
            && let Some(matched) = self.type_matches(name, subject)
        {
            return matched;
        }
        let pattern = self.value_of(pattern);
        self.case_equal(&pattern, subject)
    }

    /// Case equality on a pattern already evaluated: what `when` asks of
    /// its value, and what a `^` pin asks of the value it reads (#257).
    fn case_equal(&mut self, pattern: &Value, subject: &Value) -> bool {
        match (pattern, subject) {
            // A type held in a local, a parameter, or a field type-tests as
            // the written name does (#255).
            (Value::Type(name), _) => Self::held_type_matches(name, subject),
            // A range's `===` is `cover?` (ADR 0081), over any ends.
            (Value::Range { .. }, _) => self.range_covers(pattern, subject),
            (Value::Struct { name, .. }, _) if self.struct_defines(name, "===") => {
                let method = Self::resolve(&self.module_path, name, &self.structs)
                    .and_then(|(_, info)| info.methods.get("===").cloned())
                    .expect("the struct defines ===");
                let answer = self.call_struct_method(
                    name.clone(),
                    pattern.clone(),
                    method,
                    vec![subject.clone()],
                    Vec::new(),
                );
                match answer {
                    Some(Value::Boolean(matched)) => matched,
                    other => {
                        let got = other.map_or("nothing".to_string(), |value| value.shown());
                        panic!("'===' answers true or false, got {got}")
                    }
                }
            }
            // A set's `===` is membership (ADR 0082), as Ruby's.
            (Value::Set(members), _) => members.contains(subject),
            // A pattern's `===` is a match on a string or a symbol (ADR 0086).
            (Value::Regex(pattern), _) => crate::regexp::case_matches(pattern, subject),
            // Portland's own `==`, so `1 === 1.0` as `1 == 1.0` does.
            _ => {
                apply_binary(pattern.clone(), &BinaryOperator::Equals, subject.clone())
                    == Value::Boolean(true)
            }
        }
    }

    /// Whether `subject` is of the type `name` names, when `name` names a
    /// type: a builtin's, or a struct's. `None` when it names neither.
    fn type_matches(&self, name: &str, subject: &Value) -> Option<bool> {
        if matches!(
            name,
            "Array"
                | "Boolean"
                | "Float"
                | "Hash"
                | "Integer"
                | "Random"
                | "Range"
                | "Set"
                | "String"
                | "Symbol"
                | "Complex"
                | "Rational"
                | "Regexp"
                | "MatchData"
        ) {
            return Some(subject.type_name() == name);
        }
        let (qualified, _) = Self::resolve(&self.module_path, name, &self.structs)?;
        Some(
            matches!(subject, Value::Struct { name: struct_name, .. } if *struct_name == qualified),
        )
    }

    /// Whether `subject` is of the type a type value names (#255): a type
    /// held in a local, a parameter, a field, or a pin. The name is already
    /// qualified, so a struct compares by it directly.
    fn held_type_matches(name: &str, subject: &Value) -> bool {
        match subject {
            Value::Struct {
                name: struct_name, ..
            } => struct_name == name,
            _ => subject.type_name() == name,
        }
    }

    fn struct_defines(&self, name: &str, method: &str) -> bool {
        Self::resolve(&self.module_path, name, &self.structs)
            .is_some_and(|(_, info)| info.methods.contains_key(method))
    }

    /// A struct's own `to_s` or `inspect`, when it defines one (#282): what
    /// `puts`, `print`, and `warn` write for it, or what `p` writes. Any
    /// other value, or a struct without the method, answers `None`, and the
    /// value's own rendering stands.
    fn own_rendering(&mut self, value: &Value, method: &str) -> Option<String> {
        let Value::Struct { name, .. } = value else {
            return None;
        };
        let defined = Self::resolve(&self.module_path, name, &self.structs)
            .and_then(|(_, info)| info.methods.get(method).cloned())?;
        let answer =
            self.call_struct_method(name.clone(), value.clone(), defined, Vec::new(), Vec::new());
        match answer {
            Some(Value::String(text)) => Some(text),
            other => {
                let got = other.map_or("nothing".to_string(), |value| value.shown());
                panic!("'{method}' answers a String, got {got}")
            }
        }
    }

    /// What a `sub` or `gsub` block answered, as the text put in the match's
    /// place: its `to_s`, as Ruby converts it (#370). An array's `to_s` is
    /// its source form (ADR 0060), where joining it would have run its
    /// elements together.
    fn replacement_text(&mut self, answer: Value) -> String {
        match answer {
            Value::Array(_) => self.rendered(&answer),
            other => self.joined(&[other], ""),
        }
    }

    /// A value as source, the way `p` and `inspect` show it (#285): a
    /// struct that defines `inspect` renders by it wherever it sits — an
    /// element, a hash key or value, a set member, another struct's field —
    /// and everything else takes `Value::inspect`'s form.
    fn inspected(&mut self, value: &Value) -> String {
        value.inspect_with(&mut |inner| self.own_rendering(inner, "inspect"))
    }

    /// A value as text, the way `puts`, `to_s`, `join`, and interpolation
    /// show it (#285): a struct's own `to_s` when it defines one. A
    /// collection's `to_s` is its `inspect` (ADR 0060), and a struct
    /// without a `to_s` shows its fields, so the values inside either
    /// render by their own `inspect`.
    fn rendered(&mut self, value: &Value) -> String {
        if let Some(own) = self.own_rendering(value, "to_s") {
            return own;
        }
        match value {
            Value::Struct { .. } => {
                value.inspect_inside_with(&mut |inner| self.own_rendering(inner, "inspect"))
            }
            Value::Array(_)
            | Value::EnumCase { .. }
            | Value::Failure(_)
            | Value::Hash(_)
            | Value::Set(_)
            | Value::Some(_) => self.inspected(value),
            other => other.to_string(),
        }
    }

    /// `join` (#104): each element as `to_s` renders it, a nested array
    /// joined into the same string with the same separator, as Ruby's is.
    /// A nil element refuses as interpolating one does, since nil has no
    /// `to_s` (ADR 0005) — Ruby's silent "" would be the one place nil
    /// rendered.
    fn joined(&mut self, elements: &[Value], separator: &str) -> String {
        let mut parts = Vec::with_capacity(elements.len());
        for element in elements {
            parts.push(match element {
                Value::Array(inner) => self.joined(inner, separator),
                Value::Nil => panic!("nil has no method 'to_s' — handle the nil case first"),
                other => self.rendered(other),
            });
        }
        parts.join(separator)
    }

    /// What to say of an expression read for a value it did not produce. A
    /// `yield` whose block answered nothing is the block's doing, and is
    /// said so by the name of the method it was handed to (#484), since a
    /// method written in the core reads its block this way.
    fn no_value_sentence(&self, expression: &Expression) -> String {
        match (expression, &self.current_block) {
            // A method the language defines says where the writer most
            // likely meant to go; a program's own is only named (#487).
            (Expression::Yield(_), Some(handed)) => {
                let handed = handed.borrow();
                if handed.language {
                    Self::silent_block_sentence(&handed.method)
                } else {
                    format!("{}'s block produced no value", handed.method)
                }
            }
            // Anything else is named as the program wrote it (#473): a
            // call by its name, and the rest by the kind of thing it is.
            (
                Expression::Call { name, .. }
                | Expression::MethodCall { name, .. }
                | Expression::Variable(name),
                _,
            ) => format!("{name} produced no value"),
            (Expression::Yield(_), None) => "yield produced no value".to_string(),
            (Expression::If { .. }, _) => "the if produced no value".to_string(),
            (Expression::Case { .. } | Expression::CaseIn { .. }, _) => {
                "the case produced no value".to_string()
            }
            (_, _) => "the expression produced no value".to_string(),
        }
    }

    /// What to say of a block that answered nothing where a method the
    /// language defines reads its answer (#484). A walk that gathers each
    /// answer is most often written where `each` was meant, and says so:
    /// the receiver of the language's `map` has an `each` (#487).
    fn silent_block_sentence(name: &str) -> String {
        match name {
            "map" | "collect" | "flat_map" => format!(
                "{name}'s block produced no value — to run a block for each element without gathering, use each"
            ),
            _ => format!("{name}'s block produced no value"),
        }
    }

    /// Refuse a block whose answer a method reads as a verdict (#484) and
    /// which answered something other than true or false: the value as
    /// `inspect` shows it, or that there was none.
    fn refuse_verdict(&mut self, name: &str, answer: Option<Value>) -> ! {
        match answer {
            Some(value) => panic!(
                "{name}'s block must answer true or false, got {}",
                self.inspected(&value)
            ),
            None => panic!("{}", Self::silent_block_sentence(name)),
        }
    }

    /// Evaluate an expression that must produce a value.
    fn value_of(&mut self, expression: &Expression) -> Value {
        self.expression(expression)
            .unwrap_or_else(|| panic!("{}", self.no_value_sentence(expression)))
    }

    /// An operand or an argument: its value, or `None` when evaluating it
    /// left a `return` or `break` unwinding (#208) — a `yield` whose block
    /// unwound — so the enclosing expression stops where Ruby's does
    /// rather than reading a value that never came. Anything else that
    /// produces no value is the bug `value_of` names.
    fn operand(&mut self, expression: &Expression) -> Option<Value> {
        let value = self.expression(expression);
        if value.is_none() && self.pending.is_none() {
            panic!("{}", self.no_value_sentence(expression));
        }
        value
    }

    /// Evaluate an expression that must be a strict boolean — the right
    /// side of a logical operator, named by its quoted glyph (ADR 0047).
    fn boolean_of(&mut self, expression: &Expression, context: &str) -> bool {
        match self.value_of(expression) {
            Value::Boolean(value) => value,
            other => panic!("{context} needs true or false, got {}", other.shown()),
        }
    }

    /// The struct method `name` on the current receiver, if both exist.
    fn own_struct_method(&self, name: &str) -> Option<std::rc::Rc<Method>> {
        let (struct_name, _) = self.self_receiver.as_ref()?;
        self.structs
            .get(struct_name)
            .and_then(|info| info.methods.get(name))
            .or_else(|| {
                self.core_types
                    .get(struct_name)
                    .and_then(|methods| methods.get(name))
            })
            .cloned()
    }

    /// Whether a method's body yields anywhere: a core method takes a
    /// block exactly when it does. Read off the body's debug form, which
    /// names every `yield` in it as `Yield(` — crude, and enough for the
    /// core's own source, which is the only code asked.
    fn method_yields(method: &Method) -> bool {
        format!("{:?}", method.body).contains("Yield(")
    }

    /// Whether a name is a builtin type's, which a core file may define
    /// the methods of (ADR 0093).
    fn core_type_named(name: &str) -> bool {
        matches!(
            name,
            "Array" | "Hash" | "Range" | "Set" | "String" | "Integer" | "Float" | "Symbol"
        )
    }

    /// The builtin type a value is, by the name a core file gives it.
    fn core_type_of(value: &Value) -> Option<&'static str> {
        match value {
            Value::Array(_) => Some("Array"),
            Value::Hash(_) => Some("Hash"),
            Value::Range { .. } => Some("Range"),
            Value::Set(_) => Some("Set"),
            Value::String(_) => Some("String"),
            Value::Integer(_) => Some("Integer"),
            Value::Float(_) => Some("Float"),
            Value::Symbol(_) => Some("Symbol"),
            _ => None,
        }
    }

    /// The constant `name` of the current receiver's type (#145), if both
    /// exist — `Token::KINDS` read as `KINDS` from a `Token` method.
    fn own_type_constant(&self, name: &str) -> Option<Value> {
        let (struct_name, _) = self.self_receiver.as_ref()?;
        self.constants
            .get(&format!("{struct_name}::{name}"))
            .cloned()
    }

    /// Run one struct method: a fresh scope of the receiver's fields (bare,
    /// immutable) plus parameters; `self` is the receiver (#27).
    fn call_struct_method(
        &mut self,
        struct_name: String,
        receiver: Value,
        method: std::rc::Rc<Method>,
        arguments: Vec<Value>,
        keyword_arguments: Vec<(String, Value)>,
    ) -> Option<Value> {
        let required = method
            .parameters
            .iter()
            .take_while(|parameter| parameter.default.is_none())
            .count();
        let total = method.parameters.len();
        if arguments.len() < required || arguments.len() > total {
            let expected = if required == total {
                format!("{required}")
            } else {
                format!("{required} to {total}")
            };
            panic!(
                "{struct_name} method expects {expected} {}, got {}",
                Value::arguments_word(&expected),
                arguments.len()
            );
        }
        self.call_depth += 1;
        if self.call_depth > MAXIMUM_CALL_DEPTH {
            panic!("call stack deeper than {MAXIMUM_CALL_DEPTH} frames (infinite recursion?)");
        }
        // A fresh scope: bare locals do not cross; namespace constants are
        // in `constants`, which every frame reads (ADR 0021).
        let mut scope = HashMap::default();
        std::mem::swap(&mut self.variables, &mut scope);
        let field_names: Vec<String> = if let Value::Struct { fields, .. } = &receiver {
            for (field, value) in fields.iter() {
                self.variables.insert(
                    field.clone(),
                    Binding {
                        mutable: false,
                        value: value.clone(),
                    },
                );
            }
            fields.iter().map(|(field, _)| field.clone()).collect()
        } else if self.core_types.contains_key(&struct_name) {
            // A builtin value has no fields to bring into scope.
            Vec::new()
        } else {
            panic!("struct method on a non-struct receiver: {receiver:?}");
        };
        let mut supplied = arguments.into_iter();
        for parameter in &method.parameters {
            if field_names.contains(&parameter.name) {
                panic!(
                    "parameter {} shadows a field of {struct_name} — rename one",
                    parameter.name
                );
            }
            let value = match supplied.next() {
                Some(value) => value,
                None => {
                    let default = parameter.default.as_ref().unwrap();
                    self.value_of(default)
                }
            };
            self.variables.insert(
                parameter.name.clone(),
                Binding {
                    mutable: parameter.mutable,
                    value,
                },
            );
        }
        let mut keyword_arguments = keyword_arguments;
        for parameter in &method.keyword_parameters {
            if field_names.contains(&parameter.name) {
                panic!(
                    "parameter {} shadows a field of {struct_name} — rename one",
                    parameter.name
                );
            }
            let position = keyword_arguments
                .iter()
                .position(|(label, _)| *label == parameter.name);
            let value = match position {
                Some(index) => keyword_arguments.remove(index).1,
                None => match &parameter.default {
                    Some(default) => self.value_of(default),
                    None => panic!(
                        "{struct_name} method missing keyword argument {}",
                        parameter.name
                    ),
                },
            };
            self.variables.insert(
                parameter.name.clone(),
                Binding {
                    mutable: parameter.mutable,
                    value,
                },
            );
        }
        if let Some((label, _)) = keyword_arguments.first() {
            panic!("{struct_name} method got unknown keyword argument {label}");
        }
        let previous_self = self.self_receiver.replace((struct_name, receiver));
        let caller_module = std::mem::replace(&mut self.module_path, method.home.clone());
        let caller_home = std::mem::replace(&mut self.home_depth, self.call_depth);
        // `fields` is legal only inside `def self.new` itself (ADR 0031),
        // never in anything it calls.
        let caller_fields = self.fields_target.take();
        let mut result = self.run_body(&method.body);
        self.fields_target = caller_fields;
        self.home_depth = caller_home;
        self.module_path = caller_module;
        self.call_depth -= 1;
        self.self_receiver = previous_self;
        std::mem::swap(&mut self.variables, &mut scope);
        match self.pending.take() {
            None => {}
            // Consumed here only when this frame is the write site (ADR
            // 0025); a return aimed further out keeps unwinding, and this
            // method's own result never happened.
            Some(Pending::Return { target, value }) => {
                if target > self.call_depth {
                    result = value;
                } else {
                    self.pending = Some(Pending::Return { target, value });
                }
            }
            // A `break` that left a block handed to this call ends the
            // call with nil (#166, ADR 0012); aimed further out, it keeps
            // unwinding. Unaimed, it never left a loop and refuses.
            Some(Pending::Break {
                target: Some(target),
            }) => {
                if target > self.call_depth {
                    result = Some(Value::Nil);
                } else {
                    self.pending = Some(Pending::Break {
                        target: Some(target),
                    });
                }
            }
            Some(Pending::Break { target: None }) => panic!("break outside of a loop"),
            Some(Pending::Next) => panic!("next outside of a loop"),
        }
        result
    }

    fn call(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
        keyword_arguments: Vec<(String, Value)>,
    ) -> Option<Value> {
        // Inside a struct method, bare calls reach own methods first (#27).
        if let Some(method) = self.own_struct_method(name) {
            let (struct_name, receiver) = self.self_receiver.clone().unwrap();
            return self.call_struct_method(
                struct_name,
                receiver,
                method,
                arguments,
                keyword_arguments,
            );
        }
        // `fields(...)` — the raw constructor, and only inside `def self.new`
        // (ADR 0031). The name is unclaimable there: a program's own `fields`
        // function is refused rather than guessed at.
        if name == "fields" {
            if let Some(target) = self.fields_target.clone() {
                if self.lookup_method(name).is_some() {
                    panic!(
                        "fields is the raw constructor inside def self.new — rename the fields function"
                    );
                }
                if !arguments.is_empty() {
                    panic!("fields takes keyword arguments, not positional ones");
                }
                let info = self
                    .structs
                    .get(&target)
                    .unwrap_or_else(|| panic!("undefined struct {target}"))
                    .clone();
                return Some(Self::fill_fields(&target, &info.fields, keyword_arguments));
            }
            if self.lookup_method(name).is_none() {
                panic!("`fields` is the raw constructor — it only exists inside def self.new");
            }
        }
        // Formatting is a function, not the `%` operator (ADR 0067): Ruby's
        // directives whole, the keyword arguments its `%<name>d` and
        // `%{name}` references. `sprintf` is the twin.
        if (name == "format" || name == "sprintf") && self.lookup_method(name).is_none() {
            let template = match arguments.first() {
                Some(Value::String(template)) => template,
                Some(other) => panic!(
                    "no implicit conversion of {} into String",
                    other.type_name()
                ),
                None => panic!("too few arguments"),
            };
            let formatted = crate::format::format_values_shown(
                template,
                &arguments[1..],
                &keyword_arguments,
                &mut |value, source| {
                    if source {
                        self.inspected(value)
                    } else {
                        self.rendered(value)
                    }
                },
            );
            return Some(Value::String(formatted));
        }
        // `printf` is `format` then `print`, so it reads `format`'s keywords
        // (#264); every other builtin function takes none.
        if !keyword_arguments.is_empty() && name != "printf" && self.lookup_method(name).is_none() {
            panic!("{name} takes no keyword arguments");
        }
        if name == "puts" && self.lookup_method(name).is_none() {
            // Like Ruby: bare puts() prints a blank line.
            if arguments.is_empty() {
                self.emit_standard_output("\n")
                    .expect("failed to write output");
            }
            for argument in &arguments {
                // Crude preview of the compile error: nil has no rendering.
                if matches!(argument, Value::Nil) {
                    panic!(
                        "puts got nil — handle the nil case first (p renders nil for debugging)"
                    );
                }
                // A failure printing casually is a sad path going unnoticed.
                if matches!(argument, Value::Failure(_)) {
                    panic!(
                        "puts got a failure — handle the failure case first (p renders it for debugging)"
                    );
                }
                // Ruby's rule: a line already ending in a newline gets no
                // second one.
                let text = self.rendered(argument);
                let newline = if text.ends_with('\n') { "" } else { "\n" };
                self.emit_standard_output(&format!("{text}{newline}"))
                    .expect("failed to write output");
            }
            return None;
        }
        // `print` is `puts` without the newline, answering nil (#185); the
        // nil and failure refusals are the same ones.
        if name == "print" && self.lookup_method(name).is_none() {
            for argument in &arguments {
                if matches!(argument, Value::Nil) {
                    panic!(
                        "print got nil — handle the nil case first (p renders nil for debugging)"
                    );
                }
                if matches!(argument, Value::Failure(_)) {
                    panic!(
                        "print got a failure — handle the failure case first (p renders it for debugging)"
                    );
                }
                let text = self.rendered(argument);
                self.emit_standard_output(&text)
                    .expect("failed to write output");
            }
            return Some(Value::Nil);
        }
        // `printf` is `format` then `print` (#185).
        if name == "printf" && self.lookup_method(name).is_none() {
            let template = match arguments.first() {
                Some(Value::String(template)) => template,
                Some(other) => panic!(
                    "no implicit conversion of {} into String",
                    other.type_name()
                ),
                None => panic!("too few arguments"),
            };
            let formatted = crate::format::format_values_shown(
                template,
                &arguments[1..],
                &keyword_arguments,
                &mut |value, source| {
                    if source {
                        self.inspected(value)
                    } else {
                        self.rendered(value)
                    }
                },
            );
            self.emit_standard_output(&formatted)
                .expect("failed to write output");
            return Some(Value::Nil);
        }
        // `warn` is `puts` to standard error, answering nil (#185): each
        // argument on its own line, an array's elements each on theirs.
        if name == "warn" && self.lookup_method(name).is_none() {
            let mut lines: Vec<Value> = Vec::new();
            for argument in arguments {
                match argument {
                    Value::Array(elements) => lines.extend(elements.iter().cloned()),
                    other => lines.push(other),
                }
            }
            for line in &lines {
                if matches!(line, Value::Nil) {
                    panic!(
                        "warn got nil — handle the nil case first (p renders nil for debugging)"
                    );
                }
                if matches!(line, Value::Failure(_)) {
                    panic!(
                        "warn got a failure — handle the failure case first (p renders it for debugging)"
                    );
                }
                let text = self.rendered(line);
                let newline = if text.ends_with('\n') { "" } else { "\n" };
                self.emit_standard_error(&format!("{text}{newline}"));
            }
            return Some(Value::Nil);
        }
        if name == "some" && self.lookup_method(name).is_none() {
            let mut arguments = arguments;
            match arguments.len() {
                1 => return Some(Value::present(arguments.remove(0))),
                other => panic!("some takes one argument, got {other}"),
            }
        }
        // `failure(reason)` — absence with a reason (ADR 0027). Always a
        // real box, where `some` boxes only nil and other boxes.
        if name == "failure" && self.lookup_method(name).is_none() {
            let mut arguments = arguments;
            match arguments.len() {
                1 => return Some(Value::Failure(Box::new(arguments.remove(0)))),
                other => panic!("failure takes one argument, got {other}"),
            }
        }
        if name == "panic" && self.lookup_method(name).is_none() {
            // The only crash is one you typed (ADR 0010).
            match arguments.as_slice() {
                [Value::String(message)] => panic!("{message}"),
                _ => panic!("panic needs one string message"),
            }
        }
        // `pp` is `p` here: there is no pretty-printer to defer to (#185).
        if (name == "p" || name == "pp") && self.lookup_method(name).is_none() {
            for argument in &arguments {
                let inspected = self.inspected(argument);
                self.emit_standard_output(&format!("{inspected}\n"))
                    .expect("failed to write output");
            }
            // Like Ruby: p returns its argument, so it drops into any
            // expression — and nil with nothing to show (ADR 0012).
            let mut arguments = arguments;
            return match arguments.len() {
                0 => Some(Value::Nil),
                1 => Some(arguments.remove(0)),
                _ => Some(Value::array(arguments)),
            };
        }
        // `p` without the printing (ADR 0026): the source-shaped rendering as
        // a string, for composing into messages. A function rather than a
        // method so absence needs no ceremony — nil is its most important
        // input, and nil has no methods (ADR 0006).
        if name == "inspect" && self.lookup_method(name).is_none() {
            match arguments.as_slice() {
                [argument] => return Some(Value::String(self.inspected(argument))),
                other => panic!("inspect takes one argument, got {}", other.len()),
            }
        }

        // Crude IO builtins so real programs are possible before the object
        // model exists; names and shapes are placeholders, not decisions.
        if self.lookup_method(name).is_none() {
            match (name, arguments.as_slice()) {
                // The ambient generator (ADR 0065): Ruby's Kernel#rand, which
                // takes a count, a float it truncates, or a range, and falls
                // back to a float in [0, 1) for nothing or 0; `srand`
                // reseeds it and answers the seed before.
                ("rand", []) => return Some(Value::Float(self.random.real())),
                ("rand", [bound]) => {
                    let answer = random_rand(&mut self.random, bound, false);
                    return Some(answer);
                }
                // Ruby reads `srand(0)` as "a fresh random seed", like no
                // argument at all.
                ("srand", []) | ("srand", [Value::Integer(0)]) => {
                    let previous = self.random.seed;
                    self.random = crate::random::Mt::new(crate::random::entropy_seed());
                    return Some(Value::Integer(previous));
                }
                ("srand", [Value::Integer(seed)]) => {
                    let previous = self.random.seed;
                    self.random = crate::random::Mt::new(*seed);
                    return Some(Value::Integer(previous));
                }
                ("require_relative", [Value::String(path)]) => {
                    return Some(Value::Boolean(self.require_relative(path)));
                }
                ("require", [Value::String(name)]) => {
                    return Some(Value::Boolean(self.require(name)));
                }
                // The tower's constructors (ADR 0085), Ruby's spellings.
                ("Rational", _) => return Some(crate::tower::rational_function(&arguments)),
                ("Complex", _) => return Some(crate::tower::complex_function(&arguments)),
                _ => {}
            }
        }

        let method = self.lookup_method(name).unwrap_or_else(|| {
            // A removed Ruby spelling names its rewrite (#135) before the
            // seventh wording says nothing defines it.
            if let Some(sentence) = crate::lexer::retired_sentence(name) {
                panic!("{sentence}");
            }
            panic!("'{name}' is not defined")
        });
        let required = method
            .parameters
            .iter()
            .take_while(|parameter| parameter.default.is_none())
            .count();
        let total = method.parameters.len();
        if arguments.len() < required || arguments.len() > total {
            let expected = if required == total {
                format!("{required}")
            } else {
                format!("{required} to {total}")
            };
            panic!(
                "{name} expects {expected} {}, got {}",
                Value::arguments_word(&expected),
                arguments.len()
            );
        }

        self.call_depth += 1;
        if self.call_depth > MAXIMUM_CALL_DEPTH {
            panic!("call stack deeper than {MAXIMUM_CALL_DEPTH} frames (infinite recursion?)");
        }
        // Methods get a fresh scope: parameters only, no outer locals.
        // Bind left to right so a default can reference earlier parameters.
        // Bare locals do not cross; namespace constants are in
        // `constants`, which every frame reads (ADR 0021).
        let mut scope = HashMap::default();
        std::mem::swap(&mut self.variables, &mut scope);
        let mut supplied = arguments.into_iter();
        for parameter in &method.parameters {
            if self.methods.contains_key(&parameter.name) || Self::builtin_name(&parameter.name) {
                panic!(
                    "parameter {} shadows method {} — rename one",
                    parameter.name, parameter.name
                );
            }
            let value = match supplied.next() {
                Some(value) => value,
                None => {
                    let default = parameter.default.as_ref().unwrap();
                    self.value_of(default)
                }
            };
            self.variables.insert(
                parameter.name.clone(),
                Binding {
                    mutable: parameter.mutable,
                    value,
                },
            );
        }
        // Keyword parameters bind after positionals, in declaration order,
        // so their defaults can reference any earlier parameter.
        let mut keyword_arguments = keyword_arguments;
        for parameter in &method.keyword_parameters {
            if self.methods.contains_key(&parameter.name) || Self::builtin_name(&parameter.name) {
                panic!(
                    "parameter {} shadows method {} — rename one",
                    parameter.name, parameter.name
                );
            }
            let position = keyword_arguments
                .iter()
                .position(|(label, _)| *label == parameter.name);
            let value = match position {
                Some(index) => keyword_arguments.remove(index).1,
                None => match &parameter.default {
                    Some(default) => self.value_of(default),
                    None => panic!("{name} missing keyword argument {}", parameter.name),
                },
            };
            self.variables.insert(
                parameter.name.clone(),
                Binding {
                    mutable: parameter.mutable,
                    value,
                },
            );
        }
        if let Some((label, _)) = keyword_arguments.first() {
            panic!("{name} got unknown keyword argument {label}");
        }
        // A top-level method body has no receiver, even when called from
        // inside a struct method.
        let previous_self = self.self_receiver.take();
        // Bare names resolve from where the method was written (ADR 0021).
        let caller_module = std::mem::replace(&mut self.module_path, method.home.clone());
        let caller_home = std::mem::replace(&mut self.home_depth, self.call_depth);
        // `fields` is legal only inside `def self.new` itself (ADR 0031):
        // the target arrives only via the defined-`new` dispatch, and every
        // other call boundary clears it.
        let caller_fields = std::mem::replace(&mut self.fields_target, self.pending_fields.take());
        let mut result = self.run_body(&method.body);
        self.fields_target = caller_fields;
        self.home_depth = caller_home;
        self.module_path = caller_module;
        self.call_depth -= 1;
        self.self_receiver = previous_self;
        std::mem::swap(&mut self.variables, &mut scope);
        match self.pending.take() {
            None => {}
            // Consumed here only when this frame is the write site (ADR
            // 0025); a return aimed further out keeps unwinding, and this
            // method's own result never happened.
            Some(Pending::Return { target, value }) => {
                if target > self.call_depth {
                    result = value;
                } else {
                    self.pending = Some(Pending::Return { target, value });
                }
            }
            // A `break` that left a block handed to this call ends the
            // call with nil (#166, ADR 0012); aimed further out, it keeps
            // unwinding. Unaimed, it never left a loop and refuses.
            Some(Pending::Break {
                target: Some(target),
            }) => {
                if target > self.call_depth {
                    result = Some(Value::Nil);
                } else {
                    self.pending = Some(Pending::Break {
                        target: Some(target),
                    });
                }
            }
            Some(Pending::Break { target: None }) => panic!("break outside of a loop"),
            Some(Pending::Next) => panic!("next outside of a loop"),
        }
        result
    }
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_an_integer_literal() {
        assert_eq!(evaluate("42"), Some(Value::Integer(42)));
    }

    #[test]
    fn evaluates_integer_addition() {
        assert_eq!(evaluate("1 + 2 + 3"), Some(Value::Integer(6)));
    }

    #[test]
    fn a_method_can_yield_to_a_block() {
        assert_eq!(
            evaluate(
                "def twice\n  yield\n  yield\nend\n\nmutable count = 0\ntwice do\n  count += 1\nend\ncount\n"
            ),
            Some(Value::Integer(2))
        );
    }

    #[test]
    fn evaluates_symbol_literals() {
        assert_eq!(evaluate(":paid"), Some(Value::Symbol("paid".to_string())));
        assert_eq!(evaluate(":ship!"), Some(Value::Symbol("ship!".to_string())));
        assert_eq!(
            evaluate(r#":"odd key""#),
            Some(Value::Symbol("odd key".to_string()))
        );
    }

    #[test]
    fn symbols_compare_by_equality_and_are_not_strings() {
        assert_eq!(evaluate(":paid == :paid"), Some(Value::Boolean(true)));
        assert_eq!(evaluate(":paid == :pending"), Some(Value::Boolean(false)));
        // ADR 0023: a Symbol is not a String, and saying so is the point —
        // Ruby answers `false` here and moves on.
        assert_eq!(evaluate(r#":paid == "paid""#), Some(Value::Boolean(false)));
    }

    #[test]
    fn a_symbol_writes_itself_back_as_source() {
        assert_eq!(evaluate(":paid").unwrap().inspect(), ":paid");
        assert_eq!(
            evaluate(r#":"odd key""#).unwrap().inspect(),
            r#":"odd key""#
        );
        // `to_s` drops the colon: the name, as text.
        assert_eq!(
            evaluate(":paid.to_s"),
            Some(Value::String("paid".to_string()))
        );
    }

    #[test]
    fn a_symbol_may_be_made_from_text() {
        // ADR 0071 superseded ADR 0023 §3's cut: `to_sym` and `intern`
        // answer a Symbol, a symbol's own `to_sym` is itself, and an
        // interpolated symbol is the string's `to_sym`.
        assert_eq!(
            evaluate(r#""paid".to_sym"#),
            Some(Value::Symbol("paid".to_string()))
        );
        assert_eq!(
            evaluate(r#""odd key".intern"#),
            Some(Value::Symbol("odd key".to_string()))
        );
        assert_eq!(
            evaluate(":paid.to_sym"),
            Some(Value::Symbol("paid".to_string()))
        );
        assert_eq!(
            evaluate(
                r##"name = "x"
:"prefix_#{name}_#{1 + 1}""##
            ),
            Some(Value::Symbol("prefix_x_2".to_string()))
        );
        assert_eq!(
            evaluate(r#":"a\"b\n""#),
            Some(Value::Symbol("a\"b\n".to_string()))
        );
    }

    #[test]
    #[should_panic(
        expected = "is a symbol made from text, which has no name until it runs — bind it to a local and pin that: ^name"
    )]
    fn an_interpolated_symbol_is_not_a_pattern() {
        evaluate(
            r##"name = "a"
case :a
in :"#{name}" then 1
else 2
end"##,
        );
    }

    #[test]
    fn hash_shorthand_makes_symbol_keys() {
        let hash = evaluate(r#"{name: "pdx", port: 8080}"#).unwrap();
        // Written back the way it would be typed — the shorthand, because
        // that is the only symbol-key spelling (ADR 0023 §1).
        assert_eq!(hash.inspect(), r#"{name: "pdx", port: 8080}"#);
        assert_eq!(
            evaluate(r#"{name: "pdx"}[:name]"#),
            Some(Value::String("pdx".to_string()))
        );
    }

    #[test]
    fn the_rocket_survives_for_keys_the_shorthand_cannot_say() {
        // Non-identifier symbol keys, and every non-symbol key. Note this
        // parts company with Ruby, which prints `{"odd key": 1}`.
        assert_eq!(
            evaluate(r#"{:"odd key" => 1}"#).unwrap().inspect(),
            r#"{:"odd key" => 1}"#
        );
        assert_eq!(
            evaluate(r#"{"string" => 1, sym: 2}"#).unwrap().inspect(),
            r#"{"string" => 1, sym: 2}"#
        );
    }

    #[test]
    #[should_panic(expected = "write name: instead of :name =>")]
    fn refuses_the_rocket_for_a_shorthand_expressible_symbol_key() {
        evaluate(r#"{:name => "pdx"}"#);
    }

    /// The worked example from ADR 0022, so the ADR and the seed cannot
    /// drift apart on the headline shape.
    const PURCHASE: &str = "\
struct Purchase
  amount
  status

  enum Status
    :pending
    :paid(on:)
    :refunded(on:, reason:)
  end
end
";

    #[test]
    fn declares_enums_nested_and_top_level() {
        // A vocabulary owned by one concept nests; one owned by nobody does
        // not (ADR 0022 §2). Both are just declarations at runtime.
        let source = format!("{PURCHASE}\nenum Ordering\n  :less\n  :equal\nend\n:pending");
        assert_eq!(
            evaluate(&source),
            Some(Value::Symbol("pending".to_string()))
        );
    }

    #[test]
    fn a_payload_free_case_is_a_plain_symbol() {
        // Nothing about `:pending` needs to survive to runtime — the
        // declaration is compile-time information.
        let source = format!("{PURCHASE}\n:pending");
        assert_eq!(
            evaluate(&source),
            Some(Value::Symbol("pending".to_string()))
        );
    }

    #[test]
    fn a_payload_carrying_case_writes_itself_back_as_source() {
        let source = format!("{PURCHASE}\n:refunded(on: \"friday\", reason: \"damaged\")");
        assert_eq!(
            evaluate(&source).unwrap().inspect(),
            r#":refunded(on: "friday", reason: "damaged")"#
        );
    }

    #[test]
    fn destructures_an_enum_payload_in_a_pattern() {
        let source = format!(
            "{PURCHASE}\ncase :paid(on: \"tuesday\")\nin :pending then \"no\"\nin :paid(on:) then on\nend"
        );
        assert_eq!(
            evaluate(&source),
            Some(Value::String("tuesday".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "`:paid` takes (on:)")]
    fn a_payload_must_name_the_labels_its_case_declared() {
        // The one enum check a runtime can make: membership and
        // exhaustiveness are static, the compiler checker's.
        evaluate(&format!("{PURCHASE}\n:paid(wrong: 1)"));
    }

    #[test]
    #[should_panic(expected = "no enum declares a case :nope")]
    fn a_payload_carrying_case_must_belong_to_some_enum() {
        evaluate(&format!("{PURCHASE}\n:nope(on: 1)"));
    }

    #[test]
    #[should_panic(expected = "enum cases are symbols")]
    fn enum_cases_are_symbols() {
        evaluate("enum Bad\n  pending\nend");
    }

    #[test]
    fn matches_symbols_in_patterns() {
        let source = "case :paid\nin :pending then 1\nin :paid then 2\nend";
        assert_eq!(evaluate(source), Some(Value::Integer(2)));
    }

    #[test]
    fn evaluates_string_concatenation() {
        assert_eq!(
            evaluate(r#""port" + "land""#),
            Some(Value::String("portland".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "cannot apply '+' to 1 and \"one\"")]
    fn panics_on_adding_a_string_to_an_integer() {
        evaluate(r#"1 + "one""#);
    }

    #[test]
    fn evaluates_compound_assignment() {
        assert_eq!(
            evaluate("mutable value = 1\nvalue += 2\nvalue\n"),
            Some(Value::Integer(3))
        );
        assert_eq!(
            evaluate("mutable value = 10\nvalue -= 3\nvalue\n"),
            Some(Value::Integer(7))
        );
        assert_eq!(
            evaluate("mutable value = 4\nvalue *= 3\nvalue\n"),
            Some(Value::Integer(12))
        );
        assert_eq!(
            evaluate("mutable value = 9\nvalue /= 2\nvalue\n"),
            Some(Value::Integer(4))
        );
        assert_eq!(
            evaluate("mutable value = 9\nvalue %= 4\nvalue\n"),
            Some(Value::Integer(1))
        );
        assert_eq!(
            evaluate("mutable word = \"port\"\nword += \"land\"\nword\n"),
            Some(Value::String("portland".to_string()))
        );
    }

    #[test]
    fn compound_assignment_takes_a_postfix_guard() {
        assert_eq!(
            evaluate("value = 1\nvalue += 10 if false\nvalue\n"),
            Some(Value::Integer(1))
        );
    }

    #[test]
    fn hash_each_yields_key_and_value() {
        let source =
            "{\"amy\" => 3, \"bo\" => 5}.each do |name, age|\n  puts(\"#{name} is #{age}\")\nend\n";
        assert_eq!(output_of(source), "amy is 3\nbo is 5\n");
    }

    #[test]
    fn evaluates_logical_operators() {
        assert_eq!(evaluate("true && false"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("true && true"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("false || true"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("false || false"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("1 < 2 && 2 < 3"), Some(Value::Boolean(true)));
        assert_eq!(
            evaluate("false && false || true"),
            Some(Value::Boolean(true))
        );
    }

    #[test]
    fn logical_operators_short_circuit() {
        // The right side would panic (undefined method) if evaluated.
        assert_eq!(evaluate("false && nope()"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("true || nope()"), Some(Value::Boolean(true)));
    }

    #[test]
    fn evaluates_not() {
        assert_eq!(evaluate("!true"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("!(1 == 2)"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("!!true"), Some(Value::Boolean(true)));
    }

    #[test]
    #[should_panic(expected = "'&&' needs true or false, got 1")]
    fn panics_on_a_non_boolean_logical_operand() {
        evaluate("1 && true");
    }

    #[test]
    #[should_panic(expected = "cannot apply")]
    fn panics_on_not_of_an_integer() {
        evaluate("!1");
    }

    #[test]
    fn postfix_if_guards_a_statement() {
        assert_eq!(output_of("puts(1) if true"), "1\n");
        assert_eq!(output_of("puts(1) if false"), "");
        assert_eq!(
            evaluate("value = 5 if true\nvalue\n"),
            Some(Value::Integer(5))
        );
    }

    #[test]
    fn postfix_unless_negates_the_guard() {
        assert_eq!(output_of("puts(1) unless false"), "1\n");
        assert_eq!(output_of("puts(1) unless true"), "");
    }

    #[test]
    fn return_with_a_postfix_guard_is_a_guard_clause() {
        let source = "def clamp(number)\n  return 0 if number < 0\n  number\nend\n";
        assert_eq!(
            evaluate(&format!("{source}clamp(-5)\n")),
            Some(Value::Integer(0))
        );
        assert_eq!(
            evaluate(&format!("{source}clamp(3)\n")),
            Some(Value::Integer(3))
        );
    }

    #[test]
    fn break_with_a_postfix_guard() {
        let source = "mutable number = 0\nwhile true\n  number = number + 1\n  break if number == 4\nend\nnumber\n";
        assert_eq!(evaluate(source), Some(Value::Integer(4)));
    }

    #[test]
    fn unless_block_form_runs_on_false() {
        assert_eq!(
            evaluate("unless false\n  \"ran\"\nend\n"),
            Some(Value::String("ran".to_string()))
        );
        assert_eq!(
            evaluate("unless true\n  \"skipped\"\nelse\n  \"else ran\"\nend\n"),
            Some(Value::String("else ran".to_string()))
        );
    }

    #[test]
    fn return_exits_a_method_early() {
        let source = "def sign(number)\n  if number < 0\n    return \"negative\"\n  end\n  \"non-negative\"\nend\n";
        assert_eq!(
            evaluate(&format!("{source}sign(-1)\n")),
            Some(Value::String("negative".to_string()))
        );
        assert_eq!(
            evaluate(&format!("{source}sign(1)\n")),
            Some(Value::String("non-negative".to_string()))
        );
    }

    #[test]
    fn bare_return_produces_no_value() {
        let source = "def noop\n  return\n  \"unreached\"\nend\nnoop()\n";
        assert_eq!(evaluate(source), None);
    }

    #[test]
    fn return_unwinds_through_a_while_loop() {
        let source = "def find_first_multiple(of)\n  mutable number = 1\n  while true\n    if number % of == 0\n      return number\n    end\n    number = number + 1\n  end\nend\nfind_first_multiple(7)\n";
        assert_eq!(evaluate(source), Some(Value::Integer(7)));
    }

    #[test]
    fn next_skips_to_the_following_iteration() {
        let source = "mutable number = 0\nmutable total = 0\nwhile number < 5\n  number += 1\n  next if number.even?\n  total += number\nend\ntotal\n";
        assert_eq!(evaluate(source), Some(Value::Integer(9)));
    }

    #[test]
    #[should_panic(expected = "next outside of a loop")]
    fn panics_on_a_top_level_next() {
        evaluate("next");
    }

    #[test]
    fn break_exits_a_while_loop() {
        let source = "mutable number = 0\nwhile true\n  number = number + 1\n  if number == 3\n    break\n  end\nend\nnumber\n";
        assert_eq!(evaluate(source), Some(Value::Integer(3)));
    }

    #[test]
    #[should_panic(expected = "return outside of a method")]
    fn panics_on_a_top_level_return() {
        evaluate("return 1");
    }

    #[test]
    #[should_panic(expected = "break outside of a loop")]
    fn panics_on_a_top_level_break() {
        evaluate("break");
    }

    #[test]
    #[should_panic(expected = "break outside of a loop")]
    fn panics_on_a_break_in_a_method_without_a_loop() {
        evaluate("def f\n  break\nend\nf()\n");
    }

    #[test]
    fn break_stops_block_iteration() {
        let source = "mutable total = 0\n[1, 2, 3, 4].each do |number|\n  break if number == 3\n  total += number\nend\ntotal\n";
        assert_eq!(evaluate(source), Some(Value::Integer(3)));
    }

    /// ADR 0016: `{ ... }` and `do ... end` are dead-identical.
    #[test]
    fn brace_blocks_match_do_end_blocks() {
        assert_eq!(
            evaluate("[1, 2, 3].map { |number| number * 2 }"),
            evaluate("[1, 2, 3].map do |number|\n  number * 2\nend\n")
        );
    }

    #[test]
    fn brace_blocks_chain_and_nest() {
        assert_eq!(
            evaluate(r#"["a", "b"].map { |word| word.upcase }.join("-")"#),
            Some(Value::String("A-B".to_string()))
        );
        assert_eq!(
            evaluate("[[1, 2], [3]].map { |pair| pair.map { |number| number * 2 } }.length"),
            Some(Value::Integer(2))
        );
    }

    #[test]
    fn brace_blocks_hold_several_statements() {
        let source = "[1, 2].map { |number|\n  doubled = number * 2\n  doubled + 1\n}\n";
        assert_eq!(
            evaluate(source),
            Some(Value::Array(std::rc::Rc::new(vec![
                Value::Integer(3),
                Value::Integer(5)
            ])))
        );
    }

    /// A `{` in expression position is still a hash literal, not a block.
    #[test]
    fn brace_blocks_do_not_shadow_hash_literals() {
        assert_eq!(evaluate(r#"{"a" => 1}.length"#), Some(Value::Integer(1)));
    }

    /// ADR 0017: naming `it` declares the block's implicit parameter.
    #[test]
    fn it_is_the_implicit_block_parameter() {
        assert_eq!(
            evaluate(r#"["a", "b"].map { it.upcase }.join("-")"#),
            Some(Value::String("A-B".to_string()))
        );
        // Same rule in a do/end block — the forms are dead-identical.
        assert_eq!(
            evaluate("[1, 2, 3].select do\n  it.odd?\nend.length\n"),
            Some(Value::Integer(2))
        );
    }

    /// An enclosing block with named parameters puts no `it` in scope, so
    /// the inner block may claim it.
    #[test]
    fn it_nests_under_a_named_outer_block() {
        assert_eq!(
            evaluate("[[1, 2]].map { |pair| pair.map { it * 2 } }.length"),
            Some(Value::Integer(1))
        );
    }

    #[test]
    #[should_panic(expected = "use one or the other")]
    fn panics_when_it_mixes_with_declared_parameters() {
        evaluate(r#"["a"].map { |word| it.upcase }"#);
    }

    /// Nesting is shadowing, and shadows are errors.
    #[test]
    #[should_panic(expected = "already a nested block's parameter")]
    fn panics_on_nested_it() {
        evaluate("[[1]].map { it.map { it } }");
    }

    #[test]
    #[should_panic(expected = "`it` is a local here and a block parameter there")]
    fn panics_when_it_collides_with_a_local() {
        evaluate("it = 5\n[\"a\"].map { it.upcase }\n");
    }

    /// But an uncontested local named `it` is perfectly fine.
    #[test]
    fn a_local_named_it_is_allowed_when_no_block_claims_it() {
        assert_eq!(evaluate("it = 5\nit + 1\n"), Some(Value::Integer(6)));
    }

    /// ADR 0016: the one ambiguous position names every reading. With a
    /// `=>` inside, the hash reading survives, so all three are offered.
    #[test]
    #[should_panic(expected = "could be three things")]
    fn panics_on_a_brace_after_a_command_call() {
        evaluate("def render(x)\n  x\nend\ndef config\n  1\nend\nrender config { \"a\" => 1 }\n");
    }

    /// A bare `{` directly after a paren-less call's name is the same
    /// never-guess position as one after its arguments, minus the inner-call
    /// reading — so it names both rewrites rather than reporting a raw token
    /// mismatch from the statement-boundary check.
    #[test]
    #[should_panic(expected = "`{` after a paren-less call could be two things")]
    fn a_brace_after_a_call_name_names_both_readings() {
        evaluate("def expecting(value)\n  value\nend\nexpecting {\"a\" => 1}\n");
    }

    /// A shorthand key has **one** reading, not two: a label cannot start a
    /// statement, so there is no block body to read `{name: 1}` as. Saying
    /// "could be two things" here invented a reading and then offered a
    /// `expecting() { ... }` rewrite that does not parse.
    #[test]
    #[should_panic(expected = "is a hash, not a block — a block body cannot start with a label")]
    fn a_shorthand_key_after_a_call_name_is_a_hash_and_only_a_hash() {
        evaluate("def expecting(a, b)\n  a\nend\nexpecting {name: \"pdx\"}[:name], \"pdx\"\n");
    }

    /// A pair *list* is not a statement either, so it is a hash and only a
    /// hash — unlike a lone `key => value`, which is also a match assertion.
    #[test]
    #[should_panic(expected = "is a hash, not a block")]
    fn a_multi_pair_rocket_hash_after_a_call_name_is_a_hash_and_only_a_hash() {
        evaluate("def expecting(v)\n  v\nend\nexpecting {\"a\" => 1, \"b\" => 2}\n");
    }

    /// And a nested hash is unambiguously a block whose body is that hash —
    /// the first element inside the outer braces is a `{`, which cannot start
    /// a pair. Ruby 4.0.9 reads it the same way.
    #[test]
    fn a_nested_hash_after_a_call_name_is_a_block_holding_it() {
        let source = "def twice\n  puts(\"got #{yield}\")\nend\ntwice {{name: 1}}\n";
        assert_eq!(output_of(source), "got {name: 1}\n");
    }

    /// ADR 0024: one reading is not an ambiguity, so the braces are this call's
    /// block — no `=>` and no leading label rules the hash out, and with no
    /// argument in between there is no inner call to own it either.
    #[test]
    fn a_brace_block_attaches_to_a_paren_less_call() {
        let source = "def twice\n  yield\n  yield\nend\ntwice { puts(\"again\") }\n";
        assert_eq!(output_of(source), "again\nagain\n");
    }

    /// The line that drove ADR 0024. The peek reads the first pair position
    /// only, so a keyword argument in a block body is not a hash key, and
    /// `twice() { ... }` — which does not even parse — is not demanded of it.
    #[test]
    fn a_keyword_argument_in_a_block_body_is_not_a_hash() {
        let source = "def greet(name:)\n  puts(name)\nend\ndef twice\n  yield\nend\ntwice { greet name: \"pdx\" }\n";
        assert_eq!(output_of(source), "pdx\n");
    }

    /// A `|` rules the hash out the same way.
    ///
    /// Pinned by the *arity* error rather than by output, and deliberately: a
    /// parameterised block cannot run on a user-defined call yet, because
    /// `yield` takes no arguments. Reaching "block expects 1 argument(s)" is
    /// itself the proof that the `{ |item|` parsed and attached to `each_one` —
    /// before ADR 0024 this was a parse error instead.
    #[test]
    #[should_panic(expected = "block expects 1 argument, got 0")]
    fn a_brace_block_with_parameters_attaches_to_a_paren_less_call() {
        evaluate("def each_one\n  yield\nend\neach_one { |item| puts(item) }\n");
    }

    /// Parens closed the arguments, so a brace block has one owner there too —
    /// the position ADR 0016's own menu suggested as a rewrite while it did not
    /// parse.
    #[test]
    fn a_brace_block_attaches_to_a_parenthesized_call() {
        let source = "def twice\n  yield\n  yield\nend\ntwice() { puts(\"again\") }\n";
        assert_eq!(output_of(source), "again\nagain\n");
    }

    /// The hash reading survives a shorthand key after an argument too.
    ///
    /// It did not before: the peek looked only for `=>`, so ADR 0023's
    /// `{name: 1}` was reported as "a block — but whose?", dropping a genuine
    /// reading. Trimming the menu is the point; picking a winner is not.
    #[test]
    #[should_panic(expected = "could be three things")]
    fn a_shorthand_hash_keeps_its_reading_in_the_three_way_menu() {
        evaluate("def render(x)\n  x\nend\ndef config\n  1\nend\nrender config {name: 1}\n");
    }

    /// A `|` rules the hash out, so only the two block owners are offered.
    #[test]
    #[should_panic(expected = "is a block — but whose?")]
    fn panics_on_a_block_brace_after_a_command_call() {
        evaluate("def render(x)\n  x\nend\ndef config\n  1\nend\nrender config { |item| item }\n");
    }

    /// No `=>` rules the hash out too, even without block parameters.
    #[test]
    #[should_panic(expected = "is a block — but whose?")]
    fn panics_on_a_parameterless_block_brace_after_a_command_call() {
        evaluate("def render(x)\n  x\nend\ndef config\n  1\nend\nrender config { config }\n");
    }

    /// And the parens the error suggests do resolve it.
    #[test]
    fn parens_resolve_the_brace_ambiguity() {
        let source = "def render(x)\n  x\nend\nputs render({\"a\" => 1}).length\n";
        assert_eq!(evaluate(source), None);
        assert_eq!(
            evaluate(r#"["a"].map { |word| word.upcase }.join("-")"#),
            Some(Value::String("A".to_string()))
        );
    }

    #[test]
    fn a_broken_call_produces_nil() {
        assert_eq!(
            evaluate("[1, 2].each do |number|\n  break\nend\n"),
            Some(Value::Nil)
        );
    }

    #[test]
    fn next_skips_a_block_iteration() {
        let source = "mutable total = 0\n[1, 2, 3, 4].each do |number|\n  next if number.even?\n  total += number\nend\ntotal\n";
        assert_eq!(evaluate(source), Some(Value::Integer(4)));
    }

    #[test]
    fn return_unwinds_through_a_block_to_the_enclosing_method() {
        let source = "def first_even(numbers)\n  numbers.each do |number|\n    return number if number.even?\n  end\n  0 - 1\nend\n";
        assert_eq!(
            evaluate(&format!("{source}first_even([1, 3, 4, 5])\n")),
            Some(Value::Integer(4))
        );
        assert_eq!(
            evaluate(&format!("{source}first_even([1, 3])\n")),
            Some(Value::Integer(-1))
        );
    }

    #[test]
    fn break_stops_times() {
        let source = "mutable count = 0\n5.times do |index|\n  break if index == 2\n  count += 1\nend\ncount\n";
        assert_eq!(evaluate(source), Some(Value::Integer(2)));
    }

    #[test]
    fn break_stops_select() {
        let source = "[1, 2, 3].select do |number|\n  break\n  true\nend\n";
        assert_eq!(evaluate(source), Some(Value::Nil));
    }

    #[test]
    #[should_panic(expected = "return outside of a method")]
    fn panics_on_a_top_level_return_from_a_block() {
        evaluate("[1].each do |number|\n  return number\nend\n");
    }

    #[test]
    fn each_iterates_with_a_closure_over_the_enclosing_scope() {
        let source =
            "mutable total = 0\n[1, 2, 3].each do |number|\n  total = total + number\nend\ntotal\n";
        assert_eq!(evaluate(source), Some(Value::Integer(6)));
    }

    #[test]
    fn each_returns_its_receiver() {
        let source = "[1, 2].each do |number|\n  number\nend\n";
        assert_eq!(
            evaluate(source),
            Some(Value::array(vec![Value::Integer(1), Value::Integer(2)]))
        );
    }

    #[test]
    fn map_builds_a_new_array() {
        let source = "[1, 2, 3].map do |number|\n  number * number\nend\n";
        assert_eq!(
            evaluate(source),
            Some(Value::array(vec![
                Value::Integer(1),
                Value::Integer(4),
                Value::Integer(9),
            ]))
        );
    }

    #[test]
    fn each_with_index_yields_element_then_index() {
        let source =
            "%w[a b].each_with_index do |letter, index|\n  puts(\"#{index}: #{letter}\")\nend\n";
        assert_eq!(output_of(source), "0: a\n1: b\n");
    }

    #[test]
    fn sorts_integer_arrays() {
        assert_eq!(
            evaluate("[3, 1, 2].sort"),
            Some(Value::array(vec![
                Value::Integer(1),
                Value::Integer(2),
                Value::Integer(3),
            ]))
        );
    }

    #[test]
    fn slices_strings_and_arrays() {
        assert_eq!(
            evaluate("\"portland\".slice(4, 4)"),
            Some(Value::String("land".to_string()))
        );
        assert_eq!(
            evaluate("[1, 2, 3, 4].slice(1, 2)"),
            Some(Value::array(vec![Value::Integer(2), Value::Integer(3)]))
        );
        assert_eq!(
            evaluate("[1, 2].slice(1, 99)"),
            Some(Value::array(vec![Value::Integer(2)]))
        );
    }

    #[test]
    fn select_keeps_matching_elements() {
        let source = "[1, 2, 3, 4].select do |number|\n  number.even?\nend\n";
        assert_eq!(
            evaluate(source),
            Some(Value::array(vec![Value::Integer(2), Value::Integer(4)]))
        );
    }

    #[test]
    fn reject_drops_matching_elements() {
        let source = "[1, 2, 3, 4].reject do |number|\n  number.even?\nend\n";
        assert_eq!(
            evaluate(source),
            Some(Value::array(vec![Value::Integer(1), Value::Integer(3)]))
        );
    }

    #[test]
    fn reduce_folds_from_an_initial_value() {
        let source = "[1, 2, 3].reduce(10) do |sum, number|\n  sum + number\nend\n";
        assert_eq!(evaluate(source), Some(Value::Integer(16)));
        let concat = "%w[rose city].reduce(\"\") do |all, word|\n  all + word\nend\n";
        assert_eq!(
            evaluate(concat),
            Some(Value::String("rosecity".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "select's block must answer true or false")]
    fn panics_on_a_non_boolean_select_block() {
        evaluate("[1].select do |number|\n  number\nend\n");
    }

    #[test]
    fn converts_strings_to_integers() {
        assert_eq!(evaluate("\"42\".to_i"), Some(Value::Integer(42)));
        assert_eq!(evaluate("\" -7 \".to_i"), Some(Value::Integer(-7)));
    }

    #[test]
    fn to_i_answers_zero_for_garbage_as_rubys_does() {
        // ADR 0061: leading digits count, and nothing parsed is 0.
        assert_eq!(evaluate("\"pdx\".to_i"), Some(Value::Integer(0)));
        assert_eq!(evaluate("\"12abc\".to_i"), Some(Value::Integer(12)));
    }

    #[test]
    fn reads_a_real_fixture_file() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/haiku.txt");
        let source = format!("System.read_file(\"{path}\").include?(\"carpet\")");
        assert_eq!(evaluate(&source), Some(Value::Boolean(true)));
    }

    #[test]
    fn writes_then_reads_a_file() {
        let path = "/tmp/portland-seed-write-test.txt";
        let source = format!(
            "System.write_file(\"{path}\", \"teal carpet\")\nSystem.read_file(\"{path}\")\n"
        );
        assert_eq!(
            evaluate(&source),
            Some(Value::String("teal carpet".to_string()))
        );
    }

    #[test]
    fn reading_a_missing_file_answers_a_failure() {
        // ADR 0027: the first fallible operation — a failure, not a panic.
        assert_eq!(
            evaluate("System.read_file(\"no_such_file.txt\").failure?"),
            Some(Value::Boolean(true))
        );
        assert_eq!(
            evaluate("System.read_file(\"no_such_file.txt\") or \"fallback\""),
            Some(Value::String("fallback".to_string()))
        );
    }

    #[test]
    fn arguments_are_empty_by_default() {
        assert_eq!(evaluate("System.arguments.length"), Some(Value::Integer(0)));
    }

    #[test]
    #[should_panic(
        expected = "'argv' is spelled 'System.arguments' here — the floor module's first member (ADR 0068)"
    )]
    fn argv_retired_names_its_member() {
        evaluate("argv.length");
    }

    #[test]
    #[should_panic(
        expected = "'read_file' is spelled 'System.read_file' here — the floor module's second member (ADR 0068)"
    )]
    fn read_file_retired_names_its_member() {
        evaluate("read_file(\"haiku.txt\")");
    }

    #[test]
    #[should_panic(
        expected = "'write_file' is spelled 'System.write_file' here — the floor module's third member (ADR 0068)"
    )]
    fn write_file_retired_names_its_member() {
        evaluate("write_file(\"haiku.txt\", \"rose\")");
    }

    #[test]
    fn upto_and_downto_iterate_inclusively() {
        assert_eq!(
            output_of("1.upto(3) do |number|\n  puts(number)\nend\n"),
            "1\n2\n3\n"
        );
        assert_eq!(
            output_of("3.downto(1) do |number|\n  puts(number)\nend\n"),
            "3\n2\n1\n"
        );
        assert_eq!(
            output_of("1.upto(0) do |number|\n  puts(number)\nend\n"),
            ""
        );
    }

    #[test]
    fn times_counts_from_zero() {
        let source = "mutable sum = 0\n3.times do |index|\n  sum = sum + index\nend\nsum\n";
        assert_eq!(evaluate(source), Some(Value::Integer(3)));
    }

    #[test]
    fn times_block_may_ignore_its_argument() {
        let source = "mutable count = 0\n3.times do\n  count = count + 1\nend\ncount\n";
        assert_eq!(evaluate(source), Some(Value::Integer(3)));
    }

    #[test]
    fn block_parameters_are_block_local() {
        let source = "number = 100\n[1, 2].each do |number|\n  number\nend\nnumber\n";
        assert_eq!(evaluate(source), Some(Value::Integer(100)));
    }

    #[test]
    fn blocks_print_through_the_interpreter_output() {
        assert_eq!(
            output_of("[\"rose\", \"city\"].each do |word|\n  puts(word.upcase)\nend\n"),
            "ROSE\nCITY\n"
        );
    }

    #[test]
    #[should_panic(expected = "undefined block-taking method")]
    fn panics_on_an_unknown_block_method() {
        evaluate("\"pdx\".each do |character|\n  character\nend\n");
    }

    #[test]
    fn evaluates_hash_literals_and_lookup() {
        let source = "ages = {\"amy\" => 3, \"bo\" => 5}\nages[\"bo\"]\n";
        assert_eq!(evaluate(source), Some(Value::Integer(5)));
        assert_eq!(
            evaluate("{1 => \"one\"}[1]"),
            Some(Value::String("one".to_string()))
        );
    }

    #[test]
    fn duplicate_hash_keys_keep_position_and_last_value_wins() {
        assert_eq!(
            evaluate("{\"a\" => 1, \"a\" => 2}[\"a\"]"),
            Some(Value::Integer(2))
        );
    }

    #[test]
    fn calls_builtin_methods_on_hashes() {
        let hash = "{\"a\" => 1, \"b\" => 2}";
        assert_eq!(evaluate(&format!("{hash}.length")), Some(Value::Integer(2)));
        assert_eq!(evaluate("{}.empty?"), Some(Value::Boolean(true)));
        assert_eq!(
            evaluate(&format!("{hash}.key?(\"a\")")),
            Some(Value::Boolean(true))
        );
        assert_eq!(
            evaluate(&format!("{hash}.key?(\"z\")")),
            Some(Value::Boolean(false))
        );
        assert_eq!(
            evaluate(&format!("{hash}.keys")),
            Some(Value::array(vec![
                Value::String("a".to_string()),
                Value::String("b".to_string()),
            ]))
        );
        assert_eq!(
            evaluate(&format!("{hash}.values")),
            Some(Value::array(vec![Value::Integer(1), Value::Integer(2)]))
        );
    }

    #[test]
    fn puts_prints_hashes_readably() {
        assert_eq!(
            output_of("puts({\"a\" => 1, \"b\" => 2})"),
            "{\"a\" => 1, \"b\" => 2}\n"
        );
    }

    #[test]
    fn evaluates_array_literals() {
        assert_eq!(
            evaluate("[1, 2 + 3, \"pdx\"]"),
            Some(Value::array(vec![
                Value::Integer(1),
                Value::Integer(5),
                Value::String("pdx".to_string()),
            ]))
        );
        assert_eq!(evaluate("[]"), Some(Value::array(vec![])));
    }

    #[test]
    fn indexes_arrays() {
        assert_eq!(evaluate("[10, 20, 30][1]"), Some(Value::Integer(20)));
        assert_eq!(evaluate("[10, 20, 30][-1]"), Some(Value::Integer(30)));
        assert_eq!(
            evaluate("cities = [\"pdx\", \"sea\"]\ncities[0]\n"),
            Some(Value::String("pdx".to_string()))
        );
    }

    #[test]
    fn concatenates_arrays_with_plus() {
        assert_eq!(
            evaluate("[1] + [2, 3]"),
            Some(Value::array(vec![
                Value::Integer(1),
                Value::Integer(2),
                Value::Integer(3),
            ]))
        );
    }

    #[test]
    fn calls_builtin_methods_on_arrays() {
        assert_eq!(evaluate("[1, 2, 3].length"), Some(Value::Integer(3)));
        assert_eq!(evaluate("[].empty?"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("[7, 8].first"), Some(Value::Integer(7)));
        assert_eq!(evaluate("[7, 8].last"), Some(Value::Integer(8)));
        assert_eq!(
            evaluate("[\"a\", \"b\"].join(\"-\")"),
            Some(Value::String("a-b".to_string()))
        );
    }

    #[test]
    fn p_prints_inspected_values_and_returns_its_argument() {
        assert_eq!(output_of("p(\"hi\")"), "\"hi\"\n");
        assert_eq!(output_of("p([1, \"two\"])"), "[1, \"two\"]\n");
        assert_eq!(evaluate("value = p(42)\nvalue\n"), Some(Value::Integer(42)));
        assert_eq!(evaluate("p(1) + 1"), Some(Value::Integer(2)));
    }

    #[test]
    fn puts_prints_arrays_readably() {
        assert_eq!(output_of("puts([1, 2, 3])"), "[1, 2, 3]\n");
    }

    #[test]
    fn calls_stdlib_breadth_methods() {
        assert_eq!(
            evaluate(r#""pdx".chars"#),
            Some(Value::array(vec![
                Value::String("p".to_string()),
                Value::String("d".to_string()),
                Value::String("x".to_string()),
            ]))
        );
        assert_eq!(
            evaluate(r#""a,b".split(",")"#),
            Some(Value::array(vec![
                Value::String("a".to_string()),
                Value::String("b".to_string()),
            ]))
        );
        assert_eq!(
            evaluate(r#""portland".include?("land")"#),
            Some(Value::Boolean(true))
        );
        assert_eq!(
            evaluate(r#""portland".start_with?("port")"#),
            Some(Value::Boolean(true))
        );
        assert_eq!(
            evaluate(r#""portland".end_with?("port")"#),
            Some(Value::Boolean(false))
        );
        assert_eq!(evaluate("4.even?"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("4.odd?"), Some(Value::Boolean(false)));
        // Negatives pin the claim above the implementation: these use Rust's
        // truncating `%` rather than ADR 0018's floored one, which is safe
        // only because they compare against zero. Matches Ruby 4.0.9.
        assert_eq!(evaluate("(0 - 7).odd?"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("(0 - 7).even?"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("(0 - 8).even?"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("[1, 2, 3].sum"), Some(Value::Integer(6)));
        assert_eq!(evaluate("[3, 1, 2].max"), Some(Value::Integer(3)));
        assert_eq!(evaluate("[3, 1, 2].min"), Some(Value::Integer(1)));
        assert_eq!(evaluate("[1, 2].include?(2)"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("[1, 2].include?(9)"), Some(Value::Boolean(false)));
    }

    #[test]
    fn indexes_strings_by_character() {
        assert_eq!(
            evaluate(r#""pdx"[0]"#),
            Some(Value::String("p".to_string()))
        );
        assert_eq!(
            evaluate(r#""pdx"[-1]"#),
            Some(Value::String("x".to_string()))
        );
    }

    const TOKEN_STRUCT: &str = "struct Token\n  kind\n  text\nend\n";

    #[test]
    fn maybe_predicates_work_on_structs() {
        let source =
            format!("{TOKEN_STRUCT}token = Token.new(kind: \"a\", text: \"b\")\ntoken.some?");
        assert_eq!(evaluate(&source), Some(Value::Boolean(true)));
        let source =
            format!("{TOKEN_STRUCT}token = Token.new(kind: \"a\", text: \"b\")\ntoken.nil?");
        assert_eq!(evaluate(&source), Some(Value::Boolean(false)));
    }

    #[test]
    fn constructs_a_struct_and_reads_its_fields() {
        let source = format!(
            "{TOKEN_STRUCT}token = Token.new(kind: \"integer\", text: \"42\")\ntoken.kind + \" \" + token.text\n"
        );
        assert_eq!(
            evaluate(&source),
            Some(Value::String("integer 42".to_string()))
        );
    }

    #[test]
    fn struct_keyword_arguments_are_order_independent() {
        let source = format!(
            "{TOKEN_STRUCT}Token.new(text: \"42\", kind: \"integer\") == Token.new(kind: \"integer\", text: \"42\")\n"
        );
        assert_eq!(evaluate(&source), Some(Value::Boolean(true)));
    }

    #[test]
    fn structs_compare_by_value() {
        let source = format!(
            "{TOKEN_STRUCT}Token.new(kind: \"a\", text: \"b\") == Token.new(kind: \"a\", text: \"c\")\n"
        );
        assert_eq!(evaluate(&source), Some(Value::Boolean(false)));
    }

    #[test]
    fn with_builds_an_updated_copy_without_mutating() {
        let source = format!(
            "{TOKEN_STRUCT}a = Token.new(kind: \"integer\", text: \"42\")\nb = a.with(text: \"43\")\na.text + b.text\n"
        );
        assert_eq!(evaluate(&source), Some(Value::String("4243".to_string())));
    }

    #[test]
    fn structs_render_readably() {
        let source = format!("{TOKEN_STRUCT}puts(Token.new(kind: \"integer\", text: \"42\"))\n");
        assert_eq!(
            output_of(&source),
            "Token(kind: \"integer\", text: \"42\")\n"
        );
    }

    #[test]
    fn structs_interpolate_via_to_s() {
        let source =
            format!("{TOKEN_STRUCT}t = Token.new(kind: \"plus\", text: \"+\")\n\"saw #{{t}}\"\n");
        assert_eq!(
            evaluate(&source),
            Some(Value::String(
                "saw Token(kind: \"plus\", text: \"+\")".to_string()
            ))
        );
    }

    #[test]
    #[should_panic(expected = "missing field text")]
    fn panics_on_a_missing_struct_field() {
        evaluate("struct Token\n  kind\n  text\nend\nToken.new(kind: \"value\")\n");
    }

    /// ADR 0047 shape 2's runtime row: the receiver shown, its type with
    /// the article by first letter, the method in quotes.
    #[test]
    #[should_panic(expected = "Order(size: 1) is an Order, which has no method 'total'")]
    fn names_the_struct_and_the_missing_method() {
        evaluate("struct Order\n  size\nend\nOrder.new(size: 1).total\n");
    }

    /// #92: the propagation predicate answers on a struct like on any value
    /// — a struct is the commonest thing a fallible def returns.
    #[test]
    fn failure_predicate_answers_false_on_a_struct() {
        assert_eq!(
            evaluate("struct Token\n  kind\nend\nToken.new(kind: \"w\").failure?\n"),
            Some(Value::Boolean(false))
        );
    }

    #[test]
    #[should_panic(expected = "has no field speed")]
    fn panics_on_an_unknown_struct_field() {
        evaluate("struct Token\n  kind\nend\nToken.new(kind: \"value\", speed: 9)\n");
    }

    #[test]
    #[should_panic(expected = "undefined struct")]
    fn panics_on_constructing_an_undefined_struct() {
        evaluate("Nope.new(kind: 1)");
    }

    #[test]
    #[should_panic(expected = "keyword arguments, not positional")]
    fn panics_on_positional_struct_construction() {
        evaluate("struct Token\n  kind\nend\nToken.new(\"integer\")\n");
    }

    #[test]
    #[should_panic(expected = "start with a capital letter")]
    fn panics_on_a_lowercase_struct_name() {
        evaluate("struct token\n  kind\nend\n");
    }

    #[test]
    #[should_panic(expected = "has no field speed")]
    fn panics_on_with_of_an_unknown_field() {
        evaluate("struct Token\n  kind\nend\nToken.new(kind: \"value\").with(speed: 9)\n");
    }

    #[test]
    fn calls_builtin_methods_on_values() {
        assert_eq!(evaluate(r#""portland".length"#), Some(Value::Integer(8)));
        assert_eq!(
            evaluate(r#""pdx".upcase"#),
            Some(Value::String("PDX".to_string()))
        );
        assert_eq!(evaluate(r#""".empty?"#), Some(Value::Boolean(true)));
        assert_eq!(evaluate("-5.abs"), Some(Value::Integer(5)));
        assert_eq!(evaluate("(1 - 1).zero?"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("42.to_s"), Some(Value::String("42".to_string())));
    }

    #[test]
    #[should_panic(expected = "duplicate parameter name")]
    fn panics_on_duplicate_method_parameters() {
        evaluate("def f(same, same)\n  same\nend\n");
    }

    #[test]
    #[should_panic(expected = "duplicate block parameter name")]
    fn panics_on_duplicate_block_parameters() {
        evaluate("[1].each do |same, same|\n  same\nend\n");
    }

    #[test]
    fn method_chains_may_continue_on_the_next_line() {
        let source = "\"pdx\"\n  .upcase\n  .reverse\n";
        assert_eq!(evaluate(source), Some(Value::String("XDP".to_string())));
    }

    #[test]
    fn chains_method_calls() {
        assert_eq!(
            evaluate(r#""pdx".upcase.reverse"#),
            Some(Value::String("XDP".to_string()))
        );
        assert_eq!(
            evaluate(r#""portland".reverse.length + 1"#),
            Some(Value::Integer(9))
        );
    }

    #[test]
    fn method_calls_work_on_variables_and_results() {
        let source = "city = \"portland\"\ncity.upcase\n";
        assert_eq!(
            evaluate(source),
            Some(Value::String("PORTLAND".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "\"pdx\" is a String, which has no method 'shout'")]
    fn panics_on_an_undefined_value_method() {
        evaluate(r#""pdx".shout"#);
    }

    /// The table (#88) tells a missing method from a real one called with
    /// the wrong count — the arity sentence ratified 2026-09-23 — and from
    /// one given arguments it cannot take, which keeps the catch-all's words.
    #[test]
    #[should_panic(expected = "'include?' takes 1 argument, got 0")]
    fn names_the_count_a_builtin_takes() {
        evaluate(r#""pdx".include?"#);
    }

    #[test]
    #[should_panic(expected = "'first' takes 0 to 1 arguments, got 2")]
    fn names_the_range_a_builtin_takes() {
        evaluate("[1, 2].first(1, 2)");
    }

    #[test]
    #[should_panic(expected = "undefined method include? for \"pdx\" with [1]")]
    fn keeps_the_catch_all_for_arguments_a_builtin_cannot_take() {
        evaluate(r#""pdx".include?(1)"#);
    }

    #[test]
    #[should_panic(expected = "5 is an Integer, which has no method 'upcase'")]
    fn names_the_builtin_type_with_its_article() {
        evaluate("5.upcase");
    }

    #[test]
    fn interpolates_expressions_into_strings() {
        assert_eq!(
            evaluate(r#""1 + 1 = #{1 + 1}""#),
            Some(Value::String("1 + 1 = 2".to_string()))
        );
        assert_eq!(
            evaluate("name = \"world\"\n\"hello #{name}!\"\n"),
            Some(Value::String("hello world!".to_string()))
        );
        assert_eq!(
            evaluate(r##""#{1}, #{2}, and #{1 + 2}""##),
            Some(Value::String("1, 2, and 3".to_string()))
        );
        assert_eq!(
            evaluate(r##""#{"pdx".upcase} rules""##),
            Some(Value::String("PDX rules".to_string()))
        );
    }

    #[test]
    fn escaped_interpolation_stays_literal() {
        assert_eq!(
            evaluate(r#""\#{not run}""#),
            Some(Value::String("#{not run}".to_string()))
        );
    }

    #[test]
    fn interpolation_handles_nested_braces() {
        assert_eq!(
            evaluate(r#""age: #{ {"amy" => 3}["amy"] }""#),
            Some(Value::String("age: 3".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "unterminated string")]
    fn panics_on_an_unterminated_interpolation() {
        evaluate(r##""#{1 + 1""##);
    }

    #[test]
    fn evaluates_word_arrays() {
        assert_eq!(
            evaluate("%w[rose city]"),
            Some(Value::array(vec![
                Value::String("rose".to_string()),
                Value::String("city".to_string()),
            ]))
        );
        assert_eq!(evaluate("%w[]"), Some(Value::array(vec![])));
        assert_eq!(
            evaluate("%w[a b c].length + 1 % 2"),
            Some(Value::Integer(4))
        );
        // ADR 0030: Ruby's content rules, run against Ruby 4.0.9 rather than
        // remembered. Escaped brackets, backslashes, and whitespace drop the
        // backslash; balanced brackets pass through whole; any other escape
        // keeps its backslash; whitespace runs split once.
        assert_eq!(
            evaluate(r"%w[a \] b]"),
            Some(Value::array(vec![
                Value::String("a".to_string()),
                Value::String("]".to_string()),
                Value::String("b".to_string()),
            ]))
        );
        assert_eq!(
            evaluate("%w[a [b] c]"),
            Some(Value::array(vec![
                Value::String("a".to_string()),
                Value::String("[b]".to_string()),
                Value::String("c".to_string()),
            ]))
        );
        assert_eq!(
            evaluate(r"%w[a\ b c]"),
            Some(Value::array(vec![
                Value::String("a b".to_string()),
                Value::String("c".to_string()),
            ]))
        );
        assert_eq!(
            evaluate(r"%w[a\nb a\\b]"),
            Some(Value::array(vec![
                Value::String(r"a\nb".to_string()),
                Value::String(r"a\b".to_string()),
            ]))
        );
        assert_eq!(
            evaluate("%w[a  b\tc\nd]"),
            Some(Value::array(vec![
                Value::String("a".to_string()),
                Value::String("b".to_string()),
                Value::String("c".to_string()),
                Value::String("d".to_string()),
            ]))
        );
    }

    // — type functions and definable new (ADR 0031) —

    #[test]
    fn type_functions_dispatch_on_the_struct_name() {
        assert_eq!(
            evaluate(
                "struct Token\n  kind\n  text\n\n  def self.of(raw)\n    Token.new(kind: \"word\", text: raw)\n  end\nend\nToken.of(\"rose\").text"
            ),
            Some(Value::String("rose".to_string()))
        );
    }

    #[test]
    fn type_function_bare_names_resolve_from_the_struct() {
        assert_eq!(
            evaluate(
                "struct Token\n  kind\n\n  def self.fallback\n    \"word\"\n  end\n\n  def self.of\n    Token.new(kind: fallback)\n  end\nend\nToken.of.kind"
            ),
            Some(Value::String("word".to_string()))
        );
    }

    #[test]
    fn a_defined_new_replaces_the_raw_constructor() {
        assert_eq!(
            evaluate(
                "struct Token\n  kind\n  text\n\n  def self.new(raw)\n    fields(kind: \"word\", text: raw)\n  end\nend\nToken.new(\"rose\").text"
            ),
            Some(Value::String("rose".to_string()))
        );
    }

    #[test]
    fn a_defined_new_answers_a_failure() {
        assert_eq!(
            output_of(
                "struct Token\n  kind\n\n  def self.new(raw)\n    return failure(\"a token needs text\") if raw.empty?\n    fields(kind: raw)\n  end\nend\np Token.new(\"\")\ntoken = Token.new(\"\") or Token.new(\"word\")\nputs token.kind\n"
            ),
            "failure(\"a token needs text\")\nword\n"
        );
    }

    #[test]
    fn a_plain_struct_keeps_the_raw_new() {
        assert_eq!(
            evaluate("struct Point\n  x\nend\nPoint.new(x: 41).x + 1"),
            Some(Value::Integer(42))
        );
    }

    #[test]
    fn module_def_self_is_a_plain_def() {
        assert_eq!(
            evaluate(
                "module Statistics\n  def self.mean(values)\n    values.sum / values.length\n  end\nend\nStatistics.mean([2, 4, 6])"
            ),
            Some(Value::Integer(4))
        );
    }

    #[test]
    #[should_panic(expected = "is the raw constructor — it only exists inside def self.new")]
    fn fields_outside_a_defined_new_refuses() {
        evaluate("fields(x: 1)");
    }

    #[test]
    #[should_panic(expected = "is the raw constructor — it only exists inside def self.new")]
    fn fields_does_not_leak_into_called_functions() {
        evaluate(
            "def helper\n  fields(kind: \"word\")\nend\nstruct Token\n  kind\n\n  def self.new(raw)\n    helper\n  end\nend\nToken.new(\"rose\")",
        );
    }

    #[test]
    #[should_panic(
        expected = "fields is the raw constructor inside def self.new — rename the fields function"
    )]
    fn a_program_fields_function_collides_inside_a_defined_new() {
        evaluate(
            "def fields\n  1\nend\nstruct Token\n  kind\n\n  def self.new(raw)\n    fields(kind: raw)\n  end\nend\nToken.new(\"rose\")",
        );
    }

    #[test]
    #[should_panic(expected = "fields takes keyword arguments, not positional ones")]
    fn fields_refuses_positional_arguments() {
        evaluate(
            "struct Token\n  kind\n\n  def self.new(raw)\n    fields(raw)\n  end\nend\nToken.new(\"rose\")",
        );
    }

    #[test]
    fn repeats_strings_and_arrays_with_star() {
        assert_eq!(
            evaluate("\"ab\" * 3"),
            Some(Value::String("ababab".to_string()))
        );
        assert_eq!(
            evaluate("[0] * 3"),
            Some(Value::array(vec![
                Value::Integer(0),
                Value::Integer(0),
                Value::Integer(0),
            ]))
        );
    }

    #[test]
    #[should_panic(expected = "negative argument")]
    fn panics_on_repeating_a_string_a_negative_number_of_times() {
        evaluate("\"ab\" * -1");
    }

    #[test]
    fn single_quoted_strings_are_literal() {
        assert_eq!(
            evaluate(r##"'no #{interpolation} or \n escapes'"##),
            Some(Value::String(
                "no #{interpolation} or \\n escapes".to_string()
            ))
        );
        assert_eq!(
            evaluate(r"'it\'s escaped, and so is \\'"),
            Some(Value::String("it's escaped, and so is \\".to_string()))
        );
    }

    #[test]
    fn decodes_string_escapes() {
        assert_eq!(
            evaluate(r#""line1\nline2""#),
            Some(Value::String("line1\nline2".to_string()))
        );
        assert_eq!(
            evaluate(r#""say \"hi\"\t\\ done""#),
            Some(Value::String("say \"hi\"\t\\ done".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "unknown escape sequence")]
    fn panics_on_an_unknown_escape() {
        evaluate(r#""\q""#);
    }

    #[test]
    fn evaluates_unary_minus() {
        assert_eq!(evaluate("-5"), Some(Value::Integer(-5)));
        assert_eq!(evaluate("-(1 + 2)"), Some(Value::Integer(-3)));
        assert_eq!(evaluate("10 + -5"), Some(Value::Integer(5)));
        assert_eq!(evaluate("--5"), Some(Value::Integer(5)));
        assert_eq!(evaluate("-2 * 3"), Some(Value::Integer(-6)));
    }

    #[test]
    #[should_panic(expected = "cannot apply '-' to \"pdx\"")]
    fn panics_on_negating_a_string() {
        evaluate(r#"-"pdx""#);
    }

    #[test]
    fn evaluates_boolean_literals() {
        assert_eq!(evaluate("true"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("false"), Some(Value::Boolean(false)));
    }

    #[test]
    fn evaluates_integer_comparisons() {
        assert_eq!(evaluate("1 < 2"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("1 >= 2"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("1 + 1 == 2"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("3 * 3 <= 8"), Some(Value::Boolean(false)));
    }

    #[test]
    fn evaluates_equality_across_types() {
        assert_eq!(evaluate(r#""pdx" == "pdx""#), Some(Value::Boolean(true)));
        assert_eq!(evaluate(r#"1 == "1""#), Some(Value::Boolean(false)));
        assert_eq!(evaluate(r#"1 != "1""#), Some(Value::Boolean(true)));
    }

    /// Strings order by canonical text (ADR 0054); a string and a number
    /// still do not.
    #[test]
    fn orders_strings_by_canonical_text() {
        assert_eq!(evaluate(r#""a" < "b""#), Some(Value::Boolean(true)));
        assert_eq!(evaluate(r#""b" <=> "a""#), Some(Value::Integer(1)));
        // A decomposed é equals the composed one, so neither is first.
        assert_eq!(
            evaluate("\"e\u{301}\" <=> \"\u{e9}\""),
            Some(Value::Integer(0))
        );
    }

    /// Upstream `core/float/comparison_spec.rb`: the two zeros are equal
    /// under `<=>`, as they are under `==`.
    #[test]
    fn negative_zero_orders_equal_to_zero() {
        assert_eq!(evaluate("-0.0 <=> 0.0"), Some(Value::Integer(0)));
        assert_eq!(evaluate("-0.0 <=> 0"), Some(Value::Integer(0)));
        assert_eq!(evaluate("0.0 <=> 0"), Some(Value::Integer(0)));
    }

    /// Ruby's `<=>` answers nil when a side is NaN; Portland has no nil
    /// there, so it refuses, as for any pair it cannot order.
    #[test]
    #[should_panic(expected = "cannot apply '<=>' to NaN and 1.0")]
    fn panics_on_ordering_nan() {
        evaluate("(0.0 / 0.0) <=> 1.0");
    }

    /// Upstream `core/comparable/clamp_spec.rb`: bounds given backwards
    /// refuse rather than answer one of them.
    #[test]
    #[should_panic(expected = "'clamp' takes the low bound first, got 9 then 1")]
    fn panics_on_clamp_bounds_given_backwards() {
        evaluate("5.clamp(9, 1)");
    }

    #[test]
    #[should_panic(expected = "cannot apply '<' to \"a\" and 1")]
    fn panics_on_ordering_a_string_against_a_number() {
        evaluate(r#""a" < 1"#);
    }

    #[test]
    fn evaluates_case_with_aligned_thens() {
        let source = "def size(number)\n  case number\n  when 0 then \"none\"\n  when 1, 2 then \"few\"\n  else\n    \"many\"\n  end\nend\n";
        assert_eq!(
            evaluate(&format!("{source}size(0)\n")),
            Some(Value::String("none".to_string()))
        );
        assert_eq!(
            evaluate(&format!("{source}size(2)\n")),
            Some(Value::String("few".to_string()))
        );
        assert_eq!(
            evaluate(&format!("{source}size(9)\n")),
            Some(Value::String("many".to_string()))
        );
    }

    #[test]
    fn evaluates_case_with_multiline_branches() {
        let source =
            "label = case \"b\"\nwhen \"a\"\n  \"first\"\nwhen \"b\"\n  \"second\"\nend\nlabel\n";
        assert_eq!(evaluate(source), Some(Value::String("second".to_string())));
    }

    #[test]
    fn case_without_a_match_or_else_produces_nothing() {
        assert_eq!(evaluate("case 9\nwhen 1 then 100\nend\n"), None);
    }

    #[test]
    #[should_panic(expected = "case needs at least one when")]
    fn panics_on_a_case_without_when() {
        evaluate("case 1\nelse\n  2\nend\n");
    }

    #[test]
    fn evaluates_the_then_branch() {
        let source = "if 1 < 2\n  \"yes\"\nelse\n  \"no\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("yes".to_string())));
    }

    #[test]
    fn evaluates_the_else_branch() {
        let source = "if 1 > 2\n  \"yes\"\nelse\n  \"no\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("no".to_string())));
    }

    #[test]
    fn if_without_else_produces_nil_when_false() {
        assert_eq!(evaluate("if false\n  1\nend\n"), Some(Value::Nil));
    }

    #[test]
    fn if_is_an_expression() {
        let source = "label = if 2 > 1\n  \"big\"\nelse\n  \"small\"\nend\nlabel\n";
        assert_eq!(evaluate(source), Some(Value::String("big".to_string())));
    }

    #[test]
    fn evaluates_elsif_chains() {
        let source = "def describe(number)\n  if number < 0\n    \"negative\"\n  elsif number == 0\n    \"zero\"\n  elsif number < 10\n    \"small\"\n  else\n    \"big\"\n  end\nend\n";
        assert_eq!(
            evaluate(&format!("{source}describe(-1)\n")),
            Some(Value::String("negative".to_string()))
        );
        assert_eq!(
            evaluate(&format!("{source}describe(0)\n")),
            Some(Value::String("zero".to_string()))
        );
        assert_eq!(
            evaluate(&format!("{source}describe(7)\n")),
            Some(Value::String("small".to_string()))
        );
        assert_eq!(
            evaluate(&format!("{source}describe(42)\n")),
            Some(Value::String("big".to_string()))
        );
    }

    #[test]
    fn if_works_inside_methods() {
        let source = "def sign(number)\n  if number < 0\n    \"negative\"\n  else\n    \"non-negative\"\n  end\nend\nsign(0 - 5)\n";
        assert_eq!(
            evaluate(source),
            Some(Value::String("negative".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "'if' condition must be true or false, got 1")]
    fn panics_on_a_non_boolean_condition() {
        evaluate("if 1\n  2\nend\n");
    }

    /// ADR 0047 §6: the offending value is shown by inspect, cut past forty
    /// characters with the ellipsis inside the string's own quotes.
    #[test]
    #[should_panic(
        expected = "'if' condition must be true or false, got \"Lorem ipsum dolor sit amet, consectetu…\""
    )]
    fn shows_a_long_condition_value_truncated_inside_its_quotes() {
        evaluate("if \"Lorem ipsum dolor sit amet, consectetur adipiscing elit\"\n  2\nend\n");
    }

    #[test]
    fn while_loops_until_the_condition_is_false() {
        let source =
            "mutable number = 3\nwhile number > 0\n  puts(number)\n  number = number - 1\nend\n";
        assert_eq!(output_of(source), "3\n2\n1\n");
    }

    #[test]
    fn while_computes_a_factorial() {
        let source = "def factorial(mutable number)\n  mutable result = 1\n  while number > 1\n    result = result * number\n    number = number - 1\n  end\n  result\nend\nfactorial(10)\n";
        assert_eq!(evaluate(source), Some(Value::Integer(3_628_800)));
    }

    #[test]
    fn while_with_a_false_condition_never_runs() {
        assert_eq!(output_of("while false\n  puts(1)\nend\n"), "");
    }

    #[test]
    #[should_panic(expected = "'while' condition must be true or false, got 1")]
    fn panics_on_a_non_boolean_while_condition() {
        evaluate("while 1\n  2\nend\n");
    }

    #[test]
    fn evaluates_subtraction_left_to_right() {
        assert_eq!(evaluate("10 - 2 - 3"), Some(Value::Integer(5)));
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        assert_eq!(evaluate("2 + 3 * 4"), Some(Value::Integer(14)));
        assert_eq!(evaluate("(2 + 3) * 4"), Some(Value::Integer(20)));
    }

    #[test]
    fn evaluates_division() {
        assert_eq!(evaluate("42 / 6"), Some(Value::Integer(7)));
        assert_eq!(evaluate("7 / 2"), Some(Value::Integer(3)));
    }

    /// ADR 0021: `module` namespaces; `::` names, `.` invokes.
    #[test]
    fn modules_namespace_their_contents() {
        let source = "module Statistics\n  LIMIT = 10\n\n  struct Summary\n    mean\n  end\n\n  def mean(values)\n    values.sum / values.length\n  end\nend\nStatistics.mean([1, 2, 3]) + Statistics::LIMIT + Statistics::Summary.new(mean: 5).mean\n";
        assert_eq!(evaluate(source), Some(Value::Integer(17)));
    }

    /// The two declaration spellings are identical — including lexical
    /// visibility of enclosing names, which is where Ruby differs.
    #[test]
    fn both_module_forms_mean_the_same_thing() {
        let nested = "module Outer\n  LIMIT = 4\n  module Inner\n    def reach\n      LIMIT\n    end\n  end\nend\nOuter::Inner.reach\n";
        let path = "module Outer\n  LIMIT = 4\nend\nmodule Outer::Inner\n  def reach\n    LIMIT\n  end\nend\nOuter::Inner.reach\n";
        assert_eq!(evaluate(nested), Some(Value::Integer(4)));
        // Ruby raises NameError for the path form here; Portland does not.
        assert_eq!(evaluate(path), Some(Value::Integer(4)));
    }

    /// Bare names resolve outward from where a method was *written*.
    #[test]
    fn names_resolve_outward_from_their_home() {
        let source = "module Shapes\n  struct Circle\n    radius\n  end\n\n  def unit\n    Circle.new(radius: 1)\n  end\nend\nShapes.unit.radius\n";
        assert_eq!(evaluate(source), Some(Value::Integer(1)));
    }

    /// ADR 0021 §5: a type nests in a type.
    #[test]
    fn types_nest_in_types() {
        let source = "struct Invoice\n  total\n\n  struct Line\n    amount\n  end\nend\nInvoice::Line.new(amount: 9).amount\n";
        assert_eq!(evaluate(source), Some(Value::Integer(9)));
    }

    #[test]
    #[should_panic(expected = "`::` names, `.` invokes")]
    fn panics_when_a_path_is_used_to_invoke() {
        evaluate("module S\n  def mean(v)\n    1\n  end\nend\nS::mean([1])\n");
    }

    #[test]
    #[should_panic(expected = "modules don't nest inside structs")]
    fn panics_on_a_module_inside_a_struct() {
        evaluate("struct Foo\n  bar\n  module Helpers\n  end\nend\n");
    }

    #[test]
    #[should_panic(expected = "module names start with a capital letter")]
    fn panics_on_a_lowercase_module_name() {
        evaluate("module stats\nend\n");
    }

    /// ADR 0019: `..` inclusive, `...` exclusive, either end optional.
    #[test]
    fn evaluates_range_literals() {
        assert_eq!(
            evaluate("(1..5).to_s"),
            Some(Value::String("1..5".to_string()))
        );
        assert_eq!(
            evaluate("(1...5).to_s"),
            Some(Value::String("1...5".to_string()))
        );
        assert_eq!(
            evaluate("(1..).to_s"),
            Some(Value::String("1..".to_string()))
        );
        assert_eq!(
            evaluate("(..5).to_s"),
            Some(Value::String("..5".to_string()))
        );
    }

    /// A slice is always a collection, never a maybe (ADR 0019 §2). The
    /// last two rows are the deliberate divergence: Ruby answers nil.
    #[test]
    fn range_slices_are_collections_not_maybes() {
        assert_eq!(evaluate("[1, 2, 3][1..99].length"), Some(Value::Integer(2)));
        assert_eq!(evaluate("[1, 2, 3][3..].length"), Some(Value::Integer(0)));
        assert_eq!(evaluate("[1, 2, 3][2..1].length"), Some(Value::Integer(0)));
        assert_eq!(evaluate("[1, 2, 3][..1].length"), Some(Value::Integer(2)));
        assert_eq!(
            evaluate(r#""hello"[1..3]"#),
            Some(Value::String("ell".to_string()))
        );
        // Ruby: nil. Portland: empty — the start clamps like the end.
        assert_eq!(evaluate("[1, 2, 3][4..].length"), Some(Value::Integer(0)));
        assert_eq!(evaluate("[1, 2, 3][-99..].length"), Some(Value::Integer(3)));
        assert_eq!(
            evaluate(r#""hello"[9..]"#),
            Some(Value::String(String::new()))
        );
    }

    /// `(1..n).each` is the counted loop — the main reason ranges are worth
    /// having this early.
    #[test]
    fn ranges_iterate() {
        assert_eq!(evaluate("(1..4).sum"), Some(Value::Integer(10)));
        assert_eq!(evaluate("(1..3).to_a.length"), Some(Value::Integer(3)));
        assert_eq!(evaluate("(1...5).to_a.length"), Some(Value::Integer(4)));
        assert_eq!(
            evaluate("mutable total = 0\n(1..4).each { total += it }\ntotal\n"),
            Some(Value::Integer(10))
        );
    }

    /// `include?` answers without walking, so the unbounded forms can too.
    #[test]
    fn ranges_answer_membership_without_walking() {
        assert_eq!(evaluate("(1..5).include?(3)"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("(1...5).include?(5)"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("(1..).include?(999)"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("(..5).include?(-99)"), Some(Value::Boolean(true)));
    }

    /// Range patterns test membership, not equality (ADR 0019 §1) — and a
    /// beginless-through-endless chain is the shape that will one day
    /// prove exhaustive without an `else`.
    #[test]
    fn range_patterns_match_by_membership() {
        let source = "def size(number)\n  case number\n  in ..0 then \"none\"\n  in 1..9 then \"some\"\n  in 10.. then \"lots\"\n  end\nend\nsize(-5) + size(3) + size(50)\n";
        assert_eq!(
            evaluate(source),
            Some(Value::String("nonesomelots".to_string()))
        );
    }

    /// ADR 0019 §3: a range spans a newline only where one reading exists.
    #[test]
    #[should_panic(expected = "endless range at end of line")]
    fn panics_on_an_ambiguous_endless_range() {
        evaluate("span = 1..\np span\n");
    }

    /// And the unambiguous positions need no parens at all.
    #[test]
    fn endless_ranges_close_on_a_token_that_cannot_continue_them() {
        assert_eq!(evaluate("[1, 2, 3][1..].length"), Some(Value::Integer(2)));
        assert_eq!(
            evaluate("case 50\nin 10.. then \"big\"\nend\n"),
            Some(Value::String("big".to_string()))
        );
    }

    /// ADR 0018: IEEE doubles, Ruby's printing, mixed arithmetic promotes.
    /// Every expectation below was checked against Ruby 4.0.9.
    #[test]
    fn evaluates_floats() {
        assert_eq!(evaluate("2.75"), Some(Value::Float(2.75)));
        assert_eq!(evaluate("-1.5"), Some(Value::Float(-1.5)));
        assert_eq!(evaluate("1.5.to_s"), Some(Value::String("1.5".to_string())));
    }

    /// A float always shows its point, so `1.0` never renders as `1`.
    #[test]
    fn floats_keep_their_point_when_printed() {
        assert_eq!(Value::Float(1.0).inspect(), "1.0");
        assert_eq!(Value::Float(1.0).to_string(), "1.0");
        assert_eq!(Value::Float(2.75).inspect(), "2.75");
    }

    #[test]
    fn mixed_arithmetic_promotes_to_float() {
        assert_eq!(evaluate("7 / 2.0"), Some(Value::Float(3.5)));
        assert_eq!(evaluate("7.0 / 2"), Some(Value::Float(3.5)));
        assert_eq!(evaluate("2.5 + 1"), Some(Value::Float(3.5)));
        assert_eq!(evaluate("1 + 2.5"), Some(Value::Float(3.5)));
        assert_eq!(evaluate("2.5 * 2"), Some(Value::Float(5.0)));
        // Integer division still floors — only a float makes `/` real.
        assert_eq!(evaluate("7 / 2"), Some(Value::Integer(3)));
    }

    /// Float modulo takes the sign of the divisor, like the integer one.
    #[test]
    fn float_modulo_matches_ruby() {
        assert_eq!(evaluate("7.5 % 2"), Some(Value::Float(1.5)));
        assert_eq!(evaluate("-7.5 % 2"), Some(Value::Float(0.5)));
        assert_eq!(evaluate("7.5 % -2"), Some(Value::Float(-0.5)));
    }

    #[test]
    fn floats_compare_across_the_numeric_types() {
        assert_eq!(evaluate("1.0 == 1"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("1.5 < 2"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("2.5 > 3"), Some(Value::Boolean(false)));
    }

    /// The lexer only makes a float when a digit follows the dot, which is
    /// what leaves `1..5` available to ranges (ADR 0019).
    #[test]
    fn a_dot_without_a_digit_is_not_a_float() {
        assert_eq!(evaluate("1.to_s"), Some(Value::String("1".to_string())));
    }

    /// Ruby floors; Rust truncates. ADR 0018 picks Ruby, so the two
    /// mixed-sign quotients round toward negative infinity.
    #[test]
    fn division_floors_like_ruby() {
        assert_eq!(evaluate("-7 / 2"), Some(Value::Integer(-4)));
        assert_eq!(evaluate("7 / -2"), Some(Value::Integer(-4)));
        assert_eq!(evaluate("-7 / -2"), Some(Value::Integer(3)));
        assert_eq!(evaluate("-6 / 2"), Some(Value::Integer(-3)));
    }

    #[test]
    #[should_panic(expected = "divided by 0")]
    fn panics_on_dividing_by_zero() {
        evaluate("1 / 0");
    }

    #[test]
    fn evaluates_modulo() {
        assert_eq!(evaluate("10 % 3"), Some(Value::Integer(1)));
        assert_eq!(evaluate("15 % 5 == 0"), Some(Value::Boolean(true)));
    }

    /// The remainder takes the sign of the divisor (ADR 0018) — Ruby's
    /// rule, and the identity `(a / b) * b + (a % b) == a` holds.
    #[test]
    fn modulo_takes_the_sign_of_the_divisor_like_ruby() {
        assert_eq!(evaluate("-7 % 2"), Some(Value::Integer(1)));
        assert_eq!(evaluate("7 % -2"), Some(Value::Integer(-1)));
        assert_eq!(evaluate("-7 % -2"), Some(Value::Integer(-1)));
        assert_eq!(evaluate("-6 % 2"), Some(Value::Integer(0)));
    }

    #[test]
    #[should_panic(expected = "cannot apply")]
    fn panics_on_multiplying_strings() {
        evaluate(r#""ab" * "cd""#);
    }

    #[test]
    fn evaluates_an_empty_program_to_nothing() {
        assert_eq!(evaluate(""), None);
    }

    #[test]
    fn evaluates_assignment_and_variable_reference() {
        assert_eq!(
            evaluate("total = 1 + 2\ntotal + 10\n"),
            Some(Value::Integer(13))
        );
    }

    #[test]
    fn assignment_evaluates_to_its_value() {
        assert_eq!(
            evaluate("greeting = \"hi\""),
            Some(Value::String("hi".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "'nope' is not defined")]
    fn panics_on_an_undefined_variable() {
        evaluate("nope");
    }

    #[test]
    fn command_calls_work_at_statement_position() {
        assert_eq!(output_of("puts \"hello\""), "hello\n");
        assert_eq!(output_of("puts \"a\", \"b\""), "a\nb\n");
        assert_eq!(output_of("puts 1 + 2"), "3\n");
        assert_eq!(output_of("name = \"pdx\"\nputs name\n"), "pdx\n");
        assert_eq!(output_of("puts true"), "true\n");
        assert_eq!(output_of("puts %w[rose city]"), "[\"rose\", \"city\"]\n");
        assert_eq!(
            output_of("def shout(word)\n  puts(word.upcase)\nend\nshout \"pdx\"\n"),
            "PDX\n"
        );
    }

    #[test]
    fn command_calls_take_postfix_guards() {
        assert_eq!(output_of("puts \"hi\" if false"), "");
        assert_eq!(output_of("puts \"hi\" unless false"), "hi\n");
    }

    #[test]
    #[should_panic(expected = "ambiguous without parens")]
    fn panics_on_a_glued_minus_argument() {
        evaluate("puts -1");
    }

    #[test]
    #[should_panic(expected = "ambiguous without parens")]
    fn panics_on_a_spaced_bracket_argument() {
        evaluate("puts [1]");
    }

    #[test]
    #[should_panic(expected = "ambiguous without parens")]
    fn panics_on_a_spaced_paren_argument() {
        evaluate("puts (1)");
    }

    /// `describe "subject" do ... end` — the spec DSL's shape.
    ///
    /// A `do` block after a paren-less call's arguments has exactly one owner
    /// in Ruby, the outermost call, so unlike a bare `{` there is nothing to
    /// guess (ADR 0016). The block belongs to the command call.
    #[test]
    fn a_do_block_attaches_to_a_command_call() {
        let source = "def around(label)\n  puts(label)\n  yield\nend\n\naround \"subject\" do\n  puts(\"body\")\nend\n";
        assert_eq!(output_of(source), "subject\nbody\n");
    }

    /// The block is the command call's, not the last argument's — the case
    /// where Ruby's `do`/`{` rules disagree, and `do` picks the farthest.
    #[test]
    fn a_do_block_belongs_to_the_outermost_call() {
        let source = "def inner\n  \"argument\"\nend\n\ndef outer(value)\n  puts(value)\n  yield\nend\n\nouter inner do\n  puts(\"outer's block\")\nend\n";
        assert_eq!(output_of(source), "argument\nouter's block\n");
    }

    #[test]
    fn spaced_minus_stays_subtraction() {
        assert_eq!(evaluate("total = 10\ntotal - 1\n"), Some(Value::Integer(9)));
    }

    #[test]
    fn bare_zero_argument_calls_resolve_to_methods() {
        let source = "def pdx\n  \"rose city\"\nend\npdx\n";
        assert_eq!(
            evaluate(source),
            Some(Value::String("rose city".to_string()))
        );
    }

    #[test]
    fn bare_question_mark_methods_read_as_prose() {
        let source = "def ready?\n  true\nend\nputs \"go\" if ready?\n";
        assert_eq!(output_of(source), "go\n");
    }

    #[test]
    fn bare_builtins_resolve_too() {
        assert_eq!(evaluate("inspect(7).length"), Some(Value::Integer(1)));
    }

    #[test]
    fn locals_still_win_when_no_method_exists() {
        assert_eq!(
            evaluate("greeting = \"hi\"\ngreeting\n"),
            Some(Value::String("hi".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "local greet shadows method greet")]
    fn panics_when_a_local_shadows_a_method() {
        evaluate("def greet\n  1\nend\ngreet = 2\n");
    }

    #[test]
    #[should_panic(expected = "method greet shadows local greet")]
    fn panics_when_a_method_shadows_a_local() {
        evaluate("greet = 2\ndef greet\n  1\nend\n");
    }

    #[test]
    #[should_panic(expected = "parameter greet shadows method greet")]
    fn panics_when_a_parameter_shadows_a_method() {
        evaluate("def greet\n  1\nend\ndef call_it(greet)\n  greet\nend\ncall_it(5)\n");
    }

    #[test]
    #[should_panic(expected = "shadows method puts")]
    fn panics_when_a_local_shadows_a_builtin() {
        evaluate("puts = 1");
    }

    #[test]
    fn defines_and_calls_a_method() {
        let source = "def greet(name)\n  \"hello \" + name\nend\ngreet(\"world\")\n";
        assert_eq!(
            evaluate(source),
            Some(Value::String("hello world".to_string()))
        );
    }

    #[test]
    fn calls_a_method_with_no_parameters() {
        let source = "def pdx\n  \"portland\"\nend\npdx()\n";
        assert_eq!(
            evaluate(source),
            Some(Value::String("portland".to_string()))
        );
    }

    #[test]
    fn method_bodies_return_their_last_expression() {
        let source = "def compute\n  1\n  2 + 3\nend\ncompute()\n";
        assert_eq!(evaluate(source), Some(Value::Integer(5)));
    }

    #[test]
    fn methods_can_call_other_methods() {
        let source = "def inner\n  21\nend\ndef outer\n  inner() + inner()\nend\nouter()\n";
        assert_eq!(evaluate(source), Some(Value::Integer(42)));
    }

    #[test]
    #[should_panic(expected = "expects 1 argument")]
    fn panics_on_an_arity_mismatch() {
        evaluate("def greet(name)\n  name\nend\ngreet()\n");
    }

    #[test]
    fn default_parameter_values_fill_missing_arguments() {
        let source = "def greet(name = \"world\")\n  \"hello #{name}\"\nend\n";
        assert_eq!(
            evaluate(&format!("{source}greet()\n")),
            Some(Value::String("hello world".to_string()))
        );
        assert_eq!(
            evaluate(&format!("{source}greet(\"pdx\")\n")),
            Some(Value::String("hello pdx".to_string()))
        );
    }

    #[test]
    fn defaults_can_reference_earlier_parameters() {
        let source = "def pair(base, twice = base * 2)\n  [base, twice]\nend\npair(3)\n";
        assert_eq!(
            evaluate(source),
            Some(Value::array(vec![Value::Integer(3), Value::Integer(6)]))
        );
    }

    #[test]
    #[should_panic(expected = "f expects 1 to 2 arguments, got 3")]
    fn panics_when_over_the_optional_arity() {
        evaluate("def f(required, extra = 1)\n  required\nend\nf(1, 2, 3)\n");
    }

    #[test]
    #[should_panic(expected = "cannot follow a parameter with a default")]
    fn panics_on_a_required_parameter_after_a_default() {
        evaluate("def f(a = 1, b)\n  b\nend\n");
    }

    #[test]
    #[should_panic(expected = "'value' is not defined")]
    fn method_bodies_cannot_see_outer_locals() {
        evaluate("value = 1\ndef f\n  value\nend\nf()\n");
    }

    #[test]
    #[should_panic(expected = "'nope' is not defined")]
    fn panics_on_an_undefined_method() {
        evaluate("nope()");
    }

    /// Run a source and capture what it printed.
    fn output_of(source: &str) -> String {
        let program = parser::parse(source);
        let mut interpreter = Interpreter::with_output(Vec::new());
        interpreter.program(&program);
        String::from_utf8(interpreter.output).unwrap()
    }

    /// Run a source for its value, sending output to a buffer nobody reads.
    ///
    /// Output goes to a buffer rather than `std::io::stdout()` because
    /// libtest's capture only intercepts `print!` and friends: a direct stdout
    /// handle escapes it, and the tests that evaluate a *printing* program were
    /// spraying bare `42`, `1` and `value` across the suite's progress dots.
    /// `Interpreter::new()` is the stdout-backed constructor, and `main.rs` is
    /// the right place for it.
    fn evaluate(source: &str) -> Option<Value> {
        let program = parser::parse(source);
        let mut interpreter = Interpreter::with_output(Vec::new());
        interpreter.program(&program)
    }

    #[test]
    fn evaluates_a_nil_literal() {
        assert_eq!(evaluate("nil"), Some(Value::Nil));
    }

    #[test]
    fn nil_equals_only_nil() {
        assert_eq!(evaluate("nil == nil"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("nil == 1"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("1 != nil"), Some(Value::Boolean(true)));
    }

    #[test]
    fn p_renders_nil() {
        assert_eq!(output_of("p(nil)"), "nil\n");
    }

    #[test]
    #[should_panic(expected = "handle the nil case")]
    fn puts_rejects_nil() {
        evaluate("puts(nil)");
    }

    #[test]
    fn nil_predicate_answers_absence() {
        assert_eq!(evaluate("nil.nil?"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("1.nil?"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("\"rose\".nil?"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("false.nil?"), Some(Value::Boolean(false)));
    }

    #[test]
    fn some_predicate_answers_presence() {
        assert_eq!(evaluate("nil.some?"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("1.some?"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("[].some?"), Some(Value::Boolean(true)));
    }

    #[test]
    #[should_panic(expected = "nil has no method 'upcase' — handle the nil case first")]
    fn nil_refuses_ordinary_methods() {
        evaluate("nil.upcase");
    }

    #[test]
    fn or_on_nil_yields_the_right_side() {
        assert_eq!(evaluate("nil || 5"), Some(Value::Integer(5)));
        assert_eq!(
            evaluate("nil || \"teal\""),
            Some(Value::String("teal".to_string()))
        );
        assert_eq!(evaluate("nil || nil"), Some(Value::Nil));
    }

    #[test]
    fn or_on_a_present_value_yields_it_and_skips_the_right_side() {
        // Real Portland flags a never-absent left as dead code at compile
        // time; the seed's runtime can only do the unwrap-or-else half.
        assert_eq!(evaluate("3 || 5"), Some(Value::Integer(3)));
        assert_eq!(evaluate("3 || nope()"), Some(Value::Integer(3)));
    }

    #[test]
    fn or_on_booleans_stays_logical() {
        assert_eq!(evaluate("false || true"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("true || false"), Some(Value::Boolean(true)));
    }

    #[test]
    #[should_panic(expected = "'||' needs true or false, got 5")]
    fn or_on_false_needs_a_boolean_right_side() {
        evaluate("false || 5");
    }

    #[test]
    #[should_panic(expected = "'&&' needs true or false, got nil")]
    fn and_refuses_nil() {
        evaluate("nil && true");
    }

    #[test]
    fn word_operators_are_dead_identical_to_their_sigils() {
        assert_eq!(evaluate("nil or 5"), Some(Value::Integer(5)));
        assert_eq!(evaluate("3 or nope()"), Some(Value::Integer(3)));
        assert_eq!(evaluate("false and true"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("true and true"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("not true"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("not not false"), Some(Value::Boolean(false)));
    }

    #[test]
    fn word_or_has_sigil_precedence_not_rubys() {
        // Ruby parses `x = nil or 7` as `(x = nil) or 7`; Portland's or is
        // dead-identical to ||, so this is `x = (nil or 7)` (ADR 0007).
        assert_eq!(evaluate("x = nil or 7\nx"), Some(Value::Integer(7)));
    }

    #[test]
    fn or_return_guards_a_method() {
        let absent = "def bump(x)\n  value = x or return 0\n  value + 1\nend\nbump(nil)\n";
        assert_eq!(evaluate(absent), Some(Value::Integer(0)));
        let present = "def bump(x)\n  value = x or return 0\n  value + 1\nend\nbump(41)\n";
        assert_eq!(evaluate(present), Some(Value::Integer(42)));
    }

    #[test]
    fn bare_or_return_produces_no_value() {
        let source = "def check(x)\n  value = x or return\n  value\nend\ncheck(nil)\n";
        assert_eq!(evaluate(source), None);
    }

    #[test]
    fn or_break_leaves_the_loop() {
        let source =
            "mutable total = 0\nwhile true\n  total += 1\n  x = nil or break\nend\ntotal\n";
        assert_eq!(evaluate(source), Some(Value::Integer(1)));
    }

    #[test]
    #[should_panic(expected = "boom")]
    fn or_panic_asserts_with_a_message() {
        evaluate("x = nil or panic \"boom\"");
    }

    #[test]
    fn or_panic_is_skipped_when_present() {
        assert_eq!(
            evaluate("x = 5 or panic \"boom\"\nx"),
            Some(Value::Integer(5))
        );
    }

    #[test]
    #[should_panic(expected = "kaboom")]
    fn panic_builtin_works_at_statement_position() {
        evaluate("panic \"kaboom\"");
    }

    #[test]
    fn partial_operations_return_nil_instead_of_panicking() {
        assert_eq!(evaluate("[].first"), Some(Value::Nil));
        assert_eq!(evaluate("[].last"), Some(Value::Nil));
        assert_eq!(evaluate("[].min"), Some(Value::Nil));
        assert_eq!(evaluate("[].max"), Some(Value::Nil));
        assert_eq!(evaluate("[1, 2][9]"), Some(Value::Nil));
        assert_eq!(evaluate("[1, 2][-9]"), Some(Value::Nil));
        assert_eq!(evaluate("\"pdx\"[9]"), Some(Value::Nil));
        assert_eq!(evaluate("{\"a\" => 1}[\"zzz\"]"), Some(Value::Nil));
    }

    #[test]
    fn partial_operations_still_answer_when_they_can() {
        assert_eq!(evaluate("[7, 8].first"), Some(Value::Integer(7)));
        assert_eq!(evaluate("[1, 2][-1]"), Some(Value::Integer(2)));
        assert_eq!(evaluate("{\"a\" => 1}[\"a\"]"), Some(Value::Integer(1)));
    }

    #[test]
    fn lookups_compose_with_the_or_guard() {
        assert_eq!(evaluate("[].first or 42"), Some(Value::Integer(42)));
        assert_eq!(
            evaluate("theme = {\"a\" => 1}[\"theme\"] or \"teal\"\ntheme"),
            Some(Value::String("teal".to_string()))
        );
    }

    #[test]
    fn safe_navigation_passes_nil_through() {
        assert_eq!(evaluate("nil&.upcase"), Some(Value::Nil));
        // The arguments never evaluate when the receiver is absent.
        assert_eq!(evaluate("nil&.include?(nope())"), Some(Value::Nil));
    }

    #[test]
    fn safe_navigation_calls_through_on_a_present_receiver() {
        assert_eq!(
            evaluate("\"pdx\"&.upcase"),
            Some(Value::String("PDX".to_string()))
        );
    }

    #[test]
    fn safe_navigation_chains_into_the_or_guard() {
        let source = "name = {\"a\" => \"pdx\"}[\"b\"]&.upcase or \"ROSE\"\nname";
        assert_eq!(evaluate(source), Some(Value::String("ROSE".to_string())));
    }

    #[test]
    fn some_is_identity_on_plain_present_values() {
        // Never ceremonial (ADR 0005): wrapping a plain value is a no-op.
        assert_eq!(evaluate("some(5)"), Some(Value::Integer(5)));
        assert_eq!(
            evaluate("some(\"pdx\")"),
            Some(Value::String("pdx".to_string()))
        );
    }

    #[test]
    fn some_wraps_only_where_nesting_is_load_bearing() {
        assert_eq!(
            evaluate("some(nil)"),
            Some(Value::Some(Box::new(Value::Nil)))
        );
        assert_eq!(
            evaluate("some(some(nil))"),
            Some(Value::Some(Box::new(Value::Some(Box::new(Value::Nil)))))
        );
    }

    #[test]
    fn first_distinguishes_empty_from_containing_nil() {
        // Exhibit A come home: [].first found nothing; [nil].first found
        // an absent value. The wrapper keeps them apart (ADR 0005).
        assert_eq!(evaluate("[].first"), Some(Value::Nil));
        assert_eq!(
            evaluate("[nil].first"),
            Some(Value::Some(Box::new(Value::Nil)))
        );
    }

    #[test]
    fn hash_lookup_distinguishes_missing_key_from_stored_nil() {
        assert_eq!(evaluate("{\"a\" => nil}[\"zzz\"]"), Some(Value::Nil));
        assert_eq!(
            evaluate("{\"a\" => nil}[\"a\"]"),
            Some(Value::Some(Box::new(Value::Nil)))
        );
    }

    #[test]
    fn or_unwraps_one_layer_preserving_fetch_semantics() {
        // A stored nil is present: the or-guard hands over the inner nil,
        // not the default (ADR 0010's fetch table).
        assert_eq!(
            evaluate("{\"a\" => nil}[\"a\"] or \"default\""),
            Some(Value::Nil)
        );
        assert_eq!(
            evaluate("{\"a\" => nil}[\"zzz\"] or \"default\""),
            Some(Value::String("default".to_string()))
        );
    }

    #[test]
    fn some_of_nil_is_present() {
        assert_eq!(evaluate("some(nil).nil?"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("some(nil).some?"), Some(Value::Boolean(true)));
    }

    #[test]
    fn p_renders_the_nested_case() {
        assert_eq!(output_of("p(some(nil))"), "some(nil)\n");
    }

    #[test]
    fn branchless_if_produces_nil() {
        assert_eq!(evaluate("if false\n  5\nend"), Some(Value::Nil));
        assert_eq!(evaluate("x = if false\n  5\nend\nx"), Some(Value::Nil));
        assert_eq!(evaluate("if true\n  5\nend"), Some(Value::Integer(5)));
        // An else that exists but is empty is the same absence of an answer.
        assert_eq!(evaluate("if true\nelse\n  5\nend"), Some(Value::Nil));
    }

    #[test]
    fn branchless_if_composes_with_the_or_guard() {
        assert_eq!(
            evaluate("greeting = if false\n  \"gm\"\nend\ngreeting or \"hello\""),
            Some(Value::String("hello".to_string()))
        );
    }

    #[test]
    fn while_produces_nil() {
        assert_eq!(
            evaluate("mutable n = 0\nwhile n < 3\n  n += 1\nend"),
            Some(Value::Nil)
        );
    }

    #[test]
    fn a_broken_out_call_produces_nil() {
        let source = "found = [1, 2, 3].each do |number|\n  break\nend\nfound";
        assert_eq!(evaluate(source), Some(Value::Nil));
    }

    #[test]
    fn keyword_arguments_on_methods() {
        let source = "def greet(name:, greeting: \"hi\")\n  \"#{greeting} #{name}\"\nend\ngreet(name: \"pdx\")\n";
        assert_eq!(evaluate(source), Some(Value::String("hi pdx".to_string())));
        let source = "def greet(name:, greeting: \"hi\")\n  \"#{greeting} #{name}\"\nend\ngreet(greeting: \"yo\", name: \"pdx\")\n";
        assert_eq!(evaluate(source), Some(Value::String("yo pdx".to_string())));
    }

    #[test]
    fn keyword_and_positional_parameters_mix() {
        let source =
            "def tag(word, separator: \"-\")\n  word + separator + word\nend\ntag(\"go\")\n";
        assert_eq!(evaluate(source), Some(Value::String("go-go".to_string())));
        let source = "def tag(word, separator: \"-\")\n  word + separator + word\nend\ntag(\"go\", separator: \"+\")\n";
        assert_eq!(evaluate(source), Some(Value::String("go+go".to_string())));
    }

    #[test]
    fn keyword_arguments_work_on_command_calls() {
        let source = "def shout(word:)\n  puts(word.upcase)\nend\nshout word: \"pdx\"\n";
        assert_eq!(output_of(source), "PDX\n");
    }

    #[test]
    fn keyword_defaults_may_reference_earlier_parameters() {
        let source = "def frame(word, edge: word)\n  edge + word + edge\nend\nframe(\"o\")\n";
        assert_eq!(evaluate(source), Some(Value::String("ooo".to_string())));
    }

    #[test]
    #[should_panic(expected = "missing keyword argument name")]
    fn panics_on_a_missing_required_keyword() {
        evaluate("def greet(name:)\n  name\nend\ngreet()\n");
    }

    #[test]
    #[should_panic(expected = "unknown keyword argument extra")]
    fn panics_on_an_unknown_keyword() {
        evaluate("def greet(name:)\n  name\nend\ngreet(name: \"x\", extra: 1)\n");
    }

    #[test]
    #[should_panic(expected = "expects")]
    fn keyword_parameters_do_not_take_positional_values() {
        evaluate("def greet(name:)\n  name\nend\ngreet(\"x\")\n");
    }

    #[test]
    fn case_in_matches_literals_and_nil() {
        let source = "case [].first\nin 1 then \"one\"\nin nil then \"empty\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("empty".to_string())));
        let source = "case 1\nin 1 then \"one\"\nin nil then \"empty\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("one".to_string())));
    }

    #[test]
    fn case_in_captures_bind_and_persist() {
        // A bare lowercase pattern captures, Ruby-style (ADR 0013 §3), and
        // the binding persists past the case, like Ruby's.
        let source = "case 41\nin nil then 0\nin found then found + 1\nend\nfound\n";
        assert_eq!(evaluate(source), Some(Value::Integer(41)));
        let source = "case 41\nin nil then 0\nin found then found + 1\nend\n";
        assert_eq!(evaluate(source), Some(Value::Integer(42)));
    }

    #[test]
    fn case_in_alternatives() {
        let source = "case 2\nin 1 | 2 | 3 then \"few\"\nelse\n  \"many\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("few".to_string())));
        let source = "case 9\nin 1 | 2 | 3 then \"few\"\nelse\n  \"many\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("many".to_string())));
    }

    #[test]
    #[should_panic(expected = "no pattern matched")]
    fn case_in_without_a_match_panics() {
        // The runtime preview of compile-checked exhaustiveness (ADR 0013 §1).
        evaluate("case 9\nin 1 then \"one\"\nend\n");
    }

    #[test]
    #[should_panic(expected = "shadows method")]
    fn case_in_captures_obey_no_shadow() {
        evaluate("def taken\n  1\nend\ncase 5\nin taken then taken\nend\n");
    }

    const NODE_STRUCTS: &str = "struct ReturnNode\n  value\nend\nstruct BreakNode\n  label\nend\n";

    #[test]
    fn case_in_struct_patterns_match_by_type() {
        let source = format!(
            "{NODE_STRUCTS}node = BreakNode.new(label: \"b\")\ncase node\nin ReturnNode then \"return\"\nin BreakNode then \"break\"\nend\n"
        );
        assert_eq!(evaluate(&source), Some(Value::String("break".to_string())));
    }

    #[test]
    fn case_in_struct_patterns_refine_by_field_value() {
        let source = format!(
            "{NODE_STRUCTS}node = ReturnNode.new(value: nil)\ncase node\nin ReturnNode(value: nil) then \"(return)\"\nin ReturnNode(value:) then value\nend\n"
        );
        assert_eq!(
            evaluate(&source),
            Some(Value::String("(return)".to_string()))
        );
    }

    #[test]
    fn case_in_struct_patterns_bind_fields_shorthand_and_named() {
        let source = format!(
            "{NODE_STRUCTS}node = ReturnNode.new(value: 5)\ncase node\nin ReturnNode(value: nil) then \"(return)\"\nin ReturnNode(value:) then value + 1\nend\n"
        );
        assert_eq!(evaluate(&source), Some(Value::Integer(6)));
        let source = format!(
            "{NODE_STRUCTS}node = ReturnNode.new(value: 5)\ncase node\nin ReturnNode(value: held) then held * 2\nend\n"
        );
        assert_eq!(evaluate(&source), Some(Value::Integer(10)));
    }

    #[test]
    #[should_panic(expected = "no pattern matched")]
    fn case_in_struct_patterns_miss_on_wrong_type() {
        let source = format!(
            "{NODE_STRUCTS}node = BreakNode.new(label: \"b\")\ncase node\nin ReturnNode then \"return\"\nend\n"
        );
        evaluate(&source);
    }

    #[test]
    #[should_panic(expected = "keyword-only")]
    fn case_in_struct_patterns_reject_positional_fields() {
        let source = format!(
            "{NODE_STRUCTS}case ReturnNode.new(value: 1)\nin ReturnNode(5) then \"no\"\nend\n"
        );
        evaluate(&source);
    }

    #[test]
    fn case_in_pin_compares_instead_of_capturing() {
        let source = "expected = 2\ncase 2\nin ^expected then \"hit\"\nelse\n  \"miss\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("hit".to_string())));
        let source = "expected = 9\ncase 2\nin ^expected then \"hit\"\nelse\n  \"miss\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("miss".to_string())));
    }

    #[test]
    fn case_in_guards_refine_matches() {
        let source = "case 50\nin score if score > 10 then \"big\"\nin score then \"small\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("big".to_string())));
        let source = "case 5\nin score if score > 10 then \"big\"\nin score then \"small\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("small".to_string())));
    }

    #[test]
    fn case_in_array_patterns_match_exactly() {
        let source =
            "case [1, 2]\nin [] then \"empty\"\nin [a, b] then a + b\nelse\n  \"other\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::Integer(3)));
        let source =
            "case []\nin [] then \"empty\"\nin [a, b] then a + b\nelse\n  \"other\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("empty".to_string())));
        let source = "case [1, 2, 3]\nin [a, b] then a + b\nelse\n  \"other\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("other".to_string())));
    }

    #[test]
    fn case_in_array_patterns_take_a_rest() {
        let source = "case [1, 2, 3]\nin [first, *rest] then first + rest.length\nend\n";
        assert_eq!(evaluate(source), Some(Value::Integer(3)));
        let source = "case [1]\nin [first, *rest] then rest\nend\n";
        assert_eq!(evaluate(source), Some(Value::array(Vec::new())));
        let source = "case [1, 2, 3]\nin [first, *] then first\nend\n";
        assert_eq!(evaluate(source), Some(Value::Integer(1)));
    }

    #[test]
    fn one_line_in_is_a_boolean_test_that_binds() {
        assert_eq!(evaluate("5 in 1 | 5"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("5 in nil"), Some(Value::Boolean(false)));
        let source = format!(
            "{NODE_STRUCTS}node = ReturnNode.new(value: 7)\nhit = node in ReturnNode(value:)\nvalue + 1\n"
        );
        assert_eq!(evaluate(&source), Some(Value::Integer(8)));
    }

    #[test]
    fn one_line_in_reads_as_a_condition() {
        let source = format!(
            "{NODE_STRUCTS}node = BreakNode.new(label: \"b\")\nif node in BreakNode\n  \"break\"\nelse\n  \"other\"\nend\n"
        );
        assert_eq!(evaluate(&source), Some(Value::String("break".to_string())));
    }

    #[test]
    fn rightward_destructuring_binds_or_panics() {
        let source = "pair = [1, 2]\npair => [a, b]\na + b\n";
        assert_eq!(evaluate(source), Some(Value::Integer(3)));
    }

    #[test]
    #[should_panic(expected = "pattern mismatch")]
    fn rightward_destructuring_panics_on_mismatch() {
        evaluate("[1] => [a, b]\n");
    }

    #[test]
    fn while_iterations_are_fresh_scopes_for_their_own_locals() {
        // `current` is a plain immutable binding, born and dying once per
        // iteration; `index` and `total` persist because they're outer.
        let source = "mutable index = 0\nmutable total = 0\nwhile index < 3\n  current = index * 10\n  total += current\n  index += 1\nend\ntotal\n";
        assert_eq!(evaluate(source), Some(Value::Integer(30)));
    }

    #[test]
    #[should_panic(expected = "'current' is not defined")]
    fn while_body_locals_die_at_loop_end() {
        evaluate("mutable index = 0\nwhile index < 2\n  current = 1\n  index += 1\nend\ncurrent\n");
    }

    #[test]
    fn mutable_declares_a_rebindable_name() {
        assert_eq!(
            evaluate("mutable count = 1\ncount = 5\ncount\n"),
            Some(Value::Integer(5))
        );
    }

    #[test]
    #[should_panic(expected = "count is immutable")]
    fn rebinding_an_immutable_name_panics() {
        evaluate("count = 1\ncount = 2\n");
    }

    #[test]
    #[should_panic(expected = "count is immutable")]
    fn compound_assignment_requires_mutable() {
        evaluate("count = 1\ncount += 1\n");
    }

    #[test]
    #[should_panic(expected = "already declared")]
    fn mutable_declares_once() {
        evaluate("mutable count = 1\nmutable count = 2\n");
    }

    #[test]
    fn blocks_rebind_outer_mutables_the_accumulator_pattern() {
        let source = "mutable total = 0\n[1, 2].each do |n|\n  total += n\nend\ntotal\n";
        assert_eq!(evaluate(source), Some(Value::Integer(3)));
    }

    #[test]
    #[should_panic(expected = "total is immutable")]
    fn blocks_may_not_rebind_outer_immutables() {
        evaluate("total = 0\n[1, 2].each do |n|\n  total += n\nend\n");
    }

    #[test]
    #[should_panic(expected = "'scratch' is not defined")]
    fn fresh_block_locals_die_at_end() {
        evaluate("[1].each do |n|\n  scratch = n\nend\nscratch\n");
    }

    #[test]
    #[should_panic(expected = "number is immutable")]
    fn parameters_are_immutable_unless_marked() {
        evaluate("def bump(number)\n  number += 1\nend\nbump(1)\n");
    }

    #[test]
    fn mutable_parameters_may_rebind() {
        let source = "def bump(mutable number)\n  number += 1\n  number\nend\nbump(41)\n";
        assert_eq!(evaluate(source), Some(Value::Integer(42)));
    }

    #[test]
    #[should_panic(expected = "found is immutable")]
    fn captures_may_not_silently_rebind_immutables() {
        evaluate("found = 1\ncase 9\nin found then found\nend\n");
    }

    #[test]
    fn append_rebinds_strings_and_arrays() {
        assert_eq!(
            evaluate("mutable line = \"port\"\nline << \"land\"\nline\n"),
            Some(Value::String("portland".to_string()))
        );
        assert_eq!(
            evaluate("mutable list = [1]\nlist << 2\nlist\n"),
            Some(Value::array(vec![Value::Integer(1), Value::Integer(2)]))
        );
    }

    #[test]
    #[should_panic(expected = "line is immutable")]
    fn append_requires_a_mutable_binding() {
        evaluate("line = \"\"\nline << \"x\"\n");
    }

    #[test]
    fn append_cannot_spook_aliases() {
        // The ADR 0015 headline: << rebinds one name; other names holding
        // the old value are untouched (Ruby's aliased mutation dies here).
        let source = "mutable a = [1]\nb = a\na << 2\nb.length\n";
        assert_eq!(evaluate(source), Some(Value::Integer(1)));
    }

    #[test]
    fn index_assignment_updates_arrays_and_hashes() {
        assert_eq!(
            evaluate("mutable items = [1, 2]\nitems[0] = 9\nitems\n"),
            Some(Value::array(vec![Value::Integer(9), Value::Integer(2)]))
        );
        assert_eq!(
            evaluate("mutable items = [1]\nitems[1] = 2\nitems\n"),
            Some(Value::array(vec![Value::Integer(1), Value::Integer(2)]))
        );
        let source =
            "mutable counts = {\"a\" => 1}\ncounts[\"b\"] = 2\ncounts[\"a\"] = 5\ncounts[\"a\"]\n";
        assert_eq!(evaluate(source), Some(Value::Integer(5)));
    }

    #[test]
    #[should_panic(expected = "counts is immutable")]
    fn index_assignment_requires_a_mutable_binding() {
        evaluate("counts = {\"a\" => 1}\ncounts[\"a\"] = 2\n");
    }

    #[test]
    #[should_panic(expected = "out of range for assignment")]
    fn index_assignment_stays_in_bounds() {
        evaluate("mutable items = [1]\nitems[5] = 9\n");
    }

    const METHODED_TOKEN: &str = "struct Token\n  kind\n  text\n\n  def integer?\n    kind == \"integer\"\n  end\n\n  def describe\n    \"#{kind}: #{text}\"\n  end\n\n  def loud\n    describe.upcase\n  end\n\n  def mirror\n    self\n  end\n\n  def framed(edge: \"|\")\n    edge + text + edge\n  end\nend\n";

    #[test]
    fn struct_methods_see_fields_bare() {
        let source = format!("{METHODED_TOKEN}Token.new(kind: \"integer\", text: \"42\").integer?");
        assert_eq!(evaluate(&source), Some(Value::Boolean(true)));
        let source = format!("{METHODED_TOKEN}Token.new(kind: \"plus\", text: \"+\").describe");
        assert_eq!(
            evaluate(&source),
            Some(Value::String("plus: +".to_string()))
        );
    }

    #[test]
    fn struct_methods_call_their_own_methods_bare() {
        let source = format!("{METHODED_TOKEN}Token.new(kind: \"plus\", text: \"+\").loud");
        assert_eq!(
            evaluate(&source),
            Some(Value::String("PLUS: +".to_string()))
        );
    }

    #[test]
    fn self_is_the_receiver() {
        let source = format!(
            "{METHODED_TOKEN}token = Token.new(kind: \"a\", text: \"b\")\ntoken.mirror == token"
        );
        assert_eq!(evaluate(&source), Some(Value::Boolean(true)));
    }

    #[test]
    fn struct_methods_take_keyword_arguments() {
        let source =
            format!("{METHODED_TOKEN}Token.new(kind: \"a\", text: \"x\").framed(edge: \"!\")");
        assert_eq!(evaluate(&source), Some(Value::String("!x!".to_string())));
        let source = format!("{METHODED_TOKEN}Token.new(kind: \"a\", text: \"x\").framed");
        assert_eq!(evaluate(&source), Some(Value::String("|x|".to_string())));
    }

    #[test]
    fn with_and_new_still_work_on_methoded_structs() {
        let source = format!(
            "{METHODED_TOKEN}Token.new(kind: \"integer\", text: \"42\").with(text: \"43\").describe"
        );
        assert_eq!(
            evaluate(&source),
            Some(Value::String("integer: 43".to_string()))
        );
    }

    #[test]
    #[should_panic(expected = "kind is a field")]
    fn struct_methods_may_not_collide_with_fields() {
        evaluate("struct Bad\n  kind\n\n  def kind\n    1\n  end\nend\n");
    }

    #[test]
    #[should_panic(expected = "reserved")]
    fn struct_methods_may_not_claim_reserved_names() {
        evaluate("struct Bad\n  value\n\n  def with\n    1\n  end\nend\n");
    }

    #[test]
    fn builtin_type_patterns_match_by_kind() {
        assert_eq!(evaluate("5 in Integer"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("\"x\" in Integer"), Some(Value::Boolean(false)));
        assert_eq!(evaluate("[] in Array"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("\"x\" in String"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("{} in Hash"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("true in Boolean"), Some(Value::Boolean(true)));
        assert_eq!(evaluate("[].first in String"), Some(Value::Boolean(false)));
        let source = "case 5\nin String then \"text\"\nin Integer then \"number\"\nend\n";
        assert_eq!(evaluate(source), Some(Value::String("number".to_string())));
    }

    #[test]
    #[should_panic(expected = "takes no fields")]
    fn builtin_type_patterns_take_no_fields() {
        evaluate("5 in Integer(x:)\n");
    }

    #[test]
    fn puts_prints_a_line() {
        assert_eq!(output_of("puts(\"hello portland\")"), "hello portland\n");
    }

    #[test]
    fn bare_puts_prints_a_blank_line() {
        assert_eq!(output_of("puts()"), "\n");
    }

    #[test]
    fn puts_prints_each_argument_on_its_own_line() {
        assert_eq!(output_of("puts(1, 2 + 3)"), "1\n5\n");
    }

    #[test]
    fn puts_works_inside_methods() {
        let source = "def shout(word)\n  puts(word + \"!\")\nend\nshout(\"pdx\")\n";
        assert_eq!(output_of(source), "pdx!\n");
    }

    #[test]
    #[should_panic(expected = "produced no value")]
    fn puts_produces_no_value() {
        evaluate("1 + puts(\"value\")");
    }

    // An expression read for a value it did not produce is named as the
    // program wrote it (#473), not in Rust's debug form.
    #[test]
    #[should_panic(expected = "puts produced no value")]
    fn an_element_that_produces_no_value_is_named() {
        evaluate("list = [puts(1)]");
    }

    #[test]
    #[should_panic(expected = "show produced no value")]
    fn a_bare_call_that_produces_no_value_is_named() {
        evaluate("def show = puts(1)\np([show])\n");
    }

    #[test]
    #[should_panic(expected = "go produced no value")]
    fn a_call_with_a_block_that_produces_no_value_is_named() {
        evaluate("def go = yield\np([go { puts 1 }])\n");
    }

    #[test]
    #[should_panic(expected = "upcase produced no value")]
    fn a_method_that_produces_no_value_is_named() {
        evaluate("struct Word\n  def upcase = puts(1)\nend\np([Word.new.upcase])\n");
    }
}
