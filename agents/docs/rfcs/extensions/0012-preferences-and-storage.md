# 0012: Preferences and storage

**Status:** Draft. Not built.

## Summary

Extensions keep two kinds of state:

- **Preferences** are values the user chooses, such as a threshold or a naming style. The extension declares them in its manifest, Kirin shows them on a page of its own in Preferences, and the extension reads them.
- **Storage** is data the extension writes for itself, such as a cache, a list of findings, or the result of an earlier run. It can be kept per user, per project, or per address.

Neither needs code in Kirin that is specific to one extension. Preferences pages are generated from the declaration, and storage uses stores that Kirin already has.

## Preferences

### In the manifest

```wit
record preference {
    /// Unique within the extension, such as `min-length`.
    key: string,
    label: string,
    /// One sentence that Preferences shows under the label.
    description: string,
    kind: preference-kind,
}

variant preference-kind {
    toggle(bool),
    number(number-preference),
    decimal(decimal-preference),
    text(string),
    choice(choice-preference),
}

record number-preference {
    default: s64,
    min: option<s64>,
    max: option<s64>,
    step: option<u64>,
}

record decimal-preference {
    default: f64,
    min: option<f64>,
    max: option<f64>,
    step: option<f64>,
}

record choice-preference { default: string, options: list<choice-option> }
record choice-option { value: string, label: string }
```

The manifest gains `preferences: list<preference>`. The default is part of each kind, so every preference always has a value. (RFC 0015 extends `preference-kind` and `preference-value` with capability-backed `directory` and `url` variants.) Optional `min`, `max`, and `step` bounds avoid forcing artificial limits on numeric preferences, and `decimal` covers ratios and floating-point thresholds.

### In Preferences

Kirin adds an Extensions group to the Preferences sidebar, with one page for each loaded extension that declares preferences. The page has the extension's name and description as its heading, then one row per preference, built from the same field components as the forms of 0009 and the panels of 0011. Changes apply immediately, as on Kirin's own pages.

Values are stored in `preferences.json` under `extension_preferences`, keyed by extension ID and then by preference key. When the manifest changes, a stored value that no longer fits its preference (the key is gone, the kind changed, or a number is out of range) is replaced by the default, and Kirin logs that it did so.

### Reading preferences

```wit
interface preferences {
    variant preference-value {
        toggle(bool),
        number(s64),
        decimal(f64),
        text(string),
        choice(string),
    }

    /// Returns the value of the preference `key` of this extension.
    get: func(key: string) -> option<preference-value>;
}
```

`get` returns `none` only for a key that the manifest does not declare. Preferences can be read during a command run and during a panel event. An extension cannot change its own preferences. The user is the only one who changes them, so Preferences always shows what the user chose.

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

    /// Returns up to `limit` keys starting with `prefix` in lexicographical order, strictly after
    /// `after` (pass `""` for the first page).
    keys: func(scope: scope, prefix: string, after: string, limit: u32) -> list<string>;

    /// Returns the value of `key` at `address`.
    address-data: func(address: address, key: string) -> option<string>;
    /// Sets the value of `key` at `address`. Empty strings are stored as-is; use
    /// `remove-address-data` to delete a key.
    set-address-data: func(address: address, key: string, value: string) -> result<_, error>;
    /// Removes `key` at `address`.
    remove-address-data: func(address: address, key: string) -> result<_, error>;
    /// Returns up to `limit` addresses that have a value for `key` in ascending order, starting
    /// at or after `start`.
    addresses-with: func(key: string, start: address, limit: u32) -> list<address>;
}
```

Values are strings. An extension that stores structured data serializes it, usually as JSON, which keeps the project file readable. Using an explicit `remove-address-data` matches `set`/`remove` and lets extensions store empty-string marker flags without colliding with deletion.

Every write is staged with the run's other edits and applied only when the command succeeds (0007), so a failed run leaves no partial state behind.

### User scope

Kirin stores user values in `extensions/<extension id>/storage.json` in its data folder. Extension ID validation (0004) guarantees the ID cannot contain `..` or path separators. No permission is needed, because the data belongs to the extension and affects nothing else. The values of one extension are limited to 64 MiB. The Extensions window shows each extension's user-storage size with a **Clear storage** action (0010).

### Project scope

Kirin stores project values in the project's `extension_data` table, under the namespace `extension.<extension id>`. The table already exists. Kirin uses it for its own payloads under `kirin.` namespaces, such as `kirin.analysis`, and writes to it are not undo steps. Writing project values needs `edit-project`, because they change the project file and mark the project unsaved. The values of one extension in one project are limited to 16 MiB.

Extension IDs that are `kirin` or start with `kirin.` are refused (0004), so an extension's namespace can never collide with Kirin's.

### Address data

Address data is stored as assertions, like names and comments, under the property `extension.<extension id>.<key>` with the origin `Origin::Extension(id)`. It is part of the run's undo step, and undoing the run removes it. The project file already accepts any property name and the `extension` origin. Writing address data needs `edit-project`.

Address data is for values that belong to one address and should follow the user's edits, such as "this function was checked by the extension". Data about the whole program belongs in project scope.

## Changes to Kirin

- **Preferences pages.** The page list is written out in `windows/preferences/mod.rs`. It becomes a registry of pages, each with an ID, a title, and a view, so that Kirin's own pages and extension pages are listed the same way, and an extension's page disappears when the extension is disabled (0010).
- **Preferences.** `Preferences` gains `extension_preferences`, with the validation against the manifest described above.
- **Knowledge.** `Property` is a closed enum of the three annotation kinds. Address data needs a property kind whose name is built from the extension ID and key, staged and committed through the two-step edits of 0007.
- **Project data.** `kirin_app::project` reads and writes `extension_data` for Kirin's own namespaces today. The storage service uses the same path for `extension.` namespaces.

## Open questions

1. Should preferences have a project scope too, with values stored in the project and shown in a project preferences dialog? Project storage covers the cases known so far.
2. Should an extension be able to provide a fully custom Preferences page, built from the `ui` components of 0011, for preferences that a declaration cannot describe, such as a list of rules? That needs the lazy-resident host.
