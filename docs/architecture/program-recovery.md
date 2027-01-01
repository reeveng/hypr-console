# Program recovery

**Recover unsaved work** uses one typed checkpoint service. The application
declares which values are safe to restore. The service handles timing,
encoding, replacement, retries, confirmation and retirement. The Linux
desktop uses this contract for cooperating programs.

Suppose you type a paragraph, close the lid and later find the battery
empty. On a cold start, the editor should offer the recovered draft with
the cursor where you left it. The original file should still contain the
last version you saved. If the machine wakes with the editor still running,
you should simply keep typing.

## Adding a program

Declare a recovery record with the [shared schema](../../crates/console-core-state-machine-recovery/src/schema.rs).
The name selects the application's storage area. The number versions the
field layout. A change to field order or meaning requires a new version.

```rust
use console_core_state_machine::{Decoder, Encoder, Never, ParseError, RecoveryRecord, Serializable};

#[derive(Clone, PartialEq, Eq)]
struct Draft {
  cursor: u32,
  text: String,
}

impl RecoveryRecord for Draft {
  const APPLICATION: &'static str = "editor";
  const VERSION: u8 = 1;
}

impl Serializable for Draft {
  fn encode(&self, out: &mut Encoder) -> Result<(), Never> {
    let Ok(()) = self.cursor.encode(out);
    self.text.encode(out)
  }

  fn decode(input: &mut Decoder<'_>) -> Result<Self, ParseError> {
    let cursor = u32::decode(input)?;
    let text = String::decode(input)?;
    Ok(Self { cursor, text })
  }
}
```

A [document window](../../crates/console-panel-user-interface/src/window.rs)
supplies this type as `Document::Snapshot`, its `Recovery<Draft>` handle,
its safe reopen arguments and a projection of its state. Return
`Some(Draft { ... })` for unsaved work. Return `None` only when there is
nothing to protect or a save or discard has covered it. The window samples
completed turns. An unchanged value leaves the deadline alone. On cold
start, validate the selected value before adopting it into the editor.

The [panel adapter](../../crates/console-panel-user-interface/src/window/panel.rs)
drives the same [Recovery<T>](../../crates/console-operating-system-linux/src/recovery/item.rs)
from a worker when the host owns the event loop. Applications have no
draft file paths, per-app timers, storage codecs or publication callbacks.
The [storage implementation](../../crates/console-operating-system-linux/src/recovery/draft.rs)
is private to the provider.

| Application | Recovery data and trigger |
| --- | --- |
| Notes | Protect unsaved text, caret and source identity after a failed autosave. Reopen a changed source as an untitled copy. |
| Books | Protect annotations after a failed save. Offer the draft when the same book opens. A changed base directs subsequent edits to a separate file. |
| Calculator | Restore the current entry and pending operation. Clear retires the record. No key history is stored. |
| Browser, Files, Media Viewer | Supply safe launch data to the [session writer](../../crates/console-panel-user-interface/src/window/session.rs). Confirm the current tabs, folder positions or playback bookmark before session capture. Private tabs stay out. |
| Music | The player confirms its existing queue and playback bookmark on request. |
| Downloads and file transfers | The job owner retains accepted work. Opening the panel again must never resubmit a job. |

Session launch data is scoped to the current process. Resume must capture
it to reopen those windows after a restart. Private drafts are independently
durable. Neither mechanism serializes a process or an arbitrary UI tree.

Browser and Files use the same [background session writer](../../crates/console-panel-user-interface/src/window/session/background.rs).
It accepts a revision and a projection to safe launch arguments. It keeps
one pending view while a write is in flight, ignores older callbacks and
confirms a preparation only after the requested revision or its successor
has reached session storage. A timeout leaves the writer running.

## Choosing a policy

Choose a recovery policy at the program entry point. Apply it separately
to each independently recoverable item, so one browser can have ordinary
and private tabs. Use the same rule for resident services and drivers.

| Policy | What survives | Example |
| --- | --- | --- |
| `Ephemeral` | Nothing through this protocol. Allocate no slot or timer. | A private tab, disposable workspace or device connection |
| `Reopen` | A safe reference and position | A reader's book and page |
| `Draft` | A versioned recovery copy with the base document version when one exists | An untitled note or an unsaved edit |
| `Reconcile` | A reference to work already admitted by its owner | A transfer whose publication receipt needs checking |

A note can keep its view position after its draft is retired. A job service
must still record accepted work before acknowledging admission. A periodic
checkpoint cannot close that gap. Report unadapted third-party programs as
**unknown**. A window entry alone says nothing about unsaved work.

## Where the decisions live

* **Program** marks a recoverable change at the end of a state transition.
  At capture time it produces a bounded, versioned record of selected data.
  It owns validation, migration and restoration. Exclude credentials,
  grants, handles, live children, private content and queued effects.
* **Runtime** drives one [ProgramCheckpoint](../../crates/console-program-contract/src/recovery.rs) per item in
  [console-program-contract](../../crates/console-program-contract/src/lib.rs).
  Both the [program loop](../../crates/console-program-runtime/src/execution.rs)
  and panel event loops can drive it. Time, lifecycle requests and storage
  replies are inputs. Capturing, publishing and checking receipts are
  explicit effects.
* **Session coordinator** asks registered programs to prepare and collects
  outcomes. [Resume](../../crates/console-session-restore/src/session.rs) keeps
  window placement and opaque item references. It needs no access to
  draft bytes. A restored window title or launch argument grants no access.
* **Checkpoint storage** supplies separate rights to publish, recover and
  retire an item. Use scoped local storage with conditional atomic writes.
  Supply its filesystem dependency when constructing the provider. No new
  kernel operation or privileged process is required.

## Checkpoint transitions

Track the latest edit revision and the last durable revision separately
from the [document save machine](../../crates/console-program-contract/src/save.rs).
An editor can be up to date for recovery and still show **Unsaved**.

| State and input | Next action |
| --- | --- |
| Current, first change | Mark dirty. Arm a monotonic [deadline](../../crates/console-core-state-machine-deadline/src/deadline.rs) for 30 seconds from this change. |
| Dirty, another change | Advance the revision. Keep the original deadline, even during continuous typing. |
| Dirty, deadline or prepare request | Capture the latest revision at a completed turn. Start one write with a fresh operation ID and an expected previous generation. |
| Writing or checking, more changes | Keep only the newest pending revision and the time of the first change after capture. Defer encoding until the writer is available. |
| Matching durable receipt | Advance coverage only through the captured revision. If newer edits exist, use their deadline or flush immediately for a waiting prepare request. Otherwise cancel the timer. |
| Lost reply or uncertain cancellation | Check the operation receipt before another write. A timeout alone cannot establish that the write failed. If unresolved, report the risk and hold the operation for reconciliation. |
| Definite failure | Keep the prior checkpoint and dirty state. Report the failure. Retry transient failures at most twice, after 5 and 15 seconds. Then wait for a new edit or an explicit retry. |
| Revocation or replacement | Fence the old writer at storage, stop its timer and reject stale replies. Reopening requires fresh authority and reconciliation. |

The initial deadline and retry delays are shared defaults. Thirty seconds is a target for starting
a write while running. Storage latency, a stalled program or a failed
write can leave more work exposed. A clean program does no periodic I/O.
Document windows report a failed write. A subsequent explicit checkpoint
can retry an outstanding draft. A notification with the last successful
time and a dedicated retry button remains future work.

For example, revision 8 starts writing at 30 seconds. Revision 9 arrives
at 31 seconds. Sleep preparation starts at 32 seconds. The receipt for 8
allows the writer to start 9 immediately. Only a receipt covering 9 can
satisfy that preparation request.

## Pause, sleep and hibernation

The [Linux coordinator](../../crates/console-operating-system-linux/src/recovery.rs)
dispatches a request to up to 64 registered participants in parallel.
Each request has a new identity and one shared deadline of at most three
seconds. Only status and revision numbers cross this channel. A late reply
cannot satisfy another request.

* Explicit checkpoint, logout, reboot and poweroff request a flush before
  window capture. Missing replies count as at risk. Unattended voluntary
  exits fail closed. Interactive exits can ask for confirmation.
* Sleep and hibernation use best effort. The lock screen also handles
  external sleep notifications. A missing participant cannot hold the
  machine awake indefinitely.
* A pause controller can run `console-resume prepare-pause` before it
  suspends execution. The command returns failure for missing or at-risk
  replies. It leaves the desktop layout and running processes alone.
  Its result covers the sampled revision. Later edits need another checkpoint.
* On a live wake, continue in memory. Load recovery copies only on cold
  launch. Only the [hibernation provider](../sleep-and-hibernation.md)
  can confirm that a complete execution image is durable.

## Storage and cold start

Bind each slot to an authenticated account, application and stable item ID
that survives relaunch, including for untitled drafts. Give each writer a
fresh generation. Check authority and generation at publication. Reserve
per-owner limits for slots, bytes including staging, outstanding work and
receipt retention before accepting a write. Bound each operation by a
deadline. Charge stalled cleanup to its owner until resources are released.

Publish data and receipt together after durable flush. Keep the previous
valid generation until replacement succeeds. On cold start let the program
discover its own drafts even if the desktop never recorded the new window.
Validate ownership, length, integrity and schema before decoding. Migrate
known versions. Preserve unreadable drafts for recovery and report the
problem. Reacquire access before opening a referenced document. Offer
**Review recovered draft** with the checkpoint time. If the base changed,
open a separate copy. Never replay a command, submission or payment from
saved state.

Keep a draft through repeated crashes. Retire only revisions covered by a
confirmed document save or explicitly discarded by the person. Record
retirement durably before acknowledging it, fencing older writes so they
cannot resurrect the draft. A failed cleanup must remain visible. Private
mode must never stage private data, even temporarily.

## Limits and checks

Linux uses the current account's private state directory, with 16 slots
per application and a 1 MiB maximum encoded record per slot. Each slot
has an exclusive writer lock and one staging file. The provider verifies
the record and receipt before replacement. These account permissions
do not isolate mutually untrusted processes running as the same user.
The session deadline bounds waiting for replies. A slow local flush can
still take longer in the writer.

The [scheduler tests](../../crates/console-program-contract/tests/the_checkpoints.rs)
cover continuous typing, stale completions, bounded retries and revocation.
The [provider tests](../../crates/console-operating-system-linux/src/recovery/item/tests.rs)
drive real temporary records through deadlines, preparation, restart,
incompatible versions and quota failure. The [Notes](../../crates/console-application-notes/src/bin/notes.rs)
and [Books](../../crates/console-application-books/src/bin/books.rs)
tests exercise document-specific recovery and conflict handling.
