# Upstream work worth reusing for native Console

[The QEMU network boot](../../os_design.md#replacing-a-network-service)
now exercises two clients and a service replacement during traffic. The
next step is to move those clients and the driver into separate address
spaces. Keep the existing Rust service interfaces and replay the same
failure cases across that boundary.

## Borrow these designs first

| Priority | Reference | What to bring into Console | Test that earns the change |
| --- | --- | --- | --- |
| 1 | [SQLite crash testing](https://www.sqlite.org/testing.html) and [littlefs block emulation](https://github.com/littlefs-project/littlefs/tree/master/bd) | Put failures below the real publication algorithm. Keep volatile writes separate from durable media. Run the same recovery code on both. | Lose each I/O reply, reopen from durable bytes, and fail another I/O during recovery. Never acknowledge a buffered change. |
| 2 | [Hubris IPC](https://github.com/oxidecomputer/hubris/blob/master/doc/ipc.adoc) and [MINIX service supervision](https://wiki.minix3.org/doku.php?id=www%3Adocumentation%3Areliability) | Keep a service identity across replacements and give each instance a new generation. Have a supervisor observe lack of progress as well as exits. Keep restart limits per service. | Kill a service with two clients waiting. Rebind one client, revoke the other, deliver a late reply, then stall the replacement. Only live grants may reconnect. |
| 3 | [Microkit system descriptions](https://docs.sel4.systems/projects/microkit/manual/2.3.0/) and [Fuchsia route verification](https://fuchsia.dev/reference/tools/sdk/ffx#routes) | Check declared program, channel, memory and budget routes at image build time. Give the loader a small plan it can recheck when minting local handles. | Reject an extra writer, a missing route or a budget overcommit before launching the first context. |
| 4 | [seL4 Device Driver Framework](https://trustworthy.systems/projects/drivers) | Separate submission and return queues for each direction. Give the driver sole ownership of device state and pass bounded buffer descriptors across the boundary. | Stop a network driver with a transmit buffer outstanding. Refuse to reuse the buffer until reset and DMA invalidation have completed. Ignore the old completion after restart. |

Hubris detects task replacement through generations. Console also needs its
own request identity, one terminal receipt and one charge refund. Keep the
[existing IPC machine](../../crates/console-kernel/src/interprocess_communication.rs)
as the owner of those rules. A liveness probe needs an independent deadline
and should detect missing service progress even when a thread is still scheduled.

The [guest storage adapter](../../crates/console-operating-system-unified-extensible-firmware-interface/src/virtio_block/recovery/record.rs)
and its [fault tests](../../crates/console-operating-system-unified-extensible-firmware-interface/tests/the_durable_record.rs)
already use the first idea. The device model covers a single publication.
Multiple revisions will need another body location so writing the next
version cannot damage the current one. Keep the last confirmed root until
the replacement selector is durable.

## Keep real hardware behind the same interfaces

[Genode](https://genode.org/documentation/components) exposes device-independent
session interfaces and has both Linux-hosted components and ports of Linux
network and graphics drivers. Its [Wi-Fi port account](https://genode.org/documentation/release-notes/14.11)
shows the work involved in supplying PCI, interrupts, DMA and memory
allocation. Keep the existing Linux providers useful while bringing up one
native device at a time. Replay a recorded input or network trace through
both providers and compare observable events, release and failure behavior.
A Linux driver port would be a separate project with its own licensing and
hardware review.

## Candidates for broader hardware support

- [rCore virtio-drivers](https://github.com/rcore-os/virtio-drivers) is the
  first candidate for a modern VirtIO transport. It supports freestanding Rust
  and has an [MIT license](https://github.com/rcore-os/virtio-drivers/blob/master/LICENSE).
  Its PCI implementation expects memory-mapped configuration access.
  The QEMU network and block fixtures share legacy PCI port I/O. Compare the same network
  test on a modern transport before switching drivers. Adapt the
  [HAL](https://docs.rs/virtio-drivers/latest/virtio_drivers/trait.Hal.html)
  only where a live DMA grant covers the buffer. Connect it to
  [the network service host](../../crates/console-network-service/src/lib.rs) and keep the
  existing smoltcp-derived protocol stack.
- [Rust OSDev acpi](https://github.com/rust-osdev/acpi) offers static table
  parsing and an AML interpreter under MIT or Apache-2.0. Compare its
  table results with captured firmware fixtures before expanding the native
  [ACPI reader](../../crates/console-operating-system-unified-extensible-firmware-interface/src/acpi.rs).
  Give any interpreter an explicit adapter for allowed hardware access.
  Parsing a table alone grants no permission to touch a device.

These are evaluation candidates. No third-party code or dependencies were
added for the prototype. Before an import, review the exact revision,
transitive dependencies, license notices and upstream tests. The repository
requires approval before introducing a third-party dependency.
