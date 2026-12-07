# Kuna

Kuna is the analysis engine behind Kirin. It loads binaries, lists functions, lifts instructions and decompiles. Kirin has no other analysis backend.

Kuna is a separate executable. Kirin starts it as a child process and reads JSON from it, which keeps a crash, a cancellation or a memory overrun in the engine away from the application. All code that talks to the engine is in `packages/kirin-analysis/src/kuna`, and the command lines and JSON formats are private to that crate.

## Version

Kirin works with exactly one engine version. `kirin_analysis::TESTED_VERSION` names it, currently `1.1015-kirin.18`. `Kuna::version` asks the executable for its version and fails with `Error::Unsupported` when the answer differs.

The version has two parts:

- `1.1015` is the upstream release (`github.com/Noelo-Lab/kuna`).
- `kirin.18` is the patch level of the Kirin fork (`github.com/kirin-re/kuna`).

The analysis cache also records the engine version, so a cache written by another engine version is rebuilt.

## Finding the executable

`Kuna::discover` looks in this order:

1. The engine path in Preferences → Analysis, applied through `set_engine_path`.
2. The path in the `KIRIN_KUNA` environment variable.
3. A file named `kuna` beside the Kirin executable.
4. `kuna` on the search path.

A development checkout keeps the engine at `runtime/kuna/kuna`. That folder is not tracked by Git, so a fresh clone has no engine. This command downloads the pinned version for the current platform:

```sh
python3 agents/tools/fetch_kuna.py
```

Tests that need the engine are marked `#[ignore]` and read `KIRIN_KUNA`. `agents/tools/check live` sets it to the engine in `runtime/kuna`.

## How Kirin runs the engine

| Module | Role |
| --- | --- |
| `kuna/mod.rs` | `Kuna`: discovery, the version check and simple queries. |
| `kuna/process.rs` | Runs one engine process with a time limit, an output limit and cancellation. |
| `kuna/memory.rs` | The memory policy, the cap for each run and the watchdog that enforces it. |
| `kuna/gate.rs` | Decides how many engines run at once. |
| `kuna/server.rs` | Resident engines that keep a program loaded between requests. |
| `kuna/wire.rs` | The JSON types the engine prints. |
| `kuna/input.rs` | The file the engine is given to read. |

There are three ways a request reaches the engine:

- **One-off commands.** A process starts, answers and exits. Function discovery (`functions`), the string inventory (`strings`) and name demangling (`demangle`) run this way.
- **The decompile server.** `kuna serve` keeps one program loaded and answers decompile and library-identification requests. Loading is most of the cost of a decompile, so the server pays it once. Each request runs in a forked copy of the loaded program, so a crash or a cancellation ends only that request. Servers are pooled by engine, input file, load flags and type table, so a type edit starts a new server. The SVD file of the analysis options is one of the load flags (`--svd`): the engine declares each peripheral register as a volatile global, and a `data` directive at the same address overrides it.
- **The decode server.** `kuna serve --decode` runs the decoding commands (`raw-pcode`, `disassemble`) against a program it loaded once. If the server cannot answer, the same command runs as a one-off process. `KIRIN_DECODE_SERVER=0` turns the server off.

## Limits on engine runs

- **Memory.** Every engine process runs under a cap. A watchdog samples resident memory and stops a process that passes the cap, and on Unix a data limit backs the watchdog up. The cap comes from Preferences → Analysis.
- **Concurrency.** At most two foreground engines run at once. Background engines run only while no foreground engine runs or waits. Their number follows the user's setting and the memory available.
- **Time and output.** A run has a time limit and an output size limit. Passing either one is reported as an error for that run.

A run stopped for memory is reported as `Error::Memory`, and a cancelled run as `Error::Cancelled`.

## What the engine reads

The engine reads most programs from their own file. In three cases Kirin gives it something else:

- **Raw images.** The engine reads a memory-map document that `kuna/memory_map.rs` writes from the user's memory map. It names the target language and each region with its permissions and its backing: bytes from a file, or zero-filled memory. Zero-filled memory marked volatile holds MMIO registers (`Backing::Mmio` in the region editor), and the decompiler keeps every access to it. For 32-bit ARM, which decodes the same bytes as either ARM or Thumb code and has no mapping symbols in a raw image, the document also names the mode the image decodes in by default. Each engine call still passes the mode of its own function (`decode::isa`). The engine loads it with upstream's memory-map loader and reads the region bytes from the files themselves. The document holds no entries: the engine discovers functions only from the functions a command declares (`--define-function`), and every other run reads the image as a view.
- **Decoding of linked programs.** Decoding runs read a memory-map document of the executable regions of the program, in the language that `functions --json` reported at discovery (`Program::language`). On a 150 MB library this loads in a tenth of the time of the original file. A short window reads a 1 MiB slice of that map, which halves the time again. Discovery, strings and decompilation still read the original file, and so does decoding of a program for 32-bit ARM, a relocatable object, or a program whose discovery found no functions.
- **Archive members.** The engine reads the archive and is told which member to load.

Discovery also asks for what the engine learned while loading the program (`functions --load-facts`), so Kirin reads no relocation format itself:

- **Fixups.** Kirin shows a program's own file bytes, except where the loader writes over them: relocated pointers that the linker left zero in the file, Mach-O chained fixups, the zero the engine reads for an import slot, and every relocation the engine applies to a relocatable object. `Program::load_fixups` keeps them, so memory restored from the file for a cached analysis matches what the decompiler reads, without an engine run. A relocatable object that is only loaded runs discovery for its relocations alone.
- **Unwind extents.** The single-function extents of `.eh_frame`, `.pdata` and the Go function table join cold fragments to their functions (`load::unwind`).
- **Data pointers.** The words the relocations list become `DataEvidence::pointers`. `DataEvidence::relocated` is set when the list is complete, which a fixed-address executable never is.
- **Functions that never return.** The import stubs of `exit` and the like start out `noreturn`, which decoding alone cannot tell from a stub's jump.

Documents are cached under the cache folder (`engine-inputs-v2`), named by the hash of their content.

## The fork

The engine Kirin uses is a fork of upstream Kuna. It is public at `github.com/kirin-re/kuna`, and its default branch is `kirin-server`. A checkout of Kirin does not include its source.

Each patch level is published as a release named `v<upstream>-kirin.<patch level>`, such as `v1.1015-kirin.16`. A release holds one self-contained executable for each platform: Linux (x86-64 and arm64), macOS (x86-64 and arm64) and Windows (x86-64).

The fork is the upstream release plus a short series of patches. Each patch is opt-in behind a flag or a request field, so the default output matches upstream. One patch is an exception: a fix to Rust symbol demangling in Mach-O files.

The patches add these features, which Kirin depends on:

- A token map for decompiler output (`--tokens`), which links each token to its address, variable, type, field, constant or call.
- Caller types installed before debug information is read (`--types-first`).
- The resident servers (`kuna serve`, `kuna serve --decode`), including library identification and signature export.
- Lifting past bytes that do not decode (`raw-pcode --past-undecodable`).
- The number of decoding-context writes of each lifted instruction (`raw-pcode --context-commits`), which tells a Thumb `it` from a `nop` when Kirin finds padding (`decode::filler`).
- Requests to split a merged variable, force a union field, format a constant and override a call prototype.
- A demangling command (`kuna demangle`).
- Memory-map documents as program inputs, for every command Kirin runs.
- The language a program loaded in, reported by `functions --json`.
- A command that lists the registers of an SVD file (`kuna svd-registers`).

`kirin/README.md` in the fork is the reference for all of this. It lists every patch, every hook into upstream code and the tests that cover each.

## Changing the engine version

The fork provides scripts for moving to a new upstream release or releasing a new patch level. They run inside a checkout of the fork:

```sh
kirin/rebase.sh latest                             # replay the patches on a new upstream release
kirin/check.sh                                     # upstream gates, lint and the fork's tests
kirin/build.sh KIRIN/runtime/kuna/kuna            # build the engine into a Kirin checkout
```

`kirin/PATCHLEVEL` in the fork holds the patch level. A change to that file on `kirin-server` makes the fork's release workflow publish the executables for every platform.

After a new engine is released, these things in Kirin follow:

1. `TESTED_VERSION` in `packages/kirin-analysis/src/lib.rs` takes the new version string.
2. `python3 agents/tools/fetch_kuna.py --force` installs that version, unless `kirin/build.sh` already did.
3. `python3 agents/tools/raw_targets.py` regenerates the raw-image target list.
4. `agents/tools/check live` runs the engine tests against the new engine.
