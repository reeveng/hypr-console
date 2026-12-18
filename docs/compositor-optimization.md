# Console after host frame pacing

16 December 2026 · [Original comparison](compositor-comparison.md) · [Per-run results](compositor-optimization.csv)

The [next comparison](compositor-buffer-pacing.md) measures buffer coalescing
and cached Vulkan readback against this build and Hyprland.

**The updated default build met the 3× target on memory, readback and
workspace-to-capture time. Hyprland still leads on single-commit throughput,
empty-queue pointer latency and full-frame CPU.** The most important change
for everyday use is that a continuously redrawing application no longer
consumes nearly a whole CPU core in nested Console.

## Matched release results

These are medians of three runs per build. Each percentile is the median
of that percentile across runs. CPU is compositor process time as a percentage
of one logical core. PSS excludes separate GPU allocations, the parent and
desktop helpers. The target means three times the throughput or at most
one third the latency or resource use of Hyprland. Callback cadence should
track the display refresh rate.

| Workload | Original Console | Updated Console | Hyprland |
| --- | ---: | ---: | ---: |
| Idle PSS | 5.9 MiB | 6.0 MiB | 107.7 MiB |
| Main thread voluntary context switches in 3 s idle | 1 | 0 | 8 |
| Continuous redraw CPU | 93.37% | 4.50% | 2.76% |
| Continuous callback interval p50 / p99 | 0.48 / 1.01 ms | 16.67 / 17.89 ms | 16.67 / 17.23 ms |
| Small update in a full-size buffer, CPU | 84.75% | 2.50% | 2.76% |
| Small update interval p99 | 0.67 ms | 17.10 ms | 17.10 ms |
| Fixed 60 Hz full update, CPU | 7.00% | 7.25% | 3.75% |
| Fixed full update sync p50 / p99 | 1.20 / 1.77 ms | 0.44 / 0.86 ms | 0.27 / 0.47 ms |
| Commits/s, batch 1 | 2,207 | 23,623 | 39,270 |
| Commits/s, batch 16 | 29,290 | 142,014 | 153,486 |
| Commits/s, batch 128 | 108,110 | 236,114 | 172,227 |
| Virtual pointer p50 / p99, empty queue | Unavailable | 33 / 86 µs | 18 / 44 µs |
| Virtual pointer p50 / p99, behind 32 commits | Unavailable | 139 / 383 µs | 162 / 403 µs |
| Workspace control reply p50 | 61 µs | 57 µs | 165 µs |
| Workspace to correct capture p50 / p95 | 4.81 / 6.25 ms | 3.03 / 4.23 ms | 16.53 / 17.09 ms |
| Commit and full readback p50 | 1.94 ms | 0.71 ms | 20.60 ms |
| Full readback throughput | 729 MiB/s | 1,876 MiB/s | 88 MiB/s |
| Callback interval with capture p50 / p99 | 1.75 / 3.09 ms | 16.67 / 17.59 ms | 33.33 / 34.09 ms |
| CPU time per frame with capture | 1.79 ms | 1.79 ms | 3.04 ms |

With one capture between callbacks, updated Console had **0 of 672** gaps
over 25 ms. Hyprland had **672 of 672**. This serial workload includes
client capture setup and polling. It does not measure live PipeWire streaming.
Without capture both stayed below that threshold. All 300 workspace
switches per build returned the expected pixel and active workspace on
the first try. A sync confirms processing and a capture checks readable
pixels. Neither establishes when the panel displayed them.

The CPU drop during continuous redraw came from avoiding surplus frames.
At equal full-frame rates, CPU stayed near the original level and was
almost twice Hyprland's. All 720 fixed-rate syncs per build finished within
16.67 ms. Short tests varied substantially with background load. For example,
updated Console ranged from 125,241 to 220,676 commits/s at batch 16.
Treat small differences and tail rankings as provisional.

## What changed

The [nested renderer](../crates/console-compositor-service-wayland/src/presentation/nested_scene.rs)
requests a host frame callback with the buffer commit. While waiting it keeps
the latest scene and pending client callbacks. Input, control requests and
screen captures can continue. A resize or the initial lock frame can draw
immediately. When a turn first queues a redraw, the server can flush replies
after configuration and focus updates, before rasterizing the frame.

The software renderer skips obscured content behind an opaque output-sized
image and avoids clearing covered pixels. Capture privacy filtering runs
before occlusion checks. The [scaler](../crates/console-core-picture-scaling/src/composite.rs)
reuses already painted rows when enlarging opaque images and skips division
on unscaled axes. Transparent rows still blend against each destination.

Wayland clients now have primary selection for middle-click paste. Offer
delivery follows keyboard focus, with separate state from clipboard history.
The [wire test](../crates/console-compositor-service-wayland/tests/support/primary_selection.rs)
checks actual data transfer, invalid requests, replacement and teardown.
The virtual seat also gains pointer capability while virtual pointers exist.
On the original binary the pointer probe failed with “pointer is unavailable”
on the mouse-free host. The baseline has no pointer timing.

## Vulkan application compatibility

The shared-memory comparison above uses the default features. On this Radeon
machine the separate `vkcube` test exposed a compatibility problem that the
shared-memory tests missed. The client received SIGSEGV in
`libvulkan_radeon.so` on nested Console without a DMA-BUF importer. The server
remained alive. GDB reproduced the failure with the original build. The
driver stack lacked symbols, so the exact driver fault is unresolved.

The updated `--features vulkan` build reuses the existing hardware importer
in nested mode. The Wayland trace showed successful creation and release
of 800 × 480 linear buffers. Console still stages the image and composes
the nested output in software. The default build still lacks that importer.
Use the [Vulkan test command](../crates/console-compositor-service-wayland/README.md#comparing-with-hyprland-and-other-compositors)
to exercise this path. The tested release SHA-256 was
`5310fd3fb56f6cd5909d602ed5833a997af323fd881dbb79b7749bc5e44e46c8`.

On the Vulkan build and Hyprland, both FIFO and mailbox completed 180
frames. In separate continuous runs all five samples of a 300 × 280 central
region had distinct pixel hashes in each mode on each server. This checks
that the cube moved. Mailbox allows queued frames to be replaced, so client
completion time cannot establish displayed FPS.

| Vulkan workload | Console with Vulkan import | Hyprland |
| --- | ---: | ---: |
| Idle PSS before launching the client | 19.4 MiB | 107.8 MiB |
| FIFO, time for 180 frames including launch | 3.054 s | 3.000 s |
| FIFO, compositor CPU time | 1.48 s | 0.11 s |
| Mailbox, time for 180 frames including launch | 1.407 s | 0.059 s |

These are [five-pair medians](compositor-optimization-supplement.csv) on
RADV Phoenix 26.2.5. We kept one 11.96 s Hyprland FIFO outlier. The four
other runs took 2.98–3.00 s. We repeated a separate pair where Hyprland
started without a monitor. Some supplemental measurements overlapped a
background lint build. Time on the CPU comes from process ticks, with
insufficient resolution for the shortest mailbox runs.

**Vulkan import is the largest measured performance gap.** The client took
about 24 times as long to finish the mailbox workload on Console. Trace time
spent [waiting for producer completion, importing, staging and reading pixels](../crates/console-operating-system-linux-vulkan/src/lib.rs)
before optimizing. The current path takes a snapshot at commit time, so
combining nested redraws still leaves that cost. Any future deferred import
needs to retain the client buffer until reading it is complete and preserve
capture correctness. This test did not exercise KMS direct scanout.

## Handheld rotation

The [software rotation routine](../crates/console-core-pixel-buffers/src/rotation.rs)
now writes four adjacent pixels together and handles the remaining columns
individually. Three paired release runs of `benchmark_handheld_scanout_rotation`
used 96 frames per orientation on 1600 × 2560 memory buffers. Medians fell
from **24.49 to 9.62 ms** at 90° and **9.28 to 6.92 ms** at 270°.
These are Console-only timings. Full rotation alone uses almost all or
more than the 144 Hz budget. In a separate run of
`benchmark_retained_window_on_handheld`, moving a 320 × 180 window with
partial repairs took 0.15 and 0.11 ms respectively. These figures exclude
physical scanout, game rendering and display latency.

## How to reproduce

Use the [original host setup and two supplemental probes](compositor-comparison.md#how-to-repeat-the-measurements)
and the [benchmark modes](../crates/console-compositor-service-wayland/README.md#comparing-with-hyprland-and-other-compositors).
The hardware was a Ryzen 7 PRO 8840U with Radeon 780M. KWin 6.8.1 hosted
each server separately on a verified 800 × 480 virtual display at 60 Hz
and scale 1. Console used its nested software path. Hyprland 0.56.2 used
its GPU path with effects and XWayland disabled. No physical seat was taken.

The three rounds used different orders. Each had fresh child sessions.

1. Updated Console, original Console, Hyprland
2. Original Console, Hyprland, updated Console
3. Hyprland, updated Console, original Console

Use the same release test executable across all servers. Set
`BENCH_REFRESH_HZ=60`, `BENCH_CAPTURE_SIZE=800x480` and
`BENCH_BATCH_SAMPLES=512`. Run `idle`, `throughput`, `paced`, `partial`,
`capture-throughput`, `capture` and `pointer` in order. **Use a private
session for the pointer test** because it generates virtual mouse movements.
Run the fixed-rate and workspace probes last. The pointer test sends 272
motions in each condition and drops 16 warm-ups. It times sending a virtual
motion through receiving a pointer event on the same connection. The loaded
case queues 32 commits ahead of each motion. It excludes device polling,
application rendering and display latency.

The [partial workload](../crates/console-compositor-service-wayland/tests/support/interaction.rs)
alternates two 800 × 480 buffers that differ in a 64 × 64 corner.
The regular paced workload scales a 64 × 64 image across the window.
Both measure 224 callback intervals after 16 warm-up iterations. Process CPU
includes all 240 iterations. A gap means over 25 ms between callbacks.
Fixed-rate sync measures 240 full-size commits after 60 warm-ups.

The original release binary had SHA-256
`9c64ac2ef6870b4915e76dd555440279838b1248f44266981bd794a3027f60fd`.
The updated working-tree build had SHA-256
`1d7067852f17c48581bd5a7cbfa37b0c1703750fc76fb30ef87afd353381e529`.
The test client had SHA-256
`fd5d8c21ea651317af6bd306c3c5cc5831201783c3d8a830babd5d1b2cadcd16`.
The working tree also contained other local changes. These comparisons
measure the builds together and cannot isolate the speedup of each edit.

## What to measure on the handheld

| Priority | Experiment | What to record |
| --- | --- | --- |
| 1 | Same game replay on the native panel at 60 and 144 Hz, on Wayland and XWayland, with direct scanout and with composition forced by an overlay | Displayed frames, p50/p95/p99 frame times, longest stall, consecutive missed refreshes, direct scanout eligibility and transitions. At 144 Hz the refresh budget is 6.94 ms. |
| 2 | Randomized button presses while idle and under game load, repeating with VRR and a frame cap | Physical trigger to light at the same panel position, median and tails, late frames and tearing. [Marco Nett's experiment](https://marco-nett.de/blog/measuring-input-latency-on-linux-x11-vs-wayland-vrr-dxvk/) uses a sensor to detect the actual brightness change. |
| 3 | Same replay with and without a PipeWire portal stream and a moving cursor | Frame delivery to the game and stream, dropped or repeated frames, CPU, GPU time and power. [KWin's scheduling analysis](https://zamundaaa.github.io/wayland/2024/06/25/fixing-kwin-perf-on-old-hardware.html) explains why higher throughput can still add latency. |
| 4 | Warmed-up idle, video playback, hidden animation, then sustained play with the same brightness, thermal state, power limit and controls | Energy per displayed frame and battery discharge, wakeups, GPU memory, whole-session CPU and PSS. [Mist's comparison](https://github.com/wiktor-jozwiak/mist/blob/main/docs/BENCHMARKS.md) separates idle and active process-tree measurements. |
| 5 | Dock and undock a second display with mixed scale and refresh. Move windows, resize, open menus, lock, suspend and resume. | Time to first correct frame, stale pixels, focus and input loss, memory growth and recovery failures. Verify private windows remain excluded from capture. |

Use matched settings and vary the run order. Record a trace on the slower
path before changing scheduling. Repeat with each desktop's normal effects
to measure the cost that users actually experience.
