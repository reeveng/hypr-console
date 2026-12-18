# Compositor and panel measurements on battery

18 December 2026 · [Observations by build](compositor-low-power.csv)

The largest change was painting a translucent picture that fills a cleared
frame. At 1× the painter can premultiply straight into the destination.
At other scales it filters all four premultiplied channels with the shared
bilinear scaler. This avoids drawing a textured path for every pixel.
Cropped pictures, existing content and nonrectangular shapes keep their
blending and clipping paths.

## Measurement conditions

All timings below come from one session on the ThinkPad T14 with a Ryzen 7
PRO 8840U and Radeon 780M. The original executable for each workload was
saved before editing the working tree and rerun alongside its replacement.
The laptop ran on battery with the low-power platform profile, powersave
governor, power energy preference and 3,301,000 kHz maximum frequency.
The runner checked those settings before, during and after each job. The
frequency limit allows clock speeds to vary. Background activity, memory
bandwidth and temperature can still affect small differences.

The measurements were taken as each change landed. The final cleanup
split the padded-row helper and tests and simplified eligibility checks.
The pixel comparisons and regression tests were repeated after cleanup.

| Workload | Original | Updated |
| --- | ---: | ---: |
| Padded translucent picture at 1× | 11.045 ms | 0.262 ms |
| Padded translucent picture at 1.5× | 49.373 ms | 2.647 ms |
| Padded translucent picture at 2.5× | 136.490 ms | 5.112 ms |
| Opaque picture at 1× | 0.267 ms | 0.253 ms |
| Opaque picture at 1.5× | 2.491 ms | 2.586 ms |
| Rotation by 90° | 4.131 ms | 3.647 ms |
| Rotation by 270° | 4.024 ms | 3.185 ms |

The picture source was 1280×800. The 1.5× benchmark scales that source to
1920×1200. The desktop itself was running at **1×**. Picture timings are
Criterion point estimates over 15 samples. A 60 Hz frame has 16.67 ms for
all work, including composition and presentation. A single paint timing
cannot predict the desktop frame rate.

Rotation used upright buffers and a simulated 1600×2560 scanout in memory.
A 1280-row strip covers the destination in two passes. The table shows
medians over three runs per build, each with eight warmups and 96 measured
frames per direction. The first pair was slower for both builds. Small
retained updates showed no consistent improvement. The unrotated window
redraw median rose from 0.514 to 0.601 ms, with substantial run-to-run
variation. Testing native scanout, hardware planes, missed flips, and
latency through a physical Legion Go panel still requires that device.

## Panel and Wayland work

| Workload | Original | Updated |
| --- | ---: | ---: |
| Panel rebuild at 1× | 190 µs | 141 µs |
| Panel rebuild at 2.5× | 1.674 ms | 0.614 ms |
| Repeated full draw from retained background at 2.5× | 774 µs | 681 µs |
| Small shared-memory update at 2.5× | 15.66 µs | 16.14 µs |
| Headless syncs per second | 15,669 | 23,699 |
| Single commits per second | 14,555 | 19,466 |
| Commits per second in batches of 128 | 111,869 | 132,926 |
| Median pointer latency behind 32 commits | 186 µs | 169 µs |

The first panel paint saves just the background beneath the indicator.
A move restores that rectangle before saving the next one so overlapping
strokes cannot accumulate. A repeated full submission of the same scene
promotes it to a whole-panel cache. Rebuilds benefited most. Uploading a
small change to shared memory remained about the same cost. The panel
figures are Criterion point estimates over 50 samples.

Headless dispatch skips listener and control work only when the Wayland
display is the sole ready descriptor. Clipboard watchers still run, and
all descriptor combinations with other activity retain the general path.
The same client exercised both servers over private sockets, with 4,096
batches per size and 256 pointer samples per load. The table gives the
median of three runs per build.

On the updated build, the synthetic stateful list test took a median
3.128 ms for full redraws and 0.825 ms for retained dirty rows from input
to the test host receiving the expected pixel. Of 64 retained updates,
13 exceeded 1 ms and the p95 was 1.729 ms. This compares two existing modes
of the same build. The host offers neither fractional scaling nor
presentation timestamps.

## What reached the output

The active Hyprland display reported eDP-1 at 1920×1200, scale 1, normal
transform and 60.003 Hz. A separate nested Hyprland session with effects
disabled and a Console headless output were both configured at 1920×1200
and 100%. Each received the same undecorated XRGB8888 Wayland buffer.
For linear pixel index i, blue used the low byte, green the next byte,
and red the low byte of (i >> 16) XOR (73 × i). Each pixel was unique.
Both PPM captures matched all 6,912,000 reference RGB bytes.

This verifies 1× pixel mapping through capture. Fonts, color management,
fractional resampling and the physical panel were outside this test.
The image regression test requires exact same-size conversion and allows
one 8-bit channel step against the reference rasterizer when scaling.

## Vulkan staging and simple scenes

These comparisons use the same session and the renderer immediately before
each shortcut. They measure drawing into host memory at 1920×1200, with
two blocks of 96 frames per pitch after eight warmups. Each range gives
the two block means for tightly packed rows. Padded results are in the CSV.

| Scene | Before shortcut | After shortcut |
| --- | ---: | ---: |
| Clear only | 24.23–32.58 ms | 0.178–0.181 ms |
| One opaque image | 22.80–34.96 ms | 1.056–1.075 ms |
| One premultiplied image | 22.56–36.88 ms | 1.864–1.882 ms |

A clear or a single untransformed, uncropped, output-sized image can be
drawn directly into the checked output rows. Premultiplied images require
the clear before blending. The format benchmark uses fully opaque white
pixels in both formats. Separate pixel tests cover partial and zero alpha,
clipped regions, padding, reflections and rotations. For scenes still using
Vulkan, tightly packed little-endian output skips an intermediate host
copy. The single-image numbers quantify bypassing GPU work. Complex scenes
still incur GPU staging costs.

A separate nested test ran vkcube under a private 800×480 virtual KWin
display at 60 Hz. For 180 FIFO frames, median compositor CPU was 0.40 s
original, 0.38 s updated, and 0.99 s in a discarded experiment reusing
the previous imported frame allocation. All three took about 3 s of wall
time. For 1,800 mailbox submissions, median wall time went from 0.366 to
0.417 s and CPU from 0.08 to 0.10 s. The runs overlap, so the results
give no evidence of a general presentation speedup. Mailbox submissions
can replace pending frames. The CSV labels FIFO as mode 2, mailbox as
mode 1 and the discarded experiment as reuse. This test exercises nested
buffer import. The single-image shortcuts above run in the output renderer.

## Repeating the measurements

Build both versions first, keep the executables separate and finish all
compilation before starting the timer. Record the platform profile, AC
status, scaling governor, energy preference and frequency cap throughout.
Repeat both sides after any change. For the two-build, three-round comparisons,
the execution order was original, updated, updated, original, original,
updated. The CSV keeps each build’s observations in run order. Criterion
rows contain a single estimate per build. For the throughput command,
set `socket` to the private test compositor’s Wayland socket. Run again
with `BENCH_WAYLAND_MODE=pointer` for pointer measurements.

```sh
cargo bench --offline --locked -p console-draw-painting --bench picture_painting -- --noplot --discard-baseline --warm-up-time 0.5 --measurement-time 2 --sample-size 15
cargo test --release --offline --locked -p console-panel-user-interface --lib benchmark_panel_feedback -- --ignored --nocapture
cargo test --release --offline --locked -p console-compositor-service-wayland --bin console-compositor-service benchmark_handheld_scanout_rotation benchmark_retained_ benchmark_window_composition -- --ignored --nocapture --test-threads=1
BENCH_WAYLAND_SOCKET="$socket" BENCH_WAYLAND_MODE=throughput BENCH_BATCH_SAMPLES=4096 cargo test --release --offline --locked -p console-compositor-service-wayland --test the_compositor compare_wayland_compositors -- --ignored --nocapture
cargo test --release --offline --locked -p console-compositor-service-wayland --test the_compositor benchmark_stateful_ui_feedback -- --ignored --nocapture
cargo test --release --offline --locked -p console-compositor-service-wayland --features vulkan --bin console-compositor-service benchmark_vulkan_readback vulkan_matches -- --ignored --nocapture --test-threads=1
```

## Useful comparisons

[OpenCode 2.6.0](https://opencode.ai/changelog/v2.6.0) describes its
move from Electron to Rune. Console already uses Rust. The relevant
[Rune test workflow](https://github.com/anomalyco/rune) drives scripted
input and checks rendered output headlessly. That approach caught the
software clear writing beyond the declared frame in this session.

On the handheld, the next comparison is [Gamescope’s direct flips](https://github.com/ValveSoftware/gamescope/blob/master/README.md)
and [KWin’s overlay planes](https://planet.kde.org/xavers-blog-2025-10-23-more-kms-offloading-with-overlay-planes/).
Measure how often hardware accepts the complete scene, including the
cursor and notifications. Compare input-to-flip latency, rejected plane
assignments and power draw with the fallback renderer at the same refresh
rate and power profile.
