# Conductor

A lightweight, fast, performance-focused alternative to Postman.

Conductor is a desktop API client built with Tauri, React, and Rust. It aims to stay snappy on large collections, keep memory usage low, and feel native, without the bloat of an Electron-based app.

## Current Features

- Workspaces, collections, and requests
- Environment and variable management
- Keyboard-first UX with hotkeys
- UI Themes
- Postman collection import
- Collections stored in ordinary folders, with live updates from editors and agents

## Install

Download Conductor from the
[latest release](https://github.com/Aminmiri82/Conductor/releases/latest).

**macOS** (Apple Silicon only): download the `.dmg`, open it, and drag
Conductor into Applications. The app is not notarized, so macOS blocks the
first launch. Try to open it once, then choose **Open Anyway** in System
Settings → Privacy & Security. After that, updates install from the app menu or
Settings → About.

**Windows** (x64): download and run the `-setup.exe`. It installs for your user
only, so it needs no administrator rights. The installer is not code signed, so
SmartScreen may warn on first run; choose **More info** → **Run anyway**. After
that, updates install from Settings → About (Ctrl+,).

**Linux** (x64, Ubuntu 22.04 or newer): on Ubuntu or Debian, download the
`.deb` and install it with `sudo apt install ./Conductor_*.deb`; update by
installing the next release's `.deb`. On other distros, download the
`.AppImage`, make it executable (`chmod +x`), and run it; it updates from
Settings → About (Ctrl+,).

## Edit Collections With An Agent

Choose **Open from folder…** in Conductor to create or open a collection in
`.conductor/`. For a collection already on this device, choose **Link to folder…**.
Git is optional.

Copy the entire [Conductor skill directory](./skills/conductor) into your
agent's skills directory, including hidden files. For a project that uses
`.agents/skills`, the result should be `.agents/skills/conductor/SKILL.md`.
No CLI or MCP server is needed. Try this prompt in that project.

> Use the Conductor skill to add the new users endpoints from our routes to
> this project's linked collection. Reuse its auth and base URL. Don't send
> any requests.

For autocomplete and validation in VS Code, merge the
[schema associations](./skills/conductor/assets/vscode-settings.json) into the
project's `.vscode/settings.json`. These [workspace mappings](https://code.visualstudio.com/docs/languages/json#_mapping-to-a-schema-in-the-workspace)
assume the project installation above. Adjust the schema URLs for other
locations. Keep `$schema` out of the collection files.

To try a sample, copy [the example folder](./skills/conductor/assets/example)
to a scratch location and open the copy in Conductor. The three requests use
loopback URLs. The Users folder expects a private `accessToken` value.
See [linked folders](./docs/01-architecture/04-repository-collections.md) for
sharing, private values and conflict handling.

## Getting started (development)

You need Node.js 24.22.1+, [pnpm](https://pnpm.io/), and the [Rust toolchain and Tauri prerequisites](https://tauri.app/start/prerequisites/).

```bash
pnpm install
pnpm app:dev
```

See [docs/](./docs/index.md) for architecture notes.

## Contributing

Contributions are welcome, as long as they're good. Open an issue to discuss anything non-trivial before opening a PR, keep changes focused, and match the existing style.

## License

[MIT](./LICENSE) © Yara Miri
