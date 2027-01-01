# Composing state machines

A status bar, a search box and a display setting all need to decide when to
start work, what to keep while busy and which result still counts. Those
decisions have different lifetimes. Give each one a field in the parent and
send it only the requests it needs.

Import machines and their shared traits through `console_core_state_machine`.
Each machine has a component crate, such as
[`console-core-state-machine-join`](../console-core-state-machine-join/src/join.rs).
The [contract](../console-core-state-machine-contract/src/lib.rs) defines the
traits, identities and portable effects shared by the machines. Enabling
`alloc` adds growable queues, [replay and exploration](../console-core-state-machine-replay/src/lib.rs)
and [snapshot recovery](../console-core-state-machine-recovery/src/lib.rs).
Run `cargo test -p 'console-core-state-machine*'` to include component unit
tests and the integration tests that exercise the public imports.

Before migration the survey counted 94 `SingleEffectMachine` and 50
`MultiEffectMachine` implementations across 78 other crates. This is a
snapshot of single-line declarations in `crates/*/src`, including inline
tests. The table groups recurring decisions by what each owner must
remember between requests.

| Decision | Owner | State retained |
| --- | --- | --- |
| Did this observation change? | [`Distinct`](../console-core-state-machine-distinct/src/distinct.rs) | One key or an unknown baseline |
| Which changes can share a wakeup? | [`Batch`](../console-core-state-machine-batch/src/batch.rs) | One merged value until flush |
| Can we ignore this request while busy? | [`SingleFlight`](../console-core-state-machine-single-flight/src/single_flight.rs) | Active ID only |
| Who owns a provisional resource if handoff fails? | [`scope::provision`](../console-core-state-machine-contract/src/scope.rs) | The synchronous scope owns the resource until commit succeeds or rollback runs once |
| How should we stop a process? | [`Process`](../console-core-state-machine-process/src/process.rs) | Pending stop level during launch, then process identity and stop phase |
| Have both branches of this operation answered? | [`Join`](../console-core-state-machine-join/src/join.rs) | Operation ID and at most one result |
| When can this work run? | [`Deadline`](../console-core-state-machine-deadline/src/deadline.rs) | One absolute deadline and its work |
| Which job runs after this one? | [`Latest`](../console-core-state-machine-latest/src/latest.rs) | Active ID and at most one waiting job |
| Has this setting already been applied? | [`Confirmed`](../console-core-state-machine-confirmed/src/confirmed.rs) | Last confirmed key and, during a write, the proposed key and ID |
| Should another ordered read follow this one? | [`Refresh`](../console-core-state-machine-refresh/src/refresh.rs) | Active read ID, optional follow-up ID and publication policy |
| What can we show after a failed read? | [`Observation`](../console-core-state-machine-observation/src/observation.rs) | Last good value and current read status |
| Does a synchronous write cover this value? | [`Checkpoint`](../console-core-state-machine-checkpoint/src/checkpoint.rs) | Last successful record |

See the [migration guide](REPLACEMENTS.md) for callers of `Distinct`,
`Batch`, `SingleFlight` and `Join`, including the decisions that stay local.

The [integration tests](tests/machines/main.rs) share one executable. Run
`cargo test -p console-core-state-machine --test machines the_join::` to
select the join tests. The ready queue keeps its own executable for the
layout measurement below.

## Ordered reads

Keep one `refresh::ReadIds` per reader. Call `ids.request()` for each change
and submit the resulting request to `Refresh`. For `Effect::Read(id, services)`,
send the ID with the work or retain it alongside that read's dedicated receiver.
Report `Request::Completed(id, value)` once, or `Request::Rejected(id)` if
submission failed. A stale ID leaves the current read and its follow-up intact.
During a burst, the latest requested ID owns the follow-up. Stop retires both
IDs. The [overview driver](../console-application-overview/src/bin/console-overview/previews.rs)
passes the ID through the worker and back to the machine.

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
| Synchronization, pattern 3 in [Workflow Patterns](https://www.vdaalst.com/publications/p159.pdf#page=8) by van der Aalst and colleagues | Use `Join` for two independent, single-result branches. Tag both replies with one parent ID. For more branches, feed a joined pair into one side of another join. [Tests](tests/machines/the_join.rs) cover both arrival orders, duplicates, cancellation and restart. |
| [Aggregator](https://www.enterpriseintegrationpatterns.com/patterns/messaging/Aggregator.html) from Hohpe and Woolf | Give each scope its own `Batch`, put the combination rule in `Merge`, and have the parent decide completeness by sending `Flush`. |
| [Reminder](https://www.state-machine.com/doc/Pattern_Reminder.pdf) from Samek | A parent can turn a local `Schedule` into a later `Flush` request. For immediate chains, [`run_effects`](../console-core-state-machine-contract/src/single.rs) accepts a step budget and returns pending work at the limit. |
| ReactiveX [`distinctUntilChanged`](https://reactivex.io/documentation/operators/distinct) and [debounce](https://rxjs.dev/api/operators/debounce) | `Distinct` compares consecutive observations. `Deadline` rearmed on every edit postpones emission until a quiet interval. Decide whether duplicate inputs should extend that interval before choosing their order. |
| RxJS [`exhaustMap`](https://github.com/ReactiveX/rxjs/blob/master/apps/rxjs.dev/content/guide/operators.md) | `SingleFlight` uses that admission rule for jobs with one reply. `Latest` instead keeps one waiting replacement. Neither cancels a running job on submission. |

## A slider with a slow display

The [executable example](tests/machines/the_composition.rs) routes three machines in
one owner. Each edit arms a deadline with a fresh [`Tagged`](../console-core-state-machine-contract/src/identity.rs)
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

## Choosing the effect count

Count the maximum number of effects **one** initialization or request can issue.
Include helper calls, loops, failure paths and work from children.

| Trait | Effects per turn | How the driver receives them |
| --- | --- | --- |
| [`SingleEffectMachine`](../console-core-state-machine-contract/src/single.rs) | Zero or one | `SingleTransition` holds the next state and an optional effect. |
| [`MultiEffectMachine`](../console-core-state-machine-contract/src/lib.rs) | Zero or more | The handler returns the next state and offers effects in order to the caller's `EffectCollector`. |

[Boot recording](../console-manifest-engine/src/boots.rs) waits for the
first write to succeed before issuing the second. Each reply starts another
turn, so the whole workflow fits `SingleEffectMachine`. A
[playback checkpoint](../console-music-service/src/bin/music-player/checkpoints.rs)
can issue `Save` and `Moved` on the same tick. A collector can be a closure or,
with `alloc`, a `Queue`. The driver decides when to run the effects.

### Reviewing existing machines

- **One action per request.** [Settings navigation](../console-application-settings-navigation/src/choosing.rs)
  emits at most one action per event. The [launcher path index](../console-application-device-launcher/src/search/paths.rs)
  can apply many edits in one batch. A patch touching an indexed folder
  requests a rescan before applying any edits. Other batches produce at
  most one refresh. Both machines enforce the limit with `SingleEffectMachine`
  and use `Actor<Queued<M>>` at the boundary.
- **Two actions in order.** [Apply](../console-manifest-engine/src/going/apply.rs)
  can emit `Present` for the terminal and `Notify` for the desktop in the
  same turn. Each declares its own service. The [driver](../console-manifest-engine/src/going.rs)
  commits the updated bar, then drains a reusable queue in order. A repeated
  report can redraw the terminal without sending another notification.
- **Keep the dependency explicit.** The [mount watcher](../console-application-files/src/mount_watch.rs)
  waits only after publication succeeds. Splitting `PublishAndWait` into
  two unconditional effects would lose that condition. If the machine needs
  to decide how to recover, feed the publication result back as a request.

### Composing a process lifecycle

[Panel tasks](../console-panel-user-interface/src/tasks.rs) give each launch
its own [`Process<ProcessIdentity>`](../console-core-state-machine-process/src/process.rs). This child implements
`SingleEffectMachine`. It can remember a Stop before the driver knows which
process to signal.

| Request | State after the request | Work for the driver |
| --- | --- | --- |
| Start | Launching | Run the command |
| Stop before launch completes | Launching with a pending stop | None |
| Process identity arrives | Stopping | Interrupt that identity with `Ask` |
| Stop again | Escalating | Force termination with `Insist` |
| Exited | Finished | None |

If both presses arrive before the identity, the first signal is already
`Insist`. Only the first `Started` supplies the identity. Report `Exited`
even when launch fails. A [finished child](tests/machines/the_process.rs) ignores all
later requests. Create a fresh child for each retry.

`Tasks` implements `MultiEffectMachine`. It checks for duplicate commands,
routes a Stop to every process matching the command or row, and collects
their interrupts in launch order. The worker reports its identity before it
reports completion, and the command stays reserved until completion. The
parent removes the finished child and offers any notification. The driver
owns process handles, signaling and cleanup.

## Keeping composition inexpensive

- Use `Queued<M>` when a host requires `MultiEffectMachine` and the child emits at
  most one effect. The adapter forwards it to the host's collector. The
  [camera inbox](../console-operating-system-linux-camera/src/lib.rs)
  uses this to return one frame or one error per read through an actor.
- When work needs approval before committing the new state, pass the
  proposed turn to `SingleTransition::authorize`. The
  [Downloads search driver](../console-application-downloads/src/searches.rs)
  checks each effect against the requested search ID and the resulting job
  state. A silent turn skips the check.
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
| [Status bar sampling](../console-application-status-bar/src/bin/console-bar/readings.rs) · `Sampling` | `Deadline` for waiting, scheduled, stopped and firing once | Arm after an idle sample. A source change requests a read immediately, even when unarmed. Receive-only wakes leave it alone. |
| [Store search](../console-application-software-store/src/search.rs) · `Pending`, `Schedule::poll` | `Deadline` for the debounce window. Re-arm on edit and cancel when the last source disappears. | Retain the manager set, expedite on the next poll, and wait for busy managers independently. A superseded search must release its manager. |
| [Controller repeat](../console-compositor-wayland-desktop/src/controller.rs) · `Controller::advance` | `Deadline` for the first delay and each subsequent single firing | Keep shortcut eligibility and release handling. Rearm from the observed time to skip missed repeats. |
| [Status bar painting](../console-application-status-bar/src/bin/console-bar/paint.rs) · `Painter::request` | `Latest` with the task generation as ID. Only install a `Ready` answer. | Share fonts on the first preparation, retain scene checks and stop on worker loss. |
| [Workspace taps](../console-application-status-bar/src/bin/console-bar/surfaces.rs) · `Requests`, `Worker::observed` | `Latest` for tagged reads and switches, with one pending job | A refresh cannot displace a pending switch. Only the workspaces reply completes a job. Keep focus and feed selection local. |
| [Automatic brightness](../console-application-settings/src/bin/console-brightness/following.rs) · `FollowingLight` | `Confirmed` keyed by band, seeded with the known band when available | Map a successful move to `Applied`. Retain the old band on rejection and schedule the existing retry interval. |
| [Night light](../console-night-light-service/src/bin/display/transforms.rs) · `Transforms` | `Confirmed` keyed by temperature. Invalidate on output changes. | Resolve the clock and configuration, remember the desired temperature for reapplication, and honor blocked outputs. |
| [Wallpaper scenes](../console-wallpaper/src/keeping/scenes.rs) · `Scenes::finished` | `Confirmed` for the applied scene, using `Uncertain` after a failed command | Keep the latest desired scene during the call. Recompute start, restart or stop against the actual outcome before issuing another command. |

## Following a wallpaper change through two parents

The [wallpaper controller](../console-wallpaper/src/keeping.rs) owns a session
with two children. [Forecast](../console-wallpaper/src/keeping/forecast.rs)
admits one weather fetch at a time and schedules retries.
[Scenes](../console-wallpaper/src/keeping/scenes.rs) uses `Confirmed` to
reconcile the latest selection after the scene service answers. Both children
can have job number one outstanding. The parent routes by event kind before
the child checks identity. The [daemon tests](../console-wallpaper/tests/the_daemon.rs)
interleave two scene acknowledgments with a weather job reply and its parsed
result. They check all six orders that preserve each source's sequence.
Shutdown drops both children and retains the last picture and weather.

The [renderer](../console-wallpaper-service/src/play.rs) has a different split.
[Loads](../console-wallpaper-service/src/play/loads.rs) holds the client and ticket
for a pending decode. [Playback](../console-wallpaper-service/src/play/playback.rs)
keeps the previous picture moving until installation changes it. A failed
load leaves its deadline intact. Clearing the wallpaper first cancels the
load and replies to the displaced client, then clears and presents the
display before acknowledging the clear. Both children contribute to one
ordered effect queue.

## Handling input within one frame

The [Overview input machine](../console-application-overview/src/bin/console-overview/input.rs)
routes pointer events to `EdgeSwipe` while the panel is hidden and to
`Gesture` while it is open. The latter borrows the current layout for each
event. A pointer leaving the surface commits a window drop but cancels a
divider resize. The parent handles keyboard selection against the same
layout. The driver queues commands in arrival order and uses `Batch<()>`
to request one redraw when no command already paints the final state.

[Control Center](../console-application-control-center/src/bin/console-control-center/input.rs)
shares [`EdgeSwipe`](../console-core-pointer/src/edge.rs) with Overview.
The parent supplies the direction. Crossing the threshold consumes the
press so the release cannot activate a button on the newly opened sheet.
The `Selection` child owns the drag or keyboard corner picker. A repeated
screenshot shortcut leaves an existing screenshot selection intact.

In [Notes](../console-application-notes/src/bin/notes/navigation.rs),
`Navigation` routes movement to `ListPosition`, which keeps the selected
row visible. Keyboard movement can reach New Note at row zero. Scrolling
stays among saved notes. A delete prompt replaces a pending press and
holds its target until the user confirms, cancels or taps a row.

The [camera preview](../console-application-camera/src/bin/console-camera/preview.rs)
owns the stream while waiting for the first frame and while displaying
frames. Switching sources hands the old stream to the driver for release
and clears the photo notice with its frame. The independent
[press machine](../console-application-camera/src/bin/console-camera/press.rs)
tracks the original action until release or cancellation.

## Sharing a progress bar between two workflows

The [terminal bar](../console-program-terminal-progress/src/bar.rs) owns the item
count, caption and percentage. Each transition tells its parent whether
to redraw the current line, print a finished line or leave the output alone.
The driver uses the committed bar to render that line.

The [apply machine](../console-manifest-engine/src/going/apply.rs) tracks
the start and weight of the active stage. Partial reports can advance the
overall estimate. Completing the stage adds its weight to the original
starting value exactly once.

The [device check monitor](../console-test-stages/src/watching/monitor.rs)
combines the same bar with a `Distinct` child for the current check.
Timer ticks update only the bar. Device ticks also advance `Distinct`,
so a local redraw leaves the next device update available. Ending the
run releases the estimate and makes subsequent requests silent.

## Where another owner already fits

- [Mount monitoring](../console-application-files/src/mount_watch/monitor.rs)
  and the [browser's download view](../console-application-browser/src/download_view.rs)
  use `Observation` to keep the last good reading. Apply that policy only
  when stale data is useful. [Launcher search](../console-application-device-launcher/src/search.rs)
  retains old results during a search but hides them after failure.
- [Document positions](../console-panel-user-interface/src/window/session.rs)
  and [media playback positions](../console-application-media-viewer/src/card.rs)
  use `Checkpoint` because the write finishes within one call.
  Use `Confirmed` when submission and acknowledgement are separate transitions.
- [Browser downloads](../console-application-browser/src/download_refresh.rs)
  and [overview previews](../console-application-overview/src/bin/console-overview/previews.rs)
  already use `Refresh` with `Publish::Each` and `Publish::Latest` respectively.
  [Workspace capture](../console-device-events-service/src/workspace.rs) also needs
  each successful snapshot before a follow-up. Keep its generation and ticket
  checks ahead of any ordered refresh.
- [Field clipboard](../console-panel-user-interface-field/src/field/clipboard.rs)
  uses [`LatestOperation`](../console-core-operation-slots/src/lib.rs) for
  immediate replacement. That policy allows overlapping work. `Latest`
  waits for the active job to finish.
- [Software Store search](../console-application-software-store/src/search.rs)
  and [inventory reads](../console-application-software-store/src/maintenance.rs)
  use [`SerialOperation`](../console-core-operation-slots/src/lib.rs) to
  revoke an answer while waiting for the worker to finish. The parent decides
  whether and when to issue another request. A disabled source may have no
  replacement at all.
- [Package sizes](../console-application-software-store/src/footprint.rs)
  use separate operation slots for estimates and installed sizes. A single
  worker would make one wait for the other. The selection can also change
  back to the active query and reuse its answer.
- [Retry schedules](../console-core-schedules/src/lib.rs) own backoff and
  exhaustion. A deadline can hold the resulting wake time. Pausing an expiry
  on hover, as in [notifications](../console-notifications-service/src/bin/console-notify.rs),
  still requires the parent to remember the remaining duration.
