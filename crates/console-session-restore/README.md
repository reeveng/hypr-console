# Portable OS settings

The default session keeps a versioned `os.json` in
`$XDG_DATA_HOME/console/resume/default/` (normally
`~/.local/share/console/resume/default/`). Setting `CONSOLE_RESUME_PATH`
replaces the directory above `default/`. Named sessions have their own files.
The session service also keeps window titles, process records and program
launch instructions in local files. Share only the exported OS document.

## Set up another PC

Use the [setup transfer guide](SETUP.md) and [example](examples/setup.json)
to include installed software requests and portable display preferences.
`session-start --export-setup desktop.json` excludes workspace names and
monitor identities by default. Add `--monitor-ids` to recognize the same
monitors after moving them. Use `--check-setup` to validate the file and
`--import-setup` to stage it. Package requests and future policies are
declarative. Login never runs an installer.

## Move a full OS backup

On the source computer, run these commands to take a fresh checkpoint and
export it to a new file.

```sh
console-resume checkpoint && session-start --export-os my-desktop.json
```

Copy that file to the destination and run this command there.

```sh
session-start --import-os my-desktop.json
```

Sign out and back in through the normal Console login. The command stages
a validated copy in `pending-os.json` beside the destination's active snapshot.
The running desktop can continue saving. Export refuses to overwrite a file,
and import refuses to replace a pending request. To cancel before login,
move the pending file out of the default session directory.

At login, the session owner validates the pending file again and checks
shortcut conflicts against the destination before changing preferences.
It merges the defaults and shortcut assignments, restores the included
calculator and appearance settings, merges saved Setup answers into
`choices.json` and publishes the OS document.
Each file is replaced atomically. If a step fails, the pending copy remains
for retry. The writes can finish separately. Local comments, unrelated
defaults and layouts for other display combinations survive the merge.
A matching imported layout wins. Display identifiers can include serial
numbers and the document can include workspace names. Review it before sharing.

## What version 4 covers

New checkpoints include all 37 preferences in
[factory-defaults](../../files/home/@user@/.config/console/factory-defaults).
Version 1 documents carry 14 preferences and version 2 documents carry 30.
Version 3 covers all 37 factory preferences. All three remain readable.
Import leaves newer choices on the destination alone.
Take a new checkpoint before exporting to include the additional settings.
Older readers reject version 4.

`console_session_restore::session::configuration::SCHEMA` implements
`console_core_schema::Schema`. It composes the compositor choice, checked
preference groups and display profiles. Readers reject unsupported versions,
unknown preferences, invalid values and inconsistent display layouts.
The first successful snapshot carries forward existing `setups.json` layouts
when there is no OS document.

| Section | Saved values |
| --- | --- |
| Compositor | Console or Hyprland |
| Displays | Per connected set, each screen's identity, hardware characteristics, mode, refresh rate, position, scale, transform, mirroring, focus and workspace assignments |
| Desktop | Caps Lock behavior, window placement, pointer speed and acceleration, viewer delay |
| Keyboard | Layout, alphabets, automatic keyboard actions and dictation language |
| Applications | Clock format, search engine, picture, web page and text editor IDs, sound effects and the local measurement switch |
| Battery | Alert thresholds |
| Books | Background and text colors, typeface and text size |
| Idle | General, battery and plugged-in dim, blank, lock and suspend timers, locking on suspend and preferred unlock method |
| Wallpaper | Automatic rotation or a built-in picture |
| Installation | Optional software requests, anonymous layouts, filters, accessibility, audio, power and update preferences |
| Device | Brightness bounds, step and ambient light following, controller haptics and the Night Light schedule |
| Night Light | Scheduled, always on or off, when explicitly saved |
| Status bar | Built-in widgets and layout, when saved. Applet permissions stay local. |
| Calculator | Decimal or scientific notation, when saved |
| Theme | Desktop inheritance or an explicit base with color overrides |
| Shortcuts | Explicit bindings and disabled built-in desktop jobs |
| Setup | Saved checklist answers, when present |

Review the idle and lock choices before importing. They can disable a timer
or locking on suspend. Missing power-specific timers in version 4 inherit
the general value. Credentials and measurement records stay local. The
preferred unlock method depends on what the destination supports. Editor
IDs do not install software.
Only desktop answers are reused as suggestions in Setup. Import never applies
[host presets](../../docs/host-setup.md#local-host-presets).
See [import rules](../../docs/portable-settings.md) for inheritance and shortcut conflicts.

The normal login remembers the last running compositor. Explicit Console
selection takes priority. A machine without native compositor support uses
Hyprland. The existing display service can reuse compatible mode and scale
preferences for unfamiliar external displays. New hardware may need manual
adjustments. Installed software, credentials, device paths, wallpaper assets,
scene executables and local window recovery stay on their original machine.

The watcher captures the compositor at startup and updates settled layouts
on changes. The default checkpoint interval is 60 seconds. Session shutdown,
logout, reboot and poweroff use the existing checkpoint path. On a pause,
sleep or hibernation request the watcher refreshes preferences and retains
the last settled display layout, since outputs can power down before the
request arrives. Unchanged documents are left in place.
