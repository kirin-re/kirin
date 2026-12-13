# Architecture

This document describes how Kirin is built, from the processes and crates down to the formats and messages that connect them. The first section defines the terms that the rest of the document uses. An overview of the whole system follows. The analysis process is then explained step by step, and each crate is described in more depth with a glossary of the terms that its code uses.

Four other documents go deeper into single topics:

- Read `agents/docs/data-model.md` for the layers of information about a program and where each one is stored.
- Read `agents/docs/engine.md` for the engine, its servers, and the Kuna fork.
- Read `agents/docs/extensions.md` for extensions, their API, and the extension host process.
- Read `agents/docs/ui.md` for the shared interface parts and the conventions of the screens.

Paths are relative to `packages/` unless they start with `agents/`. The examples in this document come from a real run. A small C program (`sample`, built with `cc -O1`) was analyzed with the debug engine, edited through `kirin-app`, and saved as a project. The engine traffic of that run was captured and decoded. Addresses in the examples belong to that binary, so `0x401160` is its function `compute` and `0x40119b` is `main`.

## Contents

1. [Terminology](#terminology)
2. [System overview](#system-overview)
3. [The analysis process, step by step](#the-analysis-process-step-by-step)
4. [kirin-core: the domain model](#kirin-core-the-domain-model)
5. [kirin-project: the project file](#kirin-project-the-project-file)
6. [kirin-engine-protocol: talking to the engine](#kirin-engine-protocol-talking-to-the-engine)
7. [kirin-engine: the engine process](#kirin-engine-the-engine-process)
8. [kirin-analysis: loading, analysis, and engine orchestration](#kirin-analysis-loading-analysis-and-engine-orchestration)
9. [kirin-app: the headless application](#kirin-app-the-headless-application)
10. [kirin: the desktop application](#kirin-the-desktop-application)
11. [Files on disk](#files-on-disk)

## Terminology

These terms are used throughout Kirin. Each section below adds the terms of its own area.

| Term | Meaning | Scope |
| --- | --- | --- |
| **Source** | A file whose bytes back the memory of a program, such as an executable, an object file, a static library, or a firmware dump. | One file, identified by the SHA-256 hash of its bytes. |
| **Image** | One interpretation of a source as a program. An ordinary executable has one image. A raw firmware dump imported at two base addresses gives two images, and each member of a static library is its own image. | Identified by the **image identity** (`sha256:<hex>`). User knowledge, analysis caches, and panels are all keyed by it. |
| **Program** | Everything Kirin knows about an image at one moment: its memory, regions, symbols, functions, instructions, data, types, and references. In code this is `kirin_core::program::Program`. | One image. A program is an immutable **snapshot**. |
| **Snapshot** | An immutable value shared through an `Arc`. A change never modifies a snapshot. It produces a new one. | Programs, knowledge, and views are all snapshots. |
| **Revision** | A counter on a snapshot. A newer snapshot of the same thing has a higher revision. Kirin compares revisions on every edit and refuses an edit that is based on stale state. | Per program, and separately per project. |
| **Project** | A `.kirin` file. It contains the sources, the images, the user's knowledge about them, and the undo history. | One file, which can contain several images (e.g. the members of one static library). |
| **Knowledge** | What the user stated about a program: names, comments, types, signatures, function edits, classifications, and decompiler annotations. In code this is `kirin_app::knowledge::Knowledge`, a snapshot of one project. | One project. Reanalysis leaves knowledge unchanged, because analysis never writes to the project. |
| **Assertion** | One fact in a project: a location, a property name, and a text value (e.g. `annotation.name` = `checksum` at `0x401160`). | One location and property. |
| **Location** | An image identity, an address space, and an address. Every assertion is keyed by one. | One address of one image. |
| **Selection** | What the user has selected in a program: a cursor on one item, one byte range, or several ranges. | One program view. |
| **Analysis** | The automatic work that turns a loaded program into one with functions, instructions, data, strings, and debug info. Its settings are the **analysis options**. | One image. |
| **Baseline** | The program as automatic analysis left it, with no user knowledge applied. | One image. Background decoding replaces it with newer baselines. |
| **Composition** | Applying knowledge to a baseline. The result is the program that the views show. The baseline itself is kept, so undoing an edit restores the analysis as it was. | One image. |
| **Engine** | `kirin-engine`, the separate executable that loads binaries, discovers functions, lifts instructions to p-code, and decompiles. It is built on **Kuna**, a decompiler written in Rust. | Every engine run is a child process of Kirin. |
| **Query** | A one-off engine run that answers a single question and exits (e.g. discovering functions). | One process. |
| **Server** | An engine process that loads one program once and then answers many requests about it. Servers have a **purpose**: decompile, decode, or references. | One program and purpose. |
| **Background decoding** | The work that keeps decoding functions after a program opens, so that the listing fills in while the user works. | One image. |
| **Reference walk** | Kuna's walk over every function of a program, which finds the references between code and data. A reference server runs it beside background decoding. | One image. |
| **Program view** | A dock panel that shows a program as a linear listing or as a control-flow graph. Other panels (decompiler, Inventory, Context, References) follow a program view. | One panel. |
| **Working copy** | A private copy of an open project in the state folder. Edits go to the working copy at once. The project file changes only when the user saves. | One open project. |
| **Analysis cache** | Baselines stored on disk, so that reopening a program does not analyze it again. | One file per image identity. |
| **Session** | The windows, dock layouts, and panels that Kirin restores at startup. | The whole application. |

The scopes nest like this:

```mermaid
flowchart TB
    subgraph Project[".kirin project"]
        subgraph Src["Sources (file bytes)"]
            S1["sha256:… libfoo.a"]
        end
        subgraph Imgs["Images"]
            I1["image: member a.o"]
            I2["image: member b.o"]
        end
        K["Knowledge: assertions + undo history"]
    end
    S1 --> I1
    S1 --> I2
    I1 -. "analysis" .-> P1["Program snapshot (rev n)"]
    I2 -. "analysis" .-> P2["Program snapshot (rev m)"]
    K -. "composition" .-> P1
    K -. "composition" .-> P2
    P1 --> V1["Program view panel"]
    P1 --> V2["Another program view of the same image"]
    P2 --> V3["Program view panel"]
```

## System overview

### Crates

Kirin is a Cargo workspace of seven crates. Dependencies point one way, and only `kirin-engine` depends on Kuna.

```mermaid
flowchart BT
    core["kirin-core<br/><i>domain types, no I/O</i>"]
    project["kirin-project<br/><i>SQLite project store</i>"]
    protocol["kirin-engine-protocol<br/><i>messages and framing</i>"]
    analysis["kirin-analysis<br/><i>loading, analysis, engine runs</i>"]
    app["kirin-app<br/><i>headless application state</i>"]
    kirin["kirin<br/><i>desktop GUI (zgui, zdock)</i>"]
    engine["kirin-engine<br/><i>engine executable</i>"]
    kuna[["Kuna crates<br/>(kirin-re/kuna fork)"]]

    project --> core
    protocol --> core
    analysis --> core
    analysis --> protocol
    app --> core
    app --> project
    app --> analysis
    app --> protocol
    kirin --> app
    kirin --> core
    engine --> core
    engine --> protocol
    engine --> kuna
```

| Crate | Owns | Does not own |
| --- | --- | --- |
| `kirin-core` | The domain types: `Program`, `Location`, `Selection`, `TypeTable`, `DecompilerOutput`, and their pure logic. | I/O of any kind. |
| `kirin-project` | The `.kirin` file format: `Store`, `Project`, `Assertion`, and transactions. Its code does not interpret property names or values. | The meaning of properties, which belongs to `kirin-app::knowledge`. |
| `kirin-engine-protocol` | The messages between Kirin and the engine, and their framing. | How to run the engine. |
| `kirin-analysis` | Reading files into programs, running and pooling engine processes, decoding, debug info, data inference, and signatures. | Projects and UI. |
| `kirin-app` | Everything the desktop needs that does not need a GUI toolkit: knowledge, composition, background decoding, decompile requests, listing and graph models, navigation, commands, preferences, and the session format. | Widgets, windows, and reactive signals. |
| `kirin` | The desktop application: windows, dock panels, forms, themes, and the reactive state that connects them. | Domain logic that does not need zgui. |
| `kirin-engine` | The engine executable, a thin layer over Kuna. | Anything Kirin can do without Kuna. |

`kirin` and `kirin-engine` are the two executables. Neither links the other. The two processes communicate only through the messages of `kirin-engine-protocol`.

Three more crates run extensions and are not shown above: `kirin-extension-api` (the extension API and its Rust bindings), `kirin-extension-protocol` (the messages to the host), and `kirin-extension-host` (the executable that runs extensions in Wasmtime). `agents/docs/extensions.md` describes them.

### Processes

At run time, one Kirin process starts many engine processes. Each runs under a memory cap, and a crash in one of them ends only that run.

```mermaid
flowchart LR
    subgraph K["kirin (GUI process)"]
        UI["UI thread<br/>(zgui, signals)"]
        W["Worker threads<br/>(composition, edits, decoding batches)"]
        POOL["Server pool<br/>(kirin_analysis::engine::server)"]
    end

    subgraph Q["One-off queries"]
        Q1["kirin-engine<br/>Discover / Strings / Demangle / …"]
    end

    subgraph S["Resident servers (kirin-engine serve)"]
        DEC["Decompile server<br/>image A, types v3"]
        DCD["Decode server<br/>image A"]
        REF["Reference server<br/>image A"]
    end

    subgraph F["Forked children (Unix)"]
        C1["request 17"]
        C2["request 18"]
    end

    W -- "stdin: Query<br/>stdout: Hello, Reply" --> Q1
    POOL -- "stdin: Open, then request envelopes<br/>stdout: Hello, Opened, then answer envelopes" --> DEC
    POOL --> DCD
    POOL --> REF
    DEC -. "fork per request" .-> C1
    DCD -. "fork per request" .-> C2
```

- A **one-off query** reads one request from stdin, writes one reply to stdout, and exits.
- A **server** loads one program and answers requests until Kirin stops it. On Unix, each request runs in a forked child of the server, on a copy of the loaded program. The reference server is the exception, because its walk runs on a thread that a fork would not copy.
- Kuna's own worker processes (its `--jobs` option) start the engine executable again with Kuna arguments.

### Threads inside Kirin

The UI thread runs zgui and owns all reactive state. Anything slow runs elsewhere and sends its result back:

- **Workers** run knowledge edits, composition, inventory rebuilds, and listing width estimates.
- **The background decoding loop** runs batches for each open image.
- **Engine calls** block a worker thread, never the UI thread.
- **Retirement** frees large snapshots on a background thread (`kirin/src/state/retire.rs`), so that dropping an old program does not stall a frame.

## The analysis process, step by step

This section follows one executable from the Import command until its listing is complete and a function is decompiled. The steps are in the order in which they run. Each step is described with the code that runs it, the engine messages that it sends, and what it adds to the program.

The process has five stages:

```mermaid
flowchart LR
    A["1. Import<br/>load the file"] --> B["2. Analysis run<br/>discover functions,<br/>first listing"]
    B --> C["3. Background decoding<br/>batches until every<br/>function is decoded"]
    C --> D["4. Composition<br/>apply the project's<br/>knowledge"]
    D --> E["5. Decompiling<br/>on demand"]
    C -- "each batch publishes<br/>a newer baseline" --> D
```

The same stages as a sequence of messages between the parts of Kirin and the engine:

```mermaid
sequenceDiagram
    autonumber
    actor User
    participant Desk as kirin (desktop)
    participant App as kirin-app
    participant An as kirin-analysis
    participant Eng as kirin-engine
    participant Store as project (working copy)

    User->>Desk: Import binary…
    Desk->>App: OpenRequest::load
    App->>An: Engine::load(path)
    An->>Eng: Query::Demangle
    Eng-->>An: Reply::Demangled
    An-->>App: loaded Program (no functions)
    Desk->>Store: project::create (embeds the source bytes)
    Desk->>User: Analysis options dialog
    User->>Desk: Analyze
    Desk->>App: OpenRequest::analyze(options)
    App->>An: Engine::analyze_with(options)
    An->>Eng: Query::Discover
    Eng-->>An: Reply::Discovered (functions, load facts)
    An->>Eng: decode server: Open, Lift(entry function)
    Eng-->>An: Answer::Lifted
    An-->>App: first listing
    App->>App: strings, data inference, debug info
    App->>Eng: decompile server: Identify (if signature files are set)
    App-->>Desk: baseline, also written to the analysis cache
    Desk->>Store: record the analysis options
    loop background decoding batches
        App->>Eng: reference server: References
        App->>Eng: decode server: Lift
        App-->>Desk: newer baseline
        Desk->>App: composition with the project's knowledge
        App-->>Desk: program for the views
    end
    User->>Desk: cursor on a function
    Desk->>App: decompile request
    App->>Eng: decompile server: Decompile
    Eng-->>App: Answer::Decompiled
    App-->>Desk: output with the project's labels and comments
```

Much of the code follows from three properties of this process:

- **Import does not analyze.** An imported program is loaded but not analyzed. It has bytes, regions, and loader symbols, but no functions, and `Program::analysis` is `None`. Analysis starts only after the user chooses analysis options.
- **The first listing is small.** The analysis run discovers every function, but it decodes only the entry function before the view shows the result. In the sample run, the first baseline had 15 functions and 14 decoded instructions. Background decoding decodes the rest while the user works.
- **The baseline and the knowledge stay apart.** Analysis writes baselines, which Kirin caches. The user's edits go to the project. The views show the composition of the two.

### Stage 1: Import

**1. Choose how to read the file.** `kirin/src/workspace/import.rs` inspects the file on a worker thread and picks one of four paths:

- A Kirin project opens as a project instead of being imported.
- A file without a container header goes through the raw-import wizard (`open::needs_raw_import`). The user chooses the processor and the memory map, and `raw_guess` suggests settings from the contents of the file.
- A static library goes through the member picker. The members come from the one-off query `Query::ArchiveMembers`.
- Any other file is loaded directly with `OpenRequest::load`.

**2. Read and hash the source.** `kirin_analysis::source::open` maps the file into memory and computes its SHA-256 hash, which is the source identity. It also records a stamp of the file's length and modification times. Kirin compares the stamp again at the end of loading and of analysis. If the file changed in between, the result is discarded with an error, because the program no longer matches the bytes on disk.

**3. Read the container.** `load::Object::read` parses the ELF, PE, Mach-O, or COFF headers, or selects the member of an archive. A relocatable object (`.o` or `.obj`) has no addresses until the engine places its sections. For such an object, function discovery (step 11) runs at this point, and the object layout in its load facts gives the address of each section.

**4. Build the loaded program.** `Object::load` creates the `Program`:

- regions for the sections and segments
- memory blocks that point into the mapped file, with overlays for alternative ELF mappings
- imports and exports in `Program::linkage`
- loader symbols as `Program::labels`
- data evidence from the symbol tables
- the entry address

**5. Demangle names.** Kirin sends every symbol name to the engine in the one-off query `Query::Demangle`. The reply has one entry for each name: the demangled name, or `None` for a name that is not mangled. If demangling fails, the program keeps the mangled names, and a note explains why.

**6. Finish the loaded program.** `Engine::loaded` drops labels outside mapped memory, `Program::check` verifies the invariants of the snapshot, and the stamp check from step 2 runs. The result is a program with `analysis` set to `None`.

A raw image skips steps 3 to 5. `load::raw_image::inspect` builds the program from the regions of the user's memory map, and no engine runs.

**7. Open a view and a project.** `PreparedProgram::prepare` builds the `ProgramView` with the entry address selected, and `kirin/src/workspace/views.rs` opens it in a program view panel. `kirin/src/project/knowledge.rs` (`ensure`) then creates an untitled project on a worker. `kirin_app::project::create` creates its working copy and embeds the bytes of the source. Finally, `analysis::runs::after_import` opens the Analysis options dialog for every imported program without an analysis. A view of an unanalyzed program also shows a notice that offers analysis. If the user closes that notice, `label_by_hand` records the image as `manual` in the `kirin.analysis` extension, and its views stop offering analysis.

### Stage 2: The analysis run

**8. Start the run.** When the user confirms the Analysis options dialog, `analysis::runs::start` registers a run for the image. The status bar shows "Analyzing …" while it runs, and the user can cancel it. The run itself is `OpenRequest::analyze`, which runs on a blocking worker.

**9. Check the analysis cache.** `OpenRequest::cached` looks for `analysis-<ANALYSIS_VERSION>-<engine>/<hash>.postcard` in the cache folder. Kirin uses the cached baseline only if it was analyzed with the same options and, for a raw image, the same raw-image settings. A restored program reads its memory from the source file again, because the cache contains no mapped bytes. On a cache hit, the run continues at step 21.

**10. Load the file again.** `Engine::analyze_with` repeats steps 2 to 6. The run reads the file itself instead of reusing the loaded program, so that its result depends only on the file and the options.

**11. Discover functions.** Kirin sends the one-off query `Query::Discover { input, lanes }`. The engine loads the file as Kuna's own commands load it and runs Kuna's function discovery, on several parallel lanes unless the options fix their number. If the memory watchdog stops a discovery with automatic lanes, Kirin retries it on one lane, because lanes use more memory. The reply contains:

- the target language (e.g. `x86:LE:64:default:gcc`)
- the functions, each with its name, address, and size
- the load facts: fixups, unwind extents, data pointers, imports that never return, and the layout of a relocatable object

If the engine reports that it discovered no functions, Kirin keeps the symbols as plain labels and opens the program without functions. Kirin then decodes what it can from those labels in step 16.

**12. Record the target language.** `Program::language` is set to the target language of the reply. Later decode and decompile runs load the program in that language.

**13. Apply the load facts.** `apply_load_facts` adds what the engine learned while loading:

- The fixups replace the file bytes in memory, and `Program::load_fixups` keeps them for restoring a cached analysis.
- Relocated pointers of pointer width and alignment become `DataEvidence::pointers`. `DataEvidence::relocated` is set when the engine reports the list as complete.
- Imports that never return (e.g. `exit` and `abort`) go to `Linkage::noreturn`.

For a relocatable object, an import of unknown kind becomes a function if the engine listed a function at the address where it placed the import.

**14. Create the functions.** Each discovered function in an executable region becomes a `Function`. Its end is clipped to the end of mapped memory, and it is marked `noreturn` if the load facts list it. `unwind::join_fragments` then uses the unwind extents to join cold fragments (e.g. `name.cold`) to the functions that the compiler split them from.

**15. Store the options and read the peripherals.** `Engine::set_analysis_options` stores the options in `Program::analysis`. If the options name a CMSIS-SVD file, the one-off query `Query::SvdRegisters` returns its peripheral registers, which Kirin keeps in `Program::peripheral_registers`.

**16. Decode from labels if there are no functions.** This step runs only when discovery found no functions. For each executable region, decoding starts at the first label and covers at most 64 KiB. A later label may mark data instead of code, so Kirin decodes it only if the reference walk reaches it.

**17. Lift the first listing.** Kirin opens a decode server with `Open { purpose: Decode }`. For a linked program, the input is a memory map of its executable regions (`input::decode_input`), which the engine loads much faster than the whole file. Background decoding later uses the same server, so the program loads only once. Kirin then sends `Request::Lift` with one window at the entry address. The window covers the function that contains the entry, up to 4096 bytes, or 256 bytes if no function contains the entry. The answer is processed in three passes:

- `decode::convert` turns each engine instruction into an `Instruction` with its operands and the references that they contain.
- `unbundle` splits branches that p-code bundles with their delay slot, using `Request::Disassemble`. Instruction sets without delay slots skip this pass.
- `flow::blocks` builds the basic blocks of every function from the control flow of the decoded instructions.

A decode error or a partial listing becomes a note for the user.

**18. Finish the engine part.** Kirin sorts the instructions and functions, removes labels where a function starts or outside mapped memory, checks the snapshot, and repeats the stamp check from step 2.

**19. Complete the analysis in Kirin.** `OpenRequest::derived` in `kirin-app` adds the analysis that Kirin does itself:

- `data::scan_utf32` finds UTF-32 strings, which the engine does not list.
- `data::infer` types data from the loader evidence and from the widths of instruction accesses.
- `types::debug::layer` reads the DWARF or PDB debug info that the options enable, including separate debug files. The result goes to `Program::debug`, and `name_functions` names functions from it. A failure to read debug info becomes a note.
- `identify` matches the signature files of the options, if there are any. It opens a decompile server and sends `Request::Identify`. Matched functions get their library names, the matched starts are recorded in `Program::identified`, and the revision is raised.

A raw image takes a shorter path. `Engine::analyze_raw` runs no discovery. Kirin scans the memory for strings (`data::scan_strings`), because a raw image has no sections for the engine's string inventory, and then infers data. Signature files of a raw image are matched later, in background decoding.

**20. Write the cache.** `saved` writes the new baseline to the analysis cache without its memory blocks, and then removes old caches (see [Opening and caching](#opening-and-caching)).

**21. Publish the baseline.** Back on the UI thread, `analysis::runs::start` checks that the run is still current and that a view of the image is still open. If not, the result is retired. Otherwise:

- The revision of the result is raised above the revision of the loaded program, so that the result replaces it as a snapshot.
- `decode::replace_baseline` publishes the result in `hub.baselines`, stops background decoding of the old baseline, and starts a new session.
- `project::record_analysis` stores the options in the `kirin.analysis` extension of the project, so that reopening the project analyzes the program the same way.

Reopening a saved project takes a different entry point. `OpenRequest::load_program` only loads a program that the project never analyzed. For an analyzed program, it uses the cached baseline if the options match. Otherwise it loads the program, opens the view at once, and returns the options so that the analysis runs in the background.

### Stage 3: Background decoding

Background decoding runs in a loop of batches for each open image (`kirin/src/analysis/decode` and `kirin-app/src/analysis/decode`). The loop waits while the user has paused decoding, while the image is being composed, and while anything is decompiling or saving, so that interactive work runs first.

**22. Prepare the inputs.** Whenever the baseline or the knowledge changes, a worker prepares the inputs of the scheduler from the project (`kirin-app/src/analysis/decode/inputs.rs`): the classified ranges, the seeds, and the functions that the user created. Each batch then runs `run_batch` with the current baseline and these inputs.

**23. Update the queue.** The batch starts from a clone of the baseline and brings the queue up to date:

- The first batch fills the queue with the known functions, ordered so that the function at the cursor comes first.
- New classifications remove functions from the queue or add them back.
- New seeds are added to the program, and the code that they start is queued.
- If the machine is short of memory, the batch pauses decoding (`background/allowance.rs`).

**24. Open the decode session.** In the first batch, `DecodeSession::new` checks the hash of the source once for the whole session. Every later query compares only the stamp, which is much cheaper than hashing the file again.

**25. Start the reference walk.** `references.start` opens a reference server with `Open { purpose: References { peripherals } }`. The engine starts Kuna's reference walk over every function as soon as the program loads. The walk restarts when its roots change, such as when the user creates a function or when pointer discovery (step 32) finds new ones. It starts before decoding, because decoding waits for it.

**26. Read the strings.** In the first batch of an analyzed program that has no strings yet, `DecodeSession::discover_strings` sends the one-off query `Query::Strings` and adds the engine's string inventory to the program.

**27. Decode jobs.** `decode_jobs` decodes queued jobs until the batch budget runs out. The budget is four times the cost of the batch overhead, clamped between 250 ms and 8 s, so that the overhead stays near a fifth of the batch.

- A job is a group of touching known functions within 64 KiB, the code of a seed, or one function of a raw image.
- A job waits until the reference walk has reached its function. If the function at the cursor is not reached yet, Kirin sends `References { first }` so that the walk visits it next.
- Worker threads decode the jobs in parallel. There are twice as many workers as engines, so that Kirin converts engine output while the engines work. The workers run at the priority of background engines.
- Each job runs `DecodeSession::decode_walked`. It lifts each run of code that the walk decoded as a window of its own with `Request::Lift`, and then converts the instructions and builds the blocks as in step 17.
- When the job of the function at the cursor finishes, the batch stops choosing jobs, so that the function the user is looking at is published as soon as possible.
- `DecodeSession::apply` adds the code of every finished job to the program. Automatic data that overlaps decoded code is removed. A job that failed is queued again for a retry.

If there was nothing to decode, the batch waits for the reference walk instead of publishing an unchanged program.

**28. Follow the walk.** `follow_walk` queues the functions that the walk found or grew since the last batch. A function decoded before the walk reached all of its code is queued again if its listing lacks that code or reads it differently. This includes the entry function from step 17. In a raw image, which has no functions of its own, the entries of the walk become functions.

**29. Merge the references.** `references.merge` adds the references of each `WalkedReferences` answer to `Program::references`. An answer with `complete` set ends the walk and replaces the references of earlier answers, which were provisional.

**30. Run the whole-program passes.** If the batch changed the program, `run_passes` runs:

- `call_targets`, which queues new functions that calls lead to
- `pointer_modes`, which changes the instruction set mode of functions that pointers lead to (e.g. Thumb functions on ARM)
- `data::infer` and `noreturn::infer`, which re-type data and mark functions that never return

Inference reads the whole program, so it runs at most once every 2 s, or eight times the duration of its last run if that is longer. The wait is skipped in the first batch and once the queue is empty.

**31. Wait for a settled program.** Some work needs every known function decoded and the walk finished. It runs only when the queue is empty and the reference server is idle, so that its result does not depend on timing.

**32. Discover functions from pointers.** `discover_pointed` reads code pointers in data and asks the engine to discover functions there (`DecodeSession::discover_functions`). New functions are queued, and the loop continues with step 23.

**33. Match signatures again.** When the queue is empty, `identification_owed` checks for placeholder functions and user-created functions that have not been matched yet. If there are any, `identify` matches them as in step 19.

**34. Publish the batch.** A batch that changed the program builds a new `ProgramView` with a higher revision. The desktop publishes it in `hub.baselines`, and old snapshots are freed on a background thread.

### Stage 4: Composition

**35. Compose the program.** `kirin/src/analysis/classification.rs` watches the baseline and the knowledge of each image. When either changes, a worker applies the knowledge to the baseline (`kirin_app::classification`): user types, classifications, function edits, and seeds. Decoding newly classified code can call the engine, which is why this runs on a worker. If only names changed, only the labels of the previous view are replaced. A request whose inputs change in the meantime is cancelled.

**36. Update the views.** The composed program is published for every view of the image. Each view adopts it and keeps its own state, such as expanded padding and collapsed arrays. Each view then publishes a new `ProgramContext`, and the Inventory, Context, References, and decompiler panels that follow it update.

### Stage 5: Decompiling

**37. Choose the function.** `kirin/src/panels/decompiler/refresh.rs` decides what to decompile as the cursor of the bound program view moves. A request for a selection that has since changed is discarded when it arrives.

**38. Build the request.** `kirin-app/src/decompile/annotations.rs` turns the knowledge of the function into annotations: the saved signature, local names and types, callee prototypes, global types, splits, forced union fields, Display As choices, and call signatures. Local names are matched to variables of the unannotated baseline, which is a decompile of the function without annotations. `kirin-analysis/src/decompile.rs` turns the annotations into directive lines.

**39. Decompile on a server.** The pool returns a decompile server whose key matches the program and its types, and opens one if there is none. On a new server, the engine installs Kirin's types before the load-time passes. Kirin sends `Request::Decompile`. The answer contains the code, its tokens, variables, line mappings, warnings, and the outcome of each directive.

**40. Layer the knowledge onto the output.** Kirin replaces engine names with the project's labels, inserts function and local comments, links tokens to addresses and declarations, and marks the regions that the user can edit. The decompiler panel then shows the result.

## kirin-core: the domain model

`kirin-core` contains the types that every other crate shares. It does no I/O and does not depend on the engine or on UI code.

### Terms

| Term | Type | Meaning |
| --- | --- | --- |
| Program | `program::Program` | Snapshot of one image: memory, regions, linkage, functions, instructions, data, references, types, and debug info. |
| Region | `program::Region` | A named, contiguous range of the address space with read, write, and execute permissions (e.g. a section or segment). |
| Memory block | `program::MemoryBlock` | A range of mapped bytes. Its bytes are a slice of the memory-mapped source file. |
| Overlay | `program::MemoryOverlay` | Memory of another address space, or an alternative mapping of the same addresses. |
| Load fixup | `program::LoadFixup` | Bytes that the loader writes over the file (e.g. relocated pointers). |
| Function | `program::Function` | A function that analysis found or the user created, with its start, extent, and flags such as `noreturn`. |
| Instruction | `program::Instruction` | A decoded instruction with its mnemonic, operands, flow, and references. |
| Defined data | `program::DefinedData` | A typed data item at an address. |
| Data type | `data::DataType` | The type of a data item: a scalar, a string, an array, or a typed item. Its text form (`u32`, `ascii`, …) appears in project values. |
| Data evidence | `data::DataEvidence` | Facts from the loader about data (e.g. relocated pointers), from which data inference builds the automatic data. |
| Linkage | `linkage::Linkage` | Imports and exports of the program. |
| Type table | `types::TypeTable` | Named types (`TypeDef`), keyed by `TypeId`. |
| Type expression | `types::TypeExpr` | A reference to a type: a scalar, a pointer, an array, or a named type by ID. |
| Debug info | `types::DebugInfo` | Types, signatures, globals, and locals read from DWARF or PDB. |
| Analysis options | `analysis::AnalysisOptions` | DWARF and PDB on or off, discovery lanes, signature files, the SVD file, and the entry of a raw image. |
| Raw image | `raw_image::RawImage` | The import settings of a file without a recognized header: target, instruction set, and memory map. |
| Location | `Location` | Image identity, address space, and address. |
| Selection | `Selection` | `Object` (a cursor), `Range`, or `Ranges`. |
| Decompiler output | `decompiler::DecompilerOutput` | Decompiled code with its tokens, variables, line mappings, and warnings. |
| Annotation | `decompiler::Annotation` | A user fact that Kirin passes to the engine with a decompile request (e.g. a local rename, a prototype, or a forced union field). |
| Token | `decompiler::Token` | A span of decompiled text with what it stands for: an instruction address, a callee, a variable, a declaration, a type, or a field. |
| Variable | `decompiler::Variable` | A variable of decompiled code, with its engine name, kind, argument index, stack offset, size, and the lines where it appears. |

### The `Program` snapshot

```mermaid
classDiagram
    class Program {
        image: String
        name, architecture, address_space
        language: Option~String~
        entry: u64
        revision: u64
        analysis: Option~AnalysisOptions~
        raw_image: Option~RawImage~
        member: Option~ArchiveMember~
        regions: Vec~Region~
        overlays: Vec~MemoryOverlay~
        memory: Vec~MemoryBlock~
        load_fixups: Vec~LoadFixup~
        evidence: DataEvidence
        linkage: Linkage
        functions: Functions
        instructions: Instructions
        references: InstructionReferences
        data: Arc~DefinedDataList~
        types: Arc~TypeTable~
        debug: Arc~DebugInfo~
        labels: LabelMap
        seeds, inner_entries, object_sections
    }
```

Fields fall into three groups:

- **The loader interpretation:** `regions`, `overlays`, `memory`, `load_fixups`, `linkage`, `labels`, `evidence`, and `object_sections`. These are read from the file.
- **Derived analysis:** `functions`, `instructions`, `references`, `data`, `debug`, `seeds`, and `inner_entries`. Analysis writes these fields, and Kirin stores them in the analysis cache.
- **Composed fields:** `types` contains the debug-info types. Composition adds the user's types from the project. It is never cached, because the project is its only source.

`memory` is not cached either. Its blocks are slices of the memory-mapped source file, and Kirin rebuilds them from the file when it restores a cached analysis. `load_fixups` is cached separately for that reason. The restored memory must match what the decompiler reads, including the bytes that the loader wrote over the file.

Large fields such as `data`, `types`, and `debug` are behind an `Arc`, so cloning a program for a new revision is cheap. Code that changes them copies them first with `Arc::make_mut`.

### Identity

Every identity is a content hash in the form `sha256:<hex>`.

```mermaid
flowchart LR
    F["sample (file bytes)"] -->|sha256| SID["source identity"]
    SID -->|"ordinary executable:<br/>same value"| IID["image identity"]
    SID -->|"raw image: hash with<br/>target, ISA, memory map"| IID2["image identity"]
    A["libfoo.a"] -->|"archive identity +<br/>member selector"| IID3["image identity"]
```

In the sample run, the source and the image had the same identity, `sha256:8cf341bf…0a4`, because the file is an ordinary executable.

## kirin-project: the project file

`kirin-project` stores user knowledge in `.kirin` files. A project is an SQLite database with application ID `KIRN` (`PRAGMA application_id=1263096398`) and schema version 2 (`PRAGMA user_version=2`). The schema is in `kirin-project/src/schema.sql`.

`kirin-project` treats properties as opaque text. It stores and versions them, and only `kirin-app::knowledge` interprets them.

### Terms

| Term | Type | Meaning |
| --- | --- | --- |
| Store | `Store` | An open SQLite connection to a project file. No other code reads or writes project files. |
| Project | `Project` | An in-memory copy of a project at one revision: assertions, sources, images, extension data, and undo labels. |
| Assertion key | `AssertionKey` | A `Location` and a property name. |
| Assertion | `Assertion` | A value and its `Origin`. |
| Origin | `Origin` | `User`, `Extension(name)`, or `Imported(label)` (e.g. a header file or `debug info`). |
| Change | `Change` | The value of one key before and after a transaction. |
| Transaction | `Transaction` | One undo step with a label (e.g. "Edit name"). |
| Extension data | `ExtensionData` | A JSON document stored under a namespace, with a schema version. |
| Source file | `SourceFile` | An embedded file: its identity, name, original path, and bytes. |
| Image identity | `ImageIdentity` | A row of `images`: the image, its source, its processor, and the engine version it was imported with. |

### Tables

```mermaid
erDiagram
    project_meta {
        int singleton "always 1"
        int revision "bumped by every commit"
        int cursor "last applied transaction"
    }
    sources {
        text id PK "sha256:…"
        text name
        text original_path
        int size
        blob bytes "the whole file"
    }
    images {
        text id PK "image identity"
        text original_path
        text sha256
        text processor
        text processor_version "engine tag"
        text abi
        text primary_source FK
    }
    assertions {
        text image PK
        text address_space PK
        blob address PK "8 bytes, big-endian"
        text property PK
        text value
        text origin_kind "user, extension, or imported"
        text origin_source
    }
    transactions {
        int id PK
        text label
    }
    changes {
        int transaction_id PK
        int ordinal PK
        text image
        text address_space
        blob address
        text property
        text before_value
        text after_value
    }
    extension_data {
        text namespace PK
        int schema_version
        text payload "JSON"
    }
    sources ||--o{ images : "primary_source"
    images ||--o{ assertions : "image"
    transactions ||--|{ changes : "transaction_id"
    images ||--o{ changes : "image"
```

- **`sources`** contains the bytes of every backing file. A project therefore opens even when the original file is gone.
- **`images`** contains one row for each program in the project.
- **`assertions`** contains the current knowledge. The primary key is the full assertion key, so each location has at most one value for each property.
- **`transactions` and `changes`** contain the undo history. Each change contains the value before and after, with its origin. The index `changes_by_location` sorts the changes by location for history queries.
- **`extension_data`** contains settings that belong to an image but not to an address.
- **`project_meta`** contains the revision and the undo cursor.

Addresses are stored as 8-byte big-endian blobs, so SQLite sorts them in address order.

### A real project

These are the tables of the sample project after four edits: a rename, a comment, a function edit, and a new structure type.

`sources` (the bytes column is the whole 12,792-byte executable):

| id | name | original_path | size |
| --- | --- | --- | --- |
| `sha256:8cf341bf…0a4` | `sample` | `…/archcap/sample` | 12792 |

`images`:

| id | processor | processor_version | abi | primary_source |
| --- | --- | --- | --- | --- |
| `sha256:8cf341bf…0a4` | `X86_64` | `kirin-v1.1017.5` | `unknown` | `sha256:8cf341bf…0a4` |

`assertions`:

| image | address_space | address | property | value | origin_kind |
| --- | --- | --- | --- | --- | --- |
| `sha256:8cf3…` | `kirin.types` | `0000000000000001` | `type.definition` | `{"name":"point","kind":{"Struct":{…}},…}` | `user` |
| `sha256:8cf3…` | `ram` | `0000000000401160` | `analysis.function` | `{"noreturn":false}` | `user` |
| `sha256:8cf3…` | `ram` | `0000000000401160` | `annotation.name` | `checksum` | `user` |
| `sha256:8cf3…` | `ram` | `000000000040119B` | `annotation.comment` | `Entry after libc start-up` | `user` |

`transactions` and `changes`:

| id | label | | ordinal | address | property | before | after |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | Edit name | | 0 | `0x401160` | `annotation.name` | *(null)* | `checksum` |
| 2 | Edit comment | | 0 | `0x40119b` | `annotation.comment` | *(null)* | `Entry after libc start-up` |
| 3 | Edit function | | 0 | `0x401160` | `analysis.function` | *(null)* | `{"noreturn":false}` |
| 4 | Add struct point | | 0 | `1` (type ID) | `type.definition` | *(null)* | `{"name":"point",…}` |

`extension_data`:

| namespace | schema_version | payload |
| --- | --- | --- |
| `kirin.analysis` | 1 | `{"images":{"sha256:8cf341bf…":{"dwarf":true,"entry":null,"folder":true,"lanes":"automatic","pdb":true,"signatures":[],"svd":null}},"manual":[]}` |

`project_meta`: revision 5, cursor 4. Creating the project was one commit without an undo step, and each of the four edits was another.

The full value of the type assertion is the serde JSON of a `kirin_core::types::TypeDef`:

```json
{
  "name": "point",
  "kind": {
    "Struct": {
      "size": 8,
      "fields": [
        { "offset": 0, "name": "x", "ty": { "Scalar": { "Signed": 4 } }, "comment": "", "bits": null },
        { "offset": 4, "name": "y", "ty": { "Scalar": { "Signed": 4 } }, "comment": "", "bits": null }
      ]
    }
  },
  "comment": "",
  "provenance": "User"
}
```

### Properties

Property names are namespaced. Composition applies `annotation.*` properties as names, comments, and decompiler annotations, which leave the code and data of the program unchanged. It applies `analysis.*` properties by changing what the program contains, so the program is rebuilt when one of them changes. The code that reads and writes each property is in `kirin-app/src/knowledge`.

| Property | Location | Value | Module |
| --- | --- | --- | --- |
| `annotation.name` | The named address | Plain text | `knowledge/mod.rs` |
| `annotation.comment` | The commented address | Plain text | `knowledge/mod.rs` |
| `annotation.function-comment` | Function start | Plain text | `knowledge/mod.rs` |
| `annotation.signature` | Function start | JSON `Signature` | `knowledge/signatures.rs` |
| `annotation.local-name.<selector>` | Function start | JSON `LocalName` | `knowledge/locals.rs` |
| `annotation.local-type.<selector>` | Function start | JSON `LocalType` | `knowledge/signatures.rs` |
| `annotation.local-comment.<selector>` | Function start | JSON | `knowledge/local_comments.rs` |
| `annotation.local-split.<…>` | Function start | JSON `Split` | `knowledge/splits.rs` |
| `annotation.union-field.<…>` | Function start | JSON `UnionField` | `knowledge/union_fields.rs` |
| `annotation.call-signature.<…>` | Function start | JSON | `knowledge/call_signatures.rs` |
| `annotation.display-as.<…>` | Function start | JSON | `knowledge/constant_display.rs` |
| `annotation.decompiler-language` | Function start | Output language (e.g. Rust) | `knowledge/language.rs` |
| `analysis.classification` | Range start | `code`, `undefined`, or `data:<type>` (e.g. `data:u32`, `data:ascii`) | `knowledge/classification.rs` |
| `analysis.range-end` | Range start | Exclusive end address in decimal | `knowledge/classification.rs` |
| `analysis.function` | Function start | JSON `FunctionEdit` (`deleted`, `end`, `noreturn`, `isa`) | `knowledge/functions.rs` |
| `analysis.seed` | Seed address | JSON `Seed` with an optional instruction set (`isa`) | `knowledge/seeds.rs` |
| `analysis.memory-layout` | Address 0 of the image | JSON memory layout | `knowledge/memory.rs` |
| `type.definition` | Space `kirin.types`, address = `TypeId` | JSON `TypeDef`, or `null` for a deleted type | `knowledge/types.rs` |

Two conventions need a word of explanation:

- **Local variables are keyed by selector and matched by evidence.** A selector is the engine's name for the variable in the unannotated baseline (e.g. `v1` or `pts`). The value also contains the variable's evidence (its kind, argument index, stack offset, and size) and the engine version. When a later decompile prints different names, Kirin matches the saved record to its variable by evidence, not by spelling. A record that no longer matches exactly one variable is reported as needing reconciliation.
- **Types live in their own address space.** A type has no address, so `knowledge/types.rs` stores each type at `kirin.types:<TypeId>`. A user edit to a debug-info type is stored under the same ID, so that every existing reference to the type still resolves.

The extension namespaces are:

| Namespace | Payload |
| --- | --- |
| `kirin.analysis` | `{"images": {image: AnalysisOptions}, "manual": [image]}`. An image missing from `images` has only been loaded. An image in `manual` is labeled by hand and left unanalyzed on purpose. |
| `kirin.members` | `{"members": {image: selector}}` for images that are members of a static library. |
| `kirin.raw-import` | The `RawImage` settings of each raw image (schema 4). |

### Edits, undo, and revisions

Every edit is one transaction. `Store` checks the caller's expected revision first, so an edit based on stale state is refused instead of overwriting a newer one.

```mermaid
sequenceDiagram
    participant Caller as Knowledge::edit
    participant Store
    participant DB as SQLite

    Caller->>Store: commit(expected_revision = 4, label, changes)
    Store->>DB: BEGIN IMMEDIATE
    Store->>DB: SELECT revision, cursor FROM project_meta
    alt revision ≠ 4
        Store-->>Caller: Err(stale revision)
    else
        Store->>DB: DELETE transactions after cursor (drop the redo branch)
        Store->>DB: INSERT transaction, changes (before/after)
        Store->>DB: UPSERT or DELETE assertions
        Store->>DB: UPDATE project_meta (revision + 1, cursor = new id)
        Store->>DB: COMMIT
        Store-->>Caller: Project at revision 5
    end
```

Undo applies the `before` values of the transaction at the cursor and moves the cursor back. Redo applies the `after` values of the next transaction. Both raise the revision.

### Working copies

An open project is never edited in place. `kirin-app/src/project/working.rs` copies it into the state folder, and all edits go to that copy.

```
$XDG_STATE_HOME/kirin/working/
├── 568842-18f0930469cd9288-0.kirin        working copy (SQLite)
├── 568842-18f0930469cd9288-0.kirin.json   owner metadata
└── 568842-18f0930469cd9288-0.kirin.lock   held while a process uses the copy
```

The owner metadata contains the path of the project file and the revision that was last saved:

```json
{
  "file": "/…/archcap/sample.kirin",
  "name": "sample",
  "saved": 5
}
```

Saving writes the working copy to the project file. A project has unsaved changes while its revision is higher than `saved`. If no running process holds the lock of a copy, the Kirin process that used it stopped without closing the project. Kirin offers to recover such a copy at its next start.

## kirin-engine-protocol: talking to the engine

`kirin-engine-protocol` defines every message between Kirin and the engine. Both executables are built from the same definitions, and the encoding is postcard, which is not self-describing.

### Terms

| Term | Meaning |
| --- | --- |
| Frame | A little-endian `u32` length followed by that many bytes of postcard. |
| `Hello` | The first frame that the engine writes on every transport. It contains `PROTOCOL` and the pinned Kuna tag (`ENGINE`). |
| `PROTOCOL` | A version number written by hand (currently 1). Developers raise it with any change to the encoded form of a message. |
| `ENGINE` | The tag of the Kuna fork that the engine is built with (e.g. `kirin-v1.1017.5`). A build script reads it from `kirin-engine/Cargo.toml`. |
| `Input` | The program to load: a file, an optional archive member, an optional memory map, an instruction set, Kuna options, and declared functions. |
| `MemoryMap` | Regions that the engine maps directly: an address, permissions, and a backing (file bytes or zero-filled memory). |
| `Query` / `Reply` | The request and answer of a one-off run. |
| `Open` / `Opened` | The first request and answer of a server. |
| `Purpose` | What a server is for: `Decompile`, `Decode`, or `References`. |
| `Envelope<T>` | A request or answer with an ID that pairs the two, and a `background` flag. If the flag is set, the server runs the work at a lower priority. |
| `Request` / `Answer` | The messages after `Open`. Each request variant has a matching answer variant. |
| `Failure` | `Engine(message)`, `OutOfMemory`, or `Cancelled`. |
| Directive | A line of text with one fact for the decompiler (e.g. `name v1 total`). See [Directives](#directives). |
| Window | A range of code to lift, bounded by an instruction count and a byte count. |
| `LoadFacts` | Facts that the engine learned while loading: fixups, unwind extents, data pointers, `noreturn` imports, and the layout of a relocatable object. |

### Framing

Here are the first bytes that a decode server wrote in the sample run:

```
00000000: 1100 0000 010f 6b69 7269 6e2d 7631 2e31  ......kirin-v1.1
00000010: 3031 372e 350a 0000 0000 183d f433 aee5  017.5......=.3..
00000020: af3f 00…
```

| Bytes | Meaning |
| --- | --- |
| `11 00 00 00` | Frame length 17. |
| `01` | `Hello.protocol` = 1 (a postcard varint). |
| `0f` `kirin-v1.1017.5` | `Hello.engine`: a 15-byte string. |
| `0a 00 00 00` | Frame length 10. |
| `00` | `Result::Ok`. |
| `183d f433 aee5 af3f` | `Opened.seconds` as an `f64` (0.0623). |
| `00` | `Opened.refused`: an empty list. |

The encoding of `Hello` never changes. Kirin can therefore read the hello of any engine and refuse one whose protocol or tag differs from its own, instead of failing later with a decode error.

### One-off queries

```mermaid
sequenceDiagram
    participant K as kirin-analysis (engine::process)
    participant E as kirin-engine (no arguments)
    K->>E: spawn, with memory cap and time limit
    E-->>K: Hello { protocol: 1, engine: "kirin-v1.1017.5" }
    K->>E: Query::Discover { input, lanes }
    E-->>K: Ok(Reply::Discovered(Discovery { … }))
    Note over E: exits
```

| Query | Reply | Used for |
| --- | --- | --- |
| `Discover { input, lanes }` | `Discovered(Discovery)` | Function discovery and load facts during analysis. |
| `Strings { input }` | `Strings(Vec<FoundString>)` | The strings inventory. |
| `Demangle { names }` | `Demangled(Vec<Option<String>>)` | Demangling loader symbols. `None` means the name was not mangled. |
| `SvdRegisters { path }` | `SvdRegisters(Vec<DataSymbol>)` | Peripheral registers of a CMSIS-SVD file. |
| `ArchiveMembers { path }` | `ArchiveMembers(Vec<ArchiveMember>)` | The members of a static library. |
| `Targets` | `Targets(Vec<Target>)` | The processors that a raw image can be imported for. |

The discovery exchange of the sample run, abbreviated:

```rust
// Kirin → engine
Query::Discover {
    input: Input {
        file: "/…/archcap/sample",
        member: None, memory_map: None, isa: None, mode: None,
        options: [], functions: [],
    },
    lanes: None,
}

// engine → Kirin
Ok(Reply::Discovered(Discovery {
    target: "x86:LE:64:default:gcc",
    error: None,
    functions: [
        Function { name: "_init",   address: 0x401000, size: 27 },
        Function { name: "puts",    address: 0x401040, size: 16 },
        Function { name: "_start",  address: 0x401060, size: 48 },
        Function { name: "compute", address: 0x401160, size: 59 },
        Function { name: "main",    address: 0x40119b, size: 106 },
        // … 15 functions in total
    ],
    load_facts: LoadFacts { /* fixups, unwind extents, data pointers, noreturn imports */ },
}))
```

### Servers

A server loads one program for one purpose and then answers requests. Loading is most of the cost of a decompile or a decode. A server therefore saves the load on every request after the first.

```mermaid
sequenceDiagram
    participant P as server pool (kirin-analysis)
    participant S as kirin-engine serve
    participant C as forked child
    P->>S: spawn "kirin-engine serve"
    S-->>P: Hello
    P->>S: Open { input, purpose, memory }
    Note over S: loads the program once
    S-->>P: Ok(Opened { seconds, refused })
    P->>S: Envelope { id: 1, body: Request::Decompile(…) }
    S->>C: fork
    C-->>P: Envelope { id: 1, body: Answer::Decompiled(…) }
    P->>S: Envelope { id: 2, body: Request::Decompile(…) }
    S->>C: fork
    Note over P: the caller cancels request 2
    P->>S: Envelope { id: 2, body: Request::Cancel }
    Note over S,C: the server kills the child of request 2
    S-->>P: Envelope { id: 2, body: Answer::Failed(Cancelled) }
    Note over P: no longer waiting on id 2, drops the answer
```

| Purpose | Loads the program | Requests |
| --- | --- | --- |
| `Decompile { types, directives, svd }` | With Kirin's types installed before the load-time passes, so that debug info adopts them. | `Decompile`, `Identify`, `SignatureRecords`, `WriteSignatures` |
| `Decode` | As `kuna raw-pcode` does, without the discovery walk. For a linked program, Kirin passes a memory map of its executable regions, which the engine loads much faster than the whole file. | `Lift(Vec<Window>)`, `Disassemble(Window)` |
| `References { peripherals }` | As `kuna xrefs` does, and starts the reference walk right away. | `References { first }` returns what the walk found since the previous request. With `first`, Kirin asks the walk to visit a function next. |

Kirin pools servers by everything their load depends on: the executable, the input, and the purpose (`engine::server::Key`). A change to the user's types changes the `Decompile` purpose, so the next decompile starts a new server.

### Example: decoding the entry function

The first listing of the sample run came from a decode server. Kirin sent a memory map of the executable regions instead of the file, and asked for the 48 bytes of `_start`:

```rust
// Kirin → engine
Open {
    input: Input {
        file: "/…/archcap/sample",
        memory_map: Some(MemoryMap {
            target: "x86:LE:64:default:gcc",
            regions: [
                Region { address: 0x401000, backing: File { path: "/…/sample", offset: 4096, length: 27 },
                         write: false, execute: true },
                Region { address: 0x401060, backing: File { path: "/…/sample", offset: 4192, length: 421 },
                         write: false, execute: true },
                // …
            ],
        }),
        // …
    },
    purpose: Purpose::Decode,
    // …
}
// engine → Kirin
Ok(Opened { seconds: 0.062, refused: [] })

// Kirin → engine
Envelope { id: 1, body: Request::Lift([Window { start: 0x401060, count: Some(48), bytes: Some(48) }]), background: false }

// engine → Kirin
Envelope { id: 1, body: Answer::Lifted([Lifted {
    spaces: ["register", "const", "unique", "ram"],
    instructions: [
        Instruction { address: 0x401060, bytes: [f3 0f 1e fa], mnemonic: "ENDBR64", operands: "",        ops: 0, … },
        Instruction { address: 0x401064, bytes: [31 ed],       mnemonic: "XOR",     operands: "EBP,EBP", ops: 10, … },
        Instruction { address: 0x401066, bytes: [49 89 d1],    mnemonic: "MOV",     operands: "R9,RDX",  ops: 1, … },
        // … with the p-code ops of each instruction
    ],
    // …
}]), background: false }
```

### Example: decompiling with annotations

Kirin decompiled `compute` with a comment and a prototype. The prototype names the function `checksum`, but the engine prints the function's symbol name. Kirin replaces names with the user's labels after the answer arrives (see [Decompiling](#decompiling)).

```rust
// Kirin → engine
Open {
    input: Input { file: "/…/archcap/sample", options: [("structdefs", "on")], /* … */ },
    purpose: Purpose::Decompile {
        types: EngineTypes { declarations: [], records: [] },
        directives: [],
        svd: None,
    },
    memory: Some(3318556262),
}
// engine → Kirin
Ok(Opened { seconds: 0.055, refused: [] })

// Kirin → engine
Envelope { id: 1, background: false, body: Request::Decompile(Decompile {
    address: 0x401160,
    program:  ["prototype 0x401160 int checksum(int *pts, int n)"],
    function: ["comment 0x401160 Sums x*y over the points"],
    language: None,
    splits: [],
    facets: [],
}) }

// engine → Kirin
Envelope { id: 1, background: false, body: Answer::Decompiled(Decompiled {
    language: "c-language",
    directives: [
        DirectiveOutcome { directive: "prototype 0x401160 int checksum(int *pts, int n)", status: "applied", detail: None, fatal: false },
        DirectiveOutcome { directive: "comment 0x401160 Sums x*y over the points",       status: "applied", detail: None, fatal: false },
    ],
    splits: [],
    facets: [],
    function: Ok(DecompiledFunction {
        name: "compute",
        code: "int compute(int *pts,int n)\n{\n  int *v1; // rsi\n  int v2; // eax | ecx\n  …",
        ranges: [(0x401160, 0x40119b)],
        warnings: ["branch-flip: … · line 7 · 0x401162"],
        line_mappings: [LineMapping { line: 7, addresses: [0x401162] }, /* … */],
        variables: [
            Variable { name: "pts", kind: "arg", arg_index: Some(0), size: 8, ty: Some("int *"), /* … */ },
            Variable { name: "n",   kind: "arg", arg_index: Some(1), size: 4, ty: Some("int"),   /* … */ },
            Variable { name: "v1",  kind: "register", size: 8, /* … */ },
            // …
        ],
        tokens: [ /* span, kind, address, callee, variable, declaration, type, field */ ],
        // …
    }),
}) }
```

The decompiled code, as the engine printed it:

```c
int compute(int *pts,int n)
{
  int *v1; // rsi
  int v2; // eax | ecx

                    /* Sums x*y over the points */
  if (1 <= n) { // branch-flip
    v1 = &pts[n * 2L];
    v2 = 0;
    do {
      v2 += *pts * pts[1];
      pts = &pts[2];
    } while (pts != v1);
  }
  else {
    v2 = 0;
  }
  return v2;
}
```

### Directives

Kirin turns most annotations into directive lines (`kirin-analysis/src/decompile.rs`). Splits and forced union fields are not directives. Kirin sends them in their own fields of `Decompile`. The `comment` and `prototype {function}` examples come from the sample run. The others show the format with made-up values.

| Annotation | Directive | Scope |
| --- | --- | --- |
| `RenameLocal { selector, name }` | `name v1 total` | Function |
| `Comment { address, text }` | `comment 0x401160 Sums x*y over the points` | Function |
| `Retype { selector, declaration }` | `type v1 struct point *` | Function |
| `Prototype { declaration }` | `prototype {function} int checksum(int *pts, int n)`, where Kirin fills in the address | Program, for this request |
| `PrototypeAt { address, declaration }` | `prototype 0x401040 int puts(const char *s)` | Program, for this request |
| `GlobalType { address, declaration }` | `data 0x402010 char greeting[17]` | Program, for this request |
| `DisplayAs { constant, display }` | `format 0x401170 hex 0x2a`, or `equate:<names>` for enumeration names | Function |
| `CallSignature { address, declaration }` | `callproto 0x4011c0 int printf(const char *fmt, int x)` | Function |
| `Split(Split)` | `Decompile::splits` | Request field |
| `UnionField(UnionField)` | `Decompile::facets` | Request field |

Each directive comes back with a `DirectiveOutcome` that contains its status and an optional detail. Kirin reports refused directives to the user. An outcome marked `fatal` means that the directive stopped the decompile.

### Example: the reference walk

A reference server starts walking as soon as it opens. Each `References` request returns the functions that the walk finished since the previous request. Background decoding asks for the function it is waiting on, so that function is walked next.

```mermaid
sequenceDiagram
    participant W as background decoding (walk.rs)
    participant R as reference server
    W->>R: Open { purpose: References { peripherals } }
    Note over R: walk starts on its own thread
    R-->>W: Ok(Opened)
    W->>R: Envelope { id: 1, References { first: Some(0x401160) } }
    R-->>W: Envelope { id: 1, References(WalkedReferences { functions walked so far }) }
    W->>R: Envelope { id: 2, References { first: None } }
    R-->>W: Envelope { id: 2, References(… , complete) }
```

## kirin-engine: the engine process

`kirin-engine` is the only crate that depends on Kuna. It converts protocol messages into calls into Kuna and converts the results back. `agents/docs/engine.md` covers it in depth.

### Terms

| Term | Meaning |
| --- | --- |
| Kuna | The decompiler that the engine is built on. Kirin uses a fork, `github.com/kirin-re/kuna`, which adds a small series of patches. |
| Spec | A compiled SLEIGH processor description. The engine embeds the specs and unpacks them into the cache folder at startup. |
| Language ID | A SLEIGH target in the form `processor:endian:size:variant:compiler` (e.g. `x86:LE:64:default:gcc`). |
| P-code | The intermediate language that SLEIGH lifts instructions to. Decode answers contain raw p-code for each instruction. |
| Observer | The hook in the fork (`kuna_console::kirin_observer`) that lets the engine apply splits and forced union fields and record what each token means. |
| Marks | What the observer records about a decompile: split and facet outcomes, and the meaning of each token (`decompile/marks`). |
| Token map | Kuna's record of which variable, call, or instruction each span of output stands for. |

### Modes and modules

```mermaid
flowchart TD
    main["main.rs: look at the arguments"]
    main -->|"no arguments"| query["query/: read one Query,<br/>write one Reply or Failure"]
    main -->|"serve"| server["server/: read Open,<br/>then request envelopes until EOF"]
    main -->|"anything else"| cli["Kuna command line<br/>(--jobs workers, debugging)"]
    server --> fork["server/fork.rs<br/>a forked child per request (Unix)"]
    server --> serial["server/serial.rs<br/>one request at a time (elsewhere)"]
    server --> refs["references.rs<br/>the walk on its own thread"]
    fork --> decode["decode.rs: Lift, Disassemble"]
    fork --> decompile["decompile/: types, marks, function"]
    fork --> signatures["signatures/: Identify, SignatureRecords, WriteSignatures"]
```

Kuna prints notes to stdout from deep inside its passes. The engine therefore moves its stdout to stderr at startup and writes frames to a copy of the original descriptor (`kirin-engine/src/output.rs`).

On Unix, each server request runs in a forked child on a copy of the loaded program. This has three effects:

- State that a request leaves in the program (e.g. an interned type or a callee prototype) is discarded with the child.
- A crash or an allocation failure ends only that request. The child runs under a data limit, and a child that aborts is reported as `Failure::OutOfMemory`.
- Requests run in parallel. On a `Cancel` request, the server kills only the child of the cancelled request.

## kirin-analysis: loading, analysis, and engine orchestration

`kirin-analysis` turns a file into a `Program`, and the other crates run the engine through it. It does not depend on projects or UI code.

### Terms

| Term | Type or module | Meaning |
| --- | --- | --- |
| Engine | `Engine` | A handle to the engine executable, with the entry points `load`, `analyze_with`, `load_raw`, `analyze_raw`, and `decompile_with_annotations`. |
| Analysis | `Analysis` | The result of opening a program: the `Program`, the canonical input path, and notes for the user. |
| Cancellation | `Cancellation` | A shared flag. Setting it stops every run that holds a clone of the flag. |
| Loader | `load/` | Code that reads a container (ELF, PE, Mach-O, COFF, `ar`) the way the operating system or linker lays it out. |
| Discovery | `Query::Discover` | The engine's function inventory. Its **lanes** are parallel discovery workers. |
| First listing | `analyze.rs` | The instructions lifted from the entry function before the analysis result is published (step 17). |
| Decode session | `DecodeSession` | The state of decoding one image across batches. |
| Walked code | `decode/walked.rs` | Code that the reference walk decoded. Decoding lifts each run of walked code as a window of its own, so that the lift stays in step with the walk. |
| Filler | `decode/filler.rs` | Instructions that assemblers and linkers put into alignment gaps, recognized from their p-code. |
| Instruction set mode | `decode/isa.rs` | The decoding mode of code that can switch instruction sets (ARM and Thumb). |
| Data evidence | `load/data_evidence.rs` | Facts about data that the loader finds in symbol tables and relocations. |
| Data inference | `data.rs` | Typing of data from loader evidence and from the widths of instruction accesses. |
| Debug info | `debug_info/` | DWARF (including separate debug files) and PDB, read into `DebugInfo`. |
| Raw guess | `raw_guess/` | Guesses of raw import settings: the processor, the instruction set, and the load address. |
| Signatures | `signatures/` | FLIRT and Function ID matching, and export of new signature files. |
| Memory policy | `engine/memory.rs` | The cap for each engine run, and the watchdog that enforces it. |
| Gate | `engine/gate.rs` | The limit on concurrent engine runs (two foreground engines, and background engines only while no foreground engine runs or waits). |

### Where the steps run

Every step is explained in order in [The analysis process, step by step](#the-analysis-process-step-by-step). The diagram below sorts those steps by the crate that runs them. `kirin-app` calls into `kirin-analysis` for each engine run.

```mermaid
flowchart LR
    subgraph an["kirin-analysis"]
        load["steps 2–6<br/>source, container,<br/>demangling"]
        discover["steps 11–16<br/>discovery, load facts,<br/>functions, SVD"]
        first["steps 17–18<br/>first listing"]
        session["DecodeSession<br/>steps 24–27, 32"]
    end
    subgraph app["kirin-app"]
        derived["step 19<br/>strings, data, debug info,<br/>signatures"]
        cache["step 20<br/>analysis cache"]
        batches["steps 22–34<br/>batches, walk, passes"]
    end
    load --> discover --> first --> derived --> cache
    cache --> batches
    batches --> session
```

### Running the engine

```mermaid
flowchart TD
    caller["caller (worker thread)"] --> gate{"gate:<br/>foreground or background slot"}
    gate --> kind{"one-off or server?"}
    kind -->|"one-off"| proc["engine/process.rs<br/>spawn, time limit, output limit"]
    kind -->|"server"| pool["engine/server.rs<br/>pool keyed by executable, input, purpose"]
    proc --> mem["engine/memory.rs<br/>cap + watchdog"]
    pool --> mem
    mem --> child["kirin-engine process"]
```

`Engine::discover` finds the executable in this order: the path in Preferences, the `KIRIN_ENGINE` environment variable, `kirin-engine` beside the Kirin executable, and `kirin-engine` on the search path.

Callers receive engine failures as `Error` values. `Error::Memory` means that a run passed its cap, and `Error::Cancelled` means that its cancellation flag was set.

## kirin-app: the headless application

`kirin-app` contains the application logic that does not need a GUI toolkit. It is the lowest crate that depends on both projects and analysis. Its code composes the two into the programs that the desktop shows.

### Terms

| Term | Type or module | Meaning |
| --- | --- | --- |
| Knowledge | `knowledge::Knowledge` | A snapshot of one project. Each edit commits a transaction and returns a new snapshot. Parsed facts are indexed once per snapshot. |
| Property | `knowledge::Property` | One of the free-text annotations: `Name`, `Comment`, or `FunctionComment`. |
| Classification | `knowledge::Classification` | `Code`, `Undefined`, or `Data(DataType)` for a byte range. |
| Function edit | `knowledge::FunctionEdit` | A user change to a function: deleted, end, `noreturn`, or instruction set. |
| Seed | `knowledge/seeds.rs` | An address where the user asked for disassembly. Analysis grows code from it. |
| Composition | `classification/` | Building the program that views show from a baseline and knowledge. Its input is a `ClassificationRequest`. |
| Program view | `program_view::ProgramView` | Headless state of a program panel: its program, listing, graph, cursor, and navigation. |
| Listing | `program_view/linear` | The rows of a linear listing, built from spans so that a large image has no row per byte. |
| Span | `program_view/linear/rows.rs` | A run of addresses with one kind of content (e.g. a function, a data item, or unclassified bytes). Rows are built from a span only when shown. |
| Fold | `program_view/linear` | A collapsible run of padding, array elements, or typed items. |
| Graph | `program_view/graph` | The control-flow graph of one function, laid out with triskel. |
| Reference index | `references::Index` | Cross-references from decoded instructions, the reference walk, and pointers in typed data. |
| Navigation | `navigation::Navigation` | The Back and Forward history of a program view. |
| Binding | `navigation::Binding` | What a dependent panel follows: `FollowActive`, `FollowView(PanelId)`, or `Pinned { selection, revision }`. |
| Program context | `context::ProgramContext` | What a program view publishes for the panels that follow it: its program, reference index, and selection. |
| Command | `commands::Command` | A static description of a command (title, menus, and requirements). The desktop registers the handlers. |
| Key bindings | `keybindings` | The default shortcuts, user overrides, and the effective binding table. |

### Opening and caching

`analysis/open.rs` opens binaries, static library members, and raw images, and keeps the analysis cache. A cache entry is the baseline of one image, encoded with postcard. It is used only when the image identity, the engine version, the analysis options, and `ANALYSIS_VERSION` all match:

```
$XDG_CACHE_HOME/kirin/analysis-35-kirin-v1.1017.5/
└── <sha256 hex of the image identity>.postcard   (Program, source path, notes) without memory blocks or user types
```

`ANALYSIS_VERSION` (currently 35) is raised for any change that makes a fresh analysis differ, including a change to a cached type. After each fresh analysis, Kirin removes the folders of other versions and trims the rest to 4 GiB.

### Background decoding

```mermaid
flowchart LR
    queue["queue<br/>known functions, seeds,<br/>function at the cursor first"] --> batch["batch<br/>Lift windows in parallel"]
    walk["reference server<br/>(walk.rs)"] -->|"WalkedReferences"| merge
    batch --> merge["merge references,<br/>whole-program passes"]
    merge --> pub["new baseline<br/>(revision + 1)"]
    pub -->|"next batch starts<br/>from the published baseline"| batch
```

- Each batch starts from the published baseline and decodes jobs from the queue. The function at the selection of the active view is decoded first.
- The reference walk runs beside decoding. A function decoded before the walk found all of its references is decoded again once the walk adds a reference that its listing lacks.
- `analysis/decode/background/allowance.rs` pauses decoding before the machine runs short of memory.
- A batch that changed the program returns a new `ProgramView` for the desktop to publish.

A batch is explained in full in steps 22 to 34 of [the analysis process](#stage-3-background-decoding).

### Composition

```mermaid
flowchart LR
    B["baseline<br/>(shared Program, rev n)"] --> C["classification::ClassificationRequest<br/>(worker thread)"]
    K["Knowledge<br/>(project rev m)"] --> C
    C --> P["composed Program<br/>user types, classifications,<br/>function edits, seeds applied"]
    P --> V["ProgramView: listing, graph,<br/>labels from annotation.name"]
```

The result of composition depends only on the baseline and the knowledge. Composition runs on a worker thread because decoding newly classified code calls the engine. Some edits need less work. If only names changed, Kirin replaces only the labels of the previous view (`classification/publication.rs`).

### Decompiling

A decompile request goes through three stages, and only the middle one involves the engine:

```mermaid
flowchart LR
    subgraph before["before the request (decompile/annotations.rs)"]
        a1["saved signature → Prototype"]
        a2["local names and types → RenameLocal, Retype"]
        a3["callee prototypes and global types<br/>→ PrototypeAt, GlobalType"]
        a4["splits, union fields, Display As,<br/>call signatures"]
    end
    subgraph engine["engine (decompile server)"]
        d["Decompile → Decompiled"]
    end
    subgraph after["after the answer"]
        l1["labels.rs: project names<br/>in place of engine names"]
        l2["comments.rs: function and<br/>local comments"]
        l3["references.rs, members.rs, symbols.rs:<br/>what each token leads to"]
        l4["declarations.rs, fields.rs:<br/>editable regions"]
    end
    before --> engine --> after
```

- The request is built from knowledge: the saved signature, the names and types of locals, and the prototypes and global types that the function uses. Kirin adds a note when a type had to be approximated for the engine.
- Local names are resolved against the **unannotated baseline** of the function, which is a decompile without user annotations. Kirin applies a saved name to the variable whose evidence matches. A saved name therefore still applies after an engine change renames the variables.
- After the answer, Kirin adds what the engine does not use: project labels, function and local comments, and links from tokens to addresses and declarations.
- A request whose selection has since changed is discarded when it arrives.

### Edits from the decompiler

The user can type directly in the decompiled code. A **draft** is an inline edit of one field (a name, a comment, or a declaration) in the otherwise immutable output (`decompile/draft`). Saving a draft turns it into one knowledge edit and one undo step (`decompile/edits.rs`).

## kirin: the desktop application

`kirin` is the GUI, built on zgui (a reactive UI toolkit), zgui-ui (its component library), zgui-editor (the code editor), and zdock (the dock). Its shared parts and conventions are described in `agents/docs/ui.md`.

### Terms

| Term | Type or module | Meaning |
| --- | --- | --- |
| App | `state::App` | The handle to all shared state and services. Code reaches it through `App::get()`. |
| Hub | `state::Hub` | Shared signals for program views, projects, baselines, decoding progress, and activity. |
| Signal | zgui `RwSignal` | A reactive value. A view that reads a signal updates when the signal changes. Reads outside views use the `_untracked` forms. |
| Panel | `panels/` | A dock panel: `program`, `decompiler`, or a panel bound to a program view (Inventory, Context, References, Strings, Follow target, Memory regions, Types). |
| Panel model | `state::panels` | The state of a panel. It outlives the panel's view, which the dock mounts again whenever the panel moves. |
| Panel kind | e.g. `"program"`, `"decompiler"` | The registered name by which Kirin saves and restores panels in the session. |
| Main window | `workspace/` | A window with a title bar, a menubar, a dock, and a status bar. Each main window opens at most one project. |
| Detached window | `workspace/detached.rs` | A window with its own dock, for panels that the user moved out of a main window. |
| Dialog window | `state::dialog_windows` | A window that exists at most once, such as Preferences. |
| Form | `forms/` | A popover or window that edits one thing (e.g. a rename). Forms save through a `Submission`. |
| Baseline | `state::hub::Baseline` | The latest program view of an image from background decoding, with its notes. |

### Shared state

```mermaid
flowchart TB
    App["App (App::get())"]
    App --> Hub
    App --> Panels["panels: models of open panels"]
    App --> Commands["commands: handler registry"]
    App --> Keymap["keymap: effective bindings"]
    App --> Prefs["prefs: preferences signal"]
    App --> Services["decode, classification, analysis, cleanup"]
    Hub --> sources["sources: which program view each panel follows"]
    Hub --> contexts["contexts: ProgramContext per program view"]
    Hub --> projects["projects: open projects and their Knowledge"]
    Hub --> baselines["baselines: latest baseline per image"]
    Hub --> decoding["decoding: images being decoded"]
    Hub --> activity["activity: status bar messages"]
```

Each part of the hub is its own signal, so a panel updates only when something it reads changes.

### Windows and panels

```mermaid
flowchart LR
    subgraph MW["Main window"]
        TB["Title bar + menubar"]
        subgraph Dock["zdock dock"]
            PV["Program view<br/>(linear or graph)"]
            DC["Decompiler"]
            INV["Inventory"]
            CTX["Context"]
            REFS["References"]
        end
        SB["Status bar"]
    end
    PV -- "publishes ProgramContext" --> CTX
    PV --> INV
    PV --> REFS
    PV --> DC
```

The program view is the center of a window. The decompiler and each bound panel have a binding, and Kirin uses it to decide which program view the panel follows. With `FollowActive`, the panel follows the active program view of the window. With `Pinned`, the panel keeps showing one selection (the UI calls this "unlinked").

### Flow of an edit

The steps of a rename show how the layers work together:

```mermaid
sequenceDiagram
    autonumber
    actor User
    participant Form as forms/annotation.rs
    participant PK as project::knowledge::edit
    participant Worker
    participant K as Knowledge (kirin-app)
    participant Store as working copy
    participant Hub as hub.projects
    participant Cls as analysis::classification
    participant Views as program views, panels

    User->>Form: Rename… "checksum", Save
    Form->>PK: edit(image, work)
    PK->>Hub: mark project busy
    PK->>Worker: run work
    Worker->>K: knowledge.edit(rev, program, location, Name, "checksum")
    K->>Store: commit transaction "Edit name"
    Store-->>K: Project at rev + 1
    K-->>Worker: new Knowledge
    Worker-->>PK: new Knowledge
    PK->>Hub: install new Knowledge
    Hub-->>Cls: knowledge changed
    Cls->>Worker: recompose (labels only, since only names changed)
    Worker-->>Cls: composed program
    Cls-->>Views: new program in each view's context
    Views-->>User: listing, Inventory, and decompiler show "checksum"
```

Undo and redo take the same path, with `Knowledge::undo` and `Knowledge::redo` in place of the edit.

### Commands

Commands are defined once as statics in `kirin_app::commands`, with their titles, menus, and requirements. Each screen module registers a handler in `kirin`. Menus, the command palette, keyboard shortcuts, and toolbar buttons all run commands through `workspace/dispatch.rs`. Before a command runs, `workspace/availability.rs` decides whether it applies and whether it can run now.

## Files on disk

```mermaid
flowchart TB
    subgraph User["user files"]
        proj["*.kirin projects"]
        bin["binaries"]
    end
    subgraph Config["config (~/.config/kirin)"]
        prefs["preferences.json"]
        keys["keybindings.json"]
    end
    subgraph State["state (~/.local/state/kirin)"]
        work["working/ (working copies)"]
        ws["workspace.json (session)"]
        recent["recent-files.json"]
        logs["logs/kirin.log"]
    end
    subgraph Cache["cache (~/.cache/kirin)"]
        ac["analysis-VERSION-ENGINE/"]
        unpacked["unpacked sources"]
        compiled["extensions/ (compiled extensions)"]
    end
    subgraph Data["data (~/.local/share/kirin)"]
        sigs["signature files"]
        exts["extensions/ (*.wasm)"]
    end
```

| Folder | Contents | Safe to delete? |
| --- | --- | --- |
| Config | Preferences and keyboard shortcuts. | Resets settings. |
| State | Working copies, the session, recent files, and logs. | Loses unsaved work and the window layout. |
| Cache | The analysis cache, sources unpacked from projects, and compiled extensions. Kuna's unpacked specs are in a `kuna` folder beside it. | Yes. Everything here is rebuilt. |
| Data | Files the user keeps, such as library signature files and installed extensions. | Loses those files. |

`kirin_analysis::paths` returns the paths of the folders. On Linux they follow the XDG variables. On macOS they are under `~/Library/Caches` and `~/Library/Application Support`, and on Windows under `%LOCALAPPDATA%` and `%APPDATA%`.

The session file (`workspace.json`, format version 3) contains each main window with its size, its dock layout, its detached windows, and a record for each panel. A panel record contains the panel's ID, its kind, and a JSON state. The code of each panel kind writes and reads its own state:

```json
{
  "version": 3,
  "windows": [
    {
      "width": 1440.0,
      "height": 900.0,
      "layout": {
        "dock": { "…": "zdock arrangement with panels by ID" },
        "panels": [
          { "id": 1, "kind": "program",    "state": { "version": "…", "id": "…", "image": "…", "project": "…", "navigation": "…" } },
          { "id": 2, "kind": "decompiler", "state": { "…": "binding" } }
        ]
      }
    }
  ]
}
```
