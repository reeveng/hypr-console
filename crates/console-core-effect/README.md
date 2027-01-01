# Console effects

Import operations through `console_core_effect`. Code using `console_program_contract`
or `console_program_lifetime` can keep its existing imports. All three expose
the same Rust types. Import the asynchronous runtime from `console_core_effect_hosted`.

See [Effect contracts for Console services](../../docs/architecture/effect-contracts.md)
for the observable guarantees and acceptance tests.

## Choosing a driver

- A portable effect borrows its provider for one run. Compose service operations
  before supplying the provider. Use `budget::call` or `budget::copying` when the
  provider must account for each attempted operation.
- Use `SingleEffectMachine::program` for pending work. The driver interprets the
  requested operation, returns a typed reply and preserves the pending transition
  if the step limit is exhausted. For a `portable::MultiEffectMachine`, use
  `portable::bounded::Transitions` as the source for `stream::pump`. The
  machine reserves credits when it commits a turn. A separate pull limit
  bounds each delivery pass. An empty queue yields `Stop::Pending`.
  [The refresh example](tests/the_pipeline.rs) returns a refused action in
  the sink error so the caller can decide whether to retry it.
- Use `Effect::from_portable` for short synchronous operations on shared hosted
  services. Use `AsyncLayer` or `ManagedRuntime::session` for a service used by
  several child fibers. Dropping a tracking handle signals interruption. The
  parent scope still owns cleanup and collects unjoined failures.

## Measuring an effect

[`budget::WorkerBudget`](../console-core-effect-budget/src/worker.rs) takes
a reader and a comparison function. A snapshot can be any owned value, such
as a time, a counter, or the keys present in a cache. The comparison receives
the earlier reading first. It can calculate a difference, check a limit, or
preserve both readings for a test.

Use `budget.measure(work, report)` for a portable effect and
`work.with_budget(budget, report)` for a hosted effect. Each run takes its
own pair of readings and forwards the original result. To compare several
steps, take readings with `budget.snapshot(&provider)` and pass any pair to
`budget.compare(before, after)`. The [budget tests](../console-core-effect-hosted/tests/the_budget.rs)
cover a borrowed provider, partial work on failure, repeated execution and
interruption.

The reader and reporter run on the driver. Keep them quick. For expensive
analysis, send a small report to an existing worker after the second reading.
Shared counters include concurrent activity. A net change in cache size
cannot tell how many entries were replaced. Choose a provider that exposes
the quantity you want to test. Use `budget::call` or `budget::copying` when
a limit must prevent work from starting.

## Bounds and recovery

Use `reconnect::reconnect` for a subscription that stays active until its
owner stops it. The caller supplies the attempt, monotonic clock and
interruptible wait. The [polling machine](../console-core-schedules/src/polling.rs)
alternates one probe with one pause. It ignores late replies after shutdown.
For a finite policy, `retry_scheduled` reports the last retryable error when
the schedule expires. Both recipes defer work until `run`.

The [event service](../console-device-events-service/src/sources.rs) also reserves
each planned restart through `rate_limiter::SlidingWindow<5>`. A healthy
connection can reset exponential backoff while the worker keeps its last
five reservations. The stop descriptor interrupts the wait.

A stream turn spends at most its specified pull count. `Pending` yields to the
caller and `End` finishes the stream. A sink owns each delivered item even if it
fails. Closing a queue rejects new offers and drains accepted items. Publication
to a full mailbox leaves every mailbox and the current value unchanged.

Transactions copy the state on the stack. Size the state and nesting depth for
the caller's stack. Return external work as data and interpret it after commit.
Only the supplied state rolls back. Providers must check current authority on
each use, enforce deadlines and bound the work of individual callbacks. A
nonblocking admission failure leaves retry timing to the caller. For fallible
cleanup, use `Resource` or `portable::using` so both failures can be reported.

[Pipeline tests](tests/the_pipeline.rs) cover deferred reads, pressure, resumption,
rollback and revocation. [Capability tests](../console-core-effect-hosted/tests/the_capabilities.rs) combine
schema decoding, transactions, layer leases, fibers and pooled services.

## Building a machine and its driver

Keep synchronous calculations and local choices in ordinary Rust functions
and enums. Use `console_core_state_machine` when history, outstanding work,
cancellation or recovery determines what can happen next. Use
`console_core_effect` for service calls, acquisition and cleanup.

When a decision needs an external result, the machine records the pending
work. Its driver runs the effect and returns the result as the next input.
An [actor's mailbox](../console-core-concurrency-actors/src/mailbox.rs) makes
the decision to save. The worker performs the write through the supplied
snapshot provider.

Bind a service with `work.provide(service)`. This builds a recipe. Calling
`.run(&mut ())` executes it. Use `work.run(&mut service)` when the caller
already owns a provider and will reuse it. The [actor tests](../console-core-concurrency-actors/tests/the_actors.rs)
exercise both late delivery and cleanup.

| When the machine needs to | Start here | Example |
| --- | --- | --- |
| Read a setting or open a file with a grant | [Platform services](src/platform_services.rs) | [Select a role, acquire services, shut down](../console-core-effect-hosted/tests/the_platform.rs) |
| Admit work, replace a timer or pause before retrying | [Time and recovery](src/time_and_recovery.rs) | [Scheduling](../console-core-effect-hosted/tests/the_schedule_policies.rs) and [admission](tests/the_admission_policies.rs) |
| Send requests and drain replies under a frame budget | [Channels](src/channels.rs) | [Bounded streams](tests/the_pipeline.rs) |
| Show partial search results or follow a feed | [Observation](src/observation.rs) | [Replacement, failure, cancellation and derived values](tests/the_reactive_stream.rs) |
| Share a service, lease or permit | [Resources](src/resources.rs) | [Sharing, revocation and release](../console-core-effect-hosted/tests/the_capabilities.rs) |
| Commit state or recover a workflow | [Execution](src/execution.rs) | [Checkpoints and conflicts](tests/the_workflow_recovery.rs) |
| Run a fiber | [Hosted effects](../console-core-effect-hosted/src/lib.rs) | [Runtime and cancellation](../console-core-effect-hosted/tests/the_async_runtime.rs) |

### Platform and diagnostics

Build `platform::Platform` with the providers available for this invocation.
Set absent roles to `()`. A program asks for the specific roles it uses via
`portable::service`. Select platform implementations at the host boundary.
A path component check is lexical. The provider still verifies the directory
grant, resolved target and current authority. The document filesystem uses
versioned file identities. Use the complete `File` as a key for files and directories.
A rename or move keeps the ID. A duplicate receives a fresh ID. Use `lookup`
or `next_child` to discover a child, then supply its own grant to `open`.
The [ConsoleOS volume guide](../../docs/architecture/effect-contracts.md#versioned-consoleos-volumes)
covers durable saves, receipt checks, mount limits and recovery.

The hosted `filesystem::open_nonblocking_read` effect
delegates to `console-core-filesystem-contract`. Its caller supplies the provider
and link policy. Use `read_bytes` or `read_text` with an explicit size limit.

Match `platform_error::PlatformError<E>` by variant. A `BadArgument` carries a
typed `ArgumentError` before dispatch. A `SystemError` carries the operation,
a portable category and the original `source: E`. Match the source when the
provider has a more specific recovery action. For example, a bounded text
read retains `ReadError::TooLong { limit }`, `ReadError::NotUtf8` or
`ReadError::Io`. An unrecognized native I/O kind keeps its original error.
Only a missing optional file should become absence.

`path::resolve` validates the whole route before the first lookup.
`terminal::read_line` distinguishes empty text, cancellation and end of input.
`platform_logger::FileLogger` escapes each record into a caller-sized buffer
and requests a single append. Its cursor advances only on a new revision of
the same file. Resolve an uncertain write before submitting another record.

Use `layer_memoization::graph` to acquire a dependency once per hosted graph.
Clones of the supplied layer share that instance. Separate graph runs acquire
independently. `platform_runtime::program` drains the main scope, runs shutdown
and then releases the platform. A failed acquisition skips both main and shutdown.
The runtime reports failures through the scoped logger, preserves the typed exit
and leaves ordinary interruption quiet.

`Runtime::with_logging` selects a destination and default threshold. A branch
may use `with_log_level`, `annotate`, `with_span`, `measure` and `log_failures`.
The four nearest distinct annotation keys travel with the branch. Only supply
public labels and values. The destination's own minimum still applies.
`console-core-logging` performs delivery. A host should use a bounded, nonblocking
writer and metric recorder. `redaction::Redacted` hides its contents from ordinary
formatting and requires an authorization effect for access.

### Scheduling

`repeat` starts immediately and repeats successes. `retry_when` retries selected
typed failures. `schedule` waits before every run and returns `None` if no runs
were scheduled. `repeat_until` and `repeat_while` also check successful results.
`repeat_or_else` supplies the count of completed successes, elapsed time and
last delay to one recovery action. Interruption and combined cleanup failures
remain visible to the caller.

Import `Policy` for `times`, `union`, `intersect`, `and_then` and `intervals`.
An immediate run consumes no recurrence. For example, `times(9)` permits up to
ten calls with `repeat` and nine calls with `schedule`. Fixed intervals subtract
the last execution time. Overruns yield and restart without accumulating missed
ticks. `random::jittered` acquires at most one fixed array of delay samples
per construction. Exhausting the samples stops the plan. Use a fresh plan
for each independent client. In-process timers require a running driver.

### Recovery and communication

Use `workflow::step` for stages that survive restarts. A fresh operation first
records its intent. Each later turn loads the record, runs at most one pending
stage and compares the stored revision before publishing a result. The host
must provide durable atomic writes and reconcile receipts by operation and stage
before repeating work. `testing::Memory` is a bounded simulation provider.

[console-core-event-delivery](../console-core-event-delivery/src/lib.rs) supplies
two [tested delivery policies](../console-core-event-delivery/tests/the_delivery.rs).

- `event_log::Reader` replays a bounded feed.
  Fragments stay live and a lagging cursor can report a gap.
- Use `publish_subscribe::Broadcast` or
  `subscription_reference::Subscription`. A full mailbox refuses the whole
  publication, preserving every reader's previous state.

A [scoped remote call](tests/the_service_boundary.rs) checks admission and
response identity, and closes the connection on both success and failure.
The session provider authenticates the peer and enforces byte limits and
deadlines during transport. Content formats stay with the application or service.

## Effect module inventory

This table maps the 149 named exports in the Effect 4.2.2 entry point to
their Rust implementations. It covers the main package only.

Short crate names below have the prefix `console-core-effect-`. Broadcast and subscription references live in `console_core_event_delivery`.

| Effect exports | Rust implementation and scope |
| --- | --- |
| `Effect`, `Effectable`, `Pipeable` | `portable::Effect` in `console-core-state-machine` and `Effect` in the hosted runtime. Use `pipe`, `and_then`, `map` or `Effect::from_portable`. |
| `Cause`, `Exit`, `Resource` | `console-program-lifetime-{cause,exit,resource}` preserve typed errors, interruption, panic defects and cleanup order. |
| `Context`, `Layer` | `context` and `layer` supply named borrows and portable constructors. `console-program-lifetime-{context,layer}` own synchronous scoped services. `AsyncLayer` shares its runtime’s scope. |
| `LayerMap`, `LayerRef` | `layer-map` and `layer-reference` select a leased layer by key or borrow the current service. A failed reload keeps the old service. |
| `Scope` | `scope` provides `portable::using`. The runtime drains child tasks and finalizers. `console-program-lifetime` also owns thread scopes. |
| `Runtime`, `Scheduler`, `ManagedRuntime` | `runtime`, `scheduler` and `managed-runtime` drive one root, park on timers or a reply and share a provider for one session. |
| `Clock`, `Duration`, `DateTime`, `Cron` | `clock` supplies runtime timers, `console-operating-system-waiting` supplies host clocks and `console-core-time` owns durations. `date-time` handles civil clock requests. `cron` matches supplied minute windows by month, day, hour and minute. |
| `Schedule`, `ExecutionPlan`, `Supervisor` | `console-core-schedules` and `console-core-effect-reconnect` own retry timing and combined policies. `execution-plan` selects a fallback for typed failures. `supervisor` shares recovery state across synchronous and hosted workers. |
| `Fiber`, `FiberDiagnostics`, `FiberHandle`, `FiberMap`, `FiberSet` | `fiber`, `fiber-diagnostics`, `fiber-handle`, `fiber-map` and `fiber-set` provide single-consumer joins, status, replacement and bounded tracking of scoped children. |
| `Deferred`, `Latch` | `deferred` provides a one-shot reply. `latch` implements the single-waiter `async_effect::Signal` also used for cancellation. |
| `Semaphore`, `PartitionedSemaphore`, `Pool` | `semaphore` and `partitioned-semaphore` use nonblocking permit guards. `pool` tries each caller-supplied service once. |
| `Queue`, `PubSub` | `queue` uses the existing bounded ring. `console_core_event_delivery::publish_subscribe` stages all mailbox updates together for a fixed readership. `console_core_state_machine::feed` supports dynamic followers and replay. |
| `Take`, `Pull`, `Channel`, `ChannelSchema`, `Sink`, `Stream` | `take`, `pull`, `channel`, `channel-schema`, `sink` and `stream` compose one-item steps with a bounded driver and separate read, transform and write failures. |
| `Ref`, `MutableRef`, `SynchronizedRef`, `SubscriptionRef` | `reference` reads or replaces a borrowed value. `synchronized-reference` attempts one serialized turn. `console_core_event_delivery::subscription_reference` publishes initial and committed values. |
| `ScopedRef`, `RcRef`, `RcMap` | `scoped-reference` swaps RAII services after successful acquisition. `reference-counted-reference` and `reference-counted-map` share local leases with weak retention and per-use authorization. |
| `TxRef`, `TxQueue`, `TxPubSub`, `TxSubscriptionRef` | `transaction::atomic` stages one copy of the value, queue, broadcast or subscription. One exclusive owner commits on success. Use a single state tuple for multi-field updates. |
| `TxDeferred`, `TxPriorityQueue`, `TxReentrantLock`, `TxSemaphore` | `transactional-deferred`, `transactional-priority-queue`, `transactional-reentrant-lock` and `transactional-semaphore` store the reply, ordered work, owner depth and available credits inside that same transaction. |
| `TxChunk`, `TxHashMap`, `TxHashSet` | Use fixed-size copyable Rust data in `transaction::atomic`. Growable collections and shared-memory STM retry are outside this implementation. |
| `Request`, `RequestResolver` | `request` binds queries to typed replies. `request-resolver` returns a result for each element of a fixed batch. |
| `Cache`, `ScopedCache` | `cache` checks authorization on every lookup and admits successful values up to a fixed limit. `scoped-cache` drops remaining entries when a program ends. No implicit eviction, expiry or concurrent miss coalescing. |
| `Config`, `ConfigProvider` | `configuration` drives a machine with typed read and replacement requests. `configuration::File` defines the record capability. |
| `Console`, `Terminal`, `Stdio` | `console` and `terminal` supply bounded line input, display and typed prompts. `standard-input-output` performs a single transfer on a supplied stream. |
| `Random`, `FileSystem`, `Path`, `PlatformError` | `random` requests bytes from `console-core-randomness`. `filesystem` and `path` cover granted documents, bounded native reads and child names. `platform-error` classifies failures while retaining the provider error. |
| `ErrorReporter`, `Logger`, `LogLevel`, `Metric`, `Tracer` | `error-reporter` separates local recording and authorized reporting. `platform-logger` routes diagnostics through `console-core-logging`. `metric` counts outcomes and records timing buckets. `console-core-tracing` records spans inherited by hosted effects. |
| `Schema`, `SchemaAST`, `SchemaGetter`, `SchemaIssue`, `SchemaParser`, `SchemaRepresentation`, `SchemaTransformation`, `StandardSchema` | `console-core-schema` owns structural descriptions, refinement, typed errors, codecs and transformations. `channel-schema` calls `decode_effect` on each item. TypeScript integration interfaces stay upstream. |
| `References` | Use typed service roles, inherited runtime context and explicit per-run settings. |
| `Array`, `Boolean`, `Bytes`, `ByteSize`, `Chunk`, `Data`, `HashMap`, `HashSet`, `Iterable`, `MutableHashMap`, `MutableHashSet`, `MutableList`, `NonEmptyIterable`, `Number`, `Option`, `Record`, `Result`, `String`, `Struct`, `Tuple`, `UndefinedOr` | Rust primitives, slices, arrays, iterators, standard collections and domain types. Use the existing byte, time and fixed-capacity collection crates where applicable. |
| `Brand`, `HKT`, `Newtype`, `Symbol`, `Types`, `Unify` | Rust generics, associated types, newtypes, tagged enums and traits. |
| `Equivalence`, `Order`, `Ordering` | [Schemas](../console-core-schema/README.md#comparing-and-selecting-values) own domain equality and order. Use `equivalent_effect` or `compare_effect` to defer validation and comparison. Key lookup uses the same schema rules. |
| `Combiner`, `Differ`, `Equal`, `Filter`, `Formatter`, `Function`, `Hash`, `Inspectable`, `Match`, `Optic`, `Predicate`, `PrimaryKey`, `Reducer`, `Utils` | Use Rust functions, pattern matching, iterators, comparison, hashing, formatting and project utilities. The root function re-exports belong here. |
| `Redactable`, `Redacted` | `redaction` hides values in Debug and Display output. Explicit authorization gates access. |
| `Arbitrary`, `BigDecimal`, `BigInt`, `Codegen`, `Glob`, `Graph`, `HashRing`, `IgnoreFile`, `JsonPatch`, `JsonPointer`, `JsonSchema`, `PathFilter`, `Rational`, `RegExp`, `SemVer`, `SemVerRange`, `TextDiff`, `Trie`, `Version` | Testing, algorithms, structured data, code generation, matching and version utilities. No general ports added in this capability split. |
