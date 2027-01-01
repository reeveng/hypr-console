# Explicit-Rust

A dylint suite for the rule this workspace is written to: no behavior that
matters should be implicit. It is the spirit of Elixir's `{:ok, value}` put to
Rust -- a call either says what it returns or says how it failed, and nothing
important happens because of a `bool`, an `as`, or a panic no one declared.

The rules after 026 say the same thing about cost. A line that allocates a
list, walks one twice over, runs a program per item or copies something in
order to lend it is a line whose price is nowhere on it, and a price no one
wrote down is a decision no one made -- which is the complaint the first
twenty-six make about types, arriving in the profiler instead of in the
compiler.

It is a workspace of its own, on a nightly of its own, excluded from the one
above by `exclude = ["tools/*"]`. Lint crates link against `rustc_private`,
which stable cannot do; `rust-toolchain.toml` pins the nightly and the
`rustc-dev` component it needs, and `cargo dylint` builds them on demand.

    just owner rayon     find the Console owner of a library capability
    just explicit-policy   check Cargo lint settings and inheritance
    just explicit        the local rules, by kind, by count
    just explicit-gate   run the merge audit
    just explicit-test   check lint configuration and compiler fixtures
    just explicit-fix PACKAGE   apply automatic fixes to one package
    just explicit-fix-branches -p PACKAGE --all-targets   apply the enum match rewrites
    just explicit-rust fix-all  apply and recheck fixes across the workspace and the UEFI kernel
    just explicit-batch audit   count findings and available fixes for all rules

## Shared analysis

The gate, batch runner, rule tests and owner lookup use the sibling
`../code-analysis` checkout. Set `CODE_ANALYSIS_ROOT` to an absolute path
for another location. Linked worktrees look beside the main checkout.
These commands fail if the shared checkout is missing. The legacy summary,
individual migration tools and architecture map still use local code.

Run `just explicit-gate --package console-core-never` for one package.
Repeat `--package` to include dependent packages. Use
`just explicit-batch fix --package PACKAGE` to preview a batch before
adding `--apply`. Reports go to `target/explicit-batch` in this checkout.
The [batch guide](migration-collector/BATCHES.md#merge-audit) describes
reviewed baselines and the deployment gate.

`just owner LIBRARY` uses the GitHub CLI to check the latest
`reeveng/hypr-console` revision. Confirm the suggested API meets the
operation's contract before changing dependencies.

## Writing Explicit Rust

Use [console-core-arithmetic](../../crates/console-core-arithmetic/src/lib.rs)
when a result should stop at the nearest limit. Import the matching trait
and write `count.within_limits_subtract(removed)` or
`width.within_limits_multiply(height)`. Three minus five gives zero for a
count and negative two for a signed coordinate. Division requires a nonzero divisor.
For constants, import `console_core_arithmetic::WithinLimits` and write
`let Ok(width) = WithinLimits(WIDTH).add(1);`. Rust can evaluate these
methods at compile time.

For durations, import `console_core_time::DurationArithmetic` and use the
same arithmetic names. Import `console_core_time::ElapsedTime` to write
`end.time_since_or_zero(start)` when a reversed clock should give zero.

Import `console_core_iteration::Reject` for iterators and
`console_core_iteration::RejectSome` for optional values. A true predicate
discards the item, so `words.reject(|word| word.is_empty())` keeps nonempty
words. Use `flat_map` when a mapping returns an optional value. EXPLICIT114
checks both method calls and qualified references to the standard adapters.

1. Trace the behavior from its normal entry point before editing. Find the type
   or crate that owns the decision and reuse its variants, error types, and
   boundary APIs. Before changing a signature, check its callers, trait
   requirements, and feature-gated uses. For a lint finding, read the rule's
   diagnostic and a relevant fixture when the intended rewrite is unclear.
2. Decide what each path means before choosing the syntax. Use `Option` for
   expected absence, a typed `Err` for failure, and a domain enum for outcomes
   callers act on. Keep operation outcomes in those types when storing them
   in fields or bindings (EXPLICIT110). Use exhaustive `match` on named
   variants for branching and put it in the initializer when a binding needs
   to handle separate cases.
   For a foreign non-exhaustive enum, preserve the original value or use the
   service's typed classification at the boundary. Bind an infallible
   `Result<T, Never>` with `let Ok(value) = compute();`. Put error propagation
   on its own statement, as in `let value = read()?;` (EXPLICIT001–008,
   016–017, 019, 023, 033, 038).
   For `unwrap_or`, `unwrap_or_else`, and `unwrap_or_default`, check the receiver.
   [EXPLICIT001](explicit001_fallible_result/src/lib.rs) covers `Result` and
   [EXPLICIT033](explicit033_no_unnamed_absence/src/lib.rs) covers `Option`.
   Match the error or the missing value where the fallback policy is decided.
3. Choose bounds and numeric policies before changing operations. Use `get`
   and decide what an absent index means. Name the conversion target and
   choose the arithmetic policy from the valid range and overflow behavior.
   Reuse [the workspace conversions](../../crates/console-core-number-conversion/src/lib.rs)
   where they fit. When lifting a `?` or rearranging a branch, preserve
   evaluation order, when a borrow ends or a value is dropped, and which work
   has already happened when a call fails (EXPLICIT010–011, 014–015, 017, 045, 051).
4. Finish one behavior through its callers and check it before broadening the
   edit. Run `cargo check -p PACKAGE --all-targets` and the relevant tests with
   the features that reach the changed code. Check affected dependent packages
   when an API changes. Use `just explicit-gate --package PACKAGE` for a focused
   lint audit. If the package already has findings, compare with a successful
   base-revision report using `--baseline` and the same scope and settings.
   Review the diff after any [automatic fix](#applying-automatic-fixes). Keep
   unsolved findings visible. Only [unsafe boundary exceptions](#where-a-rule-does-not-apply)
   can use a local `allow` or `expect`. Match the surrounding hand formatting.
5. Keep imported names consistent with their definitions. Qualify paths when
   names collide ([EXPLICIT106](#import-names)).

### Translating between models

Give each decision a name on the type that owns it. Separate three cases.

1. **Several names for one kind.** Derive `Words` on a fieldless enum.
   Use `#[schema(spoken, profile)]` to check both columns for duplicate
   spellings at compile time. Decode the input once. Match the kind inside
   a named operation such as
   [KeyboardCommand::for_button](../../crates/console-input-keyboard-service/src/gamepad.rs).
   Include the variants with no command. A new kind then requires an
   explicit decision. [Button](../../crates/console-input-gamepad/src/vocabulary.rs)
   owns both vocabularies and the order in which to try them.
2. **Rows supplied at runtime.** Use
   [first_by_key](../../crates/console-core-schema/src/selection.rs) when
   declaration order decides precedence. Use `unique_by_key` when only one
   match is valid. For work that needs a provider, `select_first` runs each
   row's effect until it returns `Selection::Take(value)` or fails.
   `Selection::Skip` continues. The caller receives the value or absence.
3. **Decisions that depend on history.** Give the state machine the current
   state and request. The keyboard maps a button to a command without
   memory. Key repeat needs to remember which element started the repeat.

Use the [schema guide](../../crates/console-core-schema/README.md#translating-between-representations)
for checked translations, equality and ordering. Reserve ordering for a
domain with meaningful order. Avoid deriving order just to find a key.

### Text representations

Keep the decoded value when passing data between operations. For example,
keep a file selection as a `PathBuf`. Converting it with
`path.to_str().map(str::to_owned)` makes a selected non-UTF-8 path look
like an empty selection. Use a reversible encoding when storing a path as
text, or return an explicit error if the format requires UTF-8.

For a structured text format, give one [schema](../../crates/console-core-schema/README.md)
the encoded form (`Encoded`) and the domain type (`Value`). Implement
`read`, `check` and `write` with the format's parser and encoder. Test
round trips with delimiters in field values and test malformed input.
When both sides can carry a collection, pass the collection directly.

[EXPLICIT142](explicit142_text_representation/src/lib.rs) warns about three
patterns outside methods implementing `console_core_schema::Schema`.

- Copying the result of `Path::to_str` or `OsStr::to_str` with `Option::map`.
- Collecting `str::split` into a vector of strings or string slices, directly
  or through one `map`, with a constant comma, semicolon, pipe or tab separator.
- Matching two or more unguarded string literals to unit variants, directly
  or inside `Some` or `Ok`. Use a checked vocabulary as described above.

The rule checks local expressions. It cannot infer a format from arbitrary
text or follow a conversion through helpers.

### Caller-provided storage

Start freestanding libraries with [the core profile](../../crates/console-development-architecture/HOST_SERVICES.md#freestanding-libraries).
Borrow inputs and return iterators over borrowed values where possible. For
fixed output, accept a mutable slice. For variable output, use an iterator
or a fallible sink. When an operation needs scratch storage, expose its
required size and check capacity before changing the output. Return a
typed error on insufficient storage. Document the amount written and how
to resume if the operation deliberately supports partial progress.

Keep owned adapters behind an optional `alloc` feature. A `std` feature can
enable it. [Byte sources](../../crates/console-core-byte-sources/src/lib.rs)
accept caller buffers, and [initialization files](../../crates/console-core-initialization-files/src/lib.rs)
collect borrowed iterators only for callers requesting owned results.

- [EXPLICIT143](explicit143_caller_storage/src/lib.rs) checks exported function
  and method signatures, trait declarations and public fields for resolved
  collection types including aliases and nested arguments. A private field
  can still hold an implementation's own storage.
- [EXPLICIT144](explicit144_hidden_scratch/src/lib.rs) flags direct construction
  of heap collections in public operations that take a mutable slice or array.
  It recognizes common constructors, collection, copying and formatting.
  It cannot follow arbitrary helper calls or prove a capacity check correct.
  Test short, exact and oversized buffers. EXPLICIT056 also checks common
  panicking slice operations.

The merge audit checks these rules in minimum-feature builds. For a focused check run

```sh
just explicit-gate --package console-core-byte-sources \
  --rules explicit143_caller_storage,explicit144_hidden_scratch --selected-rules-only
```

### Portable public contracts

Keep Rustix dependencies in target-specific Linux and Unix implementations.
Expose operations in terms of portable types such as `std::fs::File`,
`std::io::PipeReader`, `std::io::PipeWriter` and `std::io::Error`. A domain
type can own a native handle in a private field.

[EXPLICIT145](explicit145_portable_contracts/src/lib.rs) warns when public
signatures, fields, variants, trait bounds, associated types or re-exports
expose Rustix or `std::os` definitions. It resolves renamed imports and
type aliases, including local aliases for `RawFd`. Private helpers and
function bodies can use native types. The architecture checks separately
reject Rustix dependencies outside the permitted providers and Rustix leaks
in public interfaces. From `tools/explicit-rust`, run the compiler fixtures with
`cargo test --lib -p explicit145_portable_contracts`.

### State machines and effects

Run `cargo x solutions list` for tested examples and `cargo x solutions
search retry` to search their contents. For example, `cargo x solutions
show message-storage` demonstrates how to supply storage to a portable
effect. Run `cargo test -p console-development-tasks --doc` to check the examples.

If several fields describe mutually exclusive states, use an enum with each
variant's data on that variant. Keep state changes behind methods on the owning
type. Reuse the machine that owns the lifecycle. For a new lifecycle, use
[console-core-state-machine](../../crates/console-core-state-machine/src/lib.rs)
when requests arrive over time and handling depends on the current state,
especially for work that stays pending between requests. An enum and an owning
method can suffice for a synchronous update (EXPLICIT048, 076).

- Before editing a handler, sketch the affected state and request pairs with
  their next states and effects. Include requests that leave state unchanged.
  For pending work, decide which state owns it, when to clear it, and what
  happens on failure. Where cancellation, retries, or overlap can make a
  reply stale, carry the operation identity in the pending state and reply and
  check it before applying the result.
- Hand observations such as time and randomness in as inputs or requests.
  Offer a typed effect for external work that the handler needs done, such as a
  file read, a process call, or a wait. The driver performs the work and delivers
  the outcome as a request when the machine needs it. Keep the handler
  deterministic and infallible. Reuse existing events and effects from the
  [program contract](../../crates/console-program-contract/src/lib.rs)
  (EXPLICIT039, 041, 044, 077, 105).
- For a machine that produces at most one effect, use
  `SingleEffectMachine::apply_to` to update owned state that implements
  `Default`. Use `observe` when the machine itself is a small `Copy` state.
  Both commit the transition before handing the effect to the driver.
- Service entry points return a typed effect. Use the hosted
  `Effect<Value, Error, Dependency>` for work driven by the asynchronous
  runtime and `impl portable::Effect<Value, Error, Dependency>` for work that
  borrows its inputs or runs on a freestanding target. Supply the services
  when running the effect. The provider reports the outcome when called,
  and pure calculations can continue to return `Result` directly.
- Use `run` or `MultiEffectMachine::transition` to assert the resulting state
  and effects without real I/O. The [guide test](../../crates/console-core-state-machine/tests/machines/the_guide.rs)
  exercises a request sequence with `run`. The
  [download refresh tests](../../crates/console-application-browser/src/download_refresh.rs)
  cover coalesced requests and a reply received after a queue failure.
  Exercise the normal driver entry point when the change depends on how a
  request arrives or how an effect runs.

### Choosing the failure boundary

Before adding recovery, name the smallest unit that can safely end and
the owner that will observe its exit. A deterministic handler can decide
to stop. Keep that decision explicit and leave cleanup to the driver.

| What the component knows | Decision |
| --- | --- |
| The request is invalid and state is still trustworthy | Refuse that request and keep serving others. |
| A fresh attempt can succeed safely | Release the attempt's resources, reconcile any uncertain write, recheck authority and retry within the owner's budget. |
| The current state or configuration cannot support further work | End the effect, actor or program with a reason. Preserve the last trusted snapshot. |
| The owner cannot restore safe operation | Pass the failure and any cleanup failure to its own owner. |

Use a typed error for a failed operation. Use `retry_classified` or
`retry_when` when some failures are fatal. Plain `retry` selects every
ordinary typed error. Keep cancellation distinct. A long-lived subscription
may reconnect while its owner is active, with bounded attempts and backoff.
Explain what can change between attempts. For example, a bus can come back
online, but the process needs a new configuration to supply a missing address.

A program can emit `Effect::Stop(Exit::Failure(reason))`. The driver skips
later effects. For a [mailbox actor](../../crates/console-core-concurrency-actors/src/lib.rs),
give `Supervision` a pure `validate` function that matches the machine's state.
Return `Err(Fatal("…"))` for a terminal state. Use a public diagnostic.
The actor discards that turn's effects and state. Set `max_restarts` to
zero when a handler panic requires replacing the whole component. The
default allows one restart per mailbox lifetime. Use `scope.finish()` to
join and inspect the exit before deciding whether to start a fresh actor.

Test a refusal followed by a valid request, a transient failure followed
by recovery, exhaustion, cancellation during backoff and a fatal failure
with outstanding work. Check which effects ran, which replies were released
and what a replacement can restore. Verify the outer supervisor also honors
the intended stop policy. See the [actor tests](../../crates/console-core-concurrency-actors/tests/the_actors.rs)
and [program simulation](../../crates/console-program-runtime/tests/the_simulation.rs).

### Reviewing a decision

Follow a fact from observation to the action it authorizes. When multiple
callers combine the same facts, give one owner the complete decision. A
two-arm match is worth tracing when its result immediately feeds another
branch. Count the facts and the possible outcomes before choosing a type.

For a finite policy, write down the input dimensions, precedence, default
action and boundary values. Use exhaustive patterns for the combinations.
Check the implementation against independently expressed rules. Include
the cases where no action is allowed and fail on competing actions. The
[Wi-Fi policy](../../crates/console-application-settings-network/src/wifi/roaming.rs)
checks computed signal thresholds against the allowed reasons to change
networks over the full signal range.

For decisions with memory, use a row per event and a column per starting
state. Assert the next state and the emitted effects together. Include
repeated requests, failures, deadlines and replies after shutdown. The
[sampling tests](../../crates/console-application-status-bar/src/bin/console-bar/readings.rs)
check this table and exercise coalesced reads through the worker driver.

### Composing decisions across processes

Follow the [graphical login](../../crates/console-session/src/bin/session-start/desktop.rs)
from a launch to its next launch. The parent owns the current backend.
Its driver supplies a `DesktopHost` and returns one outcome after that
backend has finished cleanup. A cleanup failure stops the sequence.

| Decision owner | Observation | Work and boundary |
| --- | --- | --- |
| [Native startup](../../crates/console-compositor/src/native/startup/readiness.rs) | Time elapsed, stop, child exit, workspace reply | `StartupHost` waits on descriptors and probes the compositor. A final check catches a stop or exit during the probe before publishing the control address. |
| [Switch request](../../crates/console-compositor-core/src/session/switching.rs) | The session permits a switch attempt | The compositor policy requests a protection query or a guarded stop. The provider chooses the endpoint type and supplies the observations. |
| [Console compositor](../../crates/console-compositor-core/src/session.rs) | Protection at the instant it handles the stop | The service accepts only while unlocked. Both switching and logout require an explicit acknowledgement. A status query cannot authorize a later stop. |
| Graphical login | Switch, logout, launch failure or exit | A switch selects the other backend. A failed Console launch can recover to Hyprland. After an abnormal Console exit, only evidence that startup had yet to publish its control record permits recovery. |

The portable switch machine knows neither systemd states nor socket paths.
The login driver interprets the lock unit and selects the strategy. The
[Hyprland client](../../crates/console-compositor/src/session.rs) decodes its
lock report. The [native client](../../crates/console-compositor/src/native/record.rs)
reads the endpoint from a private record. The same machine runs in tests
with a numeric handle.

Each child handles one outstanding effect at a time. The driver runs it
to completion before delivering its reply. The tests inject providers to
check the order of calls, including paths that must skip a provider. If a
driver starts overlapping attempts, give replies an operation identity
before sharing the same machine between them.

### Checking effect contracts

Choose the boundary by what the caller receives. A value describes data.
An ordinary calculation reports its outcome with `Result<T, E>` (including
`Result<T, Never>` under EXPLICIT002). A transition contains the next state
and data describing the requested actions. An `Effect<T, E, R>` defers work
until the driver supplies `R`. Running a portable effect returns a `Result`.
The hosted runtime returns an `Exit` after cleanup, preserving interruption
and defects as well as typed errors. Keep the provider call that actually
does the work inside the interpreter. Constructing another effect around
an already completed call cannot defer it.

Use [`verify`](../../crates/console-core-state-machine-replay/src/transcript.rs)
when a property must hold after every request. Its callback sees initialization
and each transition, including silent ones, with both states and the ordered
effects. Return a typed error to stop at the first violation. Only this test
path clones the prior state. The [Downloads search tests](../../crates/console-application-downloads/tests/the_async_searches.rs)
check the same contract over each FIFO interleaving. A stale completion must
leave state unchanged and emit nothing, even when a later completion would
make the final state look correct.

For a deterministic machine with a `verify` check, use
[`exploration::Contract`](../../crates/console-core-state-machine-replay/src/exploration/search.rs)
to reuse the initialization and transition checks. Use `SingleContract` for
a `SingleEffectMachine`. The
[downloads test](../../crates/console-application-downloads/tests/the_async_searches.rs)
uses `generate` to enumerate repeated and out-of-order replies after a fixed
setup. Specify an action alphabet, depth and sample cap. The setup survives
shrinking, and a passing run reports only the number of histories sampled.

For a custom model with a finite set of actions, implement
[`exploration::Model`](../../crates/console-core-state-machine-replay/src/exploration.rs)
using the real transition. Include all decision-relevant data in the state's
ordering. Check effects in `step` even for a self-loop. `explore` checks the
reachable graph breadth first and returns a shortest failing action sequence.
Only `Proved` means the graph was exhausted, and only for that action set
and model. A limit gives `Bounded`. Passing supplied histories gives
`Sampled`. An empty action set or no samples gives `Unknown`.

Use `replay` on a witness. `sample` tries deleting actions up to the supplied
replay budget and keeps a deletion only if the same typed fault recurs.
Use `sample_with` to supply simpler action values in preference order.
Deletion and value replacement spend the same replay budget.
Keep changing payloads out of fault identity. The
[refresh test](../../crates/console-core-state-machine/tests/machines/the_exploration.rs)
checks three deliberately broken transitions. Each witness must trigger
the expected fault on the mutation and pass on the production transition.
The [handoff model](../../crates/console-core-state-machine-handoff/src/handoff/exploration.rs)
includes restarts, stale replies and lost acknowledgments.

For a rule that must hold for arbitrary inputs, state the condition on the
old state, request, new state and emitted work in a separate `proofs/` file.
Call the production transition through its public interface. Give the
verifier symbolic inputs, state the assumptions about the provider, and
cover the branches that could otherwise pass vacuously. Keep these checks
outside the normal build with `#[cfg(kani)]`. The [save laws](../../crates/console-program-contract/proofs/save.rs)
check individual transitions, including restart with a different observed
revision of the same file. The [sharing law](../../crates/console-program-contract/proofs/sharing.rs)
checks one reconnect with one queued write and symbolic grant IDs. A
reply for another grant must leave the write pending. Storage durability
and the authenticity of replies require separate provider checks.
Run `just kani-laws console-program-contract`
to check those laws. An invariant over arbitrary histories also needs an
initial-state proof and preservation across every admitted transition.

Declare the services each effect may use in `EffectDependencies::services`.
Implement the trait with an exhaustive match on the effect variants.
Return a literal service slice for each arm so the compiler can check it.
For example, Downloads needs both `Process` and `Panels` to launch a search
and request a redraw. Keeping the result requires `FileSystem` even when
the user has no cache directory.

[EXPLICIT111](explicit111_undeclared_service/src/lib.rs) reports an error when an effect
arm or its match guard reaches a recognized operation missing from its declaration. It follows
statically resolved local helpers and reports the call chain. It reads literal
service slices shared by an enum or returned by a match on its variants.
The [host operation classifier](shared/host.rs) is shared with the architecture
collector. It recognizes selected file, process, clock, environment, network,
console and scheduler operations. Function summaries cover other services.
Use [package host service limits](../../crates/console-development-architecture/HOST_SERVICES.md)
for direct host access. Portable CI checks every root workspace package
and treats omitted permissions as an empty list.

Put a service limit on a module or function using a separate documentation
line. The spelling and final period are significant.

```rust
#[doc = "Uses no services."]
mod lifecycle;

#[doc = "Uses services `FileSystem`, `Clock`."]
mod cache;
```

Each function must respect its own limit and every enclosing module limit.
A trait method's limit also applies to every implementation checked by the
lint, including implementations in other crates. A method cannot widen
the trait's limit. The decision methods on `MultiEffectMachine` and
`SingleEffectMachine` and the `EffectDependencies::services` declaration
use no services. A handler may return a read action. The driver owns the
call to the file provider.
On a function, the line also exports the complete set of services callers
must declare. Rust carries it in crate metadata even when the caller cannot
inspect the body. See [LocalFiles::run](../../crates/console-operating-system-unix-atomic-writes/src/lib.rs)
and [frames::tell](../../crates/console-panel-user-interface/src/frames.rs).
To require explicit evidence for every call the lint visits, add this line
to the function, trait method, implementation or module. For example, the
[refresh machine](../../crates/console-core-state-machine-refresh/src/refresh.rs)
inherits its empty service limit from `MultiEffectMachine`.

```rust
#[doc = "Uses no services."]
#[doc = "Reject unknown services."]
mod decisions;
```

The `EffectDependencies::services` trait method applies this policy to
every implementation. Decision methods can opt into it individually.
With this policy, EXPLICIT111 rejects indirect calls, unresolved trait methods
and external helpers without supported summaries. It accepts known pure
operations and checks declared requirements against each applicable limit.
When a concrete implementation omits a summary, callers use the trait
method's summary. The implementation must satisfy the trait's limit even
when it declares a different limit of its own.
The policy alone requires known requirements without setting a limit. Existing
limits without this policy still reject known excesses during migration.
Run the Explicit Rust compiler pass to enforce these checks. Plain Cargo builds
do not load Dylint. A summary is a promise at the boundary. The checker does
not infer arbitrary deferred closure bodies, implicit drop behavior or
payload-dependent service lists. Keep actual grant checks in the driver.

For permissions that depend on the request, capture the allowed operation
before moving the old state. Call `Transition::authorize` on the proposed
transition. The callback sees the resulting state and each effect in order.
Keep the callback free of side effects. Run the returned batch only after
every check passes. The [Downloads driver](../../crates/console-application-downloads/src/searches.rs)
checks the operation, search identity, kind and job status. It closes the
workers on a violation.

### Locks and cleanup

[EXPLICIT112](explicit112_blocking_scope/src/lib.rs) reports an error for a
recognized wait or I/O operation in a `Drop` implementation. It also checks
for waits while a local standard mutex or read/write guard can still be held.
Drop guards before joining workers. A condition variable may consume the
guard it releases while waiting. Other guards must already be released.

Prefer one lock at a time. If nesting is required, put a line such as
`#[doc = "Lock rank 1."]` on the type **inside** the first lock and a higher
rank on the type inside the second. Every held guard must have a lower rank
than every acquisition reached directly or through a local helper. Unknown
and equal ranks are rejected. For a leaf lock protecting a plain value,
the rank can go on the lock field. Use a named payload when the guard
itself needs to remain live across another acquisition. The
[AV1 scheduler](../../crates/console-core-video-decoding-aomedia-video-1/src/internal.rs)
uses both forms.
[Music](../../crates/console-music-playback/src/sounding.rs) takes the
playback state lock before the sleep inhibitor lock and releases both
before requesting an inhibitor. The [compiler fixtures](explicit112_blocking_scope/examples/critical.rs)
exercise moves, branches, explicit release, and reversed acquisitions.

Run cleanup explicitly after the last user of a resource finishes. Save the
operation's result, run the release effect on both success and failure, then
return the result. For example, [WorkQueue::drain](../../crates/console-operating-system-workers/src/host/work_queue.rs)
joins workers through the executor after the caller releases any queue lock.
The effect runs synchronously on the caller. Consume the owner or take its
handles so a later destructor cannot repeat the work. Keep a fallback for
unwinding and for cancellation before the release effect runs.

For a fallback that must finish synchronously, call
[`portable::run_on_drop`](../../crates/console-core-state-machine-contract/src/portable.rs)
directly in `Drop`. Pass the release effect, `self`, and a nonempty
literal explaining the lifetime guarantee. A method taking `&mut self` and
returning a `Result` already implements the portable effect interface, as in
the [camera stream](../../crates/console-operating-system-linux-camera/src/lib.rs).
The runner returns the effect's result to the owner. EXPLICIT112 still
checks other calls in the destructor, indirect calls to the runner, and
waits under a guard.

Use [TemporaryPath](../../crates/console-operating-system-unix-atomic-writes/src/filesystem/temporary_path.rs)
for an exclusively owned file or scratch directory. Call `moved` immediately
after a successful rename. Run `cleanup()` with the filesystem to report
failures through the owner's callback, or call `remove` to handle a deletion
error directly. Scope exit removes an unreleased path synchronously.

The guard check uses whole local variables in compiler MIR. It skips test
functions and test modules, where a lock often serializes a shared fixture.
Guards stored in containers, deferred work and indirect calls can escape
analysis. The destructor check follows statically resolved local helpers.
For intrinsic destructor work, document the invariant at the operation
and test the cleanup path.
These checks do not prove deadlock freedom.

The [resource proof](../../crates/console-program-lifetime/proofs/resource.rs)
checks one acquisition across all modeled body and release outcomes. The
host tests cover actual unwinding, including failure during cleanup.

```sh
just explicit-gate --package console-application-downloads \
  --rules explicit111_undeclared_service,explicit112_blocking_scope --selected-rules-only
cargo kani -p console-program-lifetime --no-default-features --lib --harness release_obligation
cargo test -p console-program-lifetime --lib
```

## CI

The Rust checks workflow runs EXPLICIT111 on all workspace targets with
all features enabled. It also runs the exploration, replay, budget and
single-use handle tests independently of which files changed.

`just explicit-test [BASE]` validates Legion's configuration, runs all shared
compiler fixtures and checks the regression gate. The optional Git base is
validated for compatibility. Legion and the shared rules have separate
histories, so a Legion diff cannot safely narrow the fixture set.
For a focused check while editing a rule, run
`just test-rules -p explicit113_function_size` from the code-analysis checkout.
These tests check that invalid examples still produce the expected diagnostics
and valid examples stay clean.
The blocking fixtures compile against our real locks, workers and filesystem
runner. When a method moves, check the operation table and the fixture together.
A missing diagnostic can otherwise go unnoticed in both revisions of an audit.

The configuration tests require every root workspace member to inherit the
workspace lints. They check literal `dylint_lib` predicates against the lint
workspace's Cargo metadata, including in code disabled on this target. They also
check that a gated Explicit Rust `allow` or `expect` names the corresponding
rule. Clippy attributes can be written directly with a reason.

`just explicit-policy`, `just explicit-test` and `just explicit-gate` also run
the [repository test](../../crates/console-repository/tests/explicit_allowances.rs)
for [permitted exceptions](#where-a-rule-does-not-apply). Run it independently
with `cargo test -p console-repository --test explicit_allowances`.

The Rust checks workflow compares Explicit Rust findings in changed workspace
packages and owned forks against the base revision. It uses the same default
and all-features audit as `just explicit-gate`. CI runs the audit so commits can
be made without a local Dylint build.

When a change edits the lint suite, CI applies those lint sources to its
temporary base checkout before auditing. Both revisions are measured with the
same rules, so existing calls can be reported separately from newly added ones.

`just unsafe-rust` checks the repository’s Rust sources with the compiler lexer.
It covers source gated by features or target architecture as well as standalone
packages, build scripts, benchmarks, and lint fixtures. The kernel, UEFI
provider and device and kernel lint fixtures have their own inventory in
`tools/unsafe-rust-kernel-baseline.txt`. It includes inline assembly and
volatile access, and records the contents of multiline unsafe blocks.
Inspect it with `just unsafe-rust --inventory-kernel`. The initial snapshot
records existing source. It does not certify that a human reviewed it.
CI checks the exception lists against the base revision and rejects additions. After removing
an exception, refresh the list with
`just unsafe-rust --inventory > tools/unsafe-rust-baseline.txt`.
The Linux Vulkan adapter has a separate inventory for its driver calls, memory
mapping, and DMA buffer import. The same check rejects growth in that inventory.
Refresh it with `just unsafe-rust --inventory-vulkan > tools/unsafe-rust-vulkan-baseline.txt`.
Compiler-level `forbid(unsafe_code)` still checks local macro expansions
when the crate is built.

The default Rust AV1 decoder and the standalone Servo worker already forbid
unsafe Rust in their crate roots. The optional AV1 C ABI and unchecked mode,
the standalone WebKit worker, WASM exports, native calculator entry, and
allocator benchmarks keep their current interfaces during the migration. Their
unsafe sites count against the same repository baseline as the Linux device,
process, and login boundaries.

## The rules

    EXPLICIT001  a failure met is a failure said
    EXPLICIT002  functions declare their outcome through Result or Effect
    EXPLICIT003  Result<T, !> is forbidden; the name is Never
    EXPLICIT004  unwrap / expect / panic / todo / unimplemented / unreachable, plus assertions in fallible production functions
    EXPLICIT005  fallible values must be handled or propagated
    EXPLICIT006  Option is for `may not exist`, not for errors
    EXPLICIT007  return named outcomes from functions and closures
    EXPLICIT008  no bool parameters
    EXPLICIT009  discarded #[must_use] values must be `let _ = …`
    EXPLICIT010  no implicit numeric coercion
    EXPLICIT011  no `as` casts
    EXPLICIT012  unsafe must carry a // SAFETY: comment
    EXPLICIT013  a block that decides something gets a blank line around it
    EXPLICIT014  no indexing or slicing; ask with `get` and meet the `None`
    EXPLICIT015  no bare integer arithmetic; the policy has a name
    EXPLICIT016  no wildcard arm on a match over an enum, foreign ones included
    EXPLICIT017  `?` stands alone: the whole of a statement, never buried
    EXPLICIT018  an `allow` carries its reason, in the attribute
    EXPLICIT019  match current states exhaustively, without boolean queries, comparisons or guards
    EXPLICIT020  no comments; a `//!` head and a `// SAFETY:` are the two that stay
    EXPLICIT021  no waiting on the clock; ask for the thing, and keep asking
    EXPLICIT022  no settling on a number of seconds on the handheld; ask it
    EXPLICIT023  no `let … else`; the `match` goes in the initializer
    EXPLICIT024  no two parameters the compiler would take in either order
    EXPLICIT025  no number standing for a case the type does not declare
    EXPLICIT026  an environment variable is read in the crate that owns it
    EXPLICIT027  no collection made only to be walked again
    EXPLICIT028  no list searched from inside a loop
    EXPLICIT029  no program run and no file read from inside a loop
    EXPLICIT030  no copy allocated only so a borrow of it can be handed over
    EXPLICIT031  no list walked by counting to its length
    EXPLICIT032  no iterator walked to its end to answer a yes or a no
    EXPLICIT033  no `None` answered by a value no one wrote down
    EXPLICIT034  an answer that is the point of a call says `#[must_use]`
    EXPLICIT035  a thread's lifetime is said where the thread is started
    EXPLICIT036  no program named by a string literal
    EXPLICIT037  no number laid out in the machine's own byte order
    EXPLICIT038  a fault is a type, not a sentence
    EXPLICIT039  the clock is read at the edge and handed inward
    EXPLICIT040  a file is written whole or not at all
    EXPLICIT041  a program written to the contract says what it prints
    EXPLICIT042  a program ends by returning from `main`
    EXPLICIT043  a program that listens to an event group stops listening to it
    EXPLICIT044  a function decides from what it was handed
    EXPLICIT045  a conversion names the type it becomes
    EXPLICIT046  a jump out of a nested loop says which loop it leaves
    EXPLICIT047  a closure takes what it writes, rather than holding it
    EXPLICIT048  a type spells no state it does not have
    EXPLICIT049  a function does not reach itself; the depth is a loop's to count
    EXPLICIT050  a function fits on a screen
    EXPLICIT051  a number has a width the source says; no usize
    EXPLICIT052  the kernel is asked through rustix, never through libc
    EXPLICIT053  no `while`; a loop names where it stops
    EXPLICIT054  no `loop`; walk a list, an iterator or a source of events
    EXPLICIT055  an iterator with no end in it is a loop with no bound
    EXPLICIT056  a std call that panics without looking like it, including zero steps and wrapping division
    EXPLICIT057  a blocking read or wait needs a deadline, including child process waits
    EXPLICIT058  an `unsafe` is held to where it is written
    EXPLICIT059  the unchecked spellings are promises, not shortcuts
    EXPLICIT060  a discarded fault with nothing said at the discard
    EXPLICIT061  behaviour that exists in one profile and not another
    EXPLICIT062  a warning silenced by region rather than answered
    EXPLICIT063  a fault met by an arm that does nothing
    EXPLICIT064  outside data read by a type that accepts more than it says
    EXPLICIT065  a checked constructor or conversion with a route around the check
    EXPLICIT066  the heap reached for after init, in a crate that flies
    EXPLICIT067  a quantity that is a bare float in a signature
    EXPLICIT068  a value the whole process shares, which nobody handed anybody
    EXPLICIT069  a threading promise written without its reason
    EXPLICIT070  two discriminants one bit apart, on a wire
    EXPLICIT071  floats compared with `==` rather than asked
    EXPLICIT072  a call the call graph does not hold, in a crate that flies
    EXPLICIT073  a name that means two values in one scope
    EXPLICIT074  a type handed across an `extern` signature needs a pinned layout with const assertions
    EXPLICIT075  nesting past six or parameters past eight
    EXPLICIT076  a state field assigned from outside the type that owns it
    EXPLICIT077  a decision read from a source nobody handed in
    EXPLICIT078  a proc macro's output in a crate that flies
    EXPLICIT079  a task loop with no kick in it, in a crate that flies
    EXPLICIT080  a `macro_rules!` with no reason at it
    EXPLICIT081  a value nobody owns: no `Arc`, no `Rc`, no `Weak` of either
    EXPLICIT082  a line a shell reads, assembled rather than written
    EXPLICIT083  a path followed by root, in a crate that runs as root
    EXPLICIT084  a path asked whether it is there before it is used
    EXPLICIT085  a name kept in a directory everybody can write to
    EXPLICIT086  a name joined to a path that nobody checked for climbing
    EXPLICIT087  stream reads, whole-file reads of runtime paths, and child output capture need byte limits
    EXPLICIT088  allocation, stream, and decoder limits need an independently bounded size
    EXPLICIT089  text made out of what was not text, lossily
    EXPLICIT090  a descriptor held as a number
    EXPLICIT091  a descriptor made without `CLOEXEC`
    EXPLICIT092  root given up out of order
    EXPLICIT093  a program started by root on an inherited environment
    EXPLICIT094  a secret held as a plain string
    EXPLICIT095  a call in a signal handler or before `exec` that may take a lock
    EXPLICIT096  memory declared rather than checked, including raw reads and manual destruction
    EXPLICIT097  a channel with no bound
    EXPLICIT098  JSON decoded into a `Value` and walked
    EXPLICIT099  a path or an address compared as text
    EXPLICIT100  certificate verification switched off
    EXPLICIT101  a mode that lets everybody write, or runs a file as its owner
    EXPLICIT102  a mode set by name after the file was made
    EXPLICIT103  a thread started for each item of a list
    EXPLICIT104  a secret typed out in the source
    EXPLICIT105  a machine handler waiting for external work
    EXPLICIT106  an import renamed with `as`
    EXPLICIT107  filesystem archive extraction needs a confined destination and expanded-output budgets
    EXPLICIT108  host operations go through the packages that own them
    EXPLICIT109  use the duration owned by console-core-time
    EXPLICIT110  store named states and their data instead of boolean flags
    EXPLICIT111  a service missing from an effect declaration or outside a declared limit
    EXPLICIT112  a blocking destructor, a wait under a guard, or an unordered lock acquisition
    EXPLICIT113  cyclomatic complexity past six or parameters past five, including the receiver
    EXPLICIT114  use reject for exclusions and flat_map for optional results
    EXPLICIT115  reject lossy arithmetic in accounting and generation changes
    EXPLICIT116  carry operation identity into completions
    EXPLICIT117  require authority at privileged boundaries
    EXPLICIT118  keep raw device access in owning modules
    EXPLICIT119  bound decoded output independently of compressed input
    EXPLICIT120  record review of kernel unsafe operations
    EXPLICIT121  declare and check machine transition contracts
    EXPLICIT122  identify candidates for explicit state machines
    EXPLICIT123  name monotonic instants through their clock
    EXPLICIT124  use iterate for open-ended steps driven by repeated unit
    EXPLICIT125  use workspace worker budgets, supervised scoped joins and lock recovery
    EXPLICIT126  use workspace saturation and elapsed-time operations
    EXPLICIT127  resolve user directories through console-device-locations
    EXPLICIT128  distinguish a complete bounded read from a prefix
    EXPLICIT129  parse finite f64 input through FiniteF64
    EXPLICIT130  preserve grapheme clusters when shortening text
    EXPLICIT131  decode hexadecimal bytes through console-core-bytes
    EXPLICIT132  encode paths before formatting file URLs
    EXPLICIT133  prefer workspace implementations of external library capabilities
    EXPLICIT134  resolve the current executable through the program provider
    EXPLICIT135  use shared URL decoders and POSIX word quoting
    EXPLICIT136  derive enum spellings from the variants
    EXPLICIT137  use Ring for circular list navigation
    EXPLICIT138  use the shared percent and text decoders
    EXPLICIT139  use Query for case-insensitive substring searches
    EXPLICIT140  use fitted when clamping to an integer maximum
    EXPLICIT141  name checked index and offset conversions
    EXPLICIT142  keep structured text conversions in their schema
    EXPLICIT143  let callers choose storage for freestanding APIs
    EXPLICIT144  expose scratch storage in caller-buffer operations
    EXPLICIT145  keep native platform types out of public contracts

EXPLICIT113 holds a function to Orbit's blocking scores: cyclomatic
complexity at six, and five parameters with the receiver among them.
Complexity starts at one; each match arm, loop, `?`, `&&` and `||` adds a
point. EXPLICIT019 also denies `if`, match guards, `&&` and `||`. Nested functions
keep their own scores, and a closure counts toward the function that wrote
it. EXPLICIT075 still holds nesting and eight parameters, and EXPLICIT050
still holds a body to a screen.

EXPLICIT110 checks the types of fields, bindings and constants regardless
of their names. It includes atomic flags, tuples, arrays and common containers.
Keep the current state and its data together. EXPLICIT007 checks function
and closure results, including nested boolean payloads.

### Host operation ownership

EXPLICIT108 checks resolved calls, function references, and public re-exports
of restricted host APIs. Its diagnostic points to the workspace API to use.
Code can pass around standard-library values such as `Path` and `File` and
configure an `OpenOptions` to pass to the filesystem provider.

| Host boundary | Workspace API |
| --- | --- |
| Files and directories | `console-operating-system-atomic-writes`, with `console-operating-system-directory-listing` for recursive traversal |
| Executable selection | `console-device-external-programs` and `console-device-internal-programs` |
| Child execution and capture | `console-operating-system-processes` and `console-program-lifetime` |
| Unix sockets | `console_operating_system::unix_stream` and `unix_datagram` |
| Environment locations and temporary paths | `console-device-locations` for user and session locations, `console-device-external-programs` for executable `PATH`, and `console-operating-system-temporary-directories` for `TMPDIR` and directory creation |
| Clocks and sleeping | `console-core-time` and `console-operating-system-waiting` for monotonic time and scheduled polling. `console-operating-system-wall-clock` for the shared wall-clock effect, and `console_operating_system::wall_clock` for its hosted provider |
| Threads and queues | `console-operating-system-workers` and `console-program-lifetime`, with `console-core-concurrency::Workers` for an injected executor. Request a worker limit through `console-operating-system-processor-budget` and run it with the target-selected provider from `console_operating_system::processor_budget` |
| Entropy | `console-core-randomness` |
| Library diagnostics | `console-core-logging`, with `Effect::Print` for output through the program contract |
| Program arguments | Read at the executable entry point and parse with `console-core-arguments` |

EXPLICIT026 covers dynamic and service-specific environment reads. EXPLICIT087
covers unbounded reads. Use `console-core-bounded-reads` for streams and
`console-operating-system-atomic-writes` for bounded file reads.

Run the ownership check for one package with the existing merge audit.

```sh
just explicit-gate --package PACKAGE --rules explicit108_owned_host_operations --selected-rules-only
```

Preview provider substitutions with the batch fixer. Add `--apply` to run
the checked migration.

```sh
just explicit-batch fix --package PACKAGE --rules explicit108_owned_host_operations
```

The rule resolves aliases before matching calls. For `Instant::now()` it
looks for a borrowed `MonotonicClock` parameter with the same instant type
and runs `monotonic_time()` against that clock. The observation changes
while the type of the stored instant stays the same. Executables with
`console-operating-system-waiting` can also use `SystemMonotonicClock` for direct reads and
elapsed time. Wall-clock reads need a separate decision.

Metadata, link, canonicalization and read-only open calls can use a mutable
`FileSystem` parameter or the executable's `LocalFiles` provider. Path
methods borrow the original path. On an open file, `metadata()`, `sync_all()`,
`set_len()`, `set_modified()` and `set_permissions()` use `run_shared` with that
file. Setter arguments must be simple values so evaluation order is preserved.
Directory iteration requires review
because the provider returns its own directory entry type.
Ambiguous or possibly shadowed parameters, missing providers and operations
that need a new policy such as a byte limit still require review.

### Duration ownership

EXPLICIT109 rejects imports, re-exports, and paths that name the standard
library's duration. Store and exchange spans as `console_core_time::Duration`.
The alias works directly with standard-library and foreign APIs. State,
requests, and effects carry durations, and drivers supply clock observations.

The batch fixer can replace direct paths such as `std::time::Duration` and
`core::time::Duration` when the crate already has access to the workspace
alias. It preserves visibility, local names and conditional attributes on
simple grouped imports such as `use std::time::{Duration, Instant};`.
Nested groups, comments inside a group and wildcard imports require review.
To preview both time rules together, run

```sh
just explicit-batch fix --package PACKAGE --rules explicit108_owned_host_operations,explicit109_owned_duration
```

### Choosing workspace implementations

EXPLICIT123–135 start at `Warn`. The merge audit includes their findings.
The API checks use resolved Rust definitions so an import alias keeps the
same policy and an unrelated method with the same name stays usable.

| Rule | What it checks | What to use |
| --- | --- | --- |
| [EXPLICIT123](explicit123_owned_instant/src/lib.rs) | Imports, re-exports and paths naming `std::time::Instant` | `C::Instant` where `C: console_core_time::MonotonicClock`. Hosted drivers can use `console_operating_system_waiting::clock::Instant` with the `std` feature. EXPLICIT108 checks the clock read itself. |
| [EXPLICIT124](explicit124_owned_iteration/src/lib.rs) | A `for`, fold, search, scan or for-each driven directly by `repeat(())` or `repeat_with` yielding unit | Use `console_core_iteration::iterate` with `Step::Again` and `Step::Halt`. Carry the deadline, budget or shutdown condition in the state. For deferred steps use `console_core_effect_iteration::iterate_effect`. Bounded iterators such as `repeat_n` and `take` stay usable. |
| [EXPLICIT125](explicit125_owned_concurrency/src/lib.rs) | `thread::available_parallelism` and `ScopedJoinHandle::join` | Request `console_operating_system_processor_budget::worker_limit` or use the supplied executor's `Workers::parallelism`. Pass the limit through `Cores::limited` to `console_operating_system_workers::map`. Use `console_program_lifetime::threads::join_scoped` for supervised joins. |
| EXPLICIT125 | `PoisonError::into_inner` | Only when protected state remains valid after an interrupted update, pass the lock result to `console_core_synchronization::nonpoison::unpoison` or `try_guard`. Keep failure handling explicit when recovery requires validation or repair. |
| [EXPLICIT126](explicit126_owned_arithmetic/src/lib.rs) | Standard integer and duration saturation with a matching workspace operation, and `Instant::duration_since` or `saturating_duration_since` | Use the [workspace arithmetic traits](#writing-explicit-rust) and `ElapsedTime::time_since_or_zero`. Use checked operations when overflow or reversed observations indicate failure. The rule leaves checked time differences and fallible `SystemTime` comparisons alone. |

The batch fixer replaces direct `std::time::Instant` paths and simple grouped
imports when the hosted alias is available. It keeps aliases and visibility.
Nested imports and the choice of a generic clock require review. Preview
all three time and host operation rules together with

```sh
just explicit-batch fix --package PACKAGE --rules explicit108_owned_host_operations,explicit109_owned_duration,explicit123_owned_instant --selected-rules-only
```

### Recognizing a shared implementation

[EXPLICIT133](explicit133_prefer_workspace_crates/src/lib.rs) maps external
crate names to the workspace APIs that cover their common uses. It checks
imports, re-exports, paths starting at an external crate and macro calls.
The implementing crate can use its own backend. The check covers Rust code
and does not inspect unused Cargo dependencies.

The mapping covers byte encodings, checksums, compression, archives, XML,
CSS, images, vector paths, QR codes, fonts, text shaping, audio, Unicode,
logging, tracing, identifiers, fixed-capacity vectors, perfect hashes,
command-line parsing, shell quoting, configuration files, temporary directories,
directory traversal, user locations, hardware addresses, URL decoding and
parallel work.

For a new entry, check the workspace API's supported formats, features and
error behavior. Where a caller needs a capability the owner lacks, explain that
requirement at the use site. A warning identifies an overlap and leaves
the decision to change behavior to the caller.

The other rules catch code that implements a similar operation directly.

| Rule | What to review | Workspace API |
| --- | --- | --- |
| [EXPLICIT127](explicit127_owned_locations/src/lib.rs) | Joining or pushing a known XDG location onto a variable or field named for the home directory, such as `home.join(".config/app")` | Use `console_device_locations::Base` or `Folder`. Choose `user()` for the configured location or `under(home)` for a supplied home. |
| [EXPLICIT128](explicit128_owned_bounded_reads/src/lib.rs) | Reading a `std::io::Take` to EOF can silently return a prefix. EXPLICIT087 already covers unbounded reads. | Run `console_core_bounded_reads::bytes` or `text` on the original reader when excess input must produce `ReadError::TooLong`. Keep intentional prefix and frame reads bounded. |
| [EXPLICIT129](explicit129_finite_float_input/src/lib.rs) | Parsing an `f64` can accept NaN or infinity, even from a decimal exponent | Parse `console_core_finite_numbers::FiniteF64` and handle `ParseError`. |
| [EXPLICIT130](explicit130_grapheme_truncation/src/lib.rs) | Collecting `chars().take(n)` or `chars().skip(n)` into a string can split a visible character | Use `console_core_text_boundaries::UnicodeSegmentation` with `ClusterKind::Extended` for display text. A protocol may specify a scalar count instead. |
| [EXPLICIT131](explicit131_owned_hex_bytes/src/lib.rs) | `u8::from_str_radix(text, 16)` accepts variable-width numbers | For byte pairs use `console_core_bytes::hex::decode_pair`. For a sequence use `hex::decode` with the `alloc` feature. |
| [EXPLICIT132](explicit132_file_url_format/src/lib.rs) | A format placeholder immediately after `file://` or `file:///` | Pass the path to `console_operating_system_file_uniform_resource_locators::url` before interpolating the full URL. |
| [EXPLICIT134](explicit134_owned_program_lookup/src/lib.rs) | `std::env::current_exe` calls, references and public aliases | Use `console_device_internal_programs::current_command`, `beside_this_program` or the supplied `InternalPrograms::current_executable`. |
| [EXPLICIT135](explicit135_owned_escaping/src/lib.rs) | Removing a file or data URL scheme by hand, or replacing apostrophes with a POSIX quote escape | Use `console_operating_system_file_uniform_resource_locators::path` after validating the authority, `console_core_uniform_resource_locators::DataUrl::process` or `console_core_shells::quote_word` as appropriate. |
| [EXPLICIT136](explicit136_derive_words/src/lib.rs) | An inherent method matches each unit variant of `self` to a string literal and returns `Result<&'static str, Never>` | Derive `console_core_words::Words` and put each spelling on its variant, such as `#[words(name = "open")]`. Check visibility and existing names such as `from_name` and `VARIANTS`. |
| [EXPLICIT137](explicit137_owned_walking/src/lib.rs) | Stepping around a slice or vector, or selecting from it by taking a remainder against its length | For positions and lengths that fit `u32`, handle the empty case at `console_core_walking::Ring::of` and use `step` or `at`. |
| [EXPLICIT138](explicit138_owned_decoding/src/lib.rs) | Replacing a percent escape with its ASCII equivalent, or collecting copied bytes into a string via `char::from` | Use `console_core_percent_decoding::decoded` for one complete pass or `escaped_byte` for selective decoding. For unlabelled text use `console_core_text_encodings::decode` or `decode_file`. Keep strict Latin-1 where required. |
| [EXPLICIT139](explicit139_owned_search/src/lib.rs) | Searching a freshly lowercased string with `contains` and a string pattern | Prepare `console_core_search::Query` once. Use `matches_text` for each incoming name or `matches` with cached `Term` values. Both sides are lowercased. |
| [EXPLICIT140](explicit140_fitted_conversion/src/lib.rs) | Matching an unsigned integer conversion to return its value on success and the fixed-width target's maximum on failure | Use `console_core_number_conversion::fitted`. A negative input would clamp at the lower end, so the rule skips signed inputs. |
| [EXPLICIT141](explicit141_checked_positions/src/lib.rs) | Converting primitive integers to `usize` or `isize` using `TryFrom` or `TryInto` | Use `console_core_number_conversion::checked_index` or `checked_offset`. These preserve the conversion error for the caller. |
| [EXPLICIT142](explicit142_text_representation/src/lib.rs) | Copying paths into optional text, splitting lists of text fields or decoding enum spellings | Keep the typed value and use [a schema at the boundary](#text-representations). |
| [EXPLICIT143](explicit143_caller_storage/src/lib.rs) | Collection types in freestanding contracts | [Borrow storage](#caller-provided-storage) and offer optional owned adapters. |
| [EXPLICIT144](explicit144_hidden_scratch/src/lib.rs) | Heap temporaries in public buffer operations | Work in place or take scratch space from the caller. |
| [EXPLICIT145](explicit145_portable_contracts/src/lib.rs) | Rustix or `std::os` types exposed by a public API | Use [portable public contracts](#portable-public-contracts) and keep native handles private. |

## Security across transitions

Give each operation one owner. Before committing a transition, validate the
initiator and operation identity, check every charge, and decide which effects
the new state permits. Move a reservation out of the pending state on settlement.
Only the transition that acquired it may refund it. Cancel and restart retire
the identity even when the underlying work continues. Carry a deadline when
waiting for an external event. Limit the work and output of each attempt and
include retries in the total budget.

EXPLICIT121 reads documentation on implementations of
`SingleEffectMachine` and `MultiEffectMachine`. Give the guarantees shared by
every transition once, then list each initiator and its allowed effects.
The [connection machine](../../crates/console-network-service/src/admission/connection.rs)
and [storage channel](../../crates/console-operating-system-consoleos-interprocess-communication/src/storage.rs)
are working examples. For a machine with two requests, a contract could read

```rust,ignore
/// Owner = one session owns the slot and the reserved buffer
/// Lifetime = 2 seconds including retries, enforced by the driver
/// Cost = 4096 bytes of decoded output per operation
/// Failure = revoke the ticket and release the buffer
/// Recovery = start empty with a fresh session identity
/// Late events = discard a reply if its ticket cannot take the slot
/// Authorize Initialize by supervisor -> none
/// Authorize Begin by session holder -> Start
/// Authorize Completed by matching worker -> Publish, Release
impl SingleEffectMachine for Decode { /* ... */ }
```

Lifetime and cost start with a positive integer and unit. State whether a bound
applies to the synchronous turn or to the whole job. A bounded turn alone
cannot enforce a deadline on a worker. For enum types, every request and
effect variant must be covered. Use the type name for a struct, or `Request`
and `Effect` for generic associated types. Use `none` for an empty effect
set. When sharing an effect enum, list variants the machine must never
emit in a separate line such as `/// Forbid Stop, Restart`. A forbidden
effect cannot also appear in an authorization. The check compares direct
effect constructors in initialization and
simple request match arms with these declarations. Helpers, forwarded effects
and data-dependent authorization require tests. EXPLICIT111 checks service use.

EXPLICIT118 defaults to deny. The other new checks warn during migration.
The merge audit can compare findings with a base revision. These checks cover
specific Rust patterns and cannot prove that the declared policies hold.

| Rule | What the compiler checks |
| --- | --- |
| 115 | Saturating, wrapping, atomic add/subtract and workspace clamping calls in named accounting or generation contexts. Use checked arithmetic and reject excess before mutation. Modular ring indices remain valid outside accounting. |
| 116 | Named completion events and handlers need an identity field, typed payload or used identity parameter. Use `Tagged` and take the matching slot once. A field name alone does not establish that the comparison ran. |
| 117 | Resolved privilege-changing APIs, privileged entry points and functions marked `/// Requires authority.` need an opaque authority parameter. For raw system calls put the grant on the containing adapter. Public aliases are checked too. Keep issuance private and validate caller, service instance and scope at use. |
| 118 | Resolved volatile operations, device controls, kernel frame mapping, block queue operations and x86 port instructions must stay in the designated adapters. Public re-exports of raw operations are rejected. |
| 119 | DEFLATE, zlib, gzip, ZIP and LZW budgets must have a finite constant ceiling. Integer maxima, uncapped decoder reads and known whole-input decompression APIs are flagged. Limit the decoded stream before collecting it. |
| 120 | Kernel and firmware unsafe blocks, declarations and global assembly need a contiguous review comment above the site. Keep the separate EXPLICIT012 safety explanation. |
| 122 | Optional worker handles and combinations of lifecycle fields suggest a conversion. Structs used as machine state are skipped. Review each finding, including whether a unique reply channel already scopes one attempt. |

For EXPLICIT120, record the actual invariant in each field. For example

```rust,ignore
// SAFETY REVIEW: owner=display | bounds=one pixel | lifetime=mapped frame | synchronization=exclusive writer
// SAFETY: the live frame lends one aligned pixel until the store returns.
unsafe { pixel.write_volatile(color) }
```

Use the [supervised route tests](../../crates/console-kernel/tests/the_supervised_route.rs)
to exercise service loss with equal request numbers on independent routes.
Test cancellation, double delivery, overflow and failed cleanup separately.
Process and device isolation still require separate address spaces, restricted
handles, and device mappings that the supervisor can revoke. A lint cannot
contain a decoder crash or stop a device from writing to memory.

To find migration candidates in one package, run

```sh
just explicit-gate --package PACKAGE --rules explicit122_implicit_state_machine --selected-rules-only
```

### Where to start converting lifecycles

These are source review candidates. A single optional worker can also be a
valid way to implement a consuming join in `Drop`. Check the transitions
before deciding whether a separate machine would add a guarantee.

| Candidate | Decision to bring under one owner | Test to keep |
| --- | --- | --- |
| [Media viewer film](../../crates/console-application-media-viewer/src/film.rs) | `Film` stores the cancellation sender, picture worker, sound and observed end separately. Model failed startup, playback, worker loss and stopping. Give the running state the handles it must release. | A failed picture worker start stops audio. A worker disconnect followed by stop joins and releases resources once. |
| [Browser session writer](../../crates/console-application-browser/src/session_writer.rs) | `SessionWriter` and `Offered` represent no checkpoint, pending write and published checkpoint with nested options. Give retry and shutdown explicit outcomes. Preserve the fresh reply channel per write. | Supersede a failed write, then close. Only the newest accepted checkpoint can become current. |
| [Spare panel connection](../../crates/console-panel-service/src/connection.rs) | `Spare` manages a queued preparation, a reply receiver and a connection separately. Make empty, preparing, ready and disconnected outcomes explicit. | A full queue preserves the accepted reply channel. Disconnection retires it without publishing stale frames. |

The [overview workspace refresh](../../crates/console-application-overview/src/bin/console-application-overview/workspaces.rs)
already cancels publication by dropping the previous receiver. Its late-reply
test is a reason to preserve that ownership model when reviewing a finding.

## Security checks from CVE patterns

| Weakness family | Applicable checks |
| --- | --- |
| Memory safety and initialization | Unsafe source inventory and EXPLICIT012, 014, 058, 059, 074, and 096 cover common unsafe, bounds, layout, and initialization operations. Backing storage and user-buffer harnesses verify model-specific invariants. |
| Resource exhaustion, crashes, and leaks | EXPLICIT004 catches assertions in fallible production functions. EXPLICIT049, 055–057, 087–088, 097, and 103 cover recursion, loops, waits, panicking APIs, bytes, channels, and threads. The DEFLATE harnesses check output budget arithmetic and failure before writes. |
| Input validation, parsing, and numeric errors | EXPLICIT010–011, 014–015, 037, 045, 051, 064–065, 070, 074, 088–089, and 098 cover checked representations, arithmetic, input limits, and decoding. Use parser harnesses to check format-specific rejection and round trips. |
| Authorization, authentication, and permissions | EXPLICIT047, 082–086, 091–093, 100–102, and 107 cover permission boundaries, descriptors, privilege, TLS, paths, and writes. The kernel authority harnesses check rights attenuation and revocation where they are modeled. |
| Error handling and state management | EXPLICIT001, 004–006, 017, 038, 048, 060–063, 076, and 105 cover error propagation and state ownership. State-machine harnesses check interleavings and bounded transitions. |
| Cryptography and data authenticity | EXPLICIT077, 094, 100, and 104 cover ambient randomness, secret representation, certificate verification, and embedded credentials. Protocol and cryptographic guarantees depend on the verification API and its trust model. |
| Concurrency and synchronization | EXPLICIT035, 043, 057, 068–069, 095, 097, 103, and 105 cover thread lifetime, shared state, waits, queues, and event-handler boundaries. Interleaving harnesses check ownership, cancellation, and recovery. |
| Injection and unsafe interpretation | EXPLICIT036, 064, 082, 089, 093, and 098 cover program selection, shell command construction, inherited environments, and typed decoding. Escaping and validation rules are specific to the interpreter. |
| Paths, links, and filesystem boundaries | EXPLICIT040, 083–087, 099, 101–102, and 107 cover atomic writes, path traversal, temporary paths, whole-file reads, permissions, and archive extraction. Confinement is enforced by the extraction backend. |
| Information exposure and side channels | EXPLICIT012, 058–059, 094, 096, and 104 cover unsafe reads and secret handling. Kernel confidentiality harnesses check explicit data-flow properties such as clearing reused backing storage. |
| Network request routing and framing | EXPLICIT057, 064, 087–088, 099, and 100 cover deadlines, typed inputs, frame and allocation limits, address representation, and peer verification. Request routing and redirect policy belong at the network boundary. |
| Dependencies and external code trust | EXPLICIT036, 078, 080, 093, and 100 identify external programs, constrain macros and environment inheritance, and protect peer verification. Dependency advisory scans and artifact verification cover different parts of this family. |

EXPLICIT087 checks standard whole-file reads when the path is supplied at
runtime. Fixed paths cover sources the code names directly. Its process rule
flags raw output capture through `Command::output` and `Child::wait_with_output`.
EXPLICIT057 separately checks blocking waits, with `Child::try_wait` available
to deadline-aware callers. EXPLICIT088 checks DEFLATE and zlib size arguments
and LZW `Parameters::output_limit`. EXPLICIT107 recognizes filesystem extraction
through tar and ZIP library APIs and literal extraction options on known tar
and 7-Zip commands. It follows command construction within a function. When
another function or process enforces a bound, make that contract visible
to the caller and test the boundary. Keep the finding visible until the
rule recognizes the contract.

`just kani-laws --list` lists workspace library packages containing Kani proof
harnesses. `just kani-laws` runs that set with Cargo Kani and reports package
failures. Scope it with `just kani-laws console-core-deflate` or pass options to
every package with `just kani-laws --all --output-format=terse --jobs 2`.
Kani checks the properties and input bounds in each harness. Packages can add
their own laws in `proofs/` and register them from the library under `cfg(kani)`.
For Kani 0.68, the AV1 and other `zerocopy`-dependent builds require the
[allocator compatibility flag documented with the AV1 proofs](../../crates/console-core-video-decoding-aomedia-video-1/proofs/intra_prediction.rs).

All of them are written. Each is one crate with a `ui/` case beside it.

One crate here is not a rule. `architecture_facts` walks the same resolved
paths the rules do and says nothing; it writes down what each crate runs,
subscribes to, asks and opens, for `just map` to draw and for the rules in
`crates/console-development-architecture/tests` to be asked over. It is named outside the
`explicit*` pattern so the gate never loads it, and its own head says why a
lint is the door it goes through.

The level in the lint's own source says which tier a rule is in. A `Deny` rule
fails the gate; a `Warn` rule is one written ahead of the code, printing its
remaining distance on every run so it is never out of sight. A rule moves from
`Warn` to `Deny` in its own crate when the last call site that broke it is
fixed, and by the ratchet's one law it never moves back.

055 through 080 arrived `Warn` -- rules written ahead of the
code, holding the shape the tree is walking toward, and `just explicit`
prints where each of them stands today. They come out of a rule taxonomy
kept for the code that flies: most of it was already answered here (as
EXPLICIT004 answers the panic and EXPLICIT038 the fault-as-sentence), and the
questions that came back are the ones above. The ones marked "a crate that
flies" are asked of `console-kernel` and its family alone -- the desktop
allocates, derives and holds trait objects by design, and the argument does
not reach it -- and each of their `ui/` cases is built as a crate named like
the kernel's, which is the one way to press a flight-scoped rule on a
desktop. 059 is the one of them that arrived `Deny`: nothing in the
tree spells a `transmute` or an `unwrap_unchecked`, so it is a ratchet like
034 and 037 rather than a sweep.

Their first drafts counted what they meant to leave alone, so most of the
distance `just explicit` printed for them was the rules' own. 073 read the
bindings a `for` and a `?` are lowered into, which no line of the source
names, and took the two halves of an or-pattern for two bindings of one name.
075 counted a `for` as the levels it is lowered into rather than the one it is
written as, and the `match` inside every `?` besides. 064 asked every struct
with a `String` in it whether it read outside data, derive or not, and took a
`Serialize` for a door in. 063 called an empty `Ok(())` arm a fault ignored.
078 counted `core`'s own derives, which are the toolchain rather than a supply
chain. 055 flagged `try_iter`, which ends; 056 flagged one `Instant` taken from
another, which saturates; 057 read a path with the letters `io` anywhere in it
as a blocking read; and 079 climbed out of the loop into the statements beside
it. 062 could not fire at all: it let through any `allow` with a reason, and
018 already denies every `allow` without one. It now asks the region-wide
allows whatever they say, and the door is `expect`, which the compiler takes
away again when the warning stops. 074 asked serde types to pin a layout serde
never reads; it now asks the types an `extern` signature hands across, which is
the one place the compiler's layout leaves the process. The rest missed what
they were written for and read it now: a method's signature for 067 and 072,
a `&dyn` for 072, a `static` lock or atomic for 068, `vec![x; n]`,
`String::from` and `to_string` for 066, a `for` handed a receiver and
`repeat_with` for 055, a `RefCell` behind an `Rc` for 056. Each case carries
the lines that went red against its first draft.

Before them, nothing stood warned. 047 and 048 were the last two in that tier,
written ahead of the code the way this README said a rule would be, and both
came out together; what each of them cost is further down. They and 045
are read out of Kast, which is stricter than either. 045 is EXPLICIT010's
argument with the numbers taken out of it: a conversion that names neither end
says nothing at the call site, and Kast has no implicit coercion at all -- a
cast there is a value someone wrote, so the pair is declared and both halves
are named. It came out in one sweep, because almost every site it found was a
string literal becoming a `String` and a path spelled as one, where the
destination was the only thing the line was not already saying; the two that
wanted more than a spelling were a parameter taking `impl Into<String>`, which
is the permission to convert handed to a caller who then cannot write the
conversion down, and a `PathBuf` turned into an `Option` to be matched against
a `None` that could not happen.

047 was the one with the furthest to go: Kast's closures capture the pointer
and not the access, so `() -> () with mutable_access[x]` says at the call that
calling writes, and what this rule asks for is the argument that says the same
thing in a language with no contexts in it. What it found was one question
repeated rather than a list of independently wrong lines, which is why it stood
warned for as long as it did and why it then came out in one pass. Some of the
sites were an iterator word standing in for a loop -- a `try_for_each` over
something that writes, a `reject` that inserts as it goes, a `map` that asks a
machine -- and those became the `for` they always were, where what is written
is a statement rather than a capture. The rest were the functions that take a
closure and hand it nothing: a wait, a stretch of an apply, the sentence a
failed check prints, the line a run draws quietly. Each of those has a second
spelling now, `_handed`, that takes what the question is asked with and hands
it in at every ask -- EXPLICIT044's own sentence, said about a closure instead
of a function -- which is what `Device::until` had been doing since it was
written,
and the one that could not have a closure at all -- the stretch, because the
thing it hands over is a borrow of the bar itself -- is two halves in one
function body instead. It still catches the
borrow and not the `move` closure that owns what it writes, which is the
larger half and wants the page #108 in the backlog is asking for. 046 arrived
warned beside them and came out in one pass, which is the shortest a rule has
stood there: it is the smallest possible version of Kast's other argument --
Kast has no anonymous non-local exit, a jump names the block it returns to --
and what it found was a jump in a nested loop that names neither loop, in
about a dozen crates. Every one of them meant the loop it was standing in, so
the sweep was a label on that loop and the same word on the jump, and the
reader stops counting braces. Before it, 039, 040, 041 and 044 arrived warned
together and have all come out; 042 and 043 came in denied beside them, 042
with the tree breaking it in a handful of binaries, all of them an error arm
at the end of a `main`, and 043 green, which makes it the third ratchet after
034 and 037. Of what came after 023, 025 and three of the five after 033 also
arrived denied, and the others arrived with the tree breaking them -- which is
the thing this README used to say would be the only way to put anything back
in that tier, and it was right. None of them was one sweep: some of what they
found wanted moving, and some of it wanted a sentence at the site saying why
it is where it is, and the rule was doing its work either way. Neither answer
is available to someone who cannot see the list, which is what the tier is
for.

The four came out together and each one came out the same shape: where someone
at the edge could hold the answer, it moved there and became a parameter, and
where only the process could hold it, the original migration left an
exception. These findings are now visible again. 040 was the largest by a
long way and the least argued-with -- nearly every site was one call and two
words -- and the two that were more than that are worth knowing: the session
that decides what comes back after a reboot was streamed into an open file a
line at a time and is now built whole and written once, and the add-on packer
had written its own beside-and-rename with neither `fsync`, which is the half of
the argument `console-operating-system-atomic-writes` was written for. 044 found a fifth
crate quietly deciding what marks the top of this tree, and it now asks
`console_repository` like the other four.

038 was the last one standing there before these, and the largest arrival since
019: not a sweep at all but an enum per crate naming the ways its calls fail,
with every call site moved onto it. 024 went the same way before it, a run of
new types rather than a sweep.

039 to 044 arrived together and are one argument, the way 026 to 032 were. The
rules before them are about what a call says it returns and how it says it
failed. These are about the third thing a call has and never writes down: what
it needs in order to run at all. A function that reads the clock, opens the live
file, prints beside its own contract or reaches into a value the whole process
shares has an input nothing handed it, and the tree's answer at every site that
already got this right is the same one -- hand it in. 041 narrowed twice on its
readings of the tree, the way 029 narrowed to programs on its own: first to
stdout, because what it found on stderr was almost all a fault or a usage line
going to the journal, which is where EXPLICIT038 already sends one; then to the
crates that name the actions rather than the crates that name the contract at
all, because what was left was mostly `Topic` in a bar module whose whole output
is one line down a pipe. `console-operating-system-linux-processor-boost`
decides nothing from the clock because `asked(now)` takes the instant and the
binary does the reading; `console-operating-system-atomic-writes` is where a file is written
whole; `Action::Print` is on the list a program hands back. What the rules do is
stop the other spelling.

042 and 043 are the two ends of that. 042 is a program leaving without
unwinding, which drops nothing and so keeps nothing's promise -- a child started
`Alongside` is killed by a `Drop` and by nothing else. 043 is the one obligation
here a single line cannot answer, because its two halves are in two places on
purpose, so it asks the crate rather than the call and says in its own head why
that is weaker than the type it is standing in for. The backlog carries the rest
of that argument.

028 and 029 grew a half at the same time and for the same reason. Both stopped
climbing at a closure, which meant `wanted.iter().reject(|one| !held.contains(one))`
and `named.iter().map(|one| Command::new(one))` were the loop each rule is
against, spelled as a word, getting past. They now ask what the closure was
handed to: the iterator words that run a body once per item carry the climb over
the list they were called on, and the families that share those words and run
once -- `Option::map` and its kin -- are told apart by the receiver rather than
by the word. What that found in a tree where both rules were already green was a
run of real ones and rather more that wanted a sentence saying the list is a
handful, which is the shape every arrival here has had.

Of the rules that came out, 023 was the last, and it went the way 019 did, by
sweep; before it, 022 came out on a change to
what a wait may carry rather than a change to any check: `until` now carries
the fault its question carries, so a question that reads the screen is one a
wait can be given.
018 came out the quiet way: it was written after the
policy it names was already kept everywhere, so its last call site was answered
before the rule existed to count it. 017 came out the long way, which is the way the ratchet
expects -- every buried `?` in the tree lifted into a `let` of its own, one
crate at a time. 020 came out the way that should not be necessary: what it
forbids had been swept out of the tree once already, by hand, and was back in
most of the crates by the time anyone looked. 019 came out the longest
way of all, because it was the rule the whole tree broke: every guard clause, every `if let`, every `else if`
chain rewritten as a `match` that names what the other path was.

**023 is the part of 019 that was let through.** When the guard clauses were
rewritten they were rewritten into `let … else`, and 019's own head said that
was fine: both outcomes written, one of them required to leave. Only one of them
is written. `let Some(held) = asked else` never says `None`, which is the exact
complaint 019 makes about `if let`, and the sweep that was supposed to name
every path left the largest family of them spelled `else`. So it is a rule of
its own, and the tree broke it in the same way and on the same scale. It stood
warned while that was walked back into a `match` on the right of the `let`:

    let said = match std::fs::read_to_string(&at) {
        Ok(said) => said,
        Err(fault) => return Err(fault.to_string()),
    };

That is not the nesting the guard clause was avoiding. A `match` in an
initializer is an expression, so the binding stays where it was and nothing
after it moves right -- which is also why EXPLICIT013 does not ask it for a
blank line. What an irrefutable `let` does is a different thing and is not
touched: `let Ok(at) = at(&home);` has no `else` because `Result<T, Never>` has
no `Err`, and that is 002 being kept rather than a case being hidden.

Three of the first twelve cannot read their own rule off a signature, so they
read it off the code instead, and it is worth knowing which way:

  - **001** cannot see that a function is fallible. It watches for a function
    that swallows someone else's error -- `unwrap_or`, `unwrap_or_else`,
    `unwrap_or_default`, `ok`, `is_ok`, `is_err` on a `Result` -- while its own
    return type is not a `Result`. That is a function that met a failure and
    decided not to mention it.
  - **006** cannot see intent either. It watches for `Result::ok()` and
    `Result::err()`, which is the exact moment an error becomes an absence.
  - **010** has almost nothing to catch, because Rust has no implicit numeric
    coercion. What it catches is the coercion hidden behind a trait:
    `x.into()` between two numeric types, which reads as the same number and is
    a different range.

**013 is not about types at all.** The twelve before it ask what a signature
promises; this one asks what a screen says before anything is read. An `if`, a `match`, a `while`, a `for`, a `loop`, a `let … else`, an
`unsafe` block and any declaration with a body under it are each set off by a
blank line above and below, so the shape of a function can be seen without
reading it. Elixir gets that spacing for free from `do`/`end`; Rust's braces
are quieter, so it has to be asked for.

It is about statements only. An `if` or a `match` on the right of a `let` is an
expression in the middle of a line and is left alone. `use`, `const`, `static`,
`type` and `mod name;` are left alone too: those are written as packed lists on
purpose, and a gap between every line of one would break apart a block that is
read as a unit.

A comment belongs to the block it explains, so the blank line goes above the
pair rather than between them, and an attribute is read the same way.

### Converting booleans to named outcomes

Start with what the caller needs to do. Match the structure directly when it
already answers the question. Use slice patterns for empty input, an entry
for lookup followed by insertion, and `console_core_arithmetic::checked_in`
when a caller needs a value within bounds. Pass an existing outcome through
unchanged when it already describes the answer.

Put a shared decision on the type that owns the facts. For example, the
descriptor layer selects the ready conditions, and collection APIs can return
`console_core_iteration::Emptiness`. Avoid a private copy of a generic enum
that just translates a predicate into a second decision.

When the next action depends on past requests, deadlines or outstanding
work, follow [State machines and effects](#state-machines-and-effects).
Check for an existing machine first. For example, `refresh::Refresh` owns
coalescing and outstanding reads. A polling policy can use its activity
without keeping another flag for whether a worker is busy.

Ask the owner for its current state. A query like `is_ready()` loses the
difference between waiting and failure. Adding a new state should require
each caller to decide what to do with it.

```rust
enum Download {
  Pending,
  Ready(Vec<u8>),
  Failed(std::io::Error),
}

let label = match download.state() {
  Download::Pending => "downloading",
  Download::Ready(_) => "open",
  Download::Failed(_) => "retry",
};
```

Match an `Option` directly to extract or inspect its payload. If a caller
only needs a default or an error, use the operation on `Option` that supplies
it. For a presence decision with domain meaning, return that outcome from
the owner. EXPLICIT019 rejects boolean matches even inside `From<bool>`.
Wrapping a predicate in an enum cannot recover the states it discarded.

### Applying automatic fixes

Run `just explicit-fix PACKAGE` to apply the Rust lint suggestions across a
package's library, binaries, tests, examples, and benches. Add `--all-features`
for feature-gated code.

Run `just explicit-fix-branches -p PACKAGE --all-targets` to apply only the
EXPLICIT019 rewrites. The recipe accepts Cargo flags, including
`--all-features`, `--workspace`, and `--allow-dirty --allow-staged`.
Supported `if let` patterns match `Option`, `Result`, and local enum variants
directly. The fixer can name the remaining cases in nested variants and tuples.
Slice emptiness can match `[]` and `[_, ..]`. Supported integer and character
comparisons can match a literal directly, including in const functions.
Other comparisons need a human to name the decision.
Return a domain enum where the facts are available. Guards and branches with uncertain
drop scopes or conditional types can require manual edits.

Run `just explicit-rust fix-all` to apply Dylint's machine-applicable
suggestions repeatedly across all workspace targets and features, including
the kernel for `x86_64-unknown-uefi`. It backs up edited sources, checks each
batch with the compiler, and captures a fresh inventory to find newly
available fixes. The final report includes findings that still need review.
The command succeeds when the automatic queue is empty.
The recipe uses the reviewed domain enum mappings for Type 1 token
classification, AV1 rectangular transform scaling, superblock size, ADST row
order, and the DC shortcut. EXPLICIT007 can replace literal match results
and the matching patterns at all direct callers. EXPLICIT008 can propagate
variants through a reviewed family. Both leave computed flags for manual
review. Set `DYLINT_TOML` or supply a root `dylint.toml` to choose a different
configuration.
Use `--package PACKAGE` to focus the edits or `--exclude PACKAGE` when a
package's native prerequisites are unavailable.

`just explicit-fix-all` also runs a workspace-wide pass through
`cargo dylint --fix --all`. Cargo asks for a clean checkout by default.
Pass `--allow-dirty --allow-staged` to that recipe to apply fixes on top of
existing changes.
Use `--lib` to run one fixer over several packages with the same pattern.

    DYLINT_RUSTFLAGS=--cap-lints=warn cargo dylint --fix --no-deps \
        --lib explicit014_no_index_slice -- -p PACKAGE -p OTHER_PACKAGE --all-targets

Omit `--fix` to preview the suggestions. Re-run the inventory after each
batch. `just explicit-batch audit` reports findings and available suggestions
by rule. Its [batch guide](migration-collector/BATCHES.md) describes the
saved reports.

The fixers cover infallible `Result::unwrap()` calls (004), `Result` to
`Option` conversions of uninhabited variants (006), reviewed enum outcomes
for private boolean return values (007) and parameter families (008), numeric
`.into()` (010), `as` casts (011), blank lines
(013), fixed-array access and iteration (014), arithmetic with proven bounds (015),
final catch-alls over `Option`, `Result`, `Ordering`, `FpCategory`, and
supported local enums (016),
redundant `Some(value?)` and `Ok(value?)` returns, shared borrows, and
fallible compound-assignment operands (017),
structural boolean matches and selected `if let` branches (019), supported
`Option`, `Result`, and supported local enum binding patterns in Rust 2024 (023),
eager `Option` fallbacks and explicit default values (033), missing
`#[must_use]` annotations (034), standard `.into()`
calls with a named `From` equivalent (045), nested loop labels (046),
machine-width conversions (051), bounded loop rewrites (053), and shadowed
bindings (073). The shadowing fixer adds a numeric suffix and renames the
references to that binding. Macro-dependent and conditionally compiled
bindings may still need manual review.

EXPLICIT014 can reuse a fixed-array loop position through the workspace's
infallible `fixed_index` and `index` conversions. Enable
`explicit014_round_trip_loops = true` for reviewed functions identified by
`explicit014_fix_functions`.

EXPLICIT016 can name the remaining `Ordering` and `FpCategory` variants,
including payloads inside `Option` and `Result`. These rewrites require
absolute variant paths so the compiler can resolve the same names across
configurations.

EXPLICIT033 can name a local enum's default variant when its `Default`
implementation returns that unit variant directly. The `unwrap_or` rewrite
keeps fallback evaluation eager when it has effects or moves an owned value.

Run `just explicit-fix-reviewed --offline --locked --allow-dirty --allow-staged`
to apply the reviewed presets together to the host workspace and the UEFI
kernel. This includes test failure propagation, checked decoder bounds, AV1
macro rewrites, reviewed enum outcomes, process-local pipes and typed path coordinates.
Cargo prints the files it edits and checks them with the active target features.

With `explicit004_fixed_array_bounds = true`, supported AV1 SIMD conversions
from a borrowed slice to an array reference propagate the decoder's bounds
error. The conversion retains the original exact-length requirement.
With `explicit024_typed_coordinates = true`, calls to positional path-builder
methods can pass a `Point` for each coordinate pair. The original public
methods continue to accept the same arguments through
`console-core-application-programming-interface-compatibility`.

EXPLICIT014 can bind elements directly when a match on a shared slice's length
establishes which elements exist. In loops over fixed-width chunks or windows,
it can bind indexed elements in the loop pattern. This also works for supported
`zip` and `enumerate` loops and keeps the original treatment of partial tails.
It can destructure a fixed-array field behind an indexed struct or tuple when
reading a `Copy` element. A shared method receiver keeps borrowing that element.
EXPLICIT017 lifts fallible receivers and operands in evaluation order, including
consecutive operations in a chain. It can extract a shared reference when its
referent outlives the extraction. A fallible operand that must follow an
earlier effect or short-circuit test can be bound at its original evaluation
point. For compound assignments this also preserves the evaluation order of
built-in and overloaded operators. The fixer can bind an input to standard
`matches!`, a struct field value, or a checked reference in a dereferenced
place at the point where it is evaluated. Its `av1-first-slice.toml` preset covers
checked slice arguments to the reviewed AV1 SIMD macros in `#[arcane]` and
`#[rite]` functions. The fixer can bind the reference inside the macro input
when its enclosing expression controls when it runs. It also follows nested
checked lookups that borrow rows or view existing storage. For an infallible
native-width result, it can match the sole possible variant at the original
operand.

EXPLICIT015 carries operand bounds through widening integer conversions and
through arithmetic whose intermediate values fit. EXPLICIT053 recognizes the
named one-step updates emitted by the arithmetic fixer when proving that a
`while` loop can use a finite range. EXPLICIT056 replaces swaps
at proven fixed-array positions with destructuring and `mem::swap`. For a
split point clamped to the slice length, it uses `split_at_checked` and keeps
the trailing empty slice at the original address.

For a future revision of EXPLICIT017, consider replacing trailing `?` with
exhaustive `match` expressions, including calls that simply pass an error to
the caller. Spell out `Ok` and `Err` for `Result`, and `Some` and `None` for
`Option`. Preserve each early return and any error conversion that `?` performs.

EXPLICIT037 uses an enclosing endianness or x86 target gate to choose a byte
order. EXPLICIT051 recognizes standard integer conversions written with fully
qualified `From` syntax and wrapping arithmetic whose type is constrained by
the destination or an earlier operand. Standard `usize::try_from` and
`isize::try_from` calls on integers can use the checked index or offset boundary,
which returns the same conversion error. EXPLICIT071 can compare a float against
a literal or inspect the partial ordering of two scalar reads while preserving
the behavior of both signs of zero and NaN. EXPLICIT091 follows close-on-exec
flags through immutable bindings. Its `local-pipes.toml` preset enables fixes
for the Linux tests whose pipe ends both stay in the test process.
EXPLICIT002 can migrate private helpers and their direct callers together.
For owned forks, `DYLINT_TOML='explicit002_core_infallible = true'` enables
`core::convert::Infallible` when the workspace's `Never` type is unavailable.
Rules 005, 009 and 060 can explicitly discard the sole success
variant of an infallible call while keeping the payload's drop timing.

EXPLICIT001 can name the failure in standard scalar parsing, slice-to-array
conversions, and binary searches while preserving the existing optional or
boolean result.
EXPLICIT014 can use a checked lookup after a successful binary search on the
same immutable collection. It can also combine an exact short-circuit bounds
check and the guarded reads into a single checked lookup, or bind a fixed
prefix when a minimum-length guard proves it exists. EXPLICIT019 still
reports any remaining `&&` and `||` in the surrounding checks. EXPLICIT017 can bind
a checked value with a by-value pattern inside a fallible `let` condition,
preserving the condition's evaluation order and short-circuit behavior. An
inline binding can also move an owned value into its original argument,
field, assignment, or by-value match while preserving evaluation and drop
order.

EXPLICIT051 stores eligible internal positions as `u64` and signed offsets as
`i64` when every use can be converted at a known native-width boundary. This
includes immutable `Ok` bindings whose error type is uninhabited. It can also
use a fixed-width counter for small constant ranges whose arithmetic stays
within the original bounds. Small literals passed to native wrapping shifts
use a `u16` or `i16` conversion boundary and keep the native shift's modulo
behavior. Exported fields and signatures follow the same fixed-width rule as
private storage. Convert at the point where a library needs a native index.

Set `DYLINT_TOML='explicit004_test_results = true'` when running a fix to
report test setup failures through the Rust test harness. The fixer replaces
top-level `Result::unwrap()` setup calls with `?` and can give a unit test
a concrete local error type. It groups the signature, setup calls and final
success value in one suggestion. Tests marked `#[should_panic]` keep their
panic behavior.

Run `just explicit-shadow-av1` to include the reviewed AV1 macros in that
fix. The `explicit073_body_macros` setting names attribute macros that
preserve the authored function body. The `explicit073_expression_macros`
setting names macros that use their expression inputs as Rust code. Both
settings use fully qualified macro definition paths. The fixer requires each
edited macro argument token to resolve to one binding. Nested opaque macros,
format captures, and conditional bindings are left for review.

EXPLICIT046 follows the compiler's resolved destination for each nested `break`
and `continue`. It reuses an existing label when the jump can see it, or adds
one label and updates the jumps to that loop together. For a simple `for`
binding, the label includes the bound variable's name.

For fixed arrays, a literal index or literal-only index calculation and a
known array length can allow an irrefutable pattern. For example,
`let red = rgb[0]` becomes `let [red, ..] = rgb`. The pattern can also read
nested arrays and handle assignments and borrows. The fixer limits the
skipped prefix to 16 elements and preserves the borrow's mutability and
slice type. A single suggestion can also rewrite a literal-count loop over
fixed arrays. It uses `zip` for parallel arrays, destructures fixed rows, and
keeps the counter with `enumerate` when the body still needs the position.
The iterator fixer also handles loops bounded by a collection's own length
or by the const parameter that sizes the arrays. It recognizes wrapping
offsets into fixed rows and can check the written body of Archmage-wrapped
AV1 functions. Extra shared reads are permitted when the collection is
copyable and remains unmodified through the loop.
`just explicit-index-bulk` applies fixed-array patterns across eight codec
and graphics packages and checked lookups to AV1, AVC, and HEVC.
`explicit014_fixed_places = true` enables irrefutable borrow patterns for
more fixed-array places, including arrays reached through a method call or
through an enclosing projection.
The `explicit014_bounds_errors` table maps a fully qualified local error
type to a unit or string-message variant. For a function that already returns
`Result<_, ()>`, an entry by fully qualified function path can select `()`.
The fixer uses the compiler-resolved return type and preserves whether each
lookup reads or mutates the place. Missing elements and out-of-bounds ranges
return the configured error. Add fully qualified `Option`-returning functions
to `explicit014_none_on_bounds` when a missing element or range should return
`None`. For strings, checked ranges also reject invalid UTF-8 boundaries.

EXPLICIT017 can lift a primitive fallible argument out of a tuple or a
direct function call in a `let` initializer when evaluation and temporary
drop order are preserved. EXPLICIT056 rewrites copies between same-sized
arrays of primitive values into assignments and recognizes an unsigned `max`
with a nonzero constant as a nonzero bound.

The reviewed AV1 endian-copy fixer uses a fixed-size mutable chunk for a
checked destination range whose width matches the byte array. It preserves
the existing error when the destination is missing or too short.

    DYLINT_TOML='explicit056_checked_endian_copies = true' \
    DYLINT_RUSTFLAGS=--cap-lints=warn cargo dylint --fix --no-deps \
        --lib explicit056_no_hidden_panic_api -- \
        -p console-core-video-decoding-aomedia-video-1 --lib --all-features

For paired checked AV1 copies, set `explicit056_checked_paired_copies = true`
with the same command. The fixer proves equal widths and preserves the order
and failure of both lookups before copying.

EXPLICIT053 rewrites direct iterator loops and supported `Option`-producing
method calls whose borrows are disjoint from the loop body. Counted loops can
use stable lengths, field reads, and infallible integer conversions as bounds.
A counted loop can also keep a literal stop check inside the range and
preserve the counter's value on early exit.

EXPLICIT070 can add even parity to the discriminants of a reviewed fieldless
enum. First move wire values, conversions, ordering and lookup-table indices
behind explicit mappings. Choose an unsigned fixed-width representation with
at least one spare bit. Then opt in by the fully qualified enum path.

    DYLINT_TOML='explicit070_parity = ["my_crate::module::State"]' \
    DYLINT_RUSTFLAGS=--cap-lints=warn cargo dylint --fix --no-deps \
        --lib explicit070_spaced_discriminants -- -p my-crate --all-targets

The fixer adds parity above the highest payload bit and edits the whole enum
in one suggestion. It supports integer literals and implicit sequential
discriminants. Existing on-disk and wire formats remain the responsibility
of their explicit encoders and decoders.

For machine-width casts the fixer uses
`wrapped_index` and `wrapped_offset` where the package already depends on
`console-core-number-conversion`. Its saturating `fitted::<_, usize>` conversion
can use the equivalent `index` helper. If a parameter, type annotation, or
concrete initializer already fixes the receiver's type,
`usize::wrapping_add(at, 1)` can become `at.wrapping_add(1)` and
`usize::cast_signed(at)` can become `at.cast_signed()`. The fixer also
follows ordinary references, explicitly typed closure parameters, tuple fields,
match arms, and reads from typed arrays. With a typed right operand,
addition and multiplication can put an inert literal on the right of a method
call. Other supported calls use `core::num::Wrapping` to keep operand
evaluation in order. Lossless `usize::from` and `isize::from` conversions
from small integers and booleans can use the named index and offset helpers.
The fixer also folds wrapping compound assignments on library positions and
offsets into `wrapping_*_index` and `wrapping_*_offset` calls. It resolves both
operands and the arithmetic operation, and retains the original order and
temporary lifetimes when the amount is evaluated before borrowing the target.
For arithmetic,
the standard library's `min`, `max`, `clamp`, and unsigned `NonZero::get`
can provide bounds for the surrounding operation.
For the numeric conversions the compiler resolves
both primitive types and checks the standard library's `From` implementation.
On Rust 1.87 or later, a cast between signed and unsigned counterparts can use
`cast_signed` or `cast_unsigned`, including in const code. A shared reference
local cast to a trait object or from an array to a slice can use
`core::convert::identity::<&Target>(value)` to preserve the written type.
Runtime integer casts can use `wrapped` to preserve sign extension and
truncation. Other integer casts in const expressions can use
`const_wrapped_integer!` when the package already depends on
`console-core-number-conversion`. Supported runtime casts involving floats use
the shared `toward_zero_*` and `nearest_f32_from_*` conversions when the dependency
already exports them. The replacements preserve the original rounding,
saturation, and nonfinite behavior. Operations that need a domain-specific
policy still receive diagnostics. Run the package's tests after applying.

For a preview across every rule, use `just explicit-batch fix`. Its report
identifies the rules and packages with machine-applicable suggestions.
Add `--apply --max-batches 1` to apply a single batch and measure the change.
Use `--min-fixes 100` to skip batches with fewer than 100 suggestion groups.
[Dylint batch commands](migration-collector/BATCHES.md)

For changes that span callers, the Rust migration tools also cover nested
`?` expressions and return types. [Compiler-guided migrations](migration-collector/README.md)

**002 was the last rule to reach `Deny`, and it took the longest.** The other
nineteen described a workspace that already kept them by the time they were
written. This one described one it was walking toward, and it waited longer
than any of them for a reason none of the others had: it had nowhere to point.
`Result<T, Never>` needs a `Never`, and there was no such type here at all.
`console-core-never` is that type -- an enum with no variants, so the `Err` a
caller does not write is a case the compiler agrees cannot arrive.

It was registered `Allow` for as long as that was true, which is not what the
warned tier is for. `Allow` prints nothing, so the rule was real only in the
sense that its source existed; the distance had never once been counted. It
went to `Warn`, which counted it, and stayed there while the tree was carried
across a crate at a time. What the count is read with, for whatever rule stands
in that tier next:

    just explicit

The command this file used to give for counting it did not work. `cargo dylint
--all -- --all-targets -- -W explicit002_infallible_result` passes `-W` past a
second `--` to `cargo check`, which takes no trailing arguments and refuses the
whole run -- so the one number that would have said what adopting the rule
costs was never printed by anyone who tried. A lint level for a whole run goes
through `RUSTFLAGS` or through the tier in the lint's own source, and the tier
is the honest place for it.

What it cost was not the signatures. Every function that gains a `Result` hands
its callers one to meet, and 005 and 017 between them say how: `let answered =
asked()?;`, one call to a statement, everything nested lifted out. So the rule
was adopted a crate at a time, the way 019 was, rather than swept -- and the
last crates to cross were the ones with the most arithmetic in them, because
`console-core-number-conversion` reaches every screen this desktop draws.

**002, 007 and 008 skip a method that implements a trait.** All three are about
a choice: a signature that says `bool`, or says nothing at all, where it could
have said what it meant. In an impl of someone else's trait there is no choice to skip past --
`PartialEq::eq` answers with a `bool` because the trait says it does, and a
type that wants to be compared has no other way to say so. `Drop::drop` answers with nothing and
`Default::default` answers with `Self` for the same reason. Denying any of it
would leave an allow on every such impl, which is a rule that has stopped
asking anything. Where the choice was made is the trait, and a trait written
here is linted where it is written.

002 skips two more for the same reason, and they are worth naming because they
are the only places in this tree where the shape of a function was never on
offer. An `extern "C"` function belongs to whoever calls it, which here is a
signal and GTK, and `Result` does not cross that boundary. And `fn main` has no
caller at all -- the rule's argument is that a caller should not change shape
when the thing it calls learns how to fail, and the entry point has none to
spare. It is asked by the entry point's own def id rather than by the name, so
a helper someone called `main` is still asked.

What a function answers is read after the aliases are resolved. `Done` in
`console-test-stages` is `Result<(), Why>`, and every check body in the tree is
written in it; read as it is written, those were the one thing this rule cannot
ask for -- a function that already says how it fails, told to say it again in a
way that cannot.

**021 is the newest, and it is the first rule about time.** Everything before it
is about what a signature says; this one is about what a program does while it
waits. `thread::sleep(SETTLE)` is a claim that the machine will be finished by
then -- checked once, on the machine it was written on, and relied on by every
other machine that ever runs it. What is being waited for almost always has a
name and can be asked: a window that is drawn, a child that has exited, a lock
that is free, a monitor that has taken its mode, a screen that has stopped
changing. So the rule denies `thread::sleep` and its kin, and denies the glib
timers with them, because a callback that runs because time passed is the same
assumption wearing a main loop.

It has somewhere to point, the way 002 needed `console-core-never`.
`console-operating-system-waiting` is the loop that asks: a patience, a question, and an answer
that says which of the two ways it ended. Every wait in the tree that was a
number became one of those, and the fixing found faults rather than only moving
lines -- `make_the_screen` was three sleeps in a row, and each of them is now a
question the compositor answers, so the nested desktop no longer spends 1.8
seconds being sure and then coming up wrong on a busy machine anyway.

What it does not catch is deliberate. `recv_timeout` is a wait on a real event
with a bound on the patience, which is the shape the rule is pushing toward
rather than away from. And a `sleep` inside a shell script this tree writes into
a string is out of reach on purpose: 020 reads the text of a file because a
comment is not in the syntax tree, but a rule that read string literals looking
for another language's grammar would be a second mechanism with a second set of
edge cases, and the same argument that keeps 020's rule in one place keeps this
one in the other.

For a press, backoff or playback interval, the duration is part of the
request. Give the wait to the clock provider. When waiting for a condition,
check the condition and give the poll a deadline.

**022 checks the caller of a wait.** A public helper can hide a fixed sleep
from EXPLICIT021. Calling `Device::settle` for an arbitrary interval still
leaves the caller guessing when the device is ready.

So the rule is asked where the decision is: at the call. It resolves the method
rather than reading its name, because `settle` is a word four other types in
this workspace use for four other things -- laying files down, a turn of the
emulated daemon, a boost that has expired, a screen that has redrawn -- and the
checks call two of them in the same file. `Here::settle` takes turns of a
daemon this process is running and is not a clock at all; the rule is silent on
it, and on the flows, which is most of what a name-matching version would have
shouted about.

Use `Device::until` with a condition and a deadline to wait for an
observable change.

## The six that came later

014 through 019 arrived together, and each is one of the first thirteen said
again about a place the first pass did not look. 020 came after them on its
own, and is not about the code at all.

**014** is 004 about syntax instead of calls: `xs[i]` and `&s[a..b]` are
panics no one declared, and `get` turns the absence into a value that 005 then
makes sure is met. Const contexts are left alone, exactly as 015 leaves them:
an index the compiler evaluates and finds out of range fails the build, which
is a failure with a name, at the right time, on the machine that has a screen.
The fixer also uses irrefutable array patterns for literal ranges proven to
fit a fixed array. Element accesses near the end use a suffix pattern so the
edit stays short even when the array is large.

**015** is about the one behavior in the language that differs by build
profile: bare `+`, `-`, `*` and the shifts panic in debug and wrap in release,
and `/` and `%` panic on zero in both. `checked_*`, `within_limits_*` and
`wrapping_*` each name a policy at the site. Const contexts are left alone --
arithmetic the compiler evaluates fails the build, which is a failure with a
name, at the right time -- and a negated literal with them, because `-1` is how
a negative number is written rather than a subtraction anyone performs.
`console-core-number-conversion`'s hand-rolled float decoder is what this rule
looks like adopted early.

The rule offers an automatic fix where operand bounds prove the operator cannot
fail: a positive divisor, a shift below the integer width, or a masked or widened
value whose result fits. The named `wrapping_*` operation then has the same
answer in every profile, and both operands still run in their original order.
`cargo dylint --fix --lib explicit015_no_bare_arithmetic` applies those fixes.
The range check follows unsigned division and remainder, including the named
`wrapping_div` and `wrapping_rem` forms. For example, `index.wrapping_rem(32)`
is a valid shift count for a `u32`. Two `i16` values widened to `i32` can be
added, subtracted or multiplied without overflow. The checker also follows
integer `From` conversions, immutable integer locals and indices in integer ranges.
For example, `y * 16` fits in a `usize` when `y` comes from `0_usize..16`.
In `for x in 1_u8..end`, the half-open upper bound proves `x + 1` fits even when `end` is only known at runtime.
Compound division, remainder
and shifts can also be fixed when the destination is an integer local and the
right side is a safe literal.

To apply wrapping arithmetic in a package after choosing that policy, run
`just explicit-wrap PACKAGE --all-features`. This also fixes addition,
subtraction, multiplication, shifts, and negation where the default fixer
cannot prove a bound. With this policy, compound assignments to primitive
places can also be fixed when their targets can be borrowed safely. The right
side still runs first, and an indexed target is evaluated once. When the shared
index or offset update is available, the fix uses it for machine-width places.
Unproven division and remainder still need a policy at their call sites.

Adopting it everywhere else said one thing worth writing down. Nearly every
site wanted `within_limits_*`, because nearly every number in this tree is a size,
a coordinate or a count, and the nearest one that can be drawn is a better
answer to a value off the end than a panic in one profile and a wrap in the
other. Where it wanted something else, it wanted it for a reason that had to
be written beside it: `wrapping_*` where the distance is provably under the
width or the value is a seed, `checked_div` and `checked_rem` where the
divisor came from outside and the `unwrap_or` says what a zero comes to. A
policy no one can say the reason for is the site to look at twice.

**016** is about time: `_ =>` on an enum decides variants that do not exist
yet, silently, at every catch-all in the tree. Named variants make a new
variant a compile error at every site that has an opinion about it. A foreign
`#[non_exhaustive]` enum was exempt once, because the compiler demands a
catch-all over one and a rule cannot ask for what will not compile. It asks for
something else instead: do not read somebody else's open enum wide. The
question a catch-all over `io::ErrorKind` is really asking is whether the kind
is one particular kind, and that is an answer with two names --
`match fault.kind() == NotFound { true => …, false => … }`. Where the wide
reading is the job, which on this desktop is a Wayland protocol event, keep
the classification at the conversion boundary. `console-operating-system-linux-wayland`'s `heard`
and `heard_server` name every event this desktop acts on and answer `Other`
for the rest, because the compiler still demands an arm for the events this
version of the protocol has not heard of, and a caller matches that enum.
A guarded arm was left alone here once, on the argument that the
unguarded arm it falls through to answers for the rest; 019 denies the guard
itself now, so there is nothing left to exempt.

**017** is 013's kin: `frame(settle(x)?, y)` is an early return with no shape
on the screen. `?` may be the whole of a statement, the right side of a `let`,
a `return`, a block's tail, or the whole body of a `match` arm -- the
positions a scanning eye already reads as an exit. Everything else lifts out
into a `let` of its own.

**018** requires a reason on both `allow` and `expect`. The
[repository policy](#where-a-rule-does-not-apply) determines which Explicit
Rust rules can have such an exception. A reason alone cannot waive a rule.

**019** requires an exhaustive `match` on named outcomes. When a decision
depends on past requests, make it in the
[state machine that owns the lifecycle](#state-machines-and-effects).

The rule denies `if`, `if let`, match guards and both short-circuit operators.
It also denies comparison operators, boolean-returning calls and direct
`matches!` queries. In a match on a tuple of enums, name the variants of
each state and event. A wildcard would decide how to handle future events.
In `a && b`, a false `a` skips `b`. In `a || b`, a true `a` skips `b`.
It checks boolean patterns inside tuples and enum payloads, local macro
bodies and guards written in macro arguments such as `matches!(x, P if c)`.
Compiler desugarings and branches supplied by external macros are exempt.

The rule also denies `bool::then`, `bool::then_some`, `bool::ok_or` and
`bool::ok_or_else`, including qualified references. Turning a predicate into
an `Option` or `Result` still leaves the decision unnamed. A two-arm match
on `Ordering` has the same problem. EXPLICIT019 also checks for repeated
arm bodies in a three-arm match, including two arms that both return
`None`. Keep three-way matches when the three orderings each have a meaning.
For key lookup and vocabulary conversion, see
[Translating between models](#translating-between-models).

For example, the [folder view](../../crates/console-operating-system-consoleos/src/filesystem/folders.rs)
requires separate roots. An edit through a shared root would change both
listings. The [Distinct machine](../../crates/console-core-state-machine-distinct/src/distinct.rs)
starts with the home root and supplies a second root only when the work
identity changes. The view uses that second root or rejects the layout.

Use a range or a pattern when the data already describes the cases. For
independent facts, match on a tuple of named variants. When one outcome
authorizes work, keep that work in its arm. For example, in
`inside_root && walked.insert(path)`, only the `BeneathRoot` arm should
record the visit. Keep `OutsideRoot` distinct from an already visited path.
Replacing the operators with `&` or `|` would evaluate both operands.

For boolean and presence-only `Option` matches, see
[Converting booleans to named outcomes](#converting-booleans-to-named-outcomes).
EXPLICIT023 covers `let … else` and EXPLICIT053 covers `while`.

**020 is not about Rust at all.** It is about the other language a source file
is written in, the one nothing compiles. Every `///` and every `//` in the
workspace was deleted once, on the rule that a sentence beside a line of code is
a second statement of the same thing that nothing keeps true; what was worth
keeping went to the documentation, which is in Orbit now. Then they came back, a
`///` at a time, because the rule was a paragraph someone had read and not a
thing the build could fail on. That is the whole argument for this rule
existing: it is not a stronger claim than the paragraph made, it is the same
claim with a gate under it.

Two stay. A `//!` module head, because what a file is *for* is the one thing no
line inside it can say, and a `// SAFETY:` reason, because EXPLICIT012 will not
pass an `unsafe` block without one -- a rule that forbade it would leave every
`unsafe` in the tree between two rules that cannot both be kept. A reason often
runs past its first line, so it is the run that is allowed once its first line
says `SAFETY:`, which is how 012 reads it too.

It reads the text of the file rather than the syntax tree. A comment is not in
the tree: `///` survives as an attribute and could be caught there, but `//` is
thrown away before any pass runs, so half the rule would be written against the
text anyway -- and a rule enforced by two mechanisms is a rule with two sets of
edge cases. It uses the compiler's own lexer, which knows that a `//` inside a
string is a string.

The fixer removes ordinary line-comment runs while keeping source line numbers.
Runs that contain legal notices, safety explanations, tool directives, API
documentation, or block comments still receive the diagnostic for review.

The head it points at is not itself judged. Whether a `//!` earns its place is a
reading, and a lint cannot do a reading; the backlog carries that as work for a
person.

## Import names

Use an item's original name in imports and re-exports. When two items have
the same name, use qualified paths such as `std::fmt::Error` and
`std::io::Error`.

EXPLICIT106 denies `as` clauses in authored `use`, `pub use`, and
`extern crate` declarations. This covers grouped imports, redundant aliases
such as `use std::path::Path as Path;`, and anonymous aliases such as
`use std::fmt::Write as _;`.

## Where a rule does not apply

Reserve `allow` and `expect` for operations where an external contract
requires a step Rust cannot check. Only these Explicit Rust rules qualify.

| Rule | What the reason must establish |
| --- | --- |
| EXPLICIT058 | Who upholds the invariant required by the unsafe block, function or implementation |
| EXPLICIT059 | Why an unchecked API is necessary and how the caller satisfies its preconditions |
| EXPLICIT090 | Which interface requires a raw descriptor and who owns it during and after the call |
| EXPLICIT095 | Why the operation is safe in a signal handler or between fork and exec |
| EXPLICIT096 | Who guarantees memory validity, initialization, lifetime and ownership |

Use the narrowest scope and prefer `expect` so a stale exception is reported.
Keep the safety documentation and the separate unsafe inventory up to date.

```rust
#[cfg_attr(
    dylint_lib = "explicit096_no_unchecked_memory",
    expect(
        explicit096_no_unchecked_memory,
        reason = "the C caller lends an initialized buffer for this call and we check its length"
    )
)]
```

All other findings stay visible, including in tests, owned forks, generated
sources and tools. Only the lint suite's compiler fixtures may demonstrate
suppressed diagnostics. For unbounded work, make a limit, deadline, or
shutdown condition explicit and test what happens when it is reached.
If the lint misses an existing guarantee, add a compiler fixture and improve
the rule. A documented assumption alone cannot establish a bound.

### Replacing exceptions

`checking::ought` took an assertion's condition as a `bool`, and the argument
for it was that the condition is spelled out at the call site -- `ought(came ==
0, ...)` -- so nothing is left to look up. That held for the comparisons and
not for the rest: `ought(stage.drawn(PATIENCE), ...)` is a name whose truth
condition a reader has to go and find, which is the harm the rule names,
arriving by the road the argument said was closed. It was replaced by a family
of named checks -- `same`, `not_same`, `more_than`, `less_than`, `empty`,
`not_empty`, `every`, `seen`, `happened` -- that put the question in the call.
The lesson is that an allow's reason has to hold at every call site, not at the
ones that come to mind.

`console-core-number-conversion` came off the same way, and it is the better
story because the reason was true. Float to whole number and count to float
genuinely have no conversion in the standard library -- no `From` and no
`TryFrom` in either direction, and the compiler says so if you ask it. What the
allow's reason did not survive was the difference between "the standard library
has no conversion" and "there is no way": `f64::to_bits` is safe and total, and
once a float is in pieces the rest is integer arithmetic. So the crate now
decodes the exponent and shifts the significand, and saturating is three cases
in a type rather than something the arithmetic is trusted to arrive at.

The conversion tests compare against Rust casts over NaNs, infinities,
subnormals, integer limits and rounding boundaries. Test code is subject
to the same suppression policy as production code.

Three things were considered and rejected as ways around a rule, and they are
written down because each looks reasonable until it is said out loud. Wrapping
a `bool` parameter in a closure to satisfy EXPLICIT008 -- the rule is then one
that anyone can pass by wrapping, which is no rule. Taking the `bool` as
`self` in a trait impl so it resolves as `Self` -- that passes on an accident of
how the lint reads types, silently, and turns a later improvement to the lint
into a mystery failure. And a newtype whose only purpose is to carry a `bool`
past the check, which buys notation and still needs the allow.

EXPLICIT007 checks the resolved return type. This includes booleans inside
`Option` or either side of `Result`, including aliases and nested wrappers.
The lint checks future outputs with explicit bounds and includes `async fn`.
For a fallible lookup, `Result<Membership, LookupError>` can report
`Membership::Member` and `Membership::NonMember` while preserving lookup
errors. An enum's variant names depend on the API, so these changes need
review. Trait declarations are checked where the signature is chosen.

## What an error says

EXPLICIT001 and EXPLICIT006 both end the same way: a call that used to swallow
a failure has to say what happened instead. The error is a type of the crate's own now, so what it says is a sentence
someone reads in a journal
rather than a type a compiler checks -- which is what EXPLICIT038 walked the
tree out of, and the last sub-section here is what that does to this one. Three things about that sentence are not the call site's own choice,
and each is written here because it was got wrong first.

### A fallback is not a failure, and the rule cannot tell them apart

001 watches for `unwrap_or`, `unwrap_or_else`, `unwrap_or_default`, `ok`,
`is_ok` and `is_err`. That is a list of calls, not a list of mistakes. Some of
them are a failure someone dropped. Others are a decision someone made, and
the decision is right:

    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());

is not a program ignoring an error. It is a program saying that a session with
no `HOME` still has somewhere to keep its files. Converting it to

    let home = asked("HOME")?;

answers the rule, and turns a daemon that used to start into one that exits --
on the machine where it matters, which is a unit whose environment is whatever
the unit file says and nothing else. Both spellings lint clean. One of them is
a desktop that does not come up, and it says so at boot rather than in review.

So the rule does not ask for a `Result`. It asks that the failure be met, and a
`match` with a named `Err` arm meets it while keeping the default:

    let home = match std::env::var("HOME") {
        Ok(home) => Some(home),
        Err(fault) => {
            eprintln!("controller-desktop: HOME: {fault}; no button anyone moved will be read");
            None
        }
    };

That is the form to reach for where the default is deliberate, and it is how
`console-input-controller` came to zero without making its callers fallible.
Which of the two a site wants is a question about the site -- what should this
program do on a machine where this is missing? -- and the shape of the call that
is there now does not answer it. Every site gets read for that before it is
converted, because the conversion that is wrong is the one that lints.

### Returning `Result` used to be a pass, and is not one now

001 began by asking only whether the *enclosing* function returned `Result`: if
it did, it had already told its caller it could fail, so swallowing inside it
was a choice it was entitled to make. That reasoning holds for the caller and
not for the failure. Saying somewhere in a signature that you can fail is not
saying that you did, and what the exemption sheltered was every shape that
reads as a decision and is not one -- a `strip_prefix` handing back the whole
path, a clock reading becoming zero, a file that could not be read becoming an
empty one -- sitting inside functions whose `Result` was about something else
entirely.

Closing it cost five sites, which is what the exemption had been worth in the
whole workspace by the time anyone counted. Each of them was already doing the
right thing; none of them said so. The rule now asks the same question
everywhere, and the answer is the `match` above.

### The sentence names the purpose, not the mechanism

An error here is read by someone holding a journal and not the source.
`hyprctl failed` names the program that broke and not what the desktop was
trying to do, which is the half that says whether it matters.

    .map_err(|fault| format!("asking hyprctl what is on the screen: {fault}"))

The mechanism is already in `{fault}`, which carries the operating system's own
words about it; a sentence that names it again has spent itself saying what the
next clause repeats. The purpose is also the part that differs between two call
sites running the same command, which is why it cannot be written anywhere but
at the site.

### A helper for a repeated fault belongs to one crate

Where a crate meets one kind of fault in several places and answers it the same
way each time, a private helper is right. `console-device-visibility` has one:

    fn asked(name: &str) -> Result<String, String> {
        std::env::var(name).map_err(|fault| format!("{name}: {fault}"))
    }

It folds an unset variable and one that is not text into a single answer, and
its comment says why: to that crate's callers neither is a thing they can do
anything about beyond saying so.

It does not belong in a shared crate, and `console-input-controller` is the
reason. That crate reads the same `VarError` and pulls the two cases apart,
because there they are not the same thing at all -- a device no one pointed at
is ordinary and is most of the time, while a name set to something that is not
text is someone trying to point at a device and missing, and it used to arrive
as the same silence. Both crates are right about their own machine. A shared
helper would have to pick one of them, and picking either makes the other one
wrong.

So a helper of this kind stays in the crate whose policy it carries. What is
shared is this page: the grammar of the sentence, and the question in the first
section that every site has to answer for itself.

### And then 038 reopened the first sentence of this section

"The error is a `String`" was the standing answer when 001 and 006 were
written, and EXPLICIT038 is the argument that it should not be. Nothing above
is withdrawn: every word of it is about the *wording* of a fault, and the
wording is exactly what survives the change. An enum naming the ways one call
can fail, with `Display` on it, says the same sentence into the same journal --
what it adds is that the caller reading it is no longer the only thing that can
act on it.

The three sub-sections keep their jobs and gain a place to live. The purpose
rather than the mechanism is what the `Display` arm spells. The helper that
folds two faults into one answer becomes the `From` that turns someone else's
fault into one of this crate's own cases, in the crate whose policy it is, for
the same reason it could not be shared before. And the question in the first
section -- what should this program do on a machine where this is missing --
is the one a variant is a name for.

## Where clippy disagrees

Two of these rules contradict a clippy lint, and `just ready` runs clippy with
`-D warnings`, so the disagreement is a broken build rather than an argument.

`clippy::manual_ok_err` wants `Result::err()` wherever a `match` turns a
`Result` into an `Option`. That call is exactly what EXPLICIT006 forbids: it is
the moment an error becomes an absence. The house rule outranks the inherited
one, so the `match` stays and clippy is allowed at the site, with the reason
written above it:

    // clippy wants `Result::err()` here, which is the exact call EXPLICIT006
    // forbids: it turns a failure into an absence. The rule the workspace
    // wrote for itself outranks the one it inherited.
    #[allow(clippy::manual_ok_err)]

On the smallest item that silences it. If a rule ever collects more of these
than can be read at a glance, the entry belongs in `[lints.clippy]` in the
workspace manifest instead, once -- a scatter of attributes saying the same
sentence is worse than one place saying it.

`clippy::single_match` is the other one, and it crossed that line the day
EXPLICIT019 conversions began: every guard clause rewritten as a `match` has
one arm that names an outcome and does nothing about it, which is the shape
clippy wants folded back into the `if` the house rule forbids. It is allowed
in `[workspace.lints.clippy]` in the root manifest, with the reason beside it,
rather than on every site -- and beside it the rest of the same argument,
`single_match_else` and `match_bool` and `equatable_if_let` and
`option_if_let_else`, each of which asks for an `if` back somewhere 019 has
put a `match`. Every crate inherits that table with `[lints] workspace = true`
and says nothing else about lints, so the next crate is covered before it is
written.

## Tests are held to every rule

No lint looks at `cx.sess().opts.test` any more. Every rule used to return
early for the harness build of a target, on the argument that a test that
panics is a test that fails, and 020 and 051 were the two it was taken back
from. The same argument took it back from the rest.

A test is where someone goes to find out what a thing is supposed to do, and it
is read by the same person who reads the code under it. An `unwrap` in a test
says the same nothing it says anywhere else: a failure that names no reason,
where a `match` would have said which part of the setup was missing. And the
old line was one nobody could see from the file -- `tests/the_tree.rs` is a
test build and a `#[cfg(test)] mod` inside a library is not, so the same line
was legal in one and denied in the other.

What a test still does differently is what the harness demands of it rather
than what the rules forgive: a `#[test]` function is called by the harness with
nothing and answers `()`, so the rules that read a signature -- 002, 007, 008,
024, 034, 038 -- skip a function carrying the attribute, and nothing else.

## The nine that came after, and the half of them that are about cost

024, 025 and 026 are the suite finishing an argument the backlog had been
keeping for it. Each is a thing a signature cannot say: 024 that two quantities
are not the same quantity, 025 that a number is standing for a case the type
does not have, 026 that a name read out of the air belongs to someone. All
three are the same complaint the first twenty-three make -- something that
matters is not written down -- reaching one step further out each time, from
what a function returns, to what it takes, to where it got what it takes from.

**024** is the largest of the three and the largest arrival since 019. What it
asks is narrow enough to decide off a signature: no two parameters the compiler
would accept in either order, over bare representations only. What it cost was
a type for every quantity this tree actually has, and no one had counted that
before the rule existed to count it. Geometry was the worst of it, and
`oklch_to_rgb(lightness, chroma, hue)` was the shape of the whole problem in one
line -- three `f64` in an order that is right because someone remembered it.
`console-core-geometry` is what came out of the largest half: a place and a size
had been written out in about fifteen crates, and one `Point { across, down }`
and one `Size { wide, tall }` answer for all of them. The rest went a family at
a time rather than a function at a time, because the same pair kept arriving --
a summary and a body, an old name and a new one, a heading and a key -- and a
type per function would have been a type no one could name twice.

**025** arrived denied, which almost nothing does. The tree was already keeping
it, and 015 is why: a rule that makes arithmetic name its policy sends every
clamp to `within_limits_*` and leaves nowhere for a hand-written `MAX` to be.

**026** is the format rule said about ambient state. A `.desktop` file is read
in one crate and `desktop.conf` in another because a second reading of one
thing drifts quietly; a variable read from the environment is the same shape
with less ceremony, and `console-device-locations` exists because two crates once
answered `/root` for `HOME` and neither of them said so. Centralize reads in
the provider and pass the result to callers.

Then 027 through 032, which are about what a line costs rather than what it
says. The suite's sentence still holds and only the noun changes: an allocation
no one wrote down, a walk no one wrote down, a process no one wrote down. The
harm has the shape 016's has -- it is invisible while the list is short, and
the day the list is not short there is nothing to notice, because the code
still reads exactly as it did.

**027** is the pair of words that cancel. `.collect()` followed by `.iter()`
allocates a list to do what the iterator it was made from was already doing.
Two shapes: chained, where the collection is a temporary and nothing else can
possibly be looking at it, and bound, where a `let` is used once and used to
walk. The bound half is asked narrowly on purpose -- a list walked twice, or
walked inside a loop, is saving the work rather than wasting it, and both of
those are common and right.

**028** is the accidental square: a list searched from inside a loop over
another list. The first sweep of it wrote the sentence rather than the fix at
most of its sites -- a handful of open menus, a handful of networks in range --
and the sentence was wrong at every one of them, because a handful is what a
list is on the day someone writes the allow and not on the day it matters.
There are no allows on it now. What the sites turned into is the argument for
the rule: a `BTreeSet` beside the list where the order of the list is the
answer, an `entry` on a `BTreeMap` where the walk was really grouping and the
search falls away with it, `Path::ancestors` where the walk was really a prefix
test. Two things it does not ask about, and both are why the rest is
believable: a table whose length was typed out, and a list made inside the loop
that walks it -- built and walked once per turn, which is one pass rather than
a square.

**029** is the same multiplication where this device actually pays for it: a
started program, which is a fork and an exec, and is one short word inside a
loop. `console-compositor` will say what every window is in a single reply, and
the loop belongs on the far side of that reply. It was written asking after
files too and that half was taken back out, because a read is microseconds and
almost every file this tree opens in a loop is genuinely one file per item --
sysfs keeps one file per core, and a rule that is four-fifths allow is
paperwork rather than a rule.

**030** is what a borrow-checker complaint turns into when the fix was a guess.
`f(&held.clone())` allocates a copy so it can lend a borrow of it, and `&held`
was already that borrow. It is asked only where the copy and the thing are the
same type once references are peeled, which is where `&held` is exactly what
was meant. What it found is worth reading rather than deleting: a copy lent to
one argument of a call whose next argument moves the original is a copy the
compiler asked for. Check whether the borrow can end before the move.

**031** is the shape 014 left behind. Stock clippy's `needless_range_loop`
fires where a counter is used to index, and indexing is denied here -- so what
`for at in 0..held.len()` turns into in this tree is `held.get(at)` and a
`None` arm that cannot happen, which clippy reads as a counter used for
something and leaves alone. `iter()` says the walk with the item as its
subject, and takes `enumerate` where the position is really wanted.

**032** is a whole walk spent on one bit. `Iterator::count` consumes to the end
by definition, and the definition is the part no one reads: compared against
nothing or one it is a question about emptiness wearing a number, and `.any(…)`
and `.next().is_some()` stop at the element that answers it. A `len` is a field
rather than a walk and is not asked about here -- stock clippy's `len_zero` is
on in this workspace and has the rest of what there is to say.

None of the six is a rule stock clippy already keeps. `needless_collect` and
`redundant_clone` are nursery and off; `format_push_string` is restriction;
`needless_range_loop` is on and does not reach the shape 014 produces. What is
on is on, and this suite does not repeat it.

**033** is 001 said about an `Option`, and it is the last of the family 004
started. 004 took `unwrap` and `expect`, the two that announce themselves by
crashing. 001 took `unwrap_or`, `unwrap_or_else` and `unwrap_or_default` over a
`Result`, where what is swallowed is someone else's error. What was left was
the same three methods over an `Option`, where there is no error to swallow and
the fault is the quietest of the four: a `None` meant something, and the line
answers it with a value that is either a sentinel -- 025's fault, reached by a
different road -- or, with `unwrap_or_default()`, not written down at all. The
reader has to know the type to know whether the machine just ran on an empty
string, a zero, a false or an empty list, and a type that changes under the line
changes the answer without touching it.

It arrived denied, and the tree broke it in three hundred and eight places, in
thirty-eight crates. What those sites turned into is the argument for the rule,
because they were not all one thing:

  - most were a `match` with both arms and the chosen value written at the call
    site, often beside a named constant -- `NEVER_OPENED`, `NOTHING_SAID`,
    `THE_FIRST_PAGE` -- which is the whole of what the rule asks for;
  - a few were a real fault wearing a default. `console-browser-extension` wrote
    a file called `file` beside a path that had no file name, and
    `console-manifest-engine` staged and kept one the same way; both now refuse,
    and `laying::staged` hands back an `Option` so the caller has to;
  - three shapes were the same answer written out in several crates, and the
    rule is what made that visible. `Option::unwrap_or` cannot be deleted from
    seven crates stepping round a list without someone deciding what an empty
    list means, so `console-core-walking` decides it once;
    `without_a_comment` joined `console-core-initialization-files`, whose business a
    comment already was; and the evdev device description that
    `console-input-gamepad::finding` owns had been copied into two other
    binaries, which now call it.

`ok`, `is_ok` and `is_err` are 001's and are not repeated here. `ok_or` and
`ok_or_else` are not asked about at all: turning an absence into a fault is
naming it, which is one of the two things this rule wants.

015 changed to let the largest of those families out honestly. `/` and `%` by a
`NonZero` are no longer bare arithmetic, because division has exactly one
failure and that type is the proof it cannot happen -- so
`checked_rem(many).unwrap_or(0)`, which used to be the only spelling 015
allowed, is now `at % many` over a `NonZeroUsize` built once, where the decision
about an empty list is made out loud instead of at every division downstream of
it. It is the one place in the suite where a policy is a type rather than a
method, and it is there because a type can carry a proof a method call cannot.

## The five that came out of someone else's list

034 through 038 were read off a taxonomy written for C++ -- clang-tidy's
`performance-*`, `bugprone-*`, `concurrency-*`, `portability-*` families and a
list of architectural rules under them. Most of it was already answered here or
is a fault the borrow checker will not let anyone have, and what was left was
five questions this tree could be asked and had not been. Two of the five came
back with call sites, one came back with a number, and two came back green,
which is the ratchet working rather than five rules landing at once.

**035 is `concurrency011`, and it is `console-program-lifetime`'s own argument
finished.** That crate exists because a panel leaked sixty-five `pactl
subscribe` processes, and its answer is that a caller has to say whether what it
started dies with it or outlives it. Threads were never asked the same question,
so every listener in the tree was started with `let _ = std::thread::spawn(...)`
-- the handle dropped on the line that made it, nothing able to ask whether the
thread was still running, and nothing at the site saying whether outliving its
starter was the point or an oversight.

Only half the answer carries over, and the half that does not is why the word
matters more here. A child can be ended from outside, so `Alongside` does
something as well as saying something; a thread cannot be, so a caller that is
waiting on one holds the handle and joins it, and a caller that is not has
nothing to hold. `console_program_lifetime::threads::let_go` is that second case
said out loud: it takes the handle, takes only a thread that answers nothing,
and drops it. The same drop, with a word on it.

The portable `console_core_effect::reconnect::reconnect` effect runs on the
caller's worker. The subscriber owns the worker and supplies its stop signal
to both the attempt and the wait.

**036 is `architecture008`, and it turns a scan into a question.** A program
this desktop runs and did not write has been a variant of
`console_device_external_programs::Program` for a while, crossed against
`[packages]` by a test; what held the rule was a scan of the source for a
string literal at the front of an arguments, which is a net, and the README of that
crate already says what is wrong with nets. The lint asks the compiler instead:
`Command::new` with a literal, wherever it is spelled and whatever the type is
imported as.

What the sweep found was the half no one had looked at. Every literal left in
the tree was one of *our own* programs -- `console-say`, `panel-pictures`,
`console-dictate` -- which are on the device only because `desktop.conf`'s
`[build]` names them, and were therefore exactly the same unchecked claim the
foreign ones had stopped being. `console-device-internal-programs` is the other list,
crossed against `[build]` by the test beside the one that crosses `[packages]`.
It also resolves: a program of ours is looked for beside the binary that is
running before it is looked for on `PATH`, because a nested desktop runs what
was staged for it and three crates had written that walk out separately.

**034 is `api012` and 037 is `portability002`, and both arrived green.** 034
asks that a function which hands back a value and changes nothing say
`#[must_use]`, so that EXPLICIT009 can see a caller throwing the answer away;
it found one site in the tree, a proc-macro entry point whose shape belongs to
the compiler, and that is now one of the four kinds of signature it does not
ask about. The reason there was nothing else is 002: every function here goes
through `Result`, and `Result` carries the attribute itself. 037 denies
`to_ne_bytes` and `from_ne_bytes`, which are the one property of a layout that
is nowhere in the line that writes it; `console-bus-freedesktop` reads a byte order out of
the first byte of a D-Bus header and has never reached for the native one.

Neither of those two is a rule the tree earned by breaking it, and both are
worth the file anyway: what they cost is a paragraph, and what they buy is that
the day someone writes the spelling that looks like it means "no conversion",
the gate is already there. That is a different thing from the warned tier,
which is for a rule the tree is walking toward.

**038 is the suite arguing with itself, and it was the last rule with a
distance.**
001 makes sure a failure met is a failure said. 002 puts every function through
a `Result` so a caller's shape does not change when the thing it calls learns
how to fail. 005 makes sure the answer is met. Then what arrives is a `String`,
and a caller that met it can do exactly one thing with it, which is show it to
someone: "the socket is not there" and "this desktop may not read it" reach
the same arm, nothing can retry one and give up on the other, and a fault
carried up through two crates is a sentence the second one is guessing the
wording of.

It stood warned while that was walked back, which is what that tier is for, and
the distance was most of the crates in the tree. `Wire`, `Torn` and `Why` were
what the answer looked like where it was already written -- an enum naming the
ways one call fails, `Display` on the enum so the words are written once, `From`
where a fault crosses a crate boundary and becomes one of the receiving crate's
own cases. Every other crate has one now: `Unwritten` for the four steps of a
write, `Unpressed` for everything a press walks through, `Awry` for what a stage
can see, `Unapplied` for the ways an apply does not happen. It went a crate at a
time, bottom-up, the way 002 went, and the sentence each fault used to print is
the `Display` arm that replaced it -- so the journal reads as it did, and the
caller can now ask which fault it is looking at.

## 048, which asks about the type rather than the code in it

Every rule before it reads something someone wrote in a function. 048 reads
the shape of a type and asks how many of the states it can be written into are
states it really has. The struct that prompted it is the one everyone has
written: a `bool` saying whether the thing worked, an `Option` holding what it
produced and an `Option` holding what went wrong, which is three fields, eight
spellings and four meanings -- and the other four are reachable by a caller who
sets one field and forgets the next. That struct is an enum written out flat,
and the states are real; they were simply never named, so nothing counts them
and nothing fails when a fifth arrives. `Option<Option<T>>` and
`Option<Result<T, E>>` are the same complaint in a smaller shape, three states
spelled as two questions, with the reader left working out which absence meant
what.

It is EXPLICIT016's argument moved from the match to the type. 016 denies the
wildcard arm so a decision names every case; the case the wildcard was hiding is
usually a combination the type should never have let exist. Both halves are read
out of a Haskell habit that has a sentence for itself: make illegal states
unrepresentable.

The false positive decides how narrow it is. What is asked about is a `bool`
standing beside an absence in the same struct -- a flag and the thing the flag
is about -- or beside another flag, which is the same shape with the payload
left out. Two `Option` fields are frequently two optional things and are left
alone. The message says how many fields it read that way and how many spellings
they make, so what `just explicit` prints is a distance to argue with rather
than a verdict. Model independent fields separately and test the combinations.

The fix at a site is usually more than a rename, and the help says so. Where the
flag was set by a check, the variant holds what the check found -- `Yes(Socket)`
rather than a yes -- so whatever does the work takes the thing and cannot be
called without it, and the gap between the check and the doing closes with it.
That is what Elixir gets from a second function head. Rust has one definition
per name and no dispatch on a return type, so the same guarantee has to live in
the type, which is where this rule keeps pointing.

`Result<Option<T>, E>` looks like the third nesting and was in the rule until
the count came back. It is in hundreds of signatures here, and every one of
them is right: EXPLICIT002 puts every function through a `Result`, so that shape
is the ordinary way to say *the call happened and the thing is not there* --
the outer answer is about the call, the inner one about the value, and they are
two questions rather than one asked twice. A rule that condemns the house style
is a rule no one keeps, and finding that out cost one run of `just explicit`,
which is what the warned tier is for.

What the run found when the distance was walked was a split, and the split is
the rule. Some of the structs were the flat enum it is named for and are enums
now: a player that is playing, paused or stopped rather than two flags that can
both be true; a button that is loose, held, shared or already gone rather than
an instant and two more flags; a key drawn pressed, under or plain rather than
a pair whose fourth spelling the drawing quietly ignored. Every one of those
lost a combination no one meant, and two of them were answered by an enum the
same file already had. The rest were fields that really are independent -- a
wayland surface's separate promises, the flags someone typed on a command
line, what hyprctl says about one window. Each field answers a separate
question.

## The three TigerStyle asked for

tigerstyle.dev is TigerBeetle's house style, and read against this suite most
of it was already written: its dimensionality is 007, 008 and 024, its "do not
copy in the data plane" is 030. What was left was a short list of limits this
suite never asked about -- what a program may consume while it runs rather
than what a call says it returns -- and these are the ones worth a lint. Two of
its rules stay refused: assertions everywhere are panics with a reason
attached, which 004 denies, and a fixed interval is 021 read backwards.

**049 is the Power of Ten's no recursion.** The depth of a walk that calls
itself is whatever it is handed, and the stack it spends is a limit nobody
wrote down. It asks the crate rather than the function, because the case worth
finding goes through a second one: every place one of the crate's functions is
named, called or handed on, is an edge, and the site is reported when what it
names finds its way back. A trait method is followed to the impl the types
choose, so a `Display` that formats its children is the same walk. The answer
is a stack of the walk's own, emptied in a loop, or a depth handed in and
counted down.

**050 is a function that fits on a screen**, 013's other half: a body whose two
ends cannot both be seen has no shape to show. Blank lines are not counted,
because 013 asked for them, and neither are the arms of a `match`, because a
decision over a long enum is as long as the enum and says nothing about the
function around it. What it finds is sequences rather than decisions, and what
comes out is named stages.

**051 is TigerStyle's fixed-width integers, all of them.** A `usize` is a range
the machine decides and the source never declared. It was written narrow first,
asking only about a field of a serialized type, on the argument that a position
in a list in memory is honest at the width the list is measured in -- and that
is the argument TigerStyle refuses, because the width is the standard library's
decision and a tab, a row or a count of pages is a quantity this tree means.
What is asked about is the type as written, in a signature, a field, a binding
or a turbofish, and the type of every `let` that wrote none -- a binding the
compiler typed holds the machine's width exactly as well as one somebody typed,
and an editor draws `: usize` beside it all the same. A `usize` a `len()` hands
to a comparison or a `get` and nobody keeps is not asked about, and the place
the two meet is a named conversion.

All three arrived warned, and what 049 and 050 found is where a reader would
guess: the D-Bus signature walk and the directory walkers for 049, the apply,
the panel's surface and the nested desktop's main for 050. Those two are
denied now: the walks keep a stack of their own, and the long bodies are named
stages called in order. 051 is denied with it, ahead of the tree: it is in
every crate, and goes the way 002 did, a crate at a time, with the gate red
until the last one is answered. `just explicit` prints the rest.

**052 keeps system calls in platform adapters.** Only Linux and Unix
implementations can depend on Rustix under their platform's target condition.
Their callers request operations such as waiting for a descriptor or stopping
a supervised child. The architecture checks enforce dependency ownership and
reject Rustix types in public signatures and re-exports. The hosted
`console-operating-system` facade selects the Linux provider on Linux.

Rustix represents ownership with `OwnedFd` and reports errors through `Result`.
Signal handler installation needs the return restorer supplied by glibc.
`console-operating-system-unix-signals` declares that one symbol and supplies
the implementation behind `console-operating-system-signals`.

**053 is the `if` at the head of a loop.** A `while` asks a question every
time round and leaves on the false answer, and that answer is written nowhere:
where the walk stops is found by working out when the condition fails. It is
019's complaint and 023's, one place over. What a `while` walks is a list,
an iterator or a source of events, and then it is a `for`, or an iterator word
that says what is walked and where it ends. `while let` is the same question
put to a pattern. It arrived denied, with `while` still in most of the tree's crates,
and they were walked onto a `for` or an iterator in the same stretch rather
than left standing warned.

**054 is the `loop` 053 would otherwise have sent everything to.** A `loop`
ends wherever a `break` was written, which is further from its head than a
`while`'s condition. A list is walked with a `for`, a sequence of steps with
`successors` or `from_fn`, a search with `find_map`, and a program that runs
for as long as something hands it events is a `for` over the receiver or the
reader that hands them, which ends when that source does. Waiting for a thing
is `console-operating-system-waiting`'s, and it is written the same way. It arrived denied with
053, and `console-operating-system-directory-listing` is where the most common of the loops
it found went: a stack of directories and a `while let` over its pop, written
out in about ten crates.

## 081, which asks who owns a value

An `Arc` is a value nobody owns. Each holder keeps it alive and none of them
decides when it ends, so it is freed by whichever lets go last, on whatever
thread that one is running on, and its `Drop` runs there with it. That is the
determinism 039 and 077 keep, lost in a type rather than in a call, and it is
the cost argument the rules after 026 make as well: every clone and every drop
is an atomic write to a count that every holder's core shares, priced nowhere
on the line that pays it. `Arc<Mutex<T>>` is 068's global handed to everybody
instead of to nobody. `Rc` is the same question on one thread and the `Weak` of
either is a handle to something that may already be gone, so the four are
asked together -- an `Arc` denied alone is an `Rc` written instead.

What it asks for is an owner: the value moved to the one place that uses it,
lent with a borrow -- `std::thread::scope` lends across threads for as long as
the scope -- or held by an actor that answers requests about it, which is JPL's
eighth rule for flight software said in Rust: one owning task for a shared
object, and ownership passed explicitly, preferably by message. It reads the
type as written, the `Arc` in `Arc::new` and `Arc::clone` included, and a
`.clone()` that makes an owner with no type at the call; the type is known by
the standard library's name for it, so a type of this tree's that is called
`Arc` is left alone, and its case has one. It arrived warned. What it found is
mostly the panel's handlers -- an `Arc<dyn Fn>` per button, cloned into every
GTK signal that can press it, which is the closure the `programs.md` note in
Orbit already wants to become a request sent to the page's machine -- and after
them an `Arc<Mutex<…>>` between a thread that reads and a thread that asks, in
the event subscription, the status bar and the notification daemon, which is an
actor written by hand without the mailbox. The media viewer's clock and sound
are the third kind: one value read at once by the card and by a picture thread
that was let go, which a scope can lend only once somebody waits for that
thread.

## The ones that are about somebody else

Every rule before 082 is about a program being wrong on its own. These are
about a program being right until somebody wants it not to be, and they were
read off the other kind of list: what the published vulnerabilities of the
last twenty-five years have in common once the products are taken away. Most
of that was already answered here. A read past the end of a buffer is 014 and
015 and 059; a failure nobody met is 001 and 005; an arm that decides for
cases nobody named is 016. What was left is what this suite had never asked
about because none of it fails: the filesystem, a shell, a child, a descriptor
and a length, each doing exactly what it was told by whoever got to say.

They are three arguments, and they are the three that list keeps finding.

**A value from outside is given more than it earned.** 082 is a string handed
to a shell, which parses it. 086 is a name handed to `join`, which lets a `/`
replace the base and a `..` leave it. 088 is a length handed to the allocator
and 087 a stream read until its writer chooses to stop. 094 is a secret handed
to every function that takes a word. Each asks for the same thing 024 and 065
ask for: a type that only a checked constructor makes, or a literal somebody
read, where there was a `str`.

**The safe form was a second call somebody had to remember.** 091 is
`CLOEXEC`, which the kernel's own calls leave off. 093 is `env_clear`, which a
`Command` does not do. 092 is the two calls that have to come before `setuid`.
095 is the list of what may run in a handler, which is the sentence
EXPLICIT012 has every `install_handler` promise and nothing reads. 089 is the
conversion that cannot fail because it was told not to say.

**Two steps that should have been one.** 084 is a path asked and then used.
083 is the same fault with root on one end of it: a path walked again at every
call, through a directory its owner can rearrange between two of them. 085 is
a name chosen and then made, in a place where somebody else can make it first.
The answer to all three is the kernel's -- open it and meet what that says,
reach beneath a descriptor rather than along a path, make with the call that
refuses what is already there.

090 and 096 are the two that are about memory after all, at the two places a
safe language still lets a number stand for a thing: a descriptor kept as an
`i32`, and a slice declared out of a pointer and a length. 096 is 059's list
and is a rule of its own only because 059 is denied and the tree still writes
`from_raw_parts` over a mapping; when what is left is what the allows explain,
the names move there and the crate goes.

083 and 093 are asked of the crates that run as root and nowhere else, the way
the flight rules are asked of the kernel, and their cases are built as a crate
named like the engine's. Which crates those are is a prefix in each rule's
`runs_as_root`, which is one more place than a fact should be written; the
day a third rule wants it, it moves somewhere all three read.

They arrive `Warn`, all but 092. Several have nowhere to point yet, which is the
position 002 was in before `console-core-never`: there is no crate that opens
beneath a descriptor, no type for a name that may not climb, no `Secret`.
Each rule's head says what the thing it is waiting for has to be, and the
distance `just explicit` prints for it is mostly the distance to that crate.
092 expected to find nothing, found nothing the first time it was run over
the tree, and is denied.

Four more came after, out of the same list, and each is one of those three
arguments again. 097 is 087 and 088 with a thread in the middle: an
`mpsc::channel()` holds whatever its sender puts in it, and `sync_channel`
is the same queue with the bound said. 098 is the way round 064 -- a decode
into a `Value` accepts any JSON, and the checking is then done a field at a
time by every reader separately. 099 is two readers disagreeing in one line:
a prefix test on text does not know where a component ends, so
`/home/someone-else` passes for `/home/someone`, and `Path::starts_with`
asks the question that was meant. It reads only a literal with no `/` at its
end, which is its own boundary when it has one. 100 is the spellings that
stop a connection asking who answered; nothing in the tree writes one, so it
arrived `Deny`, a ratchet like 037 and 059. The other three arrived `Warn`.

094 grew a half at the same time: an `==` or a `!=` with a secret's name on
either side, because a comparison that stops at the first byte that differs
says in how long it took how much of a guess was right. Its names stayed as
they were. A token and a signature are secrets in the list it was read off
and are a lexer's and a D-Bus message's here, and a rule that reads names
has to be right about the names it reads.

Then four that are each the other half of one already here. 101 and 102 are
about a mode. 101 is the two shapes of one that are a door -- the bit that
lets others write, unless the sticky bit is beside it, and the bits that run
a file as its owner -- written as an octal number that reads like any other.
102 is 084 with the order turned round: a file made open and narrowed on the
next line exists in between with the wrong mode, and the narrowing is by
name, which is walked again. The mode goes in the call that makes the file.
103 is 029 said of a thread and 097 said of a count: a `spawn` in a loop is
as many threads as the list is long, and the list is whatever arrived. 104
is 094's other end -- a secret that has a type should not also have a value
in the repository, where it is in every clone, the public copy and the
binary. It reads names for the reason 094 does. All four arrived `Warn`.

What they do not reach is the largest part of that list and is not a lint's
to hold: whether the thing that was asked for is something the asker may
have. A rule can see that a call was made and not that it was the right
call, and that half is the checks'.

## Merge audit

`just explicit-gate` checks the shared policy and runs the same inventory
as `just explicit-batch audit`. Its full matrix
includes workspace targets, UEFI kernel targets, and owned fork libraries
resolved by the desktop. The default requires zero findings. During migration,
pass `--baseline PATH/TO/remaining.json` to reject new findings against a
reviewed inventory. The [batch guide](migration-collector/BATCHES.md)
describes the matrix, report format, and internalization checks.

`just explicit` prints a workspace summary for inspection. `cargo x rules`
remains available as a local check. Deployment uses the shared gate through
`just ready`. Set `EXPLICIT_BASELINE` to an absolute path when using a
reviewed full-workspace report across deployment worktrees.

## It needs rustup on PATH

`cargo dylint` asks the toolchain what it is before it builds anything, so
`rustup` has to be findable. Cargo will find the `cargo-dylint` subcommand in
`CARGO_HOME/bin` whether or not that directory is on PATH, which is the trap:
without `rustup` the run gets far enough to look like it started and then dies,
and a summary that greps for warnings then reports a clean workspace when
nothing was ever linted. Make sure both `rustup` and `cargo-dylint` are on
PATH for the shared gate.

Nothing here is on the device's path. The device compiles what
`desktop.conf`'s `[build]` names, and this is not in it.
