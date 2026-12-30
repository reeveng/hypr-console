# Console OS boot screen

![Pocket, Gazette and Night Edition on the boot background](preview.png)

The three transparent PNGs fit the same 480 × 168 space above the unlock prompt.
Pocket uses a handheld-style monogram. Gazette pairs a newspaper masthead with a
rising sun. Night Edition uses a striped crescent and italic type.

## Choose a logo

This is an opt-in Plymouth theme for a Linux installation that already uses
Plymouth, the mkinitcpio `plymouth` hook, `splash` and Limine's `limine-mkinitcpio`.
The desktop manifest leaves the host's boot configuration alone. The theme
doesn't change the firmware logo, Limine menu, or native ConsoleOS launcher.

Run `plymouth-set-default-theme` and note the current theme for rollback.
From this directory, set `logo` to `pocket.png`, `gazette.png`, `night-edition.png`
or your own transparent PNG. The following commands install the selected
image and the standard Plymouth prompt graphics, then rebuild the boot images.

```bash
logo=pocket.png
themes=/usr/share/plymouth/themes
dest="$themes/console-os-compact"
sudo install -d -m 755 "$dest" &&
sudo install -m 644 console-os.plymouth "$dest/console-os-compact.plymouth" &&
sudo install -m 644 \
  "$themes"/spinner/{bullet,capslock,entry,keyboard,keymap-render,lock}.png "$dest/" &&
sudo install -m 644 -- "$logo" "$dest/watermark.png" &&
sudo plymouth-set-default-theme console-os-compact &&
sudo limine-mkinitcpio
```

Check that the rebuild succeeded before rebooting. To switch back, substitute
your previous theme name for `bgrt` and rebuild again.

```bash
sudo plymouth-set-default-theme bgrt && sudo limine-mkinitcpio
```

## Edit the design

The editable files are in [source](source/). Pocket uses paths. Gazette uses
Nimbus Roman Bold and Night Edition uses URW Bookman Demi Italic. The supplied
PNGs need no fonts at boot. To export an edited SVG with librsvg, run
`rsvg-convert source/pocket.svg -o pocket.png` with the matching filenames.

The background is Blossom's night color. Change both background colors in
[console-os.plymouth](console-os.plymouth) for a different solid color.
Keep the lower part of the screen clear for prompts. Repeat the installation
after editing so Plymouth sees the changes during early boot.
