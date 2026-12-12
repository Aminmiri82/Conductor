---
title: Repository Collections
description: How Conductor shares collections through Git, keeps credentials local, and recovers from interrupted edits.
---

Conductor and text editors can both edit a linked collection. The files in
`.conductor/` are the source of truth. Each checkout has its own SQLite cache
and app-side IDs.

## File Layout

```text
.conductor/
  .gitignore
  collection.json
  requests/                 root.json, users.json
  variables/collection/     collection.json, collection.local.json
  variables/environments/   dev.json, dev.local.json, prod.local.json
```

The [manifest](../../src-tauri/src/commands/collections/repository/format.rs)
at the root holds the collection UUID, folders and auth. Conductor only reads
`conductorFormat: 2`. Commit the generated `.gitignore` with the shared files.
It excludes `*.local.json`, temporary files and recovery links.

## Variables And Secrets

[Variable files](../../src-tauri/src/commands/collections/repository/values.rs)
pair by filename. In the example, `dev.local.json` overrides shared defaults
in `dev.json`, while `prod.local.json` defines a private environment. Rename
both files together on disk. If a branch drops the shared file, the local
one becomes a private environment until the shared file returns.

Use lowercase letters, digits and hyphens for environment filenames. The
optional `$name` changes the display name. Without a shared `$id`, Conductor
uses the path within the checkout to recognize a returning environment.

In a shared file, `{"baseUrl": "http://localhost", "token": null}` supplies a
default URL and requires a local token. Conductor adds missing secrets as
blank local entries without overwriting existing values.

[Resolution](../../src-tauri/src/commands/variables.rs) prefers the selected
environment, then the collection, then device globals. A missing, empty or
disabled required secret **blocks fallback** to the same key in a lower scope.
Private copies preserve this behavior with `"required": true`.

Ordinary edits write local overrides. Masking only changes what appears on
screen. Before writing private values in a Git checkout, Conductor checks
that Git ignores the file and does not already track it. Making a value
private cannot remove it from Git history.

## Linking And Unlinking

When publishing a collection or environment, Conductor shares each private
variable name with a `null` placeholder, including disabled variables. Only
values marked public go in the shared file. Entirely private environments
stay local, including their names and keys. Making a public value private
leaves a placeholder. Adding a local variable after linking writes only to
the ignored file.

Conductor [extracts inline credentials](../../src-tauri/src/commands/collections/repository/credentials.rs)
from structured auth and recognized headers into local collection variables.
Shared files use references. Review URLs, bodies, scripts and custom headers
separately because they can still contain secrets. A change to the reviewed
content requires a fresh review. Conductor leaves commits and pushes to you.

Linked [Postman exports](../../src-tauri/src/commands/collections/export.rs)
include public defaults and required key names but omit local overrides and
private environments. **Unlinking changes that boundary.** It keeps the last
loaded requests and effective values as a local collection, so subsequent
exports can include private values.

Unlinking leaves files in place by default. Explicit deletion refreshes and
saves the collection locally before removing all of `.conductor/`, including
ignored files. Removing a link from the device drops only the link and cache.

## Request And Folder Identity

UUIDs identify requests and folders across renames and moves. The manifest
records folder parent IDs. Only `requests/root.json` omits `folderId`, so
moving a folder in the tree need not move its file.

Readable request keys stay stable after the first real name. If a merge gives
two distinct UUIDs the same key, Conductor shows both requests and reports the
collision. The next [group save](../../src-tauri/src/commands/collections/repository/group.rs)
assigns distinct keys and preserves untouched entries byte for byte.

## Writes And Recovery

[Repository writers](../../src-tauri/src/commands/collections/repository/mod.rs)
serialize edits per root. On Unix an advisory directory lock also coordinates
processes. Each replacement checks the original bytes for concurrent edits
and syncs a temporary file before installing it atomically.

A request move writes the destination with a higher `moveGeneration` before
removing the source. If both copies survive, refresh displays the highest
generation, preserves both files and [blocks saves](../../src-tauri/src/commands/collections/repository/request_save.rs)
to that UUID until the conflict is resolved. Folder deletion keeps recovery
links through the final directory sync and cache commit.

Publication installs the shared directory with one rename, then writes private
values and links the cache. A retry recognizes the installed manifest UUID
and fills only missing local keys.

## Refresh And Conflicts

Startup reads the [SQLite cache](../../src-tauri/src/commands/collections/repository/cache.rs).
Refresh checks paths and metadata first and reads no file contents when
nothing changed. An unreadable manifest leaves the last good cache intact.
A broken request group keeps its cached requests while valid groups refresh.
Open drafts retain their original revision so external edits remain detectable.

If a branch lacks the selected environment, Conductor remembers the selection
and blocks Send and resolved cURL until the environment returns or the user
chooses another. An unreadable private file also blocks both actions to avoid
using stale credentials.
