# A machine model for cheap execution objects

The [kernel security laws](#kernel-security-laws) and
[service guarantees](os_contracts.md#guarantees-for-every-transition)
are requirements for applications, operating system services and the kernel
itself. The next native milestone is
[protection-domain separation](#native-protection-domain-separation).
The mechanisms and experiments below describe how far the implementation
meets them and which questions remain open.

Start with the [Console service contracts](os_contracts.md) for what a
program can ask of any backend, including how paired computers share
[files](os_contracts.md#one-library-across-computers) and
[work](os_contracts.md#work-that-outlives-the-requesting-computer).
This note asks what the machine underneath must guarantee.

For the tasks people need the machine to support, see the
[feature catalog](os-design.md#find-a-task). It covers the operating
system, browser, applications and communication with people and devices.

**Application goal.** Implement a recurring decision once and let every
interface that needs it use the same rule.
[Shared application behaviour](#shared-application-behaviour) gives the
examples and checks.

## The question

Zircon and seL4 established that a capability-and-object foundation is
implementable, machine-checkable, and shippable. BEAM established that millions
of independently scheduled, independently failing execution objects are
practical when isolation is enforced by a runtime rather than by hardware.
Neither answers the other's question. This note is about the join:

> Can the fundamental execution object be made cheap enough, stackless enough,
> dynamically composable enough, and resource-accountable enough that "actor"
> becomes a native machine abstraction, without requiring every actor to be a
> hardware protection domain?

Cheap is the operative word, and it decomposes into three separately
measurable costs: the footprint of a parked execution context, the cost of
manipulating authority, and the cost of accounting for resources in flight.

## Non-goals

Stating these first, because most objections to a design like this are
objections to a workload no one chose.

- **Not competing at line-rate packet forwarding.** The performance arguments
  against layered network services assume a datacenter forwarding workload. If
  that is the target, this design loses to kernel bypass and should not be
  attempted.
- **Not a general-purpose host for third-party binaries.** Fusion under an
  authority constraint puts a compiler in the trusted base, and a verified
  toolchain cannot ingest code it did not produce. Singularity hit this. It is
  an architectural entailment, not an ecosystem complaint, and it is accepted
  here rather than worked around.
- **Not POSIX.** Compatibility, if it is ever wanted, is a service built above
  the model, and it will be slow.
- **Not "BEAM implemented by the kernel."** The kernel supplies mechanism. The
  runtime supplies actor semantics. Collapsing the two was the original mistake.
- **Generic device restoration.** Each driver supplies its recovery protocol.
  The kernel keeps the old owner's resources charged and isolated until
  the driver establishes that outstanding access has stopped.

## Invariants

What the machine must guarantee, before any mechanism is chosen.

**I1 — Confinement is capability-determined.** An execution context can name
only what it was given at spawn, what it created, and what was explicitly
transferred to it. There is no global registry and no ambient name that
resolves to authority.

**I2 — Exhaustion is quota-determined, and separately.** Holding a capability
entitles a context to *address* a resource, never to *consume* an unbounded
quantity of it. Confinement and exhaustion are different threats and are
answered by different mechanisms; neither substitutes for the other.

**I3 — One service owns each mutable object.** Another service cannot retain
a readable or writable alias while the owner can change those bytes. Grant
a specific operation, send an independent snapshot or move exclusive
ownership. Each grant has a named issuer, a recorded derivation and a limit
on the rights delegated. See [service state and data movement](#service-state-and-data-movement).

**I4 — Every in-flight message has exactly one accountable owner at every
instant.** Ownership transfers at a defined point, and there is no interval in
which a message is charged to no one or to both parties.

**I5 — Exposure to any single peer is bounded.** No peer can pin more than a
declared window of another context's resources. Sender-pays accounting without
this invariant lets a slow or hostile receiver exhaust its sender.

**I6 — Cancellation is total.** Any operation that can block can be withdrawn,
and the outcome is always *delivered* or *withdrawn*. An indeterminate outcome
is a defect in the model, not a case to be handled by callers.

**I7 — A parked context's footprint is independent of the depth of the
computation it was executing when it parked.** This is the load-bearing
invariant for density. It states the requirement without choosing the mechanism
(see Fork 1).

**I8 — Budgets are shares of a parent's budget.** The spawn tree is the
accounting tree; the root budget is the machine. Absolute quotas are rejected:
they are either over-provisioned or they fail under legitimate load, and a
dynamic reallocator is itself a context needing a budget.

**I9 — Fusion may not collapse an authority boundary the capability graph does
not already permit collapsing, and every fusion decision is emitted as an
artifact checkable against that graph by a verifier smaller than the compiler.**
Without this, a bug in an optimizer pass is a privilege escalation.

**I10 — Device-initiated memory access is inside the protection model.** A
driver's DMA reach is a capability subject to the same graph as CPU-initiated
access. A bus-mastering device outside the graph makes every other invariant
decorative.

**I11 — Revocation is a common-path operation.** Dynamic instantiation implies
capability churn implies revocation churn. Its cost is budgeted like any other
frequent operation, not treated as an exceptional path.

## Service state and data movement

Design a service around the state it owns. Give the caller a typed command
and a typed outcome. The owning service validates input against its schema
and decides the transition. An editor can request a change to a document.
It cannot write the filesystem's pending transaction or the driver's queue.

| Need | Contract | What crosses the boundary |
| --- | --- | --- |
| The caller needs a result | Ask the owner to perform the operation | Bounded command and reply |
| Both peers need independent values | Copy a snapshot and validate the private copy | Bounded bytes, charged to the appropriate owner on each side |
| Only the recipient needs a large mutable object | Transfer exclusive ownership once the backend can prove withdrawal | A fresh grant, with no remaining source access |

Prefer the first row. Keep process memory private. Share schema definitions
and implementation code. Validate the exact bytes that will be used. A
read-only mapping on one side leaves a race if another party or a device
can still write. Existing shared mappings and benchmark queues are
experiments with separate obligations. They do not qualify as private
service state.

A protected move needs a defined transfer point. Before acceptance, refusal
leaves the sender's access and charges intact. During withdrawal the current
owner pays for inaccessible pages. Block new accesses, retire every old CPU
and device mapping and wait for authenticated invalidation and drain
acknowledgements for this generation. Only then may a single transition
transfer the charge and grant the receiver access to the authorized bytes.
If evidence is late, return a bounded failure and quarantine the pages under
the current charge. Reject stale acknowledgements. Erase unrelated data
before exposure and clear pages before reuse for a different object.

The backend chooses how to enforce these rules. Direct delivery must preserve
the same authenticated principals, private memory, operation, ordering,
revocation, credit and terminal outcome as queued delivery. A CPU privilege
level alone cannot establish those properties. Keep the existing protection
domains until an alternative passes the same tests and its implementation
can be related to the verified model.

The [ownership measurements](crates/console-operating-system-consoleos/isolation.md#when-does-a-private-copy-pay-for-itself)
explain the order of work. For a one-byte change in a 64 KiB object, two
local copies took 2.54 µs per round trip. A command to the owner took
0.15 µs. A Rust move within one process also took 0.15 µs. This leaves the
cost of cross-process page retirement unmeasured.

After binding the endpoints, a pinned `just kernel-ipc-benchmark tcg` run
measured 27.05 µs for direct delivery between private processes and
36.47 µs queued. The control handoffs took 17.52 µs with a shared address
space and 17.54 µs with private address spaces. These medians of seven
trial means measure emulated packet exchanges. Both routes used the
supervisor. Document writes were verified separately in `just kernel-session`.
Remeasure on hardware before attributing any cost to privilege changes.

The first implementation applies this rule to document commands. Keep
the queued read revocation point, compare the direct and queued write
transitions, then extend the checks to other service pairs. Defer a general
page transfer API until withdrawal and failure recovery work on the target
hardware.

## Kernel security laws

**Every effect must be authorized. Every resource must have an accountable
owner. Every operation must have a bounded lifetime and cost. Every state
transition must preserve these guarantees, including during failure and
recovery.**

> **Privilege must be justified by necessity.** Every responsibility that
> can be safely implemented outside the kernel should execute in an
> independently isolated and accountable protection domain.

> **Dependencies must be minimal and explicit.** Each operation must
> declare only the capabilities it directly requires. The provider owns
> its implementation dependencies. Supplying one capability must never
> implicitly supply unrelated authority.

The kernel is a program subject to the same six guarantees as any
application. Its special responsibility is to enforce the boundaries that
other programs rely on. For each operation retained in the kernel, name the
invariant that a less privileged implementation could violate and explain
why a narrower capability would be insufficient. Apply that test to existing
code and dependencies as well as additions.

For example, the kernel must control page table updates to prevent a
process from mapping another process's private pages. It has no need to
interpret a filesystem record to enforce that rule. An internal worker
that retires a mapping after the caller exits can act only on the recorded
mapping under teardown. Its work needs a budget and a deadline. If the
deadline expires, report failure and keep the pages isolated and charged
until they are safe to reuse.

Keep the code trusted by the whole machine small. The kernel checks grants,
isolates memory, accounts for resources, schedules work and mediates IPC.
Applications and services interpret JPEG, PDF, filesystem formats and video
codecs. They negotiate HTTP and decide Bluetooth pairing. A malformed file
should fail in its reader's budget and protection domain. A device grant
permits only the specified transfers, regardless of the format of the bytes.

The [architecture checks](crates/console-development-architecture/tests/dependency_ownership.rs)
review the kernel's transitive runtime packages and check the firmware's
separate dependency graph. The [browser walkthrough](crates/console-browser-site-isolation/src/walkthrough.rs)
runs on the host. The firmware preview presents the frame produced by the
user task. The kernel transports opaque request and operation identifiers.
ConsoleOS owns document review, publication, file versions, program admission
and software generations. The network service owns connection admission and
the isolated LAN protocols.

The firmware still links the network service and the durable storage
provider into its privileged image. The storage task runs in ring 3. The
supervisor still invokes the publication provider and drives the disk.
These privileged paths remain open work for the
[next milestone](#native-protection-domain-separation).

For every admitted boot state and every sequence of requests, interrupts,
and completions allowed by the threat model, the kernel's observable effects
must be permitted by the specification. Untrusted inputs include arbitrary
handle values and buffer ranges, and the delivery order of outstanding events.
The specification supplies the authority and accounting rules independently of
the Rust code that carries them out.

```text
Init(state)                                  => Invariant(state)
Invariant(before) and Step(before, request) = (after, reply, effects)
  => Invariant(after) and SpecAllows(before, request, after, reply, effects)
```

The first condition establishes the invariant. The second preserves it for
each step. Together they establish the safety claim for arbitrary sequences
within the proved state and transition model. Confidentiality compares two
runs, and progress needs an explicit bound and scheduling assumptions.

### Fault containment

For every admitted state and every untrusted input or event allowed by the
machine model, the kernel must complete a valid transition, reject the input
without changing protected state, or contain the fault to the responsible
execution context or device. A fault from a user instruction must leave the
kernel able to schedule unrelated contexts. An external completion may
arrive late, repeat, or contain arbitrary bits. Acceptance requires a live
operation and the authority to complete it.

The claim is relative to the machine model. Its proof obligations include
the processor's privilege checks, interrupt entry and return, memory
ownership, and the behavior promised by each device and driver interface.
A kernel-wide claim requires evidence for all those parts and their
composition. The native scheduling milestone supplies the evidence below.

### Authority and delegation

- **Local lookup.** A handle value resolves using only the kernel-established
  caller's live table. Resolving a handle and checking its object type and
  rights precede every effect on the object.
- **Attenuation.** A successful `share` retains the source and adds one fresh
  recipient-local handle to the same object. The source must have `Duplicate`
  and `Transfer`, the target must be a live process named by a `Grant` handle,
  and the new rights must be a subset of the source rights. The derivation
  links the copy to the source even if the copy is later sent through a channel.
  Executable replacement has its own authorization rule and seals writes on
  all aliases before granting execute access.
- **Revocation.** Once revocation takes effect, a strict descendant can no
  longer authorize an operation, including a descendant in an undelivered
  message. The source and unrelated authority remain usable. Any physical
  resources awaiting teardown stay reserved and charged until teardown finishes.

### Memory and device access

- A CPU mapping reaches pages covered by a live grant and uses only its
  permissions. User-provided ranges are checked in full before a copy commits.
  Executable user pages are unwritable.
- A DMA mapping names a specific authorized requester, physical range, access
  mode, and lifetime. Reuse requires device access to stop and matching
  invalidations for CPU and device translations. A reused page contains only
  zeroes or the new owner's data. A stale completion cannot retire a new grant.

### Accounting, cancellation, and progress

- A transition that rejects a request before accepting it preserves handles,
  queues, grants, charges, and allocation state. For requests already in
  flight, errors and cancellation follow the operation's specified lifecycle.
- Every live resource has one accountable owner. The sum of a job's own
  charges and the shares it has delegated fits within its share. Receipt and
  withdrawal settle an in-flight message once, with its charge moving or
  returning in the same step. A refund deducts exactly its charge. A refund
  greater than the recorded charge reports an accounting error and preserves
  the balance. A peer can retain at most its configured window.
- The scheduler supplies a bound on how long an admitted, continuously
  runnable context waits. State the bound in dispatches and specify the
  preemption and interrupt assumptions needed to turn it into elapsed time.
  Charge work such as revocation slices to a declared budget.
- Bound each turn's work and the whole operation, including retries, waiting
  and cleanup. State the unit and the enforcing mechanism for each bound.
  A deadline needs a driver that can wake independently of the provider.
  A timeout ends permission to deliver a result. Resources still reachable
  by a device remain charged and quarantined until safe retirement.

### Confidentiality

The [privacy contract](os_contracts.md#privacy-of-every-effect) also limits
authorized disclosures. At every boundary identify which observer can learn
each fact, including from enumeration, error details, stable identifiers and
diagnostic records. A privileged provider must preserve the identity of the
initiating context across delegation. Keep grants and operation identities
local to their protection domains. The kernel supplies isolation and
revocation. Services interpret data categories, mediate disclosures and
explain them to the person. The kernel has no need to inspect traffic or
maintain a central browsing history.

Start two runs with equal state visible to a chosen process and arbitrary
differences in state it lacks authority to read. Give the observer the same
inputs in both runs and compare its observations. The traces must agree up to
explicitly authorized disclosures. The first target includes returned data,
errors, and handles in its observation model. Including elapsed time or cache
state requires a hardware and scheduling model for those channels.

### Correspondence with the running kernel

Relate concrete boot state and each concrete transition to the specification.
The trap entry must bind the call to the running context. The unsafe code and
assembly must preserve the memory and control-flow assumptions used by the
Rust proofs. Page-table and IOMMU claims depend on the modeled hardware and
its translation-cache behavior. State which compiler, firmware, and device
behavior the claim trusts. A claim about the generated binary requires
evidence that it implements the verified code. The same correspondence rule
applies when a verified fusion artifact changes the execution path (I9).

Kani harnesses use symbolic inputs and bounded execution. Cover checks show
which expected cases are reachable within those bounds. Existing evidence
covers different parts of the laws, including
[rights checks](crates/console-kernel-handles/proofs/authority.rs),
[handle-table tests](crates/console-kernel-handles/src/tests.rs),
[memory reuse](crates/console-kernel-handles/proofs/security_laws.rs),
[accounting](crates/console-kernel-handles/proofs/accounting.rs),
[CPU page tables](crates/console-kernel/proofs/frame_mappings.rs),
[DMA table words](crates/console-kernel/proofs/amd_vi_tables.rs),
[effect settlement](crates/console-kernel/proofs/events.rs),
and the [round-robin selector](crates/console-kernel/proofs/scheduling.rs).
The [frame-retirement and send protocols](crates/console-kernel/proofs/protocols.rs)
check bounded models. Connecting those models to the native implementation is
part of the correspondence proof.

```sh
cargo kani -p console-kernel-handles --lib
cargo kani -p console-kernel --lib --harness interleaved_completions_and_cancellations_refund_only_the_live_reservation
cargo test -p console-kernel-handles --lib --tests
```

## Primitive machine model

Four object kinds:

    Memory object     content, independently namable, no intrinsic owner
    Execution context registers, budget share, scheduling state,
                      parked representation (Fork 1)
    Capability        (object, permissions, lifetime, derivation)
                      held in a per-context table, unforgeable,
                      not addressable as memory
    Channel           bounded queue, producer capability,
                      consumer capability, accounting policy

Five operations:

    spawn(code, memory, capability-set, budget-share)
        -> execution context, and a capability to it

    send(channel-cap, message, window)
        -> accepted | blocked(future) | rejected

    receive(channel-cap)
        -> message, with ownership transfer

    share(object-cap, target, attenuation)
        -> derived capability

    revoke(capability)
        -> derivation subtree invalidated

Accounting is not an operation. It is a property every operation carries.

There is deliberately no `lookup`. Discovery is what a parent handed down, which
is what makes I1 hold without a separate confinement mechanism: the same act
answers "how do I find it" and "may I use it."

## Three unresolved forks

These are research questions. Picking winners before measuring is how the
conversation went wrong the first time.

### Fork 1 — stackful or stackless

The decision criterion is I7: parked footprint as a function of computation
depth.

If parked footprint is O(depth), the system is bounded by stack memory
regardless of how small the descriptor gets, and density is capped well below
the interesting range. If it is O(1) in depth — continuations, compiled state
machines — density becomes a question about descriptors and mailbox windows
only.

Measure: suspend and resume, migration across protection domains, blocking,
cancellation, growth, and debuggability. The known cost of the stackless branch
is function coloring and the inability to park inside code not compiled for it —
a cost substantially reduced by the third-party-binary non-goal, which is one of
the few places these decisions help each other.

The experiment that matters is not how many contexts can be spawned. It is what
a *parked* one costs.

### Fork 2 — synchronous or asynchronous IPC

Synchronous rendezvous, the L4 answer:

    A ------------------> B
            rendezvous

Nothing is in flight, so I4 and I5 are satisfied by construction and there is no
accounting question at all. The price is coupled scheduling and a sender whose
liveness depends on a receiver it may not trust.

Asynchronous bounded channel:

    A --> [ bounded queue ] --> B
                 |
                 +-- cancellation

Decoupled, and needs I4, I5 and I6 to be genuinely implemented rather than
asserted.

Measure both, and note that latency and throughput are the easy half. The result
that decides the fork is behavior under a *hostile or arbitrarily slow
receiver*, plus fairness, plus how much memory is held in flight at steady
state.

### Fork 3 — revocation mechanism

Four candidates, none free:

    derivation tree     seL4's CDT. Correct, proven, and revoke has no bounded
                        execution time; seL4 needed preemption points for its
                        real-time analysis.
    indirection         bounded revoke, at the price of a dereference on every
                        capability use.
    epoch / versioning  cheap validity check, monotonic state growth, ABA
                        hazards.
    lifetime scoping    cheap when the object graph's shape matches the
                        lifetime's, and silent about transitively derived
                        capabilities that outlive their grantor.

The measurement must separate **steady-state access cost** from **revocation
cost**, and weight them by expected churn — which I11 says is high. A design
that made every capability use expensive in order to make revocation cheap has
probably made the wrong trade, and only separated measurements reveal that.

## Derived abstractions

The model earns its keep only if the familiar things fall out of it.

    Process     an execution context, its memory objects, its capability set,
                and its budget share. Nothing further.
    Actor       a small execution context holding one channel and a receive
                loop. A library pattern, not a kernel concept.
    Service     a spawn-factory capability plus a protocol. Instances are
                ordinary contexts; there is no privileged service class.
    File        a capability to a memory object managed by a filesystem service.
    Filesystem  a service holding a block-device capability.
    Driver      a service holding a device capability and a DMA capability
                (I10). Restart returns the context, not the device.
    Network     services with independently owned state, referenced through
                capabilities, whose execution graph may be fused where I9
                permits. The architectural graph and the execution graph are
                deliberately not required to be the same graph.

### Object identity

Objects that services refer to independently have typed IDs in their owning
namespaces. Execution contexts, shared memory, channels, devices, service
instances, and files are examples. An ID remains stable for the object's
lifetime. Capability handles are local to their holders and carry the
authority to act on the objects they reference.

[Typed UUIDs](crates/console-core-universally-unique-identifiers/src/lib.rs)
distinguish routed events, worker instances and durable jobs. The Rust type
carries the kind. A mixed protocol must carry it separately. The issuer
draws a fresh UUIDv4 from 16 bytes of platform entropy. A clock, a thread
name and a process ID play no part in generation.

On GNU/Linux, the [host adapter](crates/console-operating-system-randomness/src/lib.rs)
uses `getrandom` in requests of at most 256 bytes. On supported systems glibc
can serve them through the kernel's [vDSO](https://codebrowser.dev/linux/linux/lib/vdso/getrandom.c.html).
The OS manages generator state and reseeding. The UUID registry stores
reservations and has no seed of its own.

The owner reserves the raw UUID across kinds before returning it. Only an
occupied reservation permits another draw. Eight collisions, a full table,
an entropy failure or a storage error stop issuance. A freestanding owner
can lend a fixed-capacity registry for its lifetime. The Linux queue creates
job records without replacement and retains an empty marker for each retired
key. This costs one directory entry and inode per retired job. It protects
controls across restarts while the queue state survives.
Independent machines can still draw the same UUID. An owner combining
their records must check for a conflict before admitting a new object.

The randomness contract and fixed registry build without the standard
library or a heap. Hosted callers enable the `host` feature and lend one
[`SharedRegistry`](crates/console-core-randomness/src/host.rs) to every
issuer in their session. The table retains one 128-bit key per reservation
plus hash table overhead. Dropping the owner ends that guarantee. Starting
another registry establishes a separate namespace, even in the same process.
Keep one `HostWorkers` for related work and run effects on that host.
`HostWorkers::run` creates an independent group for a single effect.
The panel's task, command and background queues share a host. The status
bar lends the same host to both workers and fibers.

For a single ID, call `identifier`. For a known burst, `identifiers`
reserves a whole batch before delivery. For a runtime count, pull from
`identifier_stream`. Immediate delivery draws once per request unless a
collision requires a retry. Buffered delivery reads up to 16 candidates at a time
and draws the final partial group in one request. Neither mode starts a
producer. A stopped reader leaves any reserved but unread UUIDs retired.
The next reader can never receive those reservations in that namespace.

The [Kani harnesses](crates/console-core-universally-unique-identifiers/proofs/issuance.rs)
check two claims across types in a two-slot registry, bounded retry against
an occupied ID and ordered delivery of the accepted IDs in a batch of up
to two slots. They make no
assumption about the quality of the draws. Entropy quality, external
storage and concurrent host synchronization lie outside those proofs.

An event has an ID of its own. It records the source PID when a process
originated it and identifies the target object when the event has one.
The event service gets the source PID from the sending context. Kernel and
device events use their own source identities.

Each file has a unique, stable ID within its filesystem. Names are mutable
metadata. A directory may contain several files with the same displayed name,
so lookup by name returns the matching entries the caller can see. Rename
preserves the file ID. A deleted ID stays retired so a stale reference cannot
resolve to a different file, including after a restart. Opening a file by ID
still requires a capability that authorizes access to that file.

### Event transitions and recovery

The kernel event primitives commit state, effect slots, and effect credits
together. A full queue returns the incoming event to its producer. Input
edges stay ordered. Only a newer pointer snapshot for the same device can
replace the snapshot at the tail. Each completion matches a pending operation
ID, target, grant ID, generation and trusted source before returning its charge.

The [event slot](crates/console-kernel/src/events.rs) admits one operation
against a dedicated byte allowance. The supervisor supplies a fresh grant
ID, owner, operation, target, responder and maximum lifetime in ticks.
The driver supplies authenticated identities, computes the reservation and
arms the deadline against a monotonic clock. Admission rejects an overflowing
deadline. At the deadline expiry wins even if a reply arrives first.
The [settlement machine](crates/console-kernel/src/events/settlement.rs)
checks the sender and correlation before considering a reply or cancellation,
even after the deadline. It returns the recorded charge once on cancellation,
expiry, revocation or completion. This charge covers the pending request.
A driver must account separately
for any work or memory that can survive it. The
[event proofs](crates/console-kernel/proofs/events.rs) check the slot under
these assumptions. The [ConsoleOS tests](crates/console-operating-system-consoleos/tests/event_grants.rs)
exercise refusal, expiry and replacement through the provider interface.

The filesystem recovery model persists a complete copy-on-write root before
publishing its durable selector. The file-ID counter is part of the committed
root. The I9 fusion model verifies the sender, receiver, channel, and grant
generation against the capability graph. Its ordinary and fused paths must
agree on effects and charges through receipt, cancellation, and peer exit.

### Shared state machines

Programs, services and drivers can share a transition rule even when their
effects run on different hardware. Give each rule one owner, one authoritative
state and one place to test its failure behaviour. Compose the machines a
program needs. A calculation that finishes in one step needs no resident loop.

The owner handles one event at a time and returns the next state and ordered
effects. The driver performs the effects and returns outcomes as events.
Pass observations such as time and device state in explicitly so the same
inputs can be replayed without the device. The owner decides what an outcome
means. The runtime owns execution, wakeups and delivery.

| Responsibility | Shared rule | Decision left to the consumer |
| --- | --- | --- |
| Lifecycle | Admit work only in the phases that can finish it. Drain or cancel before release. | Which work must finish on shutdown |
| Resource ownership | Track acquisition, transfer and release, including partial initialization. | Which capability and cleanup the resource requires |
| Pending operations | Accept a terminal outcome once for the matching operation. | Whether a newer request replaces, joins or waits for the old one |
| Observation and caching | Distinguish a missing value from the last successful observation. | When a stale value is safe to show |
| Invalidation | Coalesce repeated changes during a read into one follow-up when only the latest state matters. | Whether to publish the intermediate sample |
| Reconciliation | Compare the desired value with a confirmed observation after applying a change. | What counts as agreement |
| Persistence | Advance the saved position only after the write succeeds. | What to save and which changes justify a write |
| Recovery | Represent rejection, timeout, cancellation and failure explicitly. | Whether repeating an effect is safe and how much retry budget it gets |

The [program driver](crates/console-program-runtime/src/execution.rs) opens
a job scope before platform startup. Even partial startup goes through
cleanup. A cleanup failure retains the original exit or failure. The
[admission machine](crates/console-program-runtime/src/execution/admission.rs)
checks each turn, clock reading, effect batch and wake against the caller's
limits. A rejected batch dispatches no effects. The
[wait machine](crates/console-program-runtime/src/execution/waits.rs)
indexes subscriptions by timer and deadline. It chooses the next tick,
receive deadline or disconnection from the same observations on Linux and
in simulation. Repeating timers advance from the observed wake time so a
delayed program skips missed intervals.

Initialization replies precede the opening event. After opening, the
[rotation machine](crates/console-program-runtime/src/execution/rotation.rs)
checks the platform inbox and the clock after 32 consecutive turns with
ordinary replies queued. The probes take separate turns and never wait for
input or advance simulated time. An empty probe delivers the next queued
reply on the same turn. Timer callbacks share the queue budget and run in
order before their tick. Long batches still yield to input. A second timer
waits until that batch ends. An empty queue restores the usual deadline
ordering, including when input arrives exactly at the deadline.

On Linux the [pool reader](crates/console-operating-system-linux-events/src/subscription/reader.rs)
offers each message directly to the program's bounded inbox. The first
subscription starts the reader. A full inbox leaves one event with the reader
until delivery succeeds or the owner stops it. A reconnect notification
uses the same path and precedes replay. The
[workspace watch](crates/console-device-events-client/src/ipc/watch.rs) scopes
its handshake and follow protocol to a single socket and waits for
publication before reading another update.

The [Linux fork supervisor](crates/console-operating-system-linux-process-supervision/src/forks/lifecycle.rs)
checks for exit through the process descriptor, stops the group while the
leader still reserves its ID, then reaps the leader. A failed reap retries
only that step. Losing ownership ends permission to signal. A busy program
can accept the reply while its sender exits. The driver holds at most one
such worker handle until it can join or the program shuts down.

On ConsoleOS the [supervisor](crates/console-operating-system-consoleos-process-supervision/src/lib.rs)
acquires a context when the invocation runs, checks the executable and
settles that context on admission failure, dispatch failure or success.
The [child pipe](crates/console-operating-system-consoleos-process-supervision/src/pipe.rs)
keeps the parent's channel and process handles through the phases that need
them. A proposed transition commits after its kernel operation succeeds.
A failed kill leaves the child running. A completed child can still have
buffered packets, so the parent drains the channel before joining once.

[Worker lifecycle and ownership](crates/console-operating-system-workers/src/host/lifecycle.rs)
share a boundary. The owner holds the only sender and the handles for every
worker it started. Closing admission drops the sender before any join. A
failed pool start takes the same path and joins every acquired worker, even
if a join fails. A successful picture pool transfers the sender to the
decoder and detaches the workers. The bounded work queue can drain or
explicitly discard queued work.

The [actor mailbox](crates/console-core-concurrency-actors/src/mailbox.rs) dispatches one
request at a time and saves at an idle boundary. Shutdown releases queued
reply ports before the final save. The [panel service](crates/console-panel-service/src/connection/reservation.rs)
keeps one Wayland connection attempt running and at most one replacement
queued. Each attempt sends its connection and prepared frames together.
Replacement and shutdown revoke the old reply port before accepting any
further result. Shutdown limits the wait for a blocked display call.

The browser and Files share an
[observation](crates/console-core-state-machine-observation/src/observation.rs). A
successful empty list replaces old data. A failed read retains the last
successful list and records the error. The browser can show the error beside
old results. Files uses the retained list to avoid reporting a mount change
when the next read recovers.

The browser can show a completed download scan while it requests
a newer one. The bar must discard a superseded panel snapshot to avoid lighting
a button for a panel that has closed. Both use the same
[refresh machine](crates/console-core-state-machine-refresh/src/refresh.rs). Input
edges and commands that must run individually keep their order.

Books, Notes and the media viewer share a
[checkpoint machine](crates/console-core-state-machine-checkpoint/src/checkpoint.rs).
It holds exclusive access through a synchronous write. A failed write leaves
the last confirmed position intact. The document apps compare exact launch
arguments. The viewer also considers playback distance, speed and captions.
An asynchronous writer needs separate state for any outstanding revision.

Clipboard edits and picture decodes use a
[replaceable operation](crates/console-core-operation-slots/src/lib.rs).
Only the current generation can complete, once. Cancellation and replacement
invalidate earlier replies. Exhaustion rejects a new request without reusing
an identity.

An ordered worker with one outstanding read and a private reply channel can
identify the reply by that channel. If replies can cross retries or restarts,
carry the operation identity and generation through the effect and its reply.
Cancellation withdraws permission to apply a result. It does not by itself
prove that a device has stopped accessing memory.

Settings and Resume [confirm](crates/console-core-waiting/src/lib.rs) a display
change by repeating the observation until it agrees with the target. A
pending observation can trigger another read. It never submits the change
again. A disconnected target or changed topology can end verification early.
The caller owns rollback.

[Scheduled recovery](crates/console-core-schedules/src/lib.rs) moves from an
attempt to a pause or exhaustion. Only a retryable result enters that
transition. A cancelled pause cannot start another attempt. Polling caps a
pause at the deadline for a final probe. Reconnection waits the full interval
and returns the last failure on exhaustion. Both count waiting against total
elapsed time and exclude it from the duration of the next attempt.

Before sharing a machine, identify two consumers with the same transitions.
Write down the state, event, next state and effects for success, failure and
ignored events. Replay those traces against the shared owner. Test each driver
at the boundary where work is submitted and replies arrive. A migration is
complete when the old flags, counters and duplicate transition rules are gone.

### Shared application behaviour

Keep three questions separate when passing data between interfaces.

- **Which item?** Give each independently addressable object a stable typed
  ID in its owner's namespace. A selection follows that ID through a sort.
- **Which attempt?** Give each request a fresh ID, even on retry. Carry it
  through the effect and its reply.
- **Which version?** A revision identifies the data that the search examined.

Let a panel, a command line and an automated test send the same typed
requests. Compose the application's top-level effects from the operations
it uses. The shared machine decides when to ask for work and which replies
to accept. The application maps those decisions to its
[program effects](crates/console-program-contract/src/effect.rs), declares
the services they need and supplies the driver that runs them.

| Behaviour | Share across interfaces | Leave with the application |
| --- | --- | --- |
| Search, filter and sort | Text matching, predicates and ordering | Searchable fields, ranking and how to query the source |
| Selection and actions | Track selected IDs and resolve action targets | Which actions apply and what they do |
| Editing and saving | Track pending and confirmed revisions | Validation, conflict resolution and storage |
| Background work | Admit, replace, cancel and complete requests | Which jobs can be replaced and how to stop a worker |

Use a pure function for a filter that can answer immediately. When work spans
requests, compose the [existing machines](crates/console-core-state-machine/README.md)
for the decisions that persist. For example, a deadline decides when a search
can start. A separate decision determines whether its reply still counts.

#### Replacing a search

When a second search replaces the first, only the second can publish new
rows, even if both searches used the same words. Each attempt can publish
several updates and settle once.

[Launcher](crates/console-application-device-launcher/src/search.rs) tracks each provider and
[Downloads](crates/console-application-downloads/src/standing.rs) tracks each
tab. Both keep the pending request in a
[`LatestOperation`](crates/console-core-operation-slots/src/lib.rs).
Starting a replacement revokes the old attempt. Only the first matching
reply can take the pending request. Clearing the search preserves the
generation counter so retyping the same word cannot revive a late reply.
Launcher still decides when a provider revision requires a new search.
Downloads still interrupts and reaps the old worker.

Replay these steps for one provider or tab. A and B have identical query
text and distinct attempt IDs. Run the trace with both success and failure
replies.

| Request | Pending afterwards | Observable effect |
| --- | --- | --- |
| Start A | A | Request work for A |
| Replace A with B | B | Request work for B |
| A replies | B | No change to results, errors or cache |
| B replies | None | Deliver B's outcome once |
| B replies again | None | No further delivery |
| A reports a late failure | None | Keep B's outcome and leave the cache untouched |

In a separate run, cancel B before either reply arrives. Neither may publish.
Repeat with a second tab or provider active. Its pending request must survive
every step, even if the two owners issued the same local number.

To verify the shared rule, follow both reply handlers to `LatestOperation::take`.
The [Launcher tests](crates/console-application-device-launcher/src/search.rs) and
[Downloads tests](crates/console-application-downloads/tests/the_async_searches.rs)
replay the transitions without workers or sleeps. Run
`cargo test -p console-core-operation-slots -p console-application-device-launcher -p console-application-downloads`.

#### Showing progress during a search

A pull from [a machine stream](crates/console-core-effect-stream/src/machine.rs)
executes at most one requested effect. While work remains, a projection
selects what to send to the view. The consumer can stop before another
effect runs. A settled machine transfers its final state once. Keep the
stream to resume after a frame budget expires, or drop it to cancel.

[Files](crates/console-application-files/src/looking.rs) reads up to 16
folders per batch, 600 folders per attempt and 120 matches per tab. The
worker sends the new suffix in breadth-first order. The tab checks both
the ticket and the offset. Empty batches check the ticket without asking
for a redraw. Navigation, editing, mount changes and invalidation revoke
the search. A worker can finish its current filesystem batch, but a stale
reply cannot request a refresh. The reader joins the worker at teardown.

[Launcher](crates/console-application-device-launcher/src/search/paths.rs) examines up to
2,048 index entries per turn. Its cursor carries the index revision and
last path. A better match can displace an earlier one, so each preview
replaces that provider's ranked sections. The two heaps retain at most
12 files and 12 folders. A changed revision stops the scan. Reading the
new revision requests a fresh attempt. A preview never settles the ticket
or enters the completed cache.

Run `cargo test -p console-core-effect-stream -p console-operating-system-workers -p console-core-concurrency-actors -p console-application-device-launcher -p console-application-files`
to exercise the driver, redraw, replacement and cancellation paths.

#### Waiting for a busy worker

[Software Store search](crates/console-application-software-store/src/search.rs)
and [inventory reads](crates/console-application-software-store/src/maintenance.rs)
use a `SerialOperation` when the previous worker must finish before the next
one can start. It uses the same `OperationSlot::remove` check as
`LatestOperation`. A superseded worker loses permission to publish immediately.
Its first matching reply releases the slot. A duplicate cannot release a
replacement.

To check this, disable a package source during a search and enable it again
with the same query. The old reply cannot change the rows or show an error.
The replacement waits for the worker and any remaining debounce time. Other
sources keep running. For inventory, completing a package change supersedes
a pending read and its reply starts one fresh read.

The [package size panel](crates/console-application-software-store/src/footprint.rs)
uses a separate `SerialOperation` for estimates and installed sizes. Closing
the panel or changing the selection revokes the pending read. Reopening the
same package waits for that worker to finish and requests a fresh size.
An installed size can still start while an estimate finishes.

Run `cargo test -p console-core-operation-slots -p console-application-software-store`.

#### Copy and reader mode in the browser

Each [browser tab](crates/console-application-browser/src/native.rs) has a
slot for the selection and a slot for the article. The renderer returns the
request kind and generation. `OperationSlot::replace_with` and
`OperationSlot::remove` give both the same replacement and delivery checks
as search. Copy can hold accepted text until the end of the renderer batch.
Changing reader mode while an article is pending updates how to display it.

Start a copy and an article request on the same tab. Both can have number
one. Deliver them in either order and repeat each reply. Only the copy can
supply clipboard text, and only the article can open reader mode. Leaving
the page revokes both requests.
Run `cargo test -p console-application-browser native::tests`.

#### Filtering packages

The [package catalogue](crates/console-package-manager/src/catalogue.rs)
owns `PackageFilter`. Each whitespace-separated word must occur somewhere in
the package identifier, title or description. It uses the same literal,
case-insensitive [text search](crates/console-core-search/src/lib.rs) for
precomputed entries and for packages supplied directly by
[Installed](crates/console-application-software-store/src/main.rs) and
[Suggestions](crates/console-application-software-store/src/catalogue.rs).

Try `MIX obs-stu` against OBS Studio. The description supplies one word and
the identifier supplies the other. Adding an absent word excludes the row.
A blank filter shows all installed packages. A blank catalogue search asks
for no results. Run
`cargo test -p console-package-manager --features catalogue -p console-application-software-store`.

### Storage checks

The storage service checks published version manifests and their references,
then periodically reads each stored copy and verifies its bytes against a
digest from the authorized manifest. A storage node holding ciphertext can
verify the encrypted bytes it stores. The service tracks completed ranges per
replica and version so checks can resume after sleep or interruption and cover
every stored range over time. Read and compute budgets give foreground work
precedence.

A check of a replica reads that replica. The last successful check records
which version and ranges were read. An archive restore test also opens the
version through the ordinary recovery path with the required keys. A stale
result cannot verify a replacement copy.

If the service finds a damaged copy, it can read a verified copy that it has
authority to use, write a replacement, verify it, and publish it atomically.
Routine checks stay quiet. The Library can show when a copy was last verified
or when recovery needs the person's attention. Apps keep the same document
handles throughout checking and repair.

A first test archives a document to two copies, damages one on disk, and runs
the check. The service must restore the exact version from the good copy and
verify the replacement. Restart during the check and during repair to exercise
durable progress and publication. See the [backup checker](forks/rustic-core/UPSTREAM.md)
and [range verifier](forks/console-core-range-verification/UPSTREAM.md)
staged under `forks/`.

### Cross-device effects

A person's paired devices can act as one system. The device in use gives
priority to interactive work. Background work can run wherever there is
capacity, and a result can reach the person's active session even if the
device that requested it has gone to sleep. Routine progress stays quiet.
The system surfaces a useful result or asks for attention when it needs a
decision.

Console's state machines already describe work as effect values and receive
outcomes as new requests. Extend that model across devices. A service that
can operate while the requester sleeps durably records the pending effect
under a stable operation ID before dispatch. The effect describes the work,
the inputs it may use, and the expected outcome. A build specifies a source
snapshot, a toolchain, and a target. When the result arrives, it advances the
same operation regardless of where the work ran.
[Console state machine](crates/console-core-state-machine/src/lib.rs)

A scheduler chooses among authorized handlers using measured performance for
that kind of work, current load, cached inputs, and the time to move inputs
and return a result. Each device can reserve capacity for its own foreground
work and decline background work when power or thermal conditions warrant it.
A nearby laptop with a warm build cache may finish sooner than an otherwise
faster desktop. The requester names the effect. The devices authenticate each
other and the scheduler resolves where to send it. If no suitable worker is
available, the effect can stay queued until a handler becomes available.
See the [peer connection reference](forks/console-core-peer-connections/UPSTREAM.md).

The [direct connection experiment](crates/console-network-peer-connections/README.md)
checks two operator-confirmed device identities over an existing IP link.
Each side chooses a connection check or a single bounded copy. It exercises
authentication and a receipt before introducing service discovery, persistent
grants or work scheduling.

An effect can also change state owned by another device. A handheld can ask a
worker to build an artifact, then ask the storage service to publish it. The
storage service checks the caller's authority for that destination and applies
its own limits. If a build attempt loses its lease or stalls, another worker
can try in a private workspace. The service accepts one valid result and
ignores late completions from superseded attempts. Publication has its own
operation ID. The storage service commits that ID and the change together so
a lost reply can be recovered without applying the change twice. If the
receiver cannot deduplicate a mutation, the caller must establish its outcome
before retrying it.

One experiment starts a build on the handheld, suspends it, and disconnects
the chosen worker. A second worker takes over. The result is published once
and appears on the device the person is now using. Measure foreground latency
and the time to recover the pending operation as well as time to completion.

### Compute effects

A program can describe a calculation as an effect and receive the same typed
reply from either execution target. The interpreter supplies
`Service::Compute` and chooses placement. A portable batch gives each attempt
the same input and its own scratch storage, so a failed GPU attempt can be
retried on the CPU before publishing a reply. File writes, device commands,
and other external actions stay in the effect interpreter.

The Linux compute worker accepts trusted SPIR-V kernels, an input buffer, and
an ordered list of dispatches. Each dispatch selects a kernel and supplies a
three-dimensional workgroup grid and parameters. Intermediate data stays in
one shared device buffer across dispatches, and the worker returns only the
requested output range. This supports independent array and image operations,
neighborhood filters, and staged reductions. Each effect defines its
arithmetic contract, including precision and rounding where they affect the
reply. [Linux compute interface](crates/console-operating-system-linux/src/program_runtime/compute.rs)

Bend 2 uses explicit parallel calls to compile pure functions for both
targets. Console's `compute_kernel!` defines the calculation in Rust and
exposes independent grid items. The CPU calls that Rust function directly.
The shader build lowers the same body to GLSL and compiles it to SPIR-V.
The portable subset covers typed scalars, arithmetic, branches, loops,
and buffer reads and writes. A new dispatch can consume intermediate
results produced by the preceding dispatch.
[Bend 2 parallel calls](https://github.com/bendlang/bend/blob/main/guide/GUIDE.md#parallelism)
[Portable Rust kernels](crates/console-operating-system-linux/src/program_runtime/compute/portable.rs)

`compute_map!` defines one result per independent item. A map supplies the
active dimensions, input words, and parameters. The runtime computes the
dispatch grid and allocates output slots in row-major order. `map_reduce`
reduces those outputs in adjacent pairs, carries an odd item forward, and
copies back only the final word. Checksums use a shared wrapping-sum program
and Mandelbrot uses a two-dimensional map.
[Map and reduction API](crates/console-operating-system-linux/src/program_runtime/compute/iteration.rs)

An independent pass can declare its active grid and a contiguous output
range with one word per item. CPU workers receive disjoint output slices
and share the arena outside that range as read-only input. Each item can
also read its own word, which permits in-place operations such as a threshold.
A pass joins before the next pass begins. The CPU uses one thread for
small passes and the host core count for larger passes. Checksum mapping,
checksum reduction, blur, threshold, and Mandelbrot use this path.
[CPU partitions](crates/console-operating-system-linux/src/program_runtime/compute/partition.rs)

The Linux compute router is a single-effect state machine. It requests one
attempt and learns from a reply carrying elapsed time, failure, or a parity
disagreement. Its interpreter supplies the clock and runs the CPU or Vulkan
work. The router records the last eight successful timings per target for
each effect and input size or size bucket. It starts on serial CPU, may try
multicore once serial averages reach 250 microseconds, and may try Vulkan
once the preferred CPU path averages at least two milliseconds. An alternative
must save more than ten percent of elapsed time to become preferred.
Successful alternative probes grow from four to at most 256 runs apart while
the preference stays stable. A change in preference resets probe intervals.
Failed Vulkan runs fall back to the preferred CPU path and back off retries
on the same schedule.

Each routed calculation has one ID for the lifetime of its router. An explicit
parity check runs all three targets under one ID and publishes one result
if the values agree. A mismatch disables automatic placement on that target
for the workload until a subsequent successful check. The caller supplies the
comparison, so integer effects can require exact equality and floating-point
effects can specify a tolerance. [Routing and parity](crates/console-operating-system-linux/src/program_runtime/compute/routing.rs)

The completion gate accepts one reply for the pending ID and backend.
Accepting a reply or cancelling the gate closes it. CPU fallback retires
the Vulkan attempt under the same ID. Kani checks those transitions, the
CPU partition address rules, and checksum reduction equivalence across
split boundaries using the production checksum join. Hardware parity tests
compare the generated shaders with the CPU execution paths.

`just kernel-gpu-checksums` checks the typed checksum effect's CPU and Vulkan
replies against the kernel's CPU reference. `just system-gpu-compute` checks
the completed program state and exit for a blur and threshold effect.
Both recipes generate and validate their shaders with `glslangValidator` and
`spirv-val`. `just compute-benchmark` reports serial CPU, partitioned CPU,
and Vulkan timings and the route chosen on the current host. The `large`
profile also increases image size and the iteration limit independently.
CPU execution needs only the Rust program. Calls on the same thread reuse the
Linux Vulkan device and a bounded cache of pipelines keyed by SPIR-V contents.
Each batch has fresh scratch storage, and each reply includes only the
requested words. A failed request retires the worker. The next Vulkan request
starts a new one. On integrated GPUs, the worker prefers cacheable host-visible
memory for readback-heavy jobs, including large jobs with equal input and
output sizes. The image mask combines both blur stages and the threshold in
one Vulkan pass. The separable CPU path provides the reference for rounding
and clamped edge pixels.

The video viewer can pass a completed Vulkan frame to its Wayland video
subsurface as a linear RGBA DMA-BUF. CPU plane scaling uses the same filter
as ordinary playback. Vulkan converts the scaled planes to RGBA and rotates
the output before exporting it. The compositor retains its own descriptor
until release. Frames with captions and surfaces that cannot accept the
DMA-BUF use the CPU and Wayland shared memory.

`just video-presentation-benchmark CLIP` compares both paths on the same
Wayland surface in CPU, Vulkan, Vulkan, CPU order. It reports preparation
through commit, late frames skipped against the playback clock, and frames
discarded by the compositor. It builds `target/kernel-compute/vulkan` and
`target/kernel-compute/video-colour.spv`. Set `CONSOLE_VIDEO_VULKAN_WORKER`
and `CONSOLE_VIDEO_COLOUR_SPIRV` to the absolute paths of those artifacts to
enable the GPU path in the viewer.

## Experiments, in order

**E0 — Baseline and attack.** Build the smallest object/capability/channel/
budget machine that can hold the invariants, then attack it: capability churn,
channel flooding, slow receivers, cancellation races, context churn, revocation
concurrent with IPC, resource exhaustion, priority inversion, and mass
suspension. Settles whether the invariants are jointly implementable, and which
one breaks first. That ordering — which breaks first — is the actual output.

**E1 — Parked footprint (Fork 1).** Depth-independence, per I7. Include timers:
pending-timer data structures that are fine at a million are a different
structure at a hundred million. Note that under sender-pays accounting the
mailbox memory sits on the sender's side, which changes what is being measured.

**E2 — IPC under adversarial receivers (Fork 2).** Both branches, measured
against a receiver that is trying to hurt the sender rather than one that is
merely slow.

**E3 — Revocation curves (Fork 3).** Steady-state access cost and revocation
cost as separate curves, over a churn rate taken from E0 rather than assumed.

The single-core round-robin selector uses 64 slots, one per admitted
context. A continuously runnable context is selected within 64 decisions even
if other contexts wake or park. With a stable set of `N` runnable contexts,
each gets one turn in `N` decisions. The bound depends on timer preemption
for a bound in elapsed time.

The revocation slice model spends the same budget on discovery, detachment,
and cleanup. It counts individual derivation edges, handle removals and
releases, child relinks, queued messages, and job reaping steps. To use this
in the kernel, the revoked authority must become unavailable before the
first yield, and cleanup must retain its position between slices.

### Native scheduling and interprocess communication milestone

`just kernel-task-scheduling` boots the single-core experiment under QEMU. The
client, server, and independent worker each have a private address space and
a fixed saved context. The round-robin selector admits three slots. A context
that stays runnable gets a turn within three dispatches while all three are
admitted. That relies on local controller timer delivery during user execution
and on the kernel finishing each syscall or trap handler. The bound is in
dispatches. The guest checks the interrupted instruction address and requires
three worker turns while the server is in a loop without syscalls and the
client is parked.

The supervisor transfers channel endpoints through the processes' bootstrap
capabilities. A request reserves one slot until a reply, cancellation, or
endpoint owner exit settles it. A refund releases that slot at settlement.
Taking the result consumes the receipt. The request identifier stays retired
after settlement, including across a service restart. The fixed-size messages
use the capability table's normal queue accounting. The guest checks that
the parent's charge and object count return to their starting values after
teardown. The state machine and its proofs are in
[interprocess communication](crates/console-kernel/src/interprocess_communication.rs).

The server can reply and wait for its next request through one system call.
An accepted reply settles and refunds the live request before the server
parks. A stale or cancelled reply leaves the server runnable. The client
must take the receipt before it can reserve the next request. The channel
keeps its oldest message inside the endpoint and still indexes additional
messages for revocation in transit. A 24-byte packet without handles needs
no queue-node or payload allocation when it is the only queued message.
Packet reads use the same permission and budget checks as ordinary reads.
For a blocking call, a waiting peer can receive a plain command or an
approved write directly in its saved registers. A matching waiting client
can receive the reply directly after the usual publication checks.
Asynchronous submissions queue. Approved reads always queue so that the
client can revoke a read before the service claims it. Round-robin still
selects the next task.

The [document transport](crates/console-operating-system-consoleos-interprocess-communication/src/storage/transport.rs)
owns one fixed endpoint pair and one request window. It checks both peers,
rights and capacity before dispatch. Direct delivery retains no queue charge.
An older packet in this dedicated single-request path causes refusal without
consuming that packet or committing a new reservation. The receiver must
match the active endpoint. Claiming an approval rechecks the kernel route.
A reply must name the received request and operation. Replacement follows
server exit and requires a fresh client endpoint and a newer server process.
It keeps retired request numbers and any unclaimed receipt. The supervisor
owns endpoint teardown and drives cancellation or exit within its dispatch
budget.

The [channel proofs](crates/console-operating-system-consoleos-interprocess-communication/proofs/publication.rs)
compare the proposed direct write state to receipt of the identical queued
command and check that a waiting reader still permits withdrawal. The
[transport tests](crates/console-operating-system-unified-extensible-firmware-interface/tests/the_storage_channel.rs)
exercise real handle tables, refusal without new charges, peer replacement
and closing an endpoint between delivery and use.

The scheduler acquires the processor-control restrictions once, alongside the
timer effect. Global page translations, user segment-base writes, and extended
vector state stay disabled throughout that scope. Each task turn still uses
its own page root and restores the kernel page root on return. The kernel
build uses baseline floating-point registers, and the guest checks that
the effect restores the original processor controls before leaving scheduling.

On one hardware-accelerated QEMU processor, the protected channel measured
2.18 microseconds per round trip. The earlier combined reply-and-receive path
measured 12.00 microseconds on the same host configuration. These are medians
of 21 trial averages, with 20,000 verified echoes per trial and per-request
logging disabled. The empty system-call control measured 0.79 microseconds
on that path. The protected benchmark crosses two address spaces.

`just kernel-ipc-benchmark` runs four cases on one KVM vCPU. Use
`just kernel-ipc-benchmark tcg` for QEMU software emulation. The guest runs
seven trials per case with 1,000 warm-up exchanges and 20,000 timed,
verified echoes in each trial. The order reverses on alternating trials.
Both channel cases cross two private address spaces. The handoff control
uses the same syscall entry, round-robin scheduler, and context return
without channel operations. Its shared address space holds separate
stacks for the two tasks. Both control cases restore the kernel page root
on each trap. The guest times each trial with the ACPI HPET clock and
verifies which exchanges used direct delivery.

On one KVM vCPU pinned to host logical CPU 2, the medians of the seven trial
averages were 1.18 microseconds for the shared handoff, 1.19 for the private
handoff, 1.72 for the queued channel, and 1.38 for direct delivery. The
channel comparison uses the same executable and scheduler in both cases.
Host load affects absolute times.

The [storage process](crates/console-operating-system-unified-extensible-firmware-interface/native-storage/service.rs)
is a freestanding Rust program. The build checks its linked image with the
same loader used for the native renderer. A short assembly entry passes
the channel, generation, publication grant and register preservation probe
to Rust. Operation 9001 saves one eight-byte document. The first instance
faults before publication. The next publishes and faults before replying.
The client retries with fresh transport request numbers. The third instance
returns revision 1 from the retained receipt.

The test client also supervises the storage process. It receives a separate
Destroy handle for the current process in R13 and a data endpoint in RBX.
A restart passes the process handle in RDI. The scheduler checks the grant,
kills that instance, settles its channel, clears the stack and starts a
new process with fresh grants. Success means the replacement is runnable
and the client has both new handles. An old grant or a data endpoint cannot
authorize a restart. Requested replacements leave the fault budget alone.

The guest replaces a parked server, replaces the next with request 6 live,
then replaces it again before taking the peer-exit receipt. The client
claims that receipt once and recovers revision 1 with request 7. Request 8
exercises client exit. All eight credits return and the document publishes
once. The supervisor retains the record in volatile memory within one boot.

### A native session with an installed Rust service

Run `just kernel-session` on a host with QEMU and OVMF. Each run uses its
own marked scratch disk. The first boot writes the storage service image,
flushes it, then publishes the installed marker. The loader reads that image
from disk and compares the executable bytes with the approved firmware copy.
The [supervisor](crates/console-operating-system-unified-extensible-firmware-interface/src/userspace/scheduled/session.rs)
admits the service and built-in ring-3 editor as separate programs through
`console-operating-system-consoleos-programs`. Each has a single executable in its closure.
Admission consumes the administrative session when handing off to the
[desktop role](crates/console-operating-system-consoleos-programs/src/lib.rs).
This role can supervise admitted programs and mediate their documents.
It cannot install or activate another generation. A supervisor that needs
only the execution role also gives up access to settings.
The supervisor seals the service executable and grants read and execute
access to a fresh process for every launch. The data endpoint, publication
grant and authority to replace that process remain separate.

Run `just kernel-session interactive` to answer the
[file and folder prompts](docs/architecture/application-permissions.md#native-kernel-and-user-space)
on the trusted serial console over two boots. A valid document request
requires the editor's live program context and a grant for the requested
action on `Documents/report.txt`. The supervisor asks before reserving a
channel credit. The [storage channel](crates/console-operating-system-consoleos-interprocess-communication/src/storage.rs)
binds approval to the client process and its current endpoint as well
as the request number, operation, access and payload. The service
can claim it once after receipt. Settlement clears any unused approval.
The editor exits on denial, and its grants end with it.

The [publication effect](crates/console-operating-system-consoleos-interprocess-communication/src/document_store.rs)
opens one exclusive slot before each attempt. A fresh slot accepts one
operation. Repeating the operation and bytes recovers the receipt. Another
operation or body conflicts. [The provider](crates/console-operating-system-consoleos/src/publication.rs)
writes the body and receipt, flushes them, writes a selector with their
checksum and flushes again. An unpublished body stays invisible. A lost
flush reply requires another barrier before acknowledging recovered data.
The same code runs against a two-block VirtIO grant and a
[device that loses replies](crates/console-operating-system-unified-extensible-firmware-interface/tests/the_durable_record.rs).

The automated test starts nine guests on that disk. The first denies a
write. The second saves `draft-01` with a separate one-time grant for each
attempt. Next the owner revokes a queued read, denies a read outright, then
allows folder reads while denying the subsequent write. A sixth guest
reopens the document and retries the save. The host checks both sectors
after each denial and verifies the retry has left them unchanged. Three
further boots damage the executable, body and selector individually.
Each must reject the disk before dispatch. The guest trusts the firmware,
the marked fixture and VirtIO flush semantics.

While the editor awaits request 4, the kernel holds the service after
publication. A fourth ring-3 task uses a separate bootstrap channel to
exchange its own marker, tries taking the result again and requests the
document without a grant. Its second request returns a denial and no data.
The worker also resumes during this interval. After the reader exits, the
service faults. The supervisor replaces it and tests that a late reply
cannot displace the peer-exit result. The editor retries with fresh
transport authority. Eight editor credits and two reader credits return.
The parent checks object counts and budget after teardown.

After replacing the service, the supervisor uses a retired slot to start
three children in turn. It cancels one blocked on a full pipe, handles a
fault in the second and joins a third normally. Each pipe drains before
end-of-stream. The supervisor rejects late exits from earlier children.

This fixture has one generation and one immutable revision. The
[installed disk](crates/console-operating-system-consoleos/README.md)
shares the child lifecycle and runs a preemptible worker while a storage
result waits for delivery. It supplies USB-driven views, account-scoped
records, a restartable renderer and an isolated Ethernet test. The [editor, reader and storage process](crates/console-operating-system-unified-extensible-firmware-interface/src/userspace/scheduled/desktop.rs)
have separate user mappings. The supervisor transfers bounded data, checks
each operation, owns the synchronous disk driver and retains a copy of the
visible text. F8 faults and reaps the storage process, starts a replacement
and discards the obsolete response. A general session needs
per-service crash budgets and a user-space supervisor. Device services need
their own reset and DMA retirement protocols before another process can take
over the hardware. See [upstream designs and proposed tests](docs/architecture/native-references.md).

```sh
just kernel-session
just kernel-task-scheduling
cargo run -p console-kernel --example kernel-entry-audit -- target/kernel/task-scheduling/esp/EFI/BOOT/BOOTX64.EFI --scheduled
cargo kani -p console-kernel --lib --harness interprocess_communication
cargo kani -p console-operating-system-consoleos-interprocess-communication --lib
cargo kani -p console-operating-system-consoleos-file-versions --lib --harness file_recovery
cargo kani -p console-kernel --lib --harness interrupts
cargo kani -p console-kernel --lib --harness scheduling
```

Kani checks the production syscall decoder for arbitrary register values,
the request state machine for all request phases and competing terminal
events, and the publication record for arbitrary bytes. Its interrupt
checks cover gate privilege, arbitrary trap vectors, the stack layout used
by the assembly, and the writable register addresses selected for the local
timer. The paging setup disables inherited fast system call entries so user
code enters through the installed gate. Before the kernel resumes a task, it checks that the saved instruction
and stack addresses are canonical user addresses and that the flags preserve
user privilege and timer preemption. The binary audit checks the linked entry and return instructions
against that layout. The guest exercises the installed interrupt and syscall entries,
capability lookup and message charges, register restoration, and fresh
service contexts. The execution test depends on the compiler, x86-64
processor behavior as emulated by QEMU, and the firmware identity mapping.

**E4 — Everything about devices and networking.** Only after E1 through E3.
These are the questions the conversation reached for first and they cannot be
answered before the model underneath them is priced.

### Replacing a network service

Run `just kernel-network` for an isolated QEMU Ethernet test. The guest uses
the [network service](crates/console-network-service/src/lib.rs) with a
[polled VirtIO adapter](crates/console-operating-system-unified-extensible-firmware-interface/src/virtio_network/device.rs).
The fixture has one transitional PCI device, a fixed MAC and a private
QEMU user network with external forwarding disabled. A UDP socket sends a
DHCP discovery packet. An offer is evidence of a round trip. The test
neither requests a lease nor installs a route.

The [frame exchange](crates/console-network-service/src/frames.rs) holds
one Ethernet frame in each direction. The adapter owns the descriptors,
DMA buffers and reset sequence. The protocol works on copies and owns
socket state. Returning the transmit slot requires the current link
generation and submission number. The final transmission drains within
the existing poll budget before the service releases the link.

1. Two client processes have independent channels to a service process.
   Both ask for the offered address using request 1. Reject a reply with
   the other client's ticket.
2. Withhold completion polling after the first transmit. The local timer
   keeps advancing. The host detects the outstanding transmit after 32
   ticks. The device may already have written its completion.
3. The service scope resets the device, disables bus mastering and checks
   both queue page registers. Only a cleanly retired stall is retryable.
   The supervisor allows one restart. Kill the old service process, refund
   both calls and revoke one route before granting any replacement handle.
4. Bind the surviving route to a new process. Claim each peer-exit receipt
   once. Retry as request 2 and reject the late reply. Use disjoint DMA
   pages and a fresh DHCP transaction ID. Accept a matching offer through
   the socket, check the old queue and frame sentinels, settle the live
   request and verify the original object count and budget.

The [replacement contract](os_contracts.md#replacing-a-service-with-clients-waiting)
uses real kernel process records and capability checks. This boot drives
those clients and the driver synchronously in kernel code. The processes
do not execute separate ring-3 programs here. The test clock counts APIC
ticks as logical milliseconds. Each exchange gets 1,024 ticks and at most
2,000,000 device samples across all waits, including immediate wakeups.
A failed exchange retires the pending calls and checks the original client
budget before returning. The two DMA arenas stay reserved for the boot. Physical hardware still needs device-specific isolation, invalidation
and a calibrated clock. The [host tests](crates/console-operating-system-unified-extensible-firmware-interface/tests/the_network_restart.rs)
check the cleanup paths. The [protocol tests](crates/console-network-service/src/local_network/tests.rs)
exercise stale offers, malformed DNS replies and transfer sizes. The [kernel ring tests](crates/console-kernel-paravirtual-devices/tests/the_network_rings.rs)
cover malformed completions, index wraparound and transmit deadlines.
The [supervisor](crates/console-operating-system-unified-extensible-firmware-interface/src/virtio_network/supervision.rs)
runs with both a hardware adapter and a test transport that can fail reset
or stall the replacement. Both failures must end the run.

### Native protection-domain separation

The next milestone for the capability-based microkernel is to save and
reopen a document and complete a local network transfer in one native boot.
Run the following four programs as independently scheduled ring-3 processes,
separate from their clients and from one another. Give each a private
address space, a process-local handle table, a share of its parent's budget
and a bounded restart policy. Actors within a process can still share its
protection domain.

| Process | Responsibility | Authority at the boundary |
| --- | --- | --- |
| Filesystem service | Interpret the on-disk format, publish versions and recover receipts. | Accept scoped file requests and issue block requests over an endpoint restricted to its volume. |
| Storage driver | Drive the block queue, flush writes and recover the controller. | Use only the assigned block device, its interrupts and granted DMA buffers. |
| Network protocol service | Parse packets, maintain protocol state and enforce connection policy. | Accept scoped client requests and exchange frames over a bounded link endpoint. |
| Network driver | Transmit and receive frames and recover the adapter. | Use only the assigned network device, its interrupts and granted DMA buffers. |

Use the [native session](#a-native-session-with-an-installed-rust-service)
as the first test. Move publication and recovery into the filesystem process
and replace the supervisor's synchronous disk calls with IPC to the storage
driver. Then run the [network replacement test](#replacing-a-network-service)
across the protocol and driver processes. Neither path may fall back to
executing provider code in the kernel. A process record or a separate Rust
crate alone provides no fault containment.

The [scheduled call interface](crates/console-operating-system-consoleos-interprocess-communication/src/system_call/wire.rs)
currently carries document operations. The two process pairs still need
bounded block and frame channels. Bind each submission to the issuing
process, its endpoint, the device generation and a fresh request number.
Reserve a slot before delivery and return it once on completion or safe
withdrawal. The [native DMA experiment](crates/console-operating-system-unified-extensible-firmware-interface/src/amd_vi.rs)
covers a USB controller. It provides no isolation evidence for either
VirtIO device.

The kernel enforces dispatch, address spaces, capabilities, IPC charges and
device confinement. Before enabling bus mastering, establish and verify
[DMA isolation](#memory-and-device-access) for that requester. Refuse the
device grant if confinement cannot be enforced. On revocation, stop new
submissions and retain the old owner's charges until device access has
stopped and translations have been invalidated. A driver reporting that it
has reset the device cannot by itself establish safe reuse.

**Acceptance in a native guest**

1. Trace each request through the running process identities, user instruction
   addresses, page roots and IPC endpoints. Independently stall each provider
   in user code without syscalls. Show timer preemption and check that each
   continuously runnable peer gets a turn within the dispatch bound for the
   admitted set. While the provider is stalled, require the unrelated path
   to make progress within its own deadline.
2. Try using another process's private memory and device authority. Revoke a
   queued grant and exhaust a peer's credits. Check for no unauthorized
   effects and no new charges on refusal.
3. Cancel a pending call, then fault and replace each provider in turn with
   work outstanding. Follow the [replacement contract](os_contracts.md#replacing-a-service-with-clients-waiting).
   Give replacements fresh grants only for surviving routes. Deliver old
   replies and device completions. Require one settlement per call, one
   durable revision across retries and a successful fresh network exchange.
4. Withhold device retirement evidence past the deadline. Require a bounded
   failure, isolation of the old buffers and a matching outstanding charge.
   After verified retirement, check that teardown restores the parent budget
   and object counts.

### Motor OS experiments

Motor OS uses an interrupt wake that stays pending, bounded shared submission
and completion rings, and separate admission limits for connection handshakes
and connections waiting to be accepted. Its I/O owner halts the VM if it exits.
[Motor OS architecture](https://motor-os.org/architecture.html)
[Network admission](https://motor-os.org/networking.html#admission-limits)

- `just kernel-storage` exercises MSI-X on a QEMU VirtIO block queue. One probe
  latches completion before waiting. A second parks with an outstanding read,
  runs the ring-3 userspace checks, and consumes the completion. The timing
  run alternates polling and interrupts for 21 verified two-read batches per
  mode and reports median and p95 latency. It also reports TSC cycles outside
  the CPU halt windows as an approximation of time spent awake. Both modes
  use the same throttled disk and had similar median and p95 latency in one
  TCG run. The interrupt path spent almost all of the wait halted. The DMA
  probe resets with a completion outstanding, confirms that the queue address
  and bus-master enable bit are clear, and checks that the retired pages stay
  untouched before the replacement driver reuses them. The driver and the DMA
  probe run in the guest kernel.
- `just kernel-ipc-benchmark tcg` adds shared-ring exchanges across private
  address spaces. The two 64-entry rings occupy one mapped 4 KiB page. Each
  endpoint checks the payload sequence. One handoff publishes a batch of 1, 4,
  8, or 40 values, and one handoff returns it. The producer waits for the batch
  to settle before it can publish again. One trial stalls the server with 40
  values outstanding and requires timer preemption while the client is parked.
  The results include the pinned page and the maximum live payload in one
  direction. The comparison measures serialized round trips with cooperative
  endpoints. In one TCG run, the medians of seven trial averages were 19.91
  microseconds per value for the direct channel and 14.55, 3.67, 1.84, and 0.38
  microseconds per value for ring batches of 1, 4, 8, and 40. The stalled
  server was preempted seven times with a 320-byte batch outstanding. KVM is
  selectable on hosts with `/dev/kvm`.
- `just kernel-storage-recovery` writes operation 9001 and its receipt as a
  checksummed record on a dedicated scratch disk, flushing the body before
  publishing and flushing its selector.
  A fresh QEMU guest retries the operation and recovers revision 1. A third
  boot after deliberate fixture corruption must reject the record. The
  experiment covers guest restart after a successful flush. Host power loss
  and physical-device recovery require separate tests.
- The network admission model reserves a fixed byte charge for each
  half-open handshake or connection awaiting accept. Each phase has a global
  and per-listener cap. A full ready queue preserves the handshake charge
  until retry, cancellation or expiry. Both phases share one deadline.
  A timer can reclaim abandoned permits and return each charge to its listener.
  A fresh supervisor-assigned epoch separates replacement services, and the
  slot generation separates successive uses within one service. Host tests
  exercise the model ahead of a native socket backend.
  [Network admission model](crates/console-network-service/src/admission.rs)
- The native networking engine reads and emits Ethernet frames using the
  smoltcp-derived protocol code in `crates/console-core-networking`. A single
  network service owns its interface and socket buffers. Device and application
  producers latch readiness independently, and the service waits for either
  source or the next protocol deadline. Its host supplies the clock, the
  network device and bounded application work. Ethernet tests exercise stream
  connections with both Internet Protocol versions. The
  [network boot](#replacing-a-network-service) adds UDP on a transitional
  VirtIO device. General socket capabilities and physical drivers are open.
  [Network service](crates/console-network-service/src/lib.rs)
  [Engine provenance](crates/console-core-networking/UPSTREAM.md)

## Existing systems as evidence

Read for constraints that appeared, not for verdicts. History is evidence, not
a theorem — the useful question is always which constraint appeared and whether
current hardware still imposes it.

**Zircon / Fuchsia.** Objects, handles in per-process tables, bidirectional
bounded channels carrying handles, jobs as a hierarchical accounting tree, and
discovery via namespaces handed over at spawn. That is very nearly this
primitive list, shipped on real hardware at product scale, which makes it the
strongest evidence the foundation is sound. Extract: why channel IPC is not
faster than Linux syscalls for equivalent work, and what handle exhaustion and
channel backlog look like as operational problems rather than design ones.

**seL4.** Settles that a capability kernel can be machine-checked, and prices
derivation-tree revocation. Also a caution directly relevant to I10: the
original proof assumed away DMA.

**BEAM.** Settles that enormous numbers of parked processes are practical when
parked footprint is depth-independent and isolation is runtime-enforced. The
counter-evidence is equally valuable: unbounded mailboxes are its canonical
production failure, which is precisely what I4 and I5 exist to prevent.

**CHERI / Morello.** Settles that capabilities can be a hardware primitive with
per-pointer bounds and permissions. Open where it matters most here: temporal
safety. Revocation sweeps are the current answer and they are not cheap, which
is Fork 3 appearing again one level down.

**io_uring.** Settles that "the kernel establishes the channel and then leaves
the data path" works at scale — with a small number of rings and one privileged
counterparty. It does not settle context-to-context rings, where the number of
regions grows with the communication graph rather than with the number of
contexts. Expect a brokered path for the long tail and rings only for hot pairs.

**L4.** Prices synchronous IPC, and is the reference number for Fork 2's
synchronous branch.

**Singularity.** Prices the compiler-in-the-trusted-base branch, and
demonstrates the consequence recorded in the non-goals.

## What would falsify this

If E1 shows parked footprint cannot be made depth-independent without giving up
the ability to write ordinary sequential code, the density argument collapses
and what remains is Zircon with better accounting — worth having, but not this.

If E3 shows revocation cannot be made cheap at high churn without an
indirection that taxes every capability use, then dynamic instantiation is
priced out, and the design should retreat to long-lived services with static
authority graphs.

Either result is worth more than continuing to reason about it.

## Possible performance directions

**Learned kernel policies.** A small on-device model could learn when a person
usually opens an app and which files it reads. A service with access to those
observations could turn its predictions into cheap hints for readahead,
page-cache eviction, I/O queues, and scheduling. Run inference outside the hot
path, apply hints within the existing grants and budgets (I1–I3, I8), and keep
the deterministic policy available when predictions are absent or perform
poorly. Measure hint overhead and the cost of wrong predictions under load.

**Scheduling for input-to-photon latency.** Give frame deadlines an explicit
representation and carry them through the work that gates presentation, from
input handling through app updates, rendering, and composition. Test bounded
priority for those dependencies within the accounting tree (I8), with a bound
on how long runnable background work waits. Compare tail input-to-photon
latency and missed frames against the existing scheduler under load.

**Cheaper isolation.** Compare WebAssembly nanoprocesses, a memory-safe Rust
runtime sharing an address space in the style of Singularity, and CHERI
capabilities. Use hardware-separated contexts as the baseline and code admitted
by the trusted toolchain. A direct call across components is a fusion candidate
only where I9 permits it and where it preserves cancellation, ownership, and
charges. Measure parked footprint, call cost, and revocation under churn.

**Scheduling across compute and memory tiers.** Extend compute-effect placement
to choose among CPUs, GPUs, and NPUs and account for where their inputs live,
including tiered memory such as CXL. Prefer placement that avoids transfers
when a buffer can be shared directly. Keep sharing capability-scoped, make DMA
access explicit, and charge buffers until all users release them (I3, I8, I10).
Compare end-to-end latency and bytes moved, including any staging copies.

**Learned compute routing.** A small fixed-point neural network could rank
eligible CPU, GPU, and eventually NPU backends by predicted time to finish.
Inputs could include workload size, queue depth, recent timings, cached
pipelines, and transfer or readback cost. The scheduler checks capabilities,
budgets, and deadline constraints before ranking and keeps its deterministic
policy as a fallback. LinnOS used a small model to predict slow SSD requests
in the Linux block layer and reported 4–6 microseconds of inference overhead
per I/O. [LinnOS](https://www.usenix.org/conference/osdi20/presentation/hao)

Train and test in userspace first. Compare a model with one eight-unit hidden
layer against the current timing-based router and a simple estimate that adds
queueing, transfer, and execution time. Measure end-to-end p99 completion
latency under changing load, including the cost of collecting inputs and
running inference. Consider bounded in-kernel inference if the userspace
round trip materially reduces the gain. [Current compute router](#compute-effects)

For IP routing, keep exact prefix lookup and consider the model only for
choosing among valid next hops. Make that choice per flow or flowlet to limit
packet reordering. Compare it with direct congestion feedback such as CONGA.
[Linux routing lookup](https://docs.kernel.org/networking/fib_trie.html),
[CONGA](https://people.csail.mit.edu/alizadeh/papers/conga-sigcomm14.pdf)

**Persistent memory objects.** Explore a single-level store built on memory
objects managed by the filesystem service. Durable structures could be read
in place on suitable storage or mapped from NVMe-backed pages, avoiding a
parse and serialize cycle on each use. Use stable object IDs and versioned
layouts, authorize each open, and publish updates through the existing
copy-on-write root commit. Measure reopen cost and recovery after an
interrupted update.

**Speculative UI.** Make bounded precomputation a framework default for views
that can be prepared without external effects. Local interaction history
could predict the next screen so the framework can lay it out or render it
ahead of time. Reuse the candidate only if the action and input versions
match. Charge preparation to the app's budget, discard stale work, and yield
to foreground work. Execute external effects through the ordinary interpreter
when the action occurs.

**Incremental computation by default.** Use Salsa-style dependency tracking
or incremental view maintenance for derived app state and ordinary app
logic. Recompute the parts affected by changed inputs and reuse the rest.
Start with deterministic computations such as filtering, sorting, and view
derivation, with bounded caches charged to the app. Compare the result with
full recomputation and measure how much work a typical edit saves.

**Function-level lazy loading and layout.** Automate BOLT-style profile-guided
layout in the trusted build pipeline and test function-granularity loading
for cold code. Preserve the verifier's checks before loaded code can run.
Measure startup time, resident code size, and first-call latency to see
where finer-grained loading pays for itself.

## Notes

### Lessons from Bend

**Parallel work within one budget (I1, I8).** Bend 1's HVM2 runtime can rewrite
independent pairs of nodes in an interaction net concurrently. Bend 2 exposes a
binary fork/join operation. Independent branches can run together, and the
slower branch determines when the join can finish. A filesystem service could
use this shape to hash immutable blocks. Each branch needs only its input bytes.
The service keeps the device capability, and CPU time on every core counts
against the same budget. The runtime can choose the batch size while the OS
decides how much CPU time the service gets.
[Bend 1](https://github.com/HigherOrderCO/Bend1),
[HVM2 evaluation rules](https://github.com/HigherOrderCO/HVM2/blob/main/paper/HVM2.pdf),
[Bend 2 parallelism](https://github.com/bendlang/bend/blob/main/guide/GUIDE.md#parallelism)

**Ownership of a pending send (I4–I6, E2).** Bend 2 makes I/O handles affine.
Each operation consumes its handle and can return it for the next use. A
pending send could expose an affine cancellation handle. The channel would
still have to settle the race between receipt and withdrawal atomically.
Receipt transfers the payload and its charge together. Withdrawal returns the
payload to the sender and releases the peer-window reservation. Affine means
*at most once*, so the caller can also drop the handle. E2 should cover both
a dropped handle and sender exit while a receive is pending, and check who
owns the message and when the reservation is released.
[Bend 2 quantities](https://github.com/bendlang/bend/blob/main/guide/GUIDE.md#quantities),
[Bend 2 I/O handles](https://github.com/bendlang/bend/blob/main/guide/GUIDE.md#io-and-concurrency)

**Laws for channel fusion (I4–I6, I9).** Bend 2 lets an author state a law
independently of its implementation and supply a machine-checked proof. Apply
that pattern to I9 when the compiler fuses a send/receive pair into a direct
call. Alongside the authority check, require evidence that the fused call
preserves the protocol's withdrawal points, the owner charged while the
receiver stalls, and the bound on resources that peer can retain.
[Bend 2 laws and proofs](https://github.com/bendlang/bend/blob/main/guide/GUIDE.md#laws-and-proofs)

**Memory retained at a join (I7, E1).** Bend 2's fork/join example suggests
a parked-footprint test. Construct a chain of nested joins with one completed
sibling result of fixed size at each level. Park the deepest unfinished branch
and vary the depth. Record the scheduler descriptor, pending join records, and
bytes of sibling results kept live solely for resumption. If only the descriptor
stays constant, report the depth-dependent continuation cost and identify the
budget that pays it. I7 as written concerns the whole parked footprint.
[Bend 2 fork/join example](https://github.com/bendlang/bend/blob/main/guide/GUIDE.md#parallelism)

**Parallel frame experiment (I1, I5, I8, I10).** A scheduler transition
changes ownership of a continuation atomically. A generation-tagged lease
identifies the current core. A wake racing with a park leaves one queue entry.

The renderer model splits a four-pixel surface into two tiles. Each tile reads
the same immutable display list, preserves draw order, and owns a disjoint
output range. The join publishes only the wanted submission, after both tile
results are visible. Display scanout and DMA release can arrive in either
order. The frame is scrubbed after both have released it and before reuse.

The queue model gives each job two reservations and caps the charged bytes
and work per batch. A completed batch remains charged while it owns buffers.
At the next batch boundary, ready interactive work precedes background work.
These proofs count dispatches and work units. Hardware timing and the actual
CPU/GPU memory dependencies belong to the driver experiment.
