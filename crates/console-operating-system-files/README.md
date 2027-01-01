# File effects

An exact read names a starting offset and an output slice. The caller supplies
a reader when running the effect. Neither the file format nor the caller
needs to choose an operating system.

| Input | What the reader does next |
| --- | --- |
| Empty request | Finish without contacting the provider |
| Interrupted | Retry the same offset and suffix |
| Short read | Keep the prefix and advance by the reported count |
| Filled buffer | Finish, even at the last representable offset |
| Zero bytes with space left | Report unexpected end of input |
| Impossible count or next offset | Reject the reply before another read |
| Provider failure | Return the original failure to the caller |

For example, after receiving 12 of 32 bytes at offset 100, the machine asks
for 20 bytes at offset 112. The [scripted reader tests](tests/the_positioned_reader.rs)
check the offsets, bytes and failure cases independently of any host.

## Choosing the reader

Hosted applications use `console_operating_system::files`. The
[local selector](../console-operating-system-files-local/src/lib.rs) wires
in the providers at build time. Core readers, build tools and atomic writes
can use that selector without pulling in the desktop services that depend
on them.

- [Unix](../console-operating-system-unix-files/src/lib.rs) supplies positioned
  reads, cache identity, private permissions and shared descriptor operations.
- [Linux](../console-operating-system-linux-files/src/transactions.rs) adds
  scoped path resolution, descriptor paths and kernel range copies.
- [macOS](../console-operating-system-macos-files/src/lib.rs) requests full
  synchronization on Apple filesystems.
- [Windows](../console-operating-system-windows-files/src/lib.rs) supplies an
  explicit offset to each read.

[ConsoleOS](../console-operating-system-consoleos-files/src/lib.rs) supplies
a confirmed configuration grant directly. A lost write acknowledgement
requires recovery before further reads. This route runs without the standard
library or a hosted filesystem.

## Atomic publication and descriptor metadata

The [hosted read and write contracts](../console-operating-system-atomic-write-contracts/src/lib.rs)
define the effects, publication policies and failures. Each writer supplies
its own scoped file type. The [Unix provider](../console-operating-system-unix-atomic-writes/src/lib.rs)
pins the parent directory and resolves each staging and publication step
relative to that directory.

File consumers use `DescriptorMetadata` for the file kind, inode and size.
The browser checks the size of the descriptor it received. Linux device
drivers separately request a device kind and major and minor numbers.
Only Linux and Unix implementation packages may depend on Rustix.
They translate native metadata and errors before returning to callers.

## Why a separate local crate?

The [Linux calendar](../console-operating-system-linux-calendar/src/lib.rs)
checks the metadata of `/etc/localtime` to notice time zone changes. It uses
[file helpers](../console-operating-system-unix-atomic-writes/src/filesystem.rs)
that need a way to ask the host for metadata. If the helpers imported
`console-operating-system`, Cargo would have to build the calendar to
build the helpers that the calendar itself needs.

`files-local` breaks that cycle. It provides ordinary standard library
operations and selects platform implementations for the operations that
differ. For example, a Linux build selects the Unix reader for ordinary
reads and the Linux provider for opening a path beneath a directory.
The target checks choose the code at build time. There is no runtime
service to start or detect.

Tests can bypass that choice entirely. Supply a scripted `ReadAt` to
the portable effect to simulate a short read, an interruption or an error.
