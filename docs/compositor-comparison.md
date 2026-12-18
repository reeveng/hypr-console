# Console and Hyprland on a nested Wayland desktop

This is the original baseline. The [follow-up benchmark](compositor-optimization.md)
compares this binary, the updated compositor and Hyprland in fresh sessions.

Measured 16 December 2026. **Console handled the core desktop actions we
tried, used less memory and returned captures faster. Hyprland acknowledged
client updates faster and paced continuous redraws much better.** For a
default gaming session I would keep Hyprland until we measure native
presentation and address the client compatibility gaps below.

## Speed and resource use

Each value is the median of five runs per server. For percentiles, each run
contributes its own percentile. The [per-run data](compositor-comparison.csv)
includes tail latencies. CPU is compositor process time as a percentage of
one logical core. Memory excludes the shell, host, client and separate GPU
allocations.

| Workload | Console | Hyprland 0.56.2 |
| --- | ---: | ---: |
| Idle proportional memory (PSS) | 5.8 MiB | 106.7 MiB |
| Idle resident memory (RSS) | 8.6 MiB | 165.8 MiB |
| 800 × 480 update at 60 Hz, sync p50 / p95 | 1.17 / 1.85 ms | 0.46 / 1.11 ms |
| CPU at that fixed update rate | 7.75% | 7.25% |
| Workspace switch to control reply, p50 | 0.091 ms | 0.222 ms |
| Workspace switch to correct captured pixel, p50 / p95 | 8.18 / 10.16 ms | 16.42 / 17.23 ms |
| Commit and full-output readback, p50 | 2.84 ms | 13.79 ms |
| Repeated full-output readback | 488 MiB/s | 88 MiB/s |
| Continuous redraw, median callback interval | 0.75 ms | 16.67 ms |
| CPU during continuous redraw | 95.4% | 3.5% |
| Callback interval with one capture between frames | 2.94 ms | 33.34 ms |

Both servers acknowledged all 1,200 timed full-size commits within 16.67 ms
each. A sync reply confirms the server processed the request. Actual display
presentation happens separately. The three-second idle samples on both
servers were below the CPU tick resolution.

All 500 measured workspace switches per server produced the expected color
on the first capture and the correct workspace state. Console's run medians
varied from 4.21 to 19.09 ms, compared with 16.31 to 16.58 ms on Hyprland.
Console was slower in one pair. This measures when software could retrieve
the new image. A physical panel may still be showing the previous frame.

**Frame pacing is the first issue to investigate.** When the client submits
again immediately after a callback, Console allows much more work than a
60 Hz output can display. The client therefore drives the nested compositor
close to a full CPU core. At a fixed 60 updates/s the CPU measurements were
close. Check the [nested presentation and callback path](../crates/console-compositor-service-wayland/src/main.rs#L699)
against host frame availability before drawing conclusions about power use.
The native KMS path has separate scheduling.

### Small updates under load

The repository benchmark damages a 64 × 64 shared-memory surface and waits
for one Wayland sync reply per batch. These are commits per second. A server
can combine many commits into one painted frame.

| Commits per batch | Console commits/s | Hyprland commits/s | Console p99 batch | Hyprland p99 batch |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 1,023 | 26,793 | 2.03 ms | 0.09 ms |
| 16 | 15,997 | 81,851 | 2.12 ms | 0.61 ms |
| 128 | 76,861 | 88,994 | 3.03 ms | 2.43 ms |

Hyprland's lead was largest with a sync after every commit. Console normally
calls `present()` before the final `flush_clients()` in its
[event loop](../crates/console-compositor-service-wayland/src/main.rs#L476).
Profile the cost of painting before replying, especially when updates can be
combined. The timing alone cannot isolate that cost.

## Test conditions and limits

- AMD Ryzen 7 PRO 8840U with Radeon 780M, Linux 7.2.11-arch1-1,
  KWin 6.8.1 virtual host, one verified 800 × 480 output at 60 Hz and scale 1.
  Both ran nested, one at a time. Console used its software nested path and
  Hyprland used its GPU renderer. Native Vulkan/KMS performance, game FPS,
  input-to-light latency and battery life remain open questions.
- Console was the default-feature release build of
  `console-compositor-service-wayland` from the working tree based on
  `0625832e`, including local changes. The tree was being edited during the
  comparison. The benchmarked service's SHA-256 was
  `9c64ac2ef6870b4915e76dd555440279838b1248f44266981bd794a3027f60fd`.
  Hyprland was the installed release at `efb50993` with Aquamarine 0.15.1.
- Each workload used five fresh sessions per server, varying the order.
  Background load varied, particularly between the first three runs and the
  final two. At batch size 1, Console ranged from 613 to 2,279 commits/s and
  Hyprland from 9,310 to 61,010. Treat small differences cautiously.
- A native comparison on the same panel should measure page-flip intervals,
  missed refreshes and input-to-light at 144 Hz with the same game, power
  profile and display settings. Repeat during capture and check direct
  scanout eligibility. The 144 Hz frame budget is 6.94 ms.

## What works

I ran the same two-window sequence on each server with Foot 1.28.0 and checked
the compositor's window state after each action. Both tiled two 400 × 480
windows, made the focused one fullscreen, restored the split, floated it,
pinned it across a switch to workspace 2, unpinned it, moved it back to
workspace 1 with focus, retiled it and closed it. Both expanded the remaining
window to fill the output. Default floating geometry differed.

| Area | Evidence and limits |
| --- | --- |
| Controller actions | All five [action families](../crates/console-compositor/src/lib.rs#L1336) have [Console handlers](../crates/console-compositor/src/native.rs#L624). These cover workspace navigation with or without a window, directional focus, tile manipulation, close and fullscreen. Tile operations include swap, resize, placement, promotion to root and split toggle. This is a code check. Individual gamepad chords and external programs were outside the test. |
| Desktop workflows | The release integration suite passed 63 tests with 7 opt-in cases skipped in the normal run. Coverage includes named scratchpads, drop beside a window, workspace moves between virtual outputs, clipboard and drag-and-drop, shortcut delivery, keyboard layouts, capture, session locking, touch routing and pointer constraints. See the [integration tests](../crates/console-compositor-service-wayland/tests/support/integration.rs) and [protocol tests](../crates/console-compositor-service-wayland/tests/the_compositor.rs). |
| X11 | In a separate Console run with XWayland enabled, Xmessage tiled alongside Foot. Console accepted focus, expanded Xmessage to 800 × 480 and closed it. Foot remained open. [X11 limitations](../crates/console-compositor-service-wayland/README.md#xwayland) include separate clipboard and drag-and-drop selections, complex menus and game-specific pointer grabs. |
| Window management differences | The [Console adapter](../crates/console-compositor/src/native/actions.rs) collapses maximized and full fullscreen requests into one toggle. It maps selected Dwindle messages. There is no equivalent in the [command set](../crates/console-compositor-commands/src/lib.rs) for Hyprland's [tabbed groups](https://wiki.hypr.land/configuring/core/dispatchers/) or its [other layouts](https://wiki.hypr.land/configuring/layouts/). |
| Configuration | Console offers JSON configuration, exact window rules, named external scripts and versioned control messages. Hyprland Lua configs, plugins, animation and blur settings, and gesture bindings need separate implementations. The installed Hyprland Lua API is listed in `/usr/share/hypr/stubs/hl.meta.lua`. |

### What applications see

A Wayland registry query from a regular client found **25 distinct interfaces
on Console and 69 on Hyprland** in the nested sessions. All 25 Console names
also appeared on Hyprland. The count includes vendor-specific protocols and
depends on backend and client privileges. It cannot measure feature coverage
as a percentage.

- Both advertised layer shell, fractional scale, screencopy, image copy
  capture, session locking, idle inhibition, relative pointers and pointer
  constraints. Advertised versions differed for XDG shell (3 vs 7), seat
  (5 vs 9), compositor (4 vs 6), shared memory (1 vs 2) and color management
  (1 vs 3), with Console listed first.
- Only Hyprland advertised primary selection, XDG activation, pointer
  gestures, tablet input, text input v3 and input method v2 in these runs.
  Foot reported IME disabled on Console, used client-side decorations and
  lacked primary selection. Regular clipboard paste and keyboard layout
  switching are separate features.
- Console's [native DRM/KMS backend](../crates/console-compositor-service-wayland/README.md#linux-drmkms)
  has separate paths for Vulkan, DMA-BUF import, explicit sync and eligible
  fullscreen direct scanout. Nested mode does not exercise them. Hardware
  HDR, VRR, multi-monitor hotplug and suspend/resume remain unverified here.

## How to repeat the measurements

Build the [existing benchmark](../crates/console-compositor-service-wayland/tests/support/benchmark.rs)
with the following command.

```sh
cargo test --release --locked -p console-compositor-service-wayland --test the_compositor --no-run
```

Use a private runtime directory and D-Bus session. Run one server at a time
inside `kwin_wayland --virtual --width 800 --height 480`. Force the child window
to 800 × 480 without decorations using a KWin size rule. Check the actual
output with Console's `outputs` request or `hyprctl -j monitors` before each
run. A requested mode alone sometimes produced 1280 × 720 or no output.
Discard unmatched setups before measuring. Use Dwindle, scale 1, zero gaps
and borders, no wallpaper, animations, rounding, shadows, blur or XWayland.
Run each mode against the child's absolute socket path.

```sh
export BENCH_WAYLAND_SOCKET="${child_socket:?set the private child socket path}"
export BENCH_REFRESH_HZ=60 BENCH_CAPTURE_SIZE=800x480 BENCH_BATCH_SAMPLES=512
for mode in idle throughput paced capture-throughput capture
do
  BENCH_WAYLAND_MODE="$mode" cargo test --release --locked \
    -p console-compositor-service-wayland --test the_compositor \
    compare_wayland_compositors -- --ignored --nocapture
done
```

Two supplemental probes used Python's standard library outside the repository.

1. For equal update rates, alternate two immutable 800 × 480 XRGB8888 shared
   memory buffers. Schedule commits at 60 Hz against a monotonic clock with
   full damage and one `wl_display.sync` per commit. Skip 60 warm-up commits
   and time 240. Compute compositor CPU from user and system ticks in
   `/proc/PID/stat` over the same four seconds.
2. Run one Foot window per workspace with backgrounds `cc2222` and `2222cc`.
   Alternate workspaces 1 and 2 over a fresh local socket per command using
   Console's `switch_workspace` datagram or Hyprland's `/dispatch hl.dsp.focus`
   stream request. Time through the reply and then through the correct pixel
   returned by `grim -t ppm -g '300,200 1x1' -`. Verify the active workspace
   and its window count after every capture. Skip 10 warm-ups and measure 100
   switches. The second timing includes starting grim and reading the image.
