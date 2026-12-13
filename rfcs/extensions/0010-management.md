# 0010: Installing and managing extensions

**Status:** Draft. The `extensions` branch reads the extension folder once at startup and logs extensions that fail to load. Release packages do not include the host.

## Summary

An extension is installed by placing its `.wasm` file in the extension folder. Startup discovery runs in parallel and reuses cached manifests for unchanged components (0001). An Extensions window lists the installed extensions, shows why one failed to load, and lets the user enable, disable, reload, clear storage, and revoke permissions without restarting Kirin.

## Installing

- The extension folder is `extensions` in Kirin's data folder (`~/.local/share/kirin/extensions` on Linux). Every `*.wasm` file in it is an extension.
- The Extensions window has **Install…**, which copies a chosen file into the folder, and **Open folder**.
- When two files declare the same extension ID, the first in order of file name loads, and the other is listed as failed.

An extension is a single component file. A package format with an icon, a readme, and translations can come later, if extensions need them.

## The Extensions window

| Column | Content |
| --- | --- |
| Name and version | From the manifest. |
| Status | Loaded, disabled, or failed with the reason. |
| Permissions | Declared permissions, with the granted ones checked, plus an indicator if the component's SHA-256 changed since permissions were granted (0005). Unchecking revokes the grant. |
| Contributions | The commands, menu items, panels, and preferences the extension adds. |
| Storage | Bytes used in user storage (0012), with a **Clear storage** action. |

Actions: **Enable** or **Disable**, **Reload**, **Clear storage**, **Remove** (deletes the file after confirming), and **Reload all**.

Disabled extensions are stored in the preferences by ID.

## Reloading

Reloading reads the extension's manifest again (bypassing the manifest cache) and replaces its contributions. To support this, every registry that takes contributions (commands in 0006, menus in 0008, panel kinds in 0011, Preferences pages in 0012) records the owner of each contribution and can remove all contributions of one owner. Kirin watches the extension folder and offers to reload when a file changes, which makes developing an extension quick.

A command of an extension that is reloaded while it runs finishes with the old component. Any resident host for the extension's open panels is restarted on reload.

## Packaging

Release packages ship `kirin-extension-host` next to `kirin-engine`:

- the GitHub release workflow (`.github/workflows/release.yml`) and `packaging/package.py`,
- the Flatpak manifest (`packaging/linux/re.kirin.Kirin.yml`),
- the Windows installer (`packaging/windows/kirin.wxs`),
- and the macOS application bundle.

## Open questions

1. Should Kirin offer a catalog of extensions? A catalog would allow updates and signed components (0005 open question 1), but it needs hosting and review.
2. Should projects record the extensions that changed them so that opening a project can say which extensions it was edited with?
