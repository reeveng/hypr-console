# Which calls need isolation?

A service receives a set of grants and a budget. A CPU ring number does
not describe either. The platform decides how to enforce them. On x86-64
the supervisor controls page tables, interrupts and device access. Two
applications can both run in ring 3 and still have separate memory, handles
and failure lifetimes. See [seL4's capability model](https://docs.sel4.systems/Tutorials/capabilities.html)
and the [ConsoleOS security laws](../../os_design.md#kernel-security-laws).

Suppose hostile input takes over a network parser. The parser can misuse
bytes it already holds. It should have no way to look up another document,
assign itself a disk endpoint, change a page table or replace the boot
image. Grant checks cover object access. Page protections confine CPU
loads and stores. A device that can write arbitrary physical memory needs
separate DMA confinement. The QEMU session keeps those buffers under
supervisor control. Physical device isolation remains unverified.

## What we can prove today

The [transfer contract](../console-program-contract/src/services/document_transfer.rs)
has an explicit point of release. Only an authorized send in the confirmed
state emits the network effect. The [Kani checks](../console-program-contract/proofs/document_transfer.rs)
exercise the production code with 64-bit grant and revision identifiers
and eight-byte payloads.

1. Initialization retains the approved document and emits no work.
2. For every allowed starting phase and one arbitrary event, progress is
   monotonic. The grant remains fixed. Reopening must match the approved
   revision and bytes. Emitting a send moves the state past confirmation,
   so it cannot emit a second send. Cancellation and revocation are terminal.
3. An instrumented disk and network check the public send operation and
   one retry. Even a failed network reply consumes the authorization.

The first two checks give the base case and inductive step for serialized
events. The third checks a concrete sequence. All assume an honest approval
issuer, a fresh grant, authenticated provider replies and the stated data
representation. They cannot establish that the human saw the right prompt,
that a driver obeys the effect or that a peer deletes previously sent bytes.

The [fusion checks](../console-kernel/proofs/fusion.rs) apply to a separate
one-request model. They check the sender, receiver, channel, generation and
rights, then compare effects and charges during five events. A production
optimization still needs a checked correspondence with that model.

```sh
cargo kani -p console-program-contract --lib --harness document_transfer::laws
cargo kani -p console-kernel --lib --harness fusion::
```

## Evidence for choosing a boundary

| Design | Evidence | What still needs enforcement |
| --- | --- | --- |
| [RedLeaf, OSDI 2020, §§3 and 5](https://www.usenix.org/system/files/osdi20-narayanan_vikram.pdf) | Safe Rust domains share ring 0. Generated proxies mediate calls and track ownership of transferable objects. A null invocation cost 124 cycles on Haswell, compared with 834 for seL4 IPC in that study. | The compiler, generated code, unsafe wrappers and devices are trusted. A [follow-up case study](https://sing.stanford.edu/site/publications/) reports kernel state corruption from a safe extension. |
| [Verve, PLDI 2010](https://www.microsoft.com/en-us/research/wp-content/uploads/2016/02/pldi117-yang.pdf) | Typed assembly and automated verification establish type and memory safety through assembly. | The proof leaves termination and stronger application isolation open. |
| [vWasm](https://github.com/secure-foundations/vWasm) | Machine-checked sandbox confinement for generated x86-64 assembly allows restricted code to share an address space. | The host interface, machine model and assembler remain trusted. A permitted host call can still reveal data. |
| [Atmosphere, SOSP 2025](https://mars-research.github.io/projects/atmo/) | Rust and Verus relate a microkernel implementation to a higher-level specification. | The specification must state the authority and information-flow properties we want. |
| [seL4](https://sel4.org/Verification/proofs.html) | Selected configurations have machine-checked functional correctness, binary correspondence and security properties. | Coverage depends on configuration, hardware assumptions and the initial distribution of rights. See [proof assumptions](https://sel4.org/Verification/assumptions.html). |
| [FlexOS, ASPLOS 2022, Fig. 11](https://pure.manchester.ac.uk/ws/portalfiles/portal/212632210/flexos_asplos22.pdf#page=12) | The same components can use different isolation mechanisms. Its x86 protection-key gate with stack separation took 108 cycles in a microbenchmark. | [x86 protection keys](https://docs.kernel.org/core-api/protection-keys.html) govern data access. Untrusted instructions and control transfers need additional controls. |

## Measure the cost before merging services

One local run of `just kernel-ipc-benchmark tcg` gave these medians of
seven trial means, with 20,000 exchanges per trial. The measurement uses
QEMU software emulation. The shared queue is a circular buffer. Its name
in the benchmark has no relationship to CPU privilege rings.

| Operation | Microseconds per exchange |
| --- | ---: |
| Handoff with shared address space | 17.23 |
| Handoff with private address spaces | 17.25 |
| Queued channel | 32.54 |
| Direct channel | 25.43 |
| Shared queue, one item per handoff | 17.58 |
| Shared queue, eight items per handoff | 2.22 |
| Shared queue, forty items per handoff | 0.46 |

The handoffs still pass through the supervisor. The queue benchmark uses
a pinned 4 KiB page and eight-byte items. Channel delivery also checks and
refunds credit. These measurements cannot isolate the cost of a privilege
change or predict native performance. A separate stalled-peer trial
observed seven preemptions.

The next experiment is to drain up to 16 already-ready independent requests
per wakeup. Keep the two durable flush barriers and check revocation before
each effect. Compare throughput, p99 latency and cancellation delay on real
hardware. [IX, OSDI 2014, Fig. 6](https://www.usenix.org/system/files/conference/osdi14/osdi14-paper-belay.pdf#page=13)
measured 29% higher throughput on a loaded memcached workload when the
batch cap rose from one to sixteen without waiting to fill the batch.
[LionsOS, §6.3.1](https://arxiv.org/pdf/2501.06234#page=12) sustained
10 Gb/s UDP echo with isolated components on one x86 core in its setup.

For a direct call, first check whether both components can already share
authority, fault fate and resource ownership. Require a verifiable route
under [I9](../../os_design.md) and preserve the ordinary path's cancellation,
revocation and accounting. Keep independent protection for downloaded code
and devices until a replacement enforces the same properties.

## When does a private copy pay for itself?

The [ownership benchmark](../console-operating-system-kernel-compute/examples/ownership-benchmark.rs)
runs the same kernel call state machine for all three routes. Each request
reserves credit, reaches the service, returns a checked reply and refunds
credit. The operation flips either the first byte or every byte.

- **Copy** uses independent client and service buffers and copies all bytes
  each way. The client can keep a snapshot while the operation runs.
- **Move** passes a Rust-owned allocation to the operation and receives it
  back. The sender gives up its safe Rust access during the call.
- **Command** leaves the allocation with the service. Only the operation and
  the first byte of the result need to travel. This works when the caller
  can leave the result with its owner.

Run from the workspace root on Linux. Choose an available logical CPU.

```sh
cargo test --locked -p console-operating-system-kernel-compute --example ownership-benchmark
cargo build --locked --release -p console-operating-system-kernel-compute --example ownership-benchmark
taskset -c 2 target/release/examples/ownership-benchmark
taskset -c 2 just kernel-ipc-benchmark tcg
just kernel
```

These are microseconds per round trip on a Ryzen 7 PRO 8840U, pinned to
logical CPU 2. Each cell is the median of nine trial means. The example
rotates route order and prints the raw means in nanoseconds. Allocation,
128 warm-up requests and final buffer validation are outside the timer.

| Size | Bytes changed | Copy | Move | Command |
| --- | --- | ---: | ---: | ---: |
| 64 B | First byte | 0.199 | 0.194 | 0.183 |
| 64 B | All bytes | 0.174 | 0.156 | 0.155 |
| 4 KiB | First byte | 0.250 | 0.151 | 0.151 |
| 4 KiB | All bytes | 0.315 | 0.211 | 0.212 |
| 64 KiB | First byte | 2.540 | 0.150 | 0.148 |
| 64 KiB | All bytes | 3.790 | 1.256 | 1.288 |
| 1 MiB | First byte | 50.431 | 0.149 | 0.146 |
| 1 MiB | All bytes | 74.139 | 19.696 | 19.505 |

The 64-byte first-byte trials overlapped. For larger objects the two full
copies cost more, especially when very little changed. These are warm,
reused buffers in one host process. The 1 MiB case models a local allocation
and exceeds the kernel's 64 KiB message limit. The benchmark omits mapping
changes, cache invalidation for revoked translations and device retirement.
It gives no timing for a protected ownership transfer between processes.

A separate pinned QEMU TCG run gave median handoffs of 17.46 µs with a
shared address space and 17.27 µs with private address spaces. The spread
of the seven trial means overlapped. Across private address spaces, direct
delivery took 25.37 µs against 32.88 µs queued. Both routes retained the
supervisor. Remeasure with hardware acceleration before choosing a boundary.

For a protected move, require the old owner and its devices to lose access
before the new owner can observe the bytes. On timeout, keep inaccessible
pages charged until retirement completes. The guest checks revoked aliases
and cleared frames on reuse. The [retirement model](../console-kernel/proofs/protocols.rs)
assumes authentic CPU and device acknowledgements. Neither check establishes
that a live payload can already move exclusively between arbitrary services.
