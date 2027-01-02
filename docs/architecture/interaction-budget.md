# Measuring button response

The goal is **every observed button response presented within 1 ms**. A
sample of 1,000,000 ns meets it. One extra nanosecond misses it. Report
outliers and missing observations alongside percentiles. Passing a client
or paint budget alone leaves delivery and display time unknown.

## Compare the same software workload

The [stage recorder](../../crates/console-core-interaction-measurements/src/stages.rs)
uses four timestamps on one monotonic clock per verified input. Each row
reports the nearest-rank P50, P95, P99 and maximum in nanoseconds.
`over_target` counts durations strictly above the software budget.
`over_1ms` counts misses of the outer deadline independently. Compute the
total for each input before ranking. The stage budgets leave 50 µs of the
software budget unassigned.

| Stage | Target | Three-core Linux reference median | Reference P99 |
| --- | ---: | ---: | ---: |
| Input to dispatch | 50 µs | 41 µs | 75 µs |
| Dispatch to commit | 200 µs | 142 µs | 573 µs |
| Commit to host pixel | 200 µs | 155 µs | 580 µs |
| Input to host pixel | 500 µs | 339 µs | 1,111 µs |

The reference is the nested Wayland experiment. Use the separate
[offscreen experiment](../../crates/console-operating-system-unified-extensible-firmware-interface/src/interaction.rs)
to compare identical code on Linux and ConsoleOS Native. Both run the
Native keyboard queue and bitmap drawing code in one execution context.
Each mode starts from the same 800 × 480 image with eight idle rows.
Each of 1,024 Down presses moves the selection, toggles the new row and
increments its label revision. Full mode repaints and copies eight rows.
Changed mode repaints and copies the previous and next rows, even at wrap.
The keyboard release takes place outside the measured interval.

1. Start before decoding the keyboard report and dispatch when the queue delivers the expected press.
2. Commit when the client finishes painting its buffer.
3. Stop after copying the affected rows to the host buffer and checking the new indicator pixel.

The fixture reserves two 384,000-pixel buffers and four 1,024-sample
arrays before timing each mode. A failed reservation, bad input, reversed
clock or wrong pixel aborts the trial. A complete run has eight stage
lines with `n=1024` and `omitted=0`. The opt-in Native preview uses the
existing firmware timer and diagnostic output. Only the test image links
the recorder through this feature. No device input or display access is
needed for the measured work. The timer restores its setting on return.

Run the hosted fixture and build the standalone Native preview with
`CONSOLE_SYSTEM` unset.

```sh
firmware=console-operating-system-unified-extensible-firmware-interface
cargo test --locked --release -p "$firmware" --test the_interaction_benchmark -- --include-ignored --nocapture --test-threads=1
cargo build --locked --release -p "$firmware" --target x86_64-unknown-uefi --features native-interaction-benchmark --bin console-kernel
```

For a functional check, boot the image under QEMU with a 64-bit HPET.
Adjust the OVMF path for the host. The debug exit device returns status 1
on success. Check all eight lines because QEMU setup failures can also
return 1.

```sh
(
  builds="${TMPDIR:-$PWD/target}/builds"
  mkdir -p "$builds" || exit 1
  esp=$(mktemp -d "$builds/interaction-esp.XXXXXXXX") || exit 1
  trap 'rm -rf -- "$esp" && test ! -e "$esp"' EXIT
  mkdir -p "$esp/EFI/BOOT" || exit 1
  cp target/x86_64-unknown-uefi/release/console-kernel.efi "$esp/EFI/BOOT/BOOTX64.EFI" || exit 1
  timeout 90s qemu-system-x86_64 -machine q35,accel=tcg -cpu max -m 512M -smp 1 \
    -bios /usr/share/edk2/x64/OVMF.4m.fd -drive "format=raw,file=fat:ro:$esp,snapshot=on" \
    -device isa-debug-exit,iobase=0xf4,iosize=0x04 -display none -nic none \
    -serial stdio -monitor none -no-reboot
)
```

Keep emulated results separate from hardware trials. Match CPU model,
build flags, power profile, affinity and load before comparing platforms.
The offscreen interval excludes USB polling, interprocess delivery, Wayland
text shaping, display scheduling and scanout. The nested compositor test
below shares the list transitions and stage budgets but includes the client
and host processes. Only compare timings within one workload and mode.

## Find the biggest waits across the desktop and services

Run this in the checkout to rank the last 20,000 journal lines, including
data collected by earlier builds.

```sh
cargo run --locked --quiet -p console-program-response-times -- --hotspots
```

The report ranks operations by cumulative recorded milliseconds. Within
each operation, the indented phases are ranked the same way. Look for a
large total with a high count to find repeated costs. Compare P50 with
P95, P99 and the maximum to spot occasional stalls. Each phase has its
own count. Missing phases contribute no samples. P95 needs 20 samples
and P99 needs 100. New journal lines preserve microseconds in the
millisecond fields. Older lines rounded to tenths of a millisecond.

The journal covers observed work. A checkpoint can run in the background,
and different operations can overlap. Avoid adding rows together or
interpreting their totals as CPU usage. Surface lifetimes are excluded.
The late-frame table covers only missed refreshes and can include frames
already counted as interactions. The interaction rows omit historical
builds that recorded only selected slow responses. For first presentations,
`feedback` measures callback delay after presentation and falls outside
the recorded wait.

| Where to look | What the phases measure |
| --- | --- |
| Resident panel opening | Host connection, card setup, host fonts and handoff to the drawing thread precede the existing panel build and frame phases. |
| Session checkpoint | Coordination lock, window snapshot and configuration refresh. A refused or failed checkpoint records only the stages attempted. The total excludes subsequent journal preparation. Older builds grouped these stages under `write checkpoint`. |
| Music player | Queue restore covers gain, track description and playback setup. Checkpoint covers queue and position persistence. These two operations use the player's 16 ms recording threshold, so their distributions describe slow calls only. |
| Presentation | The `compositing` phase includes all time from commit to display, including scheduling and refresh waits. |

Use the same workload and window size for both captures. With the updated
binary installed, compare saved windows with
`console-response-times --hotspots --file after.jsonl --against before.jsonl`.
This prints both rankings. Check counts as well as totals when the mix of
work changes. The existing `measuring` preference controls collection.

## Read the device journal

Run the instrumented clients and close the tested surfaces to emit their
summaries. Keep the display, refresh rate, power profile, panel data and
build fixed within each run. Keep cold launches and warm reopens separate.
Use a dedicated journal window for each workload. The store can include
test records and older builds.

```sh
cargo run --locked -p console-program-response-times -- --interactions --last 5000
console-response-times --raw --last 5000 > before.jsonl
# Repeat the workload after the change and capture the same number of trials.
console-response-times --raw --last 5000 > after.jsonl
console-response-times --interactions --file after.jsonl --against before.jsonl
```

The window is a count of journal lines. Check sample counts before comparing.
The default window holds 20,000 lines. Use `--all` for small saved fixtures.
The report shows exact deadline misses, nearest-rank percentiles and maximum
durations in microseconds. It withholds P95 below 20 samples and P99 below
100. Collect at least 1,000 repetitions to study tails. The comparison
prints signed changes in nanoseconds. Negative values mean shorter waits.

| Stage | Boundaries |
| --- | --- |
| input-present | Earliest observed input in a turn through presentation of its first responsive commit |
| input-dispatch | Receipt of a queued key or pointer press through draining the queue |
| dispatch-commit | Client dispatch to submission, including painting |
| commit-present | Submission to the compositor's presentation timestamp, including scheduling and refresh waits |
| press-present | A validated launch stamp to the first presented panel frame, including a prepared preview |
| press-ready | Same launch stamp until both row targets are installed and their frame or a newer frame has been presented |
| surface-present | Surface setup to first presentation, also available on older builds |

A status bar request can carry the Wayland press receipt. A controller
launch carries the start of the input processing turn. Other launchers may
stamp the handoff itself. Home starts timing controller navigation upon
receipt of a valid socket command. This excludes the wait before that
receipt. Input drained in a batch shares one response. When there is no
earlier event stamp the clock starts at dispatch. A zero input-dispatch
interval in that case means upstream latency is unknown.

The journal carries the original monotonic nanoseconds through the opening,
first presentation and ready records. Use the press and acceptance stamps
to distinguish launches. A prepared panel may draw before it can process
actions. Readiness is a proxy for usability. Verify the actual next action,
including a rapid Back during opening and a late result after cancellation.
A close or discarded frame never counts as a successful presentation.
Unfinished openings count from attachment to the surface. Requests refused
before surface creation need separate accounting at the caller.

The sample goal applies to the measured set only. Inspect unresolved frames,
invalid presentations, discarded responses, input without a frame, unfinished
openings and lost frame records before drawing conclusions. A surface with
no presentation protocol cannot report the display interval. Old journals
only logged selected interactions. The report excludes those from ordinary
input percentiles. The late-frame counters describe paint plus presentation
time relative to refresh. They do not measure idle gaps or physical scanout.

Frame callbacks send a compact observation to the bounded journal queue.
The worker checks the measuring preference, samples system context, formats
and writes the line. Load and wall time describe the writer's observation.
The recorded monotonic start, commit, display and callback times are captured
before queuing. Queue loss is counted on the surface. The per-surface summary
is available after close. No content or key values are required.

For all valid presentations from those summaries, `--interactions` shows
`timed_frames`, cumulative `frame_paint_us` and cumulative
`frame_commit_to_present_us`. Divide each duration by `timed_frames` for
the mean microseconds per frame. These counters include on-time frames and
frames without input. They exclude discarded, unresolved and invalid
presentations. Zero counters are omitted. Older builds lack this breakdown.
The existing `frames` counter includes every commit, so its count can differ.

## Repeat the controlled tests

The [reusable budget](../../crates/console-core-interaction-measurements/src/lib.rs)
reserves up to 1,048,576 sample slots before measurement. Call `record` for elapsed time
or `observe` for two timestamps on one clock. Take a `snapshot` after the
loop. Compare it with an earlier snapshot using `compare`. Exhausting the
reserved capacity keeps the miss count but suppresses biased percentiles.

```sh
cargo test --locked --release -p console-compositor-wayland-service --test the_compositor --no-run
# Choose one CPU allowed to the test process. Use the executable printed above.
taskset --cpu-list 5 "$TEST_BINARY" stateful_ui_feedback --ignored --nocapture --test-threads=1
```

The nested compositor test checks a changed pixel for every
injected click. Its private host has no physical display. The contended
variant adds one computing worker for the duration of the test with a 60 s
limit. Pinning the test also pins its child compositor and the worker.
Repeat without affinity during a normal compile. For on-device work, repeat
separately during a disk workload, GPU-heavy game and combined workload.
Record CPU, memory and I/O pressure alongside the timing window.
[Linux pressure stall information](https://docs.kernel.org/accounting/psi.html)
describes the counters.

### Development machine observations

One release run on the ThinkPad, 1,024 clicks per mode per condition.
Times are milliseconds from injection to the host observing the expected
pixel. The build workload was concurrent compilation with unrestricted
affinity and varied over time. Do not infer a scheduling policy from it.

| Workload | Painting | Median | P95 | P99 | Max | Over 1 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| CPU 5 | Full | 0.848 | 1.711 | 2.477 | 3.311 | 212 |
| CPU 5 | Changed rows | 0.471 | 0.994 | 1.499 | 2.235 | 49 |
| CPU 5 with competitor | Full | 1.174 | 4.134 | 5.547 | 8.973 | 635 |
| CPU 5 with competitor | Changed rows | 0.475 | 3.060 | 3.847 | 5.297 | 230 |
| CPUs 5 and 7 | Full | 1.066 | 2.255 | 3.089 | 4.176 | 718 |
| CPUs 5 and 7 | Changed rows | 0.468 | 1.108 | 1.986 | 3.146 | 69 |
| CPUs 5 and 7 with competitor | Full | 1.156 | 2.192 | 2.946 | 3.275 | 928 |
| CPUs 5 and 7 with competitor | Changed rows | 0.491 | 1.034 | 1.600 | 3.111 | 68 |
| Concurrent builds | Full | 10.788 | 27.013 | 39.681 | 61.887 | 1,024 |
| Concurrent builds | Changed rows | 4.004 | 9.725 | 12.949 | 17.966 | 1,024 |

On a second run pinned to CPU 5, with a startup acknowledgement for the
competing worker, changed-row painting missed 48 deadlines without the
worker and 290 with it. The respective maxima were 3.08 ms and 6.05 ms.
The runs varied considerably. Compare multiple trials on the same hardware.

In that second run, the P99 delays in milliseconds were as follows.

| Changed rows | Input to dispatch | Dispatch to commit | Commit to host pixel | Total |
| --- | ---: | ---: | ---: | ---: |
| CPU 5 | 0.140 | 0.932 | 0.893 | 1.595 |
| CPU 5 with competitor | 2.982 | 3.597 | 3.291 | 4.046 |

Each column has its own distribution. Adding percentiles would combine
different clicks. Under contention, some clicks had missed the entire
deadline before dispatch. Trace runnable time for the input thread, UI and
compositor on the handheld before deciding where to reserve CPU time.

A separate million-row release run with unrestricted affinity measured the
following times in microseconds. The full paint includes scene generation.
The first redraw includes cold paint costs. Each run reused the buffer.

| Movement | Samples | Scene median | Through paint median | Through paint P99 | Max | Over 1 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Repeat | 1,000 | 4.76 | 346.60 | 632.98 | 4,915.22 | 2 |
| Jump | 100 | 6.78 | 527.33 | 1,411.43 | 1,687.04 | 3 |
| Advance | 1,000 | 4.95 | 342.00 | 655.98 | 1,596.23 | 3 |

For physical button-to-light latency, validate with an instrumented button
and photodiode or high-speed video. [Wayland presentation feedback](https://wayland.app/protocols/presentation-time)
supplies the compositor's timestamp. A 144 Hz fixed refresh interval alone
is 6.94 ms. An arbitrary press can miss the next latch even with negligible
CPU work.

## Scheduling under contention

The native compositor flushes input from the device batch before rescanning
devices or starting another dispatch turn. KMS also flushes completed page
flips at this point. Pure Wayland, input and flip wakes skip accepting new
connections, polling the control socket and checking for file changes.
A simultaneous management event, descriptor failure or timeout keeps the
general turn. Seat revocation and stop still take precedence. Mode updates,
lock handling, frame pacing and the final client flush remain in place.
Nested input also flushes immediately when client requests arrive with it.

On the native Vulkan path, the Wayland thread records the damaged areas
and holds the client buffers. A worker owns the display queue and signals
a descriptor when its single outstanding job finishes. This avoids periodic
fence probes while a build competes for CPU time. A completion alone can
queue the flip and return to polling after flushing releases and captures.
When input and completion arrive together, the compositor flushes input
first. The [native KMS protocol](../compositor-native-kms.md) describes how
to measure runnable wait and presentation intervals under a real build.

The session launcher still owns the native compositor and its seat. Moving
a graphical login into another service could change device access and
cleanup. The Linux scheduling experiment used the following settings.
Check deployed units before comparing their results.

| Work | User slice | CPU weight |
| --- | --- | ---: |
| Input controller and lock screen | session.slice | 400 |
| Keyboard, Home, bar, panels, overview and control center | session.slice | 200 |
| Live wallpaper, error uploads, resource sampling and health checks | background.slice | 20 |
| Detached background jobs | background.slice | 10 |

[systemd resource control](https://www.freedesktop.org/software/systemd/man/latest/systemd.resource-control.html)
distributes CPU time by weight among competing siblings. Ancestor weights
also matter. This requires a delegated CPU controller. There is no realtime
priority, reserved core or new privilege. Lower-priority jobs may take longer.
The experiment kept the 25% quota, nice 19 and idle I/O policy for detached jobs. A 4 ms quota
period gives a nominal 1 ms allowance per period per job. This shortens
bursts and can increase throttling overhead. Jobs whose caller waits for
completion keep their existing launch policy.

For a heavy development command, choose a CPU list from the machine's
allowed CPUs. Keep both hardware threads of at least one physical core off
that list. In this example CPUs 4 and 5 share one core on a 16-thread host.

```sh
lscpu -e=CPU,CORE,SOCKET
taskset -pc $$
systemd-run --user --scope --quiet --slice=background.slice -p CPUWeight=10 taskset --cpu-list 0-3,6-15 cargo build --locked
```

This command runs the command in a transient user scope and applies
affinity to the command and its inheriting children. It requires the user
manager and taskset. If setup fails the command fails. Existing processes
keep their placement. Their use of the spare core remains possible. An
unrelated build, daemon or game does not automatically enter this scope.

### Controlled scheduling comparison

Two short-lived CPU workers ran `yes` with output discarded, each in its
own app.slice service on CPU 5. Each row covers three 1,024-click trials
of changed-row painting on the same rebuilt nested compositor. The entire
test, including the private host, ran in a single transient scope. The CPU
7 trials separated that scope from the workers by a physical core. The
session and application parent slices each had weight 100 here.

| Test scope | CPU | Misses out of 3,072 | P99 range (ms) | Worst (ms) | Compositor runnable wait per trial (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| app.slice, weight 100 | 5 | 1,428 | 6.23–7.62 | 11.32 | 1,049–1,230 |
| session.slice, weight 200 | 5 | 953 | 3.73–4.05 | 6.38 | 569–635 |
| session.slice, weight 200 | 7 | 96 | 1.16–1.45 | 2.55 | 200–229 |

A separate comparison held the UI scope on CPU 5 in session.slice at
weight 200. Both background workers ran at nice 19 with a 25% quota each.
Each row again covers three trials, with the run order rotated.

| Worker policy | Worker CPU | Misses out of 3,072 | P99 range (ms) | Worst (ms) |
| --- | ---: | ---: | ---: | ---: |
| Previous app.slice and default period | 5 | 929 | 3.96–4.04 | 6.08 |
| background.slice, weight 10 and 4 ms period | 5 | 437 | 2.79–3.24 | 4.88 |
| Same background settings on separate core | 7 | 119 | 1.71–1.89 | 3.11 |

These trials compare placement policies. They do not measure a native KMS
speedup or prove a deadline. The UI, compositor and host still contend with
each other on the selected CPU. Run the prebuilt test executable inside
each scope, changing the CPU, slice and weight as above.

```sh
systemd-run --user --scope --quiet --slice=session.slice -p CPUWeight=200 \
  taskset --cpu-list 7 "$TEST_BINARY" benchmark_stateful_ui_feedback \
  --ignored --nocapture --test-threads=1
```

The benchmark takes two [Linux scheduler counter](https://docs.kernel.org/scheduler/sched-stats.html)
snapshots per task, immediately outside the sample loop. Read `cpu`,
`runnable_wait` and `slices` as totals over all clicks for the client thread
and compositor main thread separately. Waiting for I/O or a presentation
callback is distinct from waiting for CPU time. The totals can overlap.
Missing or decreasing counters produce an unavailable result. A kernel
with delay accounting disabled may expose a constant zero wait counter.

### Final release check

With the test allowed to use CPUs 5, 7 and 9 in session.slice at weight
200, three runs of the built-in contention test missed 9, 19 and 19
deadlines out of 1,024 changed-row clicks each. The single competing
thread shared the test's placement. Medians ranged from 0.327 to 0.352 ms,
P99 from 0.938 to 1.171 ms, and the worst click took 2.341 ms. With no
competing thread the corresponding counts were 22, 23 and 32. The runs
show variance even on a lightly loaded host. A single sub-millisecond P99
did not repeat. These conditions differ from the two-worker trial above.

### Three-core check with separate damage rectangles

The release test ran on CPUs 5, 7 and 9 with direct taskset affinity,
outside a dedicated systemd scope. Each of three test invocations ran
the contended test first and then the ordinary test. The table shows
input to host pixel for the ordinary test only, 1,024 changed-row clicks
per trial.

| Trial | Median (µs) | P99 (µs) | Over 500 µs | Over 1 ms |
| --- | ---: | ---: | ---: | ---: |
| 1 | 372 | 1,020 | 195 | 11 |
| 2 | 392 | 1,025 | 223 | 13 |
| 3 | 386 | 1,056 | 209 | 11 |

Across 3,072 clicks, 627 exceeded 500 µs and 35 exceeded 1 ms.
The maximum was 1,971 µs. No click was omitted. The host checks a pixel
in a committed software buffer. On wraparound the client can upload two
60-row bands instead of the entire 480-row window when the spare is
current. The compositor may still combine those rectangles. Different
placement and load make the earlier reference unsuitable for attributing
a change in tail latency to this optimization alone.

### Following both regions through presentation

The next comparison kept the same affinity and ordering. The baseline
already had a two-region client. The updated compositor also preserved
both regions during shared-memory reads, scene projection and host
presentation. A frame's revision check and drawing clips shared one
display list. The test host recorded every damage request in a commit.

```sh
taskset --cpu-list 5,7,9 "$TEST_BINARY" stateful_feedback --include-ignored --nocapture --test-threads=1
```

Each row reports 1,024 ordinary retained-mode clicks. Times are in µs.
The first build is included to show repeatability before the final
cleanup of clipping, cursor repair and tests.

| Build | Trial | Commit to pixel P50 | P99 | End-to-end P50 | P99 | Over 500 µs | Over 1 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Before | 1 | 235 | 1,329 | 529 | 1,887 | 595 | 75 |
| Before | 2 | 203 | 963 | 450 | 1,452 | 339 | 29 |
| Before | 3 | 197 | 866 | 432 | 1,384 | 328 | 43 |
| First build | 1 | 193 | 469 | 418 | 1,078 | 217 | 17 |
| First build | 2 | 182 | 424 | 393 | 988 | 139 | 10 |
| First build | 3 | 244 | 836 | 541 | 1,573 | 664 | 80 |
| Final | 1 | 184 | 446 | 394 | 1,029 | 129 | 13 |
| Final | 2 | 186 | 507 | 399 | 1,080 | 151 | 16 |
| Final | 3 | 191 | 454 | 408 | 992 | 175 | 10 |

Of 3,072 ordinary retained-mode clicks per build, the baseline had
1,262 over 500 µs and 147 over 1 ms. The final build had 455 over
500 µs and 39 over 1 ms, with a maximum of 2,506 µs. No clicks were
omitted. In the final contended trials, 526 clicks exceeded 500 µs and
56 exceeded 1 ms. The trials ran in groups with uncontrolled host load,
so these results cannot isolate the contribution of any one change.

The [nested regression test](../../crates/console-compositor-wayland-service/tests/the_compositor.rs)
checks the work directly. It marks the first and last rows of a 64 × 64
buffer, using both buffer and surface coordinates. On a 400 × 240 host
it expects a four-row top band and a three-row bottom band. It checks
that the host receives both rectangles and that samples immediately
inside the gap keep their original pixels.

### Repeat with single-picture storage

The next three release trials used CPUs 5, 7 and 9 and the same ordinary
retained-row workload. All 3,072 clicks reached the expected host pixel.
Times are P50 / P99 in µs, rounded to the nearest µs.

| Trial | Input to dispatch | Dispatch to commit | Commit to pixel | End to end | Over 500 µs | Over 1 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 42 / 106 | 160 / 593 | 179 / 487 | 385 / 1,134 | 156 | 22 |
| 2 | 45 / 106 | 167 / 633 | 187 / 576 | 402 / 1,310 | 190 | 41 |
| 3 | 44 / 655 | 172 / 529 | 191 / 1,185 | 411 / 1,728 | 243 | 49 |

Every median met its software target. There were 589 misses of the 500 µs
budget and 112 misses of 1 ms. The tails worsened relative to the preceding
group. Host load varied and even the dispatch P99 changed substantially.
These runs give no evidence of an improvement from single-picture storage
alone. They do not measure KMS or the firmware scheduler.

## Native scheduling and presentation

The [Native task selector](../../crates/console-operating-system-unified-extensible-firmware-interface/src/userspace/scheduled/latency.rs)
uses the current four-role runnable mask at each trap. It gives the latency
scheduler fixed cold-start estimates of 500 µs for a client, reader or
server with a waiting client, and 4 ms otherwise. These estimates rank
tasks. The APIC controls actual preemption. The fair cursor receives at
least every fourth decision while all roles remain runnable. An expired
foreground quantum advances the fair decision. Removing a waiter withdraws
the boost without modifying another process's grants.

In the installed desktop, key and tap handling reaches the focused
application before worker dispatch. The desktop publishes its frame before
signalling pending work to the dedicated second processor. With only local
execution, four consecutive eligible input frames earn one timer-bounded
worker slice after publication. An idle turn, revoked seat or withdrawn
request clears the count. The existing worker owns its isolated address
space and cleanup path. No new device grants are involved.

The Linux compositor caches one picture and revision inline, reuses the
callback visibility set and orders ready outputs by estimated time to
retrace. The estimate uses local flip receipt and the negotiated fixed
refresh rate. Adaptive and unknown periods are eligible immediately.
The compositor never sleeps to meet a prediction. Power, seat and topology
transitions clear the estimates.

On one unlocked, unmirrored, upright SDR output with neutral gains, the
default pointer can use a free ARGB cursor plane or a free overlay with a
known stacking position above the primary plane. The display lease owns one
64 × 64 dumb buffer plus pitch padding. Moving the cursor reuses it.
Removing the pointer, powering down or closing the card releases it.
A refused installation falls back to software. A failed removal stops
submission. Client cursors continue through composition. A successfully
separated cursor allows the existing fullscreen DMA-BUF path to present
eligible client storage directly. Other layers and ineligible buffers use
the retained renderer. Capture continues to follow the requested cursor
visibility independently.

For device validation, compare captured output and the physical panel while
moving the pointer across all four edges, locking, suspending the seat,
switching power and reconnecting a display. Check flip feedback with
adaptive sync on and off, including a refused plane assignment. The hosted
tests verify pixel repair and policy. Hardware timings require a DRM seat.
