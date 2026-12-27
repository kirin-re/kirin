# 0010: Installing and managing extensions

**Status:** Draft. The `extensions` branch reads the extension folder at startup, shows the Extensions window, and supports capability review/revocation. Enable-time approval and background service controls are specified here and in 0005 / 0016.

## Summary

An extension is installed by placing its `.wasm` file in the extension folder. Startup discovery runs in parallel and reuses cached manifests for unchanged components (0001). An Extensions window lists the installed extensions, shows why one failed to load, and lets the user enable (approving permissions on first enable), disable, reload, stop running services, clear storage, and revoke permissions without restarting Kirin.

## Installing

- The extension folder is `extensions` in Kirin's data folder (`~/.local/share/kirin/extensions` on Linux). Every `*.wasm` file in it is an extension.
- The Extensions window has **Install…**, which copies a chosen file into the folder, and **Open folder**.
- When two files declare the same extension ID, the first in order of file name loads, and the other is listed as failed.
- Newly discovered extensions that declare any permissions or capabilities start **disabled (pending approval)** until the user enables them and approves their grants (0005). When installing via **Install…**, Kirin immediately offers the approval prompt so the user can approve and enable in one flow.

An extension is a single component file. A package format with an icon, a readme, and translations can come later, if extensions need them.

## The Extensions window

| Column | Content |
| --- | --- |
| Name and version | From the manifest. |
| Status | Loaded, running service, disabled, pending approval, or failed with the reason. |
| Permissions & capabilities | Declared permissions and RFC 0015 network/directory capabilities, with granted ones shown, plus an indicator if the component's SHA-256 changed since permissions were granted (0005). Users can approve pending grants or revoke existing ones. |
| Contributions | The commands, menu items, panels, preferences, and background service trigger the extension adds. |
| Storage | Bytes used in user storage (0012), with a **Clear storage** action. |

Actions: **Enable** (with approval prompt when grants are missing) or **Disable**, **Stop service** / **Restart**, **Reload**, **Clear storage**, **Remove** (deletes the file after confirming), and **Reload all**.

Disabled extensions are stored in the preferences by ID.

## Reloading

Reloading reads the extension's manifest again (bypassing the manifest cache) and replaces its contributions. To support this, every registry that takes contributions (commands in 0006, menus in 0008, panel kinds in 0011, Preferences pages in 0012, background services in 0016) records the owner of each contribution and can remove all contributions of one owner. Kirin watches the extension folder and offers to reload when a file changes, which makes developing an extension quick.

A command of an extension that is reloaded while it runs finishes with the old component. Resident workspace hosts (for panels and background services) are stopped cleanly and restarted on reload.

## Packaging

Release packages ship `kirin-extension-host` next to `kirin-engine`:

- the GitHub release workflow (`.github/workflows/release.yml`) and `packaging/package.py`,
- the Flatpak manifest (`packaging/linux/re.kirin.Kirin.yml`),
- the Windows installer (`packaging/windows/kirin.wxs`),
- and the macOS application bundle.

## Open questions

1. Should Kirin offer a catalog of extensions? A catalog would allow updates and signed components (0005 open question 1), but it needs hosting and review.
2. Should projects record the extensions that changed them so that opening a project can say which extensions it was edited with?
