# Checking host access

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
