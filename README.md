# Kirin

Kirin is a shiny new application for static analysis and software reverse-engineering that aims to be extremely fast, modern, and intuitive. Kirin acts as a frontend for Noelo Lab's state-of-the-art [Kuna decompiler](https://github.com/noelo-Lab/kuna), which offers [superior performance and quality](https://decbench.com/) compared to widely used tools like IDA/Ghidra/Binja.

Kirin uses [zgui](https://zgui.zortax.de/), a highly optimized native retained-mode Rust UI toolkit that sustains perfect framerates and interactivity on even huge binaries and projects without compromising accessibility or visual fidelity.

---

<p align="center">
  <img alt="kirin's welcome page" src="./assets/welcome.png" width="49.5%">
  <img alt="kirin decompiling a program" src="./assets/program.png" width="49.5%">
  <img alt="kirin decompiling a program" src="./assets/program2.png" width="49.5%">
  <img alt="kirin decompiling a program" src="./assets/program3.png" width="49.5%">
</p>


## Cool Features of Kirin

- Rename, retype, and comment by directly typing into the decompiler like a regular code editor.
- View decompiler output as Rust, C, or Go.
- Supports common object and executable formats (ELF, Mach-O, PE, etc...) as well as raw firmware binaries and bulk-importing static library archives.
- Supports every architecture Ghidra does, with planned support for custom SLEIGH ISA extensions.
- Imports board peripherals from CMSIS-SVD specifications.
- Imports and exports FLIRT and FunctionID libraries.
- Imports types from C and (optionally) edit types as C.
- Guesses and automatically fills the base address of firmware images using various heuristic techniques.
- Maintains responsive scrolling/zooming framerates on *extremely large binaries* with the main program listing being tested on 1TB+ address spaces.
- The UI doesn't suck.

... and plenty of other nice things not worth mentioning.

## Download

> [!IMPORTANT]
> Kirin is in early development and is not yet ready/tested for general use. Things are going to break at this stage of development.
>
> Additionally, this codebase heavily leans on AI assistance at the moment, although I don't intend this project to be a slopfest in the long-term and *do* micromanage things. If that isn't your cup of tea, I totally understand.

<table>
  <tr><th>Windows</th><th>macOS</th><th>Linux</th></tr>
  <tr>
    <td rowspan="2"><a href="https://github.com/kirin-re/kirin/releases/latest/download/kirin-windows-x86_64.msi">Installer (x86-64)</a></td>
    <td rowspan="4"><a href="https://github.com/kirin-re/kirin/releases/latest/download/kirin-macos-arm64.dmg">Apple silicon (.dmg)</a></td>
    <td><a href="https://github.com/kirin-re/kirin/releases/latest/download/kirin-linux-x86_64.AppImage">AppImage (x86-64)</a></td>
  </tr>
  <tr><td><a href="https://github.com/kirin-re/kirin/releases/latest/download/kirin-linux-arm64.AppImage">AppImage (arm64)</a></td></tr>
  <tr>
    <td rowspan="2"><a href="https://github.com/kirin-re/kirin/releases/latest/download/kirin-windows-x86_64.zip">Portable (x86-64)</a></td>
    <td><a href="https://github.com/kirin-re/kirin/releases/latest/download/kirin-linux-x86_64.flatpak">Flatpak (x86-64)</a></td>
  </tr>
  <tr><td><a href="https://github.com/kirin-re/kirin/releases/latest/download/kirin-linux-arm64.flatpak">Flatpak (arm64)</a></td></tr>
</table>

## License

Kirin is licensed under the [Mozilla Public License 2.0](./LICENSE). Release packages also include `kirin-engine`, built on [Kuna](https://github.com/kirin-re/kuna), which is licensed under the Apache License 2.0, and the fonts and Rust crates listed in each package's third-party notices.
