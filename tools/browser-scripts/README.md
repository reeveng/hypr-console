# Browser scripts

Edit the TypeScript under `src/`. With Node's native TypeScript support,
`tsc` and `esbuild` on PATH, run `npm ci` in this directory to install
the locked dependencies. Run `npm run build` after edits and `npm run check`
to verify the checked-in output.

The build emits Rust constants under `generated/console-browser-scripts/`.
Cargo embeds those constants so building the native applications requires
no Node installation. The extension packers give the compiled scripts their
browser-facing filenames.

LibreWolf reads literal preference calls from its profile. The installer
copies `files/home/@user@/.librewolf/console/user.ts` to `user.js` in
that profile. Keep the source to literal calls and comments so the browser
can read it directly. The build checks that format.

The [drawing editor](../../crates/console-core-excalidraw/README.md#browser-host)
builds its browser modules beside its WebAssembly files.
