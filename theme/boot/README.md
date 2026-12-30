# Console OS boot screens

## Single-ink studies

![Kick, Sepia and Spindle in one ink](cuts/proof.png)

From left to right, [Kick](cuts/kick.svg) is a slanted glyph,
[Sepia](cuts/sepia.svg) is a cuttlefish, and
[Spindle](cuts/spindle.svg) is a coil of overlapping ellipses.
Each SVG uses `currentColor` on a transparent background.

Set `mark` to `kick`, `sepia` or `spindle` to preview a design in the desktop palette.

```sh
mark=sepia
mkdir -p target/boot-screen/cuts
sed 's/fill="currentColor"/fill="#eeeeee"/' "theme/boot/cuts/$mark.svg" |
  rsvg-convert -b '#161616' -w 510 --page-width 1920 --page-height 1200 \
    --left 705 --top 285 -o "target/boot-screen/cuts/$mark.png"
just boot-screen "target/boot-screen/cuts/$mark.png"
```

## Orbital Circuit

![A racing car on a road that wraps around a planet, in grayscale and color](circuit/proof.png)

The [SVG](circuit/orbital.svg) uses four colors. Match the background to
the ink color when rendering. The last command applies the desktop palette.

```sh
mkdir -p target/boot-screen/circuit
rsvg-convert -b '#11111b' -w 640 --page-width 1920 --page-height 1200 \
  --left 640 --top 316 theme/boot/circuit/orbital.svg \
  -o target/boot-screen/circuit/boot.png
just boot-screen target/boot-screen/circuit/boot.png
```

## One Credit

![An arcade token sliding into a slot, in grayscale and color](token/proof.png)

[One Credit](token/one-credit.svg) uses four colors. The dark ink doubles as
the screen background. If you change the ink, match the background color in
the render command. The last step applies the saved desktop palette.

```sh
mkdir -p target/boot-screen/token
rsvg-convert -b '#191821' -w 600 --page-width 1920 --page-height 1200 \
  --left 660 --top 340 theme/boot/token/one-credit.svg \
  -o target/boot-screen/token/boot.png
just boot-screen target/boot-screen/token/boot.png
```

## Standalone emblems

![One ink, grayscale and full color](marks/proof.png)

From left to right, [Waypoint](marks/waypoint.svg), [Oversteer](marks/oversteer.svg),
[Wyrm](marks/wyrm.svg) and [Meteor](marks/meteor.svg). Each drawing uses a
transparent background. Edit the fills in its style block to recolor it, or
remove that block to use the enclosing SVG's `currentColor`.

To try a mark with the saved desktop theme, set `mark` to its lowercase file
name without the extension. The first PNG preserves the original colors.

```sh
mark=waypoint
mkdir -p target/boot-screen/marks
rsvg-convert --width 268 --page-width 1920 --page-height 1200 \
  --left 826 --top 406 -b '#101116' "theme/boot/marks/$mark.svg" \
  -o "target/boot-screen/marks/$mark.png"
just boot-screen "target/boot-screen/marks/$mark.png"
```

## Arcade mascots

![A hare chasing a star, a hare holding a gamepad and a laughing joystick](play/proof.png)

[Bonus](play/bonus.svg) keeps the lightning ears of the original hare.
[Player One](play/player-one.svg) winks over a gamepad.
[High Score](play/high-score.svg) puts a grin on the ball of the joystick.
The SVGs have transparent backgrounds. Edit the colors in the style block
at the top of each file.

Set `mark` to `bonus`, `player-one` or `high-score` below. The first render
preserves the original colors. The last command applies the desktop theme
to the image and prompt graphics.

```sh
mark=player-one
mkdir -p target/boot-screen/play
rsvg-convert -b '#11101c' -w 360 --page-width 1920 --page-height 1200 \
  --left 780 --top 378 "theme/boot/play/$mark.svg" \
  -o "target/boot-screen/play/$mark.png"
just boot-screen "target/boot-screen/play/$mark.png"
```

## Symbols

![Nib, Hare, Moth and Arcade](signal/proof.png)

The split in [Nib](signal/nib.svg) doubles as a power switch. The
[small version](signal/nib-small.svg) opens the interior for icon sizes.
[Hare](signal/hare.svg) turns lightning into ears, [Moth](signal/moth.svg)
has a pulse running through both wings, and [Arcade](signal/arcade.svg)
puts a joystick between two sparks.

The [original Assassin’s Creed designer](https://www.behance.net/gallery/47287397/Assassins-Creed-Creation-Of-The-Original-Logo)
combined two subjects in a single emblem. That approach inspired Nib.
The [early NBC radio emblems](https://www.nbcuniversal.com/article/inside-100-years-nbc-logo)
and [Firefox’s 2017 tail](https://blog.mozilla.org/en/firefox/new-firefox-new-firefox-icon/)
suggested using parts of the silhouette to show motion.

### Earlier sketches

![Four marks in a single color](symbols/proof.png)

From left to right, [Stride](symbols/stride.svg), [Glance](symbols/glance.svg),
[Coil](symbols/coil.svg) and [Shutter](symbols/shutter.svg).

### Render a symbol

Each SVG uses
`currentColor` and has a transparent background. For a boot preview, place
one mark slightly above center, leaving room below for the unlock prompt.

```sh
mark=nib
source=signal
mkdir -p target/boot-screen/symbols
sed 's/fill="currentColor"/fill="#efece2"/' "theme/boot/$source/$mark.svg" |
  rsvg-convert --width 270 --height 270 --page-width 1920 --page-height 1200 \
    --left 825 --top 405 --background-color '#0c0d0f' \
    -o "target/boot-screen/symbols/$mark.png"
just boot-screen "target/boot-screen/symbols/$mark.png"
```

## Home Edition

![Home Edition masthead in dark ink on paper](press/masthead.png)

The [boot artwork](press/home-edition.png) reverses the ink and paper and
leaves the lower center free for Plymouth. In the [SVG](press/home-edition.svg)
the blackletter name, computer and pointing hands are drawn as paths.
Four smaller inscriptions use the installed Nimbus Sans Narrow, C059,
Z003 and Nimbus Roman faces. The volume and issue numbers belong to the
illustration and stay the same across releases.

```sh
rsvg-convert theme/boot/press/home-edition.svg -o theme/boot/press/home-edition.png
just boot-screen theme/boot/press/home-edition.png
```

The Library of Congress page descriptions suggested three choices for this design.

- The [New-Hampshire Gazette, 1758](https://tile.loc.gov/storage-services/service/ndnp/nhd/batch_nhd_bondcliff_ver01/data/sn83025581/00517015052/1758101301/0271.pdf#page=1)
  splits the name around an engraving. A terminal and telegraph lines take that space here.
- The [True American, 1857](https://tile.loc.gov/storage-services/service/ndnp/ohi/batch_ohi_cousteau_ver02/data/sn84028817/00296027352/1857011401/0478.pdf#page=1)
  changes type styles between the name and the motto. Here a line of script sits below the blackletter.
- The [Tacoma Times, 1911](https://tile.loc.gov/storage-services/service/ndnp/wa/batch_wa_elm_ver01/data/sn88085187/00211108320/1911122001/0152.pdf#page=1)
  pairs edition boxes with the title. Here a single edition label fits between the C and l.

## Console Broadsheet

![Console Broadsheet boot artwork](type/broadsheet.png)

Open the [editable specimen](type/specimen.html) in a browser to try the
[TrueType font](type/ConsoleBroadsheet-Regular.ttf) without installing it.
This first cut covers the 95 printable ASCII characters. Use it for display
type and keep a fallback for accented letters and other scripts.

The [SVG font source](type/ConsoleBroadsheet-Regular.svg) contains quadratic
outlines, advance widths and kerning pairs for a font editor. The standalone
[wordmark](type/wordmark.svg) and [boot artwork](type/broadsheet.svg) use
paths and work without the font. Each lower corner spells CONSOLE OS in
seven-bit ASCII, one row per character, most significant bit on the left.

To render a modified boot design in the selected theme, run the following
from the repository root.

```sh
rsvg-convert theme/boot/type/broadsheet.svg -o theme/boot/type/broadsheet.png
just boot-screen theme/boot/type/broadsheet.png
```

## Six more identities

The [Forest comparison](alternatives-forest.jpg) shows the six backgrounds
in reading order. Open the links below for the original colors.

| Design | Main idea |
| --- | --- |
| [Relay](alternatives/relay.png) | An angled wordmark with stepped shadows and a reversed OS badge. |
| [Coupler](alternatives/coupler.png) | Interlocking C and O stripes on a vintage stereo faceplate. |
| [Aperture](alternatives/aperture.png) | Four glass keys surround a square opening echoed in the lowercase letters. |
| [Phosphor](alternatives/phosphor.png) | A glowing amber computer drawn in the style of terminal art. |
| [Edition](alternatives/edition.png) | An engraved masthead above a town at sunrise with a script banner below. |
| [Overdrive](alternatives/overdrive.png) | A chrome C sweeps under the lettering against an arcade sunset. |

Relay's [SVG source](source/relay.svg) contains a separate `wordmark` group.
The [generation prompts](alternative-prompts.md) cover the other five designs.

```sh
rsvg-convert theme/boot/source/relay.svg -o theme/boot/alternatives/relay.png
just boot-screen theme/boot/alternatives/relay.png
```

## Swallow designs

![Four Console OS boot screens with the Plymouth unlock prompt](preview.jpg)

Captured in QEMU at 1280 × 800 using the Forest theme. Clockwise from the
top left are Model 83, Terminal, Portable and Extra.

The same swallow appears in four eras. Each screen keeps the lower center open
for the disk prompt, keyboard layout and status messages. The [one-color
emblem](source/swallow.svg) keeps the forked tail and three wing stripes at
32 pixels. Change its SVG `color` attribute to match the surrounding artwork.

| Design | What to look for |
| --- | --- |
| [Model 83](scenes/model-83.png) | Five stripes turn into a wing. The chunky letters and reversed OS badge are easy to read at arm’s length. |
| [Terminal](scenes/terminal.png) | The bird is typeset from punctuation. A diagonal band of light catches its wing. |
| [Extra](scenes/extra.png) | A swallow delivers the morning paper beneath a blackletter masthead and condensed wood type. |
| [Portable](scenes/portable.png) | Folded glass, a wide monoline wordmark and small symbols for the handheld’s apps. The symbols are decorative. |

## Preview your colors

From the repository root, run one of these commands. The first uses Model 83.

```sh
just boot-screen
just boot-screen theme/boot/scenes/terminal.png
just boot-screen theme/boot/scenes/extra.png
just boot-screen theme/boot/scenes/portable.png
```

Open `target/boot-screen/console-os/background.png` to see the last render.
The recipe reads the saved Console theme through `wallpaper-render`, then
uses FFmpeg to color the image and the prompt graphics from the installed
Plymouth spinner theme. No boot files change during
rendering. The two rows below show Forest and Blossom.

![Model 83 and Terminal rendered in Forest and Blossom](palettes.jpg)

You can also pass a path to your own opaque image. Start with a 16∶10 canvas,
keep the name above the bottom third and use dark tones behind the prompt.
The artwork is static, so startup never waits for a reveal. To edit the
character drawing, change [terminal.svg](source/terminal.svg) and export it
with DejaVu Sans Mono Bold available.

```sh
rsvg-convert theme/boot/source/terminal.svg -o theme/boot/scenes/terminal.png
```

The other three designs are raster illustrations. Earlier [full-screen
studies](studies/) and [compact marks](compact/) are kept separately.

## Install on the Linux host

This part applies to a host already using Plymouth, the mkinitcpio
`plymouth` hook, `splash` and Limine’s `limine-mkinitcpio`. The firmware logo,
Limine menu and native ConsoleOS launcher have their own artwork.
Run `plymouth-set-default-theme` and record the current theme for rollback.
After a successful render, run the following from the repository root.

```sh
dest=/usr/share/plymouth/themes/console-os
sudo install -d -m 755 "$dest" &&
sudo install -m 644 target/boot-screen/console-os/console-os.plymouth \
  target/boot-screen/console-os/*.png "$dest/" &&
sudo plymouth-set-default-theme console-os &&
sudo limine-mkinitcpio
```

Check the rebuild succeeded before restarting. The boot image contains one
system-wide snapshot of the colors. After changing themes, render and install
again to update it. To revert, select the previously recorded Plymouth theme
and run `sudo limine-mkinitcpio` again.

## Design references

- [Microsoft’s history of the Windows logo](https://blogs.windows.com/windowsexperience/2012/02/17/redesigning-the-windows-logo/) and
  [Canonical’s evolution of Ubuntu’s Circle of Friends](https://canonical.com/blog/a-new-look-for-the-circle-of-friends)
  show how a recognizable silhouette can survive very different treatments.
  The forked tail and rising wing serve that purpose here.
- The [1982 Atari 400 brochure](https://www.computerhistory.org/brochures/doc-437295711d411/),
  [IBM’s 1981 rebus](https://www.ibm.com/design/language/ibm-logos/rebus/) and
  [Susan Kare’s Macintosh work](https://www.smithsonianmag.com/innovation/how-susan-kare-designed-user-friendly-icons-for-first-macintosh-180973286/)
  inspired the technical diagrams, pictorial humor and block lettering in Model 83.
- [The San Francisco Call in 1900](https://www.loc.gov/standards/mets/test/ndnp/examples/sample5/1900010101-PDF.pdf#page=1)
  and [The Sun in 1912](https://tile.loc.gov/storage-services/service/ndnp/nn/batch_nn_ehrlich_ver02/data/sn83030272/0020653719A/1912111401/1099.pdf#page=1)
  put illustrations and several scales of type on the same page. Extra uses
  a different face for each of the name, edition and volume.
- [Sony’s PSP-1000 manual cover](https://www.playstation.com/content/dam/global_pdc/en/corporate/support/manuals/psp-docs/JA_PSP-1000_WEB.pdf#page=1)
  pairs a very wide logo with small pictograms. Portable carries that rhythm
  through the curves of the lettering and the symbols beneath it.
- The [Xbox CLI splash](https://github.com/xbox/cli/blob/main/docs/media/xbox-splash.png)
  uses character density for shading. Its [light sweep](https://github.com/xbox/cli/blob/main/src/XboxDevCLI/Presentation/LogoAnimation.cs)
  inspired the fixed highlight in Terminal.
