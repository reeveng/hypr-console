# Measuring the native desktop in Power Saver

Use the same machine, battery or AC state, monitor, refresh rate, scaling,
cursor theme, window placement and compositor configuration for each pair.
Start both builds with the desktop manifest's Vulkan feature. Confirm that
the active session uses native KMS. Do not start a second compositor on
the active seat. Leave Power Saver selected throughout the series.

## Recording a workload

Run `just bench-compositor --help` before measuring to build the observer.
Set `pid` to the process ID of the running `console-compositor-service`.
Use a distinct label for each build. Start one command per trial while
performing the corresponding activity. The observer never generates input,
changes the profile or launches a build.

```sh
just bench-compositor native baseline "$pid" idle 60
just bench-compositor native baseline "$pid" typing 60
just bench-compositor native baseline "$pid" scrolling 60
just bench-compositor native baseline "$pid" video 60
just bench-compositor native baseline "$pid" compilation 60
```

| Trial | Keep constant |
| --- | --- |
| Idle | Stationary pointer, blank editor and no animated clients |
| Typing | Same editor, text, key repeat rate and window geometry |
| Scrolling | Same local page, viewport and scroll pattern |
| Video | Same local clip, player, timestamp, resolution and window size. Record fullscreen direct scanout separately |
| Compilation | Same build inputs, cache state, job count and CPU placement. Repeat the typing pattern while the build runs |

Repeat the five trials on both sides of each change. Alternate which
build goes first and record at least three pairs. Keep separate results
for damage handling, resident sources, direct output, deferred submission
and scheduling when those builds are available. Record which paths are
active and any fallback diagnostics alongside the reports.

Each accepted trial writes a timestamped JSON file in
`target/compositor-benchmarks/NAME/`. It records the running executable's
SHA-256, CPU settings and one cumulative reading per second. The observer
checks `powerprofilesctl get` at both ends, checks the native command line,
and rejects changes in process identity, CPU availability or sampled
power settings. A rejected run produces no measurements.

Divide process CPU ticks by ticks per second to obtain CPU seconds. Divide
by elapsed seconds for the fraction of one logical CPU. Compare main
thread running time, runnable wait and timeslices separately. Linux can
report zero runnable wait when scheduler accounting is disabled. Collect
client presentation feedback alongside the observer for median and p99
frame intervals and missed refreshes. CPU counters alone cannot establish
input latency or smooth presentation.

## Offscreen checks

These checks exercise DMA import, clipped composition and writing into
a private DRM buffer. They do not change the active display mode or
measure desktop performance.

```sh
cargo test --locked -p console-operating-system-linux-vulkan -- --ignored --test-threads=1
cargo test --locked -p console-operating-system-linux-display --features kms,vulkan vulkan_writes_a_private_dumb_buffer -- --ignored
cargo test --locked -p console-compositor-wayland-desktop --features vulkan vulkan_matches -- --ignored
```
