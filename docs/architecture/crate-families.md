# Crate families

A package name identifies the responsibility a caller needs. `console-device-*`
covers behavior that can be shared by phones, laptops and consoles. A
specific provider can still require Linux, a compositor or a Freedesktop
protocol. The name describes ownership and makes no hardware support claim.

Use `console-core-*` for OS-independent decisions, `console-operating-system-*`
for platform access, `console-application-*` for apps and panels, and
`console-deployment-*` for managing a target device. A resident process ends
in `-service` and its callers can use a `-client`.

The migration tables omit the common `console-` prefix. Installed commands,
service units, socket names and desktop identifiers retain their names.

## Family roots

`console-compositor`, `console-kernel`, `console-session` and
`console-wallpaper` already name families. Their children name narrower
responsibilities, such as `console-session-restore` and
`console-wallpaper-client`. Both runtime programs and development tools
use `console-repository` to locate the checkout. Callers that only need to
check a path before joining it to a directory use
`console-operating-system-relative-paths` directly.

`console-core-concurrency` defines the worker contract.
`console-core-concurrency-actors` uses that contract to give a state machine
one owner and return its effects to the caller. Hosts supply workers through
`console-operating-system-workers`. Scheduling policy lives separately in
`console-core-task-scheduling` because it decides which task runs next.

ConsoleOS uses [kernel events](../../crates/console-kernel/src/events.rs)
through `console-operating-system-consoleos-events`. In
`console-core-event-delivery`, a log lets readers replay retained events
and a broadcast requires room in every subscriber's mailbox. Both are
delivery choices. Neither requires another resident event service.

## Applications and shared device behavior

| Previous | Current | Reason |
| --- | --- | --- |
| `control-center` | `application-control-center` | Quick controls panel |
| `home-screen` | `application-home-screen` | Home surface and navigation |
| `overview` | `application-overview` | Workspace selection and arrangement |
| `status-bar` | `application-status-bar` | Visible status surface. The settings panel and the bar share `device-status-bar-configuration` |
| `lock-screen` | `application-lock-screen` | The lock screen and idle service share `device-lock-configuration`. Authentication stays with the login family |
| `recovery` | `application-recovery` | Interactive recovery menu |
| `launcher` | `application-device-launcher` | Hosted counterpart to `application-native-launcher`. The panel service hosts its card |
| `launcher-search` | `device-launcher-search` | Search provider contract shared with Settings |
| `button-guide` | `input-button-guide` | The mapping panel consumes the binding guide. The command prints it or identifies a button |
| `applications` | `device-applications` | Installed desktop entries, discovery and usage ordering |
| `default-applications` | `device-default-applications` | Handler selection and dispatch |
| `defaults` | `device-preferences` | User and factory preference files |
| `bookmarks` | `device-bookmarks` | Turns browser bookmarks into launchable desktop entries |
| `palette` | `device-palette` | Console themes and bundled fallback colors. Host sources already live in `operating-system-palette` |
| `screen` | `device-screen` | Current screen with a Hyprland configuration fallback |
| `battery` | `core-battery` | Interprets supplied readings and decides alert, protection and charge-limit behavior |
| `battery-alert-settings` | `device-battery-alert-settings` | Persists alert levels in device preferences |
| `notification-commands` | `notifications-commands` | Matches `notifications-client` and `notifications-service`. The inbox belongs to `application-notifications` |
| `notifications-commands` | `device-error-upload-service` | `console-upload-errors` delivers queued diagnostics and watches NetworkManager for opportunities to retry. Crash notifications stay in `notifications-commands` |
| `stream-privacy` | `device-stream-privacy-service` | Resident host that reacts to streaming and switches browser contexts |
| `syncthing` | `device-syncthing-folders` | Configures shared Documents and Pictures folders |

The [battery machine](../../crates/console-core-battery/src/watch.rs)
tracks pending commands and their outcomes. [Battery access](../../crates/console-operating-system-battery/src/lib.rs)
already has a separate provider. The Settings command named `console-battery`
must keep that name.

The [button guide](../../crates/console-input-button-guide/src/bin/console-buttons.rs)
is printed by `console-buttons` and displayed by the mapping panel. Giving
it another application identity would obscure that relationship.

## Provider boundaries

The former `desktop-events-*` packages are `device-events-client`,
`device-events-service`, `device-events-transport` and `device-events-wire`.
The relay still runs as `console-events`. `device-locations` owns session
paths. `program-executables` supplies the two program registries to portable
callers. Hosted code uses `device-internal-programs` and
`device-external-programs` to resolve commands. Launch and trash effects
live in [the program contract](../../crates/console-program-contract/src/applications.rs).

| Previous | Current | Boundary |
| --- | --- | --- |
| `waiting` | `core-waiting` and `operating-system-waiting` | Keep polling decisions, schedules and the test clock portable. Supply live time and sleep through the existing clock trait |
| `content-types` | `core-content-types` and `device-content-types` | Parse and query supplied tables in core. Load the installed table through a supplied reader |
| `monitor` | `core-display-modes` | Keep connector identity, mode selection and scale in core. Move optional serialization to the boundary that stores or exchanges the settings |
| `resource-usage` | `core-resource-usage` and `device-resource-log` | Keep observations and aggregation portable. Give the JSON Lines format to the log producer and reader |
| `location` | `core-geography` and `device-geolocation` | Coordinates and solar calculations are pure. Time zone files, user overrides and cache refresh require providers |
| `onscreen` | `device-visibility` and `input-home-screen` | Separate compositor queries from input forwarding and wake state |
| `awake` | `operating-system-sleep-inhibition` and `deployment-heartbeat` | Give the inhibitor to the OS provider. Keep remote deployment compatibility with deployment code |
| `readiness` | `operating-system-linux-systemd` | Move the Linux socket and `NOTIFY_SOCKET` implementation into the existing provider. Expose the readiness effect through the OS facade |
| `central-processing-unit-boost` | `operating-system-linux-processor-boost` | The Linux provider owns the sysfs writes. Inject it into the input controller and keep restoration decisions independent of the file layout |
| `boot-entries` | `operating-system-limine-boot-entries` | Limine menu syntax belongs with the boot provider. Keep the existing boot-selection grants |
| `signals` | `operating-system-signals` | The entire public crate is a re-export. Consolidate the facade and update the signal ownership rule together |
| `wayland` | `operating-system-linux-wayland` for the current host | Linux is its sole direct workspace consumer. Keep reusable protocol bindings separate if a second platform needs them |
| `logind-client` | `operating-system-linux-logind-client` | The decoder is a public client because routing its Freedesktop dependency back through the Linux host would create a cycle |
| `resume` | `session-contract`, `session-restore` and `session-restore-service` | The contract owns backend names and shared flags. Startup and the resident command use the same checkpoint library |
| `paper-client`, `paper-service` | `wallpaper-client`, `wallpaper-service` | Group rendering with wallpaper selection. Account for the existing `wallpaper-*` facade rule. Keep the installed `console-paper` command |

Use ordinary functions for conversions and local choices. Use a state
machine for history, pending work, cancellation and recovery. Use effects
for service calls, acquisition and cleanup. When a result drives the next
transition, let the driver run the effect with the supplied provider and
return a typed reply. The [effect guide](../../crates/console-core-effect/README.md#building-a-machine-and-its-driver)
shows the pattern. Select providers through their contracts.

## Other families

| Previous | Current | Reason |
| --- | --- | --- |
| `audio-streams`, `sound-effects` | `media-audio-streams`, `media-sound-effects` | Playback, recording and interaction cues use the OS audio provider |
| `pictures`, `film-decoding` | `media-pictures`, `media-film-decoding` | File access, worker budgets and presentation sit above the decoding libraries |
| `hypertext-transfer-client`, `real-time-communication` | `network-hypertext-transfer-client`, `network-real-time-communication` | Transport is supplied. The clients own their protocol behavior |
| `peer-connections` | `network-peer-connections` | The command handles one explicit connection |
| `security-keys` | `program-security-keys` | Application-facing authenticator requests and replies. The provider owns device access |
| `terminal-progress` | `program-terminal-progress` | Shared command output used by deployment, package management and tests |
| `response-times` | `program-response-times` | Interaction measurements shared by application and runtime code |
| `device`, `device-name` | `deployment-device`, `deployment-device-name` | Checkout deployment and target selection |
| `architecture`, `rename`, `vocabulary` | `development-architecture`, `development-architecture-metadata`, `development-rename`, `development-vocabulary` | Repository tools alongside `development-tasks` |
| `repository` | `repository` | Runtime crates use checkout inspection. Classifying it as a development tool now would cross the dependency tiers |

Keep `network-service`, `bus-freedesktop`, `weather-client` and
`development-tasks`. Each already identifies a domain and responsibility.
The forecast application and wallpaper share the weather client.
The Freedesktop bus exchanges messages with external peers and stays
outside the native ConsoleOS event path.

## Checks for future moves

Preserve explicit binary names and verify the installed commands against
the current Cargo targets. Update the [responsibility inventory](../../crates/console-development-architecture/tests/dependencies/homes.json),
[facade rules](../../crates/console-development-architecture/tests/dependencies/responsibilities.rs)
and [privileged dependency grants](../../crates/console-development-architecture/tests/dependencies/tiers.rs)
in the same change as their packages. A shared prefix alone does not require
a facade. Add a facade rule when callers must use a single public entry point.
