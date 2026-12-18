# Compositor performance across the Explicit Rust fixes

The baseline was the working tree at the start of the Explicit Rust cleanup
on 18 December 2026. It already contained the earlier compositor and painting
optimizations. The candidate includes the cleanup, a change to focus checks
and a faster blend for eight-pixel groups.

Both binaries used the same compiler, build options and native CPU target.
All comparisons here ran in the same session on a ThinkPad T14 with a
Ryzen 7 PRO 8840U and Radeon 780M. The machine was on AC. The platform
profile, CPU governor and energy preference reported `performance`, with
a maximum frequency of 5,134,889 kHz. Battery runs, other power profiles,
setup probes and timings concurrent with builds are excluded.

## Repeatable comparison

The [Rust runner](../crates/console-compositor-service-wayland/README.md#comparing-two-console-builds)
used the same Wayland client for both builds on private sockets. It pinned
the workloads to logical CPUs 4 and 6, discarded one warmup pair and
alternated the order over 36 pairs. Each throughput run used 4,096
batches per size. Each UI mode made 1,024 updates per run. The p99 is computed
within each run. Timing ends when the nested host sees the expected
pixel. Physical display latency and direct KMS scanout were outside the test.

```sh
just bench-compositor compare before verified --cpus 4,6 --pairs 36
```

The [summary](compositor-paired-summary.csv) reports separate medians for
each build, the median percentage change within pairs, and per-metric
95% intervals. The [observations](compositor-paired-samples.csv) preserve
the pairs. Higher rates and lower times are better. The default margin
is 3%. An uncertain result leaves room for a change that matters.

Stationary focus took 16.5% less time. Median paired changes in commit
rate were −0.07%, +0.72% and +0.73% for batches of 1, 16 and 128.
The interval for 128 commits stayed within the margin. The other two
were wider. Both rotation directions took less time, but the intervals
included improvements smaller than 3%.

No metric showed a confirmed slowdown. Eleven of the thirteen metrics
were uncertain under the 3% rule, so the runner returned status 2. In
particular, the median paired change in retained UI p99 was +8.15%,
with a 95% interval from −6.44% to +19.60%. These measurements cannot
rule out a tail latency regression.

An earlier [24-pair run](compositor-paired-64-summary.csv) used the same
two CPUs and 64 UI updates per mode. Its p99 picked out the slowest
update. The [original samples](compositor-paired-64-samples.csv) are kept
separate. Increasing the workload to 1,024 updates makes p99 less sensitive
to a single interruption, though scheduling still affects the results.

## Additional workloads and sensitivity to scheduling

The [additional measurements](compositor-explicit-rust.csv) use the same
server and render binaries. This table reports percentage changes between
medians. Each sample column lists the observations in matching order.
The runs used normal scheduling unless marked `fixed CPU`, where both
members of each pair shared a single logical CPU. These results are kept
separate from the two-core comparison.

* Translucent window composition fell from 506 to 295 microseconds across
  four fixed-core pairs. The two unpinned pairs also showed a 42% reduction.
  A block of eight pixels with nonzero alpha can now be written together.
  A transparent pixel still preserves the destination. Reference tests
  compare the blend with the scalar implementation.
* The accelerated single-image workload took 3.5% to 4.2% less time for
  premultiplied images and about 2.2% less for opaque images across 24
  pairs. Each sample combines two timings per row pitch, each over 96
  frames. This workload opens Vulkan but can draw a full-size image on
  the CPU. The pixel bytes are opaque even in the premultiplied case.
  Separate tests compare clipped and transformed Vulkan output with
  software rendering.
* At 2.5× scale, retained panel feedback took 0.06% longer and the full
  shared-memory update took 3.64% longer. At 1× both were faster. The
  panel and picture painting measurements are Criterion point estimates
  in microseconds, with only two pairs per configuration.
* Unpinned single-commit throughput fell 5.25% over 60 short pairs of
  512 batches and 1.55% over 24 pairs of 4,096 batches. The difference
  between workload lengths is one reason the repeatable comparison
  fixes the batch count and CPU set.
