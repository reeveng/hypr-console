# Settings intermittently inaccessible from the top bar

Reproduced the frame mapping failure in Console 0.1.40. Device verification is pending.

On the Legion Go with Console 0.1.39 (`6907eb24`) and Hyprland, the user
reported no response when tapping the Wi-Fi, battery or sound controls.
From the desktop,
the **Legion Right** controller button invokes `settings-panel` directly.
This bypasses the bar. The workaround has not been tested on this device.

## What the device recorded

On December 21, 2026 (CET), the panel timing log
(`~/.local/state/console/waited.jsonl`) and controller journal showed these
events in one desktop session.

| Time | Observation |
| --- | --- |
| 00:12:56 | Settings opened from `console-bar`, presented a frame, and stayed up for 3.86 seconds. |
| 00:13:22–00:13:34 | Control Center appeared twice. |
| 00:13:35–00:14:19 | The bar opened Launcher 17 times. All 17 presented and closed. Several lasted under 200 ms. |
| 00:14:20 | Settings opened from the bar again, presented a frame and stayed up for 95.7 seconds. |

Both `console-bar` and `console-panels` remained running through these
attempts. There was no recorded panel crash. A presentation does not prove
the expected tab was usable or visible above other layers. The timing log
has neither the intended target nor the original touch coordinates. It
cannot establish whether a Settings tap was interpreted as Launcher.
The [login timeout](2026-12-21-login-timeout.md) did not fire during this interval.

## Confirmed gaps in touch coverage

The device had a 1000 × 40 logical pixel bar below a 1000 × 10 Control
Center overlay. The overlay consumed taps without opening anything.
The bar also rejected presses on the margins of its painted controls.
The logs cannot establish whether these gaps explain every missed tap.

The swipe strip now occupies the outer two logical pixels. Each button
accepts input across its full slot while keeping the same painted bounds.
The regression test covers every reachable point in the Sound, Bluetooth,
Wi-Fi and Battery slots at all three bar sizes.

## Follow-up at 14:17 CET

The recording shows repeated taps on the right side of the bar without
a visible panel. The user also reported that Home ignored taps and swipes
failed, while LibreWolf and taps on workspace numbers still worked.
The installed build and the input events for this interval are unconfirmed.

The [touch handler](../../crates/console-core-pointer/src/fingers.rs)
could keep treating new presses as part of a pinch after a missed release.
The [regression test](../../crates/console-operating-system-linux-wayland/src/surface/fingers.rs)
reproduces this with a reused contact ID. A reused ID now starts a fresh
press. Hiding Home also clears contacts before the next surface appears.
This failure alone would affect workspace taps on the same bar too.

## Confirmed failure on Console 0.1.40

The 15:04 CET report identified Console 0.1.40 and Hyprland 0.57.2.
After a restart, the log recorded bar requests for Calendar and Settings.
Settings closed before presenting its first frame, even when opened directly.
Hyprland reported `wl_shm_pool` error 2, `Couldn't mmap from fd`.

The 0.1.40 client added `F_SEAL_WRITE` when retaining a frame or importing
its pixels. The seal affects every duplicate of the file descriptor.
[Hyprland's shared-memory pool](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/protocols/core/Shm.cpp)
requests a shared, writable mapping. On Linux this failed with `EPERM`
when the seal was set and succeeded with just the size seals.
The [client](../../crates/console-operating-system-linux-wayland/src/buffer.rs) now retains
the size seals and keeps cached frames out of the writable buffer pool.
This also applies to the prepared frames used by Overview and Control Center.

## Reproduction and verification

Use the top placement with no hidden items, optional Settings shortcuts
or applets. This matches the saved preferences carried over from 0.1.18.
Try a single tap on each of Sound, Bluetooth, Wi-Fi and Battery, then
switch between them with Launcher open and after dismissing Control Center.
Compare with Legion Right. Repeat after suspend and resume.

First verify that opening Settings directly produces a visible layer and
a first presentation. Close it and repeat to exercise the cached frame.
Check the user journal for new shared-memory errors.

Within the same session, tap a workspace number, tap the clock, then tap
Wi-Fi. The number switches workspaces through the compositor. The clock
and Wi-Fi request Calendar and Settings through the panel service. Check
the panel timing log for both requests. On an empty workspace, try a Home
tile and a horizontal swipe between populated pages. Repeat after switching
away from Home with a finger down and lifting it on another workspace.

Trace [pointer down and panel dispatch](../../crates/console-application-status-bar/src/bin/console-bar.rs)
through [hit testing](../../crates/console-application-status-bar/src/showing.rs) and
[panel selection](../../crates/console-application-status-bar/src/panels.rs). Compare
the painted icon bounds, selected action, requested tab and visible layer.
Verify that each tap opens its matching tab once and that the panel accepts
input until intentionally dismissed. Check the original and updated builds
with the same layout before attributing the symptom to a particular change.
