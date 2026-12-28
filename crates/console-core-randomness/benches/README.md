# Random bytes and UUIDv4 issuance

Run the comparison from the workspace root.

```sh
cargo bench --locked -p console-core-randomness --features host --bench issuance -- \
  --noplot --warm-up-time 1 --measurement-time 2 --sample-size 50
```

## What the cases measure

- **System** calls the production provider. On Linux a 4 KiB request includes
  sixteen 256-byte reads. On GNU/Linux the [glibc fast path](https://sourceware.org/pipermail/glibc-cvs/2024q4/086626.html)
  can serve reads in user space when the kernel supports it.
- **Local ChaCha20** keeps one generator seeded with 32 bytes from the system.
  Each case starts with a fresh generator. The startup case times seeding and
  the first 16 bytes together.
- **Stream selection** uses the same generator and selects a constant stream
  before each read, modeling one open handle in
  [Redox randd](https://gitlab.redox-os.org/redox-os/base/-/blob/main/randd/src/main.rs#L204-220).
  Both variants use rand_chacha 0.10.1. The comparison excludes daemon transport,
  reseeding and contention.

Each reserved UUID case times 1,024 single-threaded reservations in a fresh
shared registry. The timed work includes locking, duplicate checks and table
growth. Criterion excludes registry creation and destruction. Divide the
reported iteration time by 1,024 for the cost per UUID.

The delivery cases use the production system provider. Use `uuid v4/individual`
to measure the single-ID method workers call. Immediate and buffered streams
and batches of 16 include a process check on each delivery. Compare those cases
with each other to isolate the effect of batching.

These measurements cover elapsed time and throughput. They cannot establish
entropy quality or prove uniqueness across independent registries.

## Original direct-syscall baseline

Linux on a Ryzen 7 PRO 8840U, pinned to logical CPU 6, with the workspace
bench profile and rustc 1.98.0-nightly (57d06900f). Times are rounded
Criterion point estimates in nanoseconds per request or per reserved UUID.

| Source | 16 bytes | 256 bytes | 4 KiB | Reserved UUID |
| --- | ---: | ---: | ---: | ---: |
| System | 462 | 1,027 | 16,396 | 530 |
| Local ChaCha20 | 12 | 98 | 1,567 | 73 |
| ChaCha20 with stream selection | 100 | 102 | 1,687 | 164 |

Seeding a new generator and reading 16 bytes took 617 ns. The original
system-backed streams took 845 ns per UUID for immediate delivery and
440 ns for buffered delivery. Explicit batches of 16 took 465 ns per UUID.

## GNU/Linux provider comparison

On Linux 7.2.11 with glibc 2.44, the same CPU ran the old and new binaries
in direct, GNU, GNU, direct order. Each run used 30 samples, a one-second warmup
and two seconds of measurement. Ranges span the two point estimates for each
implementation at each load level.

| Provider | 16 bytes | One checked UUID via `identifier` |
| --- | ---: | ---: |
| Direct syscall | 534–540 ns | 613–631 ns |
| getrandom 0.4.3 | 41 ns | 109–112 ns |
| Direct syscall during a workspace audit | 2.53–4.01 µs | 6.73–7.19 µs |
| getrandom 0.4.3 during a workspace audit | 0.34–0.44 µs | 0.60–0.84 µs |

The GNU/Linux provider keeps generator state and reseeding with the platform.
A local ChaCha20 stream remains a benchmark comparison. A separate generator
would need its own policy for process forks, state lifetime and reseeding.
