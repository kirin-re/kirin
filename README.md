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

## License

Kirin is licensed under the [Mozilla Public License 2.0](./LICENSE). Release packages also include `kirin-engine`, built on [Kuna](https://github.com/kirin-re/kuna), which is licensed under the Apache License 2.0, and the fonts and Rust crates listed in each package's third-party notices.
