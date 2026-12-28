# Excalidraw editor

Rust hosts use `Editor::open` or `Editor::default`, send requests in integer scene
coordinates and paint the returned paths in order. A save effect means redraw
and persist `scene()`. A repaint alone never changes the saved document.

The optional bridge exposes the same editor to other languages.

```sh
cargo rustc -p console-core-excalidraw --lib --features bridge --crate-type cdylib --target wasm32-unknown-unknown
```

For native callers use the host target or an Android target with its NDK linker
and include `excalidraw.h`. Send one JSON command per call on the same thread.
Use `"new"` or `{"open":"<scene JSON>"}`, then `{"edit":<request>}`, then `"close"`.
A failed command returns an `error` string. Keep the scene as a string to avoid
rounding unfamiliar numeric fields.

In browsers pass the Wasm bytes and an optional scene string to `editor.mjs`.

```ts
const editor = await createEditor(wasmBytes, scene)
paint(editor.initial.paths)
editor.edit({ choose: "arrow" })
editor.edit({ down: { x: 10, y: 30 } })
paint(editor.edit({ move: { x: 80, y: 45 } }).paths)
const result = editor.edit("up")
if (result.effect === "save") save(result.scene)
editor.close()
```

Use `pen`, `rectangle`, `diamond`, `ellipse`, `line`, `arrow`, `frame`, `text`,
`move`, `resize` or `erase`. After pressing with the text tool, send `{"type":"A"}` for
each character, `"backspace"` to remove one and `"finish"` to commit. A style
request such as `{"style":{"stroke":0,"fill":null,"width":2}}` sets RGB colors
and width for the next drawing. An optional `pattern` is `solid`, `dashed` or `dotted`.
Rust renderers can use `path.segments()` and `path.markers()` for visible strokes
and filled arrowheads. Use `"cancel"` when pointer capture is lost.
Resize scales the group from the corner opposite the press. Undo and redo apply to the current session.

Notes opens a fenced `excalidraw` block with Draw or F6. Enter commits a label.
Use Move to click an object or drag around several. Ctrl+A selects all editable
objects. The selection toolbar and Ctrl+G, Ctrl+Shift+G, Ctrl+D and Delete group,
ungroup, duplicate and delete them. The header changes ink, fill, weight and line pattern.
For selected arrows, Start tip and End tip cycle the markers.
Arrow keys nudge a selection (Shift for ten units) or pan the canvas when
nothing is selected. Escape clears a selection. Plus and minus zoom.

The bridge returns selection bounds in scene coordinates. Use
`{"selection":"all"}`, `{"selection":{"nudge":{"x":1,"y":0}}}` or send
`group`, `ungroup`, `duplicate`, `delete` or `clear` as the selection command.
Set an arrow marker with `{"selection":{"end_arrowhead":"diamond_outline"}}`
or remove it with `{"selection":{"start_arrowhead":null}}`.
Changing selection alone never creates a save or undo step.

Native painting approximates outlines and fonts. Moving groups keeps labels and arrows
attached. Locked objects stay fixed. The omitted count reports hidden objects retained on save.

## Mermaid

Place the caret inside a Mermaid block in Notes and use Draw or F6. Keep or
Enter inserts the drawing beside the source. Editing also keeps the drawing.
Escape before the first change leaves the note alone. S selects Resize.

With the `mermaid` feature, `mermaid::convert(source)` and the bridge command
`{"diagram":"flowchart LR\nDoor --> Hall"}` return a scene without replacing
the open editor. Supported flowcharts and sequences become editable objects.
Other layouts use an embedded SVG with the Mermaid source attached.

## Browser host

Install the browser dependency with `pnpm install --frozen-lockfile` in this crate.
From the Legion workspace run `sh crates/console-core-excalidraw/build-web.sh`
with the WebAssembly toolchain, TypeScript 5.8+ and esbuild on PATH.
Pass `dev` for the debug build used by the tests. The build checks the TypeScript
and writes three browser modules to `target/wasm32-unknown-unknown/<profile>/`.
To rebuild just the modules, pass that directory to `build-modules.sh`.
Serve the generated `.mjs` files alongside `console_core_excalidraw.wasm` and
`console_core_excalidraw_mermaid.wasm`. Conversion loads the latter on demand.
A host serving only the small editor can use the basic flowchart and sequence
parser by returning HTTP 404 for the optional converter.
Point the host at `island.mjs` or import its `mount`, `read` and `fromDiagram`
functions. A host may pass Wasm bytes as `mount`’s `wasm` option. The module
uses Rust gestures for drawing and keeps the browser’s selection, collaboration,
canvas rendering and embedded PNG handling local to each mount.

The editor reads the Console CSS properties `--panel`, `--text`, `--edge`,
`--pink`, `--night` and `--coral` from its host. It falls back to browser
system colors when these are absent. Call `rethemed` after a palette change
to repaint the interaction overlay. Exported drawings keep their own colors.

With a Node version that supports TypeScript, run `node tests/scene.test.ts`
to check shared edits. For the browser comparison, call `compare(page, assets, wasm)` from `tests/orbit.ts` with
a fresh Playwright page, Orbit’s built drawing asset directory and the Wasm
file path. It intercepts browser requests locally.

With Orbit’s local end-to-end servers running on ports 4110 and 4111, run
`node tests/orbit-live.ts` from this crate. It runs the drawing and sketch
specs with just the test browsers pointing at Legion. Optional arguments
specify the Orbit checkout and Wasm file. Set `ORBIT_DRAWING_PEER=orbit` to
run the two shared drawing tests with the collaborator using Orbit’s editor.

These checks cover the Orbit workflows and file exchange. The browser
renderer, advanced arrow routing, Mermaid grammar, input methods and
accessibility still differ from the full editor.
