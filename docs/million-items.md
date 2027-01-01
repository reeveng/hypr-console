# Million-item desktop checks

Run from the repository root with the pinned Rust toolchain. These checks use synthetic data.
They do not launch apps, download media, open audio devices or modify desktop settings.

## Repeated operations

The existing `just bench-ui 1000000 --noplot --warm-up-time 0.3 --measurement-time 1 --sample-size 10`
recipe includes these cases. To build only the relevant benchmarks, run the following
commands. The filter selects a million items. Substituting `scene_` in the second
command also runs the 64-item bar controls.

```sh
cargo bench --locked -p console-device-applications --bench launcher_search -- 1000000 --noplot --warm-up-time 0.3 --measurement-time 1 --sample-size 10
cargo bench --locked -p console-application-status-bar --bench status_bar -p console-application-files --bench folder_listing -- 1000000 --noplot --warm-up-time 0.3 --measurement-time 1 --sample-size 10
```

The launcher measures copying the input, ordering and index construction separately
from querying a prepared catalogue. The page holds up to 128 labels.
The `typed_fi` control materializes every matching
name. The `last` case reads the last 128 names of an unfiltered catalogue directly. A deep
filtered page still walks earlier matches. Row handlers, icons, application discovery and
window presentation are outside these timings.

The status bar uses a 1024 × 640 logical screen and the production text renderer.
Each applet has its own ID and action and displays the same indicator as the OBS applet.
The workspace cases focus the final workspace. The timed operation prepares the visible
state, lays out the bar and creates shapes and hit targets. Applet preparation runs once
before timing. The 64 KiB preferences file limit still applies on the device. The fixture
injects the items after discovery. No million-file directory is required.

The Files benchmark measures sorting, including generation of case-insensitive keys.
Input copies and filesystem reads are outside the measurement.

## Whole scenarios

```sh
cargo test --locked --release -p console-application-downloads -p console-application-settings-sound -p console-core-audio-samples --lib --test million -- million_ --ignored --test-threads=1 -Z unstable-options --report-time
cargo test --locked --release -p console-application-status-bar --lib -- million_applet_candidates --ignored --test-threads=1 -Z unstable-options --report-time
cargo test --locked --release -p console-notifications-service -p console-music-service -p console-clipboard-service -p console-music-library --lib --bin console-clipboard-service -- million_ --ignored --test-threads=1 -Z unstable-options --report-time
```

The test harness times setup, processing, assertions and cleanup. The downloads effect
receives a generated filename stream instead of a native directory handle. The bar test
supplies three deterministic widths instead of consulting fonts. These two substitutions
exercise the same selection logic used by the desktop.

| Input | Check |
| --- | --- |
| 1,000,000 download names | Find the first and last IDs and reject a missing one in one directory pass |
| 1,000,000 media extensions | Identify 800,000 audio conversion candidates |
| 1,000,000 audio sources | Exclude monitors and select the last of 500,000 inputs |
| 1,000,000 signed samples | Round-trip through floating-point and 24-bit samples without changing a value |
| 1,000,000 applets of mixed widths | Prepare the snapshot and check the number of candidates for a 1024-point bar |
| 1,000,000 notifications | Mix 500,000 unique applications with 500,000 notices from one player, replace the newest, check collapsed and scrolled banners, then clear in order and retain the last 20 |
| 1,000,000 clipboard updates | Check the 40-entry limit, eviction, restoration of the oldest survivor and clearing |
| 1,000,000 playlist entries | Advance a million times, check that position changes need no queue rewrite and traverse the entire queue across wraparound |
| 1,000,000 music library decisions | Remove the last selection and repeat that missing-key edit 1,000 times |

These are in-memory service operations. The tests supply requests, paths and
payloads directly to the production state transitions. They do not connect to
the session bus or clipboard, read music files, start playback or save selections.
The clipboard limit stays in force throughout. For notifications, writing the
inbox and sending close signals are outside the timed operation.

The independent checks cover conversion decisions and PCM arithmetic. They do not measure
codec throughput, network transfer or live PipeWire latency. Criterion's estimates and
the Rust harness timings depend on CPU contention. Repeat on an idle target before setting
a performance threshold. A 60 Hz frame has 16.67 ms for all work, including painting and
presentation.

## Observations from a development machine

These are release builds on a busy 16-thread machine with other builds running.
The times illustrate where to look for stalls. They are unsuitable as CI limits.
The bar values are Criterion point estimates from ten samples per case.

| Warm layout and hit targets | 64 items | 1,000,000 items |
| --- | ---: | ---: |
| Applets at the top | 0.38 ms | 0.50 ms |
| Applets on the left | 0.85 ms | 0.80 ms |
| Workspaces at the top | 3.20 ms | 2.34 ms |
| Workspaces on the left | 4.50 ms | 1.24 ms |

The controls ran separately. Differences within a few milliseconds varied with
contention and label widths. The important check is that an overflowed bar keeps a
bounded number of candidates and produces the same shapes and click targets as the
full layout. The `the_picture` integration tests compare both paths on smaller
inputs with different label widths, saved positions and changes in screen size.

| One million ordered launcher entries before the three-byte filter | Criterion estimate |
| --- | ---: |
| Copy, order and build the catalogue | 4.69 s |
| Copy every match for `fi` | 92.0 ms |
| First 128 matches for `fi` | 13.9 µs |
| First 128 matches for `f` | 17.0 µs |
| First 128 matches for `t` | 36.2 µs |
| Absent single letter `z` | 118 µs |
| Substring `ayer` | 2.35 ms |
| Rare match `999999` | 25.5 ms |
| Absent word `unknown` | 1.12 µs |
| First / last unfiltered page | 0.50 / 0.88 µs |

Before adding the single-letter summaries, the same ordered fixture took 15.4 ms
for `t` and 65.6 ms for `z`. The two-letter prefix went from 7.5 to 13.9 µs in
these runs. The repeated-digit search still exceeded a 60 Hz frame budget.
In Files, sorting one million generated entries took 1.28 s (1.08–1.52 s interval).

### Follow-up launcher comparison

The new filter uses one 64-bit mask per folded name (7.63 MiB for a million names).
Each three-byte sequence sets a bit. Missing bits reject candidates before the exact
string comparison. The prefix pass also skips impossible ASCII initials.

A one-off comparison alternated both implementations in the same optimized process
on the same ordered fixture. The full result sequences agreed for all five queries.
The table gives median **thread CPU time** over seven batches for each page query
and four runs for the index, excluding time waiting to be scheduled. The short
`ayer` batches fell below reliable timer resolution and are omitted here.

| Operation | Previous | With both changes |
| --- | ---: | ---: |
| Prefix `fi` | 14.0 µs | 14.6 µs |
| Rare match `999999` | 21.17 ms | 5.54 ms |
| Rare phrase `player 99999` | 16.70 ms | 0.86 ms |
| Near miss `firefire` | 20.27 ms | 4.05 ms |
| Copy preordered names, build and drop index | 3.09 s | 3.62 s |

Building the index costs more CPU and memory. Reuse it across queries.
The Criterion commands above report elapsed time, which includes scheduling delays.
The final ten-sample Criterion run on the busy host measured 36.5 µs for `fi`,
43.1 µs for `ayer`, 12.59 ms for `999999`, 1.37 ms for `player 99999` and
6.83 ms for `firefire`. These are search times for a page of labels.

### Whole scenarios

For the whole scenarios each test ran in a separate process five times. Peak RSS
is the largest process high-water mark across those runs, including the test
executable and fixtures. Times include allocation and teardown. The applet and
download measurements preceded a helper extraction during lint review.

| Million-item test | Median elapsed | Range | Peak RSS |
| --- | ---: | ---: | ---: |
| Mixed-width applets | 1,126 ms | 964–1,224 ms | 250 MiB |
| Download filenames | 557 ms | 399–651 ms | 14 MiB |
| Audio conversion candidates | 109 ms | 92–178 ms | 14 MiB |
| Audio sources | 824 ms | 765–1,213 ms | 176 MiB |
| PCM round trip | 72 ms | 43–79 ms | 14 MiB |
| Notifications, grouping and clear | 3,174 ms | 2,646–5,835 ms | 359 MiB |
| Clipboard updates | 3,737 ms | 3,287–5,068 ms | 14 MiB |
| Playlist traversal and checkpoint decisions | 683 ms | 596–1,068 ms | 61 MiB |
| Music library visibility decisions | 2,212 ms | 1,816–2,268 ms | 91 MiB |

## What to watch

* **Launcher.** Test an ordered catalogue. Evenly interleaving names can hide a scan to
  the first prefix. The single-letter summaries use two 128-bit masks per 128 labels,
  about 244 KiB for a million names in addition to the folded names and pair index.
  Common pairs can still produce long candidate lists. Cold catalogue construction
  and broad filtered searches can delay the first result.
* **Status bar.** The worker prepares label widths and groups adjacent identical labels.
  Replacing a snapshot of distinct labels can be expensive. A resize recomputes which
  optional applets might fit. The steady-state measurements reuse this result. The
  workspace shortcut assumes the regular workspaces overflow. Sparse lists containing
  mostly special workspaces can still require a scan.
* **Downloads.** The single-pass check saves repeated directory reads across rows.
  A missing ID still requires visiting every name. A large directory can stall a
  synchronous refresh even when the names come from memory.
* **Files.** Sorting a million entries takes much longer than a frame. Keep the
  measurement separate from directory access and drawing to spot future regressions.
* **Notifications.** A new notification with no replacement ID appends directly.
  Clearing the queue preserves the close order and builds history from the newest
  retained notices. Banner grouping holds at most three groups and a sliding window
  of up to three notices per group. It still visits the list for exact counts.
  Closing a single item near the front still moves later items.
* **Music.** Track changes check a flag before writing the queue. Failed writes
  stay pending. Editing the queue can still require serializing every path, and
  fetching the full queue still builds a message with every requested track.
  A small selection edit now uses individual key lookups. Loading and saving
  the selection file can still take time proportional to the entire library.
