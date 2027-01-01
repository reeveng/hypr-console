# ConsoleOS acceptance cases

Start with **switching between two apps while a save is in flight**.
It gives the kernel an observable job before a full desktop exists. Then
keep those apps open through sleep, a lost connection and a service restart.
Run the same actions on the Linux desktop as a reference and on the installed
ConsoleOS image as each feature becomes available.

## What to build next

### A1 · Switch apps during a save

1. Boot a disposable image. Give editor A a one-time write grant for a
   test document. Open reader B with its own input field and no such grant.
   Put distinct unsaved markers in both. Start an independent busy worker.
2. Save `draft-01` from A. Hold the storage reply after the commit. While A
   waits, switch to B, type `B-only` and scroll. Require a visible response
   from B **before** releasing the reply. Try reading A's document from B.
3. Stop the storage service, replace it, then deliver the old reply late.
   Retry the same save with fresh transport authority and the same logical
   operation ID. Answer any new permission prompt explicitly.
4. Switch back. Verify A still has its own text, B received exactly one
   `B-only`, B's read was denied and only one revision exists. Reboot and
   reopen through a newly authorized reader. Compare the exact saved bytes.

**First kernel implementation.** Extend the [native session](../os_design.md#a-native-session-with-an-installed-rust-service)
with a second independent client. Use distinct messages in place of text
input, and record B's reply while A is parked. Run the busy worker variant
separately if needed. Assert one terminal result per transport request, one
publication across retries, rejection of stale grants and return of channel
credits and parent charges after teardown. The existing three-slot scheduler
bound only applies to its [documented configuration](../os_design.md#native-scheduling-and-interprocess-communication-milestone).
Keep the visible focus and scrolling checks open until real apps drive them.

### A2 · Close the lid, wake up and keep working

1. Open a terminal with a child waiting for input and a browser on a local
   test page. Have the child append a unique start marker once. Leave a
   second unsaved marker in a form and record the page's scroll position.
   Confirm that the named test server can return a fresh token before sleep.
2. Suspend by lid or power button. Disconnect the test access point during
   sleep. Wake with lock-on-resume enabled. Try typing before unlocking.
3. Require the lock screen to protect both windows. After unlock, check
   focus, both markers and scroll position. The child must still be waiting.
   Release it and check one start marker and one exit result. Input entered
   while locked must never reach either app.
4. While offline, open a local file and observe a bounded offline error for
   a new request. Restore the access point. Fetch a fresh token from a named
   test server with caching disabled. Check the returned body. Repeat with
   the network available throughout sleep.

Test [hibernate and cold restore](sleep-and-hibernation.md) separately.
Hibernate must continue live work. Cold restore may reopen saved windows
and directories but must never replay a terminal command. Start the session
keeper twice with an extra window open between starts. The extra window
must survive and no saved window may be duplicated.

## Why these cases come first

The following are aggregate observations from an Arch Linux ThinkPad T14
Gen 5, December 1–27, 2026, local time. They motivate the fixtures above.
The exact sequence of editing, saving and losing connectivity is synthetic.

| Source and selection | Signal | Test implication |
| --- | --- | --- |
| Habits daily files, adjacent foreground spans in the same file with matching end and start | 556 changes between the main terminal and browser across nine recorded days | Alternate focus repeatedly with work pending. Sampling can miss shorter switches. |
| System journal, pair each s2idle entry with its exit in the same boot | 81 complete pairs. One further exit starts the window and one entry has no matching exit before reboot. | Cover successful wake and a fresh boot after interrupted sleep. The journal alone cannot diagnose the unmatched entry. |
| First Wi-Fi association after each paired wake, before another suspend or reboot | 76 of 81 had a connection event within 30 seconds | Exercise both quick and delayed recovery. Association alone says nothing about DNS or application traffic. |
| Console timing log, `opening` from `console-bar` | Settings 190, Calendar 118, Music 87, Launcher 58 | Verify the actual panel and control reached, including repeated opens. |
| Same log, session and playback events | 262 saved layout-change checkpoints, 33 restore timing records, 79 music `sounding` records | Check window placement, duplicate restoration and audio continuity. |
| Kernel USB product records and package manager log | Repeated phone enumeration and eight completed package transactions | Exercise hotplug and installation. Enumeration alone does not establish a file transfer. |

Use the [timing schema](../crates/console-program-response-times/src/lib.rs) to
interpret `~/.local/state/console/waited.jsonl`. Benchmarks and automated
checks share this log. Counts refer to records, never guaranteed human
actions or successful interactions. The two Legion Go regressions below
come from separate device reports.

## Additional acceptance cases

Each row is a proposed test. P0 covers loss of work, loss of control and
isolation. P1 covers everyday functions on machines that support them.
Run A1 and A2 at P0. Record unsupported features separately from passes.

| ID | Action and interruption | Require for a pass |
| --- | --- | --- |
| P0-01 | Boot from a fresh installation. Launch Calculator, enter `12+34`, then `9/0`. Change format, quit, shut down and boot the same disk again. | See `46`, a recoverable error, then `4.6e1` on repeating the sum after reboot. Exit returns to a usable launcher. Check visible pixels and input as well as serial output. |
| P0-02 | Sign in, open an unsaved draft and use the desktop across 30 minutes **awake**. Repeat with sleep in the middle. Log out deliberately and sign in as a different test user. | The original session and draft survive past minute 31. Only deliberate logout ends it. The next user cannot see its windows, clipboard or private files. [Legion Go timeout](issues/2026-12-21-login-timeout.md) |
| P0-03 | Save v1. Replace with v2 on a disposable disk. Cut power before publication and after durable publication but before reply. Repeat with a full volume. | Before publication recover v1. After durable publication recover v2 and its receipt together. A lost reply and retry produce one v2. A rejected save preserves v1 and leaves the edit available for retry while the app lives. |
| P0-04 | Open a long local page, scroll, fault its renderer, then repeat under a bounded allocation load. Close and reopen the tab. | The replacement restores the viewport and takes input. Other apps remain usable. A quota failure affects only the offender. After close, check that grants, buffers and charges return to baseline. |
| P0-05 | Deny a file read, grant one read, then try writing. Give a fresh read grant and revoke it while the request is queued. Restart the service and reuse the old handle. | Only the first authorized read succeeds. No data reaches the denied caller, the file is unchanged, and each pending request settles once. |
| P0-06 | On a portrait panel in landscape mode, tap the center and edges of Wi-Fi, sound, battery and clock. Dismiss each panel quickly, reopen and operate a control. Repeat after wake. | Each tap selects only its matching panel or tab. The first control responds, the underlying app receives no tap and dismissal restores focus. [Legion Go touch regression](issues/2026-12-21-settings-top-bar.md) |
| P0-07 | Install an update on a disposable image. Interrupt staging and activation separately. Try damaged system data. Boot a known good generation again. | Start a complete generation or enter explicit recovery. Never launch a mixture. Refuse damaged media without modifying it. Saved user data survives rollback. |
| P0-08 | Start a child that reports progress through a pipe. Cancel while blocked, repeat with a child fault, then start another child. | The parent gets one exit or cancellation per child, reads end-of-stream, releases resources and can launch again. A late exit cannot kill the replacement. |
| P0-09 | [Back up both users](document-recovery.md), remove the original disk, install on a fresh disk and restore before first boot. | Compare every private document, settings, application and journal region. Preserve the fresh boot image. Both account owners reopen their own drafts. |
| P1-01 | Download a known archive from a local server. Drop the link midway, retry, extract, rename, copy, move and delete. Reboot. | No partial file is presented as complete. Compare names and bytes with the fixture, including Unicode. Files and directory listings agree after reboot. |
| P1-02 | Move a window to another workspace while typing. Paste multiline text into the other app, take a screenshot and dismiss a notification. | Input goes only to the focused field. Exact text arrives on explicit paste. The screenshot matches the visible workspace and the notification disappears once. |
| P1-03 | Start local audio. Change volume, mute, route to a paired headset, disconnect it and press Sleep. Wake and reopen the player. | Verify actual output on the selected sink, silence on mute and release of the sleep inhibitor on pause. Explicit sleep pauses playback. Reopen paused on the same item. |
| P1-04 | Attach a phone or removable test volume. Unplug during a copy and reconnect. Repeat with a USB keyboard removed while a modifier is held. | A failed copy reports interruption and keeps the source intact. The old device handle is invalid, the new device appears once and the next key is unmodified. |
| P1-05 | On the handheld, open Launcher with the pad, choose an app, drag with the touchpad, type with the on-screen keyboard, enter Game Mode and return. | One press produces one action. No game input leaks into the desktop or vice versa. On return the pad, keyboard and touch all work. |
| P1-06 | Change scale and brightness, connect an external screen, move the active window there and unplug while it has focus. Switch between battery and AC. | The window remains reachable, touch coordinates follow the display, battery state changes and saved settings survive reboot. |
| P1-07 | Set an alarm in a test clock, change civil time while a relative timer runs, sleep across the alarm and reopen Calendar. | Relative waits follow the declared monotonic clock. The calendar reflects the new local time and a due reminder is delivered once under the chosen wake policy. |
| P1-08 | Install a test app, launch it, update it while it is open, close it and uninstall. Repeat with insufficient disk space. | The running app stays consistent, relaunch selects the complete new version and uninstall removes its launcher entry. A failed upgrade leaves the old app runnable. |

## What can run today

Run `just consoleos-acceptance --long --require-all` to build the
[installed image](../crates/console-operating-system-consoleos/README.md)
and enforce all 19 cases. The command should currently exit unsuccessfully
because some cases still need unsupported devices. Without `--require-all`,
a failed suite still fails the command. Without `--long`, P0-02 remains
blocked even if the short account checks pass.

The [Rust runner](../crates/console-development-tasks/examples/kernel-usb/distribution/acceptance.rs)
records suite output, elapsed time, the raw disk SHA-256, gaps and case
results in `target/consoleos/acceptance/<sha256>/<run>/`. Each suite needs
its completion markers and a successful exit. The three repeated-session
suites must report all ten receipts once in order. The timed suites must
also run for at least 31 real minutes. A failing suite withholds
passes from every case that depends on it. Use its log for the first
failure. These results cover the installed Q35 guest. Physical model
results and Linux comparisons must be recorded independently.

| Recipe | Installed QEMU checks | Limits |
| --- | --- | --- |
| `just consoleos-verify` | Read the EFI executable from the built disk, check its sections, audit user entry and exercise the results policy. | A trusted local build registry. Firmware authenticity and physical secure boot remain open. |
| `just consoleos-check` | A1 client switch, real storage fault, retry and exact reopened bytes. P0-01, P0-03–05, P1-01, P1-04 keyboard and P1-08. Cold restore places the two text views once, restores scroll and leaves a new waiting child alone. | Fixed programs and records, synchronous disk driver, two workspaces. |
| `just consoleos-accounts-check` | A2 scrolled local HTML form, waiting child, power button, locked input, disconnected Ethernet, offline page and changed server bytes after DNS resolution. P0-02 isolation, P0-08, P1-02 and P1-07. | S0 idle with polling, isolated Ethernet, fixed child programs and UTC test clock. Wi-Fi and whole-session hibernation remain open. |
| `just consoleos-cycles` | Ten A1/A2 cycles in a single guest. Alternate connection loss and continuous service, then cold-boot the last committed revision. | Uses the same two bounded clients. |
| `just consoleos-checkpoint` | A2 saves the suspended machine, exits QEMU and restores in a new process. Verify locked input, form focus, scroll, both fields and positions, one child exit without replay and fresh server bytes. | QEMU stores and restores the VM. Native whole-session hibernation remains open. |
| `just consoleos-awake`, `just consoleos-long-run` | P0-02 authenticates and waits ten times for 187 seconds each. The latter also suspends each cycle. Both sign out, switch users and reboot. | The ThinkPad and Legion Go still need independent runs. |
| `just consoleos-devices-check` | P0-06 tab boundaries before and after wake, P1-04 two-block USB copy, PCM at two amplitudes and mute, keyboard navigation, tablet drag, external display removal under focus, persisted text size and intensity. | P1-03 lacks paired Bluetooth and music playback. P1-05 needs the handheld controller and touchpad. P1-06 needs a physical backlight, AC and battery. |
| `just consoleos-recovery-check` | P0-09 uses a verified external archive, a new installation and a cold boot with two sign-ins. | Host-assisted, stopped QEMU disks with the same account identities. |
| `just consoleos-update-check` | P0-07 interrupts staging and activation, boots two kernels, refuses damaged media and prevents a downgrade that would discard saved layout data. Both account owners reopen their own drafts after upgrade and rollback. | Trusted offline host installer. No signed rollouts. |

The [kernel recipes](../justfile) isolate individual mechanisms. Use
`just kernel-session` for preemption, channel credits, revocation,
replacement and pipe accounting, `just kernel-network` for a stalled
transmit, `just kernel-input-iommu` for DMA revocation and
`just kernel-hibernation` for one cooperative task restored in a fresh
guest. A successful single-task restore leaves the whole-session test open.

The next [protection-domain test](../os_design.md#native-protection-domain-separation)
combines A1 with a live local transfer. Stall the storage driver or filesystem
service and check that the transfer advances. Stall the network driver or
protocol service and check that the save advances. The existing recipes
still run disk or network code in the supervisor, so passing them leaves
this test open.

For Linux comparisons use `just desktop-checks`, `just panel-checks` and
`just browser-check`. The [existing checks](../crates/console-test-checks/src/lib.rs)
include restore (370–380), music (280–284), typing (400–420) and controller
ownership (490). `just device-checks-all` **only previews** device checks.
The [controller scripts](../scenarios/) supply input sequences. Add the
visible assertions above when replaying them.

For fast feedback before booting a guest, run the grant, publication,
service replacement and interrupted I/O tests on the host.

```sh
cargo test --locked -p console-kernel --test the_supervised_route
cargo test --locked -p console-operating-system-consoleos-interprocess-communication \
  --test the_document_channel --test the_publication
cargo test --locked -p console-kernel-paravirtual-devices -p console-network-service
cargo test --locked -p console-operating-system-unified-extensible-firmware-interface \
  --features virtio-block-recovery \
  --test the_network_restart --test the_durable_record --test the_recovery_queue
```

## Installed QEMU run on 28 December 2026

The 33 MiB disk with SHA-256
`d243e02f06f67f0d024ca0cc78c45deffdc360aa7049be906a39b4fc71f503f3`
booted on QEMU 11.1.2, x86-64 Q35 with OVMF. Its EFI executable had
SHA-256 `4166eeeb6ebafebf7b3f2815145b4ee2c77c2227032dd4673ac1e72ba7d2ef70`.
Rebuilding can change linker timestamps and debug identifiers. Keep the
original disk and its registry entry to repeat a run on identical bytes.

The long run recorded **14 passes and four unsupported cases**. The
strict gate returned failure as intended. The awake run lasted 1,915.10
seconds and the suspend run lasted 1,976.34 seconds. Each accepted new
input after minute 31, checked isolation at logout and reopened revision
10 after a cold boot. A separate short run on the same disk repeated the
six other suites with a revised driver and tested both private homes
across a system update. The two runs have separate reports under
`target/consoleos/acceptance/<sha256>/` in directories
`1798448896788596382` and `1798450649739296520` respectively.

| Case | Installed QEMU result | Observation |
| --- | --- | --- |
| A1 | Pass | The reader accepted edits and scrolled while the editor waited. After the storage fault and retry, a fresh reader opened the original bytes at revision one. |
| A2 | Unsupported | S0 idle and an entire VM checkpoint preserved a scrolled form, waiting child and edits. The Ethernet peer returned new bytes. Wi-Fi and kernel-managed whole-session hibernation are missing. |
| P0-01 | Pass | USB input and framebuffer pixels showed the sum, recoverable error and persisted format. |
| P0-02 | Pass | Both timed sessions survived. The second account had empty fields, clipboard and private draft storage. |
| P0-03 | Pass | The full-disk fault retained the edit and old revision. Killing the guest after publication recovered the new revision. Repeated retries kept one receipt per revision. |
| P0-04 | Pass | The scrolled page survived renderer replacement under allocation pressure. Reopening the tab returned control to the draft. |
| P0-05 | Pass | The reader saw a single authorized result. Denied, revoked, write and stale requests yielded no extra access. |
| P0-06 | Pass | The portrait tablet hit 24 targets across wake. Controls responded and focus returned to the editor. |
| P0-07 | Pass | Twelve damaged disks were refused unchanged. Interrupting three installation phases retained a complete generation. Both drafts survived rollback. |
| P0-08 | Pass | Cancellation, fault and successful completion each closed one child pipe and produced one result. |
| P1-01 | Pass | The interrupted transfer exposed no complete archive. The retried archive yielded the expected Unicode paths and bytes on disk. |
| P1-02 | Pass | Moving focus, explicit multiline paste, single dismissal and a pixel-exact screenshot all succeeded. |
| P1-03 | Unsupported | The recording captured full and reduced PCM output, silence and resumption. A music player and paired Bluetooth sink are missing. |
| P1-04 | Pass | Removing a keyboard with Shift held left no stale modifier. A replacement volume rejected the old handle and copied both blocks. |
| P1-05 | Unsupported | Keyboard bindings and an absolute tablet exercised the launcher, drag, on-screen keyboard and Game Mode. Physical pad and touchpad input remain open. |
| P1-06 | Unsupported | The focused window returned after display removal. Software intensity and scale persisted. The backlight and battery-to-AC transitions remain open. |
| P1-07 | Pass | The test calendar advanced a day. The relative timer and civil alarm each fired once after wake. |
| P1-08 | Pass | A failed upgrade preserved v1. A successful upgrade kept the running instance on v1, launched v2 next and removed its entry on uninstall. |

Both physical Legion Go regressions remain unverified. These results also
leave general desktop applications, production boot and update trust,
encrypted storage and whole-system performance comparisons open.

## Recording a result

Use disposable accounts, test media and copies of disks. Inject faults
only in fixtures. Record the case ID, image revision, target, input path,
fault point, expected and actual result, elapsed time and first failing
step. Set a finite timeout before each run. Keep serial events, observed
frames and reopened fixture bytes as appropriate. Record **pass**, **fail**,
**blocked** or **unsupported** separately for host tests, native QEMU,
installed ConsoleOS and each physical model.

For a longer run, alternate A1 and A2 for ten cycles without resetting
the image between cycles. Vary the saved marker each time. Check for
missed input, duplicate children, growing resource counts and stale data.
Finish with a clean shutdown and cold boot. Reopen the last confirmed save.
