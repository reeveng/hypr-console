# Console service contracts

A program opens a document. It need not know which computer holds the bytes.
A person who wants to take the document on a trip can ask a different
question: **which computer will keep it?** The answer must still be true
when that computer loses its connection.

These are the promises to build towards. Linux is the first provider. Native
Console, Windows and macOS can supply the same contracts. A provider that
cannot keep a promise must say so. The [implementation map](docs/architecture/operating-system-transitions.md)
records what works today. The [machine model](os_design.md) sets the limits
on what a provider may do.

## Guarantees for every transition

The [kernel security laws](os_design.md#kernel-security-laws) apply equally
to applications, services, drivers and the kernel itself. Follow a request
through every internal call, interrupt and deferred action that can cause
an effect. Each contract must answer six questions.

| Question | What the provider must enforce |
| --- | --- |
| Who may cause this effect? | Bind the authenticated caller to the specific operation and resource. Check live authority at the point of use, including delayed work and retries. |
| Who pays for each resource? | Reserve capacity before acceptance. Keep one accountable owner for each allocation, queue entry, handle and pending reply. Transfer or release each charge exactly once. |
| What stops the operation? | Bound work, memory, output, waiting and retries. Name the deadline or finite step limit and who enforces it. A resident service handles bounded requests throughout its lifetime. |
| What survives failure? | Reject before committing or record the accepted work and its owner. Reconcile uncertain outcomes before retry. Retire stale authority and prevent late replies from settling replacement work. |
| Why is this privilege necessary? | Name the protection domain that performs the work and the least authority it needs. For each privileged step, identify what would become unsafe if delegated. Run every responsibility that can safely leave the kernel in an independently isolated and accountable userspace process. |
| Which capabilities does the operation use directly? | Declare only those requirements. Supply implementation dependencies when constructing the provider. Keep unrelated authority out of the caller's interface and grants. |

For example, saving a file requires authority to change that file. It gives
the editor no right to program a disk controller. The
[filesystem service and storage driver](os_design.md#native-protection-domain-separation)
each need their own grants. The kernel must justify and account for the work
it does on their behalf, including cleanup after either process exits.

Test initial state and each transition against those answers. Include denial,
exhaustion, cancellation, expiry, provider exit and restart. Check emitted
effects and remaining charges as well as the reply. When cleanup cannot
finish safely, keep the resource isolated under an accountable owner and
report the failure within the caller's bound.

The [effect contracts](docs/architecture/effect-contracts.md) connect these
guarantees to acquisition, cancellation, scheduling, streaming and recovery.
They include a search replacement trace and links to the executable tests.

## Privacy of every effect

Treat observation and disclosure as effects in their own right. This includes
the OS, background services, extensions, children and work done on behalf of
an app. A service must be able to explain **who asked, which data or device,
which grant, what actually happened, who received it and what remains**.
Name any part it cannot observe. Apply the six guarantees above to the
observer too. The [privacy design](docs/architecture/privacy.md) defines
the evidence, controls, test cases and limits of current coverage.

1. Start local and offline. Core use needs no online account, telemetry or
   cloud storage. Give a new program only its executable closure and explicit
   grants. Network access, persistence, sensing, inspection and export each
   require separate decisions. A service's access never passes to its caller.
2. Minimize each answer. Prefer a selected object, a coarse measurement or
   an app-local reference. Withhold stable machine identifiers. Recheck
   purpose, recipient, scope and lifetime at delivery and on retry.
3. Keep the person's controls beside the evidence. Distinguish an attempted
   access, authorization, delivery, onward transfer and inference. Show
   missing coverage. Revocation must say what stopped, what is still
   draining and what has already left the machine.
4. Bound local history, require independent viewing authority and make it
   clearable. Keep private sessions out of recovery, indexing, diagnostics
   and sync. Any deliberate export receives its own review and receipt.

## What a program can ask for

Start with the request, the authority it needs and the answer a caller can
act on. For work that can finish later, also say who keeps it pending and
what survives a restart. Only then split the work into effects.

| Request | Required authority | What success means |
| --- | --- | --- |
| Pair devices | Confirm the identities at both ends | Each can recognize the other on reconnect. Neither can read a file yet. |
| Share a collection or service | Delegate the specified rights to that peer | The shared library or work queue shows just the granted scope. Each app still needs its own grant. |
| Open a file | Read that file | Return a handle and the version being read. Fetch missing bytes as needed. Distinguish an offline copy from a confirmed current one. |
| Save an edit against a version | Write that file | **Saved** means the new version can be reopened on this device after restart. Report sync separately. |
| Checkpoint a draft | Publish to this program's recovery slot for the item | The covered revision can be recovered locally. The original file and its unsaved status are unchanged. |
| Keep temporarily on another device | Read the source and place a replica at the destination | The source keeps the file. The destination has a local copy of the same file. Changes sync both ways where authorized. Space pressure can release the temporary copy. |
| Keep on this device | Reserve storage and read the file | The version is available offline and pinned. A pending download is not a pin fulfilled. Unpinning permits later reclamation. |
| Move to another device | Transfer responsibility to the destination and release the source | The destination keeps the file durably and the source no longer holds its local copy. The library entry and file identity survive. |
| Submit work | Use the service and delegate the necessary inputs | Return an operation the person can follow from another authorized session. Say whether another computer has taken responsibility for it. |
| Cancel or inspect work | Control or observe that operation | Report the recorded outcome or what is still pending. A lost connection says nothing about whether a change committed. |

**Move** is the transfer that removes the original from the source service.
**Duplicate** creates an independent file with a new identity and no future
sync relationship. **Delete** retires the file in the library. None of those
is a side effect of reclaiming storage.

## The boundary every service shares

Expose external work as a typed effect. Constructing or dropping the request
performs no I/O and spends no grant. The driver supplies the provider at
execution, when the provider checks authority and returns the typed outcome.
Provider methods and pure calculations may return `Result` directly.

Use an effect machine when the service must remember work between turns.
Its state owns pending operations and its transitions emit the work for the
driver. Feed completion, refusal, cancellation and recovery back as events.
Use a pure state machine when transitions have no external work to issue.
For example, the boot file manager submits a directory edit as an effect.
The [publication machine](crates/console-operating-system-unified-extensible-firmware-interface/src/virtio_block/recovery/publication.rs)
drives each write, flush and readback. The file manager may display the
new directory only after the commit sector is confirmed.

The [program contract](crates/console-program-contract/src/effect.rs) calls
what a program wants done an effect. Its [dependencies](crates/console-core-state-machine-contract/src/dependency.rs)
name service families for the driver. Within a family, each portable effect
requires only the provider trait it uses. An editor needs `FileOpening` to
open a document and `FileReading` to read it. The provider may need a network
connection or a block device to fetch it. Neither passes to the editor.

Choose [message storage](crates/console-program-contract/src/message_storage.rs)
when running a command or job builder. Supply `Inline<N>` for up to N borrowed
arguments or jobs. Capacity exhaustion returns `Full`. Supply `Owned` at a
queue boundary when the work outlives the source text. The Files paste plan
uses both providers in its tests. The program contract uses `no_std` with
`alloc` for owned data, including paths and process output. Providing
storage only affects operations that request it.

```text
request + grant                         → value or typed failure
request accepted for later              → operation, responsible service
observe(operation)                      → pending progress or terminal outcome
transition(state, event)                → next state, ordered effects
perform(effect, supplied dependencies)   → outcome event
```

- The service type says what can be asked. A live grant says on whose behalf,
  on which object and with which rights. A budget says how much. Supplying
  a service, knowing an ID and being on the same network confer no rights.
- A rejected request starts no work. Distinguish unsupported, denied,
  exhausted and temporarily unavailable. An authorized read can also
  distinguish missing, stale, conflicting and damaged data. Never turn a
  failed observation into an empty list or a default setting.
- An accepted operation has one owner and one terminal outcome. The owner
  matches replies by operation, attempt, target and authorized source.
  Recording the operation admits it. The same operation and body is the same
  admission. A different body for that operation is refused and starts nothing.
  A wake coalesces and does not start an attempt. Resume starts one or joins
  the attempt already running. A retry gets a fresh attempt, not a new logical
  mutation. An observation can be withdrawn without cancelling the work it
  was observing. Restoring a process fails a running attempt and does not run
  it again, and a wake cannot retry that attempt.
- A subscription supplies a starting observation and ordered changes or an
  explicit gap requiring a fresh observation. A durable change advances that
  subscriber's cursor. A fragment is delivered once and then discarded: it
  cannot advance the cursor, be replayed, or stand in for the change.
  Each subscriber has its own lag. Overflow retires that subscriber after it
  drains what it already accepted, and the log and every other subscriber
  keep the record. Register the subscriber before replaying so a commit in
  between stays on the log. Closing a subscription retires it. A late event
  cannot update its replacement.
- The [machine](crates/console-core-state-machine/src/lib.rs) decides. The
  [runtime](crates/console-program-runtime/src/execution.rs) runs effects and
  returns observations, including time, failure and cancellation. A pure
  calculation needs neither a service nor a resident loop. Host paths,
  descriptors, process numbers, command lines and transport errors stay
  behind the provider when implementing a portable request.

## Supplying services

Start with the narrowest role that can perform the operation. For example,
[`read_blocks`](crates/console-program-contract/src/services/storage.rs)
accepts a provider that implements only `BlockReading`. A volume that also
writes and flushes can implement all three roles. Bind them to the same
volume when ordering matters. Keep the publication and its receipt under
one owner even when different clients can read and write.

The [provider tests](crates/console-program-contract/tests/the_service_requirements.rs)
exercise individual roles without stubs for unrelated operations. Check
live grants and quotas at use even when the compiler has verified every
provider. A Rust trait bounds the operations visible to generic code.
Independent scheduling and fault containment require a process boundary.

| Caller | Required provider role | Authority supplied separately |
| --- | --- | --- |
| Device interrupt handler | [`DeviceInterrupts`](crates/console-program-contract/src/services/devices.rs) | Binding, mapping, submission and reset |
| Name lookup or datagram client | [`NameResolution` or `Datagrams`](crates/console-program-contract/src/services/links.rs) | Listening, opening streams and authenticating peers |
| Identifier generator | [`Randomness`](crates/console-core-effect-random/src/lib.rs) | Using or forgetting a credential |
| Display or audio output | [`DisplayPresentation` or `AudioPlayback`](crates/console-program-contract/src/services/desktop.rs) | Capturing the screen or microphone |
| Remote viewer | [`RemoteViewing`](crates/console-program-contract/src/services/control.rs) | Acquiring the lease, forwarding input and routing results |
| Grant inspector | [`GrantInspection`](crates/console-program-contract/src/services/connectivity.rs) | Delegation, revocation and closing registrations |
| Progress view | [`WorkObservation`](crates/console-core-effect-worker/src/lib.rs) | Submitting, executing, cancelling and recovering work |
| Event consumer | [`EventSubscription`](crates/console-core-effect-subscription/src/lib.rs) | Publishing a notice |
| Local failure handler | [`IncidentRecording`](crates/console-core-effect-error-reporter/src/lib.rs) | Sending a report |

Compose services at the driver boundary. Keep the machine's requests and
replies as data. A driver interprets a request with an
`Effect<Value, Error, Requirements>`. The service trait limits what the
operation can ask for. A `Layer<Service, Error, Requirements>` supplies
that trait's implementation and declares what it needs to build it.

The [Linux program driver](crates/console-operating-system-linux-program-runtime/src/lib.rs)
supplies event subscriptions and workers to a platform layer. The program
sees only the platform. This keeps worker startup, channel shutdown and
joining in one place. A test can substitute a worker that refuses to start
and check that the program never runs.

For borrowed inputs and freestanding targets, use
[`portable`](crates/console-core-effect/src/portable.rs). Start with
`layer::succeed(provider)` or turn a fallible constructor into a layer with
`layer::effect(open)`. Combine them with `upstream.then(downstream)`.
Calling `provide(program)` returns a recipe. Calling `run` acquires the
services, runs the program and drops dependent services before their inputs.
Use `run(&mut ())` once the graph supplies every requirement.

- Combine independent constructors with `layer::effect(left.zip(right))` to
  share a single upstream provider. Use `requiring` for a field or
  `Provides<Tag>` for a named role. The [layer tests](crates/console-core-effect-hosted/tests/the_layers.rs)
  route display and journal operations to two instances of the same type.
  The compiler resolves each role. The portable machinery uses no heap,
  runtime registry or scheduler. Each provider owns its own costs.
- Use the synchronous `Layer::scoped` with `Exit` when explicit release can
  fail and the caller needs both failures. Keep blocking cleanup out of
  destructors.
- Use [`AsyncLayer`](crates/console-core-effect-runtime/src/layer.rs)
  for hosted work that can suspend. `value` shares an existing instance.
  `effect` constructs one per run. `scoped` registers release after child
  shutdown. Put a shared provider before a `zip` to acquire it once. Use
  `then` to hide that provider or `provide_merge` to expose both services.
  This path pays for shared ownership, futures and scheduling.

Declare a group of portable roles with
[`service_bundle!`](crates/console-core-effect-context/src/lib.rs).
Each field names its role and provider type. The macro generates the struct
and the corresponding `Provides` implementations. The operation declares
which roles it uses. Two fields may supply different instances of one type.

To bound a portable operation, wrap its provider in
[`Metered`](crates/console-core-effect-budget/src/lib.rs). Wrap individual calls
with `budget::call`, or use `budget::copying` to reserve one call and one
input copy. A refusal starts no work. A failed attempt uses its reservation.
This measures the operations and buffers explicitly charged at the boundary.

For owned commands and background jobs, supply
[`message_storage::Budgeted`](crates/console-program-contract/src/message_storage.rs).
It counts successful requests for nonempty buffers and their requested
bytes, including list slots and UTF-8 data. These are cumulative limits.
Allocator overhead and copies made by other providers are outside the count.

Use [`Limit::Budget`](crates/console-program-runtime/src/execution.rs) to
bound turns, offered effects and pending wakes. A batch that would exceed
the effect limit fails before dispatch. The absolute deadline uses the
platform's elapsed clock, so a simulation can test timeouts deterministically.
Checking is cooperative. A blocking provider must enforce its own timeouts.

A hosted recipe can run repeatedly. Each `fork_scoped` execution creates
a fresh handle. Within `Effect::with_scoped_driver`, call
`driver.join(child).await` to propagate its exit or
`driver.await_exit(child).await` to inspect it. Both consume the handle.
Use `work.fork_join()` for an immediately joined child. The scope still
owns shutdown and cleanup if a handle is dropped.

Keep the graph at the lifetime of the program or device session. Reuse its
borrowed services inside the event loop. Pure transitions and inner compute
loops can remain ordinary functions.

## Building a service from shared machines

Choose the machine by what must survive the next turn. Supply the operations
that differ between services as effects. The [portable facade](crates/console-core-effect/src/portable.rs)
exports the driver and the two recovery protocols below.

| Lifetime | Shared machine | Service policy |
| --- | --- | --- |
| Open, use, close | [Scope](crates/console-core-state-machine-contract/src/scope.rs) | The subscription, input, device capture and connection contracts pair an open operation with its matching close. The Linux runtime drops the platform before joining its forwarder. |
| One outstanding stage | [Sequence](crates/console-core-state-machine-sequence/src/sequence.rs) | Startup supplies installation and boot stages. Worker dispatch supplies assignment generations. A completion must match the pending operation and stage. |
| Publish and recover a receipt | [Handoff](crates/console-core-state-machine-handoff/src/handoff.rs) | Replica transfers can retire the source after commit. Job publication keeps it. Restoring a pending mutation checks its receipt first. |
| One read and at most one follow-up | [Refresh](crates/console-core-state-machine-refresh/src/refresh.rs) | Choose whether to publish each result or only the latest. The caller serializes or correlates replies. |
| A protocol with its own transitions | [SingleEffectMachine](crates/console-core-state-machine-contract/src/single.rs) | Network polling, microphone changes and audio indexing supply their own requests and interpreters. |

Use `MachineType::program(input, previous, limit, interpret)` for a new run,
or `MachineType::respond(state, request, limit, interpret)` for an incoming
event. Both return effects. The interpreter reports provider failures in
the reply so the machine owns the next decision. At the limit, pass the
entire pending turn to `resume` for the same execution. Only implement
`RestorableMachine` when the saved state identifies the pending action
and initialization knows how to recover it. Its `checkpoint` operation
returns that state at the limit. A restart can require a receipt check
even when an immediate continuation would issue a write.

The [program recovery contract](docs/architecture/program-recovery.md)
lets each program declare what survives an interruption. A shared machine
schedules checkpoints after edits and on preparation for pause, sleep or
hibernation. The program selects safe data at a completed turn and
reconciles pending effects on restart.

A local provider's `run` is a convenience at the process boundary.
Use `provide` for an existing value, `provide_default` for a
default constructor, or `provide_with` for a constructor effect. For
example, [brightness](crates/console-application-settings/src/bin/console-brightness.rs)
combines a clock, compositor and notification service with `zip`.
Use `provide_scoped` to consume the provider at shutdown. The portable
scope handles returned outcomes. Choose the hosted resource API when
cleanup must run after unwinding.

For a handle owned by a provider, use `with_subscription`, `with_input`,
`with_capture`, `with_connection` or `with_listener`. These use `portable::using` to retain
the same owner across acquisition, work and release. A failed acquisition
skips both later steps. `ScopeError::UseAndRelease` retains both failures
if the work and cleanup fail. The body can return a different error type,
including the result of a nested scope. Use individual operations when the
handle has to remain live across separate callbacks.

## Base services

The first column uses the existing `Service` names. These are dependency
boundaries, not a list of processes to start. The operations describe the
target contracts, not Rust methods assumed to exist. Each row can be
implemented and tested without choosing how another row runs.

Start with the [system simulation](crates/console-program-contract/tests/the_system/main.rs).
It supplies the [service traits and effects](crates/console-program-contract/src/services/mod.rs)
for a [startup sequence](crates/console-core-state-machine-startup/src/startup.rs)
and a [controller](crates/console-core-state-machine-control/src/control.rs) switching
between computers. The [worker replacement test](crates/console-program-contract/tests/the_system/jobs.rs)
drives an [assignment](crates/console-core-state-machine-assignment/src/assignment.rs)
through a lost worker and a lost publication reply.
The [replica effects](crates/console-program-contract/src/replication.rs) drive
the [handoff machine](crates/console-core-state-machine-handoff/src/handoff.rs).
The [replica tests](crates/console-program-contract/tests/the_replicas.rs) supply
an in-memory pair of devices, not a network transport. The
[publication feed](crates/console-core-state-machine-feed/src/feed.rs) keeps a
durable cursor apart from a fragment and retires one full subscriber. The
[admission machine](crates/console-core-state-machine-admission/src/admission.rs)
records work before resume runs it. A
[registration stack](crates/console-core-state-machine-registration/src/registration.rs)
reveals the previous grant when the latest one closes. A
[prompt](crates/console-core-state-machine-prompt/src/prompt.rs) treats a correction
as the next input. The system simulation drives those four through
event subscriptions and publication, work submission and recovery, grants
and `Terminal`.

### Execution and communication

| Service | Requests | Observable contract |
| --- | --- | --- |
| `Process` | Run, stream, start supervised work, interrupt, launch independently | A launch has a distinct identity and declared lifetime. Return exit or launch failure. Settle and reap supervised children on owner exit. An interrupt cannot reach a reused identity. |
| `Events` | Subscribe, publish, wait, withdraw | Preserve ordered edges. A durable change advances that subscriber's cursor. A fragment cannot advance the cursor or be replayed. Bound each subscriber's lag on its own; overflow retires that subscriber and leaves the log and the others intact. Register before replay. A missing record is a gap, not a shorter log. Only replace observations explicitly declared replaceable. A wake racing with a wait stays pending. |
| `Clock` | Read elapsed time, wall time or a calendar date; schedule or cancel a deadline | Measure intervals on a monotonic clock with a stated sleep policy. A wall-clock correction cannot repeat a deadline. Calendar conversion uses an explicit zone and reports ambiguous or missing local times. |
| `Compute` | Evaluate a calculation over named inputs with a resource limit | Return a result satisfying its precision and ordering rules or a failure. Attempts have private scratch space. Changing processor or retrying cannot publish an external change. |
| `Console` | Print or stream output; report diagnostics | Preserve order per stream and expose a closed or blocked sink. Diagnostics go through `console-core-logging`. Upload requires separate permission. |
| `Terminal` | Prompt, read input, attach or resize an interactive session | Address the granted session. Distinguish a choice, a cancellation, the end of input, and a correction. A correction is the next input and leaves the prompt open. A late answer cannot reopen a settled prompt. A disconnected terminal cannot silently answer a prompt. |

### Who owns each observation

The [job lifecycle](crates/console-program-contract/src/background_job/lifecycle.rs)
accepts a completion for one invocation. The
[Linux provider](crates/console-operating-system-linux-background-job/src/queue/settlement.rs)
records the receipt and resulting queue intent together before updating either
view. Recovery finishes that publication under the records lock before admitting
more work. An older invocation cannot publish over its replacement.

The [desktop observation](crates/console-program-contract/src/services/desktop/observation.rs)
binds windows, workspaces, outputs and focus to one generation and revision.
Each reader checks its own cursor. The Linux relay shares a capture among
readers and translates changes for legacy listeners. The bar uses its own
configured surface size for drawing.

The [session relay](crates/console-device-events-service/src/observations.rs)
subscribes to the current D-Bus owner of each service. Playback and bell
updates are replaceable observations. At admission and after a gap, read
the current properties or inbox summary. A newer complete update supersedes
an outstanding read. Owner changes and incomplete updates invalidate the
observation. The bell receives only the waiting count, critical flag and
effective quiet setting. The detailed panel reads the private inbox.

### Execution capacity and lifetime

The [execution provider](crates/console-core-concurrency/src/lib.rs)
supplies the parallelism limit and permission to use scoped host threads.
Film decoding passes that provider to each codec. The opened
[film](crates/console-media-film-decoding/src/lib.rs) owns the source and indexes
used by the picture, subtitle and soundtrack readers. Standalone audio
keeps its streaming reader.

An existing worker can run a synchronous platform effect directly. The
[event transport](crates/console-device-events-transport/src/lib.rs) uses a hosted
runtime for asynchronous socket work. Its driver waits for readiness,
interrupts work on cancellation and joins before releasing the scope.

### Replacing a service with clients waiting

The supervisor owns one [route](crates/console-kernel/src/interprocess_communication/supervised.rs)
per authorized client. A route survives replacement of the process that
serves it. Within a boot the kernel assigns increasing process IDs. A direct
call binds its ticket to the client, the service process, its endpoint and
the client's request number. The dispatcher supplies the authenticated
caller. The handle table verifies both ends on each delivery. A busy queue
leaves the request number and credit available for retry.

On exit, settle each pending call once and close both endpoints. Keep each
receipt until its owner claims it. A newer process may bind before that
claim, but the client must claim before submitting again. After withdrawal
the supervisor cannot issue fresh endpoints on the route. An old reply or
exit cannot affect a replacement. A peer-exit receipt says nothing about
whether an external effect happened. Retry a mutation with its original
operation identity and recover the authoritative result first.

For a device, report a retryable failure only after successful cleanup.
Stop submissions, reset the device, disable bus mastering, verify retirement
and retain the old buffers until safe reuse. Treat uncertain cleanup as a
terminal fault. The [QEMU exercise](os_design.md#replacing-a-network-service)
checks the direct path. Queued transport and devices that require address
translation need their own retirement evidence.

### Data and connectivity

| Service | Requests | Observable contract |
| --- | --- | --- |
| `FileSystem` | List, open, read a version, create, save, rename, watch, place, trash, restore, delete | Resolve identities within the grant. Commit a change set together or leave the previous version visible. Watch loss requires a rescan. A detached volume is not an empty directory. |
| `BlockDevice` | Inspect geometry, read or write ranges, flush, release | Check the entire range and report incomplete I/O. Distinguish completion from durability. A successful flush covers the promised preceding writes. Removal retires the device generation. |
| `Configuration` | Read, conditionally replace or observe a scoped setting | Return its revision. Distinguish absent from unreadable. Reject a stale replacement. A failed update leaves the last committed value available. |
| `Network` | Observe connectivity, resolve a name, listen, connect, exchange bytes or datagrams, close | Restrict endpoints and bound pending traffic. Report partial progress, peer closure and interruption. A successful send proves neither application receipt nor durable storage. |
| `Bluetooth` | Discover, pair, connect a profile, disconnect, forget | Report peer identity, consent and actual profile readiness separately. A radio pairing grants no library access. |

### People, sessions and devices

| Service | Requests | Observable contract |
| --- | --- | --- |
| `Session` | Authenticate, lock, unlock, switch, checkpoint, restore, log out | Bind grants and saved state to the person and session. Restore only compatible checkpoints. Reobserve devices and live permissions before resuming work. |
| `Power` | Observe battery, power source and limits; change policy, suspend, hibernate, shut down | Report what took effect. [Hibernation](crates/console-operating-system-sleep/src/lib.rs) is committed only after the complete target and record are durable. Relaunching apps does not restore a live session. |
| `Input` | Attach, route or capture input, change a profile, release | Preserve press and release order per source. Focus loss or disconnect ends captures and resolves held inputs. Injection requires a separate grant. |
| `Display` | Observe outputs, configure, present, capture | Return actual modes and presentation or discard for the submitted frame. Release buffers only after use ends. Screen capture needs its own grant. |
| `Compositor` | Create and place surfaces, change focus or workspace, observe layout | Apply changes to live surface identities. Report actual focus and layout. Replacing a surface cannot inherit commands for the old one. |
| `Panels` | Open, update, focus, dismiss | Identify the presentation. Report shown, refused or closed. A reply for a dismissed panel cannot reopen it. |
| `Clipboard` | Offer formats, request one, withdraw | Bind reads to the selected offer and session. Report a superseded offer. Transferring a file reference cannot widen access. |
| `Notifications` | Post, replace, dismiss, receive an action | Address an authorized session and stable notice. Posting does not imply the person saw it. An action targets the originating operation once. |
| `Audio` | Select a route, play, capture, adjust levels, drain or stop | Negotiate a format and report actual routing, progress, underrun or loss. Recording requires its own grant. Drained and discarded buffers have different outcomes. |
| `MediaPlayer` | Select content, play, pause, seek, observe the queue | Report the active item, playback state and confirmed position. Ignore completions for a replaced item. Playback control grants no access to unrelated media. |

On Linux, [panel placement](crates/console-panel-user-interface/src/handoff.rs)
keeps settings, updates, task management, input mapping, clipboard and
notifications in their own processes. The resident host checks placement
again before accepting a card. A private panel's frames stay out of the
shared cache. The [clipboard reader](crates/console-clipboard-service/src/main.rs)
can read the current selection without acquiring the watcher's history
store. Separate processes still run under the same desktop account, so
these choices alone supply no filesystem or device access restrictions.

### Responsibilities behind the services

Some dependencies already have narrower contracts. Others are needed to
deliver the promises above. Keep them at the owner that uses them. For
example, a camera is not a display capture, and a work queue is not a
network socket. Neither calls for a new variant on every program effect.

| Owner | Request and guarantee |
| --- | --- |
| Identity and grants | Establish a principal, confirm a peer, derive narrower authority, revoke descendants and report the effective scope. The latest open registration of a name is the grant in force. Closing it reveals the previous open registration, and the stored grant is the value captured at registration. Secret storage permits use by the named principal without exposing key material to callers. |
| Library and storage | Resolve visible collections, query versions and placements, reserve capacity, synchronize, verify, repair and restore. Return the versions actually recoverable and which device is responsible for each. |
| Work queue | Accept, route, observe, cancel and recover operations. Accepting records the operation before an attempt runs. The same operation is the same admission. A wake only reports that admitted work is waiting. Resume starts or joins the attempt. Interrupt withdraws the running attempt and leaves the admission. Restoring a process fails a running attempt instead of replaying it. The worker can compute a result; only the service owning the destination can publish it. |
| Software and application selection | Resolve a document type to an allowed handler, verify and install an immutable [software closure](crates/console-operating-system-consoleos-software/src/lib.rs), activate or roll back a generation. Keep running and recovery generations reachable. Opening a document delegates only the requested access. |
| Resource accounting | Supply the [processor budget](crates/console-operating-system-processor-budget/src/lib.rs), memory and storage limits, [usage](crates/console-operating-system-resource-usage/src/lib.rs) and pressure events. A measurement is not a reservation. Release a charge only when its resource is free. |
| Appearance and language | Resolve locale, time zone, palette, scale, text direction, fonts and fallback for a session. Return the chosen resources and invalidate affected layouts when they change. |
| Camera and sensors | Enumerate permitted sources, negotiate format and rate, start and stop observation. Timestamp samples, report gaps and end delivery on revocation or removal. |
| Diagnostics and recovery | Record a scoped failure and its operation, retain bounded local evidence, and report delivery separately. A reporting failure cannot replace the original failure. |

## One library across computers

### Pairing and authority

Pairing answers “is this the same computer?” The collection owner decides which files to
share. The work service decides which requests a peer can accept. Apps see
the intersection of those grants with their own. A laptop can build a
project without seeing the rest of the handheld's library.

| State and event | Next state | Effects |
| --- | --- | --- |
| Unknown peer discovered | Awaiting confirmation | Present both identities. Disclose no library entries. |
| Both confirm | Paired, no shared scope | Persist the relationship and request the person's sharing choices. |
| Confirmation declined | Unpaired | Discard the pending exchange. |
| Grant accepted | Sharing that scope | Exchange only authorized entries, service offers and queue positions. |
| Connection lost | Offline with last observation | Mark availability stale. Keep permitted local work and pending changes. |
| Peer returns | Checking identity and grants | Reauthenticate, refresh scope and reconcile from confirmed positions before dispatch. |
| Grant revoked or device forgotten | Scope withdrawn | Stop new access, withdraw outstanding delegation and reject stale replies. Preserve unsynced edits for authorized recovery. |

Revocation takes effect at the enforcing owner. A disconnected computer
cannot learn a new decision until it reconnects. The
[scope gate](crates/console-program-contract/src/sharing.rs) queues a write the
current grant still allows and releases it only after reconnect reports that
grant is live. Offline use needs an explicit grant covering that use. Where
immediate revocation is required, require online authorization. Forgetting a
peer cannot recall bytes already disclosed to it.

### Identity, saving and synchronization

Use the originating filesystem identity together with its
[file ID](crates/console-operating-system-consoleos-file-versions/src/lib.rs). A replica carries that
pair even when its local store assigns a different physical address. Moving
the file does not require the original machine to stay online. Names can
change or collide. A name search returns all visible matches. A retired ID
cannot be reassigned.

A version names immutable content and its ancestry. A save names the base
version the editor read. The local store commits the bytes, new head,
operation receipt and outstanding sync obligation together before reporting
`Saved`. An offline save to a temporary copy has exactly the same protection
as a save to a permanent one.

Track the local role (`temporary` or `responsible`), pins and sync progress
independently. A pinned copy can be behind, and a temporary one can hold the
only saved edit. Removing a pin never releases responsibility for a file.
The [save machine](crates/console-program-contract/src/save.rs) owns the local head.
The [sync machine](crates/console-program-contract/src/sync.rs) tracks confirmations
per peer and version and asks the save machine to publish incoming changes.
On restart, supply the save service's current local head and the requested
peer's confirmation. Only an exact match of peer and local lineage resumes
an earlier comparison. When immediate parents cannot establish ancestry,
the provider supplies verified parent records nearest first for each head.
Missing links keep the copy protected and allow another comparison.

| State and event | Next state | Effects |
| --- | --- | --- |
| Known head, save requested | Saving against that head | Commit locally with the expected version and operation ID. |
| Commit confirmed | Saved locally, pending sync where shared | Return the version. Schedule exchange with authorized peers. |
| Commit refused or out of space | Previous head, edit still unsaved | Return the reason and preserve the editor's draft. |
| Commit reply lost | Checking the save | Query the local receipt under the same operation ID before reporting success or failure. |
| Change notice, reconnect, resume or periodic sync due | Comparing versions | Exchange heads and outstanding changes in both directions. Resume missing verified ranges. |
| One head descends from the other | Updating the older replica | Stage and verify missing content. Publish only against the expected old head, then acknowledge durable storage. |
| Independent edits, including deletion against an edit | Conflict | Preserve both histories. Request a merge or a choice. Never pick a winner by wall time. |
| Matching durable acknowledgement | Confirmed for that peer and version | Advance only that peer's confirmed position. Keep newer edits pending. |
| Transfer interrupted or verification failed | Pending sync or repair | Keep the last readable version. Resume on an eligible opportunity or report damage. |

The scheduler supplies periodic opportunities while peers are reachable
and have budget. An explicit refresh need not wait for the next one. A
write on either device during an exchange schedules a further comparison.
Following [storage checks](os_design.md#storage-checks), verification and
repair identify the exact replica and version, not just the file.

### Temporary placement and space pressure

The source retains responsibility. The destination's placement machine
decides whether bytes must stay on this computer. It can release them
without asking the sync machine to delete anything on another computer.

| State and event | Next state | Effects |
| --- | --- | --- |
| Remote only, keep temporarily requested | Fetching | Reserve space and fetch the requested version into private storage. |
| Verified local commit | Resident | Report offline availability and subscribe to changes in both directions within the grants. |
| Fetch fails | Remote only | Release staging space and report the failure. Keep the library entry. |
| Resident, space needed | Checking temporary copies first | Ask for retention evidence for the exact local version. Skip protected copies. |
| Eligible, evidence confirmed | Releasing | Request conditional removal against the observed version and placement generation. |
| Conditions changed or evidence unavailable | Resident | Keep the bytes and consider another candidate. |
| Removal committed | Remote only | Stop background fetching and report the space actually freed. |

The destination may drop bytes only when all of the following hold at the
point of removal:

- This is still the same temporary placement and version, with no pin,
  active reader, writer, pending save, unsynced change or unresolved conflict.
- A different authorized store has verified and durably committed that
  version and accepted responsibility for retaining it. A completed upload,
  an old acknowledgement or two caches pointing at each other cannot suffice.
- The retention promise still covers removal. The responsible store cannot
  release its obligation concurrently. If validity is uncertain, keep the
  bytes until the stores reconcile.

The placement owner checks those conditions and retires the local copy in
one conditional change. An intervening edit, pin or change of responsibility
invalidates the decision. Another version may share the same blocks, so
removal can free less than the file size. Keep the library entry and remote location.
Opening it again fetches the requested version or reports that the device
holding it is unavailable. Background sync must not immediately refill a
reclaimed copy. If nothing is safe to release, report insufficient space.

### Moving responsibility

The move owner keeps a durable record keyed by operation, file, expected
version, source and destination. The source stays responsible until the
destination accepts responsibility. Temporary overlap is safe. A gap is not.

| State and event | Next state | Effects |
| --- | --- | --- |
| Move requested | Preparing | Check grants, pin and version. Reserve space at the destination. |
| Destination ready | Transferring | Copy missing ranges, verify and ask the destination to commit the version and retention receipt together. |
| Destination refuses or verification fails | Source retained | Report why. Release private staging space, never the source. |
| Reply lost or owner restarted | Reconciling | Ask for the recorded outcome under the same operation ID. Do not infer success from the presence of bytes. |
| Matching durable receipt | Releasing source | Conditionally remove that source placement and record the result. Preserve the library identity. |
| Source edited, pinned, busy or no longer authorized | Destination committed, source retained | Report the outstanding reason. Reconcile edits or wait for explicit release. Never remove a newer version. |
| Source release confirmed | Moved | Return the destination and version. A repeated request returns the same receipt. |

Before destination commit, cancellation can withdraw the transfer. If commit
raced cancellation, recover its outcome first. After commit, stopping cleanup
leaves both placements visible until resolved. Reversing a completed move is
a new move. No phase issues a library delete.

## Recovering a user environment

The [backup contract](crates/console-program-contract/src/services/backup.rs)
binds capture to a selected source and a fresh destination. The provider
owns one private stage. Flush it and reopen it. Only a matching byte count
and SHA-256 digest permit publication. Check drive authority again before
the rename. On refusal, interruption or storage failure preserve the last
verified generation. Resolve a lost publication reply by reopening the
same generation. A schedule or an incomplete stage proves no durability.

Restore requires a separate target grant. Verify before extraction, check
the bytes consumed during extraction, then publish to an unoccupied file
or a fresh installation. A backup grants no right to replace boot code,
reassign an account or start an application. The [replacement-disk
trace](docs/document-recovery.md) gives the provider limits and commands.

## Work that outlives the requesting computer

The shared queue belongs to the person within the granted scope. A job
queued only on the handheld cannot run elsewhere while the handheld sleeps.
Show that distinction until an independently available owner has durably
accepted the job and can reach its inputs without the requester.

| State and event | Next state | Effects |
| --- | --- | --- |
| Submitted | Recording | Persist the operation, immutable input versions, limited grants, budget and result destination. |
| Recorded, no eligible worker | Queued | Report where the record lives. Reconsider on availability, grant or budget changes. |
| Eligible worker accepts | Running an attempt | Delegate only the needed inputs and computation. Reserve capacity for foreground work. |
| Worker lost or attempt expires | Queued for retry or checking outcome | Retire the attempt. Retry isolated work within budget. Query the owner of any possible external change. |
| Current result verified | Publishing | Ask the destination owner to validate authority and commit the change with its own stable publication ID. |
| Publication confirmed | Complete | Persist the result and notify the active authorized session. A returning requester reads the same outcome. |
| Cancel requested | Withdrawing or reconciling | Stop further attempts. Resolve any publication race before reporting withdrawn or already committed. |
| Permanent refusal or retries exhausted | Failed | Return the cause and preserve any known committed result. Release reservations after cleanup. |

Ignore duplicate and superseded completions. A transport withdrawal settles
that message, not a mutation already received by another service. Follow the
[cross-device effect rules](os_design.md#cross-device-effects): a receiver
that cannot recognize a repeated mutation must establish its outcome before
any retry. Placement may change latency, never authority or result semantics.

## What a backend must supply

A hosted backend can delegate these operations to its host. A native one
must provide them through the [machine primitives](os_design.md#primitive-machine-model)
and drivers. An application never has to implement a second protocol because
the provider lives on another computer.

| Boundary | Minimum guarantee |
| --- | --- |
| Boot and recovery | Select a complete trusted generation, supply initial grants and budgets, and distinguish cold start, valid restoration and a failed recovery. Keep a recoverable generation through activation. |
| Execution and scheduling | Start an isolated context with explicit inputs. Park, wake, preempt, supervise and stop it. State progress bounds and assumptions. Contain faults to the responsible context. |
| Authority | Resolve handles in the caller's scope, check type and rights before use, attenuate on transfer and revoke derived rights including in-flight grants. No ambient lookup grants access. |
| Memory | Allocate, map, share, seal and release checked ranges. Exclude writable aliases of executable memory. Prevent reuse until all access has ended and old contents are inaccessible. |
| Channels and waits | Supply bounded send, receive, reply, readiness and withdrawal. Transfer ownership and charges together. Settle each message exactly once as delivered or withdrawn. |
| Budgets | Bound work, storage, buffers and peer exposure within delegated shares. Reject overcommit before mutation. Retain charges during teardown. |
| Time and randomness | Supply monotonic observations, civil time, deadlines and fresh random bytes on request. Report unavailable sources. Tests can supply recorded inputs. |
| Persistence | Supply scoped records or ranges, conditional atomic publication, flush and recovery. Recover the committed version and receipt together. Never claim durability from a buffered write. |
| Connectivity | Supply bounded packet or stream transport, peer authentication and protected sessions. Report interruptions and readiness. Service owners decide what may cross a connection. |
| Devices | Enumerate granted devices, negotiate capabilities, submit work, deliver interrupts and retire generations. Restrict device memory access and confirm release before reuse. A driver restart alone proves no device reset. |

Combining operations for speed must preserve required protection domains
as well as the grants, charges, cancellation and results of the separate
operations.

## Acceptance traces

For single-machine tests, start with the [ConsoleOS acceptance cases](docs/consoleos-acceptance.md).
They connect everyday actions to native kernel checks and spell out what
still needs a running desktop or a physical device.

Replay the decisions with supplied observations, then run the same scenarios
against providers. Interrupt a durable change on either side of publication
and reopen through the ordinary service. The library, scope, and move traces
are replayed in `crates/console-program-contract/tests/the_library.rs`. The worker
replacement trace is replayed in
`crates/console-program-contract/tests/the_system/jobs.rs`. A trace not named
there is still a criterion, not a claim of coverage.

- Pair two computers. A granted app sees the shared collection, a different
  app sees nothing, and an unrelated collection stays private. Revoke the
  grant while offline and reconnect. No queued write bypasses the new scope.
- Keep a handheld document temporarily on a laptop. Edit on the handheld and
  let a periodic exchange update the laptop. Disconnect, edit on the laptop,
  save, restart and fill the disk. The laptop still opens its edit. Deliver
  the old acknowledgement. It still opens the edit.
- Reconnect and confirm the handheld can reopen the new version after
  restart. Apply pressure again. The laptop releases the temporary bytes
  before protected data. Its library still lists the file. Reopen and compare
  the bytes. Repeat with a pin racing removal and with no other durable copy.
- Edit offline on both devices. Reconnect in either order. Both versions
  remain readable until resolution. Neither is a space-pressure candidate.
- Move a file and lose the destination reply. Restart the source, recover the
  receipt and finish the move. The same ID opens on the laptop with the
  handheld offline. Repeat with a full destination and with a later source
  edit. Neither case loses the source edit or reports a completed move.
- Submit a build, wait for independent acceptance and suspend the requester.
  Replace a disconnected worker, then deliver both results and lose the
  publication reply. The active session sees one published result. On wake
  the requester sees the same result, without publishing again.
