# Panel updates and rendering

See [Measuring button response](interaction-budget.md) for presentation latency, loaded trials and snapshot comparisons.

The panel loop in [surface.rs](../../crates/console-panel-user-interface/src/surface.rs)
checks surface readiness, measures the target and prepares the page.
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

The existing [refresh machine](../../crates/console-core-state-machine/src/refresh.rs)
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

* A [palette snapshot](../../crates/console-palette/src/lib.rs) pairs the exact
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
* [Pointer feedback](../../crates/console-panel-user-interface/src/surface/feedback.rs)
  needs a retained background with a valid marker boundary. Submit the old
  and new rectangles in one paint. The retained surface validates both
  before painting, merges aligned touching bands and keeps distant
  rectangles separate through spare repair and Wayland damage reporting.
  Repairs spanning three independent rectangles use their bounding box.
  Fall back to a full paint when the device geometry,
  clip, or retained storage cannot support that update. A palette change
  always upgrades marker work to a scene rebuild.
* The [compositor](../../crates/console-compositor-wayland-service/src/desktop/scene_damage.rs)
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

## Repeating the status bar comparison

The [handheld fixture](../../crates/console-status-bar/benches/status_bar.rs)
separates building the shape list from painting a prepared list. The two
hover cases each enter and leave the sound button and copy the result into
shared memory. The retained case can skip layout entirely.

```sh
cargo bench --locked -p console-status-bar --bench status_bar -- \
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
