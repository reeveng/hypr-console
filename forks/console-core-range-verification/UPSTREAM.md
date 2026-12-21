# Console range verification

`console-core-range-verification` uses the published `bao-tree` 0.17.0 source
archive from crates.io as a reference for verifying data during storage
reads and transfers. It comes from
`67691dfbd36538730c7e7402f013259205f76fcf` and includes the upstream MIT and
Apache 2.0 licenses. [Pinned Rust source](https://github.com/n0-computer/bao-tree/tree/67691dfbd36538730c7e7402f013259205f76fcf)

The registry SHA-256 for [`bao-tree-0.17.0.crate`](bao-tree-0.17.0.crate) is
`50d0e17303b78c9bb240014f3f401ecae5c0460438ace49a171e5f97e3ae57ba`.

Start with `src/io/sync.rs` for reading and verifying byte ranges against a
BLAKE3 root, `src/io/outboard.rs` for stored proof data, and `src/io/fsm.rs`
for the asynchronous path. Console would obtain the expected root from an
authorized version manifest. This lets a receiver verify the ranges it reads
before it commits them. [Verified streaming](https://docs.rs/bao-tree/0.17.0/bao_tree/)
