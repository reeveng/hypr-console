/** Run Orbit's own drawing specs against the local adapter. Only the test browsers resolve modules differently. The app and its CSP stay unchanged. */
import { match } from "effect/Boolean";
import { constant, constVoid } from "effect/Function";
import { ensure } from "../inputs.ts";

import { spawn } from "node:child_process";
import { once } from "node:events";
import {
  access,
  copyFile,
  mkdir,
  mkdtemp,
  glob,
  readFile,
  rm,
  symlink,
  writeFile,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

function stageLink({ name, suite, orbit }: { name: string; suite: string; orbit: string }) {
  return symlink(path.join(orbit, name), path.join(suite, name), "dir");
}

function stageFile({ name, suite, orbit }: { name: string; suite: string; orbit: string }) {
  return copyFile(path.join(orbit, name), path.join(suite, name));
}

const FAILURE = 1;

const SUCCESS = 0;

export async function runLive({ checkout, engine }: { checkout?: string; engine?: string }) {
  const editor = path.resolve(import.meta.dirname, "..");
  const orbit = path.resolve(checkout ?? path.join(editor, "../../../orbit-os"));
  const wasm = path.resolve(
    engine ??
      path.join(editor, "../../target/wasm32-unknown-unknown/debug/console_core_excalidraw.wasm"),
  );
  const { env } = process;
  const mixed = env.ORBIT_DRAWING_PEER === "orbit";
  const original = path.join(orbit, "e2e");
  const suite = await mkdtemp(path.join(tmpdir(), "legion-drawing-"));

  try {
    await access(wasm);
    const tests = path.join(suite, "e2e/tests");

    await mkdir(tests, { recursive: true });

    const pending = [];

    for (const name of ["apps", "node_modules", "e2e/node_modules"]) {
      pending.push(stageLink({ name, orbit, suite }));
    }

    for (const name of ["package.json", "e2e/package.json", "e2e/tsconfig.json"]) {
      pending.push(stageFile({ name, orbit, suite }));
    }

    for await (const name of glob(["e2e/*.ts", "e2e/tests/*.ts"], { cwd: orbit })) {
      pending.push(stageFile({ name, orbit, suite }));
    }

    const staged = await Promise.allSettled(pending);

    for (const entry of staged) {
      ensure({
        condition: entry.status === "fulfilled",
        message: "Cannot stage Orbit browser tests",
      });
    }

    const fixture = path.join(tests, "space.ts");
    const source = await readFile(fixture, "utf8");
    const signature = "  await join({ email: person.email, request: context.request });";

    ensure({ condition: source.includes(signature), message: "Orbit's sign-in fixture changed" });

    const routing = `
    await context.route("http://localhost:4110/assets/drawing/**",route=>{
      const name=new URL(route.request().url()).pathname.split("/").pop()
      if(process.env.ORBIT_DRAWING_PEER==="orbit" && person.email === where.staff?.email) {
        if(name==="drawing-island.js")record(${JSON.stringify(path.join(suite, "peer"))},"orbit")
        return route.continue()
      }
      const module=name==="drawing-island.js"?"island.mjs":name
      if(module==="console_core_excalidraw_mermaid.wasm")return route.fulfill({path:${JSON.stringify(path.join(path.dirname(wasm), "console_core_excalidraw_mermaid.wasm"))},contentType:"application/wasm"})
      if(module==="console_core_excalidraw.wasm"){
        record(${JSON.stringify(path.join(suite, "mounted"))}, "wasm")
        return route.fulfill({path:${JSON.stringify(wasm)},contentType:"application/wasm"})
      }
      if(!/^[a-z-]+[.]mjs$/.test(module))return route.continue()
      return route.fulfill({path:${JSON.stringify(path.dirname(wasm))}+"/"+module,contentType:"text/javascript"})
    })
  `;

    await writeFile(
      fixture,
      `import {writeFileSync as record} from "node:fs";\n${source.replace(
        signature,
        routing + signature,
      )}`,
    );
    const run = spawn(
      path.join(original, "node_modules/.bin/playwright"),
      [
        "test",
        "tests/documentation.spec.ts",
        "tests/todos.spec.ts",
        "--grep",
        match(mixed, {
          onFalse: constant("sketch|drawing|two people draw|diagram in a note"),
          onTrue: constant("two people draw|picture put into a drawing"),
        }),
        "--timeout=120000",
        "--reporter=list",
        "--workers=2",
      ],
      {
        cwd: path.join(suite, "e2e"),
        env: {
          ...env,
          E2E_RUN_ID: "drawing",
          IDENTITY_URL: "http://localhost:4111",
          ORBIT_BASE_URL: "http://localhost:4110",
        },
        stdio: "inherit",
      },
    );

    await once(run, "close");
    const code = run.exitCode ?? FAILURE;

    ensure({ condition: code === SUCCESS, message: `Playwright failed with exit status ${code}` });
    await access(path.join(suite, "mounted"));
    await match(mixed, {
      onFalse: constVoid,
      onTrue: access.bind(globalThis, path.join(suite, "peer")),
    });
  } finally {
    await rm(suite, { force: true, recursive: true });
  }
}
