# Console peer connections

`console-core-peer-connections` uses the published `iroh` 1.6.0 source archive
from crates.io as a reference for authenticated peer connections. It comes
from `9432590936f1bb9b7ad6d3933d5584c0da1478fd`. Iroh is available under
MIT or Apache 2.0. The archive includes the BSD 3-Clause notice for code derived from
Tailscale. [Pinned Rust source](https://github.com/n0-computer/iroh/tree/9432590936f1bb9b7ad6d3933d5584c0da1478fd/iroh)

The registry SHA-256 for [`iroh-1.6.0.crate`](iroh-1.6.0.crate) is
`b47ccc5094758ea037a2b87086a36f8f1964b64a0088b3e7e01533f290f7b6ad`.

Start with `src/endpoint.rs` for public-key endpoint identity and connection
setup, `src/address_lookup.rs` for endpoint discovery, and `src/socket.rs` for
the paths that drive connectivity. `examples/echo.rs` shows an application
protocol over a connection. Iroh opens encrypted QUIC connections over UDP and
supports direct paths and relays. Its published crate uses hosted sockets and
Tokio. Console would supply its device-pairing policy and decide which peers
may access which data or services. [Iroh transport overview](https://docs.iroh.computer/)
