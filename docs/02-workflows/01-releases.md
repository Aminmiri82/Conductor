---
title: Releases
description: Release PRs, native packages for macOS, Windows and Linux, and signed updates.
---

Conductor has existing installations on three platforms. A release must let
those clients find their installer, verify it with the key they already trust
and reopen their existing database. Publishing is a separate manual step so
an incomplete draft stays invisible to those clients.

## Release PRs

[Release Please](https://github.com/googleapis/release-please) generates the
changelog from conventional commits. Use a descriptive PR title such as
`fix(mac): keep agent verification isolated` and squash-merge with that title.
Before 1.0, features and fixes bump the patch version. Breaking changes bump
the minor version. Leave the changelog and release description to the bot.

The [Release PR workflow](../../.github/workflows/release-please.yml) updates
a release PR after a merge to main and dispatches
[Checks](../../.github/workflows/checks.yml) on that branch. The dispatched
`release-pr` job checks the changed files and
[version agreement](../../scripts/release/check-version.ts). The bot's
`pull_request` run skips those jobs.

## Packages And Drafts

Merging the release PR starts the
[Release workflow](../../.github/workflows/release.yml) on the tagged commit.
Three read-only build jobs compile the Rust binary with the locked dependencies.
They stage packages as workflow artifacts so only the final job needs the
update-signing secret.

| Platform | Installer | In-app update |
| --- | --- | --- |
| [Apple Silicon](../../scripts/release/mac.sh) | DMG | An app archive replaces the writable installed bundle with an atomic exchange |
| [Windows x86-64](../../scripts/release/windows.nsi) | Per-user NSIS setup | Setup opens and prompts if Conductor still holds the executable |
| [Linux x86-64](../../scripts/release/linux.sh) | AppImage or Debian package | The AppImage is replaced in place, or `pkexec` asks for permission to install the Debian package with `dpkg` |

Linux builds target Ubuntu 22.04 to keep the glibc requirement low. The
AppImage tooling and runtime are pinned by checksum. Linux still needs
graphics drivers. If Debian authorization is unavailable, install the new
`.deb` with the system package manager.

The final job [signs and verifies](../../scripts/release/sign.sh) four update
artifacts and uploads all five downloads to the draft. It generates
[latest.json](../../scripts/release/updater-json.ts) once from the uploaded
asset URLs and the local signatures. Both the original and installer-specific
platform keys stay in the manifest for older clients. A missing installer,
duplicate installer or blank signature blocks the manifest.

Inspect the draft and follow the [releasing skill](../../.agents/skills/releasing/SKILL.md)
before publishing. To retry a failed build, dispatch Release with the draft's
existing tag, for example `app-v0.1.15`. The workflow refuses a published
release or a tag that disagrees with the draft.

## Trust And Installation

The Actions secret `TAURI_SIGNING_PRIVATE_KEY` retains its existing name and
base64-encoded [Minisign](https://jedisct1.github.io/minisign/) key file.
Keep it out of builds, logs and source control. The corresponding
[public key](../../native/updater.pub) ships with Conductor. Apple signing is
ad hoc without notarization, and Windows setup has no Authenticode signature.
Users may see a platform warning on first launch.

The [native updater](../../native/src/updater.rs) checks only on request in
Settings. It reads the published latest manifest and streams the selected
installer into a temporary directory. The manifest alone cannot establish
that the installer matches the advertised release. The verified signature
must also cover the matching version and platform in its trusted comment.
Save open work before installing, then quit and reopen Conductor. The database
stays in the [existing application data directory](../01-architecture/03-storage.md).

Agent and perf builds check only `http://127.0.0.1:18765/latest.json`.
Downloads must come from the same origin. These builds disable proxies and
redirects for updates and stop at signature verification.

## Local Checks

Run `node scripts/release/check-version.ts`, `node --test scripts/release/updater-json.test.ts`
and `cargo test --manifest-path native/Cargo.toml --bin conductor updater::`.
The Rust tests exercise a signed fixture without a production secret. The
macOS and Linux packaging scripts accept an executable path and output
directory. With no arguments they use the native release build and write to
`native/target/packages`. Packaging does not launch Conductor.
