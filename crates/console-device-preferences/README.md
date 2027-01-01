# Console defaults

Edit `$XDG_CONFIG_HOME/console/defaults`, normally `~/.config/console/defaults`.
Use one assignment per line. The first occurrence of a key wins. Lines
beginning with `#` are comments.

```ini
pointer-speed=-20
pointer-acceleration=flat
consoleos-input-delay-ms=4
keyboard-layout=fr
clock=24
```

The desktop installs [factory-defaults](../../files/home/@user@/.config/console/factory-defaults)
beside that file. Change the installed baseline in the repository to tune
future installations. A deployment can replace the baseline. Settings
writes only the user's choices and preserves comments and unrelated keys.

## Desktop preferences

**Settings → General** builds the following rows from the
[desktop configuration schema](src/input.rs).

| Key | Accepted values | Effect |
| --- | --- | --- |
| `new-window-workspace` | `current` or `new` | Workspace for new Hyprland windows |
| `caps-lock` | `default` or `super` | Let the Caps Lock key act as Super |
| `pointer-speed` | Whole percent from −100 to 100 | Hyprland mouse and touchpad sensitivity |
| `pointer-acceleration` | `flat`, `adaptive`, or empty | Hyprland acceleration profile. Empty restores the device profile. |
| `consoleos-input-delay-ms` | 0, 4, 8, 12, 16 | Delay before the ConsoleOS Wayland viewer requests its first frame after a press |

For these fields, the first valid value wins in this order.

1. An assignment in `defaults`.
2. The old file named after the key in the same directory.
3. An assignment in `factory-defaults`.
4. The built-in fallback, so the session still works before installation.

## Migrating an existing installation

Session startup imports the five single-value files listed above. To run
the same migration separately, use `session-start --migrate-defaults`.
It reads the current user's Console configuration directory and appends
valid choices for missing keys in one locked, atomic update. An existing
assignment, even a malformed one, stays untouched. The migration preserves
the original files, comments, unrelated assignments and explicit choices
such as zero delay or an empty acceleration profile.

Invalid values are skipped. A busy lock, unreadable file or oversized input
defers the import without replacing the central file. Startup logs the error
and continues with the normal layered reader. The separate command returns
failure. A repeat run with no new choices performs no write. To return to
the shipped value, remove the override and move any old file for that key
aside, otherwise it can be imported again.

Clock, search engine, editors, local measurements, dictation language,
sound effects, automatic keyboard actions, keyboard layout, installed
alphabets, battery alerts, idle timers, lock method and Books appearance
share the defaults file. Their own crates define the schemas.
The [factory audit](../console-application-settings/src/factory.rs) checks
that each installed assignment belongs to one schema and round-trips.

Battery thresholds must satisfy `0 ≤ protect ≤ lower ≤ low ≤ 100`. A zero
threshold disables that configurable alert. The emergency limit stays
independent. Books and idle profiles read a single snapshot per batch.
For an idle timer, the stored word `never` disables the action. Removing
a profile-specific key restores inheritance from the general profile.

Night Light still reads and writes `warm`, keyboard shortcuts keep their
TOML file and the calculator uses its six-byte record. Their codecs preserve
those representations so upgrades need no bulk rewrite. Location choices
can use the installed zone table supplied by the caller.

For the Linux physical keyboard, the remembered layout takes precedence
over `keyboard-layout`. Leave the default empty to follow the session's XKB
layout and ultimately US. [Shortcut assignments](../console-input-configuration/README.md)
keep their own `buttons.toml` format. A physical shortcut stays in the same
position across layout changes.

## Integrating a reader

Use the [schema traits](../console-core-schema/README.md) to inspect
`DESKTOP.describe()` and each field's `describe()`. The `Codec` implementation
checks registered values in one sparse record and can serialize a profile
as canonical assignments. Use `DESKTOP.resolve(layers)` for the tolerant
layered view. Saving the serialized view would discard comments and pin
inherited values.

Use `DESKTOP.load(folder)` with a file reader for the whole desktop profile or
`DESKTOP.selected(folder, fields)` to consult only the relevant legacy files.
Use `DESKTOP.save(folder, value)` with `LocalDefaults` to persist one choice.
A first-run preview or test can supply all layers without touching the user's
files or changing process environment variables.

```rust
use console_device_preferences::input::{INPUT, Layers, ViewerDelay};

let Ok(profile) = INPUT.resolve(Layers {
    factory: "pointer-speed=35\nconsoleos-input-delay-ms=8",
    user: "pointer-speed=0",
    ..Layers::default()
});
let Ok(pointer) = profile.pointer();
assert_eq!(pointer.speed.percent(), Ok(0));
assert_eq!(profile.viewer_delay(), Ok(ViewerDelay::Eight));
```

For a first-run recommendation, use the proposed starting values as the
factory layer. Present the resolved profile to the user. Save only accepted
choices. Saving the entire preview would pin every inherited setting and
prevent future improvements to the baseline from reaching that user.

Subscribe through the existing desktop relay to
`EventGroup::Default("pointer-speed".to_owned())`, or any other individual
key. Use `EventGroup::KeyboardShortcuts` for the bindings table. Read on
connection and reread on a marker. Messages contain no setting values.
One watcher compares the shared configuration for all key subscriptions.
The shortcut watcher compares parsed assignments. The controller applies
live pointer and layout changes, and the standalone viewer retains its
idle refresh so it works outside a Console session.

## Extending the schema

The [portable OS document](../console-session-restore/README.md) captures
all fields registered in `DESKTOP`. Register other preference groups in
[`Preferences::capture`](../console-session-restore/src/session/setup/configuration.rs).
The round-trip test compares the portable assignments with every shipped
key and value. The [setup schema](src/setup.rs) checks the separate INI
layers and saved answers. Setup answers stay outside the defaults file.

Register the typed field in `DESKTOP`. Give it a stable file key, group,
label, editor, codec and safe fallback. Put its starting value in
`factory-defaults`. The General panel, search, subscriptions and old file
lookup use these definitions. Keep device-specific effects with their owner.
Keys outside the schema remain available to their existing readers. Adding
an arbitrary line to a file does not create an editable control.

Treat the key as the persistent identity. Changing a label or moving a
control between groups leaves existing files alone. For a change of key
or units, decode the old representation in the legacy layer, test precedence
when both representations exist, and save the current format on edit.

Run `cargo test -p console-device-preferences` for shipped-value validation, editor
round trips and migration tests. Run `just kani-laws console-device-preferences` for the
bounded speed and override proof. Keep proofs scoped to the values that
can affect the decision under test. For example, the three fields in `INPUT`
have 201 × 3 × 5 = 3,015 valid combinations. The speed proof varies the
three possible sources of speed independently. It needs no assumptions
about acceleration or timing. Add a joint proof when behaviour depends
on the interaction between fields.

## Inspecting and generating settings

The [structural view](src/input/structure.rs) derives ranges, choices and
titles from the same fields as the General panel. Export a JSON Schema
document or a JavaScript module from the repository root.

```sh
cargo run -p console-device-preferences --example desktop_schema -- --json-schema
cargo run -p console-device-preferences --example desktop_schema -- --module > desktop-schema.mjs
```

The module exports `jsonSchema`, `standardSchema` and `arbitrary(fc)`.
Pass the consumer's fast-check instance as `fc`. The validator accepts a
sparse JSON object. Speed is an integer. Finite choices use canonical strings
such as `"8"` for delay. Extra keys may carry string values. The exported
validator checks that logical representation and reports field paths.
The regular file reader still handles assignment syntax and inheritance.

```js
import {standardSchema} from "./desktop-schema.mjs"
const result = standardSchema["~standard"].validate({"pointer-speed": 101})
// result.issues[0].path identifies the pointer-speed field
```

In Rust, `DESKTOP.arbitrary().run(&mut words)` generates a complete typed
profile from one word per field. `DESKTOP.pretty(&profile)` displays the
present desktop fields in panel order. Import `Structural` and `Effect` from
`console_core_schema`. These operations leave the user's files alone.

## Defining preferences

A preference can be a constant or the result of a function. Use the same
definition for the UI, CLI, reader and writer.

```rust
use console_core_schema::Integer;
use console_device_preferences::Preference;

const LEVEL: Preference<Integer> = Preference {
    key: "example-level",
    schema: Integer(0..=100),
    fallback: 50,
};
```

Use `load()` and `save(&value)` for typed failures. Both return deferred
effects that take a `Store`. A write is validated as a single assignment
before the store receives it. `LocalDefaults` acknowledges writes only
after the atomic edit succeeds. Implement `Store::try_set` for stores
that can report failures. Existing infallible stores delegate to `set`.

The convenience operations `current()`, `choose(value)` and
`choose_encoded(text)` retain the existing best-effort behavior. They log
failures, returning the declared fallback on a failed read. A snapshot
can be reused with `preference.resolve(&profile)`. The relay publishes
changes from newly observed profiles, so a failed save cannot publish an
optimistic change.
