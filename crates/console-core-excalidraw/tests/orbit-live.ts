import { runLive } from "./orbit-live.test.ts";

const FIRST_ARGUMENT = 2;
const [checkout, engine] = process.argv.slice(FIRST_ARGUMENT);

await runLive({ checkout, engine });
