# Desktop application interfaces

## Open a window from another app

Use [Link](../../crates/console-program-contract/src/applications/links.rs) for
public navigation. The receiver defines the route and owns its UI, data and
permission checks. Only follow a link on an explicit user action. Keep private
data, credentials, paths and commands out of links.

```rust
use console_program_contract::applications::links::{InvalidLink, Link};

fn sound_settings() -> Result<Link, InvalidLink> {
    Link::parse("console://settings/sound")
}
```

Links have a lower-case application name of up to 63 bytes and a route of
up to 192 bytes. Separate route segments with a slash. Each component starts
with a letter or digit and may also contain hyphens and underscores. A valid
spelling still requires a registered destination.

| Link | Linux destination |
| --- | --- |
| `console://settings/sound` | Settings, Sound tab |
| `console://settings/wi-fi` | Settings, Wi-Fi tab |
| `console://notes/open` | Notes window |
| `console://files/open` | Files window |
| `console://books/open` | Books window |
| `console://downloads/open` | Downloads window |
| `console://music/library` | Music library window |
| `console://calendar/open` | Calendar panel |
| `console://music/open` | Music panel |
| `console://notifications/open` | Notification inbox |

On Linux, [window and panel destinations](../../crates/console-panel-user-interface/src/links.rs)
provide a typed constructor and resolve incoming links. A button can open
the Music library directly.

```rust
use console_panel_user_interface::links::{self, Destination, InvalidLink};

fn show_library() -> Result<(), InvalidLink> {
    let link = Destination::MusicLibrary.link()?;
    links::open(&link)
}
```

Success means the launcher received the request. Use `links::command(&link)?`
when an existing program runner owns dispatch. Settings routes use the stable
tab word. Only the adapter needs the localized title for the existing Settings
interface. Regular windows use the existing focus-or-launch behavior. The
status bar keeps its resident handoff and fallback. Register new public
destinations in the adapter and keep the screen implementation in the receiving
app.

On [native ConsoleOS](../../crates/console-operating-system-consoleos-programs/src/links.rs),
bootstrap calls `session.register_link(generation, program, link, window)`
after admission. An app name has one owner per generation. Register each
public route with `Window::Reuse` or `Window::New`. The desktop calls
`session.open_link(source_context, link)` with the authenticated source.
For `Delivery::Running`, focus the returned context and deliver its link.
For `Delivery::Started`, start the supplied launch and deliver the link to
that context. The app resolves the route against its own current state.
No source grants travel with it. Unregistered routes and stopped or stale
sources fail before launch.

This is internal navigation. It does not register a system-wide browser URL
handler. [Tauri's Rust deep-link API](https://docs.rs/tauri-plugin-deep-link/latest/tauri_plugin_deep_link/struct.DeepLink.html)
also handles startup and delivery to a running application.

## Pick files

The browser, Linux panels and native framebuffer share
[Picker](../../crates/console-panel-user-interface/src/file_picker.rs).
Construct a `Request` with `Mode::Open`, `Mode::Multiple` or `Mode::Save` and
a list of extensions without leading dots. An empty list accepts all types.

* Linux uses `linux::browse(request, folder).run(files)` and returns paths.
  The optional Linux view draws shapes and maps hits to visible rows. The
  browser supplies its own header, upload ticket, single-file policy and
  upload staging.
* Native uses `native(request, opened).run(provider)` on an authorized
  directory and returns file identities. Use `paint` on a drawing surface.
* Supply a permitted parent with `with_parent`. Pass input to `move_focus`
  and `apply`. A `Browse` choice requires another authorized listing. Keep
  the old view if that fails. An explicit `Confirm` follows a replacement
  prompt. Cancellation and completed choices close the picker.
* Resolve each choice again at use time. Recheck access and identity, avoid
  following links, create exclusively and check the revision for replacement.
  The picker cannot grant access or write a file.

The picker inspects up to 4,096 entries and accepts up to 32 filters and
64 selected files. Linux open requests show the first bounded listing.
Save requests fail if the listing exceeds capacity. The
[ashpd file chooser](https://docs.rs/ashpd/latest/ashpd/desktop/file_chooser/)
informed the request and result design.

## Process call audio

Both real-time communication adapters expose the same [voice
processor](../../crates/console-network-real-time-communication/src/voice.rs).
Create one `Voice` per call. Enable echo cancellation, noise suppression
and automatic gain control independently through `Processing`. They default
to off. Use `Voice::with_delay` for a measured delay up to 24,000 samples,
or `Voice::new` with an already aligned reference.

Process 20 ms blocks of 960 mono samples at 48 kHz. Pass mutable i16 capture
and the actual f32 playback reference to `process`. Use `None` for silence.
On Linux, `Output::play_referenced` returns the accepted block.
`Microphone::processed_samples` leaves the processor untouched on a pending
read. Keep the matching reference until the frame arrives. Reset on mute,
route changes and call boundaries. Device timing and acoustic tuning remain
with the host. The Rust [WebRTC configuration](https://docs.rs/webrtc-audio-processing-config/latest/webrtc_audio_processing_config/enum.EchoCanceller.html)
was a reference for the controls.

For independent playback and capture clocks, wrap the processor in
`Duplex`. Pass each playback result to `played`, including `None` on a
dropped block. Call `captured` only for complete frames. The optional noise
gate and the last three playback intervals reset together on `reset`.

## Share a screen

On [Linux](../../crates/console-operating-system-linux-real-time-communication/src/screen.rs),
`ChooseScreen.run(&mut Linux)` requests a new portal choice each time.
It needs the optional GPU Screen Recorder and FFmpeg. Dropping the capture
stops both processes. There is no fallback to unattended desktop capture.

On [native ConsoleOS](../../crates/console-operating-system-consoleos-real-time-communication/src/screen.rs),
the trusted desktop supplies `Selection::Approved(grant)` or
`Selection::Cancelled`. The same request consumes that decision once.
Pass the display owner's current surface and a pixel buffer to `next_frame`.
It checks the grant on every frame and excludes row padding.

Both adapters expose [RTP packets](../../crates/console-network-real-time-communication/src/rtp.rs)
and [frame assembly](../../crates/console-network-real-time-communication/src/screen/fragments.rs).
Use one `Fragments` per negotiated video track and request a key frame on
`Resulting::Lost`. Joining a VP8 or VP9 frame partway through reports loss
once and discards the rest of that timestamp. The native caller supplies
its own video codec.

## Show collaborators

Pass a complete authorized snapshot to [TextArea::set_collaborators](../../crates/console-input-text/src/collaboration.rs).
Each label, hue, anchor and head belongs to one peer. Positions count
graphemes in the current document. Invalid snapshots leave the old one
intact. Pass an empty slice to clear presence. The app owns synchronization
and membership. The limit is 32 peers and 96 bytes per label.

For UTF-16 peers, use [utf16](../../crates/console-core-text-boundaries/src/utf16.rs)
through `console_input_text`, the panel field or the native collaboration
module. Translate both ends against the same snapshot. `offset` clamps a
local caret to the end. `position` rejects out-of-range offsets and offsets
inside a grapheme, including a joined emoji or a CRLF pair.

The Linux text-area renderer draws the marks. On [native
surfaces](../../crates/console-operating-system-consoleos-display/src/collaboration.rs),
paint the collaboration view before glyphs with ten pixels above each row.
When labels cannot fit, carets remain visible. See also
[Zed's remote selection rendering](https://github.com/zed-industries/zed/blob/main/crates/editor/src/element.rs#L992-L1024).

## Activate a notification after closing the app

Keep action lookups in app storage and check the active account on delivery.

* On [Linux](../../crates/console-notifications-client/src/activation.rs),
  register an activatable session bus service and a `notification` action
  accepting a uint64. A running app opens `Listener` once and uses
  `Listener::post(id, content, replace).run(&mut listener)` to send on the
  connection that owns the name. Use zero for a new notification or the
  previous notification number for a replacement. Poll on socket readiness
  and whenever `listener.deferred()` returns `Ok(Deferred::Ready)` before
  sleeping, including after a failed post. A click can arrive while waiting
  for a reply. Apps managing their own bus connection can use
  `Action::new(app_id, id)?.post(content, replace)` on that connection.
  The service verifies the sender and
  uses [D-Bus application activation](https://specifications.freedesktop.org/desktop-entry/latest/dbus.html)
  with the opaque ID. An app without a registered service cannot cold-start.
  A short-lived sender can use `post_once` while the name is free. The
  receiving app calls `Listener::poll().run(&mut listener)` to get the ID.
  Other application actions can use the [D-Bus listener](../../crates/console-bus-freedesktop/src/activation.rs)
  with their own parameter decoder. A retained entry keeps one click in
  memory after the banner times out. Opening, withdrawal, clearing, eviction
  or a service restart removes the action. The inbox file never stores it.
* On [native ConsoleOS](../../crates/console-operating-system-consoleos-programs/src/notifications.rs),
  run `session.post_notification(context, slot, id, content)` against a
  notification output. Keep the ticket with the displayed notice. A rejected
  replacement leaves the previous ticket usable. For a desktop managing
  its own queue, `arm_notification` registers the ticket directly.
  Withdraw it on dismissal or expiry. `activate_notification(ticket)` consumes
  it once and returns a running context or a fresh launch with the action ID.
  Replacing a slot, switching generations or rebooting invalidates old tickets.
