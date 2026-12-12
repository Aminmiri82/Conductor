---
title: Native UI
description: How GPUI views share the Rust backend and keep slow work away from input.
---

The [entry point](../../native/src/main.rs) owns the GPUI event loop and a Tokio runtime. Each window has a [workspace](../../native/src/workspace/mod.rs). The workspace coordinates requests, collections, preferences and native menus. GPUI entities own their inputs and notify subscribers when something changes.

## Data Flow

Use the [Rust models](../../native/src/commands/models.rs) directly. Parse Postman and repository data at the boundary. An editor drafts a RequestDetail. Saving checks the repository revision. Sending uses a snapshot of the draft and the selected environment. The response metadata identifies a cached body. Closing a tab drops its cache entry.

Use an Arc of AppState in background work. Return to the GPUI context with a weak view handle. Check that the tab, collection and draft revision are still current before applying results. A slow completion should never replace newer input or switch the user back to an old tab.

## Automation

The [agent transport](../../native/src/workspace/automation.rs) is compiled only for isolated agent and performance builds. It accepts a single authenticated JSON line per loopback connection. [The launcher](../../scripts/agent/agent-app.ts) verifies the tracked process before sending commands. Never put secrets into snapshots or logs. For visual checks use the [verification skill](../../.agents/skills/verify-in-app/SKILL.md).
