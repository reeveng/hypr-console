# Console vs Hyprland with Criterion

The [follow-up comparison](compositor-shared-work.md) adds surface and
window scaling cases and measures server CPU time per operation.

16 December 2026 · [Individual Criterion estimates and confidence intervals](compositor-criterion.csv) · [Companion measurements](compositor-criterion-companion.csv) · [Previous comparison](compositor-buffer-pacing.md)

**Console cleared 3× in three of nine Criterion cases.** Each capture case
beat that threshold in all three rounds. In the 128-commit and loaded
pointer cases, Console passed 3× in one round each. Hyprland retained a small
median lead on sync alone and pointer delivery with an empty queue.

## Public Wayland client

Times are microseconds per operation. The last two columns divide the
comparison build's time by Console's time. A factor above 1 favors Console.
The previous build is the version that already deferred full reads.

| Operation | Previous Console | Console | Hyprland | Speedup over previous | Speedup over Hyprland |
| --- | ---: | ---: | ---: | ---: | ---: |
| Sync alone | 25.74 | 16.30 | 14.98 | 1.58× | 0.92× |
| 1 commit and sync | 31.66 | 20.27 | 22.32 | 1.56× | 1.10× |
| 16 commits and sync | 61.98 | 56.82 | 113.18 | 1.09× | 1.99× |
| 128 commits and sync | 284.26 | 260.49 | 731.96 | 1.09× | 2.81× |
| Virtual pointer | 28.70 | 19.22 | 18.94 | 1.49× | 0.99× |
| Virtual pointer behind 32 commits | 84.49 | 69.14 | 192.86 | 1.22× | 2.79× |
| Scaled window and capture | 830.20 | 798.53 | 16,665.37 | 1.04× | **20.87×** |
| Partial damage and capture | 888.62 | 857.05 | 16,666.46 | 1.04× | **19.45×** |
| Full damage and capture | 971.11 | 846.88 | 16,669.10 | 1.15× | **19.68×** |

Each commit batch ends with a single sync. The pointer timer starts after
queuing any preceding commits and ends on receipt of motion on the focused
surface. The client alternates between two immutable shared-memory buffers.

Each capture reads the entire 800 × 480 region, including setup and buffer
transfer. The first uses a 64 × 64 window buffer. The other two alternate
between full-size buffers differing in a 64 × 64 patch. They declare that
patch or the whole window damaged. Hyprland's capture completion took
about one refresh in this setup. Console can satisfy capture before the
next host frame. The large gap measures time to readable pixels, and
cannot be used as a rendering FPS multiplier.

## Software drawing inside Console

These Criterion cases call `paint_window` with preallocated source and
destination buffers. They compare two Console builds. The drawing path
is shared code, so these changes also affect callers outside the nested
compositor. Each pair ran separately in the order old then new, new then
old, old then new.

| Window | Previous (µs) | Console (µs) | Speedup |
| --- | ---: | ---: | ---: |
| 800 × 480 opaque | 59.14 | 36.21 | 1.63× |
| 64 × 64 opaque enlarged to 800 × 480 | 61.83 | 46.98 | 1.32× |
| 1600 × 2560 opaque | 949.07 | 886.11 | 1.07× |
| 800 × 480 premultiplied, alpha 128 | 1,247.54 | 477.06 | 2.62× |

The 1600 × 2560 case isolates one draw at the panel's resolution. It does
not include scaling the desktop, rotating the final scanout or waiting
for a page flip.

## Companion measurements

The [companion CSV](compositor-criterion-companion.csv) includes three
measurements for each of 68 rows. Of 48 rows with a direction and a
meaningful ratio, Console led Hyprland in 35, tied in four and trailed
in nine. Eighteen met 3× on the medians and 15 did so in every round.
Against the previous Console build, 27 medians improved, one tied and
20 worsened. Several describe the same workload. The remaining 20
unscored rows cover cadence, correctness and diagnostics. The comparison
omits the old polling capture client used in the previous report.

| Measurement | Previous Console | Console | Hyprland |
| --- | ---: | ---: | ---: |
| Fixed 60 Hz full-frame sync p50 (µs) | 94.81 | 73.52 | 273.86 |
| Fixed 60 Hz full-frame sync p99 (µs) | 250.24 | 140.09 | 537.80 |
| Fixed 60 Hz server CPU (% of a core) | 9.00 | 6.75 | 3.75 |
| Workspace to correct captured pixel p50 (ms) | 2.35 | 2.70 | 16.50 |
| Pointer behind 32 commits p99 (µs) | 156 | 108 | 278 |
| Idle PSS (KiB) | 5,983 | 6,076 | 110,792 |
| Unpaced readback (MiB/s) | 1,896 | 1,745 | 88 |
| Callback interval with capture p50 (ms) | 16.67 | 16.67 | 33.34 |
| Vulkan FIFO, 180 submissions, server CPU (ms) | 280 | 220 | 100 |
| Vulkan mailbox, 1,800 submissions, wall time (ms) | 193.2 | 193.8 | 144.6 |

The fixed-rate client sent 800 × 480 frames at 60 Hz. Its median sync time
was 3.73× faster than on Hyprland, but Console used 1.80× as much server
CPU. The faster reply leaves presentation work outstanding. Both Console
builds and Hyprland sustained the normal paced and partial-update tests
with zero callback gaps over 25 ms. With capture between callbacks, each
Console run had zero such gaps and each Hyprland run had 224.

The shorter throughput test reached 522,774 commits/s in batches of 128
against 174,016 on Hyprland, or 3.004×. Criterion measured 2.81× on the
same batch size. The threshold is sensitive to sampling. Workspace capture
and short-run readback throughput regressed relative to the previous
Console medians, even though Console still led Hyprland in both. All 900
measured workspace switches returned the expected pixel on the first try.

Hyprland timed out acquiring focus in the separate pointer percentile
test when it ran after the Criterion pointer client in all three sessions.
The Criterion cases themselves completed. For the percentile rows I reran
all three servers in fresh sessions with only the pointer test, preserving
the order rotation. All nine fresh runs succeeded.

The Vulkan tests used RADV PHOENIX and include client startup. Mailbox
allows a client to replace a queued frame, so submission time alone cannot
establish displayed frame rate. The higher CPU cost of sustained full-frame
updates and the slower mailbox workload are the main remaining rendering
gaps in these tests.

## What changed in Console

The nested compositor now uses the identity of the descriptor that woke it.
When only the Wayland display has work, it skips the connection listener,
the control socket, the configuration watch and accepting new event
subscribers. It still publishes updates to existing subscribers, delivers
shortcuts, handles timers and processes pending frames. A mixed wakeup,
timeout or wakeup without a poll takes the general path. This preserves
the existing order of focus, configuration and client replies.

The event-loop changes drew on several design references.

* [Hyprland's event loop](https://github.com/hyprwm/Hyprland/blob/v0.56.2/src/managers/eventLoop/EventLoopManager.cpp#L114-L125)
  assigns separate callbacks to timers and configuration changes.
  [Linux descriptor readiness](https://man7.org/linux/man-pages/man7/epoll.7.html)
  provides a way to identify work already waiting for service. Console keeps
  its existing poll and passes the result through the Wayland wrapper.
* [Ghostty's rendering thread](https://github.com/ghostty-org/ghostty/blob/main/src/renderer/Thread.zig#L432-L454)
  drains pending messages on wakeup before rendering.
  [Niri's display backend](https://github.com/YaLTeR/niri/blob/main/src/backend/tty.rs#L1615-L1645)
  remembers whether another redraw was requested while waiting for vertical
  blank. Console already defers replaceable full buffer reads until a draw
  or capture needs them. These examples informed the decision to preserve
  that scheduling and remove work around it.

An experiment flushing every nested client reply immediately after dispatch
had no clear advantage in the initial timings. The
[previous tests](compositor-buffer-pacing.md#what-changed) also found
ordering problems with that policy. It was excluded from the final builds.

A surface commit looks up the old window size only when needed. Walking
subsurface parents borrows IDs, and XWayland association reuses the commit's
ID. Buffer release relies on the server's event validation, avoiding a
second resource lookup.

The CPU compositor sets opaque alpha with a packed mask. It blends eight
adjacent premultiplied pixels at a time using byte products and exact
integer rounding. Entirely transparent blocks leave the target untouched.
Entirely opaque blocks copy directly. The differential test compares mixed
blocks against the scalar implementation for every alpha and background
channel value, including saturation and zero alpha.

## How to reproduce the measurements

Use the [private host setup](compositor-comparison.md#how-to-repeat-the-measurements)
and [Criterion commands](../crates/console-compositor-service-wayland/README.md#comparing-with-hyprland-and-other-compositors).
The machine had a Ryzen 7 PRO 8840U and Radeon 780M. Each round used a fresh
KWin 6.8.1 virtual host. Each server ran alone with one verified 800 × 480
output at scale 1 and 60 Hz. Hyprland 0.56.2 used Dwindle with animations,
blur, shadows, gaps, borders and XWayland disabled. The two Console builds
used the default nested software path for the client comparison and the
optional Vulkan importer for the separate GPU tests.

| Round | First | Second | Third |
| --- | --- | --- | --- |
| 1 | Console | Previous Console | Hyprland |
| 2 | Previous Console | Hyprland | Console |
| 3 | Hyprland | Console | Previous Console |

The desktop modes ran in this order on each server with the same release
client.

1. `idle`, `criterion`, `criterion-pointer`, `criterion-capture`
2. `throughput`, `paced`, `partial`, `capture-throughput`, `capture`, `pointer`
3. The [fixed 60 Hz and workspace probes](compositor-comparison.md#how-to-repeat-the-measurements)

Set `BENCH_REFRESH_HZ=60`, `BENCH_BATCH_SAMPLES=512` and
`BENCH_CAPTURE_SIZE=800x480`. The [Vulkan suite](compositor-buffer-pacing.md#how-to-repeat-the-comparison)
ran separately with the same order rotation. CPU percentages refer to one
logical core. Process CPU counters have 10 ms resolution. Proportional set
size covers the server process, excluding the parent, helpers and GPU memory
outside process accounting.

Criterion 0.8.2 used 30 samples, a 500 ms warmup and a two-second target
per case. The client uses flat sampling and reports the mean time per
operation. The internal drawing benchmark uses Criterion's automatic
sampling and reports the slope when available. Tables give the median of
three estimates for each build. The CSV preserves each estimate and its
95% confidence interval. The intervals describe variation within a run.
They do not account for differences between sessions.

A sync acknowledges processed requests. A virtual pointer event ends at
the client. A capture ends when the result is readable. None measures
input-to-light latency. At 60 Hz a new display refresh takes 16.67 ms.
The native 144 Hz display, physical input, power draw, thermals and
multiple real monitors require separate measurements.

### Release binaries

SHA-256 digests identify the builds used in these runs. The measured
service predates a final equivalent simplification of optional lock recovery
initialization and documentation and whitespace cleanup.

| Binary | SHA-256 |
| --- | --- |
| Previous Console | `9058c1f2aa0010ff0ba58efa69d1e078d3e078d265e7bcc3aaa97082dd39850d` |
| Console | `1282c223392e6d8cd5ba7a1fd3cd95233964af2757049c282a5be5d42a0087ec` |
| Previous Console with Vulkan | `0ed72f9a69a678818e506124a6f6c1c85ab82463690659d0634a4035cca93a5c` |
| Console with Vulkan | `e4ec333916ff014993639f28a04044a35856c8e91a94edf89a074556c52f0845` |
| Wayland client | `e32060e802fe462dbed8e31a8b5302c4f85946dd4fa5ef80c1efbf32287a10a1` |
| Previous drawing benchmark | `c018b4071df1f273909d63cdb04f869a18a15507924f30dbe7290426459a558b` |
| Drawing benchmark | `804898058cec4a53b9b3d2a4f535693abadc56b466f130ef819b153c05608ea3` |
