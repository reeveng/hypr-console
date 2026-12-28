# Console Browser

The Wayland window uses one renderer per tab. Standard Chromium tabs share
a process pool and have separate browser contexts. Each private Chromium
tab owns its host process. Servo and WPE WebKit use dedicated workers.
The window and the workers communicate over local sockets.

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

Chromium copies a read-only preferences file into a writable profile on a
private tmpfs mount. The mount disappears with its sandbox. Opening a private
tab costs an extra Chromium process tree, but closing it releases the profile
even while standard tabs remain open. Selected files and download staging
still use temporary host directories. The renderer sandbox omits the host
user and group databases. These measures do not guarantee anonymity or
prevent a server from recognizing an account.

Private Chromium contexts deny permission grants. In each attached private
page, the browser also limits HTTP and HTTPS script requests to eight distinct
outside origins per top-level document. The page's own origin and repeated
requests to an admitted origin cost no slots. A new top-level navigation
resets the count. The first eight origins are determined by request order,
so pages that rely on many script providers can break. This applies to
requests Chromium reports as scripts on the attached page. It does not
cover all worker or separate frame targets, inline code or other request
types. It cannot measure how much identifying information a script reads.

All three engines use temporary site storage and apply the shared
[tracking host list](../console-browser-renderer/src/tracking.rs) to page
requests. The address bar and ordinary links remove known tracking
parameters and preserve recognized signed URLs.

For ordinary clicks and middle clicks on HTTP and HTTPS links to another
origin, the browser temporarily adds `rel="noreferrer"`. This withholds the
referring page and can break sites that expect a referrer or access to the
opening window. It does not cover form submissions, redirects through the
current origin or navigation initiated directly by scripts.

In standard and private Chromium tabs, the browser asks Chromium to report
four logical processors through `navigator.hardwareConcurrency`. It applies
the same value to newly attached workers and frames that run in separate
processes before resuming them. A site may choose fewer parallel tasks.
This setting leaves the machine's actual processor scheduling unchanged.
Servo and WebKit retain their own processor reporting policies.

On YouTube video destinations the browser replaces `si` and existing
`feature` fields with one `feature=shared` marker. This also applies to
Shorts, direct video embeds, live video links and `youtu.be`. It keeps
playlist and playback parameters. The marker changes the link only.
The browser never presses Share or sends extra engagement requests.

Chromium and WebKit have native third-party cookie controls. The Servo integration restricts
`document.cookie` in cross-origin frames. It does not enforce that limit
on HTTP cookie headers or partition every storage API. Sites can still
identify visitors through accounts, IP addresses and other signals.

## Inspect a running application

On the Linux desktop, select a window in **Task Manager** and choose
**Privacy snapshot**. Use **Refresh snapshot** to take another reading.
The view shows numeric TCP and connected UDP peers and directly opened
video and audio capture devices for the app and accessible descendants.
Shared processes can cover multiple windows or tabs. An open device does
not prove recording. The view does not resolve names or save a history.

This is a point-in-time sample of up to 128 processes and 4,096 file
descriptors. Short connections, other network namespaces, unconnected
UDP traffic, and devices opened through a broker may be invisible.

## Check changes

Run `just browser-privacy-check` on Linux with Chromium, Bubblewrap, user
namespaces, procfs and loopback available. This includes the live tests
that a normal Cargo test run skips. The Chromium test places a synthetic
HTTP-only cookie in one context and verifies the write before checking a
second context and a replacement. It also checks the host profile directory
after shutdown. The process test opens loopback sockets to verify that the
snapshot can see connected peers.

The private page test queries geolocation, camera, microphone and notification
permissions on loopback. It tries nine outside script origins and then a
same-origin script. It compares page results and the server request count with
the [reviewed baseline](../console-browser-renderer-chromium/src/chromium/privacy-baseline.json).
Look for `CONSOLE_PRIVACY_REPORT` in the output for the measured JSON.
The test uses synthetic data and fails on a mismatch. Run `just privacy-check`
to include [disposable app checks](../../docs/architecture/application-permissions.md)
in the same run.

Run `just browser-check`, `just browser-servo-check` and
`just browser-webkit-check` for the VM fixtures. The fixtures use local
hosts so unexpected tracker requests actually reach the test server.
The server sets an HTTP-only cookie on the main page and requires it on
the script request. It rejects a marker on the next fresh page or the
embedded origin. A private Chromium tab opens while the standard tab stays
alive, then the fixture closes the private tab and tests downloads in the
original tab. These checks cover isolation within the tested flows. They
cannot measure how an external service links visitors.
Edit page scripts in [Effect TypeScript](../../tools/browser-scripts/README.md)
and regenerate the Rust constants before building the workers.
