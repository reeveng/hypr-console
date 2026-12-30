# ConsoleOS firmware session

Start at [the session’s implementation of Desktop](src/generation.rs) to find
the hardware and process adapters. Start at [dispatch](src/generation/routing.rs)
to see who gets an input. Creating the dispatch effect does no work. Running it
with a desktop gives each stage a chance to finish the turn.

## What must be ready before a task can run?

[Table installation](src/exceptions/tables.rs) asks the boot processor for
the first interrupt stub and builds all 256 gates. The emergency stack,
task state, segment table and gates stay together for the lifetime of the
processor. The installer links them at their final addresses. Only a
completed pair of table pointers can reach the [privileged instructions](src/exceptions.rs).
[Processor tests](tests/the_exception_tables.rs) record activation and
check that an overflowing handler address stops installation beforehand.

## Who gets a key or a tap?

[Device polling](src/input.rs) offers a tablet tap first. If that exits the
session, the keyboard stays untouched. Otherwise the keyboard connection
supplies the next report or an idle turn. The installed public session can
replace one idle turn with one [viewer input edge](src/generation/monitor/viewer.rs).
Both ends must agree on [the queue version](../console-program-contract/src/services/desktop/viewer_input.rs).
Each end computes slot addresses from its own cursor. The consumer checks
the commit word before and after the payload and clears the slot before
reuse. A key release precedes the next queued event. Account images decline
this transport even after sign-in. Each turn follows the same route.

| Order | Decision | Why this stage can stop the turn |
| --- | --- | --- |
| 1 | [Display](src/generation/monitor.rs) polls the connection | Later stages need the current display. Polling leaves the input available. |
| 2 | [Seat](src/generation/access.rs) checks [power](src/generation/power/idle.rs) and [held keys](src/generation/access/keyboard.rs) | Input during suspend and the chord that locked the seat must stay out of the next login. |
| 3 | [Playback](src/generation/audio/playback.rs) handles the calibration window | The window owns input until dismissal. Muted audio still plays a silent loop and blocks idle sleep. |
| 4 | [Panels](src/generation/panels/routing.rs) route the contact to the launcher or a modal control | A drag and its release must reach the same control. |
| 5 | [Worker](src/background/policy.rs) schedules pending work on unclaimed idle turns | Keys and taps skip this stage. A worker fault ends dispatch. |
| 6 | [Browser](src/userspace/document/machine.rs) or [session](src/generation/shortcuts.rs) receives the unclaimed input | The browser applies the previous completion first. R and L type letters in a focused field and request renderer restarts on the page. |

The two-core Q35 guest [starts CPU 1](src/background/startup.rs) with a
private stack, trap tables and task mappings. CPU 0 requests work and
reports progress. CPU 1 runs slices and reaps the child on cancellation.
Only transitions hold the shared lock. The [scheduler tests](tests/the_background_processor.rs)
check handoff, draining and delayed startup. If startup expires before
CPU 1 reports ready, local execution owns the worker for the session.
A late processor halts without starting another worker. Local work gets
a short [APIC timer](src/timer.rs) slice on idle turns.
The count has no fixed duration across machines.

[Router tests](tests/the_session_router.rs) record each service visit.
[Browser tests](tests/the_browser_preview.rs) exercise key handling between
rendering and presentation. [Session boundary tests](tests/the_session_boundary.rs)
also check the reverse path out of a session. [Logout](src/generation/access/logout.rs)
covers the screen, stops all three program owners, resets the clients, releases
the seat and scrubs the browser. Only then may the next login prompt appear.

The shared display publishes its changed pixel span before flushing
[ordinary serial messages](src/input/diagnostics.rs). Overflow falls back to
direct output in order. Faults and trusted prompts keep their direct path.
Covering a session increments the seat epoch while the frame is marked
busy. The runner can then clear the previous snapshot before the new screen
is ready, even if cleanup stalls.

## A save can outlive editor focus

1. [Saving](src/generation/workspace/saving.rs) gives the document machine the
   reviewed revision. Approval keeps it in `Approved` while the session
   switches to Reader and publishes the frame. Finishing the turn issues
   one submission through `Documents`. A pending submission holds the
   matching attempt in `Writing` while input continues.
2. [The draft protocol](src/userspace/scheduled/desktop/draft.rs) checks
   both the editor's offer and the storage process's staged revision against
   that review. The [publication machine](src/virtio_block/recovery/publication.rs)
   advances through write, flush and verified readback. The session polls
   once per turn after input and presentation. A failure also releases
   the storage process. [Queue tests](tests/the_recovery_queue.rs) cover
   delayed completion, timeout, overlap and readback mismatch.
3. While the reader owns focus, `Waiting` keeps the reply with the pending
   attempt. Resuming the editor delivers that reply without repeating the write.
4. If replacement fails, the original reply is still available. If replacement
   succeeds, the restarted machine must ignore the old reply and require a new
   review, even when reopening the document fails.

[The draft tests](tests/the_draft_session.rs) inject substitutions, failed
writes, failed replacements and failed reopens. They check both the visible
result and the sequence of calls.

## Who can resume a process?

[A foreground step](src/userspace/scheduled/foreground.rs) restores one
task with the execution controls supplied by its caller. A timer tick or
spurious interrupt leaves the task pending. A system call or invalid opcode
returns control to the owner. Each owner limits the number of steps it runs.

| Owner | When it acts | What the next turn can do |
| --- | --- | --- |
| [Terminal](src/userspace/scheduled/terminal/lifecycle.rs) | A child parks on input or a full pipe. | Only an input wait carries a token for resuming. Cancellation joins the child, draining a full pipe first. Logout cancels either wait. |
| [Editor worker](src/userspace/scheduled/terminal.rs) | The editor has a pending write. | The worker can run without file, input or display grants. When the wait ends, the session stops it. |
| [Probe](src/generation/packages.rs) | Launch copies the installed image into a private page. | An update affects the next launch. Removal requires closing the live process. The [installer](src/userspace/scheduled/probe/installation.rs) confirms each change by reading the same file back. |

[Terminal tests](tests/the_terminal_child.rs) cover all twelve command and
wait combinations. [Package tests](tests/the_installed_program.rs) check
all nine slot and command combinations, including which ones can write.

The [scheduler smoke test](src/userspace/scheduled/progress.rs) measures
preemption separately. Only an interrupt during the server stall with the
original client waiting can arm the counter. Three matching worker turns
complete the check. [Progress tests](tests/the_worker_progress.rs) verify
that unrelated requests cannot advance it and a fourth turn invalidates it.

## A device can disappear between turns

| Owner | What survives interruption | Verification |
| --- | --- | --- |
| [Keyboard](src/input/connection.rs) | Retirement precedes reconnection. The input adapter releases held keys before the replacement supplies its first report. | [Controller calls](tests/the_input_connection.rs) |
| [USB volume](src/xhci/volume/mount.rs) | Reopening the same attachment keeps its partial copy. Disconnect or logout discards it. A failed controller operation retires the port. | [Attachment and transfer cases](tests/the_volume_transfer.rs) |
| [Archive transfer](src/transfer.rs) | The second read consumes the saved prefix. A failed read leaves the next attempt at the first part. | [Chunk order and retry](tests/the_volume_transfer.rs) |
| [Network rings](../console-kernel-paravirtual-devices/src/network.rs) | Receive and transmit each own one buffer. The [watchdog](../console-kernel-paravirtual-devices/src/network/watchdog.rs) tracks the outstanding transmit index across wakeups. | [Ownership and deadlines](../console-kernel-paravirtual-devices/tests/the_network_rings.rs) |
| [Recovery queue](../console-kernel-paravirtual-devices/src/block/recovery.rs) | A successful completion releases the buffer. A valid status-only rejection releases it without a payload. A timeout or ambiguous completion retires it permanently. | [Late replies](../console-kernel-paravirtual-devices/tests/the_recovery_chain.rs) and [driver calls](tests/the_recovery_queue.rs) |

## Checking changes

Run the portable policies and their injected services on the host. Check the
firmware adapters separately because the host binary excludes UEFI code.

```sh
package=console-operating-system-unified-extensible-firmware-interface
cargo test --locked -p console-kernel-paravirtual-devices
cargo test --locked --all-features -p "$package"
cargo check --locked --all-features --target x86_64-unknown-uefi -p "$package"
just explicit-gate --package "$package" --package console-kernel
```

For changes to interrupt handling, run `just kernel-entry-audit`.
For changes to process ownership, also run `just kernel-task-scheduling` and
`just kernel-session`. See [reviewing a decision](../../tools/explicit-rust/README.md#reviewing-a-decision)
for how to choose independent test cases.
