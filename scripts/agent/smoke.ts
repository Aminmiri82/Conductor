// Run the real desktop app and inspect only this run's generated fixtures.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, readFileSync, readdirSync, writeFileSync, rmSync } from "node:fs";
import { resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

function agent(...args: string[]) {
  return execFileSync(process.execPath, ["scripts/agent/agent-app.ts", ...args], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
}
function control(...args: string[]) {
  return JSON.parse(agent("control", ...args));
}
type State = {
  active?: string;
  dialog: string | null;
  variables: boolean;
  collection: string;
  dirty: boolean;
  ready: boolean;
  error?: string;
  sending: boolean;
  status?: number;
  saving: boolean;
  tabs: number;
};
async function waitFor(done: (state: State) => boolean) {
  for (let n = 0; n < 40; n++) {
    const state: State = control("snapshot");
    assert.ok(!state.error, state.error);
    if (done(state)) return state;
    await delay(100);
  }
  throw Error("Agent did not settle");
}

assert.ok(
  !existsSync(".agent-app/data") && !existsSync(".agent-app/run.json"),
  "A run or preserved data already exists. Smoke tests require an empty agent directory.",
);
agent("start");
const echo = spawn(process.execPath, ["scripts/echo/echo-server.ts", "--port", "0"], {
  stdio: ["ignore", "pipe", "inherit"],
});
const path = resolve(".agent-app/smoke.json");
try {
  const {
    state: { dataDir },
  } = JSON.parse(agent("status"));
  const [line] = await once(echo.stdout, "data", { signal: AbortSignal.timeout(10000) });
  const url = String(line).match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
  assert.ok(url);
  writeFileSync(
    path,
    readFileSync("scripts/echo/echo-collection.json", "utf8").replace(
      "http://127.0.0.1:18766",
      url,
    ),
  );
  control("import", path);
  await waitFor((s) => s.collection === "Echo (agent fixture)");
  async function open(name: string) {
    control("open", name);
    await waitFor((s) => s.active === name);
  }
  async function send(expected = 200) {
    control("send");
    const result = await waitFor((s) => !s.sending && s.ready);
    assert.equal(result.status, expected);
    const dir = resolve(dataDir, "responses");
    const files = readdirSync(dir);
    assert.equal(files.length, 1);
    return readFileSync(resolve(dir, files[0]));
  }
  for (const name of [
    "GET with query",
    "POST JSON",
    "POST urlencoded",
    "POST multipart",
    "Script saves a variable",
    "Server error",
    "Slow (3s)",
    "Binary download",
  ]) {
    await open(name);
    const body = await send(name === "Server error" ? 500 : 200);
    if (name === "Binary download") assert.equal(body.length, 4096);
    else {
      const data = JSON.parse(body.toString());
      if (name === "GET with query") assert.deepEqual(data.query, [["page", "2"]]);
      if (name.startsWith("POST")) assert.equal(data.headers.authorization, "Bearer agent-token");
      if (name === "POST JSON") assert.equal(data.json.owner, "agent-token");
      if (name === "POST urlencoded") assert.match(data.body, /name=widget&count=3/);
      if (name === "POST multipart") assert.match(data.body, /name="note"\r\n\r\nhello/);
    }
    control("close");
    await waitFor((s) => !s.tabs);
    console.log("Passed", name);
  }
  await open("POST JSON");
  control("set_url", url + "/saved");
  await waitFor((s) => s.dirty);
  control("close");
  await waitFor((s) => s.dialog === "discard" && s.tabs === 1);
  control("dismiss");
  await waitFor((s) => !s.dialog && s.dirty);
  control("save");
  await waitFor((s) => !s.saving && !s.dirty);
  control("close");
  await waitFor((s) => !s.tabs);
  await open("POST JSON");
  const saved = JSON.parse((await send()).toString());
  assert.equal(saved.path, "/saved");
  assert.equal(saved.headers.authorization, "Bearer rotated-token");
  console.log("Passed script variable persistence and URL save/reopen");
  control("set_url", url + "/discard");
  await waitFor((s) => s.dirty);
  control("close");
  await waitFor((s) => s.dialog === "discard");
  control("discard");
  await waitFor((s) => !s.tabs);
  await open("POST JSON");
  assert.equal(JSON.parse((await send()).toString()).path, "/saved");
  control("settings");
  await waitFor((s) => s.dialog === "settings");
  control("dismiss");
  control("variables");
  await waitFor((s) => s.variables);
  control("variables");
  await waitFor((s) => !s.variables);
  console.log("Passed unsaved tab cancellation, discard, settings and variables");
} finally {
  if (echo.pid && echo.exitCode === null) echo.kill();
  rmSync(path, { force: true });
  agent("stop");
}
