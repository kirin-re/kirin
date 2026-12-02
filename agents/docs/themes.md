# Themes

Open **Preferences → Appearance** with Ctrl+,. Selecting a theme updates all windows and syntax highlighting immediately, and saves the choice in the application preferences. **Follow system** uses the default light/dark pair and follows desktop appearance changes. A named theme stays selected when the desktop changes appearance.

The starter collection includes Catppuccin Mocha/Latte/Frappé/Macchiato, Tokyo Night, Gruvbox Dark/Light, One Dark, Lume, Solarized Dark/Light, Ayu Dark/Light/Mirage, VS Code Dark/Light, Monokai Pro, Dracula, GitHub Light/Dark/Dark Dimmed, Rosé Pine (main, Moon, Dawn), Everforest Dark/Light, Darcula, JetBrains Dark/Light Kanagawa Wave/Dragon/Lotus and Nord/Nord Light. These are Kirin adaptations of the palettes, not official ports. The mapping covers interface surfaces, selections, controls, status colors and syntax in linear, graph and pseudocode views.

## Fonts

Preferences → Appearance → Fonts chooses the interface and code families
independently. The interface defaults to the system sans-serif font. Code defaults
to bundled Lilex 2.630, including regular, medium, semibold, bold and their italics.
Its unmodified TrueType files and license live in `packages/kirin/fonts/` and are
embedded in the executable; startup registers them through GPUI's `add_fonts`.

Each choice also offers the system default and the installed families. The
system defaults are resolved before registering the bundle so GPUI's fallback
stack cannot mistake a bundled font for a system font. Installed families are
listed at startup; restart after installing a font. An unavailable saved family
is retained in the picker and uses the system interface font or bundled code
font until available again.
Choices apply immediately to all windows and persist in `preferences.json`.
The preview shows interface and code samples. Listings, graphs, addresses,
technical fields and the decompiler share the code family.

Font family preferences override `font.family` and `mono_font.family` from
custom themes, including after a theme reload or system appearance change.
Theme font sizes still apply. There are no font size controls in Preferences.

## Custom themes

Place a JSON theme set in `$XDG_CONFIG_HOME/kirin/themes/`, or `~/.config/kirin/themes/` when XDG_CONFIG_HOME is unset. Use **Open themes folder** in Preferences to create and open the directory in your file manager; hover the button to see its path. Files load at startup; click **Reload themes** after adding, changing or removing a file. The application does not watch this directory continuously.

Theme files use GPUI Kit's `ThemeSet` format. A minimal example:

```json
{
  "name": "My themes",
  "author": "Your name",
  "themes": [
    {
      "name": "Deep Harbor",
      "mode": "dark",
      "colors": {
        "background": "#102030",
        "foreground": "#dceaf0",
        "primary.background": "#71c9ce",
        "selection.background": "#71c9ce55"
      },
      "highlight": {
        "editor.background": "#102030",
        "syntax": {
          "keyword": { "color": "#71c9ce" },
          "string": { "color": "#b8d99a" }
        }
      }
    }
  ]
}
```

Omitted values inherit from Default Light or Default Dark according to `mode`, including individual syntax styles. UI colors accept GPUI Kit solid-color expressions; hexadecimal RGB/RGBA is the most portable choice. Highlight colors use hexadecimal values. Files are limited to 1 MiB each. Names must be nonempty and cannot be `System`. Duplicate names are reported: built-ins take precedence, then custom files in filename order. Invalid files are skipped with an error shown in Preferences. If the selected theme disappears, Default Dark is used while the saved choice remains available for restoration.

For a complete starting point, copy a theme object from [the starter collection](../../packages/kirin/themes/starters.json) into a new theme set and rename it. GPUI Kit's [theme schema](https://github.com/longbridge/gpui-kit/blob/main/.theme-schema.json) documents the broader format; the installed toolkit version determines available fields. Kirin uses `keyword` for mnemonics, `variable.special` for registers, `number` for numeric operands, `function` for symbols, and `string`, `punctuation`, `type`, and `comment` for their corresponding tokens.

## Palette sources

The role mappings are maintained in Kirin. Palette references:

- [Catppuccin palette](https://catppuccin.com/palette/) and [project](https://github.com/catppuccin/catppuccin), MIT.
- [Tokyo Night](https://github.com/folke/tokyonight.nvim), by folke and contributors, Apache-2.0; the night background and storm accent palette.
- [Gruvbox](https://github.com/morhetz/gruvbox), by morhetz and contributors, MIT.
- [Lume](https://github.com/danfry1/lume), by Daniel Fry, MIT; colors from its [published palette](https://github.com/danfry1/lume/blob/main/palette.json). License notice: [Lume license](../../packages/kirin/themes/LICENSE-Lume).
- [One Dark Syntax](https://github.com/atom/one-dark-syntax), by the Atom contributors, MIT.

- [Solarized](https://ethanschoonover.com/solarized/), by Ethan Schoonover, MIT; [license notice](../../packages/kirin/themes/LICENSE-Solarized).
- [Zed’s Ayu themes](https://github.com/zed-industries/zed/blob/main/assets/themes/ayu/ayu.json), Dark, Light and Mirage, MIT; [license notice](../../packages/kirin/themes/LICENSE-Ayu). Editor, panel, interaction and syntax colors follow Zed’s implementation. Ayu Light uses a darker warning icon for visibility.
- [VS Code Dark](https://github.com/microsoft/vscode/blob/main/extensions/theme-defaults/themes/dark_vs.json) with [Dark+ syntax colors](https://github.com/microsoft/vscode/blob/main/extensions/theme-defaults/themes/dark_plus.json), Microsoft, MIT; [license notice](../../packages/kirin/themes/LICENSE-VSCode).
- [Monokai Pro](https://monokai.pro/), by Wimer Hazenberg; a Kirin role mapping of the palette displayed on the official website, without its editor extension or icon assets.
- [Dracula](https://draculatheme.com/contribute), by Zeno Rocha and contributors, MIT. Muted interface text mixes the comment colour with the foreground, since the comment colour alone is too dim for labels.
- [GitHub themes](https://github.com/primer/github-vscode-theme), from GitHub's Primer colours, MIT: Light, Dark and Dark Dimmed.
- [Rosé Pine](https://rosepinetheme.com/palette/), MIT: main, Moon and Dawn.
- [Everforest](https://github.com/sainnhe/everforest), by sainnhe, MIT: the medium-contrast dark and light palettes.
- [Darcula, the New UI Dark and Light themes](https://github.com/JetBrains/intellij-community) of the IntelliJ Platform, JetBrains, Apache-2.0; JetBrains Light takes IntelliJ Light's syntax colours, as the New UI does.
- [Kanagawa](https://github.com/rebelot/kanagawa.nvim), by rebelot, MIT: Wave, Dragon and Lotus.
- [Nord](https://www.nordtheme.com/docs/colors-and-palettes), by Arctic Ice Studio and Sven Greb, MIT. Nord Light is Kirin's own adaptation, not an official Nord theme: Snow Storm surfaces and Polar Night text, with Frost and Aurora accents darkened towards nord0 until they read on the light background (`legible` in the generator).
- VS Code Light is [Light+](https://github.com/microsoft/vscode/blob/main/extensions/theme-defaults/themes/light_plus.json) over [Light (Visual Studio)](https://github.com/microsoft/vscode/blob/main/extensions/theme-defaults/themes/light_vs.json), the counterpart of VS Code Dark; same license notice.

The newer palettes (Catppuccin Frappé and Macchiato, Gruvbox Light, VS Code Light and those listed after Monokai Pro) are generated by `agents/tools/starter_themes.py`, which maps each palette onto the same roles as the hand-tuned themes and checks that the mapping reproduces Catppuccin Mocha. Edit a palette there and run it again rather than editing those entries in `starters.json`. Rosé Pine Dawn, Everforest Light and Kanagawa Lotus use a darker warning colour than their palette's yellow, so warning icons stay visible on the light background.

Panel tabs follow one rule in every starter theme: the active tab uses the panel background (`tab.active.background` equals `background`), so it joins the panel below it, while inactive tabs show the tab bar (`tab.background` equals `tab_bar.background`). Custom themes should do the same.

The mappings intentionally adapt selection opacity and secondary surfaces to Kirin's controls. They do not reproduce every editor-specific highlight group.
