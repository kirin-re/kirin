# Agent tools and documents

Scripts for agents working on Kirin. Run them from anywhere in the repository.

The shell scripts need a POSIX shell and `cargo`, and the Python scripts need Python 3.9 or later. `check`, `fetch_kuna.py` and `raw_targets.py` run on Linux, macOS and Windows (the shell script from Git Bash). `ui` runs on Linux only.

A fresh clone needs two things before everything here works:

- **The engine.** `python3 agents/tools/fetch_kuna.py` downloads it into `runtime/kuna`.
- **System libraries, on Linux.** Kirin links Wayland, X11, xkbcommon, fontconfig, freetype, EGL and Vulkan. `.github/workflows/ci.yml` lists the packages for Ubuntu.

| Tool | Purpose |
| --- | --- |
| `agents/tools/check` | Runs the workspace checks with short output. |
| `agents/tools/ui` | Runs Kirin in a private headless session and drives it. |
| `agents/tools/fetch_kuna.py` | Downloads the Kuna engine that Kirin is pinned to. |
| `agents/tools/raw_targets.py` | Regenerates the raw-image target list from the Kuna engine. |

## `check`

```sh
agents/tools/check                  # fmt, clippy, test and doc
agents/tools/check fmt clippy       # only the named checks
agents/tools/check live             # every ignored test that needs the engine
agents/tools/check live -p kirin-app --test raw_import
```

Each check prints one line. A failing check also prints the relevant part of
its output, and the complete log is in `target/check/<check>.log`. The exit
status is non-zero if any check failed.

`live` runs the `#[ignore]` tests against a real engine. It uses
`runtime/kuna/kuna` unless `KIRIN_KUNA` names another executable. Arguments
after `live` go to `cargo test`. Some of these tests build their own fixtures
with `cc`, `gcc`, `clang`, `c++`, `rustc`, `objcopy` or `dwz`, and fail when
the tool they need is missing.

## `ui`

Use this for every visual check. It never touches the user's desktop: Kirin
runs under [fakeland](https://github.com/zortax/fakeland), a headless Wayland
compositor, with its own preferences, saved layout, recent files and caches.

```sh
agents/tools/ui start -- BINARY           # builds Kirin, opens the binary
agents/tools/ui shot                      # prints the path of a new PNG
agents/tools/ui click 946 763
agents/tools/ui key ctrl+o
agents/tools/ui type "main"
agents/tools/ui log                       # the app's stdout and stderr
agents/tools/ui stop
```

Read the PNG that `shot` prints to see the window. Pass the binary to open
after `--`. Any executable on the host works, such as the one
`command -v ls` prints.

- **Commands:** `start`, `shot`, `log`, `stop` and `setup` belong to the tool.
  Every other command goes to `fakeland ctl`, which has many more: `dclick`,
  `rclick`, `drag`, `scroll`, `move`, `wait settled`, `window resize WxH`,
  `clipboard`, `record`, `stats`, `run`. List them with `agents/tools/ui help`.
- **Start options:** `--size WxH` (default `1600x1000`), `--scale N`,
  `--memory SIZE` (default `6G`, or `none`), `--renderer NAME`, `--no-build`,
  and `--app PATH` to run a different executable.
- **Sessions:** `agents/tools/ui -n NAME ...` names a session, so several can
  run at once. The default name is `default`. A session keeps its files in
  `target/ui/NAME/`: screenshots, `app.log`, `serve.log` and the private
  `config`, `cache`, `data` and `state` directories. State persists between
  runs of the same session; delete the directory for a first-run state.
- **Setup:** `agents/tools/ui setup` clones and builds fakeland into
  `target/tools/fakeland` if it is missing. It needs `git`, `cargo`, a C
  compiler and the libraries libgbm, libdrm, pixman and libxkbcommon. Set
  `FAKELAND` to use a fakeland executable that is already built.

Things to know:

- `start` rebuilds Kirin first, so a screenshot always shows the current
  code. `--no-build` skips that.
- The session runs under a memory limit, because it may share the machine
  with a desktop. If the app disappears, check whether it reached the limit
  before raising `--memory`. The limit is a systemd user scope. On a host
  without one, such as most containers, `start` prints a warning and runs
  without a limit.
- Kirin draws with the GPU. On a host without one, a software Vulkan driver
  such as lavapipe must be installed. `--renderer pixman` makes the
  compositor itself draw without a GPU.
- `stop` exits with an error if `app.log` holds a panic. Always stop a
  session when finished.
- In a scenario file for `run`, write durations as strings with units, such
  as `"800ms"`. fakeland reads a bare number as milliseconds and expands a
  glide in memory before running it. The tool rejects bare numbers.
- An injected event is not proof that the action happened. Take a screenshot
  and look. Focus changes sometimes need a second click.
- fakeland ignores window move requests, and resizing through the compositor
  can bypass the minimum window size.

## `fetch_kuna.py`

```sh
python3 agents/tools/fetch_kuna.py [--destination DIR] [--force]
```

Downloads the engine version named by `TESTED_VERSION` from the releases of
`github.com/kirin-re/kuna`, for the platform it runs on, into `runtime/kuna`.
The download is checked against the digest GitHub publishes for it. An engine
of the pinned version that is already there is kept, because it may be a local
build. `--force` replaces it.

## `raw_targets.py`

```sh
python3 agents/tools/raw_targets.py [ENGINE]
```

Rewrites `packages/kirin-core/src/raw_targets.rs` with every byte-addressed
language that the engine loads as a raw image. Run it after changing the
engine version. The engine is `ENGINE` if given, otherwise `KIRIN_KUNA`,
otherwise `runtime/kuna/kuna`. It needs `rustfmt`.

## Documents

`agents/docs` describes parts of Kirin that are hard to learn from the code alone. Read a document when the task touches its subject.

| Document | Subject |
| --- | --- |
| `agents/docs/data-model.md` | How a program is represented: the layers, the identifiers, the project file and the analysis cache. |
| `agents/docs/kuna.md` | The analysis engine: how Kirin finds and runs it, the fork, and how its version changes. |
| `agents/docs/ui.md` | How the interface is built: the shared widgets, where things appear, wording and visual style. |
