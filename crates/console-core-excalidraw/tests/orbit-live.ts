// Run Orbit's own drawing specs against the local adapter. Only the test
// browsers resolve modules differently. The app and its CSP stay unchanged.
import { spawnSync } from "node:child_process";
import {
  accessSync,
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const editor = resolve(import.meta.dirname, "..");
const orbit = resolve(process.argv[2] ?? join(editor, "../../../orbit-os"));
const wasm = resolve(
  process.argv[3] ??
    join(editor, "../../target/wasm32-unknown-unknown/debug/console_core_excalidraw.wasm"),
);
const mixed = process.env.ORBIT_DRAWING_PEER === "orbit";
const original = join(orbit, "e2e");
const suite = mkdtempSync(join(tmpdir(), "legion-drawing-"));

try {
  accessSync(wasm);
  const tests = join(suite, "e2e/tests");
  mkdirSync(tests, { recursive: true });
  for (const name of ["apps", "node_modules", "e2e/node_modules"])
    symlinkSync(join(orbit, name), join(suite, name), "dir");
  for (const name of ["package.json", "e2e/package.json", "e2e/tsconfig.json"])
    copyFileSync(join(orbit, name), join(suite, name));
  for (const directory of ["e2e", "e2e/tests"]) {
    for (const entry of readdirSync(join(orbit, directory))) {
      if (entry.endsWith(".ts"))
        copyFileSync(join(orbit, directory, entry), join(suite, directory, entry));
    }
  }
  // The sign-in fixture sees both the first context and every collaborator.
  const fixture = join(tests, "space.ts");
  const source = readFileSync(fixture, "utf8");
  const signature = "  await join({ email: person.email, request: context.request });";
  if (!source.includes(signature)) throw new Error("Orbit's sign-in fixture changed");
  const routing = `
    await context.route("http://localhost:4110/assets/drawing/**",route=>{
      const name=new URL(route.request().url()).pathname.split("/").pop()
      if(process.env.ORBIT_DRAWING_PEER==="orbit" && person.email === where.staff?.email) {
        if(name==="drawing-island.js")record(${JSON.stringify(join(suite, "peer"))},"orbit")
        return route.continue()
      }
      const module=name==="drawing-island.js"?"island.mjs":name
      if(module==="console_core_excalidraw_mermaid.wasm")return route.fulfill({path:${JSON.stringify(join(dirname(wasm), "console_core_excalidraw_mermaid.wasm"))},contentType:"application/wasm"})
      if(module==="console_core_excalidraw.wasm"){
        record(${JSON.stringify(join(suite, "mounted"))}, "wasm")
        return route.fulfill({path:${JSON.stringify(wasm)},contentType:"application/wasm"})
      }
      if(!/^[a-z-]+[.]mjs$/.test(module))return route.continue()
      return route.fulfill({path:${JSON.stringify(dirname(wasm))}+"/"+module,contentType:"text/javascript"})
    })
  `;
  writeFileSync(
    fixture,
    'import {writeFileSync as record} from "node:fs";\n' +
      source.replace(signature, routing + signature),
  );
  const run = spawnSync(
    join(original, "node_modules/.bin/playwright"),
    [
      "test",
      "tests/documentation.spec.ts",
      "tests/todos.spec.ts",
      "--grep",
      mixed
        ? "two people draw|picture put into a drawing"
        : "sketch|drawing|two people draw|diagram in a note",
      "--timeout=120000",
      "--reporter=list",
      "--workers=2",
    ],
    {
      cwd: join(suite, "e2e"),
      stdio: "inherit",
      env: {
        ...process.env,
        ORBIT_BASE_URL: "http://localhost:4110",
        IDENTITY_URL: "http://localhost:4111",
        E2E_RUN_ID: "drawing",
      },
    },
  );
  if (run.error) throw run.error;
  if (run.status === 0) accessSync(join(suite, "mounted"));
  if (run.status === 0 && mixed) accessSync(join(suite, "peer"));
  process.exitCode = run.status ?? 1;
} finally {
  rmSync(suite, { recursive: true, force: true });
}
