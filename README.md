# Kirin

Kirin is a shiny new application for static analysis and software reverse-engineering that aims to be extremely fast, modern, and intuitive. Kirin acts as a frontend for Noelo Lab's state-of-the-art [Kuna decompiler](https://github.com/noelo-Lab/kuna), which offers [superior performance and quality](https://decbench.com/) compared to widely used tools like IDA/Ghidra/Binja.

Kirin uses [zgui](https://zgui.zortax.de/), a highly optimized native retained-mode Rust UI toolkit that sustains perfect framerates and interactivity on even huge binaries and projects.

> [!IMPORTANT]
> Kirin is in early development and is not yet ready/tested for general use. Things are going to break at this stage of development.
>
> Additionally, this codebase heavily leans on AI assistance at the moment, although I don't intend this project to be a slopfest in the long-term and *do* micromanage things. If that isn't your cup of tea, I totally understand.

<p align="center">
  <img alt="kirin's welcome page" src="./assets/welcome.png" width="49.5%">
  <img alt="kirin decompiling a program" src="./assets/program.png" width="49.5%">
  <img alt="kirin decompiling a program" src="./assets/program2.png" width="49.5%">
  <img alt="kirin decompiling a program" src="./assets/program3.png" width="49.5%">
</p>

## Cool Features of Kirin

- Rename, retype, and comment things by directly typing into the decompiler and editing identifiers.
- Rust, C, or Go decompiler output with symbol demangling.
- Import types from C and edit types as C.
- FLIRT, FunctionID, and CMSIS-SVD import and export.
- Support for common object file and executable formats (ELF, Mach-O, PE, etc...) as well as raw firmware images.
- Supports every architecture Ghidra does (and more!), with planned support for custom SLEIGH ISA extensions.
- Guesses and suggests the base address of raw firmware images using various heuristic techniques.
- Maintains responsive scrolling/zooming framerates on *extremely large binaries* with the main program listing being tested on 1TB+ address spaces.
- The UI doesn't suck.

... and plenty of other nice things not worth mentioning.

## License

Kirin is licensed under the [Mozilla Public License 2.0](./LICENSE). Release packages also include `kirin-engine`, built on [Kuna](https://github.com/kirin-re/kuna), which is licensed under the Apache License 2.0, and the fonts and Rust crates listed in each package's third-party notices.
