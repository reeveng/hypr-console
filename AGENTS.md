## Languages

Try to maintain an almost exclusive rust codebase, only when it's impossible to do otherwise are other languages allowed.

## Dependencies

Get explicit approval before introducing a new third-party dependency, directly or transitively.

Send library diagnostics through `console-core-logging`.

## Crate boundaries

Use `console-application-*` for user-facing apps and panels. Use `-service`
for resident hosts and `-client` for libraries that talk to a service. Keep
installed command names stable when renaming Cargo packages. Spell out
abbreviations in first-party package names when they have an established
long form.

Import settings components through `console-application-settings`, reusable
UI components through `console-panel-user-interface`, geometry through
`console-core-geometry`, and shared bit and byte types through
`console-core-computer-concepts`. Register new facade families in
`CRATE_FACADES` in the architecture dependency tests.

## Rust changes

Read the [Explicit Rust workflow](tools/explicit-rust/README.md#writing-explicit-rust)
before editing Rust. Check the owning type and affected callers before changing
a signature. For lifecycle changes or work that finishes later, use the
[state machine and effects guidance](tools/explicit-rust/README.md#state-machines-and-effects)
when choosing the implementation.

For fallible work, [choose the failure boundary](tools/explicit-rust/README.md#choosing-the-failure-boundary).
Name what can safely continue, which failures permit a retry, and who
receives a terminal failure. Test cleanup and rejection of late work.

For [model translations and lookups](tools/explicit-rust/README.md#translating-between-models),
give each kind one owner. Use `Words` and `console-core-schema` for checked
representations and keyed selection. Keep the decision in a named operation.
Use `Ordering` when all three outcomes have distinct meanings.

## Kernel and operating system

Apply the [kernel security laws](os_design.md#kernel-security-laws) and
[service guarantees](os_contracts.md#guarantees-for-every-transition) to
each transition. Identify the authority for each effect, the owner and
charge of each resource, and the lifetime and cost bounds for each operation.
Test that refusal, cancellation, failure, revocation and recovery preserve
these guarantees. Keep content formats, codecs and protocol policy in
applications or services. Explain any new privileged dependency.
