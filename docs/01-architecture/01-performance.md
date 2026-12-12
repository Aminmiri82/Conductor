---
title: Performance
description: Keep the native client responsive and measure startup, typing, memory and CPU.
---

Typing, opening a request and switching tabs should stay fast with thousands of requests and multi-megabyte responses. Measure changes on the same machine before accepting a regression.

## Keep Work Off The UI Thread

- [Workspace](../../native/src/workspace/mod.rs) keeps the tree, tab handles and visible response. Load request details only when a request opens. Rebuild the filtered row index on tree, expansion or query changes. Render visible rows through GPUI's uniform list.
- [Editor](../../native/src/editor.rs) owns the draft and inputs. A keystroke should invalidate the edited entity. Debounce resolution and cancel stale work. Avoid cloning large bodies to update tab labels.
- [Viewer](../../native/src/viewer.rs) reads the active response from the [session cache](../../native/src/commands/requests/response_files.rs). Keep offscreen tabs’ metadata. Highlight visible text and index large documents on a worker.
- Use background tasks for filesystem access, HTTP, importing, variable resolution and database writes. Keep SQLite reads on [pooled connections](../../native/src/storage/connection.rs). Check hot queries with EXPLAIN QUERY PLAN. Use one transaction for related writes.
- Avoid polling while idle. macOS GPUI uses a display link while visible. Compare visible and hidden windows separately.

## Perf Harness

The [runner](../../scripts/perf/harness.ts) builds a macOS release app with the perf-harness feature and starts a fresh process on isolated data for each scenario. [Fixtures](../../scripts/perf/fixtures.ts) target a local echo server. The [driver](../../scripts/perf/runtime.ts) uses the same workspace actions as the isolated agent. No bridge or measurements are compiled into the shipping build.

```sh
pnpm perf:list
pnpm perf:run --scenario typing --quick
pnpm perf:run --scenario working-session --out /tmp/before.json
# Repeat on the same Mac after changing the build.
pnpm perf:run --scenario working-session --out /tmp/after.json
pnpm perf:compare /tmp/before.json /tmp/after.json
```

Use a clean checkout on AC power. Close unrelated builds. One warm-up is discarded before five measured runs by default. A quick or debug run proves the scenario executes. Compare equal fixtures, idle durations, architecture and build profile. Use the [comparison warnings and statistics](../../scripts/perf/harness-results.ts) before interpreting medians. A changed scenario or harness can make a result incomparable.

[Native probes](../../native/src/workspace/bench.rs) use kernel process start and the first submitted frame after catalog load. Keystrokes use GPUI input dispatch through frame submission. On macOS an edit schedules layout before the next display tick. The display link submits the prepared scene. The probe waits for paint and the end of the display callback, even when GPUI reuses the scene. The interval to the tick includes scene preparation. Neither metric includes display scanout. Older webview runs measured paint differently. Physical footprint includes process memory outside Rust. The [allocator](../../native/src/alloc_counter.rs) measures Rust heap separately. CPU time and wakeups cover the interval between checkpoints, including settle time. Idle windows have no status polling.

## Budgets

`pnpm perf:size` builds the shipping executable and reports its size and Cargo dependency count. The [budgets](../../perf/budgets.json) require review before raising a limit. The performance workflow runs on PRs with the needs perf job label.

Keep deterministic budgets in Rust tests. The [import tests](../../native/src/commands/collections/import.rs) exercise a 2,000-request collection. The [send tests](../../native/src/commands/requests/sender.rs) guard against copying an entire response into its metadata. Timing and whole-process memory vary between runs and belong in the harness.

See the [GPUI migration measurements](../../perf/GPUI.md) for the initial comparison and remaining regressions.
