import { randomBytes } from "node:crypto";
import { createConnection } from "node:net";
import { spawn, execFileSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
  openSync,
  closeSync,
  realpathSync,
  lstatSync,
  rmSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { setTimeout as delay } from "node:timers/promises";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const stateDir = join(root, ".agent-app");
const stateFile = join(stateDir, "run.json");
const dataDir = join(stateDir, "data");
const log = join(stateDir, "dev.log");
const bundle = join(root, "native/target/debug/bundle/macos/Conductor Agent.app");
const executable = join(bundle, "Contents/MacOS/conductor");
const identifier = "com.yaramiri.conductor.agent";
const [command, option] = process.argv.slice(2);

// What `start` records in .agent-app/run.json to recognize its own process.
type State = {
  pid: number;
  profile: "debug" | "release";
  startedAt: string;
  executable: string;
  bundle: string;
  identifier: string;
  dataDir: string;
  version: string;
  log: string;
};

function run(file: string, args: string[]) {
  return execFileSync(file, args, { cwd: root, encoding: "utf8" }).trim();
}

function alive(pid: number) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ESRCH") return false;
    throw error;
  }
}

function startedAt(pid: number) {
  return run("ps", ["-p", String(pid), "-o", "lstart="]);
}

function bundleValue(key: string) {
  return run("/usr/libexec/PlistBuddy", [
    "-c",
    `Print :${key}`,
    join(bundle, "Contents/Info.plist"),
  ]);
}

function readState(): State {
  if (!existsSync(stateFile))
    throw new Error("No tracked agent. Run pnpm agent:start; do not launch an app by name.");
  return JSON.parse(readFileSync(stateFile, "utf8"));
}

function checkOtherAgents(expectedPid?: number) {
  const agents = run("ps", ["-axo", "pid=,comm="])
    .split("\n")
    .map((line) => line.trim().match(/^(\d+)\s+(.+)$/))
    .filter((match) => match?.[2].endsWith("/Conductor Agent.app/Contents/MacOS/conductor"));
  if (agents.some((match) => Number(match![1]) !== expectedPid)) {
    throw new Error(
      "Another Conductor Agent bundle is running. Refusing an ambiguous computer-use target; stop its own tracked run first.",
    );
  }
}

function checkProcess(state: State) {
  if (!alive(state.pid))
    throw new Error("The tracked agent has exited. Run pnpm agent:stop, then pnpm agent:start.");
  if (
    state.executable !== executable ||
    state.dataDir !== realpathSync(dataDir) ||
    startedAt(state.pid) !== state.startedAt ||
    run("ps", ["-p", String(state.pid), "-o", "comm="]) !== executable
  ) {
    throw new Error("Agent process identity does not match. Refusing to target or stop it.");
  }
}

function inspect(state: State) {
  checkProcess(state);
  checkOtherAgents(state.pid);
  if (
    bundleValue("CFBundleIdentifier") !== identifier ||
    bundleValue("CFBundleShortVersionString") !== state.version
  ) {
    throw new Error("Agent bundle changed since launch. Restart with pnpm agent:start.");
  }
  const files = run("lsof", ["-a", "-p", String(state.pid), "-Fn"]);
  if (!files.split("\n").includes(`n${join(state.dataDir, "conductor.sqlite3")}`)) {
    throw new Error("Agent has not opened the isolated database.");
  }
  const listeners = run("lsof", [
    "-nP",
    "-a",
    "-p",
    String(state.pid),
    "-iTCP",
    "-sTCP:LISTEN",
    "-Fn",
  ]);
  const port = listeners.match(/^n127\.0\.0\.1:(\d+)$/m)?.[1];
  if (!port) throw new Error("Agent bridge is not listening on loopback.");
  return { ...state, bridge: `127.0.0.1:${port}` };
}

async function stop() {
  if (!existsSync(stateFile)) {
    console.log("No tracked agent to stop.");
    return;
  }
  const state = readState();
  if (alive(state.pid)) {
    checkProcess(state);
    process.kill(state.pid, "SIGTERM");
    for (let attempt = 0; attempt < 40 && alive(state.pid); attempt++) await delay(100);
    if (alive(state.pid)) {
      checkProcess(state);
      process.kill(state.pid, "SIGKILL");
    }
  }
  rmSync(stateFile);
  rmSync(join(stateDir, "token"), { force: true });
  console.log("Stopped the tracked agent.");
}

function control(port: number, action: string, value = "") {
  return new Promise<unknown>((resolve, reject) => {
    const socket = createConnection({ host: "127.0.0.1", port }, () => {
      const token = readFileSync(join(stateDir, "token"), "utf8");
      socket.write(JSON.stringify({ token, action, value }) + "\n");
    });
    let text = "";
    socket
      .setEncoding("utf8")
      .setTimeout(10000, () => socket.destroy(new Error("Agent timed out")));
    socket.on("data", (chunk) => (text += chunk));
    socket.on("error", reject);
    socket.on("end", () => {
      try {
        const response = JSON.parse(text);
        if (!response.ok) reject(new Error(response.error));
        else resolve(response.data);
      } catch (error) {
        reject(error);
      }
    });
  });
}

async function verified() {
  const state = inspect(readState());
  const port = Number(state.bridge.split(":")[1]);
  const snapshot = (await control(port, "snapshot")) as { pid: number };
  if (snapshot.pid !== state.pid) throw new Error("Agent control identity mismatch");
  return { state, port, snapshot };
}

async function start() {
  checkOtherAgents();

  if (existsSync(stateFile))
    throw new Error(
      "An agent run is already recorded. Use pnpm agent:status or pnpm agent:stop first.",
    );
  // An older launcher may still own a dev process. Never overwrite its tracking.
  const oldPidFile = join(stateDir, "launcher.pid");
  if (existsSync(oldPidFile) && alive(Number(readFileSync(oldPidFile, "utf8").trim()))) {
    throw new Error(
      "An old agent launcher is still running. Stop that tracked run before switching launchers.",
    );
  }
  mkdirSync(dataDir, { recursive: true });
  if (realpathSync(dataDir) !== dataDir)
    throw new Error("Agent data directory must not be a symlink.");
  if (option === "--copy-real-data") {
    const source = join(
      process.env.HOME!,
      "Library/Application Support/com.yaramiri.conductor/conductor.sqlite3",
    );
    for (const suffix of ["", "-shm", "-wal"])
      rmSync(join(dataDir, `conductor.sqlite3${suffix}`), { force: true });
    run("sqlite3", [
      `file:${source}?mode=ro`,
      `VACUUM INTO '${join(dataDir, "conductor.sqlite3").replaceAll("'", "''")}'`,
    ]);
    console.log(
      "Copied real data into the isolated directory. pnpm agent:stop removes it; do not pass --no-clean.",
    );
  }
  const perf = option === "--perf";
  const profile = perf ? "release" : "debug";
  execFileSync(
    "cargo",
    [
      "build",
      "--locked",
      "--manifest-path",
      "native/Cargo.toml",
      "--features",
      ...(perf ? ["agent,perf-harness", "--release"] : ["agent"]),
    ],
    { cwd: root, stdio: "inherit" },
  );
  const version = JSON.parse(readFileSync(join(root, "package.json"), "utf8")).version;
  const contents = join(bundle, "Contents");
  rmSync(bundle, { recursive: true, force: true });
  mkdirSync(join(contents, "MacOS"), { recursive: true });
  mkdirSync(join(contents, "Resources"));
  copyFileSync(join(root, "native/target", profile, "conductor"), executable);
  copyFileSync(join(root, "native/icons/agent/icon.icns"), join(contents, "Resources/icon.icns"));
  writeFileSync(
    join(contents, "Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Conductor Agent</string>
<key>CFBundleIdentifier</key><string>${identifier}</string>
<key>CFBundleShortVersionString</key><string>${version}</string>
<key>CFBundleExecutable</key><string>conductor</string>
<key>CFBundleIconFile</key><string>icon.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>`,
  );
  run("codesign", ["--force", "--sign", "-", bundle]);
  const token = randomBytes(32).toString("hex");
  rmSync(join(stateDir, "token"), { force: true });
  writeFileSync(join(stateDir, "token"), token, { mode: 0o600, flag: "wx" });
  const fd = openSync(log, "w", 0o600);
  // A new process session plus file-backed stdio survives the launching terminal/tool.
  const child = spawn(executable, [], {
    cwd: root,
    detached: true,
    stdio: ["ignore", fd, fd],
    env: { ...process.env, CONDUCTOR_TOKEN: token, CONDUCTOR_DATA_DIR: dataDir },
  });
  closeSync(fd);
  await new Promise((resolveSpawn, reject) => {
    child.once("spawn", resolveSpawn);
    child.once("error", reject);
  });
  child.unref();
  const state: State = {
    pid: child.pid!,
    profile,
    startedAt: startedAt(child.pid!),
    executable,
    bundle,
    identifier,
    dataDir,
    version,
    log,
  };
  writeFileSync(stateFile, JSON.stringify(state, null, 2) + "\n", {
    mode: 0o600,
  });
  let lastError: Error | undefined;
  for (let attempt = 0; attempt < 100; attempt++) {
    if (!alive(state.pid)) break;
    try {
      console.log(JSON.stringify((await verified()).state, null, 2));
      console.log(
        "Before computer use, run pnpm agent:status. Target only the reported identifier; never Conductor by name.",
      );
      return;
    } catch (error) {
      lastError = error as Error;
    }
    await delay(200);
  }
  await stop();
  throw new Error(
    `Agent did not become ready: ${lastError?.message ?? "process exited"}\n${readFileSync(log, "utf8").slice(-4000)}`,
  );
}

try {
  if (process.platform !== "darwin")
    throw new Error("The agent bundle launcher currently supports macOS only.");
  if (
    !["start", "stop", "status", "control"].includes(command) ||
    (command !== "control" &&
      option &&
      !(command === "start" && ["--copy-real-data", "--perf"].includes(option)) &&
      !(command === "stop" && option === "--no-clean"))
  ) {
    throw new Error(
      "Usage: agent-app.ts start [--copy-real-data | --perf] | status | stop [--no-clean] | control action [value]",
    );
  }
  if (existsSync(stateDir) && lstatSync(stateDir).isSymbolicLink())
    throw new Error(".agent-app must not be a symlink.");
  if (command === "start") await start();
  if (command === "status") console.log(JSON.stringify(await verified(), null, 2));
  if (command === "control") {
    const { port } = await verified();
    console.log(
      JSON.stringify(await control(port, option || "snapshot", process.argv[4]), null, 2),
    );
  }
  if (command === "stop") {
    await stop();
    // Each run starts from empty data unless the caller keeps it on purpose.
    if (option !== "--no-clean") {
      checkOtherAgents();
      rmSync(dataDir, { recursive: true, force: true });
      console.log("Removed the isolated data.");
    }
  }
} catch (error) {
  console.error((error as Error).message);
  process.exitCode = 1;
}
