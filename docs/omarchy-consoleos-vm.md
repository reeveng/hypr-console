# Omarchy and ConsoleOS in QEMU

29 December 2026 · x86-64 · [Trial data](omarchy-consoleos-vm.csv)

The original ConsoleOS text launcher appeared in a median 1.43 seconds. Omarchy reached its graphical desktop in 14.87 seconds, including disk unlock. I measured the new [graphical launcher](consoleos-launcher.png) separately after the initial trials.

These measurements compare each system’s built-in way of doing a task. ConsoleOS boots into a small launcher with a fixed set of views. Omarchy unlocks encrypted storage, starts a graphical Linux desktop and launches separate applications. Software graphics in this VM can amplify the cost of the graphical desktop. These numbers cannot predict hardware-accelerated graphics, battery life, gaming, browsing or general compute throughput.

## Graphical follow-up

The new build boots to a graphical home screen and draws Editor, Reader and [Calculator](consoleos-calculator.png) directly into the framebuffer. The keyboard menu still uses text. This launcher supports one full-screen view at a time. Omarchy starts a general-purpose window compositor and separate applications.

The table compares the original Omarchy medians with three completed ConsoleOS trials (`g1` through `g3` in the CSV). Parentheses give the range for the new build. The trials ran at different times under different host loads.

| Scenario | Omarchy 4.6.3 | Graphical ConsoleOS |
| --- | ---: | ---: |
| Firmware start to launcher or desktop (s) | 14.87 | 3.06 (2.90–3.37) |
| Virtual disk reads to that screen (MiB) | 432.31 | 0.81 |
| Idle QEMU resident memory (MiB) | 2,407 | 114.9 (110.6–115.0) |
| Idle CPU (% of one host core) | 23.0 | 6.0 (5.5–10.7) |
| Open menu (ms) | 919 | 58 (50–225) |
| Move selection down (ms) | 119 | 87 (86–152) |
| Dismiss menu (ms) | 46 | 90 (86–90) |
| Open calculator (ms) | 850 | 171 (151–181) |
| Enter to visible answer (ms) | 44 | 65 (33–86) |
| Close calculator (ms) | 497 | 101 (70–129) |
| Open editor (ms) | 938 | 217 (112–247) |
| CPU while typing (% of one host core) | 78.3 | 10.7 (8.9–14.4) |

ConsoleOS reached its launcher and opened the editor and calculator sooner in these trials. Omarchy dismissed the menu and showed the calculation result sooner by median time. For the calculation, the 21 ms gap is smaller than the final sampling interval in two of the three graphical ConsoleOS runs. The result cannot resolve a difference that small. Host CPU pressure during the three graphical trials was 10.27%, 6.66% and 0.67%.

One additional attempt timed out after 12 seconds while still in firmware. The host’s ten-second CPU pressure reading was above 50% just after the timeout. The retry used a 45-second limit. The table and CSV include only completed follow-up trials. The small sample and load variation prevent attributing timing changes to the launcher alone.

### Timing the graphical build

I reused the virtual hardware and workload below, including the idle window and keyboard timings. For the new image I checked QMP’s `prelaunch` state before `cont` and compared each entire 1280 × 800 RGB frame with an exact calibration capture. I checked the typed text against a separate capture. I discarded three preliminary runs that had started executing before the timer. The new measurements use QMP over standard input and output. Full-frame matching and the polling interval can affect the measured response times. Treat the results as end-to-end observations for these specific images.

### Native launch budget after the comparison

The [current launch check](../crates/console-operating-system-consoleos/README.md#launch-budget)
requires each opening to take less than 1 ms. The measurements below used
the earlier 50 ms target. The current check uses the installed
ConsoleOS VM and the viewer’s in-memory capture path. The historical
trials above used a different virtual display and screenshot procedure.
Those trials bypassed the Wayland viewer, so the viewer’s former 50 ms
input delay cannot explain the numbers in the table.

Trials A through C used QEMU 11.1.2 with KVM, one virtual CPU, 256 MiB of
RAM and standard VGA at 1280 × 800. Each [recorded trial](consoleos-launch-check.csv)
includes all 56 transitions in each of three rounds, starting with the
first Calculator launch after boot. The final capture is part of the
elapsed time. The check applies the limit before rounding.

| Trial | Conditions | Median (ms) | Maximum (ms) | At least 50 ms |
| --- | --- | ---: | ---: | ---: |
| A | Busy host, display preferences saved before repaint | 95.93 | 208.74 | 151 / 168 |
| B | Lighter host load, preferences saved before repaint | 25.97 | 73.32 | 4 / 168 |
| C | Lighter host load, preferences drawn before saving | 24.51 | 37.87 | 0 / 168 |

In A, the final screenshot alone took at least 50 ms on 22 transitions.
In B, three misses came from increasing the text size and one from moving
the menu selection. In C, the slowest transition changed intensity.
The four status panels each opened in 25.23 ms or less. Preference writes
still complete synchronously before the guest acknowledges success, so
the visible change can precede readiness for the next input.

The host’s ten-second CPU pressure reading exceeded 20% during A. It was
below 2% at the start and end of B and C. These are separate image builds
and the host runs other workloads. The results show the range we observed
without isolating the effect of any single change. The limit applies to
the captured VM frame. The trials exclude host window presentation and
physical display latency.

### Shared framebuffer under load

**The 50 ms requirement failed under contention.** The current Wayland VM
uses a dedicated shared framebuffer after firmware startup. It skips QEMU's
screenshot encoder. Each of the [three trials](consoleos-shared-framebuffer.csv)
includes all 168 transitions, including misses. The timer starts before
USB input submission and ends when the final changed screen reaches the
host runner. The final capture is included in the elapsed time.

| Trial | Input delay | Host CPU pressure at start and end | Median | Slowest | At least 50 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| D | 16 ms | 58.73% → 64.52% | 66.26 ms | 236.37 ms | 114 / 168 |
| E | 0 ms | 61.43% → 40.02% | 74.40 ms | 303.68 ms | 115 / 168 |
| F | 16 ms | 6.49% → 18.42% | 26.69 ms | 224.64 ms | 43 / 168 |

CPU pressure is the host's ten-second `some` reading from
`/proc/pressure/cpu`. Other work was running on the host. The load varied
within and between trials, so these runs cannot rank delay settings.
USB submission was measured separately starting with E. Three submissions
in E took at least 50 ms by themselves, the slowest taking 92.51 ms.
All three trials used the same guest image. They cover the VM through
frame capture and leave compositor presentation and scanout unmeasured.

Across all three trials, **272 of 504 transitions missed the deadline**.
The table separates opening an app from returning to the editor after
closing the keyboard, Move or Game Mode.

| Action | Median | Slowest | At least 50 ms |
| --- | ---: | ---: | ---: |
| Open Calculator, Editor, Reader, Browser, Audio, Files, Calendar or Packages | 84.80 ms | 233.14 ms | 87 / 117 |
| Open Network, Sound, Power or Clock | 88.31 ms | 180.30 ms | 30 / 36 |
| Open Controls, Keyboard, Move or Game Mode | 30.28 ms | 74.50 ms | 8 / 63 |
| Return to Editor from a mode | 89.78 ms | 199.09 ms | 21 / 27 |
| Return home or dismiss a panel | 68.08 ms | 212.21 ms | 70 / 108 |
| Change text size or intensity | 175.98 ms | 303.68 ms | 32 / 36 |
| Navigate menus or review access | 32.06 ms | 107.55 ms | 24 / 117 |

Opening a top-bar panel clears the screen before drawing the headings.
Changing appearance clears it and then repaints the launcher. These full
redraws cost more work than a menu selection. The measurements include
scheduling delays and cannot isolate guest drawing time.

### Scheduling under contention

The [per-transition results](consoleos-scheduling.csv) cover 20 ConsoleOS
trials in disposable QEMU/KVM guests. These follow-up builds used the
ConsoleOS runner's Q35 configuration with one vCPU, 256 MiB RAM and a
1280 × 800 shared framebuffer. The original Omarchy comparison used an
earlier ConsoleOS build and larger VMs.

Run `just consoleos-launch-check` for the standard suite. Add
`--guest-load` to run a preemptible CPU worker inside the VM. Add
`--wayland` to either test to include the viewer. Keep the window visible.
The timer starts just before submitting scripted input through the VM
runner. Headless measurements end at the last changed frame, verified
against the guest's serial response. Wayland measurements extend through
the viewer's next frame request after a compositor callback. This includes
snapshot transfer and presentation work. A callback indicates readiness for
another frame. Physical input and display scanout remain unmeasured.

**The final build missed the 50 ms target in all three trials.** It used
a 4 ms delay, a transient user scope with CPU weight 400 and a background
worker time slice of one quarter the regular timer count. No additional
host workers were launched for these three runs. Concurrent work varied.
CPU pressure gives the host's ten-second `some` reading before and after
the command, including any build and startup time.

| Trial | VM workload | End of timing | CPU pressure | Median | Slowest | ≥50 ms |
| --- | --- | --- | --- | ---: | ---: | ---: |
| final-suite | Apps and panels | Capture | 42.64 → 12.07% | 21.83 ms | 60.36 ms | 4 / 168 |
| final-guest | Guest worker | Capture | 28.90 → 31.81% | 25.95 ms | 91.80 ms | 9 / 174 |
| final-wayland | Guest worker | Wayland | 6.75 → 8.47% | 23.86 ms | 53.24 ms | 1 / 174 |

The guest worker test approves a save and checks the guest reported
preemption and resumption while Editor waited. It runs 21 rounds of typing,
erasing, scrolling and opening Home, Calculator and Reader, then collects
the publication receipt. The four setup and two finishing actions also
count. In final-wayland, Reader took 53.236 ms, including 22.984 ms between
capture and the next viewer request. In final-guest, Calculator took
91.804 ms, including 3.833 ms for USB submission and 3.726 ms for the last
capture. The remaining interval includes guest execution, polling and
scheduling. It cannot be attributed to any single cause from this trace.

#### Host CPU scheduling and graphics

Three earlier runs used the standard suite, 4 ms delay and compositor
scaling with 24 competing host threads performing integer arithmetic for
the duration of each check (60 s cap). These threads were outside the
VM scope. The middle run set `CONSOLEOS_SCHEDULING=inherit`.

| Trial | Scheduling | CPU pressure | Wayland median | Slowest | ≥50 ms |
| --- | --- | --- | ---: | ---: | ---: |
| heavier | Weight 400 | 2.59 → 40.36% | 28.08 ms | 44.25 ms | 0 / 168 |
| inherit | Inherited | 23.13 → 47.33% | 40.45 ms | 70.32 ms | 34 / 168 |
| repeat | Weight 400 | 35.14 → 41.31% | 28.23 ms | 44.43 ms | 0 / 168 |

Both weighted runs met the budget. The weight adjusts CPU sharing among
competing groups. Neither CPU time nor compositor service is reserved.
Pressure varied across runs, so these results cannot establish an upper
bound or isolate the effect of a single change.

The CSV also records development trials in order. All counts below use
the same strict threshold. A blank viewer time means headless capture.

- `before` and `scope` measured capture with the original 16 ms delay.
  `loaded-before`, `loaded-scope`, `loaded-group` and `numeric` added 16
  host threads while testing scope creation. In `loaded-scope`, QEMU
  started before the runner moved. By `numeric` the runner verified
  membership before starting the VM.
- `window` and `window-loaded` included Wayland with CPU scaling at 16 ms,
  first alone and then with 16 host threads. With the same thread count,
  `four` used 4 ms and frame sequence checks (109 misses), then `viewport`
  delegated scaling to the compositor (zero misses). End pressure dropped
  from 53.14% to 13.13% between those runs.
- In `inside` and `guest-window`, approving a save delayed the Reader
  frame until storage finished, taking 63.31 and 90.21 ms respectively.
  The session now publishes Reader first. Storage still runs before the
  next input. Success still requires the actual receipt.
- After that change, `guest-final` timed out after 105 of 174 Wayland
  samples. The CSV retains the partial trace. The trial failed.
  `guest-headless` completed with one miss at 51.26 ms. Both preceded
  the shorter worker slice used for the three final trials.

## Original startup and idle footprint

Each entry gives the median followed by the observed range in parentheses. Lower values mean less elapsed time or resource use. CPU is for the QEMU process across all threads. One host logical CPU equals 100%.

| Scenario | Omarchy 4.6.3 graphical desktop | ConsoleOS text launcher |
| --- | ---: | ---: |
| Firmware start to the indicated screen (s) | 14.87 (13.61–18.81) | 1.43 (1.34–1.69) |
| Virtual disk reads by that point (MiB) | 432.31 (431.99–432.69) | 0.81 |
| Idle QEMU resident memory (MiB) | 2,407 (2,352–2,435) | 140 (140–141) |
| Idle CPU (% of one host core) | 23.0 (15.1–56.4) | 4.9 (4.8–6.9) |

Omarchy reached its unlock prompt in a median 3.85 s. Automated entry took about 0.91 s. The median from the end of entry to the visible desktop was 10.12 s. ConsoleOS had no unlock step. The separate medians need not sum to the median total.

## Original interface measurements

The same user intent triggered different work. For example, F1 switched ConsoleOS to a 64-byte text editor view. Omarchy launched a graphical editor. The measurements include rendering and capture time, so they cannot isolate OS overhead or predict equivalent application performance.

| Action | Omarchy graphical applications | ConsoleOS text views |
| --- | ---: | ---: |
| Open menu (ms) | 919 (442–3,523) | 14 (12–18) |
| Move selection down (ms) | 119 (82–2,273) | 25 (16–30) |
| Dismiss menu (ms) | 46 (21–647) | 49 (46–71) |
| Open calculator (ms) | 850 (602–5,183) | 18 (16–33) |
| Enter to visible answer (ms) | 44 (20–122) | 10 (9–35) |
| Close calculator (ms) | 497 (297–1,108) | 46 (41–90) |
| Open editor (ms) | 938 (518–3,751) | 23 (11–66) |
| CPU while typing (% of one host core) | 78.3 (47.8–122.4) | 6.6 (6.1–8.5) |

### Variation and missing data

The original trials appear in run order. `c` denotes the original text-only ConsoleOS build and `o` denotes Omarchy. Five trials per guest completed all checks in the original comparison. The additional partial Omarchy run, `o5`, contributes through menu opening. Its final capture showed the correct selection, but the pixel check timed out after seven seconds. The remaining fields are blank. The timeout is excluded from response times. Setup and calibration trials are excluded throughout.

Other work ran on the host. The CSV's `host_cpu_pressure_pct` is the percentage of each complete trial during which at least one runnable task waited for CPU, from Linux CPU pressure counters. The two busiest complete trials in the original comparison were both Omarchy runs (`o1` and `o6`). Their long delays widen the ranges substantially.

As a sensitivity check on the original comparison, taking only complete trials below 2% host CPU pressure leaves three Omarchy runs and all five ConsoleOS runs. Omarchy's median menu, calculator and editor opening times drop to 533, 827 and 695 ms respectively. The corresponding ConsoleOS medians remain 14, 18 and 23 ms. The direction is consistent, but precise speed ratios depend on host load.

## What the tests measure

The original trials used the native ConsoleOS disk built with `just consoleos-image` at `87998e39` and an [official Omarchy 4.6.3 x86 ISO](https://omarchy.org/) verified with the local Omarchy signing key. ConsoleOS ran its anonymous installed session. Omarchy used the English US defaults, UTC and encrypted storage on a 64 GiB virtual disk. I completed the initial boot, tried the stock apps, discarded the draft and shut down before taking measurements. I chose no optional software, connected no network and made no desktop tweaks.

The host was a Ryzen 7 PRO 8840U running Arch Linux. Each timed trial started a new paused QEMU 11.1.2 process with KVM, Q35, host CPU model, four vCPUs, 4096 MiB RAM, OVMF, a 1280 × 800 VirtIO VGA display without accelerated 3D, USB keyboard and tablet, and a disposable overlay on the raw disk. Both used the legacy VirtIO block device required by ConsoleOS with one eight-entry queue and request merging disabled. That constraint can affect Linux I/O. The [ConsoleOS runner](../crates/console-development-tasks/examples/kernel-usb/distribution/vm.rs) normally uses one vCPU, 256 MiB and standard VGA. I matched the VM hardware for this comparison. Each guest kept its own scheduling and graphics defaults.

1. Start timing on QMP `cont` before firmware execution. Stop the CSV’s `boot_ms` timer at the first frame showing the ConsoleOS text launcher or the Omarchy desktop with top bar and dock. The first interaction test comes later. No RAM restore or host cache flush. For the Omarchy unlock screen, send nine characters and Enter at 90 ms intervals. Record the prompt and the time from the end of that sequence to the desktop separately.
2. Wait 15 seconds and sample QEMU over the next 15 seconds with no screen polling. Sum process user and system CPU time and divide by wall time. One fully occupied host logical CPU is 100%. Read resident memory from the host process at the end of the window. It includes QEMU and resident guest pages, including caches. Read virtual system disk counters from QMP `query-blockstats`. They measure requests from the guest, independent of host caching.
3. Use QMP `send-key` with a 40 ms hold. Compare successive QMP PPM captures with reference screens using a host monotonic clock. For boot, wait 35 ms between captures. For actions, poll continuously until the relevant region matches, then wait 500 ms before the next step. This includes guest rendering, animations, capture and polling delay. The CSV includes the last polling interval for each action. Small differences near that interval are inconclusive.
4. Type `abcdefghijklmnopqrstuvwx` at 150 ms intervals in the default editor, allow another 500 ms after the final interval and capture the resulting screen. CPU covers the full 4.1 seconds without polling. Use this metric to compare the CPU cost of the same input sequence.

| Visible target | ConsoleOS key | [Omarchy shortcut](https://omarchy.org/manual/hotkeys/) |
| --- | --- | --- |
| Menu | Backtick | Super + Space |
| Second item selected | Down | Down |
| Dismiss menu | Esc | Esc |
| Calculator ready | C | Super + Shift + Q |
| Answer visible | Enter after typing `12+34` | Same |
| Calculator closed | Esc | Super + W |
| Empty editor | F1 | Super + Shift + N |

The calculation timer starts at Enter after a 400 ms pause following the input sequence. It measures the visible answer, including any redraw. The small [ConsoleOS editor](../crates/console-operating-system-consoleos/README.md) accepts 64 ASCII bytes. Opening that view and launching a full graphical editor involve different work. Both guests displayed `46`. I checked the final editor output for each completed trial.

### Screen checks

For the original comparison, the reference images came from calibration runs. I counted RGB channel values that differed from the reference by more than 15 on a 0–255 scale. The full-screen boot limits were fewer than 100 differences for ConsoleOS, 3,000 for the Omarchy unlock prompt and 9,000 for the Omarchy desktop. For each timed action, I first checked that the target was absent, then sent the key and recorded the first matching frame. The ConsoleOS targets allowed zero differences across the top 200 rows, extended to 250 for the last two actions. The table gives Omarchy’s rectangles in pixels from the top left and the maximum channel count allowed, so dynamic elements like the clock can stay outside the sample.

| CSV field | Left, top | Width × height | Maximum |
| --- | --- | --- | ---: |
| `menu_ms` | 491, 126 | 298 × 545 | 300 |
| `next_ms` | 510, 183 | 260 × 106 | 120 |
| `home_ms` | 480, 120 | 320 × 550 | 2,000 |
| `calc_ms` | 447, 108 | 385 × 575 | 1,000 |
| `result_ms` | 700, 180 | 120 × 80 | 100 |
| `back_ms` | 440, 110 | 400 × 580 | 2,000 |
| `edit_ms` | 8, 35 | 800 × 754 | 900 |

## Image identification

| Artifact | SHA-256 |
| --- | --- |
| ConsoleOS graphical disk | `b5ca16e5528bb676d57a5cb6fb902da47a32b6b74939665b610945b9677bec15` |
| ConsoleOS text-only disk | `e734bdc641b89fcd6c2f4737a03a4d57bd10620cd31c6c306fc4b504856e4013` |
| Omarchy installation ISO | `c96912857727a267c074d984a5a6c86a3aa0665dd790a410ac64c2bc88472272` |
