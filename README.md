# Conductor

Conductor is a desktop API client written in Rust with GPUI and SQLite. Use local collections or share requests through a Git repository. The native app opens existing Conductor databases and imports and exports Postman collections.

This branch contains the GPUI migration. The [published releases](https://github.com/Aminmiri82/Conductor/releases/latest) may still use the previous desktop stack.

## Development

Use current stable Rust, Git, Node.js 24.22.1 or later and pnpm. Cargo fetches pinned GPUI and GPUI Component revisions on the first build. On macOS install Xcode Command Line Tools. Linux build packages are listed in [checks.yml](.github/workflows/checks.yml).

```sh
pnpm install --frozen-lockfile
pnpm dev
pnpm check
pnpm build
```

Debug builds have a separate development directory. Release builds use your existing Conductor data. Close other copies before opening the same database. For automated testing, use the [isolated agent](.agents/skills/verify-in-app/SKILL.md) on macOS.

```sh
pnpm agent:start
pnpm agent:status
pnpm agent:control import "$PWD/scripts/echo/echo-collection.json"
pnpm agent:control open "GET with query"
pnpm agent:control snapshot
pnpm agent:stop
```

For a self-contained integration test run `pnpm agent:smoke`. It starts the agent and a local echo server, checks all eight fixture requests, edits and reopens a request, tests discard and cleans up.

For interactive profiling, start with `pnpm agent:start --perf` instead. It uses the same isolated controls and a release build with counters. Use `pnpm agent:control perf_startup` and `pnpm agent:control perf_checkpoint` to sample it. Use `pnpm perf:run` for reproducible measurements.

To send that request, run `node scripts/echo/echo-server.ts` in another terminal and use `pnpm agent:control send` before stopping. The optional [stdio MCP adapter](.mcp.json) exposes the same controls. Use `pnpm perf:list` for [performance scenarios](docs/01-architecture/01-performance.md).

## Contributing

See the [contributor guide](AGENTS.md) and [architecture notes](docs/index.md).

## License

[MIT](LICENSE) © Yara Miri
