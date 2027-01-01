# Panel updates and rendering

See [Measuring button response](interaction-budget.md) for presentation latency, loaded trials and snapshot comparisons.

The panel loop in [surface.rs](../../crates/console-panel-user-interface/src/surface.rs)
checks surface readiness, measures the target and prepares the page.
A rebuild creates a fresh list of shapes and input targets. The
[scene](../../crates/console-panel-user-interface/src/surface/scene.rs)
selects the visible range from [row geometry](../../crates/console-panel-user-interface/src/surface/rows.rs).
Each [row](../../crates/console-panel-user-interface/src/surface/row.rs)
uses [label measurements](../../crates/console-panel-user-interface/src/surface/measurement.rs)
to place its content. [Painting](../../crates/console-panel-user-interface/src/surface/painting.rs)
submits the result. The immediate-mode drawing path has no budget observer.

A page can still be waiting for rows while the user moves the pointer or
a task changes. The following decisions compose within a turn.

| Owner | Inputs | Decision and work |
| --- | --- | --- |
| [RowRefresh](../../crates/console-panel-user-interface/src/surface/refresh.rs) | Current page, invalidation, reply on the current channel | Read fixed or immediate rows locally. Schedule computed rows through the injected reader. Only accepted replies may install rows and run their callback. |
| [TaskRows](../../crates/console-panel-user-interface/src/tasks.rs) | Tracked rows, task revision and running commands | Skip the actor when the revision is current. Changing a wrapped row invalidates layout. A changed fixed-height row needs new content and hit targets but keeps its row geometry. |
| [Redraw](../../crates/console-panel-user-interface/src/surface/redraw.rs) and [Frame](../../crates/console-panel-user-interface/src/frame_target.rs) | Content changes, hover, palette, prior marker, target and shapes | Choose idle, marker feedback or a scene rebuild. The frame machine requests presentation when the target or pixels change. The driver commits the target after a successful submission. |
| [Presentation](../../crates/console-panel-user-interface/src/surface/presentation.rs) | Page entry, target, pointer, last reported input | Preserve hit targets for marker feedback. Install rebuilt hit targets even when the shape list is unchanged. Record the scroll position and current press count only once rows are available. |
| [Media layer](../../crates/console-panel-user-interface/src/surface/media.rs) | Old and new placement, zoomed path, DMA-BUF support, producer reply | Redirect the producer using an injected layer service. Retire the old layer at most once. |
| [Input](../../crates/console-panel-user-interface/src/surface/input.rs) | Accessibility, animation, wakeup, close, pending rows | Rebuild before waiting when animation invalidates a scene. Honor close before accessibility actions and ordinary input. |

### When to remove a media layer

The producer gets a path only for a moving picture that the compositor can
import. Zoom disables the device layer for the matching picture. The CPU
path handles the zoomed viewport. A different picture's zoom has no effect.

| Placement | Producer keeps the frame | Producer retires the frame |
| --- | --- | --- |
| Unchanged | Set target | Set target, then clear |
| Changed | Clear, then set target | Clear, then set target |

The order preserves the previous placement until the driver knows it must
go. The producer may drop its own frame even after the surface cleared its
layer. The second release requires no further Wayland work.

## Which listing wins

The existing [refresh machine](../../crates/console-core-state-machine-refresh/src/refresh.rs)
uses `Publish::Latest` for panels. Apply an invalidation before a completion
observed on the same wakeup. A request that must wait for the first frame
enters the same driver after presentation.

| Starting state | Refresh | Reply | Lost sender | Leave page |
| --- | --- | --- | --- | --- |
| Idle | Schedule a read | No active receiver | No active receiver | Idle |
| Reading | Remember one follow-up | Install and finish | End loading, keep current rows | Drop receiver |
| Follow-up pending | Keep one follow-up | Discard and read again | Read again | Drop receiver |

A fresh receiver identifies each operation. A late reply from another page
has no route into the new page. Submitting work can fail, which drops the
sender and wakes the loop. There is no timer-based retry.

## What survives a frame

* A [palette snapshot](../../crates/console-device-palette/src/lib.rs) pairs the exact
  saved settings with resolved colors. An explicit default and absent settings
  can select different sources. An idle turn skips the settings read.
* The visible row cache owns label data, button faces and measurements.
  It never owns a page handler. A stable key allows a row to move. A width
  or label change requires measurement even if the key survives. The last
  step of placement evicts entries unused by that frame.
* The [text system](../../crates/console-draw-painting/src/text.rs) owns a
  fixed table of 256 logical layouts on each drawing thread. Normal runs
  up to 256 UTF-8 bytes qualify. A slot lookup checks the full text, font,
  weight and width. A collision causes a miss. Device scale belongs to
  glyph rasterization. Installing another font catalogue replaces the table.
* A layout miss can reuse up to eight recent sets of font metrics by
  resolved family name, height, weight and style. The painter also enables
  [word reuse](../../crates/console-core-text-layout/src/words.rs)
  within the drawing thread's font catalogue. It stores up to 128 complete
  shaping runs of at most 32 UTF-8 bytes and 32 glyphs each. Both caches
  skip family names longer than 128 bytes. Rich spans and custom font
  features bypass word reuse. Each lookup checks the full text, attributes
  and direction. Cluster offsets are relative to the word so the same word
  can appear at different byte offsets. Line breaking still uses the
  actual width. Changing the catalogue discards both caches.
* A [truncated label](../../crates/console-panel-user-interface/src/surface/labels.rs)
  copies just the first wrapped line before appending the ellipsis.
  The text engine still lays out the run and verifies the shortened width.
* [Pointer feedback](../../crates/console-panel-user-interface/src/surface/feedback.rs)
  needs a retained background with a valid marker boundary. Submit the old
  and new rectangles in one paint. The retained surface validates both
  before painting, merges aligned touching bands and keeps distant
  rectangles separate through spare repair and Wayland damage reporting.
  Repairs spanning three independent rectangles use their bounding box.
  Fall back to a full paint when the device geometry,
  clip, or retained storage cannot support that update. A palette change
  always upgrades marker work to a scene rebuild.
* The [compositor](../../crates/console-compositor-wayland-desktop/src/desktop/scene_damage.rs)
  uses the same [pixel regions](../../crates/console-core-geometry-rectangle/src/regions.rs)
  as the client. A matching shared-memory frame can refresh two bands with
  two positioned reads. Narrower regions read just the affected spans on
  each row. A short read discards the incomplete frame. A new size or
  format requires a full read.
  The compositor projects each band independently when it has the previous
  revision at the same placement with no crop or transform. Each output
  builds one display list for revision tracking and replays it for both
  clips. Nested presentation reports both rectangles to its host. KMS
  tracks missed changes separately for each scanout buffer. A stationary
  cursor in the gap retains its saved background.

## Lessons from other renderers

[Blood's frame tests](https://github.com/anomalyco/blood/blob/302a713fa5f2be6814dbee75008f804f0eb3289a/pkg/ui/slab_tests.blood#L83-L146)
check phases and warm allocations separately. Its
[text measurement cache](https://github.com/anomalyco/blood/blob/302a713fa5f2be6814dbee75008f804f0eb3289a/pkg/ui/text/measure_cache.blood)
and [Ghostty's text renderer](https://github.com/ghostty-org/ghostty/blob/dfee099cf7a4b4f229bc9ecb1a258bc36c6f2a52/src/renderer/generic.zig#L3027)
suggest a useful local test. Count layout builds through measurement, wrapping,
ink bounds and paint. A short label should cost one build across all four.
Compare its pixels with an independently shaped run to guard against false hits.

[Ghostty's render state](https://github.com/ghostty-org/ghostty/blob/dfee099cf7a4b4f229bc9ecb1a258bc36c6f2a52/src/terminal/render.zig)
distinguishes row identity from content validity. The same distinction matters
when a file moves or a task changes its label.

[GTK's drawing model](https://docs.gtk.org/gtk4/drawing-model.html) keeps
render descriptions independent of the renderer.
[Blender's window drawing](https://github.com/blender/blender/blob/main/source/blender/windowmanager/intern/wm_draw.cc#L1130-L1245)
separates reusable region content from overlays. Keep the existing shape
list and damage calculation above any new rendering backend. A backend
choice must leave hit targets, accessibility, and focus unchanged.

### What Hyperbox retains

[Hyperbox's mail reader](https://github.com/daedlock/hyperbox/blob/main/docs/adr/0022-mail-pages-drawn-by-the-app.md)
lays out HTML on a worker and builds Qt Quick nodes from recorded draw
operations. The reader moves the page. A completed node tree can survive
many scroll events. [Node construction](https://github.com/daedlock/hyperbox/blob/main/crates/render/cpp/maildocument.cpp#L771-L815)
resumes at the next operation after a per-frame time budget. That bounds
how much work a large document adds to any one synchronization step, apart
from an individual operation that overruns the budget.

[Hyperbox's calendar](https://github.com/daedlock/hyperbox/blob/main/docs/adr/0012-calendar-rendering.md)
shows where to separate motion from application state. Dragging moves a
preview. Release updates the model once. Moving between weeks translates
one strip, so individual events keep their positions within the strip.

The [mail list](https://github.com/daedlock/hyperbox/blob/main/crates/ui/qml/mail/ListPane.qml#L1007-L1033)
stops swipe motion and disables photo lookup for pooled rows. Reuse
resets animation and placement state. In our panel a cached measurement
already outlives its handler safely. The next comparison is to retain
row-local shapes and translate them during scroll. Today `render_row`
builds a shape vector and hit regions for each visible row. Test a
translation against full reconstruction for clipped rows, changes of
selection, a recycled key with different text and a late picture reply.
Keep hit testing and accessibility aligned with the submitted view.

Measure steady scrolling and jumps to a distant row separately. In
[Hyperbox's 10,000-row benchmark](https://github.com/daedlock/hyperbox/blob/main/docs/adr/0004-native-text-and-threaded-render-loop.md),
reusing row objects cut the worst jump frame from 17.9 ms to 6.8 ms.
On their 240 Hz display that still exceeded one refresh interval. For
our panels, count rebuilt rows, new glyphs and missed refreshes for
each case. A translation can reuse much of the previous view during a
short scroll. A jump can replace every visible row at once.

Hyperbox [accepts some late layouts](https://github.com/daedlock/hyperbox/blob/main/crates/render/cpp/maildocument.cpp#L649-L685)
during resize when only geometry has moved on. A previous visual layout
can be a useful preview. A row reply may also run application code, so
the panel keeps the stricter latest-request rule for callbacks.

## Panel layout baseline

The [panel benchmarks](../../crates/console-panel-user-interface/src/surface/tests/benchmarks.rs)
run inside the library tests so they can use the same private operations as
the surface loop. Run them separately in release mode.

```sh
cargo test --locked --release -p console-panel-user-interface --lib benchmark_panel_rows -- --ignored --nocapture
cargo test --locked --release -p console-panel-user-interface --lib scroll_update_timing -- --ignored --nocapture
```

On 31 December 2026 two runs of the same release binary on a Ryzen 7 PRO
8840U produced these Criterion point estimates. Each run used 20 samples
per case and a 640 × 800 logical panel. Other work was running on the host.

| Work per iteration | 100 rows, run 1 | Run 2 | 1,000 rows, run 1 | Run 2 |
|---|---:|---:|---:|---:|
| Detect uniform layout | 67 ns | 72 ns | 707 ns | 696 ns |
| Rebuild wrapped geometry | 2.26 ms | 2.45 ms | 58.02 ms | 57.20 ms |
| Reuse geometry at the same width | 1.88 ns | 1.82 ns | 1.78 ns | 1.75 ns |
| Build visible shapes and targets with warm geometry | 2.59 µs | 2.87 µs | 2.99 µs | 2.78 µs |

The uniform fixture has short album titles. The wrapped fixture has unique
long titles and a shared detail label. Each rebuild starts with the rows
already constructed. Font and text caches survive between iterations. The
geometry reuse case checks the cache alone. Scene construction excludes
rasterization and submission. For this fixture the expensive operation is
measuring the whole wrapped list again after invalidation.

The separate scroll fixture moves four logical pixels per step through
1,000 fixed-height rows and paints a 1920 × 1200 CPU buffer. It keeps
400 steps after 100 warmups. The test takes three clock snapshots around
layout and paint with [WorkerBudget](../../crates/console-core-effect-budget/src/worker.rs).
Layout includes changing the scroll position and reading the theme.
Total p50 was 0.66 and 0.61 ms, p95 was 1.20 and 0.87 ms, and the maximum
was 1.70 and 1.47 ms. These timings end before Wayland submission.

### One million rows

Run the large cases separately. They construct a million real rows in
memory and the wrapped case can take minutes.

```sh
cargo test --locked --release -p console-panel-user-interface --lib million_panel_rows -- --ignored --nocapture
cargo test --locked --release -p console-panel-user-interface --lib focus_scaling -- --ignored --nocapture
```

Each process timed one full layout per fixture after installing the rows.
The test then checked the same width a million times and built 1,000 warm
scenes at each position. It verified that the expected row was reachable
before timing the scene. The table gives wall time for the full layout
and means per cache check and scene. The first run overlapped compilation.
The second ran under lighter load. These measurements show the scale of
the work and are unsuitable as absolute test thresholds.

| Work | Uniform, run 1 | Uniform, run 2 | Wrapped, run 1 | Wrapped, run 2 |
|---|---:|---:|---:|---:|
| Full layout | 6.73 ms | 4.35 ms | 140.93 s | 67.24 s |
| Cache check | 11.74 ns | 2.43 ns | 5.25 ns | 2.15 ns |
| Scene at row 0 | 14.98 µs | 5.39 µs | 3.18 µs | 2.79 µs |
| Scene at row 500,000 | 15.55 µs | 5.82 µs | 3.36 µs | 2.78 µs |
| Scene at row 999,999 | 14.71 µs | 5.76 µs | 3.03 µs | 2.77 µs |

The wrapped rows are taller, so fewer of them fit on screen. Compare
positions within a fixture. The wrapped layout calls the text measurement
function for the title and detail of every row. The visible scene finds
its range by binary search in the resulting geometry.

Peak resident memory for the entire second test process was 711 MiB.
It built the fixtures in sequence, releasing each list before the next.
This includes the row data, text caches, geometry and test harness.

The separate focus test uses an 800 × 600 panel with fixed-height rows.
It moves focus down one row in the middle of the list and builds a scene.
Across nine samples the median was 4.55 µs at 100 rows and 4.66 µs at
one million. Both showed nine complete rows and retained ten row
measurements. The accessibility check ran outside the timed interval.

### Measuring a window of wrapped rows

The [geometry experiment](../../crates/console-panel-user-interface/src/surface/rows/window.rs)
is compiled only for tests. The live panel still builds the full layout.
Run the [fixtures](../../crates/console-panel-user-interface/src/surface/tests/window.rs)
in release mode.

```sh
cargo test --locked --release -p console-panel-user-interface --lib million_window -- --ignored --nocapture
cargo test --locked --release -p console-panel-user-interface --lib height_estimates -- --ignored --nocapture
```

The test uses the same million wrapped albums and 640 × 800 card as the
full-layout baseline. At a minimum row height of 52 pixels it reserves
17 rows to cover the card, including a partial row and rounding margin.
It keeps one preceding row for reverse scrolling. Extra rows on each side
delay the next refill. On a refill the window reuses overlapping measurements
and lays out only the missing slices. A width change or row replacement
invalidates the old geometry.

The anchor is a row index and a signed pixel offset from its top. After
each correction the panel recomputes the scroll coordinate from that pair
and clamps it at the ends. Without the preceding row, a reverse step near
a window boundary returned row 81 with offset −6 instead of row 80 with
offset 82. The regression test compares 96 forward and 96 reverse steps of
37 pixels with the full layout. Other tests compare hit targets, relative
row positions, text geometry and focus movement through group gaps, width
changes, jumps and changes to the estimated height.

**Results on the same host.** Each cell is the median of three release
runs. Times include window preparation and building the visible shapes and
hit targets. They exclude rasterization, submission and row construction.
The jump case takes 100 steps of 9,999 rows. The advance case takes 1,000
single-row steps. The scroll case takes 4,000 steps of four pixels. The
percentiles are calculated within each run before taking the median.

| Extra rows per side | Max exact rows | Jump p50 | Advance p50 | Advance p95 | Four-pixel scroll p99 | Four-pixel scroll max |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 18 | 1.13 ms | 63.53 µs | 89.18 µs | 63.80 µs | 119.84 µs |
| 1 | 20 | 1.21 ms | 8.70 µs | 159.97 µs | 65.32 µs | 207.12 µs |
| 4 | 26 | 1.59 ms | 3.09 µs | 324.72 µs | 8.72 µs | 386.28 µs |
| 16 | 50 | 3.07 ms | 3.06 µs | 992.78 µs | 3.89 µs | 774.07 µs |

For the smallest window, the first layout took 1.16 ms after installation,
or 1.22 ms including the first scene. A four-pixel scroll took 3.10 µs at
the median. Measuring extra rows made refills rarer and more expensive.
At 16 extra rows fewer than one percent of those steps hit a refill, so
the p99 missed the largest stalls. Start with the smallest window for
predictable foreground work. The test runs the policies in table order in
one process, so later runs can benefit from warm text caches.

Building the million `Row` values took 310 ms and installing them took
7.29 ms. Peak process memory was 689 MiB. The window bounds the work of
measuring text. The application still materializes the entire list.
Reducing first-open latency further will require measuring the cost of
loading row data on demand.

**Scrollbar accuracy.** The active window used a fixed 52-pixel estimate
outside its measured range. The separate height study uses exact measurements
of 1,024 rows to simulate sampling strategies. The wrapped albums all
measured 88 pixels high. Sampling the first 16 gave the exact total there.
With 350 short rows followed by 674 wrapped rows, the same strategy
predicted 53,248 pixels for a 77,512-pixel list, an underestimate of 31%.
Sampling one row in the middle of each 64-row block predicted 78,592 pixels,
an overestimate of 1.4%.

Even that better global average put row 512 at 39,296 pixels. Its actual
top was 32,456. Summing the local block estimates put it at 33,536, reducing
the error from 6,840 to 1,080 pixels. The study has no group gaps and
models the error only. It does not time the cost of collecting samples.

For a live implementation, keep uniform layout and the immediate-mode scene.
Try a sparse index of block heights for long wrapped lists. Preserve the
visible anchor while refining those estimates. A jump to a known row and
a scrollbar drag to an arbitrary pixel require different lookups. The
experiment exercises the first and small pixel steps within measured
geometry. Arbitrary thumb dragging, large wheel deltas and changing rows
during a drag still need tests before enabling this in the panel.

### A million rows generated by index

The [source experiment](../../crates/console-panel-user-interface/src/surface/rows/window/source.rs)
separates the logical row count from the rows in memory. In this build
a `Row` occupies 576 bytes before allocating its strings. A million
contiguous slots alone cost 549 MiB. An indexed source can generate an
album title from its position and keep the count and a function pointer.

The [tests](../../crates/console-panel-user-interface/src/surface/tests/window/source.rs)
compare three storage choices on a 640 × 800 card. Identical rows borrow
one row. Generated rows build each visible title on demand. The
[viewport cache](../../crates/console-panel-user-interface/src/surface/rows/window/resident.rs)
keeps a contiguous slice of an immutable source and reuses the overlap
when scrolling. Each position keeps its global hit target. A counting
source verifies zero builds on redraw and one build per one-row step
in either direction in the middle of the album list.

Layout is a separate choice. Independent layout measures each new row
and estimates off-screen heights. For this card it keeps at most 18 exact
measurements. The album titles happen to wrap to the same height here.
Fixed layout measures one representative. Periodic layout measures one
cycle of up to 255 positions, uses its pitch to skip whole cycles and
searches the band bottoms within the cycle. This gives exact positions,
including gaps and a partial final cycle, when the source guarantees
the same spacing, heights, stacked label widths and detail offsets at
each corresponding position. A shared style alone gives no such guarantee.

The mixed fixture repeats a separated group heading, a wrapped album
and a track with a duration. Each title contains its index. The stacked
variant changes the heading and track to stacked labels. Ordinary
single-line labels still need their natural widths for truncation.
The tests compare complete scenes with independently measured lists
across widths, jumps and reverse steps. They also cover empty lists,
short lists, partial cycles and a change in viewport height.

Before the text optimizations below, each fixture ran in seven fresh
release test processes pinned to CPU 5, three passes in table order
and four in reverse.
The table reports medians across runs. First scene includes setting up
the source, initial measurement and scene construction after the empty
panel, palette, marks and tabs are ready. Each run measured the median
of 1,000 redraws, 100 jumps of 9,999 rows and 1,000 one-row advances.
Jumps land in the same slot of each three-row cycle. Advances visit all
three slots. The timings include title generation, layout and building
shapes and targets. Painting and compositor submission are outside them.

| Source and layout | Max retained list bytes | Peak RSS | First scene | Redraw | Jump | Advance |
|---|---:|---:|---:|---:|---:|---:|
| Identical | 817 | 12.82 MiB | 196 µs | 3.41 µs | 3.42 µs | 3.40 µs |
| Generated albums, fixed | 160 | 12.79 MiB | 192 µs | 4.55 µs | 4.61 µs | 4.57 µs |
| Cached albums, fixed | 6,118 | 12.76 MiB | 186 µs | 3.57 µs | 4.89 µs | 3.74 µs |
| Generated albums, independent | 648 | 17.22 MiB | 1.43 ms | 4.85 µs | 1.17 ms | 66.86 µs |
| Cached albums, independent | 12,564 | 17.26 MiB | 1.19 ms | 3.54 µs | 1.18 ms | 64.85 µs |
| Cached mixed, independent | 11,700 | 15.57 MiB | 823 µs | 4.79 µs | 636 µs | 39.01 µs |
| Cached mixed, periodic | 6,988 | 13.71 MiB | 508 µs | 4.83 µs | 219 µs | 33.94 µs |
| Cached stacked, periodic | 6,984 | 12.76 MiB | 274 µs | 3.92 µs | 6.00 µs | 4.37 µs |

Caching the fixed albums saved about 22% on warm redraws and used
roughly 6 KiB. Jumps discard all cached rows and showed no speedup.
Sharing the three mixed measurements cut jump time by about two thirds.
The faster stacked fixture has different label placement. Its timing
cannot predict the cost of drawing the original single-line labels.

Retained bytes count source metadata including the test list enum,
row vector header and allocation, title and detail string capacities,
layout cache and allocated geometry. The storage test caps this total
at 1 KiB for uncached fixtures and 13 KiB for cached fixtures at the
first, middle and last positions. The count excludes temporary strings,
shapes, hit targets, ordinary label measurements, font caches, unrelated
panel state and allocator overhead. Peak RSS covers the whole test process.
These are synthetic titles. A database, file index or collection holding
a million distinct records has its own cost.

Run each fixture separately to isolate process memory. To repeat the
CPU pinning, prefix the test command with `taskset -c 5` on Linux.
Measure peak RSS on the test binary itself to exclude Cargo.

```sh
for source in identical fixed cached_fixed variable cached_variable cached_mixed periodic stacked
do
  cargo test --locked --release -p console-panel-user-interface --lib \
    "million_source_${source}" -- --ignored --nocapture --test-threads=1
done
```

These sources are test-only. Live pages still return `Vec<Row>`.
Their input handlers, task tracking and accessibility paths use that
slice. Those consumers need stable logical indexing and efficient key
lookups before using a partial slice. The experiment assumes a cheap,
immutable source throughout a view. A source change needs a fresh cache.

### Reusing text across rows

On 31 December 2026 I repeated the million-row experiment with the
original and optimized text engines. The optimized engine reuses font
metrics and shaped words. Truncation now copies only the first line.
The same immediate-mode scene and indexed source code ran in both
binaries. The fixtures contain many repeated words and distinct numbers.
The ordinary track and group names generally fit, so these runs give
little evidence about the speed of truncation in isolation.

Each column shows the median of seven run medians before and after
the change in microseconds. The two binaries ran in fresh processes
on CPU 5, alternating which ran first on each pass. The motion counts
and measurement boundaries match the preceding experiment.

| Source and layout | Redraw, µs | Jump, µs | Advance, µs |
|---|---:|---:|---:|
| Identical | 3.39 → 3.35 | 3.49 → 3.41 | 3.52 → 3.42 |
| Generated albums, fixed | 4.66 → 4.72 | 4.78 → 4.88 | 4.88 → 4.91 |
| Cached albums, fixed | 3.63 → 3.48 | 5.14 → 5.00 | 4.00 → 3.84 |
| Generated albums, independent | 5.09 → 4.59 | 1,324 → 282 | 76.90 → 20.08 |
| Cached albums, independent | 3.44 → 3.29 | 1,312 → 288 | 76.98 → 18.82 |
| Cached mixed, independent | 5.01 → 5.21 | 704 → 163 | 45.84 → 13.09 |
| Cached mixed, periodic | 5.06 → 5.26 | 242 → 53 | 40.48 → 11.26 |
| Cached stacked, periodic | 4.02 → 3.85 | 6.23 → 6.05 | 4.57 → 4.36 |

Independent album jumps were 4.6 times faster. All seven optimized
medians for the cached case fell between 272 and 331 µs. The original
range was 1,292 to 1,537 µs. Mixed periodic jumps improved by a similar
factor. Warm mixed redraws increased by 0.20 µs. The fixed and stacked
cases already skip most measurement work.

List storage stayed the same. The new caches are shared by all rows
on a drawing thread and are excluded from the list byte count. Median
peak process RSS for cached independent albums went from 17.48 to
17.53 MiB and for cached mixed periodic rows from 13.82 to 13.90 MiB.
Process RSS varies between runs. The tests compare complete glyph
streams with and without reuse, including ligatures, combining marks,
direction changes, font fallback and different byte offsets.

## Repeating the status bar comparison

The [handheld fixture](../../crates/console-application-status-bar/benches/status_bar.rs)
separates building the shape list from painting a prepared list. The two
hover cases each enter and leave the sound button and copy the result into
shared memory. The retained case can skip layout entirely.

```sh
cargo bench --locked -p console-application-status-bar --bench status_bar -- \
  'status_bar/(layout|paint|hover_full_redraw|hover_retained)/top_handheld' \
  --noplot --warm-up-time 1 --measurement-time 2 --sample-size 20
```

On 28 December 2026 I pinned both release binaries to CPU 5 and ran
the original (A) and shared-layout (B) versions in order A B B A. I
repeated layout alone in order B A A B. Each cell below is the median
time per iteration from a separate Criterion run of the 2.5× top bar.

| Warm layout | Run 1 | Run 2 | Run 3 | Run 4 | Median of medians |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original | 2.34 ms | 7.17 ms | 2.00 ms | 2.96 ms | 2.65 ms |
| Shared layout | 1.38 ms | 0.90 ms | 0.69 ms | 0.70 ms | 0.80 ms |

Other builds ran concurrently. Every shared-layout run was faster for this
fixture, but the spread makes the size of the gain uncertain. Paint and
hover results overlapped. These timings do not predict frame rate.

## GPU experiment on the handheld

The existing [Linux Vulkan renderer](../../crates/console-operating-system-linux-vulkan/src/lib.rs)
uploads a compute scene, waits for completion and returns pixels to host memory.
A panel that needs a CPU buffer pays for this transfer on each submission.

On 28 December 2026 an offscreen release probe compared that path with a
direct CPU fill and a CPU source-over loop on the Radeon 780M (RADV PHOENIX,
Mesa 26.2.5). Each pair alternated execution order. Both paths wrote the
same pixels, checked after every pair. The fill used 10 warmups and 100
measured pairs. The blend used 5 warmups and 50 measured pairs, one
premultiplied image over an opaque color, identity sample maps, and a fresh
image upload. The table gives median elapsed times.

| Device pixels | CPU fill | Vulkan fill | CPU blend | Vulkan blend |
| --- | ---: | ---: | ---: | ---: |
| 96 × 48 | 1.6 µs | 262 µs | 5.0 µs | 465 µs |
| 800 × 80 | 16 µs | 2.74 ms | 61 µs | 3.94 ms |
| 1280 × 800 | 269 µs | 52.7 ms | 1.43 ms | 46.0 ms |
| 2560 × 1600 | 2.23 ms | 36.8 ms | 8.17 ms | 61.8 ms |

Other builds heavily loaded the host. Even the ordering of the two largest
Vulkan fills varied from the expected size trend. These measurements cover
simple kernels and transfer overhead. They exclude shaping, glyph drawing,
Wayland submission and display latency. They do not establish a size
threshold for switching renderers.

## Scrolling a retained Vulkan scene

[Vulkan::retain](../../crates/console-operating-system-linux-vulkan/src/viewport.rs)
packs and uploads a scene once. A borrow of the renderer keeps another
caller from overwriting the upload while the scene is active. Each scroll
changes the dispatch origin and extent. The input buffer is GPU accessible
and host coherent. Its physical location depends on the device. The public
method returns pixels to the CPU. Drop the borrow and retain a new scene
when the content or sample maps change.

The [hardware prototype](../../crates/console-operating-system-linux-vulkan/src/tests.rs)
also writes a device-local storage buffer, waits for completion and exports
a linear DMA-BUF. Each outstanding frame owns a different allocation. A
second Vulkan device imports four frames in reverse order and checks all
pixels. This exercises the compositor's Vulkan import path offscreen.
The panel still uses its existing renderer. The export path is test-only.

Run the pixel checks on a Linux device supporting DMA-BUF export and import.

```sh
cargo test --locked --release -p console-operating-system-linux-vulkan \
  --lib -- --include-ignored --test-threads=1
```

Two release probe runs on the same Radeon 780M used a premultiplied image
three viewports tall over a solid background. The viewport advanced by 37
rows per step and wrapped at the bottom. Each run rotated the four producer
paths over four warmups and 40 measured steps. After every step a separate
import and readback checked the exported result against the CPU blend.
The ranges below span the two run medians, in milliseconds.

| Viewport | CPU blend | Upload each view and read back | Retain and read back | Retain and export | Import and read back |
| --- | ---: | ---: | ---: | ---: | ---: |
| 256 × 128 | 0.037–0.043 | 1.36–1.82 | 0.70–0.92 | 1.21–1.40 | 0.78–1.16 |
| 1024 × 512 | 0.57–0.59 | 20.83–24.85 | 20.20–20.98 | 2.56–3.20 | 3.91–20.50 |

The larger case uploaded 6 MiB of image data once, plus layer records and
sample maps. Each subsequent scroll uploaded zero image bytes. Rebuilding
each view uploaded 2 MiB per step. Initial setup for the larger retained
scene took 52–104 ms. Producer export timings include fresh allocation and
fence wait. The subsequent import column measures a separate consumer.

Keep the CPU default for these workloads. The host was busy with builds,
and readback varied substantially. Before enabling a GPU path in panels,
measure a compositor that consumes the exported pixels directly, including
buffer release, fallback on import failure, frame latency and idle power.
The [compositor pacing suite](../compositor-buffer-pacing.md#how-to-repeat-the-comparison)
covers submission behavior separately.
