---
title: Repository Collections
description: Share request definitions and public defaults through Git while keeping credentials in ignored local files.
---

A team can keep one collection in its repository. Conductor or a text editor
can edit the shared files, and Git carries them across clones and branches.

## First Request From A Fresh Clone

After you open the collection, the directory includes your ignored local file.

```text
.conductor/
  .gitignore
  collection.json
  requests/
    root.json
    users.json
  variables/
    collection/
      collection.json
      collection.local.json
    environments/
      example.json
      local.json
      local.local.json
      prod.local.json
```

Open the repository root or its `.conductor` directory with **Open from
repository…**. This example uses a local server that accepts
`GET /health`. The team commits the following manifest, request, environment,
and ignore rules.

`collection.json` identifies the collection and holds folders and auth.

```json
{
  "conductorFormat": 2,
  "id": "cc09ff96-52a8-411a-9c1b-188801196f11",
  "name": "Example API"
}
```

`requests/root.json` holds requests at the collection root.

```json
{
  "requests": {
    "health": {
      "id": "086a9364-27c9-4cde-9b84-4d3682946aae",
      "name": "Health",
      "method": "GET",
      "url": "{{baseUrl}}/health",
      "auth": { "authType": "bearer", "token": "{{token}}" }
    }
  }
}
```

## Paired Variable Files

Each scope has a shared file and an optional local file. Only the filename
determines which one Conductor writes. A collection always uses
`variables/collection/collection.json` and `variables/collection/collection.local.json`.
For example, the shared file can contain `{ "apiVersion": "v1" }`.

Environments live directly under `variables/environments/`. Use lowercase
letters, digits and hyphens in a filename. Save the file in an editor and
focus Conductor to refresh it.

| Files | Result |
| --- | --- |
| `example.json` | Shared template |
| `local.json` and `local.local.json` | Shared defaults with personal overrides |
| `prod.local.json` | Private environment excluded from Git and Postman exports |

For the Health request above, create `variables/environments/local.json`.

```json
{
  "baseUrl": "http://127.0.0.1:18766",
  "token": null
}
```

A string sets a shared default. A `null` declares a required secret.
Conductor creates a blank entry for each missing secret in the matching
`local.local.json` on link, declaration or refresh. Existing entries stay
intact. A missing secret blocks fallback to a variable of the same name.
Fill the token in locally, select **local**, then send **Health**.

```json
{
  "token": "your-local-token"
}
```

Local strings override the corresponding public defaults. An object can
also set `"enabled": false`. Private copies of required variables can carry
`"required": true` so an empty or disabled value still blocks fallback.
This flag in a private file never publishes the key. Environment variables
override collection variables, which override device globals. Globals never
enter repository files.

**Public** means readable by everyone with access to the repository once
committed. **Private** means stored in an ignored file in this checkout.
The eye button only changes the display on this device. It cannot change
visibility, create an override, change the resolved value or affect export.
Existing `sensitive` metadata and required secrets provide initial masking
defaults. [Display preferences](../../src/features/variables/variableMasks.ts)
contain keys and flags, never values.

The filename supplies the default display name. Conductor can write
`$name` for a display name and `$id` for a shared environment's UUID.
These keys are reserved. Neither is required when writing a file by hand.
Renaming in the app keeps filenames stable. When renaming on disk, move
both files together. A local file left behind becomes a private environment.
A matching shared file on another branch pairs with it again.

## Editing And Sharing

Open **Settings → Variables** or use **Set up values** from the collection.
Both variable editors autosave ordinary edits. Repository edits go into
private files. **Use public value** removes an override. **Edit public value**
changes the public default. **Declare required secret** adds a public key
with a null value. **Make public** lets you review the value and destination
before removing the override. You can publish a credential or replace an
existing default after confirmation. A changed value requires fresh approval.
Removing the last override deletes the paired private file. An empty
standalone private file still defines an environment.

**New environment** and **Duplicate environment** default to private.
Duplicate a shared example as **local** for a personal copy of the current
values. A shared duplicate keeps public defaults and local overrides separate.
A private source always duplicates privately.

**Make private** saves effective values to the local file before deleting the
shared file. Committing the deletion removes it for teammates. Earlier commits
and other copies still contain anything previously shared. **Make public** on
a private environment publishes its name and only the checked values. Leave
everything unchecked to share an empty template. Checked values become readable and enabled, even if they were masked or disabled. Use separate service permissions and credentials for production.

## Git And Publication

Commit `.conductor/.gitignore` with these rules. Conductor adds missing rules
on setup or refresh. Only the first rule matches variable files. The others
cover temporary files and recovery links.

```gitignore
*.local.json
.local.json-*.tmp
.conductor-*.tmp
.*.conductor-deleted-*.tmp
```

Conductor verifies that the local file is ignored and untracked before
writing. It blocks private writes if `.conductor` is itself a Git checkout.
It syncs new private bytes outside the Git working tree and installs them
atomically. Share private values through a password manager when needed.
Structured auth fields and recognized credential headers require variable
references in the shared files. Before committing, review free-form fields
such as URLs, bodies, and scripts, as well as custom or unrecognized headers.
Conductor strips file upload paths.

Publish stages its files in a sibling directory so it can install the
collection with one rename. The staging directory writes its own ignore
rules before placing collection files there.

In **Settings → Collections**, choose **Link to repository** and a folder
without a collection. **Link this collection** keeps the same collection
in the sidebar. **Link a copy** leaves the original intact.
It [replaces inline credentials](../../src-tauri/src/commands/collections/repository/credentials.rs)
in collection, folder and request auth and recognized headers with required
collection variables. Only their names appear in the preview. The values go
into `variables/collection/collection.local.json`. Existing variable references stay in place.
For a credential such as `Custom {{token}}`, the copy stores the prefix
(including the space) locally and uses two adjacent references. The original
`{{token}}` still follows the selected environment. Each referenced variable
is treated as a secret in the collection and its environments.

Existing environments and ordinary values start private. Choose **Public**
for an environment to include its name. For each enabled value choose
**Public** or **Private**. Mark a private key **Required** to publish just its
name and a null placeholder. Disabled values stay private. Review destination
files and confirm any recognized credentials you deliberately make public.
A [publication revision](../../src-tauri/src/commands/collections/repository/values.rs)
binds the review to the source content. Conductor writes files and leaves
commits and pushes to you.

Linked Postman exports include public defaults and required key names.
Private environments and overrides stay out. Ordinary collections export
their stored variables, including private values after unlinking.

## Request And Folder Identity

The manifest defines folders by UUID and optional parent ID. A folder request
file carries its `folderId` and can live at a nested path such as
`requests/users/admin.json`. Conductor derives readable keys and paths from
the first real name. Placeholder requests and populated placeholder folders
use unique temporary keys until their first rename. Later renames preserve
the readable key. A request move preserves its UUID and uses its existing key or a numeric
suffix if that key is taken. Edits preserve the bytes of untouched request
entries. If a merge gives two request UUIDs the same key, refresh shows both
requests and reports the collision. The next save in that group assigns
distinct keys.

Only `conductorFormat: 2` is supported. Each linked checkout has its own
SQLite cache and app-side IDs. **Unlink from repository** keeps the last loaded
requests and effective values as a local collection, even offline. Local
exports can include private values. By default all repository files stay in
place. **Also delete the .conductor folder** refreshes the collection and
saves it locally before permanently removing the entire folder, including
ignored files. Committing that deletion removes shared files for teammates.
**Remove from this device** removes only the cache and link.

When you have unsaved request drafts, Conductor asks before discarding them
as part of switching, importing, creating, or opening a collection. This
applies to local and linked collections.

## Write Order And Refresh

Each replacement compares the current bytes against the bytes read for the
edit. It syncs a temporary file before installing it. Conductor serializes
writers for a root. On Unix, an advisory directory lock also coordinates
separate Conductor processes using that worktree, and Conductor syncs
affected directories between dependent edits and before reporting success.

| Operation | Write order |
| --- | --- |
| Save, rename, add, or delete a request within one group | Replace that group. |
| Move a request between groups | Write the destination with an incremented `moveGeneration`, then remove the source copy. |
| Add a folder | Add its manifest definition, then write the group if it has a real name or contains requests. |
| Give a populated placeholder folder its first name | Copy the group to its named path, update the manifest, then remove the old path. |
| Delete a folder tree | Create recovery links for the affected groups, remove the groups, then remove the folder definitions from the manifest. Restore from the links if a later step fails. |
| Move an existing folder or edit collection or folder auth | Replace the manifest. Group paths and folder IDs stay stable. |
| Create, rename, or delete an environment | Edit the corresponding file. Removing a shared file leaves any local file private. |
| Duplicate an environment with local overrides or import local environment values | Write the local file under the allocated stem, then the shared file. |
| Make a local value shared | Write the shared default first, then remove the matching local override. If cleanup fails, review the override before using **Use public value**. |
| Edit or reset linked variables, including a test-script batch | Replace each affected private file once. |
| Transfer a variable between repositories or into or out of global scope | Write or commit the destination before removing the source. |
| Publish a copy | Validate a staged shared directory and install it with one rename. Then copy private values to the ignored files and link the cache. A retry recognizes the installed manifest ID, fills missing local keys, and finishes linking. |

The first screen reads the SQLite cache. A refresh checks file paths and
metadata before reading contents. Git changes and hand-edits are reflected
on refresh. An unchanged refresh reads no file contents.

If an interrupted move leaves both copies, refresh takes the highest
`moveGeneration`. For ties, a named folder path takes precedence over a
placeholder path, then the lexically first path wins. Refresh reports the
other copies and preserves their bytes so the user can inspect them and
remove the duplicates. Requests with duplicate IDs are blocked from saving
until the duplicate is resolved.

An unreadable manifest keeps the last good cache. An unreadable request group
retains its last good requests, and bad filenames are reported by path while
other files refresh. Unknown auth and header fields report the offending field.
An open draft keeps its original revision. If the request disappeared, recover
the draft before sending or copying cURL with resolved values. Use **Compare changes** to review a modified request, reload it, save the
draft as a new request at the root or overwrite the reviewed revision.

Linking and unlinking remap the active environment. A branch that lacks the
selected environment leaves the preference intact and blocks Send and
resolved cURL until the environment returns or you explicitly choose another
option. Hand-authored environments without `$id` recover their identity by
checkout path. An unreadable private file blocks using stale credentials for
both Send and resolved cURL. A refresh triggered by either action or by a
private environment edit saves its changes with the cache until the next
workspace refresh can deliver them.

The format and file operations live in
[repository commands](../../src-tauri/src/commands/collections/repository/mod.rs).
The [linked variable code](../../src-tauri/src/commands/collections/repository/values.rs)
rebuilds the SQLite variable cache from the shared files, matching overrides,
and [private environments](../../src-tauri/src/commands/collections/repository/values/private.rs).
