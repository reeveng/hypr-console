# Effect contracts for Console services

The [Console service guarantees](../../os_contracts.md#guarantees-for-every-transition)
govern authority, ownership, resource charges and recovery. Each row describes
an observable contract and links to the Rust tests that exercise it.

## Acquiring and releasing services

| Capability | Console contract | Evidence |
| --- | --- | --- |
| Platform | A provider supplies only the roles requested by a program. A configured key can be absent, and a key outside the grant is denied. A directory rejects invalid child components before dispatch. The provider checks authority again when using the resolved handle. | [Role selection and refusal](../../crates/console-core-effect-hosted/tests/the_platform.rs) |
| FileSystem | Invalid names fail before dispatch. The provider checks the grant and document version at use. A failed operation preserves its exact provider error and a portable category. An oversized input retains the requested limit. A decoding failure retains the invalid byte position. | [File operations and sources](../../crates/console-core-effect-hosted/tests/the_filesystem_errors.rs), [kernel refusals](../../crates/console-program-contract/tests/the_service_requirements.rs) |
| Path and Terminal | Validate the entire route before the first lookup. Each child lookup uses the preceding handle. A terminal distinguishes an empty line, cancellation and end of input. An empty input buffer consumes nothing. | [Terminal and path contracts](../../crates/console-core-effect/tests/the_terminal_and_path.rs) |
| PlatformLogger | Format one complete escaped record into a bounded buffer. Filtering, formatting failure and overflow skip the append. Only a new revision of the same file advances the cursor. An uncertain append requires reconciliation by the owner. | [File logger tests](../../crates/console-core-effect/tests/the_file_logger.rs) |
| Layer memoization | Effect shares layers by default within a graph. Console shares an acquisition explicitly through `layer_memoization::graph`. Dependent branches use one instance. A second root runs the constructor again. An externally supplied value retains the lifetime of its owner. | [Two roots and two branches](../../crates/console-core-effect-hosted/tests/the_platform.rs) |
| Scope | Registration creates a release obligation only after acquisition succeeds. Interrupt and drain children before releasing their providers. Release in reverse registration order. Preserve a body failure and a subsequent release failure in order. | [Interrupt during acquisition, use and release](../../crates/console-core-effect-hosted/tests/the_async_runtime.rs) |

## Time and recovery

| Capability | Console contract | Evidence |
| --- | --- | --- |
| Actor termination | Validate initial, restored and proposed state before publishing effects or saving it. A fatal decision stops the worker without a restart. The triggering sender and joining owner receive the reason. Queued requests close once. Handler panics share one restart budget for the lifetime of the mailbox. | [Actor exits, buffered replies and snapshots](../../crates/console-core-concurrency-actors/tests/the_actors.rs) |
| Program termination | A stop effect ends dispatch immediately. The owner receives the exit and any cleanup failure. | [Simulation](../../crates/console-program-runtime/tests/the_simulation.rs) |
| Using schedules | With a budget of zero recurrences, `repeat` and `retry` can run once. `schedule` returns `None` without starting. For a positive delay, cancellation during the first wait leaves the operation unstarted. | [Virtual time and zero recurrences](../../crates/console-core-effect-hosted/tests/the_schedule_policies.rs) |
| Combining schedules | Spacing starts after completion. A fixed period subtracts the last attempt's runtime and allows an immediate turn after an overrun. Missed intervals create no backlog. Union chooses the earlier remaining gap, intersection requires both and chooses the later gap, and a second stage starts with a fresh time origin. | [Policy cursors and count limits](../../crates/console-core-effect-hosted/tests/the_schedule_policies.rs) |
| Retrying | Close the attempt scope before retry. Only a selected plain typed failure may start another attempt. Recheck the grant and remaining budget at dispatch. A defect, interruption or combined failure ends the run. A retry limit bounds attempts. Providers must separately bound each attempt and cleanup. | [Retries and cancellation](../../crates/console-core-effect-hosted/tests/the_test_driver.rs), [restart policy](../../crates/console-core-effect-hosted/tests/the_supervisor.rs) |
| Workflow | A timer disappears when its driver stops. A recoverable operation has a stable identity tied to immutable input. Commit intent before dispatch. Reload after a conflict, and check the receipt for the same operation and stage before repeating a mutation. A late reply cannot settle a replacement. | [Interrupted acknowledgements, stale writers and withdrawal](../../crates/console-core-effect/tests/the_workflow_recovery.rs) |

## Streaming and diagnostics

| Capability | Console contract | Evidence |
| --- | --- | --- |
| Stream pulls | Console pulls one item per step. A zero budget consumes nothing. `Pending` yields to the caller. A full queue returns the rejected row. Successful completion drains accepted rows. Failure drains them and reports the error once. Cancellation discards remaining rows and any pending failure. | [Bounded reads](../../crates/console-core-effect/tests/the_pipeline.rs), [incremental results](../../crates/console-core-effect/tests/the_reactive_stream.rs) |
| Logging and tracing | Child effects inherit branch annotations, filtering and span ancestry. A sibling retains its own context. The destination threshold remains in force. Use public labels and opaque secrets. A measurement and log from the same span carry its identifier. | [Scoped diagnostics](../../crates/console-core-effect-hosted/tests/the_platform.rs), [nested spans](../../crates/console-core-effect-hosted/tests/the_test_driver.rs) |

## Example acceptance trace for incremental search

1. Grant a search session two row slots. Start generation 1 and accept rows A and B. An offer of C returns C to the producer.
2. Pump one item. The view receives A. The producer may now retry C. A frame budget controls how much work the view performs.
3. Replace the query with generation 2. Retire queued generation 1 rows. The view owner clears any already displayed rows belonging to the previous query.
4. A late generation 1 row, failure or cancellation leaves generation 2 untouched. The driver stops or drains the old worker and releases its resources.
5. On grant revocation the provider refuses further delivery. The owner cancels the current stream and clears any displayed data that the user may no longer access.

Generation checks prevent stale delivery. They cannot authenticate a producer,
cancel an operating-system task or erase rows already rendered by a client.
Those obligations belong to the host and the view owner.

## Versioned ConsoleOS volumes

The [native provider](../../crates/console-operating-system-consoleos-files/src/versioned.rs)
runs the [filesystem effects](../../crates/console-core-effect-filesystem/src/lib.rs)
against an exclusive block grant. Use `versioned::provision::format` to reserve
a namespace and format a fresh, zeroed grant. Use `versioned::layer` with
`Mount::Recover` and the recorded namespace on restart. A failed mount never
automatically formats the device. Only use `Mount::Initialize` when an external
allocator has already reserved a unique namespace.

### Identity and authority

The installation owner assigns a unique nonzero 64-bit prefix and two exclusive
sectors to the [namespace issuer](../../crates/console-operating-system-consoleos-files/src/versioned/provision.rs).
Initialize once, then recover with the same prefix. The issuer confirms a
monotonic reservation before touching the destination. A failed format spends
that reservation. After an uncertain format, recover the issuer and examine
`last_reserved` before allocating again. Retire the prefix if the counter is
lost or rolled back. Independent writers must never share a prefix and counter.

The prefix and reservation form a 128-bit namespace. Index every item by the complete
`File { namespace, identity }` pair. Within a volume the root, directories and
files share one increasing 128-bit counter. The journal stores each issued
identity. Replay checks the sequence and retains deleted IDs. Copies receive
new IDs even when the version store can share their bytes.

The service binds an authenticated user and live permits to a client for one
synchronous turn. The trusted dispatcher owns this table and retires handles
before reuse. Programs can receive a client without access to the underlying
volume or the ability to issue permits. The [supervised service](../../crates/console-operating-system-consoleos/src/filesystem.rs)
uses the kernel's existing direct route. A request reserves one credit, checks
the process and channel pair, runs the provider and claims its reply. Typed
arguments stay inside the dispatcher for this synchronous call. The supervisor
owns endpoint teardown. The client exposes read bytes and child names only
after a matching reply. Reads return up to 4096 bytes per call.

| Permit | Operations |
| --- | --- |
| Read | Open a file and read retained revisions. Look up or enumerate live children of a directory. Each child needs its own grant to open. |
| Edit | Read, save, query a save receipt or append. On a directory, create a child or accept a moved or duplicated item. |
| Transfer | Read, rename, move or remove the granted item. Moving also requires edit access to the destination directory. |

Directory membership is live. Names are unique among siblings and have a
255-byte UTF-8 limit. Moving a folder changes its parent and final component.
Each descendant still names the same parent ID. Listing resumes after the last
returned ID. An earlier ID moved into that directory during enumeration will
be visible on the next scan. See [identity, listing and logger tests](../../crates/console-operating-system-consoleos-files/tests/the_item_identities.rs).

### Change notifications

Run `filesystem::subscribe` with a read grant to start at the item's current
position. Each `filesystem::poll` rechecks the user and grant and returns at
most one [confirmed change](../../crates/console-operating-system-consoleos-files/src/versioned/watch.rs).
Advance the cursor after handling a change. Reusing the previous cursor replays
it, including after recovery. A directory notice requests a rescan and reveals
no child names. A removal ends the feed after the final notice. Dropping the
cursor ends the subscription without leaving a queue on the service.

### Migrating a boot directory

1. Freeze the seat's confirmed directory and retain its original two sectors.
   Acquire a separate, empty block grant for that user's volume. Keep the
   destination private throughout the import.
2. Run [`migration::install`](../../crates/console-operating-system-consoleos/src/filesystem/migration.rs)
   with the namespace issuer. Each folder and file commits separately. On
   interruption, run `migration::resume` against the same grant, namespace and
   frozen source. The [importer](../../crates/console-operating-system-consoleos-files/src/versioned/import.rs)
   reuses matching entries, refuses conflicting types or bytes and never
   overwrites the original.
3. Persist the mount choice and publish it only on success. Use the returned
   identities to issue grants. After the switch, recover the volume normally.
   Running the import again could restore files the user deliberately deleted.
4. The boot file manager's `directory::read` and `directory::stage` effects
   also run on [`client.folders(home, work)`](../../crates/console-operating-system-consoleos/src/filesystem/folders.rs).
   Supply read grants for both folders and each child. Refresh grants after
   creation. The view validates the complete four-file snapshot before one
   journal change. It refuses entries outside the compact format. Moves retain
   identity and copies get new IDs. See the [service and migration tests](../../crates/console-operating-system-consoleos/tests/the_filesystem.rs).

The installed firmware uses the [boot mount](../../crates/console-operating-system-consoleos/src/filesystem/boot.rs)
for each seat. The installer reserves two fixed namespace numbers under a
fresh prefix. The selector goes from empty to preparing to active. Preparing
permits resuming the frozen import. Active permits only journal recovery.
A missing selector beside nonempty storage stops the mount. See the
[interrupted boot tests](../../crates/console-operating-system-consoleos/tests/the_boot_volume.rs).

The trusted seat supervisor runs the same commands through `folders::local`.
It derives fresh grants for each turn. The [staged writer](../../crates/console-operating-system-consoleos-files/src/versioned/staged.rs)
keeps the candidate private while the existing device queue verifies up to
three sectors. The issuing seat owns the accepted edit through completion,
including after logout. An uncertain write blocks that home until remount.
Program settings and approved document reads and writes also run as deferred
effects. A one-use approval is consumed when the request runs.

### Publication and recovery

The [editor interpreter](../../crates/console-operating-system-consoleos-files/src/versioned/editor.rs)
binds the [save machine](../../crates/console-program-contract/src/save.rs) to
the selected bytes, base and operation. The journal commits the replacement
and its receipt in one record. An uncertain device commit seals the volume
until reopened. Losing a service reply requires a receipt lookup through a
live connection. Resolve the original operation before deciding
whether to retry. Repeating an identical save returns its existing receipt.
Reusing the operation with a different edit fails. An append has a version
check but no save receipt. Reopen and reconcile an uncertain log entry before
writing again. See [crash and revocation tests](../../crates/console-operating-system-consoleos-files/tests/the_volume_recovery.rs).

The current local volume holds 2 to 8192 sectors of 512 bytes, up to 1 MiB
per file revision and 64 permits per client. Each mutation appends a commit
sector and payload sectors. File writes and appends record the complete new
contents. Old revisions and retired IDs consume space for the life of the
volume. A full volume refuses the next change before writing. The owner
reserves memory for the index, histories and working buffers and sets transfer
deadlines. The device must honor flush ordering and retain committed sectors.
Checksums detect damage. They cannot detect rollback to a complete earlier image.

## Next steps for OS providers

Plan journal reclamation before increasing the boot folder limits. Preserve
retired IDs, subscription positions and unresolved save receipts when
reclaiming space. For shared files, record
the sync obligation alongside the local commit and verify the
[replication guarantees](../../os_contracts.md#identity-saving-and-synchronization).
Exercise the same editor machine with the Linux and simulation providers.

| Boundary | Integration to verify |
| --- | --- |
| Paths and terminal | Supply directory handles and bounded terminal I/O through the [platform roles](../../crates/console-core-effect-platform/src/lib.rs). Revoke access between lookups. Deliver a partial line, cancellation and end of input without treating a prefix as a complete answer. |
| Program lifetime | Supply only requested services to the [program loop](../../crates/console-program-runtime/src/lib.rs). Stop a program with a timer and a reply outstanding. Check that late replies cannot settle a new invocation and that every reservation has an owner until released. |
| Multi-effect delivery | Run [committed actions](../../crates/console-core-effect/tests/the_pipeline.rs) in order under a pull limit. Recheck authority before dispatch. Preserve a refused action in the sink error or settle it explicitly. An empty queue can receive later work. |
| Restartable jobs | Back [workflow steps](../../crates/console-core-effect-workflow/src/lib.rs) with durable conditional replacement. Replay after lost acknowledgements and reconcile stage receipts. The [in-memory job receipt](../../crates/console-operating-system-consoleos-background-job/src/lib.rs) covers one queue lifetime. |

## Verifying a new provider

Record which authority issues each request, when the provider checks it, what
is reserved, who releases it, and the maximum work before yielding. Test the
visible outcome and outstanding obligations on refusal, cancellation, timeout,
revocation and restart. Include failure of cleanup itself. For remote calls,
exercise [denial before connect, cancellation after connect and stale
replies](../../crates/console-core-effect/tests/the_service_boundary.rs).

Run `cargo test --locked -p console-core-effect-hosted` for the hosted facade and
`cargo test --locked -p console-core-effect` for the
portable subset. Use a provider-specific integration test for durable writes,
deadline enforcement inside a blocking transport and actual grant revocation.
The in-memory provider can simulate retained state across driver restarts.
Only the production provider can establish crash durability.
