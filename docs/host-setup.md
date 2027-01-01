# Console Setup

On the first graphical Console session on each machine, an unprivileged user
service opens Console Setup. It reports the display modes advertised by DRM,
memory, battery, ACPI lid, controllers, display manager, desktop integration
and host presets. The check is local. It records that the prompt was shown
and asks whether to review the settings. Declining the review changes no
settings. Opening the application again works at any time.

A new machine may share a home directory with an old one. The first-run marker
uses the systemd machine ID under `~/.local/state/console-setup/`. Desktop
answers in `choices.json` follow the home directory. System actions require
confirmation on each run. Review the final list before applying it. No skips
that group, leaving its current configuration alone.

Open **Settings → General → Device setup** to review options on this machine.
You can also open **Console Setup** or run `console-setup --status` for a fresh report.
Use `console-setup --menu` to change the selections. The checker uses the
installed manifest. Both the release directory and a checkout in /etc/console
are supported. The `console-application-setup` crate builds the installed
`console-setup` program and handles both the user and administrator steps.

## Local host presets

The [preset catalog](../crates/console-application-setup/src/host/presets.rs)
defines the three names the administrator operation accepts. Each name
selects one fixed configuration file and its complete contents.

| Name | Setting | File under `/etc` |
| --- | --- | --- |
| `delay` | Allow sleep inhibitors up to 15 seconds | `systemd/logind.conf.d/50-console-delay.conf` |
| `zram` | Use zstd, a RAM-sized limit and swap priority 100 | `systemd/zram-generator.conf.d/60-console.conf` |
| `watches` | Offer 524288 inotify watches per user when the current limit is lower | `sysctl.d/60-console-watches.conf` |

An imported Setup answer cannot apply a preset. Review the destination with
`console-setup --status` and choose changes in `console-setup --menu`.
Restore requires the file to still match the exact bytes Setup wrote.

## Browser engines

Select one or more of WebKit, Servo and Chromium in Console Setup. Skip all
three to keep the current selection. The same choice is available from the
command line. For example, to install WebKit and Servo together, run

```sh
console-setup --browser-engines webkit servo
```

Nix may download or compile large packages. Each successful selection replaces
the engine set for this user. Restart Console Browser to use the new set.
Previously installed system browsers stay installed. With no selection, the
Arch release can use an existing system Chromium installation. Fresh Arch
installations without Chromium need at least one engine to use Console Browser.
After a Console update, repeat the selection to rebuild the workers from the
updated release.

On NixOS the default desktop package uses WebKit. Set
`services.consoleDesktop.browserEngines = [ "webkit" "servo" "chromium" ];`
to include all three. Any nonempty subset is supported.

## Choosing defaults

The [setup schema](../crates/console-device-preferences/src/setup.rs) defines
the 16 checklist items. The shipped defaults select all six desktop groups
and the sleep delay for review. On Legion Go, only services and launchers
are offered from the desktop group. Login migration requires a desktop
running SDDM.

The shipped settings are in `/usr/local/share/console/setup/defaults.ini`.
An administrator can override specific keys in `/etc/console-setup.ini`.
Users can do the same in `~/.config/console/setup.ini`. For example, to keep
existing terminal preferences and offer FreeTube by default, use

```ini
[desktop]
terminal = no

[host]
freetube = yes
```

Setup protects existing preferences in its initial suggestions and reuses
previously confirmed desktop answers. It leaves unsupported actions and
existing system presets alone. Detection helps decide which options to
offer. It does not benchmark workloads or determine optimal performance.

The [portable backup](../crates/console-session-restore/README.md) includes
the answers saved in `~/.local/state/console-setup/choices.json`. Each key
holds a JSON boolean. An imported `false` replaces an earlier `true`.
Omitted keys keep their local answers. Setup still checks which options
the machine supports and asks for confirmation before applying changes.

## Device preferences in Settings

The [factory settings](../files/home/@user@/.config/console/factory-defaults)
list the installed defaults. Personal overrides go in the adjacent `defaults`
file in the Console configuration directory. The first assignment for a key
wins. Remove a personal override to inherit the installed value again. An
older `follow-light` file takes precedence over the factory value until you
save a new choice.

| Settings tab | What you can change | Storage and backup |
| --- | --- | --- |
| General | Desktop and Game Mode touchpad vibration | Saved in `defaults` and applied when the controller switches profiles |
| Display | Minimum and maximum brightness, step size and automatic brightness on devices with a sensor | Limits use thousandths of the panel maximum. The backup includes these preferences and leaves learned sensor readings local. |
| Display | Night Light temperatures, transitions and fallback clock | The schedule uses UTC when location is unavailable. The backup includes the schedule and any saved mode. |
| Display | Rotation and separate landscape and portrait sizes | Connector preferences live under `screens/`. The OS backup stores settled display layouts by hardware combination. |
| Display on the native compositor | HDR, adaptive sync, mirroring and configured touchscreen routes | `console-display hardware` prints the hardware section of `compositor.json` for separate backup. Review device identifiers before reusing it. |
| Sound | Equalizer and playback leveling | WirePlumber stores these settings separately from the OS backup. |
| Status bar | Placement, thickness, indicators and widget order | The backup includes the saved layout. Local applet selections stay on each machine. |

Use the [checkpoint and restore instructions](../crates/console-session-restore/README.md)
to transfer personal settings. A machine profile in [machines.conf](../machines.conf)
selects the setup options supported on that machine. Setup uses the table
embedded in the installed build, so changing a profile requires rebuilding it.

## Defaults and ownership

| Area | Console policy | How to adjust it |
| --- | --- | --- |
| Power key | Only the Console session requests the logind power-key inhibitor. | Create `~/.config/console/system-power-key` to let logind handle it next session. Check any host-wide HandlePowerKey override too. |
| Sleep | Allow the locker up to 15 seconds to finish. The sleep delay ends when the inhibitor is released. | Edit the administrator-owned `/etc/systemd/logind.conf.d/50-console-delay.conf` installed once. Keep lid and battery policy in the existing Console settings. |
| Fingerprints | A closed ACPI lid suppresses Console reader checks. Unknown or absent lid state keeps existing behavior. | Create `/etc/console-auth/external-reader` for an accessible external reader. System sudo and polkit rules remain with the administrator. |
| Login | Keep the current display manager unless explicitly switched. | The supported migration is from an SDDM link to the current Console account. Other managers are reported. Legion Go retains its existing machine profile. |
| Apps and terminal | Seed Alacritty as the XDG terminal where no list exists. Offer app colors, file defaults, desktop links and a separate LibreWolf launcher. | The separate profile allows Console's unsigned extension. Existing browser profiles are untouched. GTK, Qt and terminal changes can affect other sessions for this account. |
| Memory | Preserve the swap layout. An optional zram-generator preset uses zstd, a RAM-sized limit and priority 100. | Review compressed swap on low-memory machines. Console needs disk swap for hibernation. Boot and resume configuration stay with the host. |
| File watches | Preserve a configured or larger limit. Offer 524288 watches on smaller setups. | Set the limit in the sysctl drop-in if needed for large projects. |
| Controllers and packages | Offer InputPlumber, FreeTube via Flathub and Pamac via yay. | The package managers keep their prompts. These tools need the respective provider. |
| Boot and storage | Preserve encryption, initramfs, UKI names, EFI entries, splash, rollback, Thunderbolt and the current I/O scheduler. | Use the host installer and storage tools. The Legion Go keeps its existing dedicated configuration. |
| Power and networking | Keep the host's Wi-Fi and USB power saving, zswap, BBR, ARP, DNS and Docker settings. | See [Wi-Fi privacy](#wi-fi-privacy) for the NetworkManager identity defaults. |
| Other services | Preserve print sandboxing, mise tools and PATH, sudo policy, oomd, file limits, stop timeouts, indexing and GVFS sleep hooks. | Manage them with their own packages. Console does not reset local settings when replacing a desktop. |

## Refreshing application colors

Choose a base theme in Settings or run `console-theme set forest`. Selecting
the same theme again regenerates the application palettes and keeps individual
color overrides. Use `console-theme get` to see the saved choice.

Console's Alacritty configuration watches `~/.config/console/palette.toml`.
An open terminal can change colors while a program inside it keeps its own
background. Reopen that program if it cached the old colors. GTK, Qt and
the Console LibreWolf profile may also need to reopen to read new settings.
The next Console login screen uses the desktop account's theme for both
the pattern and the status bar.

## Wi-Fi privacy

The Linux desktop installs system-wide NetworkManager defaults for Wi-Fi.
They take effect after NetworkManager reads the configuration and the
connection next activates. Rebooting does both for an automatic connection.
Installation leaves saved profiles and active connections alone.

Scanning uses randomized MAC addresses. Each full activation requests a
fresh MAC and a fresh seed for DHCP identifiers and IPv6 private addresses.
The seed lasts through lease renewals. Roaming between access points on
the same connection does not request a new identity. DHCP omits the hostname
and IPv6 prefers temporary addresses. Ethernet and VPN profiles are outside
the Wi-Fi rule.

Explicit profile values take precedence. Check driver support and any
existing profile settings, especially a fixed `connection.stable-id`.
These defaults reduce tracking by nearby networks. Websites can still link
visits through the public IP address, accounts and browser data. Network
logins and other local services can still identify you.

A captive portal may ask you to sign in again. For a network that needs
a consistent identity, set a private address and seed for just its saved
profile, then reconnect. Replace `Home Wi-Fi` with the profile name.

```sh
nmcli connection modify id "Home Wi-Fi" \
  wifi.cloned-mac-address stable connection.stable-id '${CONNECTION}'
```

Use `permanent` in place of `stable` only if that network requires the
factory MAC. To return both settings to the defaults, use empty strings
for their values. For a system-wide opt-out on Arch, leave the installed
`/etc/NetworkManager/conf.d/60-console-wifi-privacy.conf` empty. Console
installs it only once. On NixOS set
`services.consoleDesktop.privateWifi = false;` and rebuild.

### Joining a secured network

Enter the password in Settings. For automation, pipe one line from a secret
provider into `console-wifi join "Network name" -`. The final dash selects
standard input. The command refuses an interactive terminal for this mode.
Use `console-wifi join "Network name"` for saved or open networks.

The old positional password is rejected. Putting a password on a command
line can expose it in the shell history and process list before Console
starts. Both Settings and the CLI now supply new credentials to NetworkManager
through a private pipe and discard the prompt output. NetworkManager can
still save the connection. The explicit `console-wifi share` command still
prints the active network's credentials.

## Connecting two computers

Use [console-peer](../crates/console-network-peer-connections/README.md) to verify
two device IDs or send one file over a local network. The receiving
computer chooses where to save it. Each connection requires both IDs.

## Sharing images

In Files, **Send to device** labels the type of copy being sent. For images,
Console sends a still PNG named `image.png` to LocalSend. The screenshot
notification uses the same path. Rebuilding the picture from pixels removes
embedded details such as GPS tags, camera model, author and thumbnail.
It clears hidden color values in fully transparent pixels. Check the visible
picture for faces, names, locations and other sensitive content yourself.

JPEG, PNG, GIF and WebP use the built-in decoders. Animations become a single
frame and colors may change. The input limit is 32 MiB and 25 million pixels.
An unsupported image or conversion failure stops sharing. The original stays
unchanged. Files labeled **original file**, including documents and videos,
retain their metadata.

LocalSend can open its copy after the launcher exits. Successful copies
remain in private folders under the user's runtime directory until the
system clears that directory. A failed launch removes its copy immediately.

## Hardware details in restricted apps

The [disposable app and restricted command launchers](architecture/application-permissions.md)
use the hostname `app` and hide Linux procfs entries for processor and
memory details, devices, disks, kernel modules, uptime and boot identity.
This also applies after granting a disposable app network access.
Programs that rely on these files may report incomplete information or fail.
Applications can still query processor instructions, timing, shared display
services and, when allowed online, network interfaces. Regular launches
keep their existing access.

## Applying and restoring

Run as the desktop user. Login and system changes ask for sudo separately.
`console-setup --desktop` explicitly applies every user group without a menu.
It can replace GTK stylesheets and terminal configuration. Review the menu
first for a machine with existing preferences. Use `console-setup --undo`
to restore the latest desktop batch and save a copy of the current files.
Desktop backups include file contents and symlink targets.

`console-setup --login` opens the private pattern chooser if necessary,
validates the installed release and stages the login files. Save a pattern
and keep it set. Console can log in automatically when a pattern is absent.
The switch asks again after logout, retains the text recovery menu, and
leaves bootloader hooks alone. It never stops the current session. Reboot
after success. For recovery, use Ctrl+Alt+F3, sign in with the normal account,
run `console-setup --restore-login` and reboot. The original SDDM package and
configuration stay in place. Its previous autologin policy will return.

`console-setup --restore-host zram watches` restores presets previously
activated by the checklist. The delay preset can also be named. Modified
files are left for review. System backups live under `/var/lib/console-setup`
and `/var/lib/console-host-presets`. A reboot applies system changes.
To remove optional packages or disable InputPlumber use the corresponding
package manager or systemctl.

## Tests

From the checkout run `cargo test --locked -p console-application-setup`,
`cargo test --locked -p console-login-window --lib` and
`cargo test --locked -p console-manifest-engine`. The setup tests simulate
home and system writes, including interrupted login replacement. A graphical
session and real login still need an on-device check.
