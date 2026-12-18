# Console vs Hyprland with more surfaces and windows

16 December 2026 · [Criterion estimates, intervals and CPU](compositor-shared-work.csv) · [Companion measurements](compositor-shared-work-companion.csv) · [Previous comparison](compositor-criterion.md)

**Seven workloads took less client time and server CPU than the previous
Console build in all three rounds.** These were the one- and 16-commit
batches, all three batches with 96 idle surfaces, and both tiled update
cases. Across all 15 cases, 12 latency medians and 11 CPU medians improved.

Console led Hyprland in 10 of 15 median client timings. Only the three
capture cases cleared 3×, each in all three rounds. The two 128-commit
cases used about a third of Hyprland's server CPU, but the client waited
longer than a third of Hyprland's time. A client round trip also includes
the client work, transport and scheduling.

## Client latency

All times are microseconds per operation. The two ratios divide the indicated
build's median by the updated Console median. A value above 1 favors Console.
The last two columns count rounds in which Console beat the previous build
and rounds in which Console reached 3× against Hyprland.

| Case | Previous | Console | Hyprland | vs previous | vs Hyprland | Wins vs previous | 3× vs Hyprland |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Sync only | 16.91 | 16.74 | 12.72 | 1.01× | 0.76× | 2 | 0 |
| 1 commit | 22.90 | 19.42 | 18.82 | 1.18× | 0.97× | 3 | 0 |
| 16 commits | 55.17 | 49.43 | 85.73 | 1.12× | 1.73× | 3 | 0 |
| 128 commits | 282.02 | 277.35 | 602.54 | 1.02× | 2.17× | 2 | 0 |
| 1 commit, 96 idle | 21.37 | 19.11 | 18.12 | 1.12× | 0.95× | 3 | 0 |
| 16 commits, 96 idle | 55.59 | 48.42 | 87.55 | 1.15× | 1.81× | 3 | 0 |
| 128 commits, 96 idle | 299.03 | 275.14 | 605.20 | 1.09× | 2.20× | 3 | 0 |
| Sync, 16 tiles | 17.51 | 17.82 | 12.39 | 0.98× | 0.70× | 2 | 0 |
| Update newest tile | 22.54 | 19.09 | 21.67 | 1.18× | 1.13× | 3 | 0 |
| Update all 16 tiles | 58.60 | 55.09 | 115.92 | 1.06× | 2.10× | 3 | 0 |
| Pointer | 20.65 | 19.32 | 18.10 | 1.07× | 0.94× | 1 | 0 |
| Pointer after 32 commits | 69.71 | 71.28 | 178.46 | 0.98× | 2.50× | 1 | 0 |
| Scaled capture | 849.64 | 846.22 | 16,662.89 | 1.00× | 19.69× | 1 | 3 |
| Partial capture | 913.58 | 847.78 | 16,666.75 | 1.08× | 19.66× | 2 | 3 |
| Full capture | 861.70 | 903.11 | 16,669.01 | 0.95× | 18.46× | 1 | 3 |

Each batch ends with a single sync. The first four cases use a single mapped
window. The next three put 96 unmapped Wayland surfaces ahead of it. The tile
cases map 16 windows on a single connection before timing starts. Updating
all tiles means one commit to each window followed by one sync. The client
uses pairs of immutable shared-memory buffers.

The pointer timer starts after any preceding commits have been queued and
ends when the focused client receives motion. Each capture reads the entire
800 × 480 region. The scaled case uses a 64 × 64 source. The other cases
change a 64 × 64 patch in a full-size buffer, declaring either the patch or
the full buffer damaged. Hyprland took about one refresh to make the pixels
readable. Console can complete readback before the host presents a frame.
The large ratios describe capture latency only.

The slower medians against previous Console were sync with 16 tiles
(+1.8%), pointer delivery with 32 queued commits (+2.3%) and full-damage
capture (+4.8%). None was slower in all three rounds.

## Compositor CPU

The same comparison uses microseconds of process CPU per operation.
For loaded pointer delivery this includes processing the queued commits.
The observer also records main thread CPU separately in the CSV.

| Case | Previous | Console | Hyprland | vs previous | vs Hyprland | Wins vs previous | 3× vs Hyprland |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Sync only | 10.15 | 10.27 | 6.36 | 0.99× | 0.62× | 2 | 0 |
| 1 commit | 14.62 | 12.06 | 10.96 | 1.21× | 0.91× | 3 | 0 |
| 16 commits | 34.22 | 29.41 | 65.38 | 1.16× | 2.22× | 3 | 0 |
| 128 commits | 168.04 | 165.33 | 483.78 | 1.02× | 2.93× | 2 | 2 |
| 1 commit, 96 idle | 13.67 | 12.01 | 10.88 | 1.14× | 0.91× | 3 | 0 |
| 16 commits, 96 idle | 34.90 | 28.91 | 67.35 | 1.21× | 2.33× | 3 | 0 |
| 128 commits, 96 idle | 188.55 | 164.50 | 490.38 | 1.15× | 2.98× | 3 | 2 |
| Sync, 16 tiles | 10.67 | 10.80 | 6.37 | 0.99× | 0.59× | 2 | 0 |
| Update newest tile | 15.21 | 11.59 | 12.96 | 1.31× | 1.12× | 3 | 0 |
| Update all 16 tiles | 37.10 | 33.19 | 91.58 | 1.12× | 2.76× | 3 | 0 |
| Pointer | 12.69 | 11.75 | 10.01 | 1.08× | 0.85× | 3 | 0 |
| Pointer after 32 commits | 53.33 | 54.21 | 161.06 | 0.98× | 2.97× | 1 | 1 |
| Scaled capture | 789.68 | 776.37 | 2,400.00 | 1.02× | 3.09× | 1 | 2 |
| Partial capture | 854.70 | 785.39 | 2,266.67 | 1.09× | 2.89× | 2 | 1 |
| Full capture | 803.42 | 838.10 | 2,533.33 | 0.96× | 3.02× | 1 | 2 |

The strongest consistent CPU saving was updating the newest of 16 windows,
down 24% from 15.21 to 11.59 µs. A 128-commit batch behind 96 idle surfaces
fell from 188.55 to 164.50 µs. With only one window that batch used 165.33 µs.
At this sample size the extra objects no longer have a clear cost in that case.

## Companion measurements

The [companion CSV](compositor-shared-work-companion.csv) includes results
for all three rounds. Of 48 directional medians, Console led Hyprland in
34 and trailed in 14. Fifteen reached 3× and 12 did so in every round.
Against previous Console, 25 medians improved, four tied and 19 worsened.
The remaining 20 rows describe timing targets, correctness or diagnostics.
Some rows measure related aspects of a single workload.

| Metric | Previous | Console | Hyprland |
| --- | ---: | ---: | ---: |
| Fixed 60 Hz sync p50 (µs) | 81.63 | 79.58 | 270.73 |
| Fixed 60 Hz sync p99 (µs) | 154.94 | 269.49 | 417.19 |
| Fixed 60 Hz CPU (% of a core) | 6.75 | 6.25 | 3.50 |
| Pointer p99 (µs) | 40 | 57 | 45 |
| Pointer behind 32 commits p99 (µs) | 131 | 135 | 354 |
| 128-commit batch sync p99 (µs) | 744 | 573 | 1,212 |
| Workspace switch to correct pixel p50 (ms) | 2.69 | 2.51 | 16.53 |
| Idle proportional memory (KiB) | 5,965 | 6,175 | 110,600 |
| Unpaced readback (MiB/s) | 2,168 | 2,210 | 88 |
| Callback interval with capture p50 (ms) | 16.67 | 16.66 | 33.34 |
| Partial update CPU (% of a core) | 2.50 | 2.25 | 3.02 |
| Vulkan FIFO, 180 submissions, CPU (ms) | 220 | 200 | 90 |
| Vulkan mailbox, 1,800 submissions, wall time (ms) | 202.2 | 191.8 | 153.5 |

All three servers passed 100 workspace switches per round with the
expected captured color. All kept callback gaps below 1.5 refresh periods
in the ordinary paced and partial cases. With capture between frames,
Console recorded zero gaps above that threshold. Hyprland recorded 224 in
each run.

The shorter percentile runs expose tradeoffs. Unloaded pointer p99 rose
in every round against previous Console, even though its Criterion median
improved. Idle proportional memory rose in all three rounds too. On the
Vulkan path, initial proportional memory varied between roughly 14 and
20 MiB for both builds. A faster sync reply can leave work outstanding.
Fixed-rate and FIFO rendering still cost Console more CPU than Hyprland.

### Longer fixed-rate check

The first comparison measured 240 frames after 60 warmup frames per server
and round. Because p99 rose, the [second comparison](compositor-shared-work-fixed.csv)
used 600 frames after the same warmup on fresh sessions. It used the final
Console build with the input-region check. All three builds ran in the
same order rotation as before.

| Metric | Previous | Console | Hyprland |
| --- | ---: | ---: | ---: |
| Fixed 60 Hz sync p50 (µs) | 69.75 | 79.39 | 327.20 |
| Fixed 60 Hz sync p95 (µs) | 163.67 | 144.27 | 815.38 |
| Fixed 60 Hz sync p99 (µs) | 222.21 | 184.85 | 1,254.65 |
| Fixed 60 Hz CPU (% of a core) | 7.50 | 7.70 | 4.90 |

The p99 slowdown against previous Console did not repeat on the longer
medians. Console had lower p99 in two of the three longer rounds. The
direction also reversed for p50 and CPU, with one run using 10.90% of a
core. These results leave the effect on fixed-rate cost uncertain. The
gap in CPU use against Hyprland persisted in both comparisons.

## Where to look next

* **Idle request handling.** A bare sync cost 10.27 µs of server CPU in
  Console and 6.36 µs in Hyprland. Using 16 tiles left the gap in place.
  Profile the focus and hit-testing work on a turn that only handles a
  sync, then compare the same change on unloaded pointer delivery.
* **Full-frame presentation.** Partial updates took 2.25% of a core on
  Console. Full-rate rendering and Vulkan FIFO were more expensive than
  on Hyprland. Measure time spent resolving buffers, composing pixels
  and copying to the nested host separately. A quicker acknowledgement
  alone does not reduce this work.
* **Tail latency.** Keep the unloaded pointer p99 and the fixed-rate sync
  percentiles alongside averages. The pointer median alone would miss
  the increase in slow replies.

## What changed in Console

The desktop now tracks two costs separately. A routine buffer update can
require a redraw while leaving the set of surfaces on each output unchanged.
Previously, until the host presented a frame, another pass through the event
loop could rebuild that set even on a sync request. Console now consumes a
pending visibility check once, leaving the redraw pending. A later pixel
update cannot cancel an outstanding check.

Mapping, unmapping, layout changes, explicit window origins, subsurfaces,
client cursor surfaces and drag icons still take the full path. The current
source also checks visibility when an input region changes because this
can take focus away from a client cursor without moving the pointer.

Attach, damage and commit often address the same object. A one-entry cache
checks the entire Wayland object identity before reusing a surface position.
Removal can shift entries, and a protocol number alone can be reused. A
miss falls back to the original ordered search. Only subsurfaces need a
synchronization walk through parents. Leaf updates skip the child work list.

The nested event loop handles a wake from the host or the client display
alone without checking unrelated listeners. Mixed readiness, interrupts
and timeouts keep the general path. The common poll list fits on the stack.
Larger sets still work through the dynamically sized path.

Two useful architectural references are [Smithay's output membership
refresh](https://smithay.github.io/smithay/smithay/desktop/space/struct.Space.html#method.refresh)
and [Ghostty's render state](https://github.com/ghostty-org/ghostty/blob/main/src/terminal/render.zig).
Smithay connects enter and leave events to window positions. Ghostty tracks
when part of a display can be rebuilt separately. Console uses its own
pending state for output membership and pixel updates.

## Reproducing the comparison

Follow the [private host setup](compositor-comparison.md#how-to-repeat-the-measurements)
and [Criterion commands and CPU observer](../crates/console-compositor-service-wayland/README.md#comparing-with-hyprland-and-other-compositors).
The previous build is the measured Console binary from the
[earlier Criterion comparison](compositor-criterion.md). All three servers
ran the same new release client. They ran one at a time in three orders.

| Round | First | Second | Third |
| --- | --- | --- | --- |
| 1 | Console | Previous Console | Hyprland |
| 2 | Previous Console | Hyprland | Console |
| 3 | Hyprland | Console | Previous Console |

The machine used a Ryzen 7 PRO 8840U and Radeon 780M. Each round had a
fresh virtual KWin 6.8.1 host, one verified 800 × 480 output, scale 1 and
60 Hz refresh. Hyprland 0.56.2 used Dwindle with gaps, borders, animations,
blur, shadows and XWayland disabled. The main runs used Console's default
nested software path. Each server ran the following sequence.

1. `idle`, `criterion`, `criterion-surfaces`, `criterion-windows`, `criterion-pointer`, `criterion-capture`
2. `throughput`, `paced`, `partial`, `capture-throughput`, `capture`
3. The [fixed-rate and workspace checks](compositor-comparison.md#how-to-repeat-the-measurements)

Set `BENCH_CAPTURE_SIZE=800x480`, `BENCH_REFRESH_HZ=60` and
`BENCH_BATCH_SAMPLES=512`. The percentile `pointer` workload ran on fresh
sessions in the same three orders. The [Vulkan submission tests](compositor-buffer-pacing.md#how-to-repeat-the-comparison)
ran separately with the same rotation, using Console's optional Vulkan
importer. They measure time for the whole client process, including startup.
Submission count does not establish how many distinct frames reached an output.

Criterion 0.8.2 collected 30 flat samples per case after a 500 ms warmup,
targeting two seconds. Each row in the raw CSV preserves a mean and the
95% confidence interval for that run. The tables use medians of the three
means. Intervals describe variation within each run. Round counts show how
often an advantage survived a change of order. Three rounds cannot resolve
small differences reliably.

The observer recorded Linux process ticks and main thread runtime on the
Criterion collection and analysis messages. Both deltas are divided by
the sum of iterations in `sample.json`. Process CPU includes worker threads
and has 10 ms clock granularity here. Main thread runtime comes from
`/proc/PID/schedstat`. Message delivery can shift the boundaries slightly.
CPU percentages refer to one logical core. These measurements exclude the
parent compositor, external helpers and GPU execution time.

These runs do not establish native KMS performance, physical input latency,
144 Hz delivery, energy use or thermal behavior on the handheld.

### Release binaries

The main measurements precede the final check for input-region changes.
The Criterion cases leave input regions unchanged.

| Binary | SHA-256 |
| --- | --- |
| Previous Console | `1282c223392e6d8cd5ba7a1fd3cd95233964af2757049c282a5be5d42a0087ec` |
| Console | `ca11b096d67e8ec2f50af82596efde7e2c35ea08480391feca30234984bfdb05` |
| Previous Console with Vulkan | `e4ec333916ff014993639f28a04044a35856c8e91a94edf89a074556c52f0845` |
| Console with Vulkan | `6a145f1478d3a4e71368146428730a3aba8c063fe2fde797ff5ea53639f03c57` |
| Wayland client | `a5625e4c7a059de15df50ee38fe8f574dbd0c099ccba4fe1cc5015ba1bb8d503` |
| Console with input-region check (longer fixed-rate run) | `b389c2991ba8703fe635a75c25b69566787f16254c23344409e17189174c6eef` |
