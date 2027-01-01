# Live wallpapers

Console owns visibility and playback for every executable selected under
Settings → Wallpaper. Register a trusted Wayland executable or a symlink
under `$XDG_CONFIG_HOME/console/wallpaper-scenes/` (normally
`~/.config/console/wallpaper-scenes/`). Use the background layer and the
`console-paper-live` namespace. The executable runs as the session user
in `console-wallpaper-live.service`.

## Playback

The wallpaper service asks `console_compositor::desktop_visibility::desktops`
for unlocked desktops without foreground windows. Hyprland supplies power,
workspace and layer information per output in a batch. Console supplies its
session protection, displayed workspaces and shared layer stack. The
`console-device-visibility` policy distinguishes the transparent home screen and
desktop furniture from covering menus and panels.

The first exposed desktop starts the scene. When none remain, the service
asks systemd to send SIGSTOP to every process in the scene unit, retaining
its memory and last frame. Uncovering it sends SIGCONT. The unit stays
manageable so a compositor switch can stop the paused scene and retire its
Wayland connection. A different selection retires the old scene even when
hidden. If pausing fails, Console requests a stop and can
start fresh on the next reveal. An unavailable compositor counts as covered.
Compositor events drive changes. A five-second visibility check while a
scene is selected catches missed events, lock changes and layer fades.

One unit covers all outputs. A renderer may skip individual hidden outputs.
It can rely on Console for suspension when all are hidden. Bound simulation
steps after a long gap in frame callbacks. Avoid holding shared locks or
resources that other services must acquire while the scene is paused.

## Scene protocol 1

Console sets `CONSOLE_LIVE_WALLPAPER=1` and `CONSOLE_WALLPAPER_PROTOCOL=1`.
When the session runtime directory is available, the variables below give
absolute paths to independent, atomically replaced files. Each contains one
lowercase word. Read on startup and reopen after changes or a long gap.
A directory watch can detect replacements without polling. Missing or
unrecognized values leave the scene free to use its own defaults.

| Variable | Values |
| --- | --- |
| `CONSOLE_WALLPAPER_WEATHER` | clear, cloud, fog, rain, snow, storm |
| `CONSOLE_WALLPAPER_SKY` | night, dawn, sunrise, day, sunset, dusk |
| `CONSOLE_WALLPAPER_SEASON` | spring, summer, autumn, winter |
| `CONSOLE_WALLPAPER_MOON` | new, waxing, full, waning |

The wallpaper service uses the existing weather client and local sky
calculations. It shares no coordinates. Weather retains the existing
`$XDG_RUNTIME_DIR/console/wallpaper-weather` path. Its modification time
records the last successful reading. A failed refresh or a change in
daylight leaves that time intact. The other feeds are refreshed before
launch or resume and as local conditions change while visible.
