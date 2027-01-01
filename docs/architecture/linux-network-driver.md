# Linux as a ConsoleOS Wi-Fi driver

Run `just kernel-network-driver` from the repository root. The host starts
two disposable QEMU machines. One boots the native ConsoleOS EFI image
with the `driver-network` fixture. The second boots Linux with a small
initramfs on [QEMU microvm](https://www.qemu.org/docs/master/system/i386/microvm.html).
The test host relays serial requests between them. It owns the lifetime
of both guests. ConsoleOS does not yet host a hypervisor.

## What the test checks

1. ConsoleOS requests a join. Linux uses `wpa_supplicant` and two
   [mac80211_hwsim](https://wireless.docs.kernel.org/en/latest/en/users/drivers/mac80211_hwsim.html)
   radios. The AP lives in a separate network namespace. The station must
   report a completed WPA2-PSK association using the disposable test profile.
2. The station sends a [DNS question](../../crates/console-network-service/src/dns.rs)
   for `console.test` over the radio. The AP serves one address. The station
   checks the response and allows TCP only to that peer on port 443.
3. The first TLS connection has an empty trust store and must fail before
   HTTP. The next uses a fresh test certificate. The peer checks the complete
   GET request and returns one byte, `A`, which reaches ConsoleOS.
4. ConsoleOS asks Linux to disconnect, verifies the acknowledgment, then
   requests reassociation. Linux checks both station states. A fresh DNS
   question and TLS connection return `B`. The peer exits and both VMs stop.

The [serial contract](../../crates/console-network-service/src/driver_fixture.rs)
allows one outstanding turn and distinct replies. Missing, stale, unexpected
or reordered replies fail the test. The runner caps serial output at 64 KiB
per guest. The recipe gives image preparation and the two guests 90 seconds
after compilation. The fixture uses static addresses, a hardcoded test
passphrase and a temporary certificate. Both VMs boot with `-nic none`.
No physical radio, user disk, Wi-Fi profile or host network is attached.

## Trust and replacement

Linux owns association, sockets and the TLS endpoint for this experiment.
The [HTTPS client](../../crates/console-operating-system-consoleos-hypertext-transfer/src/https.rs)
builds without the standard library. The guest supplies ring, a clock,
trust roots and a deadline-bound TCP stream. It accepts a GET for one
granted HTTPS origin over TLS 1.3, a single Content-Length, up to 8 KiB of
headers and up to 64 KiB of body, with a clean TLS close. It rejects
redirects, credentials, transfer encodings and request bodies.

The serial messages are a test protocol. The host and the Linux guest
can read or fabricate replies. Keep real credentials and personal data
out of this setup. The installed desktop's Ethernet counters and actual
sleep policy run separately under `just consoleos-cycles` and
`just consoleos-checkpoint`.

For deployment, give the driver VM exclusive ownership of an assigned
radio with DMA isolation. Keep app grants, connection lifetimes and byte
charges in ConsoleOS. A native driver can later take over the radio.
Moving TLS into ConsoleOS will require a freestanding crypto provider,
trusted time, roots and a scoped byte stream. The experiment does not
exercise physical device assignment, firmware loading for a real adapter,
or resume from hardware sleep.

## Host requirements

The recipe uses the local x86-64 Arch Linux layout. Supply an installed
kernel release as the optional argument, for example
`just kernel-network-driver 6.18.57-2-lts`. By default the recipe uses
the first installed `*-lts` kernel with a boot image, falling back to
`uname -r`. The 7.2.11-arch1-1 image occasionally timed out before the
radio service started under software emulation, even with 512 MiB of RAM.
The recipe expects `/usr/lib/modules/<release>/vmlinuz`, matching compressed modules,
wireless regulatory data, QEMU, OVMF, Rust's Linux and UEFI targets,
`ldd`, `bsdtar`, `zstd`, OpenSSL, kmod, `ip`, `iw`, `mount`, `stty`,
`wpa_supplicant` and `wpa_cli`. The host only enumerates module dependencies.
Linux loads modules inside QEMU. The recipe creates a directory for the
disposable image and keys under `$TMPDIR/builds`, falling back to
`target/builds` if `TMPDIR` is unset or empty. It removes the directory on exit.
