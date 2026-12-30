# Keeping a session through power loss

The kernel can freeze a shell while its child process is running. On a
successful resume, the child continues and the same shell eventually gets
its exit status. Each terminal keeps its own scrollback, pseudoterminal,
history in memory, editor buffers and jobs. History is data. Resume never
feeds it back to the shell.

The shared contract lives in [console-operating-system-sleep](../crates/console-operating-system-sleep/src/lib.rs).
The provider's target determines how much state it preserves. A request
accepted by the OS can still fail later. Only the image writer can report
that a checkpoint is committed. Only the boot path consumes it.

## Linux

The packaged lid policy asks logind to suspend, then hibernate on battery
when supported. It falls back to suspend if that operation is unavailable.
The default delay is one minute. **Adaptive Sleep** offers longer delays
and a suspend-only setting. The countdown waits for battery power. Docked
behavior follows the host's policy.

Battery Settings and `console-power adaptive-sleep` read the saved preset
first. They use the packaged default only when the saved preset is missing.
If the selected file is unreadable or has no recognised directive, the
command prints `unknown` and Settings hides the delay picker. Availability
of **Hibernate Now** depends separately on logind's direct hibernation check.
See [logind](https://man7.org/linux/man-pages/man5/logind.conf.5.html)
and [systemd sleep settings](https://man7.org/linux/man-pages/man5/systemd-sleep.conf.5.html).

**Hibernate Now** and `console-resume hibernate` request direct hibernation.
They respect inhibitors, including active playback. A refusal leaves the
session running. `console-resume hibernate --simulate` only prints the intent.
The ordinary Settings **Sleep** action still pauses music first.

Before relying on power-off resume, verify that the machine has enough
protected disk swap for the image and that early boot can restore it. RAM
swap alone disappears with power. The image may contain passwords, keys and
private history. A positive logind capability check cannot test the wake
path. See [Linux sleep states](https://docs.kernel.org/admin-guide/pm/sleep-states.html)
and [Btrfs swap files](https://btrfs.readthedocs.io/en/latest/Swapfile.html).

### Checking continuity

Use a disposable guest with working hibernation. In two interactive Bash
terminals, unset `HISTFILE`, add different markers with `history -s`, and
record each shell PID. In each, open Vim with `vim -Nu NONE -n -i NONE`,
make a different unsaved edit and start a child using `:!`. Have each
child append its PID once to its own fresh file and wait for input.

Hibernate from a third terminal. Verify the guest powers off, then start
it again from the same disk. Release the children and check the following.

* Each file contains one line with the original child PID.
* Both Vim buffers are still modified and contain their respective edits.
* After leaving Vim, each shell has its original PID and only its own marker.

Local applications, including third-party ones, participate in the same
kernel image without a container. A remote peer can time out, a Bluetooth
device can disconnect, and a media player may need to reopen its output.
The OS cannot undo a completed external action or guarantee that a remote
service will accept a retry only once.

## Cold starts

Named sessions and ordinary login recovery reopen windows. For recognized
terminals, Console reconstructs a prompt using the available shell and
directory, even for older session records containing a foreground command.
An ordinary reboot loses purely in-memory state. Shell startup files and
application recovery features still follow their own policies.

On Linux, [program recovery](architecture/program-recovery.md) schedules
a draft checkpoint 30 seconds after the first unsaved change. Before
sleep or hibernation, Console asks registered programs to checkpoint
immediately. The wait is bounded, so a failed or late write can leave
recent edits unprotected. A cold launch can recover the last durable
draft even if no execution image survived. A live wake keeps the running
application and its newer edits.

## Native kernel experiment

`just kernel-hibernation` tests one cooperative ring-3 task in QEMU using
a marked scratch disk. It saves registers, floating-point state and the
writable stack, rejects a damaged image, and resumes the repaired image at
the instruction after the checkpoint. The task combines three saved values
to return 42. A fresh kernel rebuilds the mappings and clears the commit
record before dispatch. A crash after that point can lose the task.

The disk checksum detects accidental damage. The experiment has no
encryption or authentication. It is confined to test data. Whole-session
support still needs task and resource freezing, persistent device state
or reconnection, protected storage, lid events and platform power control.


## Whole VM checkpoint

`just consoleos-checkpoint` saves a disposable Q35 guest after the guest
has locked the session and parked the applications. QEMU writes RAM, CPU
and device state to a private temporary directory and exits. A new QEMU
process uses the same firmware variables and disk. It restores the stopped
machine before the test presses the power button.

The test rejects a different account key and compares the entire scrolled
browser image after unlock. It types into the still-focused field, checks
both unsaved drafts and their placement, resumes the original blocked
child once and fetches changed data over the isolated network. A second
child start or a fresh kernel boot in the destination fails the check.

This is host-assisted recovery for test data. The VM state contains
unencrypted private information and is removed with the fixture. The
kernel still needs its own protected checkpoint and device recovery for
a physical system. The separate cold-start test restores only saved view
positions and scroll. It never resumes or replays a child.
