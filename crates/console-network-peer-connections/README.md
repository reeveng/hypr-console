# Connecting two Console computers

`console-peer` opens one authenticated connection for a check or one file.
Both people choose the action and each supplies the other device's public ID.
The command exits after one attempt. It installs no background listener.

The computers need an IP route between them. On the same Wi-Fi or Ethernet
network they can connect without Internet access. Without a router, join
one computer to the other's hotspot if the hotspot allows devices to
communicate. A direct Ethernet link with configured addresses also works.
The command does not create that network, find peers, open firewall ports
or relay across networks.

## Verify the devices

On each computer run the following once. From a checkout, build with
`cargo build --locked -p console-network-peer-connections` and use
`target/debug/console-peer` in place of the installed command.

```sh
console-peer init "$HOME/.console-peer.key"
```

Keep the key file private and outside any synchronized folder. Exchange
only the printed 64-digit public IDs. Verify the full ID on the other
screen or through an independently authenticated channel. Anyone who can
substitute that ID during this step can be mistaken for the other device.
Use `console-peer id "$HOME/.console-peer.key"` to show the same ID again.
If a key is lost or compromised, stop using its ID, generate a new key at
a fresh path and verify the replacement on both computers.

On the receiving computer set `PEER` to the sender's ID and use the receiver's
actual interface address in place of the example.

```sh
PEER='replace with the verified sender ID'
console-peer listen "$HOME/.console-peer.key" "$PEER" 192.168.1.20:45123
```

On the sending computer set `PEER` to the receiver's ID and use that same
receiver address. IPv6 addresses take brackets, for example `[fd00::20]:45123`.

```sh
PEER='replace with the verified receiver ID'
console-peer connect "$HOME/.console-peer.key" "$PEER" 192.168.1.20:45123
```

Both commands should print **Peer verified**. This grants no ongoing access.
A listener waits for the first TCP connection. Cancel it with Ctrl+C.
Even an unauthenticated attempt consumes the listener. Restart it to retry.

## Send one file

Keep the same shell variables. On the receiver choose a **new** file in a
trusted directory. Then run the second command on the sender.

```sh
# Receiver
console-peer receive "$HOME/.console-peer.key" "$PEER" 192.168.1.20:45123 "$HOME/received.png"
# Sender
console-peer send "$HOME/.console-peer.key" "$PEER" 192.168.1.20:45123 "$HOME/picture.png"
```

The copy includes the original bytes and any embedded metadata. No file
name, path or permissions cross the link. The receiver writes a private
file and refuses to replace an existing entry. An interrupted or oversized
body is discarded. If a receipt is lost the copy may already exist. Check
the destination before retrying.

## What the connection proves

Each side pins the SHA-256 digest of the other Ed25519 public key encoded
as DER SubjectPublicKeyInfo. rustls verifies the [TLS 1.3 handshake
signature](https://www.rfc-editor.org/rfc/rfc8446#section-4.4.3) against the
[raw public key](https://www.rfc-editor.org/rfc/rfc7250). Both sides require
a fresh handshake and the agreed application protocol. The client waits
for the server's encrypted ready byte before sending a request. Network I/O
has a 30-second budget after TCP connection, including the handshake.

| Negotiated protocol | Request after ready (`R`) | Reply |
| --- | --- | --- |
| `console/check/1` | `PING` | `PONG` |
| `console/copy/1` | Big-endian 32-bit byte count followed by exactly that many bytes, at most 8 MiB | `DONE` after the receiver's atomic file creation succeeds |

The receipt reports what the peer claims. This command has no persistent
peer directory, version tracking, remote shell or port forwarding.
[Service grants](../../os_contracts.md#pairing-and-authority) remain separate.
LocalSend can still handle occasional transfers and Syncthing can still
synchronize folders. Neither a LocalSend announcement nor a Syncthing device
name authorizes a Console connection. The existing Syncthing startup helper
offers both shared folders to its configured devices independently.
