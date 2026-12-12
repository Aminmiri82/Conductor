# Conductor

An ultra-lightweight, ultra-fast Postman alternative.
It's a native Rust desktop app built with GPUI and SQLite.

**Performance is the product.** Speed and low memory outrank features. A change that makes startup, typing, or memory worse is wrong until Yara signs off, even if every test passes. Read [Performance](docs/01-architecture/01-performance.md) before touching hot paths, GPUI views, storage, or dependencies.

**Users have real data.** A schema change must upgrade existing databases without losing rows. See [Storage](docs/01-architecture/03-storage.md).

**Git.** Do not commit, push, or stage without Yara's explicit approval.

## Relevant Context

Use [the docs index](docs/index.md) to find the page for your task; unrelated pages are not prerequisites. Setup is in [README.md](README.md).
- Adding or revising tests: the [writing-tests skill](.agents/skills/writing-tests/SKILL.md).
- Confirming a visual change, or any change when user asks: the [verify-in-app skill](.agents/skills/verify-in-app/SKILL.md).
- Measuring a change's speed or memory, or adding a perf scenario: the [measuring-performance skill](.agents/skills/measuring-performance/SKILL.md).

## Where Code Lives

- `native/src/commands/` holds HTTP, request resolution, Postman and repository logic, shared models and errors.
- `native/src/storage/` holds SQLite connections, schema and upgrades.
- `native/src/main.rs` opens GPUI. The workspace, editor, variables and viewer modules own the UI.
- `scripts/` holds the agent, echo fixtures, performance harness and release tooling.

## Verifying

Run `pnpm check` before calling a change done. It checks formatting, Clippy, Rust tests, version consistency, Node tests and performance scenarios. Fix failures your change caused.

- Use the smallest proof that works: a unit test for logic. After a visual change (layout, styling, focus, what shows when), check your own work with the verify-in-app skill before reporting done.
- Never run the app against the real data directory, and never send requests to a real environment. Run the app with `pnpm agent:start`/`pnpm agent:stop` and send to local servers. Before computer use, `pnpm agent:status` must verify the tracked app; follow the [identity checks](.agents/skills/verify-in-app/SKILL.md). Never target the installed app by name.
- Never `pkill`/`kill` by name or pattern; Yara runs other dev servers and her own Conductor. Stop only PIDs you started.

## Taste

- Commands parse, resolve, store and send. GPUI entities render and edit.
- Parse untrusted input (Postman files, user JSON) once at the boundary into typed structs. Past that point, trust the type; no repeated coercions or just-in-case branches for states the types cannot produce.
- Use the shared Rust models directly across views and commands.
- Inferred types over annotations. `any` is the enemy.
- Comments explain how something is used or why it is unusual. Do not narrate every line.
- If a rule here fights the task in front of you, say so loudly and get Yara's sign-off before breaking it.
