# Keyboard configuration

Use `console-input-configuration` to resolve actions for each application.
The [OS keyboard contract](../console-operating-system-keyboard/src/lib.rs)
provides layout selection and physical shortcut lookup without an allocator.

## Shortcuts

With the `bindings` feature, load `bindings::for_home` once when a surface opens.
Run `bindings::shortcuts` with that result or any other `KeyConfiguration` provider.
Each surface chooses what a shared action means. For example, the desktop focuses
a window and the lock screen selects another sign-in method.

```rust
use console_operating_system_atomic_writes::Effect;
use console_input_configuration::bindings::{self, FOCUS_LEFT, FOCUS_RIGHT, Tasks};

#[derive(Clone, Copy)]
enum Tab { Previous, Next }

let mut settings = Tasks::default();
let Ok(tabs) = bindings::shortcuts([
    (FOCUS_LEFT, Tab::Previous),
    (FOCUS_RIGHT, Tab::Next),
]).run(&mut settings);
```

Pass the physical key code, depressed modifiers and current focus to
`tabs.action`. In `Focus::Text`, ordinary and Shift-only presses stay with the
text input. Use the seat's translated text for typing. Changing the layout
keeps shortcuts in their physical positions.

Missing jobs in `buttons.toml` use the desktop defaults. An explicitly empty
job disables its shortcuts. For example, this replaces both defaults for
moving left and disables moving right.

```toml
[jobs]
focus-left = "keyboard: super + q"
focus-right = ""
```

ConsoleOS supplies a table of USB usages and actions to the portable `lookup`
effect. The launcher handles its letter shortcuts after the workspace has
had a chance to edit text.

## Keyboard layout

Run `layout::configured()` with a `KeyboardLayout` provider at seat startup.
If the provider has no selection, its layout type supplies the default.

On Linux, enable the `keyboard` feature of `console-operating-system`.
This does not require the `raw-input` feature.

```rust
use console_operating_system::{Effect, keyboard::{Keyboard, layout}};

let Ok(initial) = layout::configured().run(&mut Keyboard::default());
```

The Linux provider reads the saved physical layout, then `keyboard-layout`
from [Console defaults](../console-device-preferences/README.md), then
`XKB_DEFAULT_LAYOUT`, then US. `XKB_DEFAULT_VARIANT` follows the system layout. Subsequent keymap
changes come from the live seat.

`console_operating_system_consoleos::keyboard::Keyboard` supplies a USB map.
The built-in mapping uses US letters, digits and space. A supplied mapping owns the complete
translation, including which usages produce no character.

## Per-application shortcuts

A panel loads its bindings when the surface opens. In
`~/.config/console/buttons.toml`, use a quoted job name with the application
ID to override the shared setting in just that application.

```toml
[jobs]
panel-next-tab = "keyboard: ctrl + pagedown"
"app.console-habits.panel-next-tab" = "keyboard: alt + right"
"app.console-habits.activity-timeline" = "keyboard: ctrl + t"
"app.console-habits.activity-close" = ""
```

With those settings, Activity opens the timeline with Ctrl+T and switches
to the next tab with Alt+Right. Its Q shortcut is disabled. Other configured
panels use Ctrl+PageDown. Reopen an application to load a settings change.

For a new app, call `application::Registry::open` with its window app ID. Supply
the registry to `application::register` with a job, a human-readable description
and a typed action for each command. Collect competing bindings in one call.
An app-specific override wins over a shared override, followed by the declared
defaults. The first declared action wins a tie. Use the returned `Shortcuts`
for dispatch. The registry can collect more groups before `publish` writes a
snapshot. `console_panel_user_interface::keys::with_registry` handles opening
and publishing around the supplied effect.

The Buttons panel reads the focused application's session file from
`shortcuts/<app-id>.tsv` in the Console runtime directory. The file contains
only shortcut labels and descriptions. The existing guide accepts at most
64 rows and 8192 bytes and displays them as read-only reference rows. The
desktop controller continues to own global keyboard grabs.
