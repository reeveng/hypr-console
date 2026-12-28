# ConsoleOS on x86-64

The raw disk boots through UEFI into the native Rust kernel. The guest uses
its own memory manager, interrupt handlers, user-mode entry, framebuffer,
xHCI keyboard and VirtIO block queue. No Linux kernel, shell, libc, rustix,
display server or init system runs in the guest.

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
Each run gets a new 33 MiB disk, one virtual CPU, 256 MiB of RAM and no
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
the fresh anonymous launcher before input and checks that boot left the
disk unchanged. Test disks and serial logs live under `$TMPDIR` for the run.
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
viewer explicitly. It reads frames through a private QEMU monitor pipe
and anonymous host memory. The guest still draws its own framebuffer.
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
owns the disk and caches visible text for repainting. Disk I/O is
synchronous. The reply waits while the reader runs and a busy task is
preempted. F8 faults and reaps the storage process before replacement.
The terminal, worker and Probe each have a separate address space. The
terminal runs fixed test programs. A command shell is still missing.
The separate `just kernel-session`
experiment runs a ring-3 editor, reader, worker and replaceable storage
service with real preemption, channel credits and process grants. Its
[serial permission prompts](../../docs/architecture/application-permissions.md#native-kernel-and-user-space)
are specific to that experiment.

## Storage and recovery

The MBR is followed by a seat record and a layout marker. Sectors 8–15
hold preferences and drafts for two users. Calculator occupies 16–23.
Probe occupies 24–27, user directories 28–31, display settings 32–35
and layout checkpoints 36–39. Each account
has four file slots with 26-byte UTF-8 paths and up to 80 data bytes per
file. Only a pinned, two-part Unix ar fixture can be extracted. The FAT16 EFI partition starts
at sector 2048. Each record alternates slots. A sequence and its data
share one checksummed sector. The draft's sequence is the save ID. Its
single writer may retry the latest exact save. The loader rejects damaged
records and invalid histories. This assumes sector atomicity and honest
flush completion. A torn sector may require recovery.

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
and a new network response. The temporary memory image contains private
guest state. This test uses disposable credentials and host-managed
memory capture. Kernel-managed hibernation currently covers one task.

The network fixture uses QEMU user networking for DHCP and one local
[DNS and TFTP peer](../console-development-tasks/examples/kernel-usb/resolver.rs)
over a Unix socket pair. It has no upstream resolver. The guest accepts
only an exact, pinned answer with TTL zero. The peer serves three fixed
test files. A separate resolver and file server timed out during development.
General networking, authenticated transfers and Wi-Fi remain open.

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
  any blocked or unsupported case fail the command. QEMU needs access to
  Unix socket pairs. A sandbox that denies socket options can block it.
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
