# Bundled fonts

Kirin embeds these unmodified TrueType faces in its executable, so the default code font
needs no download or installation. The eight faces are Regular, Italic, Medium,
MediumItalic, SemiBold, SemiBoldItalic, Bold and BoldItalic.

- JetBrains Mono 2.304, from the `fonts/ttf/` directory of
  [JetBrainsMono-2.304.zip](https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip).
  License: [SIL Open Font License 1.1](jetbrains-mono/OFL.txt).

`src/theme/fonts.rs` registers the faces with zgui before any window opens. Font choices
are application preferences, separate from project data and colour themes.
