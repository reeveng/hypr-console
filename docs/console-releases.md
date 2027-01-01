# Console releases

The current release of `reeveng/hypr-console` targets Linux only.
Each tag can carry several operating systems.
The [Build operating systems step](../.github/workflows/console-release.yml)
lists the requested builds in `OPERATING_SYSTEMS`. Publishing uses the
generated inventory, so an old archive left in the directory is excluded.

| Supported build | Rust target | Archive |
| --- | --- | --- |
| Linux on Arch and compatible distributions | `x86_64-unknown-linux-gnu` | `console-x86_64.tar.gz` |
| ConsoleOS for the native UEFI VM | `x86_64-unknown-uefi` | `consoleos-x86_64.img.gz` |

## Build operating systems

Run these commands at the workspace root on x86-64 Linux. Each command
accepts one or more systems. The equivalent Cargo command starts with
`cargo os` in place of `just`.

```sh
just doctor linux
just verify linux
just package linux
(cd target/console-release && sha256sum --check checksums.sha256)
```

Commit the intended source before packaging. The Linux archive records
`git rev-parse HEAD`, while Cargo compiles the working tree. Check that
`git status --short` is empty so the two agree. Linux packaging trims
compiler paths and uses numeric archive ownership. For publication, let
the release workflow rebuild from the exported tag. The updater checks
that the archive's revision matches the public tag, which points to a
different commit from the local source.

To include ConsoleOS in a local build, select it explicitly.

```sh
just doctor linux consoleos
just build linux
just verify consoleos
just package linux consoleos
```

Cargo first builds the host task runner. Before building any selected
system, the runner checks the requested tools, target libraries and locked
Cargo build plans. It rejects missing or ambiguous binary owners and
providers from the wrong OS. Use the release workflow's
`nightly-2026-05-28` toolchain for Cargo's unit graph. For ConsoleOS install
the target with `rustup target add x86_64-unknown-uefi` on that toolchain.
The native Calculator also uses the Linux target to emit a freestanding
object for GNU ld. Verification uses `timeout` and `llvm-objdump` from LLVM.
Building and auditing an image needs no running VM.

Linux selects the packages owning the binaries in `desktop.conf` and all
the build sections in `machines.conf`. ConsoleOS selects the firmware
package with the `consoleos` feature and builds its embedded programs.
Cargo resolves transitive dependencies from the workspace lockfile.
The host can reuse downloads and compatible build tools. Linux executables
go in `target/x86_64-unknown-linux-gnu/release`. ConsoleOS uses
`target/consoleos/host` for its tools and target-specific firmware builds
and writes the blank template to `target/consoleos/consoleos.img`.

Linux verification runs `console --help` and imports preferences twice
with `session-start --migrate-defaults` in a temporary home. It checks that
the second import leaves the same settings and preserves the old file.

`package` verifies the builds and writes the selected archives,
`release.json` and `checksums.sha256` to `target/console-release`.
The inventory describes that invocation. Publish only after it succeeds.
The Linux filename stays compatible with installed updaters.

## Devices and sessions

The same build serves a laptop, a handheld or a machine connected to a TV.
Connecting a controller changes the available inputs and needs no new
download. The apply engine handles hardware-specific files on the host.
Use `console doctor` on an installed Linux system for runtime checks.

Game Mode is a session choice. The existing
[CachyOS integration](../crates/console-session-cachyos/src/lib.rs) switches
between a desktop and Steam with Gamescope on configured machines.
A controller alone cannot supply Steam, Gamescope or the login integration.
A future gaming environment could provide another session backend with its
own game storage and update policy. Only an independently bootable system
would need an additional OS image.

## Upgrading an existing Linux installation

The updater in Console 0.1.47 reads GitHub's latest stable release and
selects the uploaded `console-x86_64.tar.gz` by name. It ignores
`release.json` and `checksums.sha256`. Keep that filename, publish a newer
immutable `console-vX.Y.Z` release and mark it latest for automatic discovery.
A staged release with `--no-latest` requires selecting the tag explicitly.

Sign out and back in after installing. Session startup imports missing
desktop preferences into `~/.config/console/defaults` and leaves the old
files in place. The managed `factory-defaults` file supplies fallback
values. See [preference migration](../crates/console-device-preferences/README.md#migrating-an-existing-installation)
for the keys, precedence and retry behavior. Rolling back restores the
previous software. Older versions can still read the old preference files
and may not see edits made in `defaults` after the upgrade.

LibreWolf now selects its usual profile. If bookmarks or tabs appear
missing, check `about:profiles` for the previous profile before creating
another one. The installer leaves an existing `profiles.ini` in place.
The new NetworkManager Wi-Fi defaults request a random MAC address per
connection. Check networks that rely on a registered MAC address before
reconnecting. Existing settings in the same drop-in file are preserved.

## Update a ConsoleOS VM

With the single-user VM stopped, run `just consoleos-update-release` to
install or update it from the latest stable, immutable GitHub release.
The host uses curl to fetch the exact image and checks the published size
and SHA-256 digest before bounded decompression. It checks the blank
template, firmware and entry instructions before registering the image.
The offline disk switch preserves private records and a previous generation.
Use `just consoleos-rollback` to restore it. The separate accounts VM keeps
its own update and rollback commands.

`just consoleos-update` still builds from the local checkout. Only a fresh
distribution template belongs in a release. Never upload `session.img`,
`previous.img`, account keys or the local build registry.

## Publish a release

From the source checkout, run `just publish` with the new version. It exports
the selected source commit, runs the privacy check, and pushes the resulting
public commit and annotated tag together. GitHub Actions builds and publishes
the release.

Commit the intended changes first, including new files. The exporter reads
the selected commit and skips uncommitted changes. Use `just publish`
for a public release. The separate `just release` recipe deploys directly to
the configured device and skips its usual tests.

```sh
just publish 0.1.14                  # source HEAD
just publish 0.1.14 HEAD~2           # a specific source commit
just release-tag 0.1.14              # latest public main commit
just release-tag 0.1.14 PUBLIC_SHA   # a specific public commit
```

Use a separate `hypr-console` checkout alongside the source checkout, or pass
`--repository PATH`. The commands use that checkout's `origin` and configured
Git identity for public commits and tags. Set `user.name` and `user.email` in
the public checkout to the identity you want to publish. Versions accept
`X.Y.Z` or `console-vX.Y.Z`. An existing tag is preserved. The tagged commit
needs the Console release workflow to build a GitHub release.

The exporter runs the privacy check locally. It scans exported paths and file
contents for the build account, hostname, and configured Git name and email.
Use `--private-identifiers FILE` to also check for other known identifiers,
such as a personal name or a device nickname. Keep that file outside the source
and export checkouts, with one identifier per line. Publication stops if the
check finds a match or cannot finish.

During a staged rollout, append `--no-latest` to either recipe to keep the
current release marked latest. The new release can be installed by tag as
soon as it is published.

The build uses an Arch Linux container. From `console-v0.1.13` it targets
baseline x86-64. The `console-x86_64.tar.gz` archive contains the built binaries
and their source commit. GitHub publishes its SHA-256 digest with the immutable
release metadata.

## Switch the desktop compositor

After updating, sign out and select **Console** at the login screen. With a DRM
card available, **Settings → General → About Console → Desktop compositor
(advanced)** shows the active compositor. Save your work before confirming
**Restart Desktop**. The switch closes open windows and starts the other
compositor in the same login. Switching requires an unlocked desktop. If the
Console compositor fails before it starts the desktop, the login returns to
Hyprland. The standard Console login starts with Hyprland each time.
On NixOS, enable `services.consoleDesktop.rustCompositor.enable` to use the switch.

## Set up Linux update checks

Console starts the update timer at boot. It checks hourly and shows a
popup for each new stable tag when the Console desktop is running. The popup
stays until dismissed. Checks that run away from the Console desktop leave
the notification for a later check.

After installing the updater from a verified release, start the timer
immediately with these commands.

```sh
sudo systemctl daemon-reload
sudo systemctl start console-update.timer
```

Open **Console Updates** from the launcher, choose **Check for updates**, then
choose **Install update** when ready. An administrator can also install a
specific tag with `sudo console-update console-v0.1.13`.

To switch an existing source or package installation, first install the shared
updater through that installation's usual update method. Source installations
can run `sudo console apply --root "$PWD"` from the updated source checkout.
Then use **Console Updates** or `sudo console-update` to install the latest
release. New release installations require `console-v0.1.13` or later.

If a device still runs an updater that requires `legion-go-v` tags, run
`sudo console-update legion-go-v0.1.7` once. The installed updater can then
find `console-v` releases and read earlier installation and rollback records.

Console Updates shows the release and lets you choose any available method
authorized for updates. Enable each method from an administrator shell during
device setup.

```sh
sudo console-update --allow-update-method fingerprint
sudo console-update --allow-update-method password
sudo console-update --enroll-pattern
```

Fingerprint and password approval use PAM for the desktop account. Pattern
approval uses a root-owned copy of the login pattern hash. Re-enroll after
changing the login pattern. To revoke a method, use
`sudo console-update --disallow-update-method METHOD`. A device without a
password can use an authorized fingerprint or pattern.

Console Updates shows separate notices while downloading, verifying, and
installing. The command line reports the same steps.

If an installation was interrupted, choose **Finish interrupted update** and
approve the displayed release. Check for newer releases after it finishes.
Restoring an interrupted rollback still requires an administrator.

The updater checks the archive against GitHub's asset digest and compares its
source commit with the fetched tag. `console apply` takes Snapper snapshots
where configured before activating the checkout, then applies the bundled
binaries and manifest. Existing Console checkouts in `/etc/console` use a
checkout exchange. If `/etc/console` only contains configuration, the first
release checkout is installed at `/etc/console/.release`. The updater runs the
desktop health check before recording success. If the first installation stops
after activation, `sudo console-update` resumes it from the saved release.

To return to the previous release, open **Console Updates** and select
**Undo last update**. The updater shows which release it will restore and
offers the available update approval methods. Undo works
offline. You can also run `sudo console-update --rollback`.

The updater preserves the previous checkout and its binaries, and applies
them as a new generation. **Undo last update** becomes available once there is
a previous managed checkout. Background checks hold the rolled-back tag until
a newer stable tag appears. Where the boot menu supports snapshots, the
previous snapshots are available there.

## Automatic system package upgrades

The desktop manifest installs `console-system-packages.timer` and a pacman
hook. The timer checks for system packages every six hours on AC power, with
up to 30 minutes of random delay. These upgrades run without a pattern
prompt. Automatic upgrades require a Snapper configuration named `root`
covering `/`, a readable Limine menu and an active
`limine-snapper-sync.service`. Hosts without this integration keep their
usual package upgrade workflow.

After a successful Console package upgrade, the hook blocks direct full
upgrades such as `pacman -Syu` while the timer and snapshot watcher are
active, the root configuration still applies and the recorded snapshot
remains in the boot menu. A failed attempt to create or publish the next
snapshot releases the restriction. Individual installs remain available.

Console checks for upgrades with a temporary configuration and private
repository databases. It reads installed packages from the host database.
Only after verifying a new rollback entry does it update `/etc/pacman.conf`
for the full transaction. The `core`, `extra` and enabled `multilib` servers
use the Arch Linux Archive from 30 days earlier. Other repositories keep
their configured servers. An idle check leaves the host configuration alone.

Before upgrading, Console requires at least 5 GiB free on the root filesystem,
trims the package cache to two versions with `paccache` from `pacman-contrib`,
and waits up to two minutes for the new Snapper root snapshot to appear in
`/boot/limine.conf`. If it cannot find the boot entry, it stops before
installing packages. Check `journalctl -u console-system-packages.service`
for the scheduled run. **Undo last update** restores the Console release
and does not undo a system package upgrade.

## Allow full system upgrades with a pattern

On Arch and CachyOS, an administrator can opt in to a separate **System Updates**
launcher entry for the desktop account (UID 1000). It uses the pattern enrolled
for Console updates. Drawing it approves a full `pacman -Syu --noconfirm` with
the repository and snapshot rules above and default answers. It excludes
AUR builds and Flatpaks.
The helper accepts no package names or additional options. Other administrator
prompts keep their existing authentication methods.

From a trusted checkout containing the system upgrade helper, build on the
target machine and install the two programs together. Enroll the login pattern
first if needed. The separate copies stay in place across Console releases.
Repeat these steps to update them.

```sh
cargo build --locked --release --bin console-update --bin console-update-pattern
sudo install -d -m755 /usr/local/lib/console-system-upgrade
sudo install -m755 target/release/console-update /usr/local/lib/console-system-upgrade/
sudo install -m755 target/release/console-update-pattern /usr/local/bin/console-system-upgrade-pattern
sudo visudo -cf tools/system-upgrade/console-system-upgrade.sudoers
sudo install -m440 tools/system-upgrade/console-system-upgrade.sudoers /etc/sudoers.d/console-system-upgrade
sudo install -Dm644 tools/system-upgrade/console-system-upgrade.desktop /usr/local/share/applications/console-system-upgrade.desktop
```

Keep the handheld connected to power during an upgrade. To check progress,
run `journalctl -u console-system-upgrade.service -b`. Removing
`/etc/sudoers.d/console-system-upgrade` revokes the grant. Remove the launcher
entry as well to hide it.
