# The engine

`kirin-engine` is Kirin's analysis engine. It loads binaries, lists functions, lifts instructions and decompiles. Kirin has no other analysis backend.

The engine is a separate executable built from `packages/kirin-engine` in this repository. Kirin starts it as a child process, which keeps a crash, a cancellation or a memory overrun in the engine away from the application. The engine is a thin layer over the crates of Kuna, Noelo Lab's decompiler. Kirin depends on them through `kirin-re/kuna`, a fork that adds a short series of patches (see [The fork](#the-fork)).

## Layout

| Path | Role |
| --- | --- |
| `packages/kirin-engine` | The engine executable, and the only crate that depends on Kuna. |
| `packages/kirin-engine-protocol` | The messages between Kirin and the engine, and their framing. |
| `packages/kirin-analysis/src/engine` | Kirin's side: finding, starting and talking to the engine. |

`packages/kirin-engine/Cargo.toml` pins every Kuna crate to one tag of the fork, such as `kirin-v1.1016.1`. `kirin_analysis::ENGINE` names that tag. Results kept across sessions record it, such as the engine version of an analysis cache and local comments.

## Messages

Every message is a postcard frame: a little-endian `u32` byte length, then the encoded value (`kirin_engine_protocol::frame`). Postcard is not self-describing, so both sides must be built from the same definitions. The engine therefore writes a `Hello` first on every transport. It names the protocol version (`PROTOCOL`) and the pinned Kuna tag (`ENGINE`), and Kirin refuses an engine that differs in either.

`PROTOCOL` is a number written by hand. Raise it in the same change as anything that alters the encoded form of a message, including a `kirin-core` type that a message carries. A stale engine that still names the old number fails with decode errors instead of a clear refusal.

The messages reuse kirin-core types where they exist, such as `Split`, `UnionField` and `Variable`. User types are the exception: the protocol defines `EngineTypes`, the form the engine installs them in, and `EngineTypes::build` encodes them from a `TypeTable`.

`kirin-engine` takes three forms:

- **No arguments: a one-off query.** The engine reads one `Query` from stdin and writes one `Result<Reply, Failure>`, then exits. Function discovery with the load facts, the string inventory, name demangling, SVD registers and archive members run this way.
- **`serve`: a server.** The engine reads an `Open`, which loads one program for a `Purpose`, and answers with `Result<Opened, Failure>`. Every later frame is an `Envelope` holding a `Request`, answered by an `Envelope` holding an `Answer` with the same id.
- **Anything else: the Kuna command line.** Kuna's `--jobs` workers start the current executable again with Kuna arguments, and `kirin-engine read …` or `kirin-engine --version` are handy for debugging.

Kuna writes diagnostics to stdout in places, so the engine moves its stdout to stderr at startup and writes frames to a copy of the original descriptor (`packages/kirin-engine/src/output.rs`).

## Servers

A load is most of the cost of a decompile or a decode, so a server loads the program once.

- **Decompile servers** (`Purpose::Decompile`) load with Kirin's types installed before the load-time passes, so debug info adopts them. The SVD file of the analysis options declares each peripheral register as a volatile global, and a `data` directive at the same address overrides it. Decompile requests, library identification and signature export run here.
- **Decode servers** (`Purpose::Decode`) load the program as `kuna raw-pcode` does for a bounded window, without the discovery walk, and answer `Lift` and `Disassemble` requests. A `Lift` request names several windows. Background decoding starts one at each run of code the reference walk decoded, so every lift starts in step with the walk (`kirin-analysis/src/decode/walked.rs`).
- **Reference servers** (`Purpose::References`) load the program as `kuna xrefs` does and walk it once with Kuna's reference walk (`packages/kirin-engine/src/references.rs`). Each `References` request answers with the references of the functions walked since the previous one, and the last answer holds the complete index. A request can name a function for the walk to take up next, which background decoding does for the function it waits on. Background analysis runs one beside decoding (`kirin-app/src/analysis/decode/walk.rs`) and keeps its answers in `Program::references`, which is where incoming references come from.

Decoding also takes the outgoing references of walked code from the walk: the addresses that code forms in registers, the words of literal pools, and the target of a computed call or jump (`kirin-analysis/src/decode/walked.rs`). Kirin's own decode adds only the references that an instruction names itself. The walk settles some references only at its end, such as addresses formed in registers. A function decoded before the walk found all of its references, including the code decoded at startup, is decoded again when the walk adds a reference that its listing lacks. A reference server also gets the address ranges of the peripheral registers of the SVD file, which the walk counts as mapped memory, so an access to a register that no region maps is still a reference.

On Unix each request runs in a forked child on a copy of the loaded program (`packages/kirin-engine/src/server/fork.rs`), except on a reference server, whose walk runs on a thread of its own that a fork would not copy. A request can leave state behind in the program, such as a callee prototype or interned types, and the fork discards it. A crash or an allocation failure ends only that request, `Cancel` kills only its child, and requests run in parallel. The child gets a data limit of the memory Kirin allows, beyond what the server already holds, and an aborted child is reported as `Failure::OutOfMemory`. Elsewhere the server answers one request at a time (`server/serial.rs`), and Kirin stops the server to cancel a request.

Kirin pools servers by everything their load depends on: executable, input and purpose (`server::Key`). A type edit therefore starts a new decompile server. Recent decompile answers are kept by key and request, so an edit that changes only Kirin's rendering asks nothing of the engine.

## Kirin's side

| Module | Role |
| --- | --- |
| `engine/mod.rs` | `Engine`: finding the executable, one-off queries, the `Hello` check and failures as `Error`. |
| `engine/process.rs` | Runs one query process with a time limit, an output limit and cancellation. |
| `engine/server.rs` | The server pool and its requests. |
| `engine/memory.rs` | The memory policy, the cap for each run and the watchdog that enforces it. |
| `engine/gate.rs` | Decides how many engines run at once. |
| `engine/input.rs`, `engine/memory_map.rs` | What the engine is given to read. |

`Engine::discover` looks for the executable in this order:

1. The engine path in Preferences → Analysis, applied through `set_engine_path`.
2. The path in the `KIRIN_ENGINE` environment variable.
3. A file named `kirin-engine` beside the Kirin executable.
4. `kirin-engine` on the search path.

### Limits on engine runs

- **Memory.** Every engine process runs under a cap. A watchdog samples resident memory and stops a process that passes the cap, and on Unix a data limit backs the watchdog up. The cap comes from Preferences → Analysis.
- **Concurrency.** At most two foreground engines run at once. Background engines run only while no foreground engine runs or waits. Their number follows the user's setting and the memory available.
- **Time and output.** A run has a time limit, and a one-off query also has an output size limit. Passing either one is reported as an error for that run.

A run stopped for memory is reported as `Error::Memory`, and a cancelled run as `Error::Cancelled`.

### What the engine reads

An `Input` names the file and how to load it. The engine reads most programs from their own file, with three exceptions:

- **Raw images.** The input carries a `MemoryMap` built from the user's memory map. It names the target language and each region with its permissions and its backing: bytes from a file, or zero-filled memory. Zero-filled memory marked volatile holds MMIO registers, and the decompiler keeps every access to it. For 32-bit ARM, which decodes the same bytes as either ARM or Thumb code, the map names the default mode, and each request passes the mode of its own function. A memory map holds no entries: the engine discovers functions only from those an input declares (`Input::functions`), and every other load reads the image as a view.
- **Decoding of linked programs.** A decode server loads a memory map of the executable regions, in the language that discovery reported (`Program::language`). On a 150 MB library this loads in a tenth of the time of the original file. A program for 32-bit ARM, a relocatable object, and a program whose discovery found no functions are decoded from their file.
- **Archive members.** The input names the archive and the member selector.

Discovery also returns what the engine learned while loading the program (`LoadFacts`), so Kirin reads no relocation format itself:

- **Fixups.** Kirin shows a program's own file bytes, except where the loader writes over them: relocated pointers that the linker left zero in the file, Mach-O chained fixups, the zero the engine reads for an import slot, and every relocation the engine applies to a relocatable object. `Program::load_fixups` keeps them, so memory restored from the file for a cached analysis matches what the decompiler reads, without an engine run.
- **Unwind extents.** The single-function extents of `.eh_frame`, `.pdata` and the Go function table join cold fragments to their functions (`load::unwind`).
- **Data pointers.** The words the relocations list become `DataEvidence::pointers`. `DataEvidence::relocated` is set when the list is complete, which a fixed-address executable never is.
- **Functions that never return.** The import stubs of `exit` and the like start out `noreturn`, which decoding alone cannot tell from a stub's jump.
- **Object layout.** A relocatable object has no addresses of its own. The engine reports where Kuna placed each section and each external symbol that a relocation references (`LoadFacts::object`). Kirin reads the object from the file at those addresses, so a relocatable object always opens through discovery, and `Program::object_sections` keeps the placement to restore memory for a cached analysis.

## The engine's side

| Module | Role |
| --- | --- |
| `main.rs` | Dispatch on the arguments, and the compiled SLEIGH specs. |
| `query/` | One-off queries: discovery and load facts, strings, demangling, SVD registers, archive members, raw-image targets. |
| `server/` | The server loop: forked on Unix, serial elsewhere and for reference servers. |
| `references.rs` | The reference walk of a reference server, on a thread of its own. |
| `decode.rs` | Lifting windows to raw p-code and plain disassembly. |
| `decompile/` | The decompile session: type installation (`types`), Kirin's marks on a decompile (`marks`), and the result as protocol types (`function`). |
| `signatures/` | FLIRT and function-ID matching and signature export. |

The engine embeds the compiled SLEIGH specs of the `kirin-specs` crate and unpacks them into the user cache at startup, unless `KUNA_SPECS` names a spec tree.

Kuna's own output paths render JSON. The engine instead calls into Kuna through `kuna_cli::kirin` and the observer in `kuna_console::kirin_observer`, and builds protocol values directly. The observer is how a decompile request applies splits and forced union fields and learns what each token stands for.

## Building and testing

`agents/tools/engine` builds and checks the engine:

```sh
agents/tools/engine build [--release]        # prints the path of the executable
agents/tools/engine check                    # fmt, clippy and the engine's tests
agents/tools/engine test [ARGS...]           # the engine's tests, then agents/tools/check live
```

`agents/tools/check live` runs the ignored tests that need the engine. It uses the engine `KIRIN_ENGINE` names, and otherwise builds the engine first. `agents/tools/ui` uses `target/debug/kirin-engine`.

The first build compiles the Kuna crates and the specs, which takes several minutes. Workspace commands such as `cargo test --workspace` build them too. The dev profile in the root `Cargo.toml` optimizes dependencies, the engine and build scripts, because an unoptimized decompiler is too slow for the tests.

## The fork

`github.com/kirin-re/kuna` is upstream Kuna (`github.com/Noelo-Lab/kuna`) plus a linear series of commits on its `kirin` branch, each titled `kirin: …`. A published state of the branch is a tag named `kirin-<upstream tag>.<n>`, such as `kirin-v1.1016.1`, and `packages/kirin-engine/Cargo.toml` pins one.

The series is kept as small as possible. A feature that Kuna's public API can express lives in `packages/kirin-engine`, not in the fork. The fork carries only what needs Kuna internals:

- A library interface for the engine (`kuna_cli::kirin`): loading programs as the Kuna commands load them, memory maps as inputs, code windows, archive members and unpacking embedded specs.
- The observer of program loads and decompiles (`kuna_console::kirin_observer`).
- Engine features Kirin depends on: names of field owners in the token map, the variable of every parameter token, split variables that keep their symbols across restarts, forced union fields and their edge hashes, formats on indexes, equate names in format directives, call sites in the token map, the references of each function as the reference walk finishes it, walking a requested function next, and counting declared memory, such as peripheral registers, as mapped in the walk.
- `kirin-specs`, which compiles and embeds the spec tree.

A rebase must fail loudly when upstream changes something Kirin relies on, so the engine reuses upstream code instead of copying it:

- Code windows are lifted by the walk of `kuna raw-pcode` itself (`Window::walk`). A hook replaces the command's loop with the fork's function, so an upstream change to the loop conflicts, and upstream's `raw-pcode` tests cover what Kirin lifts.
- P-code opcodes convert through an exhaustive `match` on upstream's `OpCode` (`packages/kirin-engine/src/decode.rs`), so a new opcode fails to compile.

`kirin/README.md` in the fork is the reference for the series: every commit, every hook into upstream code, the conventions that keep rebases mechanical, and the scripts below.

### Moving to a new upstream release

In a checkout of the fork:

```sh
kirin/rebase.sh latest            # replay the series on the newest upstream tag
kirin/check.sh --kirin KIRIN      # upstream gates, the fork's tests, then Kirin's engine tests
kirin/publish.sh                  # dry run; --yes tags kirin-<tag>.<n> and pushes it
```

`kirin/check.sh --kirin KIRIN` runs `agents/tools/engine test --kuna <fork>` in the Kirin checkout at `KIRIN`, which builds the engine against the local fork instead of the pinned tag.

Then, in Kirin:

1. Change the tag of every Kuna crate in `packages/kirin-engine/Cargo.toml` and run `cargo update -p kuna-cli`.
2. Fix the engine where the Kuna API changed, and run `agents/tools/engine check`.
3. Run `agents/tools/check live`.
