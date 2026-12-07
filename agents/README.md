# Agent tools and documents

Scripts for agents working on Kirin. Run them from anywhere in the repository.

The shell scripts need a POSIX shell and `cargo`, and the Python scripts need Python 3.9 or later. `check`, `engine` and `raw_targets.py` run on Linux, macOS and Windows (the shell script from Git Bash). `ui` runs on Linux only.

A fresh clone needs two things before everything here works:

- **The engine.** `agents/tools/engine build` builds it from `engine/`. The first build takes several minutes, and `check live` runs it for you.
- **System libraries, on Linux.** Kirin links Wayland, X11, xkbcommon, fontconfig, freetype, EGL and Vulkan. `.github/workflows/ci.yml` lists the packages for Ubuntu.

| Tool | Purpose |
| --- | --- |
| `agents/tools/check` | Runs the workspace checks with short output. |
| `agents/tools/ui` | Runs Kirin headless under a script, for screenshots and checks. |
| `agents/tools/engine` | Builds and checks the engine, optionally against a local checkout of the Kuna fork. |
| `agents/tools/raw_targets.py` | Regenerates the raw-image target list from the engine. |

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

`live` runs the `#[ignore]` tests against a real engine. It uses the engine
`KIRIN_ENGINE` names, and otherwise builds `engine/` first. Arguments
after `live` go to `cargo test`. Some of these tests build their own fixtures
with `cc`, `gcc`, `clang`, `c++`, `rustc`, `objcopy` or `dwz`, and fail when
the tool they need is missing.

## `ui`

Use this for every visual check. It runs Kirin on zgui's headless platform: the windows draw
offscreen on the machine's graphics device, nothing appears on the user's desktop, and the
session has its own preferences, saved layout, recent files and caches.

```sh
agents/tools/ui SCRIPT -- BINARY          # builds Kirin, opens the binary, runs SCRIPT
agents/tools/ui -n NAME --fresh SCRIPT    # a named session, started from nothing
```

A script holds one command per line. The full list is at the top of
`packages/kirin/src/headless.rs`:

```text
wait 2500                # lets background work run; the clock moves only here
click 946 755            # also rclick, dclick, move, drag, scroll
key g                    # a chord such as ctrl+shift+p, enter or f5
type main
shot target/ui/main.png  # writes the window as a PNG; read it to see the window
```

Pass the binary to open after `--`. Any executable on the host works, such as the one
`command -v ls` prints.

- **Options:** `-n NAME` names the session (default `default`), `--fresh` deletes its state
  first, `--memory SIZE` sets the memory limit (default `6G`, or `none`), and `--no-build` skips
  the build.
- **Sessions:** a session keeps its files in `target/ui/NAME/`: `app.log` and the private
  `config`, `cache`, `data` and `state` directories. State persists between runs of the same
  session. Relative paths in a script are relative to the directory the tool runs in.
- **Exit status:** non-zero when a script line fails or Kirin panics. The panic is printed, and
  the whole output is in `app.log`.

Things to know:

- The tool rebuilds Kirin (`cargo build -p kirin --features headless`) first, so a screenshot
  always shows the current code.
- The session runs under a memory limit (a systemd user scope), because it may share the machine
  with a desktop. If the app disappears, check whether it reached the limit before raising
  `--memory`. On a host without a user manager, such as most containers, the tool prints a
  warning and runs without a limit.
- Kirin draws with the GPU. On a host without one, a software Vulkan driver such as lavapipe must
  be installed.
- Input goes where a compositor would send it. A key reaches the focused element, so click the
  panel the keys are for first.
- An injected event is not proof that the action happened. Take a screenshot and look.

## `engine`

```sh
agents/tools/engine build [--release] [--kuna PATH]   # prints the path of the executable
agents/tools/engine check [--kuna PATH]               # fmt, clippy and the engine's tests
agents/tools/engine test [--kuna PATH] [ARGS...]      # the engine's tests, then `check live`
```

Builds `engine/`, the `kirin-engine` executable, which is a Cargo workspace of
its own. `--kuna PATH` builds the Kuna crates from a checkout of the fork,
uncommitted changes included, instead of the tag `engine/Cargo.toml` pins, and
leaves `engine/Cargo.lock` as it was. `agents/docs/engine.md` describes the
engine and how to move it to a new Kuna release.

## `raw_targets.py`

```sh
python3 agents/tools/raw_targets.py [ENGINE]
```

Rewrites `packages/kirin-core/src/raw_targets.rs` with every byte-addressed
language that the engine loads as a raw image. Run it after changing the
engine version. The engine is `ENGINE` if given, otherwise `KIRIN_ENGINE`,
otherwise `engine/target/release/kirin-engine`. It needs `rustfmt`.

## `themes/generate.py`

Writes the bundled themes in `packages/kirin/themes/` from the GPUI version's theme files
in `themes/gpui/`. Each is laid over gpui-kit's Default Light or Dark, gpui-kit's rules fill
in the colours it leaves out, and Kirin's tokens are derived the way the GPUI views coloured
themselves, so the zgui themes show the colours the GPUI version did. Edit a theme there and
run the script again, rather than editing its CSS.

## Documents

`agents/docs` describes parts of Kirin that are hard to learn from the code alone. Read a document when the task touches its subject.

| Document | Subject |
| --- | --- |
| `agents/docs/data-model.md` | How a program is represented: the layers, the identifiers, the project file and the analysis cache. |
| `agents/docs/engine.md` | The analysis engine: its protocol and servers, how Kirin runs it, the Kuna fork, and how to rebase it. |
| `agents/docs/ui.md` | How the interface is built: the shared widgets, where things appear, wording and visual style. |
