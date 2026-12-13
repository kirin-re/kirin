# 0005: Permissions

**Status:** Draft. The `extensions` branch has one permission, `edit-project`, a prompt before the first run that needs it, and grants stored in the preferences.

## Summary

Reading the program needs no permission. Anything with an effect outside the run, such as changing the project, needs a permission. An extension declares the permissions it may use in its manifest, and Kirin asks the user before the first run that would need one. The user can grant the permissions or run the command without them. A call that needs a missing permission returns `error.denied` instead of trapping, so an extension can degrade gracefully.

## Permissions

Permissions are coarse and named for their effect, so that a user can understand the prompt without knowing the API:

| Permission | Allows | Sections |
| --- | --- | --- |
| `edit-project` | Changing names, comments, functions, types, and other knowledge of the project, and storing data in it. Every change of one run is one undo step. | `annotations` setters, project and address `storage`, and the setters of later sections |

Expected later permissions:

| Permission | Allows |
| --- | --- |
| `run-in-background` | Running on events, without the user starting a command (events part). |

Some capabilities are deliberately not permissions:

- **Files.** An extension never gets standing access to the file system. It asks the user to choose a file through `dialogs` (0009), and Kirin passes the content of that one file.
- **Network.** There is no network access. If it is ever added, it will be a permission per host name, shown in the manifest.
- **Its own storage.** Data that an extension keeps for itself in the user scope needs no permission. Storage in the project needs `edit-project`, because it changes the project file (0012).

## Declaring and granting

1. The manifest lists the permissions the extension may use. Kirin denies a permission that is missing from the list even if the user would grant it, so the manifest is an upper bound that Kirin can show before the extension ever runs.
2. Before running a command, Kirin compares the declared permissions with the grants of that extension ID. If any are missing, it asks: **Allow** grants them and runs; **Run without** runs with the current grants.
3. Grants are stored in the preferences, keyed by extension ID. A new version of the extension that declares an additional permission causes a prompt for that permission only.
4. The user reviews and revokes grants in the Extensions window (0010).

### Why grants are not per command

A prompt per command would show the same question many times for one extension, and users stop reading prompts they see often. The unit of trust is the extension, and the prompt names it.

## Enforcement

Permissions are enforced in Kirin's service layer, not in the host or the extension. The host passes every call through, and the service of each section checks the run's grants before it stages an effect. This keeps enforcement in one place for every front end (0001), including front ends that do not run WebAssembly.

## Open questions

1. Grants are keyed by extension ID, which an extension chooses. Another component that claims the same ID inherits the grants. Pinning grants to a hash of the component would re-prompt on every update. Pinning them to a signing key needs a signing scheme. Is the ID enough until extensions are distributed through a catalog?
2. Should the prompt also list what the extension does (its description), or would the extra text make it less likely to be read?
