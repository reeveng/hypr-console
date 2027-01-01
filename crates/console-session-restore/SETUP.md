# A setup file for another PC

Use a [version 4 setup file](examples/setup.json) to move desktop settings and
record what an installer should provision. The setup commands use the same OS
document as session restore, with a stricter export policy and a required
`installation` section. A local session directory also contains private
recovery data. Copy only the file produced by `--export-setup`.

On the source PC, take a fresh checkpoint and create a new file.

```sh
console-resume checkpoint && session-start --export-setup desktop.json
```

On the destination, validate the file without changing anything, then stage
the supported settings. The import checks the file again, so a provisioning
script can call the import directly. Sign out and back in to apply it.

```sh
session-start --check-setup desktop.json
session-start --import-setup desktop.json
```

Export refuses to overwrite an existing file. Import refuses to replace a
pending request. The [normal login and retry rules](README.md) apply.

## Keeping the same monitor

When a monitor moves with you, add `--monitor-ids` before the filename on
export, check and import. The existing display service can then match make,
model and serial, with connector fallback for ambiguous monitors, and recall
the saved configuration. This option includes the identities of **all**
saved monitor combinations. Both modes omit active and named workspaces.

```sh
session-start --export-setup --monitor-ids desk.json
session-start --import-setup --monitor-ids desk.json
```

The default export has an empty `displays` list. It records layout preferences
in `installation.layouts` without identifying the hardware. Each layout lists
built-in or external outputs, pixel modes, refresh in hertz, position, scale
and transform. A mirror refers to a zero-based output in the same list.
The destination keeps its local layouts. Automatic matching of anonymous
layouts to new hardware still needs a destination implementation.

## What login applies

The existing settings owners restore the checked defaults, status bar,
Night Light, saved setup suggestions and supported application settings.
Version 4 also supports per-power idle overrides, theme colors and the
wallpaper selection. A missing wallpaper leaves the local choice alone.
`"follow"` selects rotation. A name such as `"lazy-river"` selects a
[shipped picture](../../theme/sky.toml). Custom assets, paths, scene
programs and image sources stay local. Capture recognizes the standard
two-line selection written by the wallpaper service.

## What an installer can read

The [installation schemas](src/session/setup/configuration/installation.rs)
describe requests. Login preserves these requests across checkpoints without
installing packages, changing services, granting access, or enabling filters.
An installer must resolve packages from trusted destination sources, check
availability and permissions locally and report unsupported requests.
Omission never asks for software to be uninstalled.

| Section | Included data |
| --- | --- |
| `packages` | Up to 4,096 unique package requests. Pacman, AUR, Nixpkgs and mise take a name. Flatpak takes an application ID, user or system scope, and branch. |
| `layouts` | Up to 64 layouts of 1–16 outputs. A mirror must point directly to a source. |
| `filters` | Color filter, inversion, ad and tracker blocking, and whether third-party cookies are enabled. |
| `accessibility` | Text scaling from 50 to 400 percent, high contrast and reduced motion. |
| `audio` | Output role, playback volume from 0 to 100 percent and mute. |
| `power` | Battery and plugged-in choices of power saver, balanced or performance. |
| `updates` | Manual, notify or automatic. |

Only explicit setup export scans the Software Store catalogue and its Nix
profile. The result is a best-effort inventory. Pacman can report foreign
packages without distinguishing AUR origin. Review those before provisioning.
Unavailable managers, unsupported names and private sources may require
manual choices. Remote URLs, repository configuration, versions of local
tools, installation paths and launcher commands are excluded. Export refreshes
the package list and available display layouts. Add optional policies to the
JSON before checking it. Omitted switches mean no request. Use `"off"` to
explicitly disable a switch.

The schema has no credential fields. Keep passwords, tokens, private keys,
Wi-Fi details, browser profiles and unlock patterns out of the file. Software
names and optional monitor IDs can still identify a workstation. Inspect them
before sharing. A schema cannot detect a secret deliberately used as a valid
identifier.
