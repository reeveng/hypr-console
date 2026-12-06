# Console networking source

Console's freestanding networking engine started with the published smoltcp
0.14.0 source at `cbfe05f835cfc75bf781addc1c0eb2e1a0df1ea3`. The registry
archive had SHA-256 `b6f8b28ad56c6e35524a37dd492af5d1a47e31e1a4d175cd12f89c075f01980f`.
The upstream 0BSD notice is included in this directory.
[Upstream source](https://github.com/smoltcp-rs/smoltcp/tree/cbfe05f835cfc75bf781addc1c0eb2e1a0df1ea3)

The Console profile includes Ethernet and raw Internet Protocol devices,
static addressing and routes for Internet Protocol versions 4 and 6,
address resolution and neighbor discovery, Transmission Control Protocol
with Reno congestion control, and User Datagram Protocol. The protocol
engine uses caller-supplied socket buffers and fixed-capacity tables. The
build has no registry dependencies. Library diagnostics use
`console-core-logging`.

The service owns the interface and supplies monotonic time through the
`console-network-service` host contract. Physical hardware, automatic address
configuration, name resolution, and application socket capabilities require
service adapters.
