# Checking host access

## Choosing a crate name

Use `console-core-*` for algorithms and types that work across operating
systems. Hosted code can request a file, clock or other capability through a
shared interface. Keep platform paths, native APIs and provider selection in
`console-operating-system-*`. Use `console-device-*` for shared session behavior
such as installed commands, session locations and the event relay. Reserve
`-service` for a resident host and `-client` for its callers.

The core prefix describes OS independence. The `portable` and `freestanding`
declarations below make stronger, separately checked promises.

The [concurrency contract](../console-core-concurrency/src/lib.rs) describes
worker grants, completion and joining. [Actors](../console-core-concurrency-actors/src/lib.rs)
use a supplied executor. [Hosted workers](../console-operating-system-workers/src/lib.rs)
implement that contract with threads. The [effect guide](../console-core-effect/README.md#building-a-machine-and-its-driver)
describes where to put decisions, external work and provider selection.

## Declaring access

Every root workspace package starts with no direct host access. Declare
only the services its own code needs in Cargo metadata. A portable
contract such as [wall clock](../console-operating-system-wall-clock/Cargo.toml)
can require a clock from its caller while forbidding direct clock reads.

```toml
[package.metadata.console]
portable = true
host-services = []
test-host-services = ["Clock"]
```

Omitting `host-services` has the same effect as an empty list. New packages
are checked automatically.
`test-host-services` adds access only when compiling a test harness and requires
an explicit base list. A production library linked into a test still has its
production limit. Runnable examples and targets built without the test
harness also need their services in the base list. Check the call site
before widening a permission. A portable library can take a provider instead.

Keep Rustix inside platform-specific operating-system implementations.
The dependency ownership tests inspect Cargo package names, including
renamed, optional, build, development and target-specific dependencies.
The architecture collector checks resolved public signatures and re-exports.
[EXPLICIT145](../../tools/explicit-rust/README.md#portable-public-contracts)
also reports platform-specific standard library types such as `OwnedFd`,
`BorrowedFd` and `UnixStream` during the regular Explicit Rust audit.
Use standard types such as `std::fs::File` and `std::io::Error`, or describe
the operation with a shared contract type. A provider can keep native state
in private fields. Convert flags and errors before returning to the caller.

The available names are `Clock`, `Configuration` (process environment),
`Console`, `FileSystem`, `Network`, `Process`, `Scheduler` (threads) and
`System` (raw system APIs with no finer classification). The
[shared classifier](../../tools/explicit-rust/shared/host.rs) lists the calls.
References to recognized functions count even when they are passed as values.
The package check includes filesystem builders recorded by the architecture
collector. It checks the package that makes each call. Callers do not inherit
a provider's requirements. The separate `portable` check still examines linked
libraries and platform types.

The portable CI job runs `explicit-ci portable` for the default and all-feature
builds. It passes Cargo's declarations to the `architecture_facts` compiler
lint through Dylint's tracked configuration. The service check builds all
targets of every workspace package in its own cache so a test build cannot replace
a production library's collected facts. An undeclared operation fails that
compilation. To reproduce it, pass a fresh output directory to
`cargo run --locked -p console-development-tasks --example explicit-ci -- portable <directory>`.
Plain `cargo check` does not load Dylint.

This checks resolved host references in Rust code compiled for the CI host.
Other platforms may compile different calls. External
programs, native code and unclassified APIs can have additional behavior.
Runtime grants and quotas still apply to each request.

## Freestanding libraries

Declare the smallest runtime the library can use with default features disabled.
For example, the arithmetic library has both guarantees.

```toml
[package.metadata.console]
portable = true
freestanding = "core"
```

`portable` checks host access in hosted builds. `freestanding` checks which
Rust libraries the target needs. A crate can offer a freestanding library
and expose a host adapter in a separate crate. Some kernel and ConsoleOS libraries
also build without the standard library while depending on a specific OS
contract.

| Declaration | Target libraries | Typical use |
| --- | --- | --- |
| `freestanding = "core"` | `core` | Borrowed inputs, fixed capacity storage, state transitions |
| `freestanding = "alloc"` | `core` and `alloc` | Owned strings, dynamic collections, reference counting |

Use `#![no_std]` and `#![forbid(unsafe_code)]` at the library root. Put
hosted APIs in a separate crate and supply external operations through effects.
Keep hosted dependencies out of the portable crate. Prefer caller-provided storage when
capacity is known. When a library needs a heap, document who pays for
growth, bound work on untrusted inputs and report capacity failures.
Supply clocks, randomness and I/O through the caller.

The [storage lints](../../tools/explicit-rust/README.md#caller-provided-storage)
check the minimum API for concrete collections and heap temporaries in
operations taking caller buffers. Keep owned helpers behind an optional
`alloc` feature, and declare `core` when the library works without them.

The [architecture test](tests/portability.rs) checks the declarations and
the safety attributes. The kernel owns raw memory access. The font types
have two audited byte-casting implementations under `bytemuck`. The
[secret erasure library](../console-core-secret-erasure/src/lib.rs) owns
one volatile store behind a safe slice API. The synchronization and screen
capture contracts expose standard library locks and paths and remain hosted.

The portable CI job runs both tiers on `x86_64-unknown-none` and
`thumbv7em-none-eabi` using the pinned nightly and its `rust-src` component.
It builds the target libraries from source with `-Zbuild-std`, enabling
existing `no-std-float` or `libm` features for crates that offer them.
Build scripts and procedural macros run on the host. Cargo unifies features
within each tier, so also check individual libraries when changing feature
wiring. These builds cover the selected targets and feature sets. They do
not prove that all dependencies are safe Rust or that stack usage is bounded.

Run just these checks with
`cargo run --locked -p console-development-tasks --example explicit-ci -- freestanding target`.
