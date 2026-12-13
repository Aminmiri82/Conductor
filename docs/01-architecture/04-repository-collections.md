---
title: Collections In Linked Folders
description: How Conductor follows folder edits, keeps private overrides local, and recovers from interrupted saves.
---

Conductor, text editors and agents can all edit a linked folder. The files in
`.conductor/` are the source of truth. Git is optional. Each linked folder has
its own cache and app-side IDs in the device database.

## File Layout

```text
.conductor/
  .gitignore
  collection.json
  requests/                 root.json, users.json
  variables/collection/     collection.json, collection.local.json
  variables/environments/   dev.json, dev.local.json, prod.local.json
```

The [manifest](../../src-tauri/src/commands/collections/repository/files/format.rs)
at the root holds the collection UUID, folders and auth. Conductor only reads
`conductorFormat: 2`. Commit the generated `.gitignore` with the shared files.
It excludes `*.local.json`, temporary files and recovery links.

The [Conductor skill](../../skills/conductor/SKILL.md) includes the JSON
schemas and a working example. Right-click a linked request to reveal its
group file or copy its absolute path. Requests in one folder share a file.

## Data Flow

```mermaid
flowchart TD
    R[Root manifest and request groups] --> C[Checkout SQLite cache]
    V[Collection defaults] --> M[Merge each scope by key]
    E[Environment defaults] --> M
    L[Ignored local files] -->|Local key wins| M
    M --> C
    C --> U[Sidebar and editors]
    U -->|Save via Rust| W[Checked file writes]
    W -->|Request or folder| R
    W -->|Ordinary variable edit| L
    W -->|Reviewed publication| V
    W -->|Reviewed publication| E
    C --> S[Resolve selected environment then collection]
    G[Device globals] -->|Last fallback| S
    S --> T[Send or resolved cURL]
```

## Variables And Secrets

[Variable files](../../src-tauri/src/commands/collections/repository/values/mod.rs)
pair by filename. Both files use the same key-to-value layout. The local
entry wins whenever the key exists, including when its value is `null`.
Only removing the override restores the public default.

| Key | `dev.json` | `dev.local.json` | Effective value |
| --- | --- | --- | --- |
| host | `"team"` | `"localhost"` | `"localhost"` |
| region | `"west"` | absent | `"west"` |
| token | `null` | `"mine"` | `"mine"` |
| account | `"demo"` | `null` | Missing, blocks fallback |

A shared `null` requires a private value. Refresh fills missing keys with
blank local entries. [Resolution](../../src-tauri/src/commands/variables.rs)
prefers the selected environment, then the collection, then device globals.
An empty or disabled required value blocks fallback to a lower scope.

[Making an environment private](../../src-tauri/src/commands/collections/repository/values/private.rs)
saves the merged values locally before removing the shared file. Filled,
enabled secrets become strings. Missing requirements become `null`.
Disabled values can use an object to retain the value and enabled state.
A disabled requirement keeps its fallback protection. Older objects with
`sensitive` or `required` remain readable.

Use lowercase letters, digits and hyphens for environment filenames.
The filename supplies the name. For example, entering `Team Dev` creates
`team-dev.json` or `team-dev.local.json` and displays `team-dev`. Conductor
adds a numeric suffix to new names that collide. An in-app rename moves
both files together and refuses to overwrite either destination.

The checkout remembers each path across branch switches. If you rename
files outside Conductor, move both siblings together and select the new
environment again. The JSON contains only variables.

**Delete** removes both files for that environment. A branch switch that
removes only the shared file leaves the private file intact. It appears as a
private environment until the shared file returns.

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

Conductor [extracts inline credentials](../../src-tauri/src/commands/collections/repository/linking/credentials.rs)
from structured auth and recognized headers into local collection variables.
Shared files use references. Review URLs, bodies, scripts and custom headers
separately because they can still contain secrets. A change to the reviewed
content requires a fresh review. Conductor leaves commits and pushes to you.

Linked [Postman exports](../../src-tauri/src/commands/collections/export.rs)
include public defaults and required key names but omit local overrides and
private environments. **Unlinking changes that boundary.** The new local
collection includes effective values, so exports can include private values.

Unlinking normally leaves files in place and refreshes the local copy first.
If the folder is missing, Conductor keeps the last loaded copy. Explicit
deletion refreshes and saves the collection locally before removing all of
`.conductor/`, including ignored files. Removing a link from the device drops
only the link and cache.

## Request And Folder Identity

UUIDs identify requests and folders across renames and moves. The manifest
records folder parent IDs. Only `requests/root.json` omits `folderId`, so
moving a folder in the tree need not move its file.

Readable request keys stay stable after the first real name. If a merge gives
two distinct UUIDs the same key, Conductor shows both requests and reports the
collision. The next [group save](../../src-tauri/src/commands/collections/repository/files/group.rs)
assigns distinct keys and preserves untouched entries byte for byte.

## Writes And Recovery

[Repository writers](../../src-tauri/src/commands/collections/repository/mod.rs)
serialize edits per root. On Unix an advisory directory lock also coordinates
processes. Each replacement checks the original bytes for concurrent edits
and syncs a temporary file before installing it atomically.

The [write batch](../../src-tauri/src/commands/collections/repository/files/writes.rs)
installs request, tree and variable edits before committing SQLite. Script
writes and reviewed sharing use the same recovery rules. When a variable
moves between scopes, the destination is saved first. If removing the source
fails, both copies can remain. For other edits, if a later write,
directory sync or cache commit fails, it tries to restore the previous bytes in
reverse order. It stops if the current bytes differ from what it installed.
Check the reported paths and refresh before retrying. A crash can still leave
files ahead of the cache.

A request move writes the destination with a higher `moveGeneration` before
removing the source. If both copies survive, refresh displays the highest
generation, preserves both files and [blocks saves](../../src-tauri/src/commands/collections/repository/editing/request_save.rs)
to that UUID until the conflict is resolved. Folder deletion keeps recovery
links through the final directory sync and cache commit.

Publication installs the shared directory with one rename, then writes private
values and links the cache. A retry recognizes the installed manifest UUID
and fills only missing local keys.

## Refresh And Conflicts

### Live Folder Updates

After the first paint, [the workspace](../../src/features/workspace/useFolderUpdates.ts)
subscribes to the active linked folder and refreshes. Switching collections
releases the old watch. The [native watcher](../../src-tauri/src/commands/collections/repository/sync/live.rs)
watches `.conductor/` recursively. While that directory is missing it
watches its parent without descending into unrelated directories, then
reattaches when `.conductor/` returns. It groups notifications over 50 ms
and sends the collection ID to the workspace. Idle watches have no polling
timer. Focus and manual refresh still check all linked folders.

Send waits for a refresh already in progress. A save can reach disk before
the OS delivers its notification, so Send can still use the displayed
state during that interval. Private variable files have separate freshness
checks. A notification never overwrites an unsaved request draft.

### Cached Data And Drafts

Startup reads the [SQLite cache](../../src-tauri/src/commands/collections/repository/cache/mod.rs).
[Refresh](../../src-tauri/src/commands/collections/repository/sync/snapshot.rs)
checks paths and metadata first and skips file contents when nothing changed.

The cache stores metadata per file. A single edit in a healthy folder takes
the [incremental path](../../src-tauri/src/commands/collections/repository/sync/incremental.rs).
Rust reads the affected request group or the variable scope and its sibling.
It checks request membership, private file protection and the final folder
snapshot before committing. A URL or body edit updates affected tabs without
fetching the sidebar tree.

```mermaid
flowchart TD
    A[Watch event, focus or refresh] --> B{Compare folder metadata}
    B -->|Unchanged| C[Deliver pending changes]
    B -->|Single eligible edit| D[Read one group or scope]
    B -->|Other changes or previous issues| E[Scan all groups and scopes]
    D -->|Ambiguous or changed again| E
    D -->|Verified| F[Commit cache and snapshot together]
    E --> F
    F --> C
    C --> G[Reload clean tabs and flag conflicting drafts]
```

[Full reconciliation](../../src-tauri/src/commands/collections/repository/sync/scan.rs)
handles moves, added or removed files, duplicate IDs and invalid JSON.
An unreadable manifest leaves the last good cache intact.
A broken request group keeps its cached requests while valid groups refresh.
Open drafts retain their original revision so external edits remain detectable.

If a branch lacks the selected environment, Conductor remembers the selection
and blocks Send and resolved cURL until the environment returns or the user
chooses another. An unreadable private file also blocks both actions to avoid
using stale credentials.
