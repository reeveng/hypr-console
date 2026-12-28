# Composing state machines

A status bar, a search box and a display setting all need to decide when to
start work, what to keep while busy and which result still counts. Those
decisions have different lifetimes. Give each one a field in the parent and
send it only the requests it needs.

Before migration the survey counted 94 `SingleEffectMachine` and 50 `Machine` implementations
across 78 other crates. This is a snapshot of single-line declarations in
`crates/*/src`, including inline tests. The table groups recurring decisions
by what each owner must remember between requests.

| Decision | Owner | State retained |
| --- | --- | --- |
| Did this observation change? | [`Distinct`](src/distinct.rs) | One key or an unknown baseline |
| Which changes can share a wakeup? | [`Batch`](src/batch.rs) | One merged value until flush |
| Can we ignore this request while busy? | [`SingleFlight`](src/single_flight.rs) | Active ID only |
| Have both branches of this operation answered? | [`Join`](src/join.rs) | Operation ID and at most one result |
| When can this work run? | [`Deadline`](src/deadline.rs) | One absolute deadline and its work |
| Which job runs after this one? | [`Latest`](src/latest.rs) | Active ID and at most one waiting job |
| Has this setting already been applied? | [`Confirmed`](src/confirmed.rs) | Last confirmed key and, during a write, the proposed key and ID |
| Should another ordered read follow this one? | [`Refresh`](src/refresh.rs) | One follow-up flag and a publication policy |
| What can we show after a failed read? | [`Observation`](src/observation.rs) | Last good value and current read status |
| Does a synchronous write cover this value? | [`Checkpoint`](src/checkpoint.rs) | Last successful record |

See the [migration guide](REPLACEMENTS.md) for callers of `Distinct`,
`Batch`, `SingleFlight` and `Join`, including the decisions that stay local.

## Scheduling only the children that changed

The [ready queue example](tests/the_ready_queue.rs) gives each of 4,096
panels a `Distinct<u8>` and a `Batch<()>`. An update addresses a single panel
by index. An unchanged value stops there. A change pushes a dirty flag into
the batch. Only the first push emits `Schedule`, so the parent appends the
panel ID once. At the frame boundary it drains one shared queue, flushes
those batches and reads the latest levels.

The test sends 3,072 updates to two panels and checks that exactly two IDs
are drained in first-change order. For these keys and flags, routing costs
amortized constant time per input and flushing costs one visit per dirty panel.
The parent reuses its queue allocation across frames. Keep IDs stable until
the drain finishes or validate a generation before addressing a reused slot.
If a wake cannot be queued, arrange a retry or flush directly. Further pushes
into a pending batch are silent.

`Distinct`, `Batch`, `SingleFlight` and `Join` work without `std` or `alloc`.
The example uses `alloc` for the parent's queue. A fixed array of IDs with
one slot per child also suffices when each ID stays queued until its batch
is flushed.

On the x86-64 development build, each panel occupied **3 bytes**, two for the
level and one for the pending flag. All 4,096 panels fit in 12 KiB, plus one
24-byte queue header and separate storage for queued `u16` IDs. Layout depends
on the compiler, target and key type. To measure this example with nightly,
run `cargo rustc -p console-core-state-machine --test the_ready_queue -- -Zprint-type-sizes`.

## Patterns from the literature

David Harel's [Statecharts](https://www.sciencedirect.com/science/article/pii/0167642387900359)
organizes complex behavior through hierarchy, concurrency and communication.
Here, mutually exclusive phases fit an enum. Independent decisions can live
side by side in fields. Miro Samek's [Orthogonal Component](https://www.state-machine.com/doc/Pattern_Orthogonal.pdf)
describes the performance tradeoff in selective dispatch. The parent decides
which children receive an event and must forward shared events such as
shutdown to every affected child. The ready queue above handles one case
where each update has exactly one destination.

| Published pattern | How to use it here |
| --- | --- |
| Synchronization, pattern 3 in [Workflow Patterns](https://www.vdaalst.com/publications/p159.pdf#page=8) by van der Aalst and colleagues | Use `Join` for two independent, single-result branches. Tag both replies with one parent ID. For more branches, feed a joined pair into one side of another join. [Tests](tests/the_join.rs) cover both arrival orders, duplicates, cancellation and restart. |
| [Aggregator](https://www.enterpriseintegrationpatterns.com/patterns/messaging/Aggregator.html) from Hohpe and Woolf | Give each scope its own `Batch`, put the combination rule in `Merge`, and have the parent decide completeness by sending `Flush`. |
| [Reminder](https://www.state-machine.com/doc/Pattern_Reminder.pdf) from Samek | A parent can turn a local `Schedule` into a later `Flush` request. For immediate chains, [`run_effects`](src/single.rs) accepts a step budget and returns pending work at the limit. |
| ReactiveX [`distinctUntilChanged`](https://reactivex.io/documentation/operators/distinct) and [debounce](https://rxjs.dev/api/operators/debounce) | `Distinct` compares consecutive observations. `Deadline` rearmed on every edit postpones emission until a quiet interval. Decide whether duplicate inputs should extend that interval before choosing their order. |
| RxJS [`exhaustMap`](https://github.com/ReactiveX/rxjs/blob/master/apps/rxjs.dev/content/guide/operators.md) | `SingleFlight` uses that admission rule for jobs with one reply. `Latest` instead keeps one waiting replacement. Neither cancels a running job on submission. |

## A slider with a slow display

The [executable example](tests/the_composition.rs) routes three machines in
one owner. Each edit arms a deadline with a fresh [`Tagged`](src/identity.rs)
write. At the deadline the parent submits that write to `Latest`. Each
`Start` goes through `Confirmed` before reaching the display.

Suppose 30 is being written and the slider moves to 40 and back to 30.
The waiting slot contains 30. Report the first write to `Confirmed` **before**
advancing `Latest`, even though the first reply is superseded. Success means
the waiting 30 needs no I/O. Rejection means it can still be necessary.
Release the worker slot immediately if no write was submitted.

On the x86-64 development build, the compiler reported **48 bytes** for
the entire slider state. The deadline used 24 bytes, the worker used 16
and the confirmation used 8. This example uses a `u64` time, `u32` identity
and one-byte level. Layout depends on the target, compiler and payloads.

## Keeping composition inexpensive

- Use `SingleEffectMachine::apply_to` on an owned field, or `observe` for a
  small copyable machine such as a deadline with a lightweight effect.
  Both commit the state before returning work. Only the addressed child runs.
- `Distinct::changed` borrows the committed key so repeats need no clone.
  When the driver already knows when to flush, use `Batch::accumulate`
  and `Batch::flush`. Use the full push transition to request a wakeup.
- With `single_flight::State`, call `admit` before building expensive work.
  Only advance the ID on admission. Call `complete` with the reply ID and
  use the result only when the slot matched. Both operations use the same
  transitions as the full `SingleFlight` protocol.
- The three slider machines work without `std` or `alloc`. Each transition emits
  at most one inline effect. No per-child queue, thread or timer is required.
  Include the earliest `due()` in the driver's wait. Supply time on wake.
- Work and replies move by value. For large inputs, store a small handle in
  the job and keep the data with its owner. Equality costs depend on the key.
  The work describes its services. `Ready` delivers data locally, so the parent
  declares any subsequent publication effect.
- Use fresh IDs across retries and worker restarts while old replies can
  arrive. The driver owns cancellation and joining. A stopped worker ignores
  late replies. Initialization starts a new worker or display session. Resume
  a deadline only if its clock is still valid.
- Reserve `Latest` for jobs whose waiting inputs can safely be replaced.
  Keep an ordered queue for writes that must all run. When only a refresh
  signal is pending, `Refresh` already handles ordered reads including the
  case where both publication and a follow-up are due on one turn.

## Where the machines run

Each of these eight callers owns the shared state directly. The timer owners
use their existing event loops. Painting and workspace operations use their
existing workers. Each display setting uses a unit ID only where the driver
returns the outcome synchronously before another write can start. Wallpaper
commands can outlive an observation, so each command carries a fresh job ID.

| Site | Shared decision | Parent responsibility |
| --- | --- | --- |
| [Status bar sampling](../console-status-bar/src/bin/console-bar/readings.rs) · `Sampling` | `Deadline` for waiting, scheduled, stopped and firing once | Arm after an idle sample. A source change requests a read immediately, even when unarmed. Receive-only wakes leave it alone. |
| [Store search](../console-application-software-store/src/search.rs) · `Pending`, `Schedule::poll` | `Deadline` for the debounce window. Re-arm on edit and cancel when the last source disappears. | Retain the manager set, expedite on the next poll, and wait for busy managers independently. A superseded search must release its manager. |
| [Controller repeat](../console-compositor-wayland-service/src/control/controller.rs) · `Controller::advance` | `Deadline` for the first delay and each subsequent single firing | Keep shortcut eligibility and release handling. Rearm from the observed time to skip missed repeats. |
| [Status bar painting](../console-status-bar/src/bin/console-bar/paint.rs) · `Painter::request` | `Latest` with the task generation as ID. Only install a `Ready` answer. | Share fonts on the first preparation, retain scene checks and stop on worker loss. |
| [Workspace taps](../console-status-bar/src/bin/console-bar/surfaces.rs) · `Requests`, `Worker::observed` | `Latest` for tagged reads and switches, with one pending job | A refresh cannot displace a pending switch. Only the workspaces reply completes a job. Keep focus and feed selection local. |
| [Automatic brightness](../console-application-settings/src/bin/console-brightness/following.rs) · `FollowingLight` | `Confirmed` keyed by band, seeded with the known band when available | Map a successful move to `Applied`. Retain the old band on rejection and schedule the existing retry interval. |
| [Night light](../console-night-light-service/src/bin/display/transforms.rs) · `Transforms` | `Confirmed` keyed by temperature. Invalidate on output changes. | Resolve the clock and configuration, remember the desired temperature for reapplication, and honor blocked outputs. |
| [Wallpaper scenes](../console-wallpaper/src/keeping/scenes.rs) · `Scenes::finished` | `Confirmed` for the applied scene, using `Uncertain` after a failed command | Keep the latest desired scene during the call. Recompute start, restart or stop against the actual outcome before issuing another command. |

## Where another owner already fits

- [Mount monitoring](../console-application-files/src/mount_watch/monitor.rs)
  and the [browser's download view](../console-application-browser/src/download_view.rs)
  use `Observation` to keep the last good reading. Apply that policy only
  when stale data is useful. [Launcher search](../console-launcher/src/search.rs)
  retains old results during a search but hides them after failure.
- [Document positions](../console-panel-user-interface/src/window/session.rs)
  and [media playback positions](../console-application-media-viewer/src/card.rs)
  use `Checkpoint` because the write finishes within one call.
  Use `Confirmed` when submission and acknowledgement are separate transitions.
- [Browser downloads](../console-application-browser/src/download_refresh.rs)
  and [overview previews](../console-overview/src/bin/console-overview/previews.rs)
  already use `Refresh` with `Publish::Each` and `Publish::Latest` respectively.
  [Workspace capture](../console-events-service/src/workspace.rs) also needs
  each successful snapshot before a follow-up. Keep its generation and ticket
  checks ahead of any ordered refresh.
- [Field clipboard](../console-panel-user-interface-field/src/field/clipboard.rs)
  uses [`LatestOperation`](../console-core-operation-slots/src/lib.rs) for
  immediate replacement. That policy allows overlapping work. `Latest`
  waits for the active job to finish.
- [Package sizes](../console-application-software-store/src/footprint.rs)
  use separate operation slots for estimates and installed sizes. A single
  worker would make one wait for the other. The selection can also change
  back to the active query and reuse its answer.
- [Retry schedules](../console-core-schedules/src/lib.rs) own backoff and
  exhaustion. A deadline can hold the resulting wake time. Pausing an expiry
  on hover, as in [notifications](../console-notifications-service/src/bin/console-notify.rs),
  still requires the parent to remember the remaining duration.
