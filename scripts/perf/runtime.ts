// The native app and local echo server run only for the lifetime of a scenario.
// Node drives the agent controls. Timings and counters come from the app itself.
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { createConnection } from "node:net";
import { join } from "node:path";
import { setTimeout as wait } from "node:timers/promises";
import type { FixtureName, FixtureInfo } from "./fixtures.ts";
import type { Checkpoint } from "./harness-results.ts";

type Metrics = Record<string, number>;
type Snapshot = {
  pid: number;
  loaded: boolean;
  collection: string;
  tabs: number;
  active: string | null;
  status: number | null;
  sending: boolean;
  ready: boolean;
  error: string | null;
};
type Config = {
  settleMs: number;
  idleMs: number;
  longIdleMs: number;
  fixtures: Record<string, unknown>;
};

export type Scenario = {
  description: string;
  fixtures: readonly FixtureName[];
  prepare?: (ctx: Context) => Promise<void>;
  run: (ctx: Context) => Promise<void>;
};

type Command = <T = void>(action: string, value?: string) => Promise<T>;
type Context = ReturnType<typeof context>;

function client(token: string, port: number): Command {
  return <T>(action: string, value?: string) =>
    new Promise<T>((resolve, reject) => {
      const socket = createConnection({ host: "127.0.0.1", port }, () => {
        socket.write(JSON.stringify({ token, action, value }) + "\n");
      });
      let text = "";
      socket.setEncoding("utf8");
      socket.setTimeout(30000, () => socket.destroy(Error(`${action} timed out`)));
      socket.on("error", reject);
      socket.on("data", (chunk) => (text += chunk));
      socket.on("end", () => {
        try {
          const reply = JSON.parse(text);
          if (!reply.ok) throw Error(reply.error);
          resolve(reply.data);
        } catch (error) {
          reject(Error(`${action}: ${error}`));
        }
      });
    });
}

async function until<T>(
  label: string,
  read: () => Promise<T>,
  done: (value: T) => boolean,
  interval = 4,
) {
  const started = performance.now();
  for (;;) {
    const value = await read();
    if (done(value)) return value;
    if (performance.now() - started > 60000)
      throw Error(`Timed out waiting for ${label}. Last state ${JSON.stringify(value)}`);
    await wait(interval);
  }
}

function context(config: Config, command: Command, checkpoints: Checkpoint[]) {
  const snapshot = async () => {
    const s = await command<Snapshot>("snapshot");
    if (s.error) throw Error(s.error);
    return s;
  };
  const reached = (done: (state: Snapshot) => boolean) => until("workspace", snapshot, done);
  const record = async (label: string, stepMs: number, metrics: Metrics = {}) => {
    if (label.includes("/") || checkpoints.some((c) => c.label === label))
      throw Error(`Invalid or repeated step ${label}`);
    const usage =
      await command<Omit<Checkpoint, "label" | "stepMs" | "metrics">>("perf_checkpoint");
    checkpoints.push({ ...usage, label, stepMs, metrics });
  };
  return {
    command,
    until: reached,
    fixture: <Name extends FixtureName>(name: Name) => config.fixtures[name] as FixtureInfo<Name>,
    async import(path: string) {
      await command("import", path);
      await reached((s) => Boolean(s.collection));
    },
    async open(name: string) {
      await command("open", name);
      await reached((s) => s.active === name);
    },
    async send() {
      await command("send");
      await reached((s) => !s.sending && s.status === 200 && s.ready);
    },
    async type(target: "url" | "body", text: string) {
      await command("perf_type", target + ":" + text);
      return until("keystrokes", () => command<Metrics>("perf_typed"), Boolean, 50);
    },
    async job(action: string, value?: string) {
      await command(action, value);
      await until(
        action,
        async () => {
          await snapshot();
          return command<boolean>("perf_done");
        },
        Boolean,
      );
    },
    async step(label: string, action: () => Promise<Metrics | void>) {
      try {
        await command("perf_begin");
        const metrics = (await action()) ?? {};
        await snapshot();
        await command("perf_end");
        const result = await until(
          "submitted frame",
          () => command<Metrics>("perf_result"),
          Boolean,
        );
        await wait(config.settleMs);
        await record(label, result.stepMs, {
          ...metrics,
          "longest-frame": result["longest-frame"],
        });
      } catch (error) {
        throw Error(`${label}: ${error}`);
      }
    },
    async idle(label: string, long = false) {
      // No status polling while idle. The timer belongs to the runner.
      const start = performance.now();
      await wait(long ? config.longIdleMs : config.idleMs);
      await record(label, performance.now() - start);
    },
    async background() {
      await command("perf_hide");
      await until(
        "background",
        () => command<boolean>("perf_active"),
        (active) => !active,
        25,
      );
    },
    async foreground() {
      await command("perf_show");
      await until("foreground", () => command<boolean>("perf_active"), Boolean, 25);
      await reached((s) => !s.status || s.ready);
    },
  };
}

export async function launch(
  bundle: string,
  data: string,
  config: Config,
  scenario: Scenario,
  prepare = false,
) {
  mkdirSync(data, { recursive: true });
  const file = join(data, "port");
  rmSync(file, { force: true });
  const token = randomBytes(32).toString("hex");
  const child = spawn(join(bundle, "Contents/MacOS/conductor"), [], {
    env: { ...process.env, CONDUCTOR_DATA_DIR: data, CONDUCTOR_TOKEN: token },
    stdio: ["ignore", "inherit", "inherit"],
  });
  const exited = new Promise<void>((resolve) => child.once("close", () => resolve()));
  let failure: Error | undefined;
  child.on("error", (error) => (failure = error));
  try {
    const port = await until(
      "control port",
      async () => {
        if (failure) throw failure;
        if (child.exitCode !== null || child.signalCode)
          throw Error(`Perf app exited at startup (${child.exitCode ?? child.signalCode})`);
        return existsSync(file) ? Number(readFileSync(file, "utf8")) : 0;
      },
      Boolean,
      15,
    );
    const command = client(token, port);
    const checkpoints: Checkpoint[] = [];
    const ctx = context(config, command, checkpoints);
    const first = await ctx.until((s) => s.loaded);
    if (first.pid !== child.pid) throw Error("Perf app PID mismatch");
    const startupMs = await until("loaded frame", () => command<number>("perf_startup"), Boolean);
    if (prepare) await scenario.prepare!(ctx);
    else {
      await ctx.step("started", async () => {});
      await scenario.run(ctx);
    }
    await command("quit");
    await Promise.race([exited, wait(5000, undefined, { ref: false })]);
    if (child.exitCode !== 0)
      throw Error(
        `Perf app failed to quit cleanly (${child.exitCode ?? child.signalCode ?? "timeout"})`,
      );
    return { startupMs, checkpoints };
  } finally {
    if (child.exitCode === null && !child.signalCode && child.pid) child.kill("SIGKILL");
    await exited;
  }
}
