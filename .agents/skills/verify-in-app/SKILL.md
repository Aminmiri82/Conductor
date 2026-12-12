---
name: verify-in-app
description: Verify GPUI changes in the isolated macOS agent build with native computer use and the local control channel.
---

# Verify In The Running App

Use this after visual changes or when asked to verify a flow. Run `pnpm check` too. A successful launch proves only startup.

## Verify Identity

```sh
pnpm agent:start
pnpm agent:status
```

For a release agent with memory and startup counters use `pnpm agent:start --perf`. Its status reports the release profile. The launcher copies the executable to the same tracked agent bundle. Sample with `pnpm agent:control perf_checkpoint`. For repeatable numbers use the measuring-performance skill.

Status must succeed before computer use, after resuming verification and whenever the window appears to have closed. Check the PID, start time, executable, bundle identifier, isolated SQLite file, loopback listener and authenticated snapshot PID. The launcher checks these for you.

Target only the reported **com.yaramiri.conductor.agent** bundle. If multiple checkouts registered the identifier, use the exact absolute bundle path from verified status. Confirm the title **Conductor Agent — isolated data**. Stop on mismatch. Never launch by name or use computer use to launch an app. Never target the installed app. Restart with the launcher after code changes. There is no hot reload.

Use `--copy-real-data` only when Yara explicitly asks for a snapshot. Never use `--no-clean` after copying data. Repository links may reference real files, so only manipulate throwaway fixtures.

## Exercise The Flow

Start the local server with `node scripts/echo/echo-server.ts`. Record the PID it prints. Only send to loopback.

```sh
pnpm agent:control import "$PWD/scripts/echo/echo-collection.json"
pnpm agent:control snapshot
pnpm agent:control open "GET with query"
pnpm agent:control snapshot
pnpm agent:control send
pnpm agent:control snapshot
```

Commands enqueue work. The snapshot reports open dialogs and variable editor visibility. Use `dismiss` to cancel a dialog and `discard` only to confirm closing an unsaved request. Before continuing, check the collection name, active tab, sending, ready, status and error fields. The [adapter](../../../scripts/agent/mcp.ts) exposes these commands to MCP clients. The launcher authenticates each call. Never print the token. Use the [fixture](../../../scripts/echo/echo-collection.json) for query, folder auth, body formats, scripts, errors, slow replies and binary downloads.

For visual proof use native computer use. GPUI may expose only the window and menus to accessibility. Inspect screenshots and interact with the verified window. Report missing tools and unverified behavior. Logs are at the path reported by status.

## Stop

Run `pnpm agent:stop` to stop the verified process and remove isolated data. Use `pnpm agent:stop --no-clean` only to retain synthetic fixtures between builds. Stop your local fixture server by its recorded PID. Never kill by name or pattern.
