#!/usr/bin/env python3
"""Adds starter themes to packages/kirin/themes/starters.json from palettes.

Every starter theme maps a palette onto the same roles: panel and surface
colours, the primary accent, status colours and syntax. `theme` below is that
mapping; it reproduces Catppuccin Mocha's entry exactly (checked on every
run), so a theme made here has the same keys as the hand-tuned ones.

Themes listed in PALETTES replace an entry of the same name or are added
after the one named in `after`; other entries are left as they are.
Palette sources are listed in agents/docs/themes.md.

    python3 agents/tools/starter_themes.py
"""
import json
import pathlib

STARTERS = pathlib.Path(__file__).resolve().parents[2] / "packages/kirin/themes/starters.json"


def mix(a, b, t):
    """`a` moved a fraction `t` towards `b`, both #rrggbb."""
    x = [int(a[i : i + 2], 16) for i in (1, 3, 5)]
    y = [int(b[i : i + 2], 16) for i in (1, 3, 5)]
    return "#" + "".join(f"{round(p + (q - p) * t):02x}" for p, q in zip(x, y))


def contrast(a, b):
    """WCAG contrast ratio of two #rrggbb colours."""

    def luminance(c):
        rgb = [int(c[i : i + 2], 16) / 255 for i in (1, 3, 5)]
        r, g, b = [x / 12.92 if x <= 0.03928 else ((x + 0.055) / 1.055) ** 2.4 for x in rgb]
        return 0.2126 * r + 0.7152 * g + 0.0722 * b

    x, y = sorted([luminance(a), luminance(b)])
    return (y + 0.05) / (x + 0.05)


def legible(c, towards, bg, ratio):
    """`c` moved towards `towards` just far enough to reach `ratio` against `bg`."""
    for step in range(101):
        moved = mix(c, towards, step / 100)
        if contrast(moved, bg) >= ratio:
            return moved
    return towards


def theme(name, mode, p):
    """A starter theme from palette roles; unset roles take their usual fallbacks."""
    p = dict(p)
    p.setdefault("hover", p["surface"])
    p.setdefault("active", p["accent"])
    p.setdefault("on_primary", p["bg"])
    p.setdefault("on_sidebar_primary", p["bg"])
    p.setdefault("on_status", p["bg"])
    p.setdefault("thumb", p["muted"])
    p.setdefault("yellow", p["warning"])
    p.setdefault("cyan", p["info"])
    p.setdefault("selection", p["primary"] + "55")
    p.setdefault("drop", p["primary"] + "40")
    p.setdefault("editor_fg", p["fg"])
    p.setdefault("active_line", p["surface"])
    p.setdefault("line_number", p["muted"])
    s = dict(p["syntax"])
    s.setdefault("keyword.operator", s["keyword"])
    s.setdefault("boolean", s["keyword"])
    s.setdefault("constructor", s["function"])
    s.setdefault("variable", p["editor_fg"])
    s.setdefault("property", s["variable"])
    s.setdefault("constant", s["number"])
    s.setdefault("string.special", s["string"])
    s.setdefault("comment.doc", s["comment"])
    s.setdefault("punctuation", p["muted"])
    s.setdefault("operator", s["punctuation"])
    s.setdefault("tag", p["red"])

    def each(keys, value):
        return {key: value for key in keys.split()}

    colors = {
        **each("background accordion.background list.background table.background", p["bg"]),
        **each(
            "foreground accent.foreground group_box.foreground description_list_label.foreground"
            " popover.foreground secondary.foreground sidebar.foreground sidebar.accent.foreground"
            " tab.foreground tab.active.foreground table.head.foreground",
            p["fg"],
        ),
        **each(
            "sidebar.background title_bar.background status_bar.background tab_bar.background"
            " tab_bar.segmented.background",
            p["mantle"],
        ),
        "accent.background": p["accent"],
        **each(
            "group_box.background muted.background popover.background secondary.background",
            p["surface"],
        ),
        "secondary.hover.background": p["hover"],
        **each("sidebar.accent.background list.head.background", p["surface"]),
        "list.hover.background": p["hover"],
        "list.even.background": p["surface"],
        "tab.background": p["mantle"],
        "tab.active.background": p["bg"],
        **each(
            "switch.background skeleton.background description_list_label.background", p["surface"]
        ),
        **each(
            "border input.border sidebar.border table.row.border title_bar.border"
            " status_bar.border window.border",
            p["border"],
        ),
        "secondary.active.background": p["active"],
        **each(
            "caret primary.background primary.active.background primary.hover.background"
            " sidebar.primary.background link.foreground link.hover.foreground"
            " link.active.foreground progress_bar.background ring drag_border"
            " list.highlight.foreground list.active.border slider.bar.background"
            " slider.thumb.background",
            p["primary"],
        ),
        "primary.foreground": p["on_primary"],
        "sidebar.primary.foreground": p["on_sidebar_primary"],
        **each(
            "danger.foreground info.foreground success.foreground warning.foreground",
            p["on_status"],
        ),
        **each("muted.foreground scrollbar.thumb.hover.background", p["muted"]),
        "scrollbar.thumb.background": p["thumb"],
        **each("success.background chart.bullish", p["green"]),
        **each("danger.background chart.bearish", p["red"]),
        "warning.background": p["warning"],
        "info.background": p["info"],
        **each("selection.background list.active.background", p["selection"]),
        "drop_target.background": p["drop"],
        "scrollbar.background": p["bg"] + "00",
        "overlay": "#00000070",
        "chart.grid": p["border"],
        "chart.1": p["primary"],
        "chart.2": p["green"],
        "chart.3": p["yellow"],
        "chart.4": p["purple"],
        "chart.5": p["cyan"],
    }
    for hue, value in [
        ("red", p["red"]),
        ("green", p["green"]),
        ("blue", p["primary"]),
        ("yellow", p["yellow"]),
        ("magenta", p["purple"]),
        ("cyan", p["cyan"]),
    ]:
        colors[f"base.{hue}"] = value
        colors[f"base.{hue}.light"] = value
    order = [
        "keyword", "keyword.function", "keyword.operator", "boolean", "function",
        "function.method", "constructor", "variable", "variable.special", "property",
        "attribute", "number", "constant", "string", "string.special", "type", "comment",
        "comment.doc", "punctuation", "punctuation.bracket", "punctuation.delimiter",
        "operator", "tag",
    ]
    s.setdefault("keyword.function", s["keyword"])
    s.setdefault("function.method", s["function"])
    s.setdefault("attribute", s["property"])
    s.setdefault("punctuation.bracket", s["punctuation"])
    s.setdefault("punctuation.delimiter", s["punctuation"])
    return {
        "name": name,
        "mode": mode,
        "colors": colors,
        "highlight": {
            "editor.background": p["bg"],
            "editor.foreground": p["editor_fg"],
            "editor.active_line.background": p["active_line"],
            "editor.line_number": p["line_number"],
            "editor.active_line_number": p["editor_fg"],
            "syntax": {key: {"color": s[key]} for key in order},
        },
    }


def catppuccin(c):
    return {
        "bg": c["base"], "fg": c["text"], "mantle": c["mantle"], "surface": c["surface0"],
        "accent": c["surface1"], "border": c["surface1"], "primary": c["blue"],
        "muted": c["subtext0"], "green": c["green"], "red": c["red"], "warning": c["peach"],
        "info": c["teal"], "purple": c["mauve"],
        "syntax": {
            "keyword": c["mauve"], "function": c["blue"], "variable.special": c["red"],
            "number": c["peach"], "string": c["green"], "type": c["teal"],
            "comment": c["subtext0"],
        },
    }


MOCHA = catppuccin({
    "base": "#1e1e2e", "mantle": "#181825", "surface0": "#313244", "surface1": "#45475a",
    "text": "#cdd6f4", "subtext0": "#a6adc8", "blue": "#89b4fa", "green": "#a6e3a1",
    "red": "#f38ba8", "peach": "#fab387", "teal": "#94e2d5", "mauve": "#cba6f7",
})


def rose_pine(c):
    return {
        "bg": c["base"], "fg": c["text"], "mantle": c["mantle"], "surface": c["surface"],
        "accent": c["accent"], "border": c["accent"], "primary": c["iris"],
        "selection": c["iris"] + "40", "muted": c["subtle"], "green": c["foam"],
        "red": c["love"], "warning": c["gold"], "info": c["iris"], "cyan": c["foam"],
        "purple": c["iris"],
        "syntax": {
            "keyword": c["pine"], "function": c["rose"], "variable.special": c["iris"],
            "number": c["gold"], "string": c["gold"], "type": c["foam"],
            "comment": c["muted"], "punctuation": c["subtle"], "tag": c["foam"],
        },
    }


def everforest(c):
    return {
        "bg": c["bg0"], "fg": c["fg"], "mantle": c["bg_dim"], "surface": c["bg1"],
        "accent": c["bg3"], "border": c["bg3"], "selection": c["bg4"], "primary": c["green"],
        "muted": c["muted"], "green": c["green"], "red": c["red"], "warning": c["yellow"],
        "info": c["blue"], "cyan": c["aqua"], "purple": c["purple"],
        "syntax": {
            "keyword": c["red"], "function": c["green"], "variable.special": c["blue"],
            "number": c["purple"], "string": c["aqua"], "type": c["yellow"],
            "comment": c["grey1"], "punctuation": c["grey2"], "tag": c["orange"],
        },
    }


def github(c):
    return {
        "bg": c["canvas"], "fg": c["fg"], "mantle": c["inset"], "surface": c["subtle"],
        "accent": c["border"], "border": c["border"], "primary": c["emphasis"],
        "on_primary": "#ffffff", "muted": c["muted"], "green": c["success"],
        "red": c["danger"], "warning": c["attention"], "info": c["cyan"],
        "purple": c["done"],
        "syntax": {
            "keyword": c["keyword"], "function": c["entity"], "variable.special": c["variable"],
            "number": c["constant"], "string": c["string"], "type": c["tag"],
            "comment": c["comment"], "punctuation": c["fg"], "tag": c["tag"],
        },
    }


def kanagawa(c):
    return {
        "bg": c["bg"], "fg": c["fg"], "mantle": c["mantle"], "surface": c["surface"],
        "accent": c["accent"], "border": c["accent"], "selection": c["visual"],
        "primary": c["function"], "muted": c["muted"], "green": c["string"],
        "red": c["red"], "warning": c["warning"], "info": c["info"], "cyan": c["type"],
        "yellow": c["identifier"], "purple": c["keyword"],
        "active_line": c["surface"], "line_number": c["line_number"],
        "syntax": {
            "keyword": c["keyword"], "function": c["function"],
            "variable.special": c["identifier"], "number": c["number"],
            "string": c["string"], "type": c["type"], "comment": c["comment"],
            "punctuation": c["punctuation"], "operator": c["operator"], "tag": c["red"],
        },
    }


# Each entry: (name, mode, palette roles, the theme it follows in the list).
PALETTES = [
    ("Catppuccin Frappé", "dark", catppuccin({
        "base": "#303446", "mantle": "#292c3c", "surface0": "#414559", "surface1": "#51576d",
        "text": "#c6d0f5", "subtext0": "#a5adce", "blue": "#8caaee", "green": "#a6d189",
        "red": "#e78284", "peach": "#ef9f76", "teal": "#81c8be", "mauve": "#ca9ee6",
    }), "Catppuccin Latte"),
    ("Catppuccin Macchiato", "dark", catppuccin({
        "base": "#24273a", "mantle": "#1e2030", "surface0": "#363a4f", "surface1": "#494d64",
        "text": "#cad3f5", "subtext0": "#a5adcb", "blue": "#8aadf4", "green": "#a6da95",
        "red": "#ed8796", "peach": "#f5a97f", "teal": "#8bd5ca", "mauve": "#c6a0f6",
    }), "Catppuccin Frappé"),
    # Gruvbox Dark's roles with the light palette's faded accents; the soft
    # background (bg0_s) keeps panels a step darker than the editor, as the
    # hard one does in the dark theme.
    ("Gruvbox Light", "light", catppuccin({
        "base": "#fbf1c7", "mantle": "#f2e5bc", "surface0": "#ebdbb2", "surface1": "#d5c4a1",
        "text": "#3c3836", "subtext0": "#665c54", "blue": "#076678", "green": "#79740e",
        "red": "#9d0006", "peach": "#af3a03", "teal": "#427b58", "mauve": "#8f3f71",
    }), "Gruvbox Dark"),
    ("Nord", "dark", {
        # Nord has nothing darker than its background, so panels take the
        # next Polar Night step up. Comments use the brightened nord3 of
        # Nord's own editor ports.
        "bg": "#2e3440", "fg": "#d8dee9", "mantle": "#3b4252", "surface": "#434c5e",
        "accent": "#4c566a", "border": "#4c566a", "primary": "#88c0d0",
        "muted": mix("#616e88", "#d8dee9", 0.45), "line_number": "#616e88",
        "active_line": "#3b4252", "green": "#a3be8c", "red": "#bf616a",
        "warning": "#ebcb8b", "info": "#8fbcbb", "purple": "#b48ead",
        "syntax": {
            "keyword": "#81a1c1", "function": "#88c0d0", "variable.special": "#d08770",
            "number": "#b48ead", "string": "#a3be8c", "type": "#8fbcbb",
            "comment": "#616e88", "punctuation": "#eceff4", "operator": "#81a1c1",
            "tag": "#81a1c1",
        },
    }, None),
    ("Nord Light", "light", {
        # Not an official Nord theme: Snow Storm surfaces with Polar Night
        # text, and Frost and Aurora accents taken towards nord0 until they
        # read on the light background (4.5:1 for text, 3:1 for icons).
        "bg": "#eceff4", "fg": "#2e3440", "mantle": "#e5e9f0", "surface": "#d8dee9",
        "accent": mix("#d8dee9", "#4c566a", 0.25), "border": mix("#d8dee9", "#4c566a", 0.25),
        "primary": "#5e81ac", "on_primary": "#eceff4", "muted": "#4c566a",
        "active_line": "#e5e9f0",
        "green": legible("#a3be8c", "#2e3440", "#eceff4", 3),
        "red": legible("#bf616a", "#2e3440", "#eceff4", 3),
        "warning": legible("#d08770", "#2e3440", "#eceff4", 3),
        "yellow": legible("#ebcb8b", "#2e3440", "#eceff4", 3),
        "info": legible("#88c0d0", "#2e3440", "#eceff4", 3),
        "cyan": legible("#8fbcbb", "#2e3440", "#eceff4", 3),
        "purple": legible("#b48ead", "#2e3440", "#eceff4", 3),
        "syntax": {
            "keyword": legible("#5e81ac", "#2e3440", "#eceff4", 4.5),
            "function": legible("#88c0d0", "#2e3440", "#eceff4", 4.5),
            "variable.special": legible("#d08770", "#2e3440", "#eceff4", 4.5),
            "number": legible("#b48ead", "#2e3440", "#eceff4", 4.5),
            "string": legible("#a3be8c", "#2e3440", "#eceff4", 4.5),
            "type": legible("#8fbcbb", "#2e3440", "#eceff4", 4.5),
            "comment": legible("#616e88", "#2e3440", "#eceff4", 4.5),
            "punctuation": "#4c566a",
            "tag": legible("#bf616a", "#2e3440", "#eceff4", 4.5),
        },
    }, "Nord"),
    ("VS Code Light", "light", {
        # Light+ (light_vs.json with light_plus.json), as VS Code Dark is Dark+.
        "bg": "#ffffff", "fg": "#333333", "editor_fg": "#000000", "mantle": "#f3f3f3",
        "surface": "#e8e8e8", "accent": "#d6d6d6", "border": "#d4d4d4",
        "primary": "#007acc", "on_primary": "#ffffff", "selection": "#add6ff",
        "muted": "#6f6f6f", "line_number": "#237893", "active_line": "#f3f3f3",
        "green": "#388a34", "red": "#e51400", "warning": "#bf8803", "info": "#1a85ff",
        "cyan": "#267f99", "purple": "#af00db",
        "syntax": {
            "keyword": "#0000ff", "function": "#795e26", "variable": "#001080",
            "variable.special": "#001080", "number": "#098658", "string": "#a31515",
            "type": "#267f99", "comment": "#008000", "punctuation": "#000000",
            "tag": "#800000",
        },
    }, "VS Code Dark"),
    ("Dracula", "dark", {
        "bg": "#282a36", "fg": "#f8f8f2", "mantle": "#21222c", "surface": "#343746",
        "accent": "#44475a", "border": "#44475a", "selection": "#44475a",
        "primary": "#bd93f9", "muted": mix("#6272a4", "#f8f8f2", 0.35),
        "line_number": "#6272a4", "active_line": "#44475a", "green": "#50fa7b",
        "red": "#ff5555", "warning": "#ffb86c", "info": "#8be9fd", "yellow": "#f1fa8c",
        "purple": "#ff79c6",
        "syntax": {
            "keyword": "#ff79c6", "function": "#50fa7b", "variable.special": "#ffb86c",
            "number": "#bd93f9", "string": "#f1fa8c", "type": "#8be9fd",
            "comment": "#6272a4", "punctuation": "#f8f8f2", "operator": "#ff79c6",
            "tag": "#ff79c6",
        },
    }, None),
    ("GitHub Light", "light", github({
        "canvas": "#ffffff", "inset": "#f6f8fa", "subtle": "#eaeef2", "border": "#d0d7de",
        "fg": "#1f2328", "muted": "#656d76", "emphasis": "#0969da", "success": "#1a7f37",
        "danger": "#cf222e", "attention": "#9a6700", "cyan": "#1b7c83", "done": "#8250df",
        "keyword": "#cf222e", "entity": "#8250df", "variable": "#953800",
        "constant": "#0550ae", "string": "#0a3069", "tag": "#116329", "comment": "#6e7781",
    }), None),
    ("GitHub Dark", "dark", github({
        "canvas": "#0d1117", "inset": "#010409", "subtle": "#161b22", "border": "#30363d",
        "fg": "#e6edf3", "muted": "#7d8590", "emphasis": "#1f6feb", "success": "#3fb950",
        "danger": "#f85149", "attention": "#d29922", "cyan": "#39c5cf", "done": "#a371f7",
        "keyword": "#ff7b72", "entity": "#d2a8ff", "variable": "#ffa657",
        "constant": "#79c0ff", "string": "#a5d6ff", "tag": "#7ee787", "comment": "#8b949e",
    }), None),
    ("GitHub Dark Dimmed", "dark", github({
        "canvas": "#22272e", "inset": "#1c2128", "subtle": "#2d333b", "border": "#444c56",
        "fg": "#adbac7", "muted": "#768390", "emphasis": "#316dca", "success": "#57ab5a",
        "danger": "#e5534b", "attention": "#c69026", "cyan": "#39c5cf", "done": "#986ee2",
        "keyword": "#f47067", "entity": "#dcbdfb", "variable": "#f69d50",
        "constant": "#6cb6ff", "string": "#96d0ff", "tag": "#8ddb8c", "comment": "#768390",
    }), None),
    ("Rosé Pine", "dark", rose_pine({
        "base": "#191724", "mantle": "#1f1d2e", "surface": "#26233a", "accent": "#403d52",
        "text": "#e0def4", "subtle": "#908caa", "muted": "#6e6a86", "love": "#eb6f92",
        "gold": "#f6c177", "rose": "#ebbcba", "pine": "#31748f", "foam": "#9ccfd8",
        "iris": "#c4a7e7",
    }), None),
    ("Rosé Pine Moon", "dark", rose_pine({
        "base": "#232136", "mantle": "#2a273f", "surface": "#393552", "accent": "#44415a",
        "text": "#e0def4", "subtle": "#908caa", "muted": "#6e6a86", "love": "#eb6f92",
        "gold": "#f6c177", "rose": "#ea9a97", "pine": "#3e8fb0", "foam": "#9ccfd8",
        "iris": "#c4a7e7",
    }), None),
    # Light themes whose yellow is too pale for a warning icon on the panel
    # background take a darker warning (about 3:1), as Ayu Light does.
    ("Rosé Pine Dawn", "light", {**rose_pine({
        "base": "#faf4ed", "mantle": "#f2e9e1", "surface": "#dfdad9", "accent": "#cecacd",
        "text": "#575279", "subtle": "#797593", "muted": "#9893a5", "love": "#b4637a",
        "gold": "#ea9d34", "rose": "#d7827e", "pine": "#286983", "foam": "#56949f",
        "iris": "#907aa9",
    }), "warning": mix("#ea9d34", "#575279", 0.35), "yellow": "#ea9d34"}, None),
    ("Everforest Dark", "dark", everforest({
        "bg_dim": "#232a2e", "bg0": "#2d353b", "bg1": "#343f44", "bg3": "#475258",
        "bg4": "#4f585e", "fg": "#d3c6aa", "muted": "#9da9a0", "grey1": "#859289",
        "grey2": "#9da9a0", "red": "#e67e80", "orange": "#e69875", "yellow": "#dbbc7f",
        "green": "#a7c080", "aqua": "#83c092", "blue": "#7fbbb3", "purple": "#d699b6",
    }), None),
    ("Everforest Light", "light", {**everforest({
        "bg_dim": "#efebd4", "bg0": "#fdf6e3", "bg1": "#f4f0d9", "bg3": "#e0dcc7",
        "bg4": "#bdc3af", "fg": "#5c6a72", "muted": "#829181", "grey1": "#939f91",
        "grey2": "#829181", "red": "#f85552", "orange": "#f57d26", "yellow": "#dfa000",
        "green": "#8da101", "aqua": "#35a77c", "blue": "#3a94c5", "purple": "#df69ba",
    }), "warning": mix("#dfa000", "#5c6a72", 0.4), "yellow": "#dfa000"}, None),
    ("Darcula", "dark", {
        "bg": "#2b2b2b", "fg": "#bbbbbb", "editor_fg": "#a9b7c6", "mantle": "#3c3f41",
        "surface": "#45494a", "accent": "#515658", "border": "#515151",
        "primary": "#4b6eaf", "on_primary": "#ffffff", "selection": "#214283",
        "muted": "#888888", "line_number": "#606366", "active_line": "#323232",
        "green": "#629755", "red": "#c75450", "warning": "#bbb529", "info": "#6897bb",
        "cyan": "#299999", "purple": "#9876aa",
        "syntax": {
            "keyword": "#cc7832", "function": "#ffc66d", "variable.special": "#9876aa",
            "number": "#6897bb", "string": "#6a8759", "type": "#a9b7c6",
            "comment": "#808080", "punctuation": "#a9b7c6", "tag": "#e8bf6a",
        },
    }, None),
    ("JetBrains Dark", "dark", {
        "bg": "#1e1f22", "fg": "#dfe1e5", "editor_fg": "#bcbec4", "mantle": "#2b2d30",
        "surface": "#393b40", "accent": "#43454a", "border": "#393b40",
        "primary": "#3574f0", "on_primary": "#ffffff", "selection": "#2e436e",
        "muted": "#868a91", "line_number": "#4b5059", "active_line": "#26282e",
        "green": "#5fb865", "red": "#f75464", "warning": "#f2c55c", "info": "#548af7",
        "cyan": "#2aacb8", "purple": "#c77dbb",
        "syntax": {
            "keyword": "#cf8e6d", "function": "#56a8f5", "variable.special": "#c77dbb",
            "number": "#2aacb8", "string": "#6aab73", "type": "#bcbec4",
            "comment": "#7a7e85", "punctuation": "#bcbec4", "tag": "#d5b778",
        },
    }, None),
    ("JetBrains Light", "light", {
        "bg": "#ffffff", "fg": "#000000", "editor_fg": "#080808", "mantle": "#f7f8fa",
        "surface": "#ebecf0", "accent": "#dfe1e5", "border": "#dfe1e5",
        "primary": "#3574f0", "on_primary": "#ffffff", "selection": "#a6d2ff",
        "muted": "#6c707e", "line_number": "#aeb3c2", "active_line": "#f6f8fe",
        "green": "#208a3c", "red": "#e55765", "warning": "#c27d04", "info": "#3574f0",
        "cyan": "#00627a", "purple": "#871094",
        "syntax": {
            "keyword": "#0033b3", "function": "#00627a", "variable.special": "#871094",
            "number": "#1750eb", "string": "#067d17", "type": "#080808",
            "comment": "#8c8c8c", "punctuation": "#080808", "tag": "#0033b3",
        },
    }, None),
    ("Kanagawa Wave", "dark", kanagawa({
        "bg": "#1f1f28", "fg": "#dcd7ba", "mantle": "#16161d", "surface": "#2a2a37",
        "accent": "#363646", "visual": "#2d4f67", "muted": "#938aa9",
        "line_number": "#54546d", "red": "#e46876", "warning": "#ff9e3b",
        "info": "#7fb4ca", "keyword": "#957fb8", "function": "#7e9cd8",
        "string": "#98bb6c", "number": "#d27e99", "type": "#7aa89f",
        "identifier": "#e6c384", "comment": "#727169", "punctuation": "#9cabca",
        "operator": "#c0a36e",
    }), None),
    ("Kanagawa Dragon", "dark", kanagawa({
        "bg": "#181616", "fg": "#c5c9c5", "mantle": "#12120f", "surface": "#282727",
        "accent": "#393836", "visual": "#2d4f67", "muted": "#a6a69c",
        "line_number": "#625e5a", "red": "#c4746e", "warning": "#c4b28a",
        "info": "#8ea4a2", "keyword": "#8992a7", "function": "#8ba4b0",
        "string": "#8a9a7b", "number": "#a292a3", "type": "#8ea4a2",
        "identifier": "#c4b28a", "comment": "#737c73", "punctuation": "#9e9b93",
        "operator": "#c4746e",
    }), None),
    ("Kanagawa Lotus", "light", {**kanagawa({
        "bg": "#f2ecbc", "fg": "#545464", "mantle": "#e5ddb0", "surface": "#e7dba0",
        "accent": "#d5cea3", "visual": "#c9cbd1", "muted": "#716e61",
        "line_number": "#8a8980", "red": "#c84053", "warning": "#e98a00",
        "info": "#4e8ca2", "keyword": "#624c83", "function": "#4d699b",
        "string": "#6f894e", "number": "#b35b79", "type": "#597b75",
        "identifier": "#77713f", "comment": "#8a8980", "punctuation": "#4e8ca2",
        "operator": "#836f4a",
    }), "warning": "#cc6d00"}, None),
]


def main():
    data = json.loads(STARTERS.read_text())
    themes = data["themes"]
    mocha = next(t for t in themes if t["name"] == "Catppuccin Mocha")
    made = theme("Catppuccin Mocha", "dark", MOCHA)
    assert made == mocha, "the role mapping no longer reproduces Catppuccin Mocha"
    for name, mode, palette, after in PALETTES:
        made = theme(name, mode, palette)
        names = [t["name"] for t in themes]
        if name in names:
            themes[names.index(name)] = made
        elif after in names:
            themes.insert(names.index(after) + 1, made)
        else:
            themes.append(made)
    STARTERS.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n")
    print(f"{len(themes)} starter themes")


if __name__ == "__main__":
    main()
