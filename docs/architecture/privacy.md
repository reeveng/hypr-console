# Privacy and observable activity

A person should be able to answer **What did this app or OS service try to
learn about me, what did it get, and what can I change?** That answer should
come from the providers that perform the work, even for closed-source apps.
Apply the [service guarantees](../../os_contracts.md#guarantees-for-every-transition)
and [privacy contract](../../os_contracts.md#privacy-of-every-effect) to each
provider, including the viewer.

## What you can inspect now

| Where | Evidence | Limits |
| --- | --- | --- |
| Linux → Task Manager → select a window → Privacy snapshot | The [process reader](../../crates/console-operating-system-linux-processes/src/exposure.rs) matches open descriptor paths for video, audio capture, direct input, raw HID, IIO sensors, machine and boot IDs, selected hardware identifiers and CPU information. It matches socket inodes to connected TCP and UDP peers. | One scan of up to 128 processes and 4,096 descriptors. Paths are hints. A different mount can present a different file under the same name. The scan can miss brief opens, mapped or cached data, other network namespaces, direct CPU instructions and access through another service. |
| Linux → Task Manager → Network | See [network activity](network-activity.md) for traffic counters, visible socket owners, measurement layers and gaps. | Interface totals cannot identify the app that sent the bytes. A proxy may own the socket. |
| Native session → editor permission prompt → **?** | The [session owner](../../crates/console-operating-system-consoleos-programs/src/activity.rs) shows requests, decisions and grant use for this editor. The in-memory document provider also records read and save outcomes. | The firmware uses separate storage IPC. An authorization there cannot attest to delivery. The installed desktop, other device services and Linux have separate paths. |

If a game holds an input device and has a server connection, both can be
part of normal play. A stable machine ID file seen alongside a non-loopback
peer deserves a closer look. Even those observations can come from different
children. The [snapshot](../../crates/console-application-task-manager/src/privacy.rs)
never opens the target file or device, reads the identifier, resolves peers
or captures packets. It cannot establish that an identifier was sent.
Try an [offline disposable launch](application-permissions.md#open-a-disposable-app-on-linux)
and repeat the same task. The result can help you decide how much access is
useful. Ordinary Linux launches still have the desktop account's privileges.

## Evidence a provider must supply

This is the target for new providers. The table above describes current coverage.
Use one timeline per person, app instance and service generation. Let the
person expand a row to see its source, limits and available controls. Keep
the OS's own DNS, time, connectivity, update and sync activity visible.

| Claim in the viewer | Evidence required |
| --- | --- |
| Requested, declined or blocked | An authenticated attempt at the broker or device boundary, action and category, plus the decision. Distinguish cancellation, stale work, exhaustion and policy denial. |
| Allowed once, while in use or until revoked | Scope, source of authority, lifetime and whether it was spent. Include inherited authority and the effective rights of helpers. |
| Received | A successful delivery to the consumer, measured in the provider's units. A camera handle can stay open without delivering frames. |
| Shared with another app or device | Provider-observed handoff of a particular object or version to an authenticated recipient. Preserve the initiating app through OS helpers. Show a separate service action when the service acts for itself. |
| Sent | Actual outbound byte count and protocol layer, observed peer, connection direction if known and time interval. Peer receipt needs a separate acknowledgement. |
| Possible profiling | A named, explainable pattern, its individual observations, time window, gaps and plausible benign explanation. Show the app's declared purpose separately. |

Attach session-local operation references to brokered handoffs. For example,
a picker can report **one photo → editor** and an export service can report
**edited version → backup service** when they transferred those objects.
Use a fresh reference at each trust boundary. Keep the mapping with the
authorized provider. Arbitrary transformations in app memory break this
chain. Label the next socket write **contents unknown**. An encrypted
connection, a matching byte count or a shared IP address cannot prove a
specific upload, tracking company or intent.

## Defaults to build into each boundary

| Boundary | Default and control | Check before claiming enforcement |
| --- | --- | --- |
| Launch and storage | No inherited home, environment secrets, descriptors, device nodes or session bus. An ephemeral context can explicitly open or export a selected document. Private settings belong to one program. | Check children, helpers, alternate paths, folder grants and replacement after a failed launch. Retain private file bindings across upgrades. |
| Network | Deny DNS, outbound, listening, LAN discovery and loopback independently until granted. Separate an app's permission from the OS's ability to maintain a link. Show each background destination and its reason. | Exercise direct sockets, proxies, resolvers, redirects, IPv6, UDP, existing connections and delegated work. Revoke during a pending send and report bytes already handed off. |
| Hardware identity | Omit serials, stable machine IDs, radio addresses and unique hardware strings. When continuity is needed, issue a random opaque alias scoped to person, app and profile. Rotate on reset, reinstall and every disposable launch. | Two apps cannot compare a shared identifier. Check indirect sources such as device names, model lists, display data, fonts, driver strings, CPU features and high-resolution timers. Report residual fingerprinting channels. |
| Sensors and personal data | Use a picker for files, contacts, windows and photos. Offer approximate location, reduced precision and limited sample rates. Require a deliberate paste. Grant microphone, camera, motion sensors, screen capture, input capture and background use independently. | A hardware or OS stop control ends delivery, including buffers in flight. A trusted indicator shows active capture and names the consumer. Recheck on focus loss, lock and hot unplug. |
| Retention | Local account and offline operation. No telemetry, diagnostic uploads or cloud sync by default. Separate local crash handling from previewing and sending a report. | Check first boot and idle traffic. Exclude disposable state from swap or durable snapshots, recovery, hibernation, logs, indexes, thumbnails, clipboard history, recents and backups. Refuse an unsupported private mode. |
| Revocation | Offer stop now, deny future use, clear local state and reset identifiers separately. | Revoke descendants, pending messages, retries, device mappings and replacement workers. Keep unsafe buffers isolated and charged until released. State which copies were already delivered and which remote deletions remain unconfirmed. |

A network grant plus read access lets an arbitrary app copy data. For highly
sensitive work, isolate the reader offline and give a separate exporter only
the selected output, destination and one transfer. Preview metadata such as
location tags before sharing. The exporter needs no access to the source
library. An app's declaration of purpose alone cannot enforce this separation.

## Implementation order and acceptance traces

1. **Bind identity before collecting history.** The supervisor supplies the
   person, profile, executable generation, context and origin of delegated
   work. Check live authority at collection and delivery. A reused PID, name,
   executable path or self-reported label cannot identify a previous run.
   Preserve shared and unknown holders. Give the viewer a separate, revocable
   observation grant scoped to the current person. An ordinary app cannot
   enumerate other apps through the viewer.
2. **Instrument delivery at the source.** Add read, denial, sample count,
   foreground state and revocation outcomes to each sensor and file provider.
   Connect them to [network observations](network-activity.md) using the same
   authenticated context. Include outbound and failed attempts before DNS,
   including an app that exits between refreshes. Simulate a cancelled read,
   a successful partial send and a late reply after provider replacement.
   Each accepted operation settles once. Record gaps on loss or restart.
3. **Explain patterns locally.** Show repeated identifier queries, a cluster
   of display, font and CPU queries, periodic sends while idle, or sensor
   use after focus loss. For each, show actual counts, intervals, foreground
   changes and who observed them. Compare runs with a single grant removed.
   Include a control case such as a compatibility check followed by a normal
   update. Never turn coincidence into a verdict or silently change policy.
4. **Protect the viewer.** Use the [network bounds](network-activity.md#bounds-and-acceptance-tests)
   for a proposed cross-service view. One outstanding page per viewer,
   a one-second deadline, at most 4,096 summaries for five minutes in memory,
   evict oldest first and show gaps. Cap each source's share so one noisy app
   cannot evict everyone else. Coalesce repeats. Exclude payloads, keystrokes,
   raw identifiers, URLs and paths. No remote lookup, export, diagnostic log
   or durable history by default. Stop and clear on logout, profile switch
   or revocation. A failed viewer cannot disable enforcement.

The native [admission tests](../../crates/console-operating-system-consoleos-programs/tests/privacy/mod.rs)
exercise the first storage boundary. The session owns one binding per
persistent file for its lifetime, checked by file identity on every document
access. An ephemeral admission has none. The demo editor and calculator use
ephemeral admission. A supervisor can also use `launch_ephemeral` to omit
an existing binding for a single run and its replacements without changing
other instances. This governs the program record only. Other services
such as desktop layout still have their own persistence. Each live context
owns 16 fixed event slots. Recording takes at most 16 moves, never waits or
retries, and discards the oldest event on overflow. Clearing history leaves
the grants intact. Exit clears both. No replacement inherits the history.
The serial demo allows one additional bounded answer after requesting history.
The host can record the serial console and inspect the unencrypted guest.

Run `just kernel-session` for the native prompt and recovery trace and
`cargo test --locked -p console-operating-system-consoleos-programs` for the
admission and activity tests. The Linux reader and Task Manager tests are
part of `just privacy-check`.
