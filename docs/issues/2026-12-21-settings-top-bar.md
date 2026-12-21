# Settings intermittently inaccessible from the top bar

Missed taps fixed in source · Pending device verification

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

## Reproduction and verification

Use the top placement with no hidden items, optional Settings shortcuts
or applets. This matches the saved preferences carried over from 0.1.18.
Try a single tap on each of Sound, Bluetooth, Wi-Fi and Battery, then
switch between them with Launcher open and after dismissing Control Center.
Compare with Legion Right. Repeat after suspend and resume.

Trace [pointer down and panel dispatch](../../crates/console-status-bar/src/bin/console-bar.rs)
through [hit testing](../../crates/console-status-bar/src/showing.rs) and
[panel selection](../../crates/console-status-bar/src/panels.rs). Compare
the painted icon bounds, selected action, requested tab and visible layer.
Verify that each tap opens its matching tab once and that the panel accepts
input until intentionally dismissed. Check the original and updated builds
with the same layout before attributing the symptom to a particular change.
