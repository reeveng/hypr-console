# Runtime dependency owners

| Dependency | Implementation to replace |
| --- | --- |
| `xdg-open`, `xdg-mime`, `xdg-settings` | `console-device-default-applications`. Installed Syncthing and indexed bookmarks enter through `console-open`. Opening the browser and launching a specific desktop entry are separate operations. |
| `gio` | `console_operating_system::gio` implements the launch and recoverable trash services defined by `console-device-applications::service`. |
| Hyprland IPC and launch | `console-compositor`. The installed Wayland session and NixOS bootstrap call `console-compositor start`. The idle unit and Hypridle call its display power commands. |
| Wayland client and server protocols | `console-operating-system-linux-wayland` owns the bindings, including optional Hyprland thumbnail, lock notification and color transform protocols. Hosted callers enable the corresponding feature on `console-operating-system`. |
| Night Light | `console-night-light-service` builds `console-warm` and sends per-output color transforms to Hyprland. |
| Steam Game Mode switching | `console-session-cachyos` implements `console-session::SwitchBackend`. It builds the installed session buttons and the Steam compatibility switcher. The handheld profile in `machines.conf` supplies the Gamescope configuration and systemd units. |
| Next login session | The login window enables the `plasma` feature of `console-session` and reads the autologin entry through `LoginBackend`. |
| `pacman` | `console-package-manager-pacman` through `console-package-manager::system`. The package list and handheld policy live in the deployment manifests. |
| `nix` | `console-package-manager-nix` through `console-package-manager::user`. The Console Store supplies the path to its per-user profile. |
| `mise` | `console-package-manager-mise` through `console-package-manager::tools`. `just dev-tools` uses the checkout's `mise.toml` and `mise.lock`. |
| Selecting the next boot entry | `console-operating-system-limine-boot-entries` owns `bootctl set-oneshot`. The boot-complete and recovery units use `bootctl set-timeout-oneshot` separately to manage boot-menu visibility. |
| `notify-send` | `console_operating_system::notification`. The notifications integration check exercises the external client separately. |
| D-Bus | `console-bus-freedesktop` owns the native transport and the remaining `busctl` commands. The notifications integration check uses `gdbus` as an external peer. |
| InputPlumber | `console-input-gamepad::front` owns profile queries and changes, device queries, and button chord commands. The Legion Go device override and game profile are installed by `machines.conf`. |

The ownership tests in `crates/console-development-architecture/tests/dependencies` read the current source and configuration. They check named Rust program variants, common literal executable arguments, and direct Cargo Wayland dependencies. They also check commands in systemd units and drop-ins, desktop entries, Hypridle and Lua hooks, and Nix bootstrap configuration. Run `just map-check` to check the saved map and its rules in a NixOS guest.

## Crate dependency policy

### Platform boundaries

Hosted callers reach `console-operating-system-linux` through `console-operating-system`.
Only the facade selects that provider, under `cfg(target_os = "linux")`. Hosted
callers use its `battery`, `file_changes`, `calendar`, `wall_clock`,
`processor_budget` and `program_lifetime` modules. The facade and its
providers own target selection. Logging and response timing use the clock
selector below the facade to avoid depending on their own runtime.

Clients send requests without linking resident executables. Notifications,
the keyboard, wallpaper rendering and night light each have separate
`-client` and `-service` packages. The notification command-line tools live
in `console-notifications-commands`. The `console-device-error-upload-service`
package builds `console-upload-errors` for both one-shot delivery and the
network watcher. The watcher requests a retry through the user systemd
manager. `console-operating-system-error-upload` supplies the transport.
Music playback control belongs to
`console-music-client`, and pairing requests belong to `console-bluetooth-client`.

Only Linux and Unix implementation crates may declare Rustix, under the
corresponding target condition. Selectors choose a provider without importing
Rustix. Public contracts use portable types such as `std::fs::File`,
`std::io::PipeReader` and `std::io::PipeWriter`, or a shared domain type.
Keep Rustix types private, including in error variants and re-exports.
Only `console-operating-system-linux-wayland` may depend on `wayland-*`. Portable contracts also keep
Wayland types out of signatures and re-exports.
The manifest checks cover renamed, optional, development and build dependencies.
The compiler facts check resolved definitions, including imports through facades.

### One home per responsibility

Describe the outcome a caller needs. Give that responsibility one public home.
An application, service or development tool can also own an outcome. A component
implements part of its home's responsibility. Callers outside the family use
the public home, which can expose distinct operations for each protocol or
select a provider for the target.

For example, `console-core-networking` owns communication with remote peers.
A new transport under `console-core-networking-` belongs to that home.
`console-network-service` owns the lifetime of a running interface and calls
the networking API. A local process exchanging messages with the service
uses the local IPC contract.

Before adding a package, look for the responsibility in
[homes.json](../../crates/console-development-architecture/tests/dependencies/homes.json).

1. Reuse an existing home when it already promises the outcome. Register new
   component prefixes in [`CRATE_FACADES`](../../crates/console-development-architecture/tests/dependencies/responsibilities.rs).
2. For a distinct responsibility, add a `[package, intent]` entry to the catalogue.
   Describe what callers can rely on. Review whether an existing entry promises
   the same thing in different words.
3. Run `cargo test -p console-development-architecture --test the_rules responsibilities`.
   It checks the workspace and standalone Cargo packages under `crates`, `forks`
   and `tools`. Every package must be either a declared home or a component of
   exactly one family. Checks include optional, target, development and build
   dependencies, using the original package name even for renamed imports.

The test rejects missing, stale and duplicate home declarations, blank intents,
repeated intent text and direct dependencies that bypass a facade. When a
provider needs types from its own facade, put the shared types in a component
that both can import. For example, `console-session-contract` owns the login
trait and `console-session` exposes it alongside the selected provider.
Use features to keep partial consumers small. The parser fuzz targets use
the audio metadata and video parser APIs without pulling in the playback
registry or AV1 decoder. Exercise shared outcomes and failures on each provider
with contract tests.

### Dependency tiers

The dependency policy classifies workspace packages as portable libraries, shared libraries and services, privileged adapters, applications, or development tools. Portable packages can use shared abstractions, with a separate compiler audit for transitive host access. Production dependencies cannot reach development tools. The ownership checks also require explicit consumers for the external process launcher, boot selection, and the operating-system facade’s opt-in raw input feature.

The raw input adapter opens the input directory once and resolves nodes relative to that descriptor. Linux rejects symlinks, mount crossings, and paths that escape the directory. The raw input test exercises the same descriptor-relative open and checks the kernel errors for a symlink and a parent-directory traversal.

The relay scope signals every worker before waiting and shares a three-second shutdown budget. Expiry aborts the process so the service manager can recover it. Callers that only need to send the stop signal use `request_interrupt`. Callers that also need the cleanup result use `interrupt`.

## Checking availability

Run `console doctor --help` for profile descriptions, options, and examples.
From a checkout, `just dependencies` and `console-dependencies` use the same
checks. `just dependencies` builds the standalone checker with Cargo.
On a new build host, check the bootstrap tools with `command -v just`,
`command -v cargo`, and `command -v rustc`.

| Command | Checks |
| --- | --- |
| `console doctor` | Arch/CachyOS desktop executables, deployment hook paths, and runtime data |
| `console doctor handheld` | CachyOS Steam and Gamescope handoff and boot helpers |
| `console doctor development` | Build tools, native library metadata, and QEMU firmware |
| `console doctor optional` | Nix, OBS, fingerprint service registration, and WPE WebKit development libraries |
| `console doctor all` | Every profile |
| `console doctor executable ffmpeg /usr/bin/findmnt` | Executable names on the current PATH and at exact paths |
| `console doctor path /dev/uinput` | A file, directory, device, or symlink target at a given path |
| `console doctor pkg-config 'wpe-webkit-2.0 >= 2.54'` | A native module and any requested version constraint |

The checker lists every selected item and summarizes availability at the end.
`just dependencies` reports missing items and exits successfully.
`console doctor` and `console-dependencies` exit with status 1 when a dependency
is missing or could not be checked. Use `console doctor --report-only all` to
report every profile without failing on unavailable dependencies.
The checker reads the Rust executable registry directly, so new variants
appear in the report automatically. Run it as the account that will use the
dependency. The desktop and handheld profiles include distribution-specific
paths. Use individual checks for paths supplied by a Nix environment.

The checker reads the current environment on every run. Each running Linux
effect interpreter keeps successful executable lookups for up to one minute
when its search path uses absolute directories. A launch error indicating a
missing or inaccessible executable drops its cached path immediately. The next
request retries missing dependencies, so an installation can take effect as soon
as its executable is visible to the running process.

On Arch and CachyOS, `console check` checks the actual packages named by the
desktop and matching machine manifests. On NixOS, evaluating the runtime
package set checks the manifest's Nix package decisions and resolves the
selected Nixpkgs attributes. Check locked Rust source availability with
`cargo fetch --locked --offline` in the workspace being built. For the browser
scripts, `npm ls --all` from `tools/browser-scripts` checks the installed
JavaScript dependency tree. Service presence and service activity can be
inspected with `systemctl show -p LoadState -p ActiveState UNIT` or
`busctl --system list` for system-bus names.

The Linux process adapter verifies execute access when it resolves a registered
external executable. Run, stream, and fork effects deliver a failed reply when
provision fails. Spawn uses the existing launch diagnostic. Local adapters that construct a
`std::process::Command` directly can use `Program::provide()` for the same
file lookup. Keep launch errors handled after provision because the file or
its interpreter can change. Remote command text is resolved on the remote
machine when it runs.

## POSIX shell use

- `console-device-external-programs::shell` builds quoted command text for SSH and other interfaces that take a command line. `console-session::reaching`, `console-deployment-device`, and device stage checks use it. Hyprland binding generation uses it when the compositor takes a command string.
- The boot-started, boot-complete, and recovery units ask the Rust `console` command to distinguish the installed root from a snapshot boot. `nix/nixos-module.nix` uses a shell script to initialize and clean up the login session. `nix/runtime.nix` supplies Bash for the NixOS runtime environment.
- `console-operating-system-sleep-inhibition` retains a shell heartbeat for older remote Console installations. Wallpaper tooling can read the shipped `palette.sh` with `sh`. Test stages and build recipes also use shell commands to prepare and inspect their environments.

## AMD graphics baseline

Run these checks on the laptop and Legion Go from the normal Linux session,
where the account running Console can open the DRM render node.

| Record | Check |
| --- | --- |
| Machine, kernel and AMD driver | Record the device model, `uname -r`, and the display adapter and active kernel driver from `lspci -k`. |
| Firmware and Vulkan driver | Record the installed AMD firmware package version or NixOS generation. Save the GPU name and driver version from `vulkaninfo --summary`. |
| Compute correctness and timing | Run `just kernel-gpu-checksums`, `just system-gpu-compute`, and `just compute-benchmark`. Record the power profile and whether AC power is connected. |
| Resume | Suspend and resume through the normal desktop controls. Repeat Vulkan enumeration and both parity checks, and record any new AMDGPU errors from the kernel journal. |

Keep the pre-update and post-update records together. If Vulkan enumeration
fails, record the error and whether a render node is present under
`/dev/dri` before comparing timings.
