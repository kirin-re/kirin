# Graph view review

The original graph gave edges the same contrast as instruction text. Block headings had little separation from instructions, branch labels occupied full button areas, and a full-width footer contained a static overview. That footer took space from the graph without offering navigation.

## References

- [IDA graph view](https://docs.hex-rays.com/core/disassembler/concepts/graph-view.md) distinguishes the current node, highlights connected edges, offers a hideable overview, and zooms around the pointer. Fit-to-window normally stops at 100%.
- [Ghidra's beginner guide](https://ghidra.re/ghidra_docs/GhidraClass/Beginner/Introduction_to_Ghidra_Student_Guide.html) describes branch colors and a satellite inset that can be hidden and used to navigate the graph.
- [Binary Ninja's user guide](https://docs.binary.ninja/guide/index.html) distinguishes branch outcomes and provides fit/zoom navigation. Its [theme API](https://docs.binary.ninja/dev/themes.html) assigns separate colors to graph backgrounds, node outlines, and branch edges.

These tools agree on the useful hierarchy: assembly first, basic-block boundaries second, connections and navigation aids behind them. Their branch colors also need text equivalents in Kirin so color is not the only signal.

## Changes

- Theme-aware edges use muted neutral colors and restrained success/danger colors for taken/not-taken branches. Connections to the selected block receive more emphasis. `T` and `F` labels preserve branch meaning without relying on color, with full descriptions and destinations in tooltips and accessible labels.
- Basic blocks have smaller headings on a separate background and a clear outline on the current block. Fit stops at 100%, avoiding enlarged assembly in small functions.
- The footer is replaced by a compact overview over the canvas. Click or drag inside it to move the viewport; drag its header to reposition it. Close it or restore it with the map button in the toolbar. The current block and viewport are visible in the overview.
- Ctrl+wheel keeps the graph point beneath the pointer stationary while zooming.
- Exterior routing lanes count only edges that need them, reducing wasted horizontal space around loops.

The overview is a transient canvas control, not an additional persistent dock panel. Its position and visibility last for the lifetime of the program pane. Large-graph rank ordering and crossing reduction remain separate layout work; this pass does not claim to replace the layout algorithm.
