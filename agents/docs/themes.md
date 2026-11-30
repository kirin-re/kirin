# Themes

Open **Preferences → Appearance** with Ctrl+,. Selecting a theme updates all windows and syntax highlighting immediately, and saves the choice in the application preferences. **Follow system** uses the default light/dark pair and follows desktop appearance changes. A named theme stays selected when the desktop changes appearance.

The starter collection includes Catppuccin Mocha, Catppuccin Latte, Tokyo Night, Gruvbox Dark, One Dark, Lume, Solarized Dark/Light, Ayu Dark/Light/Mirage, VS Code Dark and Monokai Pro. These are Kirin adaptations of the palettes, not official ports. The mapping covers interface surfaces, selections, controls, status colors and syntax in linear, graph and pseudocode views.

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

For a complete starting point, copy a theme object from [the starter collection](../../packages/kirin-desktop/themes/starters.json) into a new theme set and rename it. GPUI Kit's [theme schema](https://github.com/longbridge/gpui-kit/blob/main/.theme-schema.json) documents the broader format; the installed toolkit version determines available fields. Kirin uses `keyword` for mnemonics, `variable.special` for registers, `number` for numeric operands, `function` for symbols, and `string`, `punctuation`, `type`, and `comment` for their corresponding tokens.

## Palette sources

The role mappings are maintained in Kirin. Palette references:

- [Catppuccin palette](https://catppuccin.com/palette/) and [project](https://github.com/catppuccin/catppuccin), MIT.
- [Tokyo Night](https://github.com/folke/tokyonight.nvim), by folke and contributors, Apache-2.0; the night background and storm accent palette.
- [Gruvbox](https://github.com/morhetz/gruvbox), by morhetz and contributors, MIT.
- [Lume](https://github.com/danfry1/lume), by Daniel Fry, MIT; colors from its [published palette](https://github.com/danfry1/lume/blob/main/palette.json). License notice: [Lume license](../../packages/kirin-desktop/themes/LICENSE-Lume).
- [One Dark Syntax](https://github.com/atom/one-dark-syntax), by the Atom contributors, MIT.

- [Solarized](https://ethanschoonover.com/solarized/), by Ethan Schoonover, MIT; [license notice](../../packages/kirin-desktop/themes/LICENSE-Solarized).
- [Zed’s Ayu themes](https://github.com/zed-industries/zed/blob/main/assets/themes/ayu/ayu.json), Dark, Light and Mirage, MIT; [license notice](../../packages/kirin-desktop/themes/LICENSE-Ayu). Editor, panel, interaction and syntax colors follow Zed’s implementation. Ayu Light uses a darker warning icon for visibility.
- [VS Code Dark](https://github.com/microsoft/vscode/blob/main/extensions/theme-defaults/themes/dark_vs.json) with [Dark+ syntax colors](https://github.com/microsoft/vscode/blob/main/extensions/theme-defaults/themes/dark_plus.json), Microsoft, MIT; [license notice](../../packages/kirin-desktop/themes/LICENSE-VSCode).
- [Monokai Pro](https://monokai.pro/), by Wimer Hazenberg; a Kirin role mapping of the palette displayed on the official website, without its editor extension or icon assets.

Panel tabs follow one rule in every starter theme: the active tab uses the panel background (`tab.active.background` equals `background`), so it joins the panel below it, while inactive tabs show the tab bar (`tab.background` equals `tab_bar.background`). Custom themes should do the same.

The mappings intentionally adapt selection opacity and secondary surfaces to Kirin's controls. They do not reproduce every editor-specific highlight group.
