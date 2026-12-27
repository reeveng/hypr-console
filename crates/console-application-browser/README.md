# Console Browser

The Wayland window uses one renderer per tab. Chromium tabs share a process
pool and have separate browser contexts. Servo and WPE WebKit use dedicated
workers. The window and the workers communicate over local sockets.

## Run from the repository root

| Command | What it runs |
| --- | --- |
| `just browser --engine chromium` | Build the window and Chromium worker, using the local Chromium installation. |
| `just browser-servo` | Build the separate Servo crate and the window, then select Servo. |
| `just browser-webkit` | Run the Nix build with WPE WebKit. |
| `nix run .#browser` | Run the flake package with WebKit. Git must track the source files included in a flake build. |
| `nix run --file nix/browser.nix --arg engines '[ "webkit" "servo" "chromium" ]'` | Include any combination of the three workers. |

These commands require a Wayland session and support `--private` and an
optional address. Pass application arguments after `--` with `nix run`.
Use the browser settings to switch among available engines. Without an
explicit choice or a restored session, the window tries Servo, WebKit and
Chromium in that order. An explicit `--engine` choice reports startup
failure so you can tell which engine ran.

## Installing engines

Use **Console Setup** or run `console-setup --browser-engines webkit servo`
on Arch. Select any combination of `webkit`, `servo` and `chromium`. On NixOS,
configure [the desktop engine list](../../docs/host-setup.md#browser-engines).

The Arch window uses the selected workers under
`~/.local/state/console-setup/browser-engines/bin` when present. Otherwise
it checks for workers beside the window executable. A worker built in another
Cargo target directory is separate from that installation. Check for
`console-browser-renderer-chromium`, `console-browser-renderer-servo` and
`console-browser-renderer-webkit` beside the actual window executable.
The WebKit worker also needs WPE WebKit and its helper programs in the
renderer sandbox. The Nix package supplies that runtime.

For development, use `--servo-worker PATH`, `--webkit-worker PATH` or
`--chromium-worker PATH`. The corresponding environment variables are
`CONSOLE_BROWSER_SERVO_WORKER`, `CONSOLE_BROWSER_WEBKIT_WORKER` and
`CONSOLE_BROWSER_CHROMIUM_WORKER`. Relative paths start at the launch
directory. Choose only trusted local worker executables.

## Privacy

Open a private tab with **Ctrl+Shift+P**. New tabs inherit the selected
tab's mode. Private addresses stay out of desktop restore and download
recovery. Files you explicitly save remain on disk. Standard tabs can
restore their addresses, with credentials and recognized sensitive
parameters excluded from the saved session.

All three engines use temporary site storage and apply the shared
[tracking host list](../console-browser-renderer/src/tracking.rs) to page
requests. The address bar and ordinary links remove known tracking
parameters and preserve recognized signed URLs.

On YouTube video destinations the browser replaces `si` and existing
`feature` fields with one `feature=shared` marker. This also applies to
Shorts, direct video embeds, live video links and `youtu.be`. It keeps
playlist and playback parameters. The marker changes the link only.
The browser never presses Share or sends extra engagement requests.

Chromium and WebKit have native third-party cookie controls. The Servo integration restricts
`document.cookie` in cross-origin frames. It does not enforce that limit
on HTTP cookie headers or partition every storage API. Sites can still
identify visitors through accounts, IP addresses and other signals.

## Check changes

Run `just browser-check`, `just browser-servo-check` and
`just browser-webkit-check` for the VM fixtures. The fixtures use local
hosts so unexpected tracker requests actually reach the test server.
Edit page scripts in [Effect TypeScript](../../tools/browser-scripts/README.md)
and regenerate the Rust constants before building the workers.
