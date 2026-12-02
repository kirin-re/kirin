# Bundled fonts

Kirin embeds these unmodified TrueType faces in its executable. No font download
or system installation is needed at runtime. Each family includes Regular,
Italic, Medium, MediumItalic, SemiBold, SemiBoldItalic, Bold and BoldItalic.

- IBM Plex Sans 3.006, from [IBM/plex](https://github.com/IBM/plex/tree/ba3013d72a8419a22c758cc51c44e04ac7ea565b/packages/plex-sans/fonts/complete/ttf),
  commit `ba3013d72a8419a22c758cc51c44e04ac7ea565b`.
  License: [SIL Open Font License 1.1](ibm-plex-sans/LICENSE.txt).
- Lilex 2.630, from the `ttf/` directory of
  [Lilex.zip](https://github.com/mishamyrt/Lilex/releases/download/2.630/Lilex.zip).
  License: [SIL Open Font License 1.1](lilex/OFL.txt).

`src/fonts.rs` registers the faces with GPUI before opening windows. Font choices
are application preferences, separate from project data and color themes.
