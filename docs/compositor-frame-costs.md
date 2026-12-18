# Console and Hyprland frame costs

17 December 2026 · [All nine runs](compositor-frame-costs.csv) · [Earlier comparison](compositor-shared-work.md)

**Four of 20 measurements reached 10× against Hyprland in every round.**
Console used about one-sixteenth of Hyprland's idle process memory.
Median capture latency was 20–23× lower across three workloads. The
previous Console build already held large leads on these measures.
Hyprland took about one refresh interval to return pixels. Console can
finish capture before host presentation. The ratios measure readback
latency and say little about game frame rates.

The most repeatable change from the previous Console build was faster
[handheld rotation](#where-console-changed). In nested tests, the new
build returned the correct workspace pixel sooner than the previous
build in all three rounds. All
900 timed switches produced the expected color on the first read.
For a full-size image, median readback time fell by 8% with partial damage
and 10% with full damage. Full-damage readback improved in only one of
the three paired rounds.

Hyprland handled more syncs per second and used less process CPU at
60 Hz. Against the previous Console medians, scaled capture took 15%
longer and sync-only throughput fell 13%. The median 128-commit rate
was 1% lower and the 60 Hz p99 sync time rose 6%. The capture shortcut
does not apply to scaled images.

## Nested results

Each value is the median of three runs. Ratios above 1 favor the new
Console build. Throughput uses Console divided by the comparison server.
Other ratios use the comparison server divided by Console. Lower PSS,
latency and CPU use are better.

| Workload | Previous Console | Console | Hyprland | vs previous | vs Hyprland |
| --- | ---: | ---: | ---: | ---: | ---: |
| Idle PSS, KiB | 6,548 | 6,679 | 109,840 | 0.98× | 16.45× |
| Scaled capture, µs | 709.8 | 819.18 | 16,670.45 | 0.87× | 20.35× |
| Scaled capture CPU, µs | 632.77 | 713.77 | 3,200 | 0.89× | 4.48× |
| Partial damage capture, µs | 791.05 | 730.43 | 16,675.1 | 1.08× | 22.83× |
| Partial damage capture CPU, µs | 696.97 | 648.35 | 3,733.33 | 1.07× | 5.76× |
| Full damage capture, µs | 882.6 | 792.93 | 16,656.48 | 1.11× | 21.01× |
| Full damage capture CPU, µs | 782.05 | 718.21 | 3,333.33 | 1.09× | 4.64× |
| Pointer p50, µs | 29 | 15 | 28 | 1.93× | 1.87× |
| Pointer p99, µs | 97 | 22 | 103 | 4.41× | 4.68× |
| Pointer behind 32 commits p50, µs | 97 | 54 | 258 | 1.80× | 4.78× |
| Pointer behind 32 commits p99, µs | 322 | 206 | 639 | 1.56× | 3.10× |
| 1 commit per sync, commits/s | 60,197 | 64,738 | 29,912 | 1.08× | 2.16× |
| 16 commits per sync, commits/s | 342,698 | 355,097 | 109,720 | 1.04× | 3.24× |
| 128 commits per sync, commits/s | 543,737 | 538,554 | 129,879 | 0.99× | 4.15× |
| Sync only, syncs/s | 73,955 | 64,540 | 81,559 | 0.87× | 0.79× |
| 60 Hz process CPU, % | 6.75 | 7 | 3.75 | 0.96× | 0.54× |
| 60 Hz sync p50, µs | 181.79 | 146.24 | 356.2 | 1.24× | 2.44× |
| 60 Hz sync p99, µs | 358.79 | 381.48 | 643.29 | 0.94× | 1.69× |
| Workspace reply, µs | 165.68 | 75.95 | 219.15 | 2.18× | 2.89× |
| Workspace to verified pixel, ms | 5.353 | 3.715 | 16.507 | 1.44× | 4.44× |

The same host ran other work. No benchmark builds overlapped these timed
rounds, but scheduling and CPU frequency were uncontrolled. For example,
the previous build took 673–1,866 µs for scaled capture. Pointer p50
behind 32 commits ranged from 46 to 98 µs on both Console builds.
An earlier trial during development showed lower throughput in all three
commit batches compared with the previous build. Treat small differences
and changes in tail latency as uncertain. The CSV covers only the final
three rounds with the binaries identified below.

## Where Console changed

On a 1600 × 2560 output, quarter turns now process 256 destination rows
per strip and transpose four pixels from each of four source rows at a
time. Remaining rows and columns still use bounds-checked copies. The
rotation test compares an offset region spanning two full strips and part
of a third with a per-pixel reference on odd and aligned strides.

| Rotation | Before, ms/frame | Console, ms/frame | Speedup |
| --- | ---: | ---: | ---: |
| 90° | 8.368 | 3.667 | 2.28× |
| 270° | 5.990 | 3.753 | 1.60× |

The release microbenchmark warms up for eight frames and measures 96
frames in memory per direction. The table uses medians of three runs,
in alternating order. At 90° the runs were 10.054, 8.350, 8.368 ms
before and 3.667, 3.652, 4.199 ms after. At 270° they were 5.378, 5.990,
6.235 ms before and 3.676, 3.753, 4.009 ms after. This isolates the
pixel rotation step. Actual scanout and panel refresh require hardware
measurements.

On a stable desktop, the dispatch loop can skip a repeated focus search.
The check remains conservative for pointer constraints, drags, popups,
layers and session locks. Input-region changes and button transitions
force a refresh. On a stationary pointer with 16 windows, the median
cost per call was 761.71 ns for unconditional refresh and 1.35 ns for
the dispatch check over three runs of 50,000 calls each. This compares
two paths in the same binary. A real motion event still needs hit testing.

An eligible full-size XRGB image can supply the capture buffer without
allocating an output-sized intermediate image. At 800 × 480, the old
scratch image occupied 1,536,000 bytes. Normalizing the unused byte now
takes at most 32,768 bytes of pixel scratch, a 46.9× reduction. Already
normalized pixels can be written unchanged. The estimate excludes client
buffers, the source image, scene metadata and other process memory.
The capture path still filters private surfaces before checking visibility.

For nested display, the compositor can upload an eligible deferred frame
without first rasterizing another full image. It still copies to a released
host buffer and obeys frame pacing. Composition resumes with a full repair
when needed, including on the first partial update or cursor appearance.
The subsequent repairs can be local again.

## Repeating the measurements

Run the two isolated benchmarks with the default features on Linux.

```sh
for case in benchmark_handheld_scanout_rotation benchmark_stationary_focus; do
  cargo test --release --locked -p console-compositor-service-wayland \
    --bin console-compositor-service "$case" -- --ignored --nocapture
done
```

For the cross-compositor workloads, use the [private host setup](compositor-comparison.md#how-to-repeat-the-measurements)
and [release benchmark client](../crates/console-compositor-service-wayland/README.md#comparing-with-hyprland-and-other-compositors).
Each round used a fresh virtual KWin host on a Ryzen 7 PRO 8840U with
Radeon 780M. Each compositor ran separately with one verified 800 × 480
output at scale 1 and 60 Hz. Both Console builds used the default nested
software renderer. Hyprland 0.56.2 used Dwindle with gaps, borders, rounding,
blur, shadows, animations and XWayland disabled.

Rotate the order each round. Start with Console, previous Console, Hyprland,
then move the first server to the end twice. Set `BENCH_CAPTURE_SIZE=800x480`,
`BENCH_BATCH_SAMPLES=512` and `BENCH_REFRESH_HZ=60`. On each server run
`idle`, `pointer`, `criterion-capture` and `throughput` in order, followed by
the fixed-rate and workspace checks.

- Idle PSS is the compositor's proportional share of resident memory after
  three seconds with a connected client and no test window.
- Pointer percentiles use 256 virtual motion events per case. The timer
  starts after queueing the preceding commits. Each throughput batch ends
  in one sync. The zero batch measures syncs alone.
- Each capture reads the whole output. The scaled source is 64 × 64.
  The other two cases change a 64 × 64 patch in a full-size buffer and
  declare either the patch or the entire buffer damaged. Criterion collects
  30 flat samples per case after 500 ms of warmup, targeting two seconds.
  Each CSV row reports a run mean. Process CPU per operation uses the change
  in Linux process ticks between collection and analysis divided by the
  iteration count.
- The fixed-rate client alternates two immutable full-size buffers at
  60 Hz, issuing a sync per commit. Measure 240 updates after 60 warmups.
  CPU percentages are relative to one logical core. They exclude the parent
  compositor, helpers and GPU execution.
- Switch between two workspaces containing differently colored foot windows.
  After ten warmups, verify 100 switches per server per round. Time the
  control reply and the first correct pixel at (300, 200) separately.
  The latter includes starting `grim` and capturing the pixel. Verify
  the active workspace and window count outside the timer.

### Release binary identities

| Binary | SHA-256 |
| --- | --- |
| [Previous Console](compositor-shared-work.md#release-binaries) with the input-region check | `b389c2991ba8703fe635a75c25b69566787f16254c23344409e17189174c6eef` |
| Console | `c655d38215d434bb98736052bcfc2629fbe2193848cd3867546fda1708c53f0c` |
| Common client | `a5625e4c7a059de15df50ee38fe8f574dbd0c099ccba4fe1cc5015ba1bb8d503` |
