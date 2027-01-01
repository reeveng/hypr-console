# Swipe panels on Console

Run the resident `console-overview` and `console-control-center` clients in the
Console Wayland session. Swipe up from the bottom edge for Overview or down
from the top for Control Center. In Overview, drag a window to another desktop
or to the **+** card. Drag a divider to preview a resize and release to apply it.

## Measure input to visible output

From the repository root, build both clients and run the opt-in test.

```sh
cargo build --release --locked -p console-application-overview -p console-application-control-center
cargo test --release --locked -p console-compositor-wayland-service --test the_compositor benchmark_overlay_swipes -- --ignored --nocapture
```

The test launches the release clients and Console's compositor on a private
nested display with one test app. Set `BENCH_PANEL_DIRECTORY` to a directory
containing both saved clients to compare an earlier build with the same
compositor. Set `BENCH_COMPOSITOR_BINARY` to the absolute path of a saved
`console-compositor-service` to compare complete builds. Run comparisons
under similar CPU load.

The default workload swipes again as soon as the desktop reappears. Set
`BENCH_PANEL_SETTLED=1` for a 50 ms pause before each measured swipe. The
pause is outside the timer and gives the resident client time to prepare
after a dismissal. Run both workloads to check immediate reopening and
opening from idle.

The host samples a 400 × 240 output with an 800 × 480 guest desktop. Each
panel gets a warm-up swipe. Timings begin when the host sends the input and
end when it observes the expected pixels in the output buffer. They include
client, compositor, host and scheduling costs. Physical touch sampling and
display scanout are outside the measurement.

| Measurement | Samples | What the test checks |
| --- | ---: | --- |
| Swipe to panel | 32 per panel | A panel pixel differs from the desktop and matches the warm-up frame. |
| Swipe to app preview | 32 | The app's color appears inside its Overview tile after the panel appears. |
| Drag across or within cards | 64 each | The app appears at the destination and clears the previous sampled position. |
| Pickup and release | 16 each | The first motion lifts the tile. After release the tile reappears in the rearranged layout and the compositor reports a different workspace. |

## Measure individual operations

```sh
cargo bench --locked -p console-application-overview --bench overview -- --noplot
```

Criterion uses twelve synthetic windows across four workspaces at 1024 × 640
logical and 2560 × 1600 device pixels. It measures grouping and layout,
preparing the first frame in shared memory, building and painting previews,
a full drag repaint, lifting a tile, finding its next target and building a
drop command. Use the nested test to measure actual capture and presentation.

Compare `preview_shapes` with `borrowed_preview_shapes` to isolate the cost of
copying screenshot bytes. The `cached_preview_shapes` case also reuses label
measurements. Compare `full_drag_repaint` with
`borrowed_drag_repaint` for the two complete paint paths on the same input.
The shared-memory cases include buffer preparation.

## How updates work

Each panel requests both the edge and an unmapped overlay at startup and
after dismissal. Only the edge gets a buffer. The overlay declines keyboard
focus and tracks its own size and scale. On a matching swipe, the first
frame commit also retires the edge. A pending configure still has to finish.
A different role request or a closed standby layer triggers a fresh handshake.
Each panel keeps one reusable opening frame keyed by content and size.

While the edge is active in Console, Overview listens for compositor changes.
A worker fetches the window list on notification. A new notification replaces
the previous reply channel. On swipe, Overview checks the subscription again
and uses a completed reply only if it is still current. A pending read,
missing subscription or invalidated result takes the normal query path.
Screenshot capture starts only after opening.

Overview shows labels first. A worker captures window previews on its own
Wayland connection and paints a complete frame. The refresh state machine
allows one capture in progress and coalesces repeated requests. The client
discards outdated layouts and keeps late completions from covering a gesture.

The painter borrows screenshots, drawing each one between the shapes below
and above it. For opaque, packed previews that fit the surface, it rounds the
edges to device pixels and uses the existing bilinear scaler. It reuses one
scratch image across the frame. Transparent, clipped and padded pictures use
the general picture renderer so they preserve blending and clipping.

The UI and preview worker each keep the last 64 label measurements, keyed
by text, style and available width. Labels longer than 256 bytes bypass the
cache. The threads share no cache lock.

During a drag, a child surface carries the tile or resize guide. Moving an
unchanged tile needs only a position request and parent commit. Console
keeps the existing desktop layout for an already mapped panel with the same
layer settings. Mapping, unmapping or changing the settings still schedules
a layout pass. When the target changes, the parent restores the pixels under
the old highlight and paints the new one in the same commit as the move.
On release the child stays visible until the rearranged desktop replaces it.
The next gesture
can reuse the child surface. A clipped child or a compositor without
subsurface support falls back to painting the full scene.

## First release comparison

On 2026-12-20 the private display benchmark ran six times per build, alternating
which build ran first in each pair. The table shows medians of the six runs'
p50 and p95 values, in milliseconds. Other builds were active on this machine,
including changes to shared font code between builds. Use these results as a
local comparison. Repeat on the handheld before setting a performance budget.

| Input to observed frame | Previous p50 | Updated p50 | Previous p95 | Updated p95 |
| --- | ---: | ---: | ---: | ---: |
| Swipe up to Overview | 3.80 | 1.62 | 5.67 | 2.88 |
| Swipe down to Control Center | 3.75 | 1.28 | 5.03 | 2.29 |
| Swipe up to app preview | 11.54 | 8.98 | 15.37 | 12.98 |
| First motion to pickup | 4.95 | 5.49 | 6.43 | 9.81 |
| Motion within a card | 5.92 | 0.46 | 7.76 | 0.65 |
| Motion across cards | 6.55 | 0.97 | 8.42 | 1.48 |
| Release to moved window | 6.35 | 6.39 | 7.83 | 8.25 |

Pickup regressed. It still paints the stationary scene and prepares the moving
tile. Release includes the compositor command, the new workspace layout and
a full frame. Only movement within a card stayed below 1 ms at p95.

## Follow-up comparison

The next pass borrowed preview pixels, used the opaque scaler, cached text
measurements and batched the Wayland layer replacement. The table compares
the previous pass with these changes, in milliseconds. Each batch alternated
the clients for six runs per build on the same nested compositor. Each cell
shows the previous build → updated build, using the median of the runs.

| Input to observed frame | Batch 1 p50 | Batch 2 p50 | Final p50 | Final p95 |
| --- | ---: | ---: | ---: | ---: |
| Swipe up to Overview | 5.06 → 3.91 | 5.77 → 4.67 | 3.76 → 3.67 | 7.94 → 10.60 |
| Swipe down to Control Center | 3.78 → 2.51 | 2.22 → 2.53 | 1.99 → 1.87 | 6.20 → 5.86 |
| Swipe up to app preview | 30.03 → 17.65 | 27.46 → 19.20 | 21.59 → 16.81 | 33.32 → 33.22 |
| First motion to pickup | 9.37 → 3.05 | 11.37 → 4.75 | 8.02 → 3.10 | 15.71 → 12.44 |
| Motion within a card | 0.62 → 0.54 | 0.71 → 0.78 | 0.64 → 0.66 | 2.10 → 3.04 |
| Motion across cards | 1.31 → 1.24 | 1.45 → 1.38 | 1.29 → 1.26 | 3.44 → 5.02 |
| Release to moved window | 11.97 → 4.47 | 12.84 → 9.04 | 10.84 → 6.39 | 16.81 → 13.83 |

Concurrent builds put the machine under heavy load and shared font code
changed between builds. Batch 1 also overlapped Criterion. The final batch
used clients rebuilt after a change to the scratch size check. The updated
Overview's per-run opening medians ranged from 2.59 to 54.14 ms in batch 1
and from 2.49 to 4.10 ms in the final batch. Pickup and release improved in
all three batches. Steady drag p95 increased in all three. The timings are
too noisy to establish a swipe improvement or predict handheld latency.

In the same Criterion executable, preparing twelve preview shapes took
3.50 ms with owned screenshots, 747 µs with borrowed pixels and 41 µs with
warm label measurements. The full drag repaint went from 70.48 to 21.41 ms.
This repaint covers the fallback path. Normal motion repositions a child
surface and only repaints highlights when the target changes.

## Preconfigured layers and background workspace reads

On 2026-12-20 two batches compared the previous release binaries with the
updated panels and compositor. The test alternated complete builds for 12
runs per build and workload. Each entry gives the median of the runs'
percentiles in milliseconds, previous → updated. The idle pause applies to
swipes only. Both drag sequences run continuously.

| Input to observed frame | Rapid p50 | Rapid p95 | Idle p50 | Idle p95 |
| --- | ---: | ---: | ---: | ---: |
| Swipe up to Overview | 3.64 → 2.70 | 6.57 → 5.73 | 3.35 → 9.04 | 9.22 → 18.58 |
| Swipe down to Control Center | 1.72 → 1.78 | 4.98 → 4.40 | 2.17 → 1.90 | 6.17 → 5.31 |
| Swipe up to app preview | 12.41 → 10.21 | 22.17 → 17.34 | 10.86 → 35.03 | 17.32 → 62.14 |
| First motion to pickup | 2.62 → 2.67 | 11.72 → 7.30 | 2.72 → 2.61 | 7.04 → 24.31 |
| Motion within a card | 0.63 → 0.56 | 0.92 → 0.93 | 0.62 → 0.63 | 1.81 → 2.24 |
| Motion across cards | 1.26 → 1.23 | 4.57 → 2.22 | 1.34 → 3.31 | 3.13 → 6.31 |
| Release to moved window | 3.74 → 3.65 | 6.34 → 6.12 | 3.80 → 4.91 | 7.44 → 10.81 |

Concurrent builds and changes in shared rendering code limit attribution.
Idle Overview regressed in the aggregate, even though its p50 improved in
8 of the 12 matched pairs. Per-run idle p50 ranged from 1.56 to 35.09 ms
before and 1.32 to 28.56 ms after. Only within-card motion had a median
below 1 ms in both workloads. The opening target remains unmet.

The protocol regression test checks that the standby panel is hidden and
unfocused, verifies its dimensions are ready before the configure wait,
exercises a mismatched keyboard request and checks that repainting does
not send a workspace change.

```sh
cargo test --locked -p console-compositor-wayland-service --test the_compositor standby_overlay
```
