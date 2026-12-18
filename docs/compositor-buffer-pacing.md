# Console vs Hyprland after deferring full buffer reads

16 December 2026 · [All three rounds and target checks](compositor-buffer-pacing.csv) · [Earlier comparison](compositor-optimization.md)

The [follow-up Criterion comparison](compositor-criterion.md) uses this
version of Console as the baseline for event-loop and software drawing changes.

**Console cleared 3× on 21 of 50 scored metrics. It missed the overall
goal.** Several metrics describe the same workload. The most consistent
wins were memory use, screen readback and time
to a correct workspace capture. Under a queue of 32 commits, median pointer
latency fell from 106 µs in the previous build to 60 µs, versus 280 µs on
Hyprland. Empty-queue delivery was much closer.

The largest change within Console was the removal of redundant Vulkan
readbacks. A long mailbox workload that previously took more than ten
seconds now finishes in under 300 ms. Its speed is comparable to Hyprland.
The largest remaining gaps are full-frame CPU use and the time to complete a
Wayland round trip without any new surface work.

## Desktop results

The table gives medians of three runs. The factor is Console divided by
Hyprland for throughput and Hyprland divided by Console for latency and
resource use. Values above 1 favor Console. **Bold** marks a median at or
above 3×. Each row compares equivalent work between servers.

| Workload | Previous Console | Console | Hyprland | Factor |
| --- | ---: | ---: | ---: | ---: |
| Idle proportional memory (MiB) | 5.9 | 5.9 | 108.2 | **18.49×** |
| Full buffer at 60 Hz, CPU (%) | 7.50 | 10.00 | 7.25 | 0.73× |
| Full buffer sync p50 (µs) | 583 | 248 | 520 | 2.10× |
| Full buffer sync p99 (µs) | 1,042 | 574 | 1,101 | 1.92× |
| Continuous scaled redraw CPU (%) | 6.01 | 7.00 | 4.52 | 0.65× |
| 64 × 64 update in full window, CPU (%) | 4.00 | 3.75 | 4.52 | 1.21× |
| Sync alone p50 (µs) | 20 | 22 | 11 | 0.50× |
| Batch of 1 (commits/s) | 31,165 | 42,641 | 25,792 | 1.65× |
| Batch of 16 (commits/s) | 190,397 | 279,877 | 82,018 | **3.41×** |
| Batch of 128 (commits/s) | 276,421 | 436,517 | 170,643 | 2.56× |
| Pointer, empty queue p50 (µs) | 25 | 22 | 28 | 1.27× |
| Pointer, empty queue p99 (µs) | 73 | 121 | 116 | 0.96× |
| Pointer after 32 commits p50 (µs) | 106 | 60 | 280 | **4.67×** |
| Pointer after 32 commits p99 (µs) | 411 | 271 | 917 | **3.38×** |
| Workspace reply p50 (µs) | 90 | 64 | 276 | **4.32×** |
| Workspace to correct captured pixel p50 (ms) | 4.35 | 3.34 | 16.45 | **4.93×** |
| Full screen readback (MiB/s) | 1,781 | 1,401 | 88 | **15.96×** |
| Commit to capture p50 (ms) | 0.73 | 0.92 | 16.64 | **18.01×** |
| Commit to capture p99 (ms) | 1.85 | 2.67 | 18.26 | **6.83×** |
| Readback with earlier client (MiB/s) | 1,776 | 1,779 | 89 | **20.03×** |
| CPU per frame with capture (ms) | 1.79 | 2.25 | 3.75 | 1.67× |

Run order mattered. With batches of 16, the three paired throughput ratios
were 1.85×, 3.41× and 1.78×. The ratio of medians clears 3× but two of the
three pairs miss it. With 128 commits, the paired ratios were 2.54×, 4.16×
and 1.31×. These short throughput tests are sensitive to scheduling.
A separate zero-commit sync took 22 µs on Console versus 11 µs on Hyprland.
That leaves little room for a 3× single-commit win through rendering
optimizations alone.

All 900 workspace switches returned the expected pixel and active workspace
on the first attempt. All 2,160 timed full-buffer syncs completed within the
16.67 ms refresh period. These figures cover three servers in three rounds.

### Check against the previous build

Full-buffer CPU rose from 7.50% to 10.00% of one core in the main comparison,
and readback fell from 1,781 to 1,401 MiB/s. I repeated both tests in
[four additional pairs](compositor-buffer-pacing-repeat.csv) with just the
Console builds, starting each build first twice. Each fresh session ran
readback followed by the fixed 60 Hz update test.

The regressions did not repeat consistently. Median full-buffer CPU was
7.87% before and 7.62% after. Readback was 879 MiB/s before and 1,676 MiB/s
after. Full-buffer sync latency improved in all four pairs, from a median
of 537 µs to 189 µs. I would count the sync improvement as repeatable and
treat the CPU and readback changes against previous Console as uncertain.
The extra pairs are excluded from the three-way comparison.

## Frame delivery

Each cell gives the median and p99 callback interval in milliseconds, then
the total number of gaps over 25 ms out of 672 intervals.

| Callback intervals | Previous Console | Console | Hyprland |
| --- | ---: | ---: | ---: |
| Scaled redraw | 16.68 / 18.05 / 0 | 16.67 / 17.88 / 0 | 16.66 / 17.41 / 0 |
| Partial damage | 16.69 / 17.42 / 0 | 16.66 / 17.73 / 0 | 16.66 / 17.70 / 0 |
| One capture per callback | 16.66 / 17.63 / 0 | 16.67 / 18.00 / 0 | 33.34 / 34.33 / 672 |

The third row waits for a screen capture between callbacks. Both Console
builds sustained the 60 Hz rhythm. Hyprland delivered a callback about every
second refresh. This is a serial screenshot workload. A PipeWire stream can
overlap work and needs its own test.

## Vulkan application

Console completed the long mailbox workload about **37.5× faster than
previous Console**. Compositor process time fell from 9.35 s to 90 ms.
Hyprland used 90 ms as well. The long-run wall times overlapped at
254–286 ms for Console and 265–306 ms for Hyprland. The 4% median edge
is too small to call a reliable lead. On the shorter run, Hyprland led.

| Workload | Previous Console | Console | Hyprland | Factor |
| --- | ---: | ---: | ---: | ---: |
| Initial proportional memory (MiB) | 13.8 | 19.4 | 108.3 | **5.58×** |
| FIFO, 180 submissions (ms) | 3,016.0 | 2,994.5 | 2,993.4 | — |
| FIFO, compositor CPU (ms) | 1,240 | 310 | 150 | 0.48× |
| Mailbox, 180 submissions (ms) | 1,172.8 | 102.4 | 94.3 | 0.92× |
| Mailbox, 1,800 submissions (ms) | 10,440.8 | 278.2 | 290.4 | 1.04× |
| Mailbox, 1,800 submissions, compositor CPU (ms) | 9,350 | 90 | 90 | 1.00× |

Mailbox lets a client replace frames before presentation. The wall time
includes application startup and shutdown. Dividing the submission count
by this duration would overstate what the monitor displayed. In FIFO mode
both applications took about three seconds for 180 submissions at 60 Hz.
Console used a quarter of the preceding build’s compositor CPU time,
but still used twice as much as Hyprland.

Vulkan PSS varied with run order. Both Console binaries ranged from
approximately 14 to 20 MiB across the three rounds. The difference in their
medians does not establish a memory regression.

## What changed

The [nested compositor](../crates/console-compositor-service-wayland/src/desktop/window.rs)
keeps the most recent full update for each mapped window until drawing or
capture needs its pixels. Replacing a pending update releases the old buffer.
Repeated use of the same buffer keeps one pending release. A partial update
first resolves its background. Mapping and size changes still take effect
immediately. The native output path keeps its existing commit and scanout
behavior.

The [Vulkan allocator](../crates/console-operating-system-linux-vulkan/src/device.rs)
prefers CPU-cached memory for downloads while retaining the permitted memory
types and visibility and coherence requirements. Where no compatible cached
type exists, the allocator uses the first compatible type as before.

I tested an earlier reply flush and dropped it. Sending replies immediately
after dispatch broke four integration tests. Sending them after focus and
configuration updates on every turn made a polling capture client wait
another 10 ms in many iterations. The final implementation keeps the earlier
flush policy. The [capture test](../crates/console-compositor-service-wayland/tests/support/desktop_shell.rs)
now waits for the Wayland completion or failure event with a timeout. The
older client remains a separate cross-check in this report.

## How to repeat the comparison

Follow the [host setup and supplemental probes](compositor-comparison.md#how-to-repeat-the-measurements)
and [release benchmark instructions](../crates/console-compositor-service-wayland/README.md#comparing-with-hyprland-and-other-compositors).
Use a private session for virtual pointer events. This run used a Ryzen 7
PRO 8840U, Radeon 780M, KWin 6.8.1 and Hyprland 0.56.2. Each child output
was checked at 800 × 480, scale 1, 60 Hz. Hyprland used Dwindle with effects,
gaps, borders and XWayland disabled. The host desktop and physical input
devices were left alone.

For each of the two suites, start a fresh virtual host per round and run the
servers individually in these orders.

1. Console, previous Console, Hyprland
2. Previous Console, Hyprland, Console
3. Hyprland, Console, previous Console

The desktop suite uses the default features and a single release client for
all servers. Set `BENCH_REFRESH_HZ=60`, `BENCH_CAPTURE_SIZE=800x480` and
`BENCH_BATCH_SAMPLES=512`. Run `idle`, `throughput`, `paced`, `partial`,
`capture-throughput`, `capture` and `pointer`. Then run the fixed 60 Hz and
workspace probes. At the end, repeat `capture-throughput` with the previous
client. It polls on a 10 ms schedule when a sync returns before capture
completion. That schedule affects the legacy rows only.

Each throughput batch ends with one sync. The final zero-length batch
measures the cost of the same client round trip with a mapped window and no
new commits. A sync acknowledges request processing. Neither sync time nor
the time to a readable pixel measures when light leaves the display.
Percentiles in the tables are medians of three per-run percentiles.
CPU percentages refer to one logical core. Process CPU in short tests has
10 ms resolution. Proportional set size (PSS) excludes the host, separate
helpers and unaccounted GPU allocations.

The GPU suite uses Console built with `--features vulkan`. This remains
optional. The [previous compatibility test](compositor-optimization.md#vulkan-application-compatibility)
explains the driver failure seen without the importer. In each session run
the following commands in order, timing the whole process and sampling
compositor user and system ticks before and after each command.

```sh
export WAYLAND_DISPLAY="${child_socket:?set the private child socket path}"
vkcube --wsi wayland --width 800 --height 480 --present_mode 2 --c 180 --suppress_popups
vkcube --wsi wayland --width 800 --height 480 --present_mode 1 --c 180 --suppress_popups
vkcube --wsi wayland --width 800 --height 480 --present_mode 1 --c 1800 --suppress_popups
```

All timed runs selected RADV PHOENIX. For a separate animation check, I ran
the updated build with an uncapped frame count and captured a 300 × 280
region over the cube five times in each mode. All five images differed in
each mode. This checks for a frozen scene and does not count displayed frames.

## Limits

These runs measure nested execution on one machine. Both the application and
the host can limit throughput. A 60 Hz display has one refresh every 16.67 ms.
Three callbacks per refresh would inflate the count without adding displayed
frames. The CSV scores higher throughput and lower latency or resource use.
Cadence, correctness, context switches and the shortest CPU measurements are
reported separately. The rows overlap, so a count of passing rows would give
some workloads more weight than others.

Native 144 Hz presentation, direct scanout with and without overlays, VRR,
physical input-to-light latency, power and end-to-end game performance remain
[separate measurements](compositor-optimization.md#what-to-measure-on-the-handheld).
The nested renderer still copies pixels through CPU memory. A native test is
needed to determine whether avoiding that copy changes game performance.

## Release binaries

The previous builds are the ones in the [preceding comparison](compositor-optimization.md).
The working tree contained other local edits. These results compare complete
binaries. SHA-256 values identify the builds used.

| Binary | SHA-256 |
| --- | --- |
| Previous default | `1d7067852f17c48581bd5a7cbfa37b0c1703750fc76fb30ef87afd353381e529` |
| Default | `9058c1f2aa0010ff0ba58efa69d1e078d3e078d265e7bcc3aaa97082dd39850d` |
| Previous Vulkan | `5310fd3fb56f6cd5909d602ed5833a997af323fd881dbb79b7749bc5e44e46c8` |
| Vulkan | `0ed72f9a69a678818e506124a6f6c1c85ab82463690659d0634a4035cca93a5c` |
| Client | `71aa40728113521327a73e7adea9c5bbdec1be45205f00cf05ad1dc33889cd07` |
| Earlier client | `fd5d8c21ea651317af6bd306c3c5cc5831201783c3d8a830babd5d1b2cadcd16` |
