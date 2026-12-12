// A small stdio adapter for the same verified launcher used from a terminal.
// It cannot start the installed app or choose an arbitrary PID or port.
import { execFile } from "node:child_process";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const actions = [
  "snapshot",
  "perf_startup",
  "perf_checkpoint",
  "import",
  "open",
  "new",
  "set_url",
  "send",
  "save",
  "close",
  "focus_url",
  "focus_body",
  "variables",
  "settings",
  "find",
  "dismiss",
  "discard",
];
const tool = {
  name: "conductor",
  description:
    "Control the isolated GPUI app started by pnpm agent:start. Import takes an absolute fixture path, open takes a request name or ID, set_url takes a URL. Poll snapshot after asynchronous actions. Dismiss cancels a dialog. Discard confirms an unsaved request close. Variables toggles the variable editor. Use perf_startup and perf_checkpoint only with pnpm agent:start --perf. Only send to loopback.",
  inputSchema: {
    type: "object",
    properties: { action: { type: "string", enum: actions }, value: { type: "string" } },
    required: ["action"],
    additionalProperties: false,
  },
};
const executable = fileURLToPath(new URL("./agent-app.ts", import.meta.url));
for await (const line of createInterface({ input: process.stdin })) {
  let id = null;
  try {
    const message = JSON.parse(line);
    if (message.id === undefined) continue;
    id = message.id;
    let result;
    switch (message.method) {
      case "initialize":
        result = {
          protocolVersion: "2025-06-18",
          capabilities: { tools: {} },
          serverInfo: { name: "conductor-agent", version: "1.0.0" },
        };
        break;
      case "ping":
        result = {};
        break;
      case "tools/list":
        result = { tools: [tool] };
        break;
      case "tools/call": {
        const { name, arguments: args } = message.params;
        if (
          name !== tool.name ||
          !actions.includes(args?.action) ||
          typeof (args.value ?? "") !== "string"
        )
          throw new Error("Invalid action");
        try {
          const { stdout } = await promisify(execFile)(
            process.execPath,
            [executable, "control", args.action, args.value ?? ""],
            { timeout: 15000 },
          );
          result = { content: [{ type: "text", text: stdout.trim() }] };
        } catch (error) {
          result = {
            isError: true,
            content: [
              {
                type: "text",
                text: String((error as { stderr?: string }).stderr || "Agent command failed"),
              },
            ],
          };
        }
        break;
      }
      default:
        console.log(
          JSON.stringify({
            jsonrpc: "2.0",
            id,
            error: { code: -32601, message: "Method not found" },
          }),
        );
        continue;
    }
    console.log(JSON.stringify({ jsonrpc: "2.0", id, result }));
  } catch (error) {
    console.log(
      JSON.stringify({ jsonrpc: "2.0", id, error: { code: -32600, message: String(error) } }),
    );
  }
}
