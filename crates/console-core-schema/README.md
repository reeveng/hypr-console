# Console core schema

A `Schema` relates a decoded `Value` to an `Encoded` representation. Its
`Requirements` are the services a caller must supply to run conversions.
`Description` and `Error` belong to the implementation. This crate uses
`core`, `alloc` and the portable state machine runner.

| Input | Operation | Success |
| --- | --- | --- |
| Typed encoded data | `decode_effect` | Checked value |
| Typed value | `encode_effect` | Owned encoded data |
| Unknown encoded data | `decode_unknown` | Checked value |
| Unknown decoded data | `encode_unknown` | Owned encoded data |
| Unknown decoded data | `validate`, `asserts`, `is` | Borrowed value, unit, or membership |
| Two typed values | `equivalent`, `equivalent_effect` | Equality after checking both values |
| Two ordered values | `compare`, `compare_effect` | Domain order after checking both values |

The four conversion effects wait for `.run(&mut context)`. Implement
`read` and `write` for the transformation and `check` for the decoded
domain. The effect checks a read result before returning it and checks a
write argument before calling the provider. A guard never calls the provider.
The [context tests](src/tests.rs) demonstrate a dictionary service.

Pure schemas set `Requirements = ()` and automatically get `Codec` with
`decode`, `encode` and `decode_or`. Only absence selects the fallback, which
must itself pass the output check. `Choices<T>` uses an ordered table of
unique values and spellings.

```rust
use console_core_schema::{Choices, Codec, Effect, Membership, Schema, Structural, Variant};

let levels = Choices(&[
    Variant { encoded: "low", value: 1u8 },
    Variant { encoded: "high", value: 2u8 },
]);
assert_eq!(levels.decode("low"), Ok(1));
assert_eq!(levels.decode_unknown(&"high").run(&mut ()), Ok(2));
assert_eq!(levels.is(&"high"), Ok(Membership::Outside));
assert_eq!(levels.is(&2u8), Ok(Membership::Member));
assert_eq!(levels.encode(&2).as_deref(), Ok("high"));
assert_eq!(levels.arbitrary().run(&mut [0].into_iter()), Ok(1));
```

Unknown inputs use Rust's `Any`. For `Encoded = str`, supply a `String` or
a static string literal. For a borrowed string with a shorter lifetime, use
`decode_effect`. The guards check the concrete decoded type and its domain.
A different type, an invalid value and an invalid encoding are distinct errors.

## Translating between representations

Decode to the kind that owns the meaning. Two codecs with the same
`Value` can translate directly. Each side validates its own domain.
The spelling and row order in either table can change independently.

```rust
use console_core_schema::{Choices, Codec, Schema, TranslationError, Unknown, Variant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Level { Low, High }

let labels = Choices(&[
    Variant { encoded: "low", value: Level::Low },
    Variant { encoded: "high", value: Level::High },
]);
let codes = Choices(&[
    Variant { encoded: "H", value: Level::High },
    Variant { encoded: "L", value: Level::Low },
]);
assert_eq!(labels.translate("low", &codes).as_deref(), Ok("L"));
assert_eq!(codes.translate("?", &labels), Err(TranslationError::Decode(Unknown::Encoding)));
assert_eq!(codes.compare(&Level::Low, &Level::High), Ok(core::cmp::Ordering::Less));
```

For different models, pass the named one-way conversion to
`source.translate_with(input, &target, convert)`. Failures identify the
stage with `Decode`, `Convert` or `Encode`. For schemas sharing a provider,
`source.translate_effect(input, &target, convert).run(context)` runs those
steps in order. A failure skips later steps. Earlier provider reads may
already have occurred. Use `Transform` when both directions are required.

For a finite enum, derive `Words` and declare `#[schema(spoken, profile)]`
to generate `SPOKEN_SCHEMA` and `PROFILE_SCHEMA` from the same variants.
Each selected column must be unique. For a single column,
`#[schema(key)]` retains `SCHEMA` and `SCHEMA_VARIANTS`. Use the generated
accessors for allocation-free translations to static words. See the
[gamepad vocabulary](../console-input-gamepad/src/vocabulary.rs).

## TOML tables

[console-core-schema-documents](../console-core-schema-documents/src/lib.rs)
wraps a schema that encodes a map of strings or string lists. Use
`Toml { table: "timers", schema: Map(Unsigned(1..=600)) }` to read or write
a named table. The inner schema still checks every delay. Use `merge` for
a partial edit that retains unrelated TOML and checks the resulting table.
The [shortcut codecs](../console-input-bindings/src/moved.rs) use the
same assignment schema for portable data and the local TOML table.

## Comparing and selecting values

The schema owns equality and order. The defaults use Rust's `PartialEq`
and `Ord` for the decoded value. Define domain rules in `equivalence_of_valid`
and `order_of_valid` on the schema. For ordered values, the two rules should
agree on which values are equal. For example, the
[shortcut schema](../console-input-bindings/src/bound.rs) treats two ways of
ordering the same keyboard modifiers as the same chord.

Use `equivalent` and `compare` to validate inputs immediately. Their effect
variants defer validation and comparison until execution. Map the result
to the output the caller needs. A failed check skips the mapping.

Use `when_equivalent` to produce an output only when two checked values
match. Use `decode_matching_effect` when one side still needs decoding.
It checks the expected value before reading, then returns the decoded value
on a match. A valid mismatch yields `Ok(None)`. Invalid input yields an
error, so the caller can decide whether to retry.

```rust
use console_core_schema::{Effect, Integer, Schema};

let priority = Integer(0..=9);
let tasks = [(3, "save"), (5, "sync")];
let label = priority.first_by_key(&tasks, &5, |task| task.0)
    .map(|found| found.map(|task| task.1));
assert_eq!(label.run(&mut ()), Ok(Some("sync")));
let position = priority.position_by_key(&tasks, &5, |task| task.0);
assert_eq!(position.run(&mut ()), Ok(Some(1)));
```

Use `position_by_key` for the first matching zero-based position. It shares
the comparison and stopping rules of `first_by_key`. The position is owned,
so a caller can release the borrow before changing the collection.

Schema lookups check the requested key once and each candidate as it is
visited. They propagate the first validation failure. For ordinary borrowed
keys, the free functions below use `Identity` as their schema.

For a slice of values, `first_in` returns the first equivalent item. A
case-insensitive schema can therefore match a lowercase query and return
the original capitalization. The lookup stops at the first match or error.

`minimum_by_key` and `maximum_by_key` use the schema's domain order. Each
effect checks one key per row, stops at the first invalid key and returns
`None` for an empty slice. Ties keep the first minimum and last maximum.
The winning row stays borrowed. Use `map` to return just the desired field.

```rust
use console_core_schema::{Effect, Integer, Schema};

let tasks = [(3, "save"), (5, "sync"), (5, "publish")];
let priority = Integer(1..=9);
let next = priority.maximum_by_key(&tasks, |row| row.0)
    .map(|winner| winner.map(|row| row.1));
assert_eq!(next.run(&mut ()), Ok(Some("publish")));
```

For borrowed tables, choose the rule for duplicates at the call site.
`first_by_key` takes the earliest row. `unique_by_key` returns absence
for either zero or multiple matches. Both operate on unsorted slices
without allocation. `select_first` accepts a row effect returning
`Selection::Take(value)` or `Selection::Skip`. Failure ends the search.

```rust
use console_core_schema::{Effect, first_by_key, unique_by_key};

let rows = [("x", 1), ("y", 2), ("x", 3)];
assert_eq!(first_by_key(&rows, "x", |row| row.0).run(&mut ()), Ok(rows.first()));
assert_eq!(unique_by_key(&rows, "x", |row| row.0).run(&mut ()), Ok(None));
```

## Deriving tools

Implement `Structural` for a pure text codec to expose a finite choice,
a bounded integer or a sparse record of these fields. A record supplies a
function that renders ordered assignments in its own file format. The same
description drives both exports. Use `let Ok(shape) = levels.shape()`, then
`shape.json_schema()` or `shape.standard_schema_v1()`. Override `pretty` for display
labels. See the [desktop implementation](../console-device-preferences/src/input/structure.rs).

`arbitrary` accepts an iterator of `u32` words and decodes the resulting
sample through the schema. Each field consumes one word in declaration
order. Mapping by remainder is deterministic and can introduce sampling
bias. It gives tests a replayable input and makes no distribution guarantee.
The [ordered traversal](src/traversal.rs) runs a single request at a time,
retains successful replies in order and returns the first error. Migration
uses the same machine to collect legacy reads before committing a file.

Keep Kani proofs local to the fields involved in a decision. A symbolic word
can cover a scalar domain without combining it with unrelated settings.
Run `cargo kani -p console-core-schema -p console-device-preferences --lib` to check
integer generation and pointer precedence.

## Composing schemas

Definitions are ordinary values. A tuple struct wraps one schema, a named
struct groups related options, and a function can return a schema selected
from earlier data. No setup order or mutable registry is required.

```rust
use console_core_schema::{Codec, Dependent, Integer, Optional, Sentinel, Unsigned};

let delay = Optional(Sentinel { schema: Unsigned(1..=3600), none: "never" });
assert_eq!(delay.decode(&None), Ok(None));
assert_eq!(delay.decode(&Some("never".into())), Ok(Some(None)));
assert_eq!(delay.decode(&Some("90".into())), Ok(Some(Some(90))));

let thresholds = Dependent {
    first: Integer(0..=100),
    select: |low| Ok(Integer(0..=*low)),
};
assert_eq!(thresholds.encode(&(25, 10)), Ok(("25".into(), "10".into())));
assert!(thresholds.encode(&(10, 25)).is_err());
```

| Definition | Meaning |
| --- | --- |
| `Integer(range)`, `Unsigned(range)` | Parse decimal text and check inclusive bounds |
| `Text(rule)` | Preserve a string exactly and check the same rule on reads and writes |
| `Choices(&variants)`, `Catalog { entries, key, label }` | Enumerate a finite domain or reuse an existing table with metadata |
| `Optional(schema)` | Preserve absence across both directions |
| `Sentinel { schema, none }` | Map a reserved text spelling outside the inner domain to absence |
| `WithDefault { schema, fallback }` | Decode a missing value to a checked fallback and emit explicit values |
| `Annotated { schema, metadata }` | Attach labels or other metadata without changing the representation |
| `Transform { schema, forward, backward }` | Convert between domain types and check the inverse before writing |
| `Refine { schema, rule }` | Check an additional constraint after decoding and before encoding |
| `Dependent { first, select }` | Choose the next codec from the first decoded value |
| `Union(left, right)` | Accept exactly one interpretation and reject ambiguous spellings |
| `List(schema)`, `Set(schema)` | Decode lists of strings or ordered sets, retaining the failing index |
| `Map(schema)` | Read a string-keyed table of owned encodings. For example, `Map(List(Integer(1..=3)))` accepts a vector of strings per key and reports both key and index on failure. |
| `Struct { fields, key }` | Canonicalize a sparse map using each named field's codec and retain unknown assignments |
| `Versioned { schema, version, migrate }` | Upgrade older revisions, reject future versions and encode only the current revision |
| `Snapshot::<Machine>::SCHEMA` | Adapt a serializable state machine with its existing checksum and migration policy using the `snapshots` feature |

For a fieldless enum with an existing `Words` derive, add `#[schema(key)]`
after the derive. The argument selects a column from the variants' `#[words]`
attributes. The derive emits `SCHEMA` and a fixed-size `SCHEMA_VARIANTS`
table and rejects duplicate spellings at compile time. See
[Clock](../console-device-default-applications/src/clock.rs) and
[Night Light](../console-night-light-client/src/lib.rs). Only consumers that
opt in need the schema crate.

The generic `Schema` trait supports borrowed text, bytes, maps and other
representations. JSON Schema, JavaScript and arbitrary generation use the
narrower `Structural` view. Custom rules, provider lookups and arbitrary Rust
functions need their own faithful structural description before export.
A version tag belongs to the format that already owns it. Existing untagged
preferences retain their spelling.

Use `laws::order_agreement(&schema, &left, &right)` to check a pair of values.
Swapping the inputs must reverse their ordering. Both directions must report
equivalence exactly when the order is `Equal`. The check validates each input
once and reports invalid values separately from inconsistent comparisons.

Use `laws::round_trip(&schema, &value)` to check value preservation and
`laws::idempotent(&schema, &encoded)` to check that normalization or migration
reaches a stable encoding after one pass. Each helper reports an invalid
input or a failed law. The [symbolic harnesses](src/proofs.rs) exercise
these laws with independent inputs.
