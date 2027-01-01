# Portable OS settings

The default session keeps a versioned `os.json` in
`$XDG_DATA_HOME/console/resume/default/` (normally
`~/.local/share/console/resume/default/`). Setting `CONSOLE_RESUME_PATH`
replaces the directory above `default/`. Named sessions have their own files.
The session service also keeps window titles, process records and program
launch instructions in local files. Share only the exported OS document.

## Move settings to another computer

On the source computer, run these commands to take a fresh checkpoint and
export it to a new file.

```sh
console-resume checkpoint
session-start --export-os my-desktop.json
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

At login, the session owner validates the pending file again, merges the
registered settings into the user's defaults and publishes the OS document.
Each file is replaced atomically. If a step fails, the pending copy remains
for retry. The two writes can finish separately. Local comments, unrelated
defaults and layouts for other display combinations survive the merge.
A matching imported layout wins. Display identifiers can include serial
numbers and the document can include workspace names. Review it before sharing.

## What version 1 covers

`console_resume::session::configuration::SCHEMA` implements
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
| Keyboard | Layout, alphabets and automatic keyboard actions |
| Applications | Clock format and search engine |
| Battery | Alert thresholds |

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
