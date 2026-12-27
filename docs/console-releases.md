# Console releases

Console desktops on x86-64 Arch Linux and compatible distributions can install
prebuilt releases from `reeveng/hypr-console`. A release includes the programs
named by `desktop.conf` and all machine profiles in `machines.conf`. The apply
engine selects the profile that matches the host.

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

## Set up update checks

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
