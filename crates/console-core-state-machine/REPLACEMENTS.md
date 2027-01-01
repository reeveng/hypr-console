# Shared decisions in their callers

The original candidates below now use shared transitions. Follow the links
to see where each parent supplies data, schedules effects and handles results.
The [crate guide](README.md) covers the other machines and composition tests.

## Remembering the last observation

[`Distinct`](../console-core-state-machine-distinct/src/distinct.rs) emits a local `Changed` on the first observation
and on a different key. Invalidation clears the baseline silently. The parent
can borrow the committed key to construct an effect only when it needs one.

| Caller | Shared state or transition | Parent behavior |
| --- | --- | --- |
| [Pointer hover](../console-core-pointer/src/lib.rs) · `Hover<T>` | Seed `Current(None)` and observe `Option<T>`. | An initial empty hit is silent. Leaving a target repaints once. Keep `RepaintHover` and its display service in the pointer crate. |
| [Clipboard](../console-compositor-wayland-desktop/src/clipboard.rs) · `delivery` | Invalidate on modification or focus loss. Track the focused client and keep separate source IDs for [primary recipients](../console-compositor-wayland-desktop/src/clipboard/primary.rs) and [history watchers](../console-compositor-wayland-desktop/src/clipboard/control.rs). | Repeated refreshes for one client are silent. Returning to the same client after focus loss resends the selection. |
| [Habits sampling](../console-application-habits/src/activity/sampling.rs) · `Sampling::last_fault` and [dashboard](../console-application-habits/src/dashboard/mod.rs) · `WindowSession::last_problem` | Observe the failure message and invalidate on success. | The same failure after recovery must be reported again. Keep warning, status and redraw policy local. |

Use the [observation tests](tests/machines/the_distinct.rs) for known absence and
recovery. [Panel frames](../console-panel-user-interface/src/frame_target.rs)
and [camera drawing](../console-application-camera/src/bin/console-camera.rs)
remember a **successful submission**. Advancing on observation alone would
suppress a retry after a failed paint. Preserve that acknowledgement boundary.

## Merging work before it starts

[`Batch`](../console-core-state-machine-batch/src/batch.rs) emits one `Schedule` when an empty batch receives
its first input. The owner defines how to merge subsequent values and when
to flush. A new driver reschedules a restored pending batch.

| Caller | Shared state or transition | Parent behavior |
| --- | --- | --- |
| [File invalidations](../console-operating-system-file-watching/src/batch.rs) · `InvalidationBatch` | `Batch<FileInvalidation>` uses the [contract's merge rule](../console-program-contract/src/file_changes.rs). One path survives until a different path or a rescan arrives. | A rescan absorbs later changes. Flush at the [Linux reader's](../console-operating-system-linux-file-watching/src/lib.rs) existing drain boundary, once per scope. |
| [Compositor damage](../console-compositor-wayland-desktop/src/desktop.rs) · `SceneChange` and [cursor damage](../console-compositor-wayland-desktop/src/desktop/cursor.rs) | Use an empty batch for current and merge pending damage by maximum severity. | Pixel damage cannot downgrade a visibility check. [Checking visibility](../console-compositor-wayland-desktop/src/desktop/output.rs) leaves pixel damage pending until `begin_paint` flushes it. |
| [Servo frames](../console-browser-renderer-servo/src/main.rs) · `Updates` | Accumulate `()` on each frame-ready callback. Flush when `publish_picture` can send. | Keep publication availability separate. A pending frame survives waiting for release. |
| [Chromium frames](../console-browser-renderer-chromium/src/chromium.rs) · `Delivery` | Store only the newest encoded frame while the previous buffer is in use. | Hiding or navigating discards the batch. Only a release from the parent frees the displayed buffer. |

The [batch tests](tests/machines/the_batch.rs) demonstrate path merging with an owned
value. For changes arriving **during** an ordered read, use
[`Refresh`](../console-core-state-machine-refresh/src/refresh.rs) to track the follow-up and publication policy.

## Ignoring submissions while busy

[`SingleFlight`](../console-core-state-machine-single-flight/src/single_flight.rs) and [`Latest`](../console-core-state-machine-latest/src/latest.rs) accept
the same requests and emit the same effects. Submit A, submit B, complete A.
`SingleFlight` delivers A and goes idle. `Latest` starts B and suppresses A.
Both require fresh IDs for as long as old replies can arrive.

| Caller | Shared state or transition | Parent behavior |
| --- | --- | --- |
| [Wallpaper weather](../console-wallpaper/src/keeping/forecast.rs) · `Forecast::fetch`, `Forecast::replied` | Reserve the whole `Task` before building the command. Only a matching completion triggers parsing. Stopping revokes the slot. | `Forecast` counts accepted attempts and owns retry timing. The [controller](../console-wallpaper/src/keeping.rs) retains the last good weather and drops the session on shutdown. |
| [Music management](../console-application-music/src/management.rs) · `Management::update`, `Status::finished` | Project each pending UI status into a running slot. Scan, cover and save run independently. Selection and song confirmation share the save slot. | Keep the finished status for the UI, the first-open rule and redraws. Searches are keyed by file and can run independently. |

The [worker tests](tests/machines/the_single_flight.rs) cover failure, restart,
shutdown and stale replies. With the full request protocol, send
`Rejected(id)` if submission fails before the worker takes the job. A worker
error is a matching `Completed` carrying an error. A caller that must execute
every request needs an ordered queue.

## Waiting for two independent answers

[Xwayland startup](../console-compositor-xwayland/src/startup.rs)
uses [`Join<(), u16, ()>`](../console-core-state-machine-join/src/join.rs) for the display number and manager
readiness. The [driver](../console-compositor-xwayland/src/lib.rs)
creates a dedicated pipe and channel for each launch, so the join can use a
unit ID. The first number wins. Once it arrives, only the manager needs
polling. Timeout drops the pending join. An unexpected client can still
invalidate a ready result before the driver returns it.

Use [`portable::Effect::zip`](../console-core-state-machine-contract/src/portable.rs) when the second effect should
start only after the first succeeds. A join expects independently dispatched
work and performs no scheduling itself.
