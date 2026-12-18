# Console frame transfers on battery power

17 December 2026 · [Measurements](compositor-transfers.csv) · [Earlier three-round comparison](compositor-frame-costs.md)

**At 60 Hz, Console used 6.25% of one CPU core, down from 8.00% in
the previous build.** Hyprland used 8.25%. Console cut scaled capture
time by 8.5% and scaled capture CPU time by 9.4% compared with the
previous build. Idle process memory was the only measure to reach
10× against Hyprland in this run.

Sync-only throughput remains a weak point. It rose just 0.5% and
trailed Hyprland by 21%. Hyprland also led by 1 µs on median unloaded
pointer delivery and by 0.9% on single-commit throughput. Compared
with the previous Console build, 60 Hz p99 sync time rose 30% and
workspace-to-pixel time rose 10%. All 300 timed workspace switches
showed the correct pixel on the first attempt.

The machine was discharging at low charge with AMD P-State energy
preference set to `power`. Only one round ran. Use the paired results
as preliminary observations. CPU frequency and scheduling varied,
and the fixed server order may have affected the results. The earlier
measurements used different conditions. This comparison measures
nested desktop workloads. It does not establish battery life, gaming
FPS, physical input latency or native KMS performance.

## Measurements

Ratios above 1 favor the new Console build. For throughput the numerator
is Console. For time, CPU use and memory the numerator is the comparison
server. A sync is a protocol round trip. A capture can finish before
presentation, and a commit count does not measure displayed frames.

| Workload | Previous Console | Console | Hyprland | vs previous | vs Hyprland |
| --- | ---: | ---: | ---: | ---: | ---: |
| Idle PSS, KiB | 6,119 | 6,461 | 109,769 | 0.95× | 16.99× |
| Scaled capture, µs | 2,328.86 | 2,132.03 | 16,659.72 | 1.09× | 7.81× |
| Scaled capture CPU, µs | 2,057.47 | 1,864.58 | 4,400 | 1.10× | 2.36× |
| Partial damage capture, µs | 2,272.01 | 2,359.68 | 16,661.14 | 0.96× | 7.06× |
| Partial damage capture CPU, µs | 2,035.71 | 2,111.11 | 4,466.67 | 0.96× | 2.12× |
| Full damage capture, µs | 2,360.74 | 2,390.01 | 16,666.86 | 0.99× | 6.97× |
| Full damage capture CPU, µs | 2,095.24 | 2,126.44 | 5,583.33 | 0.99× | 2.63× |
| Pointer p50, µs | 46 | 38 | 37 | 1.21× | 0.97× |
| Pointer p99, µs | 201 | 194 | 220 | 1.04× | 1.13× |
| Pointer behind 32 commits p50, µs | 138 | 106 | 236 | 1.30× | 2.23× |
| Pointer behind 32 commits p99, µs | 551 | 546 | 697 | 1.01× | 1.28× |
| 1 commit per sync, commits/s | 19,332 | 18,841 | 19,015 | 0.97× | 0.99× |
| 16 commits per sync, commits/s | 129,949 | 147,721 | 64,943 | 1.14× | 2.27× |
| 128 commits per sync, commits/s | 184,202 | 202,032 | 81,463 | 1.10× | 2.48× |
| Sync only, syncs/s | 22,784 | 22,901 | 28,976 | 1.01× | 0.79× |
| 60 Hz process CPU, % | 8 | 6.25 | 8.25 | 1.28× | 1.32× |
| 60 Hz sync p50, µs | 208.61 | 224.28 | 567.08 | 0.93× | 2.53× |
| 60 Hz sync p99, µs | 335.52 | 437.67 | 832.76 | 0.77× | 1.90× |
| Workspace reply, µs | 157.37 | 252.02 | 378.65 | 0.62× | 1.50× |
| Workspace to verified pixel, ms | 5.898 | 6.512 | 16.238 | 0.91× | 2.49× |

## What changed

- A single opaque window can now go from guest shared memory to a
  released XRGB host buffer with one positioned kernel copy. This needs
  a full, packed sRGB replacement that covers the output without scaling,
  cropping, transforms, borders, a cursor or color adjustments. A short
  or unsupported transfer falls back to the existing renderer.
- The guest can reuse its storage after release. Console holds a descriptor
  for the submitted host pixels until another full replacement supersedes
  them or a screenshot, partial update or composition needs them.
  The screenshot path still normalizes unused XRGB bytes.
- For a scaled full-output capture of one opaque image, Console samples
  into bands of at most 128 KiB. At 800 × 480 this requires 128,000 bytes
  of pixel scratch instead of 1,536,000. Each band keeps the sampling
  origin of the entire image. Padded targets use the general renderer.
- Nested dispatch can flush replies on an already current desktop even
  when a request leaves the image unchanged. This happens after window
  configuration, input focus and clipboard processing, before presentation
  and idle housekeeping.

## Repeating this round

Follow the [frame cost procedure](compositor-frame-costs.md#repeating-the-measurements)
with `BENCH_BATCH_SAMPLES=4096` for all servers. Run the new Console,
the previous Console and Hyprland 0.56.2 in that order. Use the same
release client and a fresh 800 × 480 virtual KWin host at scale 1, 60 Hz.
The paired Console builds both use the default nested software renderer.
The CPU percentages cover the compositor process and exclude GPU time,
the parent compositor and the test client.

| Binary | SHA-256 |
| --- | --- |
| Console | `b40248873d05c685bc9ed38054e2fd0934acd733e8dc3985ab25b5ba4b763534` |
| Previous Console | `c655d38215d434bb98736052bcfc2629fbe2193848cd3867546fda1708c53f0c` |
| Common client | `a5625e4c7a059de15df50ee38fe8f574dbd0c099ccba4fe1cc5015ba1bb8d503` |
