#!/usr/bin/env python3
"""Generates Kirin's bundled CSS themes from the themes of the GPUI version.

The GPUI version (gpui-kit 0.12) laid each theme in `gpui/` over gpui-kit's Default Light or
Default Dark (`default-theme.json`), let gpui-kit derive every colour the result still lacked, and
then coloured its own views from those roles, often at an opacity. This script repeats all three
steps, so the zgui themes show the colours the GPUI version showed. The derivations follow
`ThemeColor::apply_config` in gpui-component 0.12 and the Kirin code that read the theme
(listing, arrows, minimap, graph, assembly and decompiler colours).

Usage: agents/tools/themes/generate.py [OUTPUT_DIR]    (default: packages/kirin/themes)
"""

import colorsys
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
NAMED = json.loads((HERE / "default-colors.json").read_text())

# Credits for the palettes, written into each file's header.
CREDITS = {
    "ayu": "Zed's Ayu themes, MIT",
    "catppuccin": "the Catppuccin palette, MIT",
    "darcula": "the IntelliJ Platform's Darcula, Apache-2.0",
    "dracula": "the Dracula palette, MIT",
    "everforest": "sainnhe's Everforest, MIT",
    "github": "GitHub's Primer colours, MIT",
    "gruvbox": "morhetz's Gruvbox, MIT",
    "jetbrains": "the IntelliJ Platform's New UI themes, Apache-2.0",
    "kanagawa": "rebelot's Kanagawa, MIT",
    "lume": "Daniel Fry's Lume, MIT",
    "monokai": "the Monokai Pro palette by Wimer Hazenberg",
    "nord": "the Nord palette, MIT",
    "one": "Atom's One Dark, MIT",
    "rose": "the Rosé Pine palette, MIT",
    "solarized": "Ethan Schoonover's Solarized, MIT",
    "tokyo": "folke's Tokyo Night, Apache-2.0",
    "vs": "VS Code's default themes, MIT",
}


# --- colours ------------------------------------------------------------------------------------


class Color:
    """An sRGB colour with alpha, all channels from 0 to 1."""

    def __init__(self, r, g, b, a=1.0):
        self.r, self.g, self.b, self.a = r, g, b, a

    @staticmethod
    def parse(text):
        """Parses a colour as gpui-kit's `try_parse_color` does."""
        text = text.strip()
        if text.startswith("#"):
            digits = text[1:]
            if len(digits) in (3, 4):
                digits = "".join(c * 2 for c in digits)
            if len(digits) == 6:
                digits += "ff"
            if len(digits) != 8:
                raise ValueError(f"bad colour {text!r}")
            r, g, b, a = (int(digits[i : i + 2], 16) / 255 for i in range(0, 8, 2))
            return Color(r, g, b, a)
        name, _, opacity = text.partition("/")
        family, _, scale = name.partition("-")
        if family in ("white", "black"):
            color = Color.parse(NAMED[family]["hex"])
        else:
            scale = int(scale or 500)
            entry = next(e for e in NAMED[family] if e["scale"] == scale)
            color = Color.parse(entry["hex"])
        if opacity:
            color = color.opacity(float(opacity) / 100)
        return color

    def opacity(self, factor):
        """Multiplies the alpha, as gpui's `Hsla::opacity` does."""
        return Color(self.r, self.g, self.b, self.a * factor)

    def alpha(self, value):
        return Color(self.r, self.g, self.b, value)

    def blend(self, other):
        """Paints `other` over this colour, as gpui's `Hsla::blend` does."""
        t = other.a
        if t >= 1:
            return other
        if t <= 0:
            return self
        mix = lambda a, b: a * (1 - t) + b * t
        return Color(mix(self.r, other.r), mix(self.g, other.g), mix(self.b, other.b), self.a)

    def lightness(self, delta):
        h, l, s = colorsys.rgb_to_hls(self.r, self.g, self.b)
        r, g, b = colorsys.hls_to_rgb(h, min(1.0, max(0.0, l + delta)), s)
        return Color(r, g, b, self.a)

    def css(self):
        channels = [round(c * 255) for c in (self.r, self.g, self.b)]
        text = "#" + "".join(f"{c:02x}" for c in channels)
        alpha = round(self.a * 255)
        return text if alpha >= 255 else text + f"{alpha:02x}"


# --- gpui-kit's theme -----------------------------------------------------------------------------


def overlay(base, patch):
    """Lays `patch` over `base` key by key, as Kirin's GPUI `themes::resolve` did."""
    if isinstance(base, dict) and isinstance(patch, dict):
        merged = dict(base)
        for key, value in patch.items():
            merged[key] = overlay(base.get(key), value) if key in base else value
        return merged
    return patch


def resolve(theme, defaults):
    """Returns the roles gpui-kit's `ThemeColor::apply_config` gives `theme`."""
    config = overlay(defaults, theme)
    colors = config["colors"]
    dark = config["mode"] == "dark"
    c = {}

    def take(key, fallback=None):
        value = colors.get(key)
        if value is not None:
            try:
                return Color.parse(value)
            except (ValueError, KeyError, StopIteration):
                pass
        if fallback is None:
            raise KeyError(f"{theme['name']}: no {key}")
        return fallback

    c["background"] = take("background")
    for hue in ("red", "green", "blue", "magenta", "yellow", "cyan"):
        c[hue] = take(f"base.{hue}")
    c["border"] = take("border")
    c["foreground"] = take("foreground")
    c["input"] = take("input.border", c["border"])
    c["muted"] = take("muted.background")
    c["muted_foreground"] = take(
        "muted.foreground", c["muted"].blend(c["foreground"].opacity(0.7))
    )
    c["primary"] = take("primary.background")
    c["primary_foreground"] = take("primary.foreground", c["foreground"])
    c["secondary"] = take("secondary.background")
    c["secondary_foreground"] = take("secondary.foreground", c["foreground"])
    c["secondary_hover"] = take(
        "secondary.hover.background", c["background"].blend(c["secondary"].opacity(0.9))
    )
    for tone, hue in (("success", "green"), ("info", "cyan"), ("warning", "yellow"), ("danger", "red")):
        c[tone] = take(f"{tone}.background", c[hue])
        c[f"{tone}_foreground"] = take(f"{tone}.foreground", c["primary_foreground"])
    c["accent"] = take("accent.background", c["secondary"])
    c["accent_foreground"] = take("accent.foreground", c["foreground"])
    for n, change in zip(range(1, 6), (0.4, 0.2, 0.0, -0.2, -0.4)):
        c[f"chart_{n}"] = take(f"chart.{n}", c["blue"].lightness(change))
    c["drop_target"] = take("drop_target.background", c["primary"].opacity(0.2))
    c["link"] = take("link.foreground", c["primary"])
    c["list_hover"] = take("list.hover.background", c["accent"].opacity(0.6))
    c["popover"] = take("popover.background", c["background"])
    c["popover_foreground"] = take("popover.foreground", c["foreground"])
    c["ring"] = take("ring", c["blue"])
    selection = take("selection.background", c["primary"])
    c["selection"] = selection.alpha(min(selection.a, 0.3))
    c["sidebar"] = take("sidebar.background", c["background"].blend(c["border"].opacity(0.15)))
    c["sidebar_accent"] = take("sidebar.accent.background", c["accent"])
    c["sidebar_accent_foreground"] = take("sidebar.accent.foreground", c["accent_foreground"])
    c["sidebar_border"] = take("sidebar.border", c["border"])
    c["sidebar_foreground"] = take("sidebar.foreground", c["foreground"])
    c["sidebar_primary"] = take("sidebar.primary.background", c["primary"])
    c["sidebar_primary_foreground"] = take("sidebar.primary.foreground", c["primary_foreground"])
    c["tab_active"] = take("tab.active.background", c["background"])
    c["title_bar"] = take("title_bar.background", c["background"])
    c["title_bar_border"] = take("title_bar.border", c["border"])
    c["tab_bar"] = take("tab_bar.background", c["title_bar"])
    c["overlay"] = take("overlay")

    highlight = config.get("highlight", {})
    syntax = highlight.get("syntax", {})

    def style(name):
        entry = syntax.get(name) or {}
        value = entry.get("color")
        return Color.parse(value) if value else c["foreground"]

    active_line = highlight.get("editor.active_line.background")
    c["active_line"] = Color.parse(active_line) if active_line else c["secondary"]
    return config, dark, c, style


# --- Kirin's tokens -----------------------------------------------------------------------------


def tokens(c, style):
    """Maps gpui-kit's roles to zgui-ui's and Kirin's tokens, as the GPUI views used them."""
    bg = c["background"]
    muted = c["muted_foreground"]
    zui = {
        "background": c["background"],
        "foreground": c["foreground"],
        "card": c["background"],
        "card-foreground": c["foreground"],
        "popover": c["popover"],
        "popover-foreground": c["popover_foreground"],
        "primary": c["primary"],
        "primary-foreground": c["primary_foreground"],
        "secondary": c["secondary"],
        "secondary-foreground": c["secondary_foreground"],
        "muted": c["muted"],
        "muted-foreground": muted,
        "accent": c["accent"],
        "accent-foreground": c["accent_foreground"],
        "destructive": c["danger"],
        "destructive-foreground": c["danger_foreground"],
        "success": c["success"],
        "success-foreground": c["success_foreground"],
        "warning": c["warning"],
        "warning-foreground": c["warning_foreground"],
        "info": c["info"],
        "info-foreground": c["info_foreground"],
        "border": c["border"],
        "input": c["input"],
        "ring": c["ring"],
        "scrim": c["overlay"],
        **{f"chart-{n}": c[f"chart_{n}"] for n in range(1, 6)},
        "sidebar": c["sidebar"],
        "sidebar-foreground": c["sidebar_foreground"],
        "sidebar-primary": c["sidebar_primary"],
        "sidebar-primary-foreground": c["sidebar_primary_foreground"],
        "sidebar-accent": c["sidebar_accent"],
        "sidebar-accent-foreground": c["sidebar_accent_foreground"],
        "sidebar-border": c["sidebar_border"],
        "sidebar-ring": c["ring"],
        "tooltip": c["popover"],
        "tooltip-foreground": c["popover_foreground"],
        "tooltip-border": c["border"],
    }
    kirin = {
        "chrome": c["title_bar"],
        "chrome-border": c["title_bar_border"],
        "panel": c["background"],
        "sidebar": c["sidebar"],
        "tab-bar": c["tab_bar"],
        "tab-active": c["tab_active"],
        "hover": c["list_hover"],
        "selection": c["selection"],
        "selection-inactive": c["selection"].opacity(0.5),
        "cursor-line": c["active_line"],
        "drop-target": c["drop_target"],
        "syntax-keyword": style("keyword"),
        "syntax-type": style("type"),
        "syntax-function": style("function"),
        "syntax-variable": style("variable"),
        "syntax-register": style("variable.special"),
        "syntax-property": style("property"),
        "syntax-constant": style("constant"),
        "syntax-number": style("number"),
        "syntax-string": style("string"),
        "syntax-comment": style("comment"),
        "syntax-operator": style("operator"),
        "syntax-punctuation": style("punctuation"),
        "syntax-label": style("label"),
        "syntax-attribute": style("attribute"),
        "syntax-address": muted,
        "import": c["magenta"],
        "link": c["link"],
        "bytes": muted,
        "arrow": muted.opacity(0.8),
        "arrow-active": c["primary"],
        "heading": c["secondary"],
        "graph-background": bg,
        "graph-block": bg,
        "graph-block-border": c["border"],
        "graph-edge": bg.blend(muted.opacity(0.32)),
        "graph-edge-true": bg.blend(c["success"].opacity(0.45)),
        "graph-edge-false": bg.blend(c["danger"].opacity(0.45)),
        "map-code": c["foreground"].opacity(0.12),
        "map-data": c["success"],
        "map-viewport": c["foreground"].opacity(0.06),
    }
    return zui, kirin


SHAPE = """/* Shape, shared by every bundled theme. */

--zui-radius-base: 8px;
--zui-radius-sm: 3px;
--zui-radius-md: 6px;
--zui-space-base: 3px;
--zui-type-family-sans: system-ui, sans-serif;
--zui-type-family-mono: "JetBrains Mono", monospace;
--zui-type-size-xs: 11px;
--zui-type-size-sm: 12px;
--zui-type-size-md: 13px;
--zui-type-size-lg: 15px;
--zui-type-size-xl: 17px;
--zui-type-size-2xl: 20px;
--zui-type-size-3xl: 24px;
--zui-type-leading-xs: 15px;
--zui-type-leading-sm: 16px;
--zui-type-leading-md: 18px;
--zui-type-leading-lg: 20px;
--zui-type-leading-xl: 22px;
--zui-type-leading-2xl: 26px;
--zui-type-leading-3xl: 30px;
--zui-shadow-2xs: 0 1px rgb(0 0 0 / 0.09);
--zui-shadow-xs: 0 1px 2px 0 rgb(0 0 0 / 0.13);
--zui-shadow-sm: 0 1px 2px 0 rgb(0 0 0 / 0.13), 0 1px 3px 0 rgb(0 0 0 / 0.13);
--zui-shadow-md: 0 1px 2px 0 rgb(0 0 0 / 0.13), 0 4px 12px -4px rgb(0 0 0 / 0.26);
--zui-shadow-lg: 0 1px 3px 0 rgb(0 0 0 / 0.15), 0 8px 24px -8px rgb(0 0 0 / 0.35);
--zui-shadow-xl: 0 2px 4px 0 rgb(0 0 0 / 0.15), 0 16px 36px -12px rgb(0 0 0 / 0.44);
--zui-shadow-2xl: 0 2px 6px 0 rgb(0 0 0 / 0.18), 0 24px 48px -16px rgb(0 0 0 / 0.53);
--zui-motion-duration-fast: 100ms;
--zui-motion-duration-normal: 150ms;
--zui-motion-duration-slow: 200ms;
--zui-motion-duration-slower: 260ms;
--zui-motion-duration-slowest: 360ms;
--zui-motion-ease-standard: cubic-bezier(0.3, 0, 0.2, 1);
--zui-motion-ease-out: cubic-bezier(0.2, 0.7, 0.3, 1);
--zui-motion-ease-in: cubic-bezier(0.4, 0, 1, 1);
"""


def render(name, mode, credit, zui, kirin):
    body = [f"color-scheme: {mode};", "", *SHAPE.splitlines(), "/* zgui-ui's colours. */", ""]
    body += [f"--zui-color-{key}: {value.css()};" for key, value in zui.items()]
    body += ["", "/* Kirin's colours. */", ""]
    body += [f"--kirin-{key}: {value.css()};" for key, value in kirin.items()]
    lines = [
        "/* Kirin theme",
        f"   name: {name}",
        f"   {credit}",
        "   Generated by agents/tools/themes/generate.py; edit the source there. */",
        "",
        ":root {",
        *(f"    {line}" if line else "" for line in body),
        "}",
    ]
    return "\n".join(lines) + "\n"


def main():
    output = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "packages/kirin/themes"
    defaults = {t["mode"]: t for t in json.loads((HERE / "default-theme.json").read_text())["themes"]}
    sources = [("default-light", defaults["light"], "gpui-kit's Default Light, Apache-2.0"),
               ("default-dark", defaults["dark"], "gpui-kit's Default Dark, Apache-2.0")]
    for path in sorted((HERE / "gpui").glob("*.json")):
        family = path.stem.split("-")[0]
        credit = f"Kirin's adaptation of {CREDITS[family]}"
        for theme in json.loads(path.read_text())["themes"]:
            sources.append((path.stem, theme, credit))
    for stem, theme, credit in sources:
        _, _, c, style = resolve(theme, defaults[theme["mode"]])
        zui, kirin = tokens(c, style)
        (output / f"{stem}.css").write_text(render(theme["name"], theme["mode"], credit, zui, kirin))
    print(f"{len(sources)} themes written to {output}")


if __name__ == "__main__":
    main()
