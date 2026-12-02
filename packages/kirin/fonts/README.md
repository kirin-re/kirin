# Bundled fonts

Kirin embeds these unmodified TrueType faces in its executable. No font download
or system installation of Lilex is needed at runtime. Lilex includes Regular,
Italic, Medium, MediumItalic, SemiBold, SemiBoldItalic, Bold and BoldItalic.

- Lilex 2.630, from the `ttf/` directory of
  [Lilex.zip](https://github.com/mishamyrt/Lilex/releases/download/2.630/Lilex.zip).
  License: [SIL Open Font License 1.1](lilex/OFL.txt).

`src/fonts.rs` registers the faces with GPUI before opening windows. Font choices
are application preferences, separate from project data and color themes.
