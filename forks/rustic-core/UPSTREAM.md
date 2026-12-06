# rustic_core

This is the published `rustic_core` 0.14.0 source archive from crates.io,
staged for the Console archive service. It comes from
`bf1de630bd2e9b3bc82b0b481c12a009f9e07874`. The upstream workspace's MIT and
Apache 2.0 licenses are included here. [Pinned Rust source](https://github.com/rustic-rs/rustic_core/tree/bf1de630bd2e9b3bc82b0b481c12a009f9e07874/crates/core)

The registry SHA-256 for `rustic_core-0.14.0.crate` is
`51e447f0f0a43c7ad87be4c0bcf3390ad7169a0152f4ae523d23f3a0be360c00`.

Start with `src/commands/check.rs` for snapshot and index traversal, pack
verification, and rotating subsets of data reads. `src/commands/restore.rs`
shows the path from an archived snapshot to recovered data. The implementation
uses the restic repository format and hosted storage backends. Its checking and
restore workflows are references for Console's own version and replica model.
[Integrity checks](https://rustic.cli.rs/docs/commands/misc/check.html)
