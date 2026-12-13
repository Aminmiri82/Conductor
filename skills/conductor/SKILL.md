---
name: conductor
description: Create and edit .conductor/ JSON collections for the Conductor API client.
---

Edit the project's `.conductor/` files directly. Check `conductorFormat: 2` first. Leave SQLite to Conductor. For new collections, adapt the [example](assets/example/.conductor/) with fresh IDs and its `.gitignore`.

## Requests

- Give each new collection, folder and request a lowercase hyphenated UUID. Preserve IDs and request keys on rename.
- Define folders in `collection.json` under `folders`. Use `parentId` for nesting.
- Add requests to the `requests` object using keys like `get-user`. Each needs `id`, `name`, `method` and `url`. Omit `auth` to inherit.
- Use `requests/root.json` for top-level requests. For folders, find the group by `folderId`, regardless of filename. Keep one group per folder.
- To move a request, increment `moveGeneration` (default 0), write the destination first, then remove the unchanged source. Verify the ID occurs once.

## Variables

`variables/collection/collection.json` and `variables/environments/<name>.json` map keys to public strings or `null` for required secrets. Use references like `{{token}}`. Never put secrets in shared files.

Sibling `*.local.json` files override individual keys. Local `null` blocks fallback. Access only when needed. In Git, verify they're ignored and untracked before writing.

Preserve unrelated edits. Check for concurrent changes, duplicate keys or IDs, and missing folder references. Consult [schemas](schemas/) as needed. Conductor refreshes the active folder automatically. Only send requests when asked.
