# Portable settings

Version 4 of [the OS backup](../crates/console-session-restore/README.md)
extends the 37 [factory preferences](../files/home/@user@/.config/console/factory-defaults).
For a new PC, the [setup transfer](../crates/console-session-restore/SETUP.md)
adds a software inventory and installation preferences to this document.
It removes workspace names and makes monitor identifiers optional.
Versions 1 through 3 leave the following choices on the destination alone.

| Setting | What the checkpoint saves | What login restores |
| --- | --- | --- |
| [Idle timers](../crates/console-device-lock-configuration/src/idle.rs) | Explicit battery and plugged-in values for dim, blank, lock and suspend | A missing override inherits the general delay, even if the destination had its own override. An explicit delay stays explicit. `never` disables the timer. |
| [Calculator](../crates/console-application-calculator-configuration/src/lib.rs) | `decimal` or `scientific` | The six-byte number format record. An absent preference leaves the record alone. |
| [Theme](../crates/console-core-color/src/palette/preferences.rs) | `desktop`, or a preset or custom hue with explicit role colors | Desktop mode removes the local theme file. An explicit selection replaces all overrides. Roles without overrides inherit from the base. Login regenerates palettes locally. |
| [Shortcuts](../crates/console-input-actions/src/portable.rs) | Built-in desktop jobs edited in `buttons.toml` | Each listed job replaces all its bindings. Empty bindings disable a job. Omitted jobs, private workspaces, application shortcuts, comments and other tables stay local. |
| [Wallpaper](../crates/console-session-restore/src/session/setup/configuration/personalization.rs) | Automatic rotation or a built-in picture name | The selection only. Assets, private pictures and live scene programs stay local. |

## Import rules

Shortcut conflicts are checked against the final set of physical keys and
controller buttons, including destination defaults. A swap can change two
jobs together. If a shortcut is already taken, free it on the destination
or change the assignments in the backup before retrying.

The settings owner checks each section before publication. The document
and local files retain their size limits. A failed write leaves the import
pending. Remove the pending copy before login to cancel it.

Keep [host presets](../crates/console-application-setup/src/host/presets.rs)
local. A saved checklist answer has no authority to write a drop-in. Setup
checks the current host and requires confirmation before applying the
administrator operation. Backups of previous system files stay on that host.
Credentials, unlock patterns, learned sensor readings and launch commands
also stay local.
