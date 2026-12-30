# Shortcut editing

The editor and the controller share one interpretation of a shortcut.
The editor decides when a change is authorized. The host supplies storage
and presents the questions that produce editor events.

## From a file to a key

1. [Shortcuts](../console-input-bindings/src/moved.rs) reads the TOML
   table. A legacy single string becomes a one-element list. An omitted job
   inherits defaults, an empty list assigns no bindings, and an empty string
   represents an explicit unbinding.
2. `Map(List(Shortcut))` checks the job table and converts each chord.
   [Shortcut](../console-input-bindings/src/bound.rs) owns chord validity,
   comparison and the projection to a physical keyboard chord. Reordering
   keyboard modifiers preserves the chord. The original spelling remains
   available to the compositor.
3. [Application registration](../console-input-configuration/src/bindings.rs)
   and [controller bindings](../console-input-controller/src/binds.rs)
   consume the same projection. Each owns its action and conflict policy.
4. Saving uses the same schemas in reverse. An invalid edit fails before
   the writer receives any bytes.

## Capturing a controller shortcut

The [prompt](src/bin/console-input-binding-prompt.rs) owns a device claim
and one [capture machine](src/capture.rs) for its lifetime. Each poll
requests one nonblocking batch from the `Controller` service. The local
provider reads a claim. A test provider replays input without a device.

The machine combines the first button press with the triggers still held
at the end of the batch. A lost device invalidates the batch and closes
the capture. The prompt drops the claim and can retry within its original
12-second timeout. Cancellation drops both the claim and its held triggers.
Only a captured binding that passes the shortcut schema can reach storage.

Default bindings and user edits use `Input::select` to preserve priority.
The editor and manifest check both use `Shortcut::available_on` to decide
whether a pad can produce a chord.

## From a decision to storage

The [Setup machine](src/update.rs) consumes program events. Its state owns
the selected path. The [card](src/card.rs) passes the state returned by the
machine into a one-shot confirmation callback.

| State and event | Next state | Storage authority |
| --- | --- | --- |
| First opening with initialization requested | Ready | Create if absent |
| Ordinary opening | Ready | None |
| Ready, restore requested | Awaiting confirmation | None |
| Awaiting confirmation, cancelled | Ready | None |
| Awaiting confirmation, confirmed | Ready | Replace the selected table once |
| Any state, stopping | Stopped | None |

The deferred `Defaults::save` effect accepts a `ShortcutStorage` provider.
The [local implementation](src/table.rs) converts the program path to a
native path. Initialization uses atomic create-if-absent. Restoration takes
the same nonblocking lock as an ordinary edit and holds it through atomic
publication. A failed reset requires a new confirmation.

An alternate host implements the two storage operations with the same
publication guarantees. The in-memory test provider exercises refusal
without opening a file. The local tests cover an existing file, concurrent
ownership of the lock and recovery after release.
