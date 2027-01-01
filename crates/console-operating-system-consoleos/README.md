# ConsoleOS on x86-64

The raw disk boots through UEFI into the native Rust kernel. The guest uses
its own memory manager, interrupt handlers, user-mode entry, framebuffer,
xHCI keyboard and VirtIO block queue. No Linux kernel, shell, libc, rustix,
display server or init system runs in the guest.

For a stopped installation, see [backup and recovery on another
disk](../../docs/document-recovery.md#native-consoleos). Run
`just consoleos-recovery-check` for the two-account replacement test.

## Native graphical launcher

![ConsoleOS home screen captured at 1280 × 800 in QEMU](../../docs/consoleos-launcher.png)

Tap a tile or use its shortcut. Editor and Reader keep separate text fields.
Select Save in Editor to review a write. After granting access, select
Editor in Reader to collect the receipt. Open in Reader asks for a separate
one-time read grant. The [calculator](../../docs/consoleos-calculator.png)
accepts taps and keyboard input. Home or Esc returns to the launcher.

The [native launcher](../console-application-native-launcher/src/lib.rs)
owns the state machine, layout and hit testing. It draws through the
[`DrawingSurface` contract](../console-program-contract/src/services/desktop.rs).
The [native display provider](../console-operating-system-consoleos-display/src/drawing.rs)
binds it to the framebuffer. Firmware selects the installed session or
the calculator preview at the [boot boundary](../console-operating-system-unified-extensible-firmware-interface/src/generation.rs).

Backtick opens Controls. Use the arrows to select a tile, Enter to open
it and Esc to return. Moving the selection repaints just the two affected
tiles. Controls, the keyboard, Move, Game Mode, Audio, Packages and the
status panels use the launcher's graphics. Navigation acknowledgements go
to the serial log. Messages and errors appear below the panel. Covered
launcher buttons ignore taps.

The preview and displays smaller than 640 × 400 use text output.
Sign-in and the browser have their own views.
The launcher draws one full-screen view at a time. Independent graphical
clients would also need buffer ownership, presentation and input routing
across process boundaries.

### Input delay

Open **Settings → General → ConsoleOS VM → Input delay** on the host.
Choose 0, 4, 8, 12 or 16 ms. The default is 0 ms. Saved choices including
16 ms still take precedence. The Wayland viewer
checks for changes once a second between interactions. Selecting 0 ms
lets it check for a new frame immediately after a press. Further presses
in a burst cannot postpone the first scheduled check.

The setting affects the first frame request after a key press or tap.
It leaves the input transport, key release timing and 1 ms limit unchanged.
The viewer reads `consoleos-input-delay-ms` from
[Console defaults](../console-device-preferences/README.md). Session startup imports the old
single-value file when the key is missing. The viewer can still read it
before migration. QEMU's own GTK, SDL and Cocoa windows manage their own
refresh timing.

### Scheduling

In the two-vCPU Q35 VM, CPU 0 boots the guest and keeps ownership of input,
foreground dispatch, rendering and presentation. Both virtual processors
have the same advertised capabilities. Keeping the UI on the boot processor
avoids transferring device and interrupt state. CPU 1 runs the preemptible
background worker while a draft reply is pending. If startup times out,
the guest commits to local idle turns and rejects late worker registration.
QEMU services the VirtIO disk on a separate I/O thread. The host can move
either vCPU between physical cores.

The public image can accept keyboard and pointer events through a 64-slot
queue in the shared display's control page. The runner waits for the guest
to acknowledge the protocol before using it. Account images and older
guests retain USB. The guest consumes at most one queued edge per idle
turn and clears each consumed slot. Physical device reports take priority.

The guest marks the shared framebuffer busy while drawing. It publishes
the first and exclusive last pixel of the changed span. The runner compares
and copies that span into the viewer snapshot when it sees consecutive
generations. It retries an unstable read and takes a full frame after a
missed update or on older guests. A screen change can still cover the
entire display. The runner blanks its snapshot on the first frame request
that observes a seat change or after 250 ms of continuously unstable reads.
Recovery requires a stable full capture. The Wayland viewer accepts input
while waiting for its single outstanding frame callback. The runner sends
the first changed row and the exclusive end row with the shared snapshot.
When the compositor releases a buffer, the viewer repairs all rows that
buffer missed and reports only the latest damage to the compositor. A
new buffer, a resize or expired history requires a complete copy. The
viewer uses `wp_viewporter` for compositor scaling when available.
Guest rendering remains software based.

On Linux with a systemd user manager, the VM runner requests a transient
scope with CPU weight 400 before starting QEMU and the viewer. This gives
the group a larger share under contention without reserving CPU time.
If the scope is unavailable, the runner continues with inherited scheduling.
Set `CONSOLEOS_SCHEDULING=inherit` to skip the request.

### Launch budget

Run `just consoleos-launch-check` on a KVM host. The target is **under
1 ms** for every measured transition. A single result at or above 1 ms
fails the run. The same check runs under software emulation when KVM is
unavailable. At 720 Hz a refresh takes about 1.39 ms. This software
budget excludes physical input and scanout.
The [test sequence](../console-development-tasks/examples/kernel-usb/distribution/window/latency.rs)
uses a fresh copy of the installed image and runs three rounds in one VM.
It covers keyboard and tablet input, app switches, permission prompts,
the four status panels, display settings, controls and returns to Home.

The timer starts before the viewer sends input and ends when the final
changed 1280 × 800 frame is available from shared memory. The runner
compares the changed pixels and requires a nonblank screen after the
expected guest message. Each timing includes the configured delay and any CPU
contention. The runner also reports host input submission, first observed
change and final capture time. A package change shows a pending message
while storage verifies the write. Only the final frame counts against the
limit, even when the pending message appears earlier. The runner reads the
preference once per run. By default the timer stops at capture.

Add these options to `just consoleos-launch-check`.

- `--usb` forces the USB comparison path. Put it first when combining options.
- `--wayland` opens the real viewer and extends timing through its next
  compositor frame callback. Keep the window visible during the test.
  Boot, physical input and scanout remain outside the timer.
- `--guest-load` switches to 174 transitions. Approve a save, check that
  the CPU worker was preempted and resumed while Editor waited, then type,
  scroll and switch apps for 21 rounds before collecting the receipt.
  Setup and completion count toward the same limit.
- `--stress` extends the guest-load sequence to 363 timed transitions.
  Each round pairs installation with Files and launches Probe alongside
  Calendar. It checks both acknowledgements, updates and removes the app,
  and forces a browser allocation failure and renderer replacement.
  The simultaneous key pairs use USB even when single events use the queue.
  Combine either workload with `--wayland` to include the compositor.

### Two-vCPU measurements

These QEMU/KVM runs used 256 MiB of guest memory, a 1280 × 800 shared
framebuffer, CPU weight 400 and a 0 ms viewer delay. The host was also
compiling Rust crates. Each row represents one run under changing host load.
All runs exceeded the strict 1 ms budget.

| Workload | Under 1 ms | Median | 99th percentile | Slowest |
|---|---:|---:|---:|---:|
| Standard through capture | 25/168 | 10.80 ms | 30.03 ms | 45.37 ms |
| USB comparison through capture | 0/168 | 13.88 ms | 61.37 ms | 75.59 ms |
| Stress through capture | 18/363 | 14.15 ms | 113.65 ms | 135.74 ms |
| Standard through Wayland callback | 0/168 | 34.10 ms | 76.12 ms | 87.13 ms |

The 99th percentile uses nearest rank. Median host input submission was
0.053 ms with the queue and 4.152 ms with USB. All 168 queue submissions
took less than 1 ms. During stress, the median first change for 21 removals
was 0.83 ms and the median final frame took 53.64 ms. The longest stress
sample was a package update. In the Wayland run the median time from final
capture to callback was 21.89 ms. These timings include host scheduling
and QEMU and cannot isolate guest execution time.

The [earlier measurements](../../docs/omarchy-consoleos-vm.md#scheduling-under-contention)
used a different CPU configuration and budget.

## Quick test VM

Run these commands from the repository root with Nix (nix-command and flakes),
Rust with the `x86_64-unknown-uefi` target, QEMU x86-64 with
file migration and split OVMF firmware. The first run builds the native
packages and kernel, boots through firmware and saves a clean launcher.

```sh
just consoleos-test
just consoleos-test --reuse --repeat 5
just consoleos-vm --reuse
just consoleos-test --cold
```

The default test launches the selected Probe version, enters `12+34` over
the USB keyboard, waits for Calculator to display a result and requires a
clean guest exit. Run `just consoleos-check` to verify the actual digits on
the framebuffer and check that calculations stay out of the serial log.
Each run gets a new 33 MiB disk, two virtual CPUs, 256 MiB of RAM and no
network. The window uses the same machine and discards edits on exit.
Use `just consoleos-boot` below for persistent work.

By default the runner rebuilds changed inputs, prefers KVM when accessible
and uses software emulation otherwise. Use `--accel tcg` or `--accel kvm` to
choose explicitly. The printed first-response time starts at QEMU launch
and ends after a real key response. It excludes builds and cache preparation.
`--cold` bypasses the checkpoint for boot tests. `--reuse` skips package and
kernel builds and ignores source changes. Run without it after editing.
The [Rust runner](../console-development-tasks/examples/kernel-usb/distribution/vm.rs)
and the host Wayland viewer are built on first use. With `--reuse` the
recipes run the prepared binaries directly when available.

The runner keeps one disk and memory pair under `target/consoleos/vm/`.
It checks the disk, memory, QEMU binary, firmware, expected serial messages
and machine arguments before restoring. An incompatible cache is rebuilt on a normal
run and refused with `--reuse`. Treat this cache as trusted local build
output. Never import someone else's VM memory. The runner only captures
the fresh anonymous launcher before input. First boot may initialize the
two home journals and their selectors. The runner checks the surrounding
bytes and pairs the resulting disk with that exact memory snapshot.
Test disks and serial logs live under `$TMPDIR` for the run.
Failures print the end of the serial log.

### Configure packages

[nix/consoleos.nix](../../nix/consoleos.nix) imports the repository's
Calculator setting and adds Probe v1. To select a different package set,
save a module like this as `my-vm.nix` and run
`just consoleos-test --config my-vm.nix` or `just consoleos-vm --config my-vm.nix`.

```nix
{ consolePackages, ... }:
{
  environment.systemPackages = with consolePackages; [ calculator probeV2 ];
}
```

The [module evaluator](../../nix/consoleos-vm.nix) uses the pinned nixpkgs
and builds native files in the host Nix store. No store is mounted in the
guest. The installed disk requires Calculator. Select it directly or set
`programs.calculator.enable = true`. Choose at most one of `probeV1` and
`probeV2`. To test an empty Probe slot, use `--config configuration.nix`.
The guest checks Calculator against the embedded binary and only accepts
the two approved Probe images. Disposable guests also have a separate
user-mode test slot.

### Run a native Rust program

```sh
just consoleos-test --config nix/consoleos-checksum.nix
just consoleos-test --reuse --repeat 5
```

The [example](../../nix/consoleos-checksum.nix) builds a [CRC-32 test](distribution/checksum.rs)
in the Nix store. The Rust runner loads it into the disposable disk and
presses `1` at the launcher. ConsoleOS runs it in user mode before the
normal smoke test or keyboard script. In a window press `1` yourself.
The installed system and persistent disks have no test loader.

To supply a test, save this module alongside `my_test.rs` and pass its
path to `--config`.

```nix
{ nativeTest, ... }:
{
  programs.calculator.enable = true;
  test.program = nativeTest ./my_test.rs;
}
```

```rust
pub fn test() -> u64 {
  let input = core::hint::black_box(21_u64);
  u64::from(input.wrapping_mul(2) != 42)
}
```

Return zero for success. Nonzero status, a fault, an unsupported system
call or exhausting the timer budget fails the test. Write freestanding
`no_std` code with stack-local data. The [entry shim](distribution/test_entry.rs)
provides the native exit call. There is no Linux application runtime,
dynamic linker, allocator or standard library in the guest.

For a prebuilt executable, set `test.program = ./my-test.elf;` or run
`just consoleos-test --reuse --elf ./my-test.elf` to replace the test for
one invocation while keeping the checkpoint. The [linker script](distribution/test.ld)
defines the supported format. It is a static little-endian x86-64 ELF
executable with one read-execute load segment at `0x400000000000`.
Code and constants share a 4096-byte page. The stack has a separate
4096-byte page. The program exits with `int 0x80`, RAX zero and RDI set
to the status. The kernel checks the entry offset and reclaims the
child's resources before reporting completion.

### Write a test

```sh
just consoleos-test --reuse --script crates/console-operating-system-consoleos/distribution/editor.json
```

Each JSON pair sends a QEMU key name or chord (such as `shift+equal`)
and waits for an exact new serial line without the `console-kernel: `
prefix. The [example](distribution/editor.json) switches away from an
edit and checks it on return. End at the launcher. The runner sends the
last Escape and checks the exit status. A guest has 90 seconds to finish
and each key response has a 10-second limit.

Calculator reports `Calculator input updated`, `Calculator result displayed`
or `Calculator error displayed`. The serial log reveals activity and timing
but omits expressions and answers, including when a locked session resumes.

## Persistent sessions and standalone images

Use `just doctor consoleos` to check the build host and native dependency
graph. `just package consoleos` builds an audited, compressed template.
For a stopped single-user VM, `just consoleos-update-release` fetches and
verifies a published build before switching generations. See
[operating system releases](../../docs/console-releases.md) for the build
list, prerequisites and rollback commands.

From the repository root, use `just consoleos-image` for a fresh 33 MiB
`target/consoleos/consoleos.img`. The build needs Rust with
`x86_64-unknown-uefi` and the x86-64 GNU ELF toolchain. Calculator is a
freestanding flat binary. The ELF target selects the object format. The
linker rejects unresolved symbols and the build checks the guest dependency
tree for Linux providers, libc and rustix.

Run `just consoleos-install` or `just consoleos-install accounts` to prepare
a session without opening a window. Both boot commands can do this on first
use. They use the existing verified image or build one if it is missing.
Reinstalling keeps the current session. Use the update commands below to
change its generation. Subsequent boots use the prepared Rust launcher
directly. Run `just consoleos-image` to rebuild it after source changes.

Run `just consoleos-prepare` to do the one-time firmware work before opening
the first window. Otherwise the first launch prepares it automatically.
Preparation boots an EFI-only scratch disk and saves the machine just
before the kernel opens the session. Every launch checks the installed
disk and loads its current accounts, applications and files. An account
disk still starts at sign-in. No keys, documents or unlocked session go
into the firmware cache.

The launcher checks the kernel, machine configuration, CPU, QEMU, firmware
and saved memory before reuse. Treat `target/consoleos/boot/` as trusted
local build output. Never import another machine's saved memory. A cache
miss triggers preparation. Older kernels without the preparation step
boot normally. Use `CONSOLEOS_COLD=1 just consoleos-boot` or
`CONSOLEOS_COLD=1 just consoleos-accounts` to bypass the cache.

Measure with `just consoleos-startup --prepared`. It times three launches
from starting the Rust process through the first Calculator key response,
checks a saved draft, then checks sign-in on a separate two-account disk.
The timer includes disk and cache verification. It excludes preparation,
compilation and window rendering. `just consoleos-startup` measures both
installs and a full cold boot, timing QEMU separately from disk checks.
Both tests use disposable disks. Set `CONSOLEOS_ACCEL=kvm` or
`CONSOLEOS_ACCEL=tcg` to force hardware or software emulation.

`just consoleos-boot` starts QEMU with a separate persistent
`target/consoleos/session.img`. It requires QEMU x86-64 and split OVMF
firmware. EFI variables have their own disposable storage so firmware
cannot save them on the verified disk. The image expects a specific legacy VirtIO
queue. The default interactive VM has a keyboard and an absolute USB
pointer. There is no physical installer.

The host uses a local QEMU window when GTK, SDL or Cocoa is available.
This mode has no network adapter. On a Linux host with Wayland and a
headless build of QEMU, the launcher opens the project's
[guest display](../console-draw-surface/examples/guest-display.rs).
Use `CONSOLEOS_DISPLAY=wayland just consoleos-accounts` to select this
viewer explicitly. The launcher supplies a private 4 MiB fixed-size
memory file through QEMU's `ivshmem-plain` device. The guest draws its
1280 × 800 framebuffer there after acknowledging the display format.
Firmware and older guests still use VGA capture. The viewer receives only
pixel data and sends input over private pipes. Only the runner writes the
input queue on the host. Rebuild prepared launchers
after changing the virtual display device.
This viewer also provides the isolated Ethernet fixture described below.
Shift+F6 toggles its link. F6 requests a new token. Shift+F9 presses the
virtual power button on the two-account image. The automated device
checks attach additional peripherals, including a second display.

`just consoleos-accounts` creates a separate VM with two random 128-bit
access keys in `target/consoleos/accounts/keys.txt` (mode 0600). Type a
32-digit lowercase hexadecimal key and press Enter. F9 locks, F12 signs
out and Esc from the sign-in screen exits. Only the original key unlocks
a session. Signing out clears unsaved work. The anonymous image has a
single public session and no lock. If the first installation stops after
staging the keys, rerun the same command. It resumes only with the original
pending keys. If a previously installed disk goes missing, preserve the
account directory for recovery.

On the two-account image, F9 and suspend clear the local clipboard and
the in-memory screenshot, including an open preview. Unlocking restores
the draft, reader position and local HTML form. Copy or capture again
after unlocking. This prevents accidental reuse and does not erase the
original document, saved files or a host VM checkpoint.

For a quick recovery check, press F1, type a short draft, then press F4
and Y. The reader opens while the editor is waiting for its reply. Type
in the reader, press F8, then F1 and Y to approve the retry. Press F1
again to collect the receipt. After a clean exit and restart, F1 then F3
should show the original draft with one revision.

| Key | Action |
| --- | --- |
| C in the launcher | Enter an expression in Calculator. Enter evaluates it and F changes number format. |
| F1 or F2 | Switch between the editor and reader. Each holds up to 64 bytes of ASCII text including line breaks. The reader has a separate scroll position. |
| F3 | Reopen the saved draft in an empty editor. In Reader, request one read after the save completes. Y queues it, Enter delivers it and X revokes it. |
| F4 in the editor | Review one write. Y publishes and switches to the reader. N keeps the edit. |
| F1 with a pending save | Return to the editor and deliver the result. |
| F8 in the reader with a pending save | Reopen storage and discard the old reply. F1 and Y retry the same revision with fresh approval. |
| F5 in the launcher or either text field | Open the local HTML page. Tab enters or leaves the 15-byte form field. Use arrows to scroll. Outside the field R faults the renderer and L repeats under allocation pressure. |
| F6 | Acquire a lease, resolve `console.test` and fetch four fresh bytes on the isolated network. |
| F7 | Start or resume a waiting child. F10 starts or cancels a blocked stream. F11 starts a child that faults. |
| Page Up, Page Down | Move the focused text view to the other workspace or switch workspaces. |
| Home, End, Tab | Copy the focused text, paste it or dismiss the notification. |
| Insert, Delete | Capture the workspace or show the last capture. |
| Backtick | Open the directional launcher. Arrows select and Enter opens. Keyboard shows a touch keyboard for the active text view. Move accepts a drag between the outer quarters. Game Mode counts directional events until Esc. |
| W, Q in the launcher | Save view placement and reader scroll or restore them once to a fresh session. F3 reopens the saved document separately. |
| Z, Y in the launcher | Change text scale or software intensity. Scroll Lock switches to the optional external screen. |
| A in the launcher | Open the AC’97 calibration player if attached. Space plays or pauses, arrows set volume, M toggles mute and S requests idle sleep. |
| G, H in the launcher | Open the read-only USB test volume or copy one block. Complete both blocks before extracting. |
| K, T, D in the launcher | Visit the UTC test calendar, arm a relative timer and civil alarm, or advance the date one day. Revisit to collect due reminders. |
| L in the launcher | List packages. I installs Probe, P runs or resumes it, U updates, X closes and R removes. |
| V in the launcher | List files. B fetches one part of the test archive. After both parts, E extracts, N renames, O copies, M moves the copy and J deletes the renamed file. |
| Esc | Close the current view, return to the launcher or exit from the launcher. Unsaved fields last only for this boot. |

Calculator enters user mode for each evaluation. The HTML renderer runs
with a separate address space and an allocation budget. The [editor,
reader and storage process](../console-operating-system-unified-extensible-firmware-interface/src/userspace/scheduled/desktop.rs)
run in private ring-3 mappings. The supervisor copies bounded requests,
owns the disk and caches visible text for repainting. After mount, the
desktop reads confirmed records from memory. Drafts, package changes,
directories and settings use one outstanding replacement at a time.
The session checks one queue completion per turn after input and drawing.
Only a flushed, verified readback publishes the new record. Concurrent
writes and reads of the pending record report unavailable. The draft
reply waits for Editor focus. F8 can replace the storage process once
the write completes. Boot, test program and removable media reads can
still wait for devices.
The terminal, worker and Probe each have a separate address space. The
terminal runs fixed test programs. A command shell is still missing.
The separate `just kernel-session`
experiment runs a ring-3 editor, reader, worker and replaceable storage
service with real preemption, channel credits and process grants. Its
[serial permission prompts](../../docs/architecture/application-permissions.md#native-kernel-and-user-space)
are specific to that experiment.

### How the native session saves a document

The [scheduler](../console-operating-system-unified-extensible-firmware-interface/src/userspace/scheduled/storage.rs)
accepts a mounted service with a permission contract. The standalone
scheduling check uses a volatile record. A failed mount stops the session.
The installed desktop uses the separate queue described above.

After permission review the storage process asks to commit a document.
Each attempt starts a [filesystem](../console-operating-system-unified-extensible-firmware-interface/native-storage/filesystem.rs)
and a [block driver](../console-operating-system-unified-extensible-firmware-interface/native-storage/block_driver.rs)
in separate user processes with private page tables and job budgets.
The [block channel](src/block_channel.rs) permits one request at a time,
charges for the message and up to one 512-byte sector, and checks both
endpoints. The driver proposes commands for two volume-relative sectors.
The supervisor validates each command against the outstanding request and
owns device registers, DMA buffers, and physical sector translation.

A new publication reads the vacant selector, writes and flushes the body,
then writes and flushes the selector. Cancellation refunds channel credit.
A write may already have reached the disk. Recovery checks the selected
body and confirms it with a flush. The [receipt schema](src/publication/record.rs)
checks the retained 16 bytes. Replacement verifies the reopened document
before reconnecting the client. [Channel tests](tests/the_block_channel.rs)
cover lost replies, backpressure and expired grants.

The [document transfer contract](../console-program-contract/src/services/document_transfer.rs)
requires explicit consent and a matching reopened revision and payload.
The QEMU adapter offers one eight-byte echo to its local gateway on a
subsequent boot. Denial skips network startup. Once the source is confirmed,
a separate prompt offers to save a local copy during the echo. The connected
installer reserves sectors 10 and 11 for that immutable copy. The source
stays at 8 and 9. Use a fresh marked scratch disk for this experiment.

The [connected session](../console-operating-system-unified-extensible-firmware-interface/src/userspace/scheduled/session/connected.rs)
keeps the filesystem, block driver, protocol and link driver in four private
address spaces. Each has a job and a process-local endpoint. While both
paths are active, each gets a turn before the other takes a second turn.
Each path yields before every user trap and between network polls. Each service
call allows 64 traps. A driver can spend up to 1,024 traps reaching a call,
with 1,024 total for the link and 4,096 per block request. Progress assumes
timer delivery and responsive virtual hardware. The supervisor still owns
device registers and DMA buffers. Physical DMA isolation remains unverified.

Run `just kernel-session` for the offline cases. The
[connected test](../console-operating-system-unified-extensible-firmware-interface/tests/the_connected_session.rs)
checks both refusals and stalls each driver in user code. The other operation
must finish after timer preemption and before the stalled driver expires.
A later boot must reopen the saved copy. On Linux with QEMU and OVMF, run these
commands in order. Other firmware builds can replace the same EFI file.

```sh
package=console-operating-system-unified-extensible-firmware-interface
cargo build --locked --release --target x86_64-unknown-uefi \
  -p "$package" --features native-session,native-network
CONSOLE_CONNECTED_EFI="$PWD/target/x86_64-unknown-uefi/release/console-kernel.efi" \
  TMPDIR="${TMPDIR:-/var/tmp}" \
  cargo test --locked -p "$package" --test the_connected_session -- --ignored
```

## Storage and recovery

The MBR is followed by a seat record and a layout marker. Sectors 8–15
hold preferences and drafts for two users. Calculator occupies 16–23.
Probe occupies 24–27, legacy directories 28–31, display settings 32–35
and layout checkpoints 36–39. The FAT16 EFI partition starts at sector 2048.
Preferences, drafts, Probe, display and layout use alternating slots. A sequence and its data
share one checksummed sector. The draft's sequence is the save ID. Its
single writer may retry the latest exact save. The loader rejects damaged
records and invalid histories. This assumes sector atomicity and honest
flush completion. A torn sector may require recovery.

The `APPS0005` layout stores a fresh installation prefix in sector 80,
mount selectors in 81 and 82, and separate journals in 88–343 and 344–599.
The prefix and seat number identify a volume. The journal assigns immutable
item IDs within it. On first boot the loader copies the legacy directories
and leaves the original sectors intact. An interrupted import resumes before
login. Once active, each volume replays only its journal. The loader refuses
damaged or missing selectors beside existing volume data.

The [boot file manager](src/filesystem/folders.rs) accepts four files per
account, 26-byte UTF-8 paths and 80 bytes per file. Before submitting an
edit it checks names, available slots and lengths under the current read
grants. Only a listing needs the compact directory representation. Extraction
reads and verifies the pinned, two-part Unix ar fixture. The versioned
filesystem resolves conflicts and applies each edit. Moves retain identity,
while copies and recreated names get fresh IDs. Each change appends a record
and consumes journal space. There is no reclamation yet. When full, the
service refuses further edits.

Rebuilding leaves the session on its installed generation. With QEMU stopped,
`just consoleos-update` stages a complete new disk, copies the private sectors, checks readback and switches by atomic rename. `just consoleos-rollback`
uses the previous system with the latest private sectors. For the two-account
VM use `just consoleos-accounts-update` and `just consoleos-accounts-rollback`.
Those commands retain the original seat record without reading the keys.
The installer refuses to copy homes between different seats. A downgrade
that would discard a populated record is refused. The tools lock
against each other. Keep independent backups outside `target/`, which build
cleanup can remove. A missing build registry or unknown disk hash requires
manual recovery. Preserve the affected image.

The local registry covers the immutable bytes of each build. It trusts
the build host and its directory. The kernel checks Calculator against the
embedded approved bytes. These checks detect damage. Authentication of
the boot chain, encrypted user data, isolation of the supervisor and
physical-device qualification remain open. The VM host is
trusted and can inspect the serial log and disk contents. Keep personal data off these images.

## Sleep and test devices

On the authenticated Q35 fixture, the ACPI power button locks the seat and
suspends application dispatch. A second press wakes to the lock screen.
The APIC wakes the idle CPU to check the button and drain input. RAM and
peripherals stay powered. This tests S0 idle. It gives no evidence about
physical sleep power or whole-session hibernation.

`just consoleos-checkpoint` saves the suspended VM, waits for QEMU to exit
and restores the guest in a new QEMU process. It checks the lock, the
waiting child, workspace placement, both edits, the focused HTML field
and a new network response. The network check expects a first F6 exchange
on generation 49152. No exchange may retire before the correct account
unlocks, even after a refused key. Unlock runs one DHCP and DNS check on
generation 49153. The next F6 downloads the changed file on generation
49154. The temporary memory image contains private
guest state. This test uses disposable credentials and host-managed
memory capture. Kernel-managed hibernation currently covers one task.

The network fixture uses QEMU user networking for DHCP and one local
[DNS and TFTP peer](../console-development-tasks/examples/kernel-usb/resolver.rs)
over two anonymous pipes. QEMU mirrors outgoing frames to the peer and
injects replies in the opposite direction. It has no upstream resolver. The guest accepts
only an exact, pinned answer with TTL zero. The peer serves three fixed
test files. The [DNS codec](../console-network-service/src/dns.rs) can also
encode recursive A and AAAA questions for ASCII hostnames. It checks the
resolver endpoint, transaction, echoed question and all direct answers
before returning the first address. It accepts up to eight records in a
512-byte UDP reply. Aliases, referrals, extra sections and truncated replies
are unsupported. The isolated guest has no upstream DNS or Internet route.

After a successful network operation, sleep arms one reachability check
for the same account. It never replays a file request. A timeout leaves the
desktop usable and F6 can start a new exchange after clean device reset.
The Network panel reports per-session byte counts for Files, the panel,
F6 diagnostics and reconnects when you activate Test Ethernet. Sign-out
clears the counts. See [network accounting](../../docs/architecture/network-activity.md#native-consoleos).

Run `just kernel-network-driver` for the separate [Linux Wi-Fi driver
prototype](../../docs/architecture/linux-network-driver.md). It boots two
isolated VMs and tests WPA2 association, DNS, authenticated HTTPS and
a fresh fetch after reassociation. The installed desktop still uses the
VirtIO Ethernet fixture. Physical Wi-Fi and general Internet access remain open.

Run `cargo test -p console-network-service reconnect` without QEMU to
cancel a lookup and exercise a new lease, ARP, DNS and download through
the Ethernet stack. The replacement socket receives the previous DNS
transaction first. Only the current answer can start the file transfer.

The device check attaches a portrait VGA panel and a 2560×1600 Bochs
display behind a single PCIe root port. The guest handles removal through
Q35 ACPI hotplug. Both displays must be present at boot. The AC’97 test
uses synthetic PCM and records WAV output. It does not record host input.
The hardware assumptions are specific to the QEMU implementations of
[AC’97](https://raw.githubusercontent.com/qemu/qemu/master/hw/audio/ac97.c),
[Bochs display](https://raw.githubusercontent.com/qemu/qemu/master/hw/display/bochs-display.c)
and [PCI removal](https://raw.githubusercontent.com/qemu/qemu/master/hw/acpi/pcihp.c).

## Evidence

- `just consoleos-verify` checks the FAT layout and extracts the actual
  EFI application from the disk. It checks the entry point, import tables,
  section permissions and alignment, then audits the scheduled user-mode
  entry and trap instructions. Acceptance runs this audit before starting
  any guest. It rejects templates with user records and keeps private copies
  of the blank disk and the test driver for the whole run.
- `just consoleos-check` uses private copies, USB events, serial milestones,
  QMP framebuffer snapshots, disk-full injection, abrupt stops and cold
  boots. It also checks damaged media for refusal without writes.
- `just consoleos-accounts-check` uses disposable keys. It checks a waiting
  child, two text views, a scrolled tab, a network outage, lock and logout,
  clipboard, notifications, screenshot pixels and clock changes.
- `just consoleos-devices-check` tests touch targets, display removal,
  removable storage, keyboard bindings, PCM output and display settings.
- `just consoleos-cycles` combines ten save interruptions, wake cycles,
  waiting children and fresh network responses. It signs out, checks
  isolation and reopens revision ten on a cold boot.
- `just consoleos-awake` and `just consoleos-long-run` add ten 187-second
  waits to the awake and suspend variants respectively.
- `just consoleos-acceptance --long` records all installed-image runs in
  `target/consoleos/acceptance/<sha256>/<run>/results.json`. Omitting
  `--long` leaves the duration check blocked. Use `--require-all` to make
  any blocked or unsupported case fail the command. The isolated LAN uses
  QEMU network filters and inherited pipe descriptors under `/dev/fd`.
- `just kernel-session` checks two client channels, one-time permissions,
  queued revocation, storage replacement, late replies, progress pipes and
  parent accounting across nine guests.
- `just consoleos-update-check` interrupts offline staging and activation,
  boots two kernel builds and checks that rollback retains the newer draft.
  It also reopens both private drafts after upgrade and rollback.
- `just consoleos-benchmark` compares 24-byte IPC round trips on one logical
  CPU. It reports the median of seven trial means. Linux uses a Unix stream
  and ConsoleOS uses its channels. These have different semantics and
  virtualization costs. This gives no desktop, storage or power comparison.

## Provider scope

The facade has one native package for each Linux provider. All build for
UEFI. The architecture test checks package coverage and pairs three Linux
implementations with native modules by the operations they support.

| Linux provider | ConsoleOS module | Native operation |
| --- | --- | --- |
| GIO | `document_handlers` | Open a document with a registered program. |
| systemd | `process_groups` | Launch processes under one memory budget and stop them together. |
| Vulkan | `pixel_buffers` | Copy rows of pixels on the CPU. |

API and hardware coverage vary. Kernel adapters expose events, input,
display, compute and IPC. Other packages provide bounded operations such
as scoped file writes, process supervision, clocks and timers. HTTP and
datagram paths need transports. Accelerated rendering needs a graphics driver.
Capture and battery adapters need a device producer. Directory monitoring,
login, notifications and service management have partial native support.
The [acceptance cases](../../docs/consoleos-acceptance.md) track the larger
system requirements. A matching crate name alone provides no evidence of
a passing acceptance case.
