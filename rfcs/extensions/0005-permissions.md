# 0005: Permissions

**Status:** Draft. The `extensions` branch has `edit-project`, RFC 0015 capability grants, and grants stored in preferences. Enable-time approval and the `run-in-background` / `manage-projects` permissions are specified here and in 0016.

## Summary

Reading the program needs no permission. Anything with an effect outside the run—such as changing the project, running in the background, opening projects from disk, or using scoped network/filesystem capabilities—needs user approval. An extension declares the permissions and capabilities it may use in its manifest, and Kirin asks the user to review and approve them **when the extension is first enabled** (rather than waiting until the first command run). A call that needs a missing permission returns `error.denied` instead of trapping so an extension can degrade gracefully.

## Permissions

Permissions are coarse and named for their effect so that a user can understand the prompt without knowing the API:

| Permission | Allows | Sections |
| --- | --- | --- |
| `edit-project` | Changing names, comments, functions, types, and other knowledge of the project, and storing data in it. Every change of one run or transaction is one undo step. | `annotations` setters, project and address `storage`, `transactions`, and the setters of later interfaces |
| `run-in-background` | Auto-starting a per-workspace background service on workspace or program open and subscribing to workspace/program events (0016). | `service` export |
| `manage-projects` | Opening, creating, and importing projects from files on the user's computer (0016). Because loaded binaries can be read via `program::read-bytes`, the prompt states plainly that the extension can load files from disk. | `workspace` |

Some capabilities are deliberately not permissions:

- **Unrestricted files.** An extension never gets unrestricted access to the file system. One-off files use `dialogs` (0009), and standing access is limited to user-configured `directory` preferences mounted at `/kirin/<key>` (0015).
- **Unrestricted network.** An extension never gets unrestricted network access. Outbound HTTP and raw TCP/UDP are strictly scoped to approved hosts/endpoints declared in `manifest.capabilities` or configured via `url` preferences (0015).
- **Its own storage.** Data that an extension keeps for itself in the user scope needs no permission. Storage in the project needs `edit-project`, because it changes the project file (0012).

## Declaring and granting

1. The manifest lists the permissions and fixed network capabilities the extension may use. Kirin denies a permission or capability that is missing from the manifest even if the user previously granted it, so the manifest is a strict upper bound that Kirin can show before the extension ever runs.
2. **Approval on first enable:**
   - Extensions that declare **no** permissions or capabilities can be enabled immediately without a prompt.
   - Newly discovered or newly installed extensions that declare permissions or capabilities remain **disabled (pending approval)** until the user enables them. When the user clicks **Enable** (or installs via **Install…** in 0010), Kirin shows a single read-only review prompt listing all declared permissions and capabilities. **Approve & Enable** stores the grant and enables the extension (starting its service if it declares one); **Cancel** leaves it disabled.
   - Because background services (0016) start automatically without a user-invoked command, enable-time approval guarantees the user has explicitly consented before any background code runs.
3. Grants are stored in preferences keyed by extension ID, together with the file name and SHA-256 hash of the component when the grant was made:
   - If a **different file name** claims an already-granted ID, Kirin treats the grants as unconfirmed and requires re-approval before enabling so one `.wasm` file cannot silently impersonate another.
   - If the **same file** is updated in place (new SHA-256) without adding new permissions or capabilities, existing grants stay active to avoid prompt fatigue during upgrades, and the Extensions window marks the extension as updated since its permissions were granted (0010).
   - If an updated extension declares **additional** permissions or capabilities (or upgrades a `directory` preference from `read` to `read-write`), the new permissions/capabilities are withheld until the user reviews and approves them in the Extensions window (or on next enable/run).
4. The user reviews and revokes grants at any time in the Extensions window (0010). Revoking `run-in-background` stops the extension's background service immediately.

### Why grants are at enable time (and not per command)

A prompt per command would show the same question many times for one extension, and users stop reading prompts they see often. Deferring approval until first command run also breaks down for background services that have no triggering command. Reviewing permissions once when enabling the extension makes the unit of trust clear and keeps runtime execution predictable.

## Enforcement

Permissions are enforced in Kirin's service layer, not in the host or the extension. Effective permissions are computed as the **intersection of `manifest.permissions` and the user's stored grants**, and checked before staging any effect. This keeps enforcement in one place for every front end (0001), including front ends that do not run WebAssembly.

## Open questions

1. Once extensions are distributed through a catalog with signing keys (0010), should grants be pinned to the publisher's signing key instead of `(extension ID, file name)`?
2. Should the enable-time prompt also list what the extension does (its description), or would the extra text make it less likely to be read?
