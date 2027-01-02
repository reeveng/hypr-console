# Wayland compositor adapter

Run the prototype inside an existing Wayland session. It opens an 800 × 480
virtual display and tiles shared-memory XDG toplevels in a Dwindle tree. Add
`--headless` before the socket path to exercise the protocol without opening a
host window.

## Compositor and host boundaries

`console-compositor-core` defines the portable surface lifecycle and input
events. It holds a pointer grab on its original surface until the buttons
are released or the adapter cancels the grab. Toplevels and popups share
`SurfaceRequest` and `SurfaceEffect` for
commits, configuration, buffer changes, and closing. The configuration
payload can describe the geometry and state of either kind of surface.
`console-compositor-layout` owns workspace state and placement. These crates
are the contract for client and host adapters. A native application owns a
client window and draws its content. The compositor keeps its identity and
desired placement in `ManagedWindow`. Its Wayland adapter owns protocol
objects, configuration acknowledgements and buffers. Shell clients receive
read-only snapshots.

`console-core-display-modes` owns output geometry, mode selection, per-connector
preferences and mirror links. `console-compositor-commands` defines the
versioned commands shared by clients and the service. These four portable
crates use `no_std` and forbid unsafe code. Their collections require an
allocator. The kernel boot screen uses `console-core-screen-orientation`
directly for allocation-free panel mounting and picture dimensions.

Check the portable crates and the kernel together with

```sh
cargo check --locked --target x86_64-unknown-uefi -p console-kernel \
  -p console-core-display-modes -p console-compositor-core -p console-compositor-layout \
  -p console-compositor-commands
```

The portable rendering contract streams an ordered list of clears, images,
and borders for a target. Images carry their placement, crop, and orientation.
Targets can limit work to a damaged pixel region. Each renderer supplies its
own image resource and submission types, so graphics handles and completion
mechanisms stay with their adapter. The software renderer drives window capture
and can also drive display output through this contract.

The installed `console-compositor-service` executable runs one server. Its
crates divide ownership of the server's resources as follows.

| Crate | Responsibility |
| --- | --- |
| `console-compositor-wayland-service` | Owns sockets, the event loop, configuration reloads, control requests and lock recovery. |
| `console-compositor-configuration` | Parses and validates bindings, appearance, scripts and hardware settings independently of Wayland. |
| `console-compositor-wayland-desktop` | Dispatches protocol requests and coordinates surfaces, window roles, session locks and presentation. |
| `console-compositor-wayland-buffers` | Tracks shared memory, graphics imports, synchronization points and scanout leases. |
| `console-compositor-wayland-seat` | Routes input and owns focus, serials, touch contacts and virtual device state. |
| `console-compositor-wayland-native` | Drives Linux framebuffer and DRM/KMS outputs and reads physical input devices. |
| `console-compositor-xwayland` | Manages the Xwayland process, readiness and X11 window manager connection. |

All Wayland request handlers share one desktop so that destroying a surface
can invalidate its roles and input targets together. The desktop checks lock
policy before routing input to the seat. A buffer can outlive its protocol
object while a display still reads it. The scanout lease keeps the resources
for that read alive until the display releases them.

## Run on a Wayland host

```sh
session_dir=$(mktemp -d "${XDG_RUNTIME_DIR}/console-compositor.XXXXXX")
cargo run --locked -p console-compositor-wayland-service -- "$session_dir/wayland"
```

In a second terminal, set `WAYLAND_DISPLAY` to the absolute path ending in
`/wayland` before launching a client. The nested window forwards the host
keyboard layout, keys, mouse buttons, and scroll input. It scales pointer
coordinates when the host window is resized. Native mice and nested hosts that
offer `zwp_relative_pointer_manager_v1` also send relative motion to the
focused client, including motion beyond the visible cursor's travel at the
display edge. Nested mode scales the regular deltas into its own coordinates
and forwards the host's unaccelerated deltas as received.

Moving the cursor across a stationary nested desktop updates the rectangle
covering its old and new positions. Changes to a window or panel repaint its
affected area, including newly exposed pixels when it moves. If the host
still holds all display buffers, the compositor submits the latest frame
after a buffer is released.

Clients can lock the pointer or confine it to a region. Nested mode relays
capture to hosts that support pointer constraints. Super + Escape releases
capture when the host forwards the chord.

The compositor draws cursor surfaces supplied by Wayland clients and completes
their frame callbacks while visible. It supports XDG shell through version 3,
including nested menus,
client-requested popup repositioning,
and reactive popup placement. It also supports synchronized child surfaces
and clipboard selection on an active input seat. Wayland apps can also use
`zwp_primary_selection_device_manager_v1` for select-to-copy and middle-click
paste. This selection stays separate from clipboard history. Only the focused
client receives offers, and focus loss or locking invalidates them.
Pointer drag-and-drop between
Wayland clients uses the core gesture and action negotiation. The adapter sends
offers, displays the drag icon, and forwards file descriptors for data transfers.

## Workspaces and window management

The output starts on workspace 1. Each numbered or named workspace keeps its
Dwindle tree, floating windows, fullscreen window, and focus history. Moving
a floating window to another workspace preserves its rectangle. Leaving
fullscreen restores the window's tile or floating rectangle.

With `console-overview` running, swipe up from the bottom edge to arrange
tiled windows by touch. Drag a window to a side **+** to create a column or
to the **+** above or below a column to join its stack. This works within a
desktop and across desktops. Drag a divider to preview a new width or height
and lift your finger to apply it. Tap empty space to dismiss Overview.
Console and Hyprland share these gestures through the `console-compositor`
placement and relative resize operations.

With the desktop controller running, **Super + Ctrl + H/L** makes the focused
window narrower or wider. **Super + Ctrl + J/K** makes it taller or shorter.
Hold **Shift** as well to resize the aligned column or row. For example, in
a two-by-two grid, focus the upper left window and press **Super + Ctrl +
Shift + J** to make both upper windows taller. The resize stops at a break
in the divider. Each press requests 32 logical pixels and holding repeats.

Use a positive number or a selector such as `"name:Research notes"` for a regular
workspace. Use `"special"` for the unnamed scratchpad or
`"special:Quick notes"` for a named one. A special workspace opens over the
active regular workspace and receives keyboard focus. New windows open in the
scratchpad while it is shown. Tiled windows on it use a 24-logical-pixel outer
margin. The overlay stays up when you switch regular workspaces and closes
when its last window leaves.

| Default shortcut | Action |
| --- | --- |
| Super + 1–9 or 0 | Switch to workspaces 1–10 |
| Super + Shift + 1–9 or 0 | Move the focused window and follow it |
| Super + Tab | Return to the previous workspace |
| Super + arrow | Focus a window in that direction |
| Super + Shift + arrow | Swap the focused tile with its neighbor |
| Super + V | Toggle floating |
| Super + left or right mouse drag | Move or resize a floating window |
| Super + F | Toggle fullscreen |
| Super + C | Ask the focused window to close |

Nested shortcuts are available when the host forwards the chord. The scripting
API can replace the default bindings.

The portable focus policy follows pointer motion by default. Adapters resolve
the window under the pointer and report when a pointer grab, grabbed popup,
session lock, or keyboard-focused layer has priority. Set
`"focus_policy": "click_to_focus"` in `compositor.json` to
focus windows by clicking. `"follow_pointer"` restores the default. Changes
take effect on reload.

## Host configuration

The compositor reads `${XDG_CONFIG_HOME:-$HOME/.config}/console/compositor.json`
at startup. Pass `--config FILE` to select a different file. Editors can use
[compositor.schema.json](compositor.schema.json) for completion. Set the
optional `$schema` key to the path of a local copy. The compositor uses Rust
types to decode the file and validates references before installing it.

```json
{
  "version": 1,
  "output_scale_percent": 125,
  "tiling": {"inset": 8, "border_width": 2},
  "scripts": [
    {"name": "terminal", "program": "foot", "args": ["--title", "Console terminal"]}
  ],
  "on_start": ["terminal"],
  "bindings": [
    {
      "key": "KEY_ENTER",
      "modifiers": ["super"],
      "command": {"action": "run_script", "name": "terminal"}
    },
    {
      "key": "KEY_2",
      "modifiers": ["super"],
      "command": {"action": "switch_workspace", "workspace": 2}
    },
    {
      "key": "KEY_N",
      "modifiers": ["super"],
      "command": {"action": "toggle_special_workspace", "name": "Quick notes"}
    },
    {
      "key": "KEY_N",
      "modifiers": ["super", "shift"],
      "command": {"action": "move_window_to_workspace", "workspace": "special:Quick notes"}
    }
  ]
}
```

`output_scale_percent` is a positive integer and defaults to `100`. At `125`,
an 800 × 480 mode provides 640 × 384 logical units. Wayland clients can use
`wp_fractional_scale_v1` with a viewport or use the integer `wl_output` scale.
Panels and lock surfaces receive their target display's scale before they
draw. A hidden surface keeps using its last display's scale while that display
is connected.
Window placement and regional capture requests use logical coordinates.
Screenshot and screen-sharing buffers contain physical pixels. Changes take
effect on reload, or when the session unlocks if it is locked.

`console-scale --output CONNECTOR bigger` changes the running display and
remembers the size choice. The Rust session restores remembered scale and
rotation at login. The settings command also uses the compositor's advertised
display modes and logical positions. Live changes remain in effect until
another change or a configuration reload.

`tiling.inset` adds space on each side of a tiled window in logical pixels.
`tiling.border_width` draws a border in that space and is limited to the inset.
Both default to 3 logical pixels, so the border fills the inset. Set
`"tiling": {"inset": 0, "border_width": 0}` for edge-to-edge windows
without borders. The focused border, unfocused border and desktop background
follow the Console theme's `pink`, `edge` and `night` colors. Set
`tiling.active_border` or `tiling.inactive_border` to an RGB array to override
that border across theme changes. Tiling appearance updates on reload.

Use `outputs` to set the mode, scale, rotation, and position by display name.
This example requests the Legion Go panel's 144 Hz mode and places a
second display above it.

```json
{
  "version": 1,
  "outputs": {
    "eDP-1": {
      "mode": {"width": 1600, "height": 2560, "refresh_millihertz": 144000},
      "transform": 1,
      "scale_percent": 250,
      "position": {"x": 0, "y": 0}
    },
    "DP-1": {"position": {"x": 0, "y": -1080}}
  }
}
```

The `outputs` control command reports the names. The transforms `0`, `1`, `2`,
and `3` are 0, 90, 180, and 270 degrees. Wayland advertises the hardware
mode and rotation, and screenshots use the upright pixel dimensions.
Positions are in logical coordinates and can be negative. Automatic placement
skips the space reserved by explicit positions. If explicit positions overlap,
the later display is placed automatically and the compositor logs a warning.
In nested and headless modes, use names such as `CONSOLE-1` or `CONSOLE-2`.

The DRM/KMS backend applies `mode` preferences at startup, on reload, and when
a display connects. When `refresh_millihertz` is set, the backend chooses the
closest advertised rate within half a hertz at the requested resolution.
An unavailable mode falls back to the display's preferred timing. If a
driver rejects a live mode change, the backend tries to restore the previous
timings. The control response reports the active resolution and refresh rate.

The Linux DRM and framebuffer backends send direct touchscreen input as
Wayland touch contacts. Nested sessions forward the host's Wayland touch events.
Each unlisted touchscreen uses the first connected output. Use `touchscreens`
to route an exact evdev device name to a named output or disable its touch
input with `null`. The output rotation also applies to the touch coordinates.
Linux exposes device names under `/sys/class/input/event*/device/name`.

```json
{"version": 1, "touchscreens": {"Built-in Touchscreen": "eDP-1", "Controller Touchpad": null}}
```

Omit `bindings` to keep the default shortcuts. A list replaces them, and an
empty list clears them. Each script names an executable on `PATH` or at a
filesystem path. Arguments are passed as written. The child receives the
compositor's absolute `WAYLAND_DISPLAY` and runs in its own process.

Saving the file reloads the configuration. Send `reload_configuration` over
the control socket to reload it manually. The compositor validates the whole
document before replacing the active configuration. A failed reload reports
the file and error and keeps the previous configuration. `on_start` runs
when the compositor starts. `on_reload` accepts a list of scripts to run
after a successful reload. The file can be up to 128 KiB, with up to 64 script
entries in each of these two lists.

Scripts also receive `CONSOLE_COMPOSITOR_CONTROL` with the absolute path to the
control socket. Set it alongside `WAYLAND_DISPLAY` when launching
`controller-desktop` or `console-bar` from another terminal against this session.
The controller registers the configured evdev chords over the control socket.
The compositor sends a shortcut index to the controller, which runs the
action. Changing the bindings replaces the set. Compositor configuration
bindings remain available for chords the controller leaves free.

## Multiple graphics cards, mirrors and display signals

Keep `--native-kms` pointed at the primary card. Each entry in
`additional_drm_cards` selects another `/dev/dri/cardN` on this seat.
Check the card numbers after rebooting. Without this option, only the
primary GPU drives displays.

With `/dev/dri/card1` as primary and a second GPU on `/dev/dri/card2`,
this example requests adaptive sync on the internal panel and mirrors
it to an HDR-capable DisplayPort monitor on the second GPU.

```json
{
  "version": 1,
  "additional_drm_cards": [2],
  "outputs": {
    "eDP-1": { "signal": { "adaptive_sync": "on" } },
    "card2:DP-1": {
      "mirror": "eDP-1",
      "mode": { "width": 3840, "height": 2160, "refresh_millihertz": 60000 },
      "signal": { "hdr": "hdr10" }
    }
  }
}
```

- **Extended desktop.** Omit `mirror` for an independent workspace. Names
  on the primary GPU stay unprefixed. An unavailable secondary card logs
  a warning and the other cards keep running. Composition uses the primary
  renderer and per-card scanout buffers. Each output can submit again after
  its own page flip. Rendering work and acquire waits still share the event
  loop. Lock confirmation waits for every physical head, including mirrors.
- **Mirrors.** The target shows the source's upright image, cursor and lock
  screen with black bars as needed. Its mode and signal remain independent.
  The source controls scale and orientation while mirrored. Only the source
  is advertised to Wayland clients. Unplugging the source restores the target
  as a separate desktop. Chained and cyclic mirrors fail configuration
  validation. Headless `CONSOLE-N` outputs support the same workspace routing.
- **Adaptive sync.** Use `"on"` to request variable refresh (including
  FreeSync through DRM), `"off"` to disable it or `"default"` to leave the
  driver setting alone. The driver and monitor determine the usable range.
- **HDR.** The default is `"sdr"`. The experimental `"hdr10"` path checks
  monitor capabilities and tests an atomic change to a 10-bit framebuffer,
  BT.2020 RGB and PQ metadata. Clients can negotiate parametric sRGB or
  BT.2020/PQ through `wp_color_manager_v1`. Eligible fullscreen XR30 buffers
  can retain their PQ samples during direct scanout. Composition and captures
  use an sRGB working space, clipping highlights above a 203 cd/m² reference
  white. Mixed HDR composition, ICC profiles and scRGB remain unsupported.

The compositor logs rejected signal requests and keeps the working display
mode. An invalid document leaves the previous configuration active. Remove
the new keys to return to a single card with the default signal settings.

## Virtual outputs

In `--headless` mode, add displays to the 800 × 480 primary output through
`virtual_outputs` in `compositor.json`. Each entry specifies a physical width
and height. By default, displays appear in a row to the right of `CONSOLE-1` and start on
workspaces 2, 3, and so on. Each display inherits the default scale unless it
has an override in `outputs`.

```json
{"version": 1, "virtual_outputs": [{"width": 1280, "height": 720}]}
```

Use the control socket to list outputs and focus one before switching its
workspace or opening a window. Switching to a workspace that is already
visible focuses the display showing it. A capture request uses the Wayland
output it names. Reload the configuration to add, remove, or resize a virtual
display. Windows stay in their workspaces when a display disappears. A
returning display restores its previous workspace when it is available.

## Linux framebuffer and input

Run on the foreground Linux virtual terminal with access to the framebuffer
and readable evdev keyboard and mouse devices. Select the framebuffer exported
by the DRM driver, typically `/dev/fb0`. The backend uses its current 32-bit
mode and applies the configured rotation in software.

```sh
session_dir=$(mktemp -d "${XDG_RUNTIME_DIR}/console-compositor.XXXXXX")
cargo run --locked -p console-compositor-wayland-service -- --native /dev/fb0 "$session_dir/wayland"
```

The native Wayland seat handles keyboards, relative mice, indirect touchpads,
and direct touchscreens. The native compositor reads `pointer-speed` and
`pointer-acceleration` from the same Console preferences as Hyprland and
responds to edits during the session. Flat uses a constant multiplier.
Adaptive and the native default increase the gain smoothly with movement
speed. The native curve uses the touchpad's reported resolution when available.
Nested sessions leave acceleration to the host. Relative-pointer clients
still receive the original device counts alongside accelerated movement.

On a laptop touchpad, slide one finger to move the pointer and tap to click.
To drag, tap once, touch again within 180 ms, then slide and lift to release.
You can also hold the physical button with your thumb and move another
finger to drag or select text. With the button up, slide two fingers
vertically or horizontally to scroll. Lift both before starting a new stroke.
Button transitions and large position discontinuities reset the motion baseline.
Touching the screen hides the cursor without moving it. Pointer motion,
a button press or scrolling brings it back if the application shows a cursor.
The KMS session opens the touchpad through the same seat lease as a
mouse. The Legion controller's thumb pad still uses `controller-desktop`.

At startup the native compositor reads the GTK 3 cursor theme and size.
It uses the closest static left pointer in the system icon theme, up to 64×64
pixels, and falls back to the built-in arrow. Apps can supply their own cursors.
Shake the pointer back and forth to enlarge it temporarily, up to 2.5 times
its size. The compositor keeps the hotspot in place and draws the enlarged
cursor in software until it returns to normal size.

The launcher, Settings and other interactive panels take keyboard focus
when their first frame appears. You can leave the pointer over another
window and start typing in the launcher while results load. Use the arrow
keys or controller D-pad to move through results. Press Enter or the
controller's confirm button, click or tap to open a result. In Settings,
Page Up and Page Down switch tabs. Volume, brightness and media shortcuts
remain available while the panel has focus. Closing the panel returns
input to the active window.

The physical keyboard starts with the user's saved layout. With
`caps-lock=super` in the Console defaults, Caps Lock acts as left Super for
shortcuts and applications. A changed setting applies on the next press.
Dedicated laptop hotkey devices can send brightness, sound, media, display,
touchpad, calculator, screenshot and performance controls independently of
the typing keyboard.
Without a saved choice it uses `XKB_DEFAULT_LAYOUT`, falling back to US.
`XKB_DEFAULT_VARIANT` applies only when the system layout is selected.
If the selected layout's XKB data is missing at startup, the seat tries US.
Applications receive the active keymap and modifier changes from the seat.
The compositor stops on a VT switch, Ctrl+C, SIGTERM, or the control socket's
`stop` request. Run the command again when the VT is active to restart it.

This backend uses the framebuffer's current mode and completes frame callbacks
after a successful write. Software pacing uses the reported refresh rate or
60 Hz when the driver supplies no rate.

## Linux DRM/KMS

On NixOS, set `services.consoleDesktop.rustCompositor.enable = true` to add
**Console (Rust compositor)** to the login menu. Set
`services.consoleDesktop.rustCompositor.drmCard` if the intended card is
other than `/dev/dri/card0`. The first login seeds a missing
`${XDG_CONFIG_HOME:-$HOME/.config}/console/compositor.json` with the monitor
scale and rotation from the Console NixOS module.

In a Console login, open **Settings → General** and find **Desktop compositor
(advanced)** below **Hardware model** in **About Console**. Save your work
before confirming **Restart Desktop**. The switch closes open apps.
The launcher uses the configured DRM card. If the default `/dev/dri/card0`
is missing, it accepts a single available `cardN` under `/dev/dri`. When
multiple cards are present, configure the intended path explicitly.

The login launcher waits for the compositor to reply before handing the
display to the user service manager. `console-rust.target` starts the desktop
services and timers listed in `desktop.conf`, including Home, Overview,
Control Center, Clipboard, the keyboard, Night Light and window restore.
The launcher starts idle separately on KMS when lock recovery is configured.
It stops the target and its services when the compositor exits or the login
manager ends the session. A headless test of the compositor alone can use
`console-compositor-service --headless /absolute/path/to/wayland` without
starting the login supervisor or changing the user service manager.

On an installed Linux Console desktop, the same supervisor can run a locally
built KMS compositor from a foreground login:

```sh
cargo build --locked -p console-session -p console-compositor-wayland-service \
  --features console-compositor-wayland-service/vulkan
target/debug/session-start --compositor "$PWD/target/debug/console-compositor-service" \
  --native-kms /dev/dri/card0
```

The user service manager must have `console-rust.target` and its desktop units.
The supervisor also accepts `--headless` for a test login without a physical
display.

The executable supplies arguments to the Wayland host library. The host
records drawing commands through the [graphics contract](../console-compositor-graphics/src/lib.rs).
That provider selects the implementation at build time. Without an
accelerated backend it returns no device or queue. The host retains its
software renderer and sole ownership of page flips and Wayland releases.

The Linux desktop manifest and release bundle enable the `vulkan` feature.
It includes KMS and links to the system Vulkan loader.
Both native builds use libseat and need an active local session accessible
through logind or seatd. Pass the primary DRM card for the intended display.
Use `--features kms` for a software-only build.

```sh
session_dir=$(mktemp -d "${XDG_RUNTIME_DIR}/console-compositor.XXXXXX")
cargo run --locked -p console-compositor-wayland-service --features vulkan -- \
  --native-kms /dev/dri/card0 "$session_dir/wayland"
```

The backend lays out the connected displays on that card in a row, with the
built-in panel first when present. Each display uses its own workspace view
and two KMS buffers. The compositor confirms presentation after each submitted
display reports its page flip. `outputs` lists the connector names and geometry.
It opens DRM and evdev devices
through the session broker, closes them on deactivation, and reacquires them
when the session is enabled again. Wayland clients stay connected while the
session is paused. The backend checks connected displays when the kernel
reports a change and when the session resumes. The Linux display backend can
queue a mode-sized linear graphics buffer directly once the producer finishes.
A pending producer returns control immediately so the display thread can handle
other work.

With Vulkan enabled, a single SDR display on the primary card can use
its writable KMS back buffer as the compute shader destination. Each of
the two slots tracks the damage it missed. Compatible client replacements
preserve buffer damage through rotation, reflection, scaling and cropping.
New mappings, changed layouts or skipped revisions can require a full redraw.
The compositor keeps up to two disjoint rectangles, including cursor repairs,
and combines overlapping or excess damage. Both dispatches share one
submission and fence. The shader applies color gains before drawing the
cursor and writes in panel orientation without output readback.

The shader can sample two linear, 8-bit sRGB window buffers directly,
including inverted rows, red-first channels, offsets and padded strides.
Other surfaces supply staged pixels. The window retains its current buffer.
Each outstanding render or scanout keeps a reference through its last read.
The card's queue caches up to eight idle imports totaling at most 128 MiB.
A hit requires the same open DMA buffer identity, byte range and access
mode. Every use checks a fresh synchronization fence. Capture requests
wait for the display queue and materialize pixels on demand.

One worker per supported primary card accepts a single outstanding frame.
It waits for implicit producer fences, imports buffers, submits Vulkan work
and signals a pollable descriptor on completion. The Wayland thread handles
input first. A render-only wake can queue a flip without another scene pass.
Only the active card can present the completed slot while unlocked.
The flip event delivers callbacks and presentation feedback.

A rejected enqueue leaves the slot histories unchanged. If the worker
refuses a job, the compositor invalidates the histories and retries with
staged rendering. The worker allows 50 ms per producer and 100 ms for the
render fence. A failed fence or missing result at the 200 ms deadline
triggers card recovery. Power changes can wait for an outstanding render.

Mirrored, multiple or HDR outputs, additional sampled client buffers and
unsupported imports use the existing staged or software path. Explicit
timeline acquisition and fallback snapshots can still wait synchronously.
An eligible fullscreen linear DMA buffer retains priority for direct scanout.
Version 4 DMA
feedback includes the render node and immutable format table. Version 3
remains available when either is missing. Native DRM timeline support
enables `wp_linux_drm_syncobj_manager_v1`.

See the [native Power Saver workload protocol](../../docs/compositor-native-kms.md)
for measurements and hardware checks.

Run the pixel comparisons, sparse display and worker tests with a hardware
or software Vulkan device. The separate DMA buffer and panel rotation tests
require a hardware driver with DMA buffer export and storage import.

```sh
cargo test --locked -p console-compositor-wayland-desktop -p console-compositor-graphics \
  -p console-operating-system-linux-vulkan --features console-compositor-wayland-desktop/vulkan \
  --lib vulkan_ -- \
  --ignored --skip vulkan_imports --skip benchmark --test-threads=1
```

Regenerate the checked-in compositor shader from the repository root with
`glslangValidator` and check it with `spirv-val`.

```sh
shader=crates/console-operating-system-linux-vulkan/src/composite
glslangValidator -V --target-env vulkan1.1 "$shader.comp" -o "$shader.spv"
spirv-val --target-env vulkan1.1 "$shader.spv"
```

## Scripting

Rust clients can send the same commands the service decodes. For example,
to read available modes from the control socket

```rust
use console_compositor_commands::Command;

let reply = console_compositor::native::send(&socket, Command::OutputConfigurations)?;
```

The service also binds `$session_dir/wayland.control`. Send one JSON object
per Unix datagram and bind a return address to receive the reply. Each request
has a `version` and a typed `request` object. Version 1 exposes the following
operations.

| Action | Arguments and result |
| --- | --- |
| `outputs` | Lists output IDs, names, logical geometry, upright pixel sizes, active hardware modes and refresh rates, scale, rotation, and focus |
| `output_configurations` | Lists outputs with their available display modes |
| `configure_output` | Takes the numeric `output`, its `connector` name, and `settings` with `mode`, `x`, `y`, `scale_percent`, and `transform`. A mode supplies `width`, `height`, and `refresh_millihertz`. |
| `configure_outputs` | Takes a nonempty `outputs` array of `output`, `connector` and `settings` records. Each output may appear once. The compositor checks the final layout and applies all changes together. |
| `focus_output` | Takes the numeric `output` ID and selects it for subsequent commands |
| `shell` | Reads windows, focused window ID, workspaces, display configurations, visible layers, keyboard layouts and registered shortcuts in one reply. The window identifier matches the foreign toplevel handle used for previews. |
| `register_shortcuts` | Takes a list of `shortcuts` with evdev `code`, modifier mask `held` and description `about`. After the acknowledgement, each pressed shortcut sends its zero-based index as a little-endian 32-bit datagram to the registering socket. |
| `set_layouts`, `switch_layout` | Replace the seat's list of XKB layout names or activate a zero-based `index`. |
| `paste_into` | Sends Ctrl+V only if `id` still has keyboard focus and the session is unlocked. |
| `set_color_gains` | Sets RGB output multipliers in units of 1/256, from 0 to 512. The service resets the gains on stop. Captures retain the original colors. |
| `windows` | Lists mapped windows across workspaces with ID, Wayland identifier, title, app ID, workspace, geometry, and floating state |
| `workspaces` | Lists workspaces with their output, focus, fullscreen window, and mapped window count. `active` identifies the focused output's regular workspace and `visible` includes workspaces shown on any output |
| `layers` | Lists visible desktop layer surfaces with their namespace and logical geometry |
| `session_protection` | Reports `unlocked`, `securing` while a lock frame is pending, or `locked` after presentation |
| `switch_workspace` | Takes a `workspace` number or selector. Signed strings such as `"+1"` are relative to the selected numbered workspace. A special selector opens that scratchpad |
| `previous_workspace` | Returns to the previous regular workspace |
| `toggle_special_workspace` | Takes the bare `name` of a scratchpad, such as `"Quick notes"`. Omit `name` for the unnamed scratchpad |
| `move_window_to_workspace` | Takes the same workspace selectors, an optional window `id`, and `visit` set to `stay` or `switch`. The defaults use the focused window and keep the current workspace visible |
| `workspace_to_output` | Takes a `workspace` and an `output` ID. Moving a visible workspace exchanges it with the destination workspace. |
| `place_beside` | Places window `id` next to `anchor` on the requested `side` (`left`, `right`, `up` or `down`). |
| `resize_window` | Takes relative logical pixel changes `x` and `y` for a tiled or floating window. Supply `id` to resize a specific window without changing focus. Omit it to resize the focused window. |
| `resize_aligned` | Resizes the focused tile and adjoining splits on the same line. Set `direction` to `left` (narrower), `right` (wider), `up` (shorter) or `down` (taller). |
| `swap_split`, `move_to_root` | Swap branches of the focused split or promote the focused window to the root split. |
| `disconnect_window` | Disconnects the Wayland client owning `id`, closing all windows on that connection. |
| `focus_window` | Takes a window `id` and visits its workspace if necessary |
| `focus_direction`, `swap_direction` | Take `direction` set to `left`, `right`, `up`, or `down` |
| `toggle_pinned` | Toggle a floating window's pin on a regular workspace. A pin follows its output through workspace switches. Tiling or explicitly moving the window clears it. |
| `preselect` | Set the side of the next split on this workspace. Omit `side` to reset. |
| `toggle_floating`, `toggle_fullscreen`, `close_window` | Take an optional window `id` and default to the focused window |
| `set_floating_geometry` | Takes optional `id` and logical `x`, `y`, `width`, and `height`. It floats the window and fits it within the output |
| `toggle_split`, `set_split_ratio` | Act on the focused tile's parent split. A Dwindle `ratio` of `1.0` gives equal tiles and `1.5` gives the first tile three quarters of the available space |
| `set_window_mode` | Takes a window `id` and `mode` set to `fullscreen` or `tiled`. Exiting fullscreen restores the underlying tile or floating window |
| `set_bindings` | Replaces the bindings with a list of key chords and commands until configuration reload or restart |
| `reload_configuration` | Reads the configured file again and applies display settings, bindings, and scripts |
| `run_script` | Takes the `name` of a configured script and queues it to run |
| `stop` | Ends the compositor and releases its sockets |

Bindings use evdev key names such as `KEY_LEFT` and modifier names `shift`,
`control`, `alt`, and `super`. A binding runs its command on press. The
corresponding release is consumed by the compositor. The binding commands are
`switch_workspace`, `previous_workspace`, `move_window_to_workspace`,
`focus_direction`, `swap_direction`, `toggle_floating`, `toggle_fullscreen`,
`toggle_pinned`, `preselect`, `close_window`, `toggle_special_workspace`, and `run_script`. Window
operations in a binding act on the focused window.

```json
{
  "version": 1,
  "request": {
    "action": "set_bindings",
    "bindings": [
      {
        "key": "KEY_2",
        "modifiers": ["control", "alt"],
        "command": {"action": "switch_workspace", "workspace": 2}
      }
    ]
  }
}
```

```sh
printf '%s' '{"version":1,"request":{"action":"windows"}}' |
  socat -t 1 - "UNIX-SENDTO:$session_dir/wayland.control,bind=$session_dir/query"
```

Scripts run in their own processes. Rust clients can encode requests of their
own typed structs and use `std::os::unix::net::UnixDatagram`. The same protocol
is available to any language with Unix datagram support.

Read from the adjacent `wayland.events` Unix stream to track window, workspace,
layer, output and session protection changes. The server sends a byte with value `1` on
connection and when that state changes. A client can treat any group of these
bytes as one signal to query fresh state.

## Smoke test

The Rust integration tests exercise the Wayland and control sockets on private
headless displays. They check Dwindle reflow, resize and rotation, synchronized
child surfaces, fullscreen, and server shutdown. The nested test runs a Rust
Wayland host to check keyboard forwarding, menu focus, outside-click dismissal,
drag-and-drop between clients, fractional-scale buffers, and scaled pointer
coordinates. The Foot test requires the `foot` executable on `PATH`.

```sh
cargo test --locked -p 'console-compositor-wayland-*' \
  -p console-compositor-configuration -p console-compositor-xwayland
cargo test --locked -p console-compositor-wayland-service --test the_compositor foot_maps_and_unmaps -- --ignored
```

The headless tests verify separate workspaces, window moves, captures, and
live output removal and reconnection. The portable layout tests include
geometry from Hyprland v0.56.2's `dwindleRotateSplit` fixture. Native macOS,
Windows, and Console OS adapters still need implementation.

## XWayland

The Console Rust login starts rootless XWayland automatically. Set
`CONSOLE_XWAYLAND=0` in the login environment for a Wayland-only session.
If XWayland is missing or fails to start, Wayland apps can still run.
The login imports `DISPLAY` and `XAUTHORITY` into the user manager after the
X window manager is ready and clears them at logout.

For a separate test session, put `--xwayland` first on the service command
line. Use a private runtime directory. With a Wayland socket named
`$directory/wayland`, launch an X11 program from another terminal with

```sh
DISPLAY="$(cat "$directory/wayland.xdisplay")" \
  XAUTHORITY="$directory/wayland.xauthority" xmessage "Rootless X11"
```

The service disables TCP listening and creates a per-session authorization
cookie. All X11 applications on that display share one X server and have
the usual X11 ability to observe one another. Only the server's inherited
Wayland connection sees `xwayland_shell_v1`. The compositor pairs each
committed surface with the X window using `WL_SURFACE_SERIAL`. This requires
an XWayland version supporting that protocol. The X11 worker handles
window metadata, configuration, focus, fullscreen, and close events.
The desktop owns placement, workspaces and output scheduling.
Visible managed dialogs and transient windows take focus when mapped,
even if their first frame arrived before the X window was identified.
Override-redirect popups keep the current keyboard focus.

The X11 and Wayland clipboards and drag-and-drop selections are separate.
X11 launch tags, complex transient menus and game-specific pointer grabs
still need work. If the X server exits, restart the session to restore
X11 support. Run the mixed-client test with XWayland and xmessage installed.

```sh
cargo test --locked -p console-compositor-wayland-service --test the_compositor \
  rootless_x11_windows -- --ignored
```

## Desktop shell

Keep the session directory private. Clients with access to this display can
use `zwp_virtual_keyboard_v1` and `zwlr_virtual_pointer_v1` to send input and
`ext_data_control_manager_v1` to observe or replace the clipboard while
unlocked. Clipboard and Task Manager panels are excluded from output
captures. Clipboard history uses the regular selection. Primary selection
is unavailable.

Session restore can associate a launch tag with the first window of a
process through `place_launch`. Launchers which delegate to another process
can still make identical windows ambiguous.

In `compositor.json`, the first matching `window_rules` entry applies on
mapping. Both selectors are exact when supplied. A launch placement applies
after the configured rule. Geometry and pinning imply floating. Reloading
rules leaves existing mapped windows in place.

```json
{
  "version": 1,
  "window_rules": [
    {"app_id": "notes", "apply": {"workspace": 2, "pinned": true}}
  ]
}
```

Panels, launchers, and wallpapers can use `zwlr_layer_shell_v1`. Mapped panels
with a positive exclusive zone reserve space on their anchored edge. Tiled
windows reflow when that space changes. Fullscreen windows use the complete
output, and overlay surfaces remain visible above them.

The compositor exposes `ext_session_lock_v1`, `ext_idle_notifier_v1`, and
`zwp_idle_inhibit_manager_v1`. Start a session-lock client on the compositor's
Wayland display to lock it. In nested mode, the host must support
`wp_presentation` so the compositor can confirm that a blank frame was shown.
If the lock client disconnects while holding the lock, the output stays blank.
With `--lock-recovery /absolute/path/to/lock-screen`, the compositor launches
a replacement on a private connection. Only that connection can take over the
abandoned lock, and the replacement still requires the user's unlock credential.
The opt-in Console KMS login starts the idle daemon when it configures this
recovery program. An idle client can subscribe to notifications that honor
visible inhibitors or track input alone.

The Console idle daemon uses the native protection query when
`CONSOLE_COMPOSITOR_CONTROL` is set. It waits for the `locked` observation
before releasing the lock-before-suspend delay. A lock request by itself leaves
the delay in place.

In a native DRM/KMS session, `console-compositor display-off` disables
physical scanout while preserving the output layout and keeping input active.
`console-compositor display-on` paints the current desktop or lock screen
before it re-enables the outputs. The idle daemon and brightness command use
the same control request when `CONSOLE_COMPOSITOR_CONTROL` is set. Nested,
headless, and framebuffer sessions report that physical display power is
unavailable.

Use `grim` with the compositor's `WAYLAND_DISPLAY` to capture the output or a
region. Captures use shared memory and fail while the session is locked.

Wayland clients can use `wp_presentation` in native Linux sessions where the
display driver reports monotonic page-flip timestamps. Feedback follows the
surface commit and identifies the output that displayed it. Headless sessions
report virtual presentation times for testing.

Desktop clients can list mapped windows through `ext_foreign_toplevel_list_v1`.
The handle's identifier matches the `identifier` field in the `windows`
control response for as long as that window stays mapped. Clients can use the
handle with `ext_foreign_toplevel_image_capture_source_manager_v1` and
`ext_image_copy_capture_v1` to capture the window and its subsurfaces, including
on hidden workspaces. Window capture sessions receive fresh buffer constraints
when the capture size changes and stop when the window unmaps or the session
locks.

### Portal screen sharing

For a session with `xdg-desktop-portal-wlr` and PipeWire already set up,
use [console-portals.conf](portal/console-portals.conf). Portal screenshots
also use `xdg-desktop-portal-gtk` for the access dialog. Copy the file to
`${XDG_CONFIG_HOME:-$HOME/.config}/xdg-desktop-portal/`. In the Console
compositor session, set `XDG_CURRENT_DESKTOP=Console` and set
`WAYLAND_DISPLAY` to the Console socket before starting the portals. In a
dedicated systemd user session, make those variables available to D-Bus
activation.

```sh
export XDG_CURRENT_DESKTOP=Console
export WAYLAND_DISPLAY="$session_dir/wayland"
dbus-update-activation-environment --systemd XDG_CURRENT_DESKTOP WAYLAND_DISPLAY
```

Open an app's screen-sharing dialog and select the `CONSOLE-1` display.
The portal uses the Wayland output image-copy protocol to stream shared-memory
frames through PipeWire.

Stock `xdg-desktop-portal-wlr` 0.8.4 can stall during repeated capture or send
overlapping frame requests. If this occurs, use a backend build with fixes for
both conditions. [Upstream buffer starvation report](https://github.com/emersion/xdg-desktop-portal-wlr/issues/395)

## Compositor proofs and performance

| Check | What it exercises |
| --- | --- |
| `just kani-laws console-compositor-wayland-desktop` | Lock confirmation and ownership. |
| `just kani-laws console-compositor-wayland-seat` | Cancellation of captured touch targets. |
| `just kani-laws console-compositor-layout --harness membership_laws` | Removal clears the removed window’s focus and fullscreen references while preserving references to other windows. The layout tests check tiled and floating moves followed by a switch and reconnect. |
| `just kani-laws console-operating-system-linux --features kms --harness kms::presentation::laws` | Two-controller flip order, duplicate events within a batch, and writable buffer ownership. Each reopened scanout has its own DRM descriptor and presentation state. |
| `just kani-laws console-kernel --harness client_exit_refunds_once` | Client exit refunds exactly once, and a stale reply cannot settle a replacement request. |
| `just kernel-task-scheduling` | Booted ring-3 IPC with client exit while a request is outstanding, an independent worker, late reply rejection after cancellation and exit, and credit conservation. |

### Comparing two Console builds

Run these commands from the repository root on Linux. Pick the workload,
pair count and tolerance before measuring. Leave power and cooling settings
alone, close busy programs and finish other builds first.

```sh
just bench-compositor save before
# Make the change.
just bench-compositor save candidate
just bench-compositor compare before candidate
```

The snapshots contain release executables. The comparison measures both
again in the current session, even if a snapshot is older. Each name is
write-once under `target/compositor-benchmarks`. Use only trusted local
snapshots. The runner verifies checksums, compiler version and release
environment flags. Keep the Cargo configuration and target CPU the same.

The default run pins both sides to the first two available physical cores,
warms up each build, then measures 24 pairs with alternating order.
Use `--cpus 4,6` to choose logical CPUs, `--pairs 48` for more samples,
or `--suite wayland` or `--suite render` to isolate a workload. The
runner checks power and CPU settings exposed by Linux before, during and
after each workload. It aborts on a change. It never sets a power profile.

The current integration client launches both saved servers on private
sockets. It measures 4,096 batches at each size and 1,024 input-to-host-pixel
updates per redraw mode. The p99 is measured within each run.
The render suite measures both rotation directions and stationary focus.
Keep the render test definitions identical across snapshots. Neither suite
measures physical input-to-display latency.

Each run has its own directory with raw logs, settings, per-pair
`samples.csv` and `summary.csv`. The latter reports the two medians and
the median of within-pair percentage changes. Higher rates and lower times
are better. A distribution-free 95% interval for each paired median uses
binomial order statistics. It assumes independent pairs and does not
adjust for multiple metrics. CPU contention and thermal drift can still
affect the results.

With the default `--margin 3`, an interval entirely inside ±3% counts as
stable. It must lie entirely beyond the margin to count as faster or slower.
An overlapping interval is uncertain. Keep the result and investigate
variation before drawing conclusions. The script exits with 0 for stable
or faster results, 1 for a slowdown or execution error and 2 for uncertainty
without a confirmed slowdown.

### Comparing with Hyprland and other compositors

The [transfer comparison on battery power](../../docs/compositor-transfers.md)
measures the cost of 60 Hz updates, sync replies and scaled readback.
The [frame cost comparison](../../docs/compositor-frame-costs.md) covers
handheld rotation, pointer focus, capture, memory, full-frame updates and
workspace switching. It separates changes from the previous Console build
from differences measured against Hyprland.
The [surface and window comparison](../../docs/compositor-shared-work.md)
measures how server CPU time and client latency change with 96 extra
surfaces or 16 tiled windows.
The [Criterion comparison](../../docs/compositor-criterion.md) covers client
round trips, input under load, screen capture and software composition.
The [buffer pacing comparison](../../docs/compositor-buffer-pacing.md)
includes the first Vulkan submission measurements and the
[earlier measurements](../../docs/compositor-optimization.md) include the
original unpaced renderer.

Nested mode draws into the host's shared-memory surface. With the optional
`vulkan` feature, it also accepts linear DMA-BUFs on hardware that supports
import. This allows GPU clients to run while the final nested composition
still uses the CPU. Without a compatible importer, clients need shared-memory
support. The default build keeps Vulkan optional.

Nested windows hold at most one pending buffer for same-size full updates.
A newer full commit replaces that buffer. Drawing, capture and partial
updates resolve pending pixels before using them. Initial mapping and
size changes still read the buffer immediately. A sync reply can arrive
before the buffer release. Wait for release before modifying its storage.

A single opaque sRGB window covering the output can use one kernel copy
from packed XRGB storage to a released XRGB host buffer. This requires
matching dimensions and no cursor, transforms, color adjustments or other
drawing. If the transfer is unavailable, Console can still send normalized
pixels directly to an ARGB host buffer. The next partial update rebuilds
the retained image once. Full-output capture uses the capture-visible
scene. It can normalize XRGB padding in 32 KiB blocks and scale a single
opaque image into packed output in bands of at most 128 KiB.

To check a GPU application on a dedicated nested display, start the server
with `--features vulkan` and use the child socket below. Repeat with
`--present_mode 1` for mailbox. Compare elapsed time to submit the same
number of frames separately from frame delivery to the monitor.

```sh
WAYLAND_DISPLAY="${child_socket:?set the private child socket path}" \
  vkcube --wsi wayland --width 800 --height 480 --present_mode 2 --c 180
```

Build once in release mode. Run one benchmark at a time against fresh, dedicated
sessions with the same backend, output size, scale, refresh, power profile,
and desktop effects. Record versions and backend in each run. Console can
start a private headless display automatically. To compare nested or native
sessions, set `BENCH_WAYLAND_SOCKET` to an absolute socket path for each
compositor in turn. Use a visible output for callback and interactive tests.
Run each mode a few times to see how much the result varies.

```sh
cargo test --release --locked -p console-compositor-wayland-service \
  --test the_compositor --no-run

BENCH_WAYLAND_SOCKET=/absolute/path/to/wayland-socket \
BENCH_WAYLAND_MODE=throughput \
  timeout 180 cargo test --release --locked -p console-compositor-wayland-service \
    --test the_compositor compare_wayland_compositors -- --ignored --nocapture
```

| Mode | Workload and what to compare |
| --- | --- |
| `criterion` | Measure one sync after 0, 1, 16 or 128 commits. Each estimate covers the entire batch. |
| `criterion-surfaces` | Create 96 unmapped surfaces before the active window. Measure one sync after 1, 16 or 128 commits to that window. Compare with `criterion` to isolate the cost of looking past idle objects. |
| `criterion-windows` | Map 16 tiled windows from one client. Measure sync alone, one commit to the newest window, then one commit to each window. Each operation ends with one sync. |
| `criterion-capture` | Time commit through full-region readback for a scaled window, a 64 × 64 update in a full-size buffer and full damage on that same buffer. Match the tiled window size to `BENCH_CAPTURE_SIZE`. |
| `criterion-pointer` | **Dedicated test session only.** Time virtual pointer delivery with 0 or 32 commits queued ahead of motion. The timer starts after queuing the commits. |
| `throughput` | A mapped surface submits batches of 1, 16, and 128 shared-memory commits and waits on `wl_display.sync` once per batch. A final batch size of zero measures sync alone. |
| `capture-throughput` | Submit a commit, then request a shared-memory readback without waiting on a frame callback. Requires wlr screencopy on the server. |
| `paced` | Alternate between two immutable buffers with one outstanding frame callback. Compare commit-to-callback latency and callback intervals. With `BENCH_REFRESH_HZ=144`, also count callback gaps above 1.5 refresh periods. |
| `partial` | Run the paced workload with two full-size buffers differing only in the top-left 64 × 64 pixels. Set `BENCH_CAPTURE_SIZE` to the window size. Compare CPU, callback gaps and p99 intervals. |
| `pointer` | **Dedicated test session only.** Moves a virtual pointer between two positions, first alone and then behind 32 commits on the same connection. Measures request to pointer event at the client. Requires wlr virtual pointer v2. Excludes hardware input and display latency. |
| `capture` | Run the same paced workload with one shared-memory screen capture between frames. Set `BENCH_CAPTURE_SIZE=WIDTHxHEIGHT` to the same logical region on both servers. The default is 800×480. For real screencast load, repeat `paced` while the same portal and PipeWire client captures on each session. |
| `idle` | Three seconds with a connected client and no test window. Compare idle CPU and RAM. |
| `input` | Press Space in the benchmark window to toggle the image. Observe client-received key to frame callback. For physical input-to-light on the Legion Go, run inside the native KMS session and pair a physical key trigger with a photodiode or high-speed camera pointed at the changing image. |

For Criterion, run each server separately. Use a fresh results directory
per server and round so earlier estimates remain available. This example
assumes a private 800 × 480 display with tiling enabled, decorations off
and no other clients creating windows.

```sh
export BENCH_WAYLAND_SOCKET="${child_socket:?set the private child socket path}"
export BENCH_CAPTURE_SIZE=800x480
export CRITERION_HOME="$(mktemp -d "${TMPDIR:-/var/tmp}/comparison.XXXXXXXX")"
for mode in criterion criterion-surfaces criterion-windows criterion-pointer criterion-capture; do
  BENCH_WAYLAND_MODE="$mode" cargo test --release --locked \
    -p console-compositor-wayland-service --test the_compositor \
    compare_wayland_compositors -- --ignored --nocapture || break
done
```

The client uses 30 flat samples per case after a 500 ms warmup, with a
two-second measurement target. Read the mean and its 95% confidence
interval from `$CRITERION_HOME/wayland/<case>/new/estimates.json`. Use the
percentile workloads below to see how individual requests vary.

On Linux, the optional [CPU observer](../../tools/cargo-test-executables/src/bin/compositor-benchmark/cpu.rs) reads the
compositor's process and main thread counters at the start and end of
Criterion sample collection. Use the same exports and a fresh results
directory as above. Run this from the repository root.

```sh
BENCH_WAYLAND_MODE=criterion-surfaces just bench-compositor cpu \
  > "$CRITERION_HOME/surfaces-cpu.csv"
```

The observer uses the server PID printed by the client. If a proxy owns
the socket, set `BENCH_COMPOSITOR_PID` to the server's PID. The CSV divides
the counter deltas by the iteration count in Criterion's `sample.json`.
Treat these as estimates. Process CPU is quantized in clock ticks and
the observer receives the markers after the client writes them. The
pointer workload includes queuing work in the server CPU measurement
even though the client latency timer starts after queuing.

To isolate the CPU cost of drawing one window inside Console, run the
following without a compositor session. This also covers a 1600 × 2560
buffer. It excludes scanout, buffer imports and presentation.

```sh
cargo test --release --locked -p console-compositor-wayland-desktop \
  --lib benchmark_window_composition -- --ignored --nocapture
```

For `throughput`, record commits per second at each batch size,
compositor CPU microseconds per commit (`cpu_us_per_operation`), and p99 batch
acknowledgment latency. The client submits work without waiting for frame
callbacks, so the benchmark can expose differences at commit rates above the
panel's 144 Hz refresh. The compositor can coalesce multiple commits before
painting. Throughput defaults to 512 batches at each size. Set
`BENCH_BATCH_SAMPLES` for shorter smoke runs or longer CPU measurements.

Use the final `batch=0` result to see how much time a round trip takes with
the same client and mapped window but no new surface work. In that row
`syncs/s` and CPU time per operation refer to individual syncs. Compare
its latency with batch 1. Scheduling can differ between workloads, so
subtracting the two medians cannot isolate rendering time.

For rendering, run `capture-throughput` with the same `BENCH_CAPTURE_SIZE` on
both compositors and compare MiB/s, p99 commit-to-readback latency, and CPU time
per capture. These measurements include capture setup, rasterization or
readback, and copying. On the same physical display in a native DRM/KMS
session, compare intervals between page flips and count missed presentations
under a matched workload that continuously updates the display. At 144 Hz,
one refresh period is 6.94 ms.

The scanout rotation benchmark measures the software copy for a 1600 × 2560
panel at 90 and 270 degrees. It uses memory buffers and can run without a
display device. Scanout presentation and application latency are measured
separately.

```sh
cargo test --release --locked -p console-compositor-wayland-desktop \
  --lib benchmark_handheld_scanout_rotation -- --ignored --nocapture
```

In a native Linux session using kernel mode setting, each reused display buffer
catches up on the scene and cursor areas it missed. Output reconfiguration and
screen locking rebuild the whole scene for the next presentation. The window
and cursor benchmarks use memory buffers and can run without a display device.

```sh
cargo test --release --locked -p console-compositor-wayland-desktop --features kms \
  --lib benchmark_retained_cursor_on_rotated_handheld -- --ignored --nocapture
cargo test --release --locked -p console-compositor-wayland-desktop --features kms \
  --lib benchmark_retained_window_on_handheld -- --ignored --nocapture
```

Each automated workload reports compositor process CPU time, CPU use relative
to one logical core, RSS at the start and end, lifetime peak RSS, end-of-run
PSS when readable, thread and descriptor counts, page faults, and main-thread
context switches. CPU time covers the process's threads. RSS includes shared
mappings in full, and PSS charges each process its share of them. These figures
cover the compositor process. For total session footprint, include its shell,
portals, and capture processes. When the driver exposes DRM file-descriptor counters, the report also includes
per-client GPU engine and memory counters at the start and end. Keep their
driver-reported units and compare the same counters on the same device. Use
`BENCH_COMPOSITOR_PID` to override the Wayland socket peer if a launcher
created the listening socket.

Compare physical input-to-light on the same display. Repeat the native input
run while capturing and after unplug/replug or suspend/resume. For recovery,
time the first correct displayed image and first accepted input separately.
When locked, verify the first displayed image is blank or belongs to the lock
client.

The nested input Criterion benchmark times from the client taking a dispatched
key to flushing the Wayland commit for the changed buffer. It uses prebuilt
buffers to isolate that feedback path. The same workload reports p50, p95,
p99, and max over 256 turns, along with the number of commits that exceeded
1 ms. It reports host-to-client key, host-to-frame callback, and time to
capture the correct changed pixel. The test host uses software pacing.

```sh
cargo test --release --locked -p console-compositor-wayland-service \
  --test the_compositor benchmark_nested_input -- --ignored --nocapture
```

`benchmark_stateful_ui_feedback` compares redrawing a whole window with
repainting only the rows affected by a keypress. It reports p50, p95, and p99 for
input dispatch, client painting and commit, and the time from commit to the
correct pixel in the nested host. Use the same release build to compare both
modes.

```sh
cargo test --release --locked -p console-compositor-wayland-service \
  --test the_compositor benchmark_stateful_ui_feedback -- --ignored --nocapture
```

`benchmark_workspace_switch` times a control request to a capture of the
correct workspace. A repeatable headless recovery benchmark removes a virtual display, then
times configuration restore through capture of the correct workspace pixels:

```sh
cargo test --release --locked -p console-compositor-wayland-service \
  --test the_compositor benchmark_output_recovery -- --ignored --nocapture
```
