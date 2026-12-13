# 0012: Settings and storage

**Status:** Draft. Not built.

## Summary

Extensions keep two kinds of state:

- **Settings** are values the user chooses, such as a threshold or a naming style. The extension declares them in its manifest, Kirin shows them on a page of its own in Preferences, and the extension reads them.
- **Storage** is data the extension writes for itself, such as a cache, a list of findings, or the result of an earlier run. It can be kept per user, per project, or per address.

Neither needs code in Kirin that is specific to one extension. Settings pages are generated from the declaration, and storage uses stores that Kirin already has.

## Settings

### In the manifest

```wit
record setting {
    /// Unique within the extension, such as `min-length`.
    key: string,
    label: string,
    /// One sentence that Preferences shows under the label.
    description: string,
    kind: setting-kind,
}

variant setting-kind {
    toggle(bool),
    number(number-setting),
    text(string),
    choice(choice-setting),
}

record number-setting { default: s64, min: s64, max: s64 }
record choice-setting { default: string, options: list<choice-option> }
record choice-option { value: string, label: string }
```

The manifest gains `settings: list<setting>`. The default is part of each kind, so every setting always has a value.

### In Preferences

Kirin adds an Extensions group to the Preferences sidebar, with one page for each loaded extension that declares settings. The page has the extension's name and description as its heading, then one row per setting, built from the same field components as the forms of 0009 and the panels of 0011. Changes apply immediately, as on Kirin's own pages.

Values are stored in `preferences.json` under `extension_settings`, keyed by extension ID and then by setting key. When the manifest changes, a stored value that no longer fits its setting (the key is gone, the kind changed, or a number is out of range) is replaced by the default, and Kirin logs that it did so.

### Reading settings

```wit
interface settings {
    variant setting-value { toggle(bool), number(s64), text(string), choice(string) }

    /// Returns the value of the setting `key` of this extension.
    get: func(key: string) -> option<setting-value>;
}
```

`get` returns `none` only for a key that the manifest does not declare. Settings can be read during a command run and during a panel event. An extension cannot change its own settings. The user is the only one who changes them, so Preferences always shows what the user chose.

## Storage

```wit
interface storage {
    use common.{address, error};

    /// Where a stored value is kept.
    enum scope {
        /// Kirin's data folder, for this user. It is the same for every project.
        user,
        /// The project file. It travels with the project.
        project,
    }

    get: func(scope: scope, key: string) -> option<string>;
    set: func(scope: scope, key: string, value: string) -> result<_, error>;
    remove: func(scope: scope, key: string) -> result<_, error>;
    /// Returns the keys that start with `prefix`, in order, after `start`.
    keys: func(scope: scope, prefix: string, start: string, limit: u32) -> list<string>;

    /// Returns the value of `key` at `address`.
    address-data: func(address: address, key: string) -> option<string>;
    /// Sets the value of `key` at `address`, or removes it if `value` is empty.
    set-address-data: func(address: address, key: string, value: string) -> result<_, error>;
    /// Returns the addresses that have a value for `key`, in order, starting at `start`.
    addresses-with: func(key: string, start: address, limit: u32) -> list<address>;
}
```

Values are strings. An extension that stores structured data serializes it, usually as JSON, which keeps the project file readable.

Every write is staged with the run's other edits and applied only when the command succeeds (0007), so a failed run leaves no partial state behind.

### User scope

Kirin stores user values in `extensions/<extension id>/storage.json` in its data folder. No permission is needed, because the data belongs to the extension and affects nothing else. The values of one extension are limited to 64 MiB.

### Project scope

Kirin stores project values in the project's `extension_data` table, under the namespace `extension.<extension id>`. The table already exists. Kirin uses it for its own payloads under `kirin.` namespaces, such as `kirin.analysis`, and writes to it are not undo steps. Writing project values needs `edit-project`, because they change the project file and mark the project unsaved. The values of one extension in one project are limited to 16 MiB.

Extension IDs that start with `kirin.` are refused, so an extension's namespace can never collide with Kirin's.

### Address data

Address data is stored as assertions, like names and comments, under the property `extension.<extension id>.<key>` with the origin `Origin::Extension(id)`. It is part of the run's undo step, and undoing the run removes it. The project file already accepts any property name and the `extension` origin. Writing address data needs `edit-project`.

Address data is for values that belong to one address and should follow the user's edits, such as "this function was checked by the extension". Data about the whole program belongs in project scope.

## Changes to Kirin

- **Preferences pages.** The page list is written out in `windows/preferences/mod.rs`. It becomes a registry of pages, each with an ID, a title, and a view, so that Kirin's own pages and extension pages are listed the same way, and an extension's page disappears when the extension is disabled (0010).
- **Preferences.** `Preferences` gains `extension_settings`, with the validation against the manifest described above.
- **Knowledge.** `Property` is a closed enum of the three annotation kinds. Address data needs a property kind whose name is built from the extension ID and key, staged and committed through the two-step edits of 0007.
- **Project data.** `kirin_app::project` reads and writes `extension_data` for Kirin's own namespaces today. The storage service uses the same path for `extension.` namespaces.

## Open questions

1. Should settings have a project scope too, with values stored in the project and shown in a project settings dialog? Project storage covers the cases known so far.
2. Should an extension be able to provide a fully custom settings page, built from the `ui` components of 0011, for settings that a declaration cannot describe, such as a list of rules? That needs the resident host.
3. Should Kirin show how much storage each extension uses in the Extensions window (0010), with a way to clear it?
