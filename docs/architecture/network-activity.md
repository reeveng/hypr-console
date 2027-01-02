# Network activity in Task Manager

**Implementation and roadmap** for [ROUTE-14](../../os-design.md#network-configuration-and-diagnosis),
[HELP-02](../../os-design.md#L622) and [SAFE-13](../../os-design.md#L551).
Task Manager has a read-only **Network** tab that works without open windows.
Permissions stay in Settings → Security. Linux and native ConsoleOS implement
the same [observation interface](../../crates/console-program-contract/src/services/network_activity.rs).

## What can I see today?

[Task Manager → Network](../../crates/console-application-task-manager/src/network.rs)
shows shared interface totals and your account’s current TCP and UDP sockets
in this network namespace. Select a link to see byte rates over the measured
interval and packet drops. Select a socket to inspect its visible holders,
local endpoint and any TCP data octet counts. A listener’s external reachability
and the initiator of an observed connection remain unknown.

The [Linux provider](../../crates/console-operating-system-linux-processes/src/network_activity.rs)
uses route netlink and socket diagnostics. It checks the current account and
namespace on entry and delivery. Each read has a one-second deadline and
returns up to 48 records. Each page is live, so sockets can move between
pages. The reader scans up to 4,096 procfs entries and 32,768 descriptors,
showing up to 16 distinct holders per socket. Missing permissions, failed
dumps and exhausted scan budgets limit coverage. It keeps at most 256 link
baselines and starts fresh after a gap, reset or tab change. The next automatic
read is due one second after publication, only while the tab is visible.
No traffic history, firewall observations or application totals are collected.

The [native adapter](../../crates/console-network-service/src/activity.rs)
exposes one authorized service link’s delivered, submitted and completed
Ethernet bytes. Native desktop integration and socket ownership are still open.

[Task Manager → window → Privacy snapshot](../../crates/console-application-task-manager/src/lib.rs#L506)
lists connected TCP and UDP peers. The [Linux reader](../../crates/console-operating-system-linux-processes/src/exposure.rs)
matches socket inodes held by the selected process tree against the root
process's network namespace. It checks up to 128 processes and 4,096
descriptors. It can miss a transfer that finished before you opened the
panel, an unconnected UDP send, another namespace or a background service.
It has no traffic totals, listener inventory or firewall verdicts.

On Linux, compare [`ip -s link`](https://docs.kernel.org/networking/statistics.html)
for interface counters with [`ss -tunap`](https://man7.org/linux/man-pages/man8/ss.8.html)
for current TCP and UDP sockets and visible processes. Neither establishes
which connections the firewall blocked. [Disposable app permissions](application-permissions.md)
control host network access at launch. They do not revoke a running app's sockets.

## What the view should answer

| Question | Evidence to show | What could mislead the user |
| --- | --- | --- |
| What crossed this PC's interfaces? | Received and sent bytes, rates and drops per interface over a stated interval. Separate physical links, VPNs, virtual links and loopback. | Adding tunnel and physical counters can count the same transfer twice. Interface drops have many causes. |
| Which app sent data? | Include background services. Show app or service, remote IP and port, protocol, last activity and available byte counts. Keep shared and unknown owners visible. | A proxy may own the socket. An IP alone cannot identify a website or the contents of an encrypted upload. |
| What can receive traffic? | Show TCP listeners and UDP binds, local address, port and owner. Distinguish loopback from wildcard and specific interfaces. | A bind does not establish external reachability. |
| Did someone try to connect? | Separate observed inbound attempts, firewall denials, accepted connections and replies to our own requests. Show times, counts and the source of each decision. | A blocked packet may have no app owner. Repeated packets may be retries. Receiving bytes does not reveal who initiated a connection. |

Offer review of a new non-loopback listener, repeated denials on one port
or a background app exceeding a user-selected upload threshold. Show the
evidence and interval. A backup can look like a large unexpected upload.
Group repeats and let the user inspect the app before changing any policy.

## Shared read-only contract

The paged activity query sits alongside the [link operations](../../crates/console-program-contract/src/services/links.rs).
Observing activity requires its own grant. It confers no right to join a
network, open a socket or change a rule. The provider returns a sample time,
source generation, interval and coverage for each source. Keep interface
counters, socket owners and firewall observations as separate records.
Opening the same view filtered to a selected app remains future work.

Record who initiated a connection only when a source observed the connect
or accept operation. Otherwise show **Unknown**. Keep separate sent and
received counters for both cases. Derive a rate from two samples of the
same counter in the same generation. Show a gap on reset, lost events or
interrupted collection. A machine-wide view should list unobserved scopes,
such as other network namespaces, wherever coverage is incomplete.

## Linux implementation order

1. **Start with a live view.** Keep [NetworkManager](https://www.networkmanager.dev/docs/api/latest/NetworkManager.html)
   for link configuration. Read [64-bit link counters](https://docs.kernel.org/networking/statistics.html#rtnetlink)
   and [socket diagnostics](https://man7.org/linux/man-pages/man7/sock_diag.7.html)
   for IPv4 and IPv6. Index visible descriptors once per refresh, including
   processes without windows. Use namespace and socket identity, retain
   multiple holders, and check process start time against PID reuse. Use
   the existing [Rust netlink pattern](../../crates/console-operating-system-linux-display/src/kms/hotplug.rs)
   in the Linux provider. Keep platform details outside Task Manager.
   Label TCP counters by what they measure. Never derive app totals from
   queue sizes or assign interface bytes to the only visible app.
2. **Include denied traffic.** Read bounded summaries from the active
   firewall through a separately authorized provider. For example,
   [UFW low logging](https://manpages.ubuntu.com/manpages/noble/man8/ufw.8.html#logging)
   is rate limited. Report observed counts as a lower bound. If logs are
   inaccessible or disabled, show that gap. For a managed
   [nftables](https://netfilter.org/projects/nftables/manpage.html) ruleset,
   count at the actual verdict and limit samples separately. A log action
   alone does not establish the verdict. Leave host firewall policy intact.
3. **Account continuously for short transfers.** Test [systemd IP accounting](https://www.freedesktop.org/software/systemd/man/latest/systemd.resource-control.html#IPAccounting=)
   per unit. In a local [user scope](../../crates/console-operating-system-linux-systemd/src/lib.rs#L254)
   probe, a loopback ping succeeded with `IPAccounting=yes` but both byte
   properties returned `[no data]`. Require usable counters. Even working
   unit totals cannot tell which peer received the bytes. For per-peer
   history, evaluate a small system provider with [cgroup ingress and egress accounting](https://docs.rs/aya/latest/aya/programs/cgroup_skb/struct.CgroupSkb.html)
   and socket lifecycle events. The system provider needs permission to
   attach accounting programs above the observed app scopes so it can count
   transfers while the panel is closed. Aggregate in bounded maps by socket
   owner, peer and direction. Include UDP sends to multiple peers. Keep
   counters independent of event delivery and report losses. Subscribe
   before taking the initial snapshot and reconcile by socket identity.
   Never give the panel BPF loading, raw packet,
   unrestricted journal or firewall administration privileges.
4. **Add controls separately.** Distinguish outbound access, accepting
   incoming connections and stopping existing traffic. Enforce at a trusted
   boundary that owns app identity and covers descendants. A user-selected
   scope name or PID alone cannot authorize a rule. State whether a change
   affects future launches, new connections or live traffic. Verify the
   result before displaying “blocked”. A collector failure must leave
   existing enforcement in place.

## Native ConsoleOS

Extend [the network service](../../crates/console-network-service/src/lib.rs)
as it gains ownership of app traffic. The current [isolated guest](../../crates/console-operating-system-consoleos/README.md#L536)
exercises a local network. Linux apps using host sockets bypass it entirely.
Replacing NetworkManager would leave those sockets in the Linux stack.
Before claiming full coverage, route every app through the service and
account separately for any other authorized device or frame path, including
the [isolated document exchange](../../crates/console-operating-system-unified-extensible-firmware-interface/native-storage/network.rs).

- The [frame endpoint](../../crates/console-network-service/src/frames.rs)
  now counts frames and Ethernet bytes on successful delivery, handoff to
  the adapter and matching transmit completion. Overflow marks the rest of
  that generation unavailable. Each opening starts with empty counters.
  The VirtIO supervisor prints one summary to the diagnostic serial port
  after a successful reset, including on the isolated document path.
  `just kernel-network` shows the stalled submission and the fresh link
  separately. A completion releases the slot. It cannot prove peer receipt.
  These totals include service traffic and exclude device headers. They
  carry no payload or app identity.
- The [installed desktop](../../crates/console-operating-system-unified-extensible-firmware-interface/src/virtio_network/accounting.rs)
  assigns each exclusive exchange to Files, the Network panel, F6 diagnostics
  or a reconnect. Activating Test Ethernet shows delivered bytes, completed
  and submitted bytes, and successful file or token bytes separately. A failed
  transfer can still consume link bytes. A missing sample or overflow marks
  that client incomplete until logout. A successful isolated document exchange
  also logs payload lengths against the bound protocol process after drain
  and close. These observations cover specific clients only. The [Linux Wi-Fi
  experiment](linux-network-driver.md) and host apps use separate paths.
  General per-process coverage and Task Manager access remain open.
- At the socket boundary, associate each operation with the authenticated
  caller, grant and socket generation. Count actual partial transfers once.
  Distinguish service traffic such as DHCP from app data and label the
  measurement layer. Link bytes and app bytes need not balance.
- Record [admission](../../crates/console-network-service/src/admission.rs)
  outcomes separately from policy decisions. A full queue is a resource
  refusal. Keep endpoint policy in the service and grant checks in the
  kernel. Test with the [existing IPv4 and IPv6 exchange](../../crates/console-network-service/tests/the_network.rs#L444)
  and [service replacement](../../os_design.md#replacing-a-network-service).

## Bounds and acceptance tests

Follow the [transition guarantees](../../os_contracts.md#guarantees-for-every-transition).
Proposed starting limits are one refresh per second while open, one pending
request per viewer, a one-second deadline and 256 rows per page. Charge
history to the collector, with a fixed memory budget and eviction after
five minutes or 4,096 summaries, whichever comes first. Keep metadata in
memory only. Exclude payloads, reverse DNS, URLs and diagnostic uploads.
Restrict ordinary users to their own details and explicitly authorize
machine-wide inspection. Check access again at delivery.

| Exercise | Required result |
| --- | --- |
| A windowless app sends a short burst and exits between refreshes | The live view marks its limits. Continuous accounting retains the original owner or reports a gap. |
| A local client downloads a file, an external peer connects to a listener and another attempt is denied in an isolated fixture | The download stays locally initiated. Accepted and denied attempts remain distinct. No owner is invented for a denial. |
| Shared socket, reused PID, VPN, IPv6 and one UDP socket with two peers | No duplicate charges, guessed owners or merged destinations. |
| Reader denied, cancelled, revoked or too slow | Stop delivery and release pending work once. Networking continues. |
| History fills during a burst of denied attempts | Evict old summaries, report the gap and keep collecting within budget. |
| Service restart, late completion, counter reset or interface replacement | Reject stale events and start a fresh rate interval. Missing data never becomes zero traffic. |

Run the Linux integration test on a host that permits local TCP and UDP
binds and netlink diagnostics.

```sh
cargo test --locked -p console-operating-system-linux-processes --lib \
  local_sockets_include_windowless_owners -- --ignored
```

## GitHub references for development

| Project | What to study |
| --- | --- |
| [RustNet](https://github.com/domcyrus/rustnet/blob/main/SECURITY.md) | Startup socket inventory, live attribution, privilege reduction and fallback when eBPF is unavailable. Its packet inspection exceeds the needs of this view. |
| [bandwhich](https://github.com/imsnif/bandwhich/blob/main/src/os/linux.rs) | A compact Rust example of indexing socket holders. Exercise shared descriptors and port reuse before trusting a single owner. |
| [rust-netlink](https://github.com/rust-netlink/rtnetlink) and [socket diagnostics](https://github.com/rust-netlink/netlink-packet-sock-diag) | Compare message layouts, optional attributes and decoding tests for the first Linux view. |
| [Aya](https://github.com/aya-rs/aya) | Evaluate a Rust implementation of per-cgroup accounting for short-lived traffic. Measure idle power, memory and event loss before adopting it. |
| [OpenSnitch](https://github.com/evilsocket/opensnitch/blob/master/daemon/rule/rule.go) | Compare one-time, until-restart and persistent decisions for outbound traffic. |
| [Portmaster](https://github.com/safing/portmaster) | Compare how users inspect connections and review per-application controls. |
| [smoltcp](https://github.com/smoltcp-rs/smoltcp) | Study the device wrapper in `src/phy/tracer.rs` for where to observe frames in the [existing derived stack](native-references.md#candidates-for-broader-hardware-support). Retain only direction and length there. |

These are study references. Adding any direct or transitive third-party
dependency requires explicit approval.
