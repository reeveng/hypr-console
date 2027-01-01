# Compositor hardware preferences

The native compositor reads `compositor.json` in the user's Console
configuration directory. The Display tab shows saved preferences separately
from the controls for the live layout. A saved request can refer to an
unplugged display. The connected hardware determines which requests can take
effect.

Use `console-display hardware` to print the portable hardware document.
Passing a JSON document to the same command replaces all saved hardware
preferences, including removal of omitted fields. To change only one setting,
use a command such as the following.

```sh
console-display adaptive-sync eDP-1 on
console-display hdr card2:DP-1 hdr10
console-display mirror card2:DP-1 eDP-1
console-display extend card2:DP-1
console-display touch 'Built-in Touchscreen' eDP-1
console-display disable-touch 'Controller Touchpad'
console-display automatic-touch 'Controller Touchpad'
console-display add-card 2
console-display remove-card 2
```

Check the DRM card number on the destination machine. A touchscreen name
must match the input device name exactly. Automatic routing removes the
override so the compositor uses its first connected output.

Virtual outputs require a compositor started with `--headless`. Only the
explicit `headless` command accepts a replacement with nonempty virtual
outputs. It replaces the other hardware preferences too. Native and nested
sessions ignore saved virtual outputs in the shared user file while loading
the other preferences. An explicit `--config` with virtual outputs still
requires `--headless`.

```sh
console-display headless '{"version":1,"virtual_outputs":[{"width":1280,"height":720}]}'
```

## Backup and restore

Use `console_compositor::hardware::Hardware::extract` on the local file and
encode it with `HARDWARE` from the same module. Decode the backup with
`HARDWARE` and call `merge_into` on the result with the destination file.
For a missing file use `{"version":1}`. Reject an unreadable or invalid
destination. Check that the destination supports headless displays before
restoring virtual outputs.

The schema accepts only version, default scale, per-output preferences,
touchscreen routes, additional cards and virtual outputs. Local bindings,
scripts, hooks and window rules stay on their original device. A normal
configuration reload can run the destination's existing reload hooks.
