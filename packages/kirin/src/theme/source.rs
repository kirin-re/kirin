//! Parsing of theme files.
//!
//! Kirin parses theme files here.
//!
//! A theme file is a stylesheet. Its `:root` rule defines zgui-ui's `--zui-*` tokens and Kirin's
//! `--kirin-*` colors for syntax, the listing, the graph, and the minimap. Its `color-scheme`
//! property sets whether the theme is light or dark:
//!
//! ```css
//! /* name: Nord */
//! :root {
//!     color-scheme: dark;
//!     --zui-color-background: #2e3440;
//!     --kirin-syntax-keyword: #81a1c1;
//! }
//! .kl-address { color: #616e88; }
//! ```
//!
//! Every part is optional:
//!
//! - A `name:` line in a comment gives the theme its name. Without one, the theme is named after
//!   its file.
//! - A theme without `color-scheme: light` is dark.
//! - Rules for other selectors are applied as written after Kirin's own styles.
//! - Declarations outside any rule are treated as `:root` declarations.

use std::path::PathBuf;

/// Surface brightness that a theme is made for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

/// Origin of a theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Bundled,
    File(PathBuf),
}

/// Theme of the catalog.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeSource {
    /// File stem. Kirin stores it in preferences to select the theme.
    pub id: String,
    pub name: String,
    pub mode: Mode,
    pub origin: Origin,
    /// Custom property declarations from the `:root` rules, one per line.
    pub root: String,
    /// Rules for other selectors and at-rules, copied as written.
    pub rules: String,
}

impl ThemeSource {
    /// Parses the text of a theme file.
    ///
    /// `id` is the file stem. It is used as the name of the theme if the file has no `name:` line.
    pub fn parse(id: &str, text: &str, origin: Origin) -> Self {
        let name = comments(text)
            .flat_map(str::lines)
            .find_map(|line| {
                let (key, value) = line.trim().split_once(':')?;
                key.trim()
                    .eq_ignore_ascii_case("name")
                    .then(|| value.trim())
            })
            .filter(|name| !name.is_empty())
            .unwrap_or(id)
            .to_owned();
        let mut root = String::new();
        let mut rules = String::new();
        let mut mode = Mode::Dark;
        for (selector, body) in blocks(text) {
            match selector {
                Some(selector) if selector.trim() != ":root" => {
                    rules.push_str(&format!("{} {{{body}}}\n", selector.trim()));
                }
                _ => {
                    for (property, value) in declarations(&body) {
                        if property == "color-scheme" {
                            if value.split_whitespace().next() == Some("light") {
                                mode = Mode::Light;
                            }
                        } else if property.starts_with("--") {
                            root.push_str(&format!("{property}: {value};\n"));
                        }
                    }
                }
            }
        }
        Self {
            id: id.to_owned(),
            name,
            mode,
            origin,
            root,
            rules,
        }
    }

    /// Returns the `--kirin-*` declarations of `root`, one per line, for Kirin's own stylesheet.
    ///
    /// The full `root` is also passed to zgui-ui as CSS.
    pub fn kirin_declarations(&self) -> String {
        self.root
            .lines()
            .filter(|line| line.starts_with("--kirin-"))
            .map(|line| format!("{line}\n"))
            .collect()
    }
}

/// Returns the text of every comment in `css`.
fn comments(css: &str) -> impl Iterator<Item = &str> {
    css.split("/*")
        .skip(1)
        .filter_map(|rest| rest.split_once("*/").map(|(comment, _)| comment))
}

/// Returns `css` without its comments.
fn uncommented(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..]
            .split_once("*/")
            .map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

/// Splits a stylesheet into its top-level blocks.
///
/// Each block consists of the prelude of a rule or at-rule and the text inside its braces. Nested
/// blocks are left unsplit inside that text. Text outside any rule has no prelude.
fn blocks(css: &str) -> Vec<(Option<String>, String)> {
    let css = uncommented(css);
    let mut blocks = Vec::new();
    let mut depth = 0usize;
    // Offset where the current prelude starts, or where its body starts after the opening brace.
    let mut start = 0;
    let mut prelude = None;
    for (index, character) in css.char_indices() {
        match character {
            '{' => {
                if depth == 0 {
                    // A prelude may follow loose declarations, as in `--a: 1; .x`.
                    let text = &css[start..index];
                    let (loose, selector) = text.rsplit_once(';').unwrap_or(("", text));
                    blocks.push((None, loose.to_owned()));
                    prelude = Some(selector.to_owned());
                    start = index + 1;
                }
                depth += 1;
            }
            '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    blocks.push((prelude.take(), css[start..index].to_owned()));
                    start = index + 1;
                }
            }
            _ => {}
        }
    }
    if depth == 0 {
        blocks.push((None, css[start..].to_owned()));
    }
    blocks
}

/// Returns the `property: value` pairs of a declaration block.
fn declarations(body: &str) -> impl Iterator<Item = (&str, &str)> {
    body.split(';').filter_map(|declaration| {
        let (property, value) = declaration.split_once(':')?;
        let (property, value) = (property.trim(), value.trim());
        (!property.is_empty() && !value.is_empty()).then_some((property, value))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_stylesheet() {
        let theme = ThemeSource::parse(
            "nord",
            "/* Nord\n   name: Nord */\n:root {\n  color-scheme: light;\n  --zui-color-background: #2e3440; /* x */\n  --kirin-syntax-keyword: #81a1c1\n}\n.kl-address { color: red; }\n@media (min-width: 10px) { .a { color: blue } }",
            Origin::Bundled,
        );
        assert_eq!(theme.name, "Nord");
        assert_eq!(theme.mode, Mode::Light);
        assert_eq!(
            theme.root,
            "--zui-color-background: #2e3440;\n--kirin-syntax-keyword: #81a1c1;\n"
        );
        assert_eq!(
            theme.kirin_declarations(),
            "--kirin-syntax-keyword: #81a1c1;\n"
        );
        assert_eq!(
            theme.rules,
            ".kl-address { color: red; }\n@media (min-width: 10px) { .a { color: blue } }\n"
        );
    }

    #[test]
    fn a_bare_file_is_a_dark_theme_named_after_its_file() {
        let theme = ThemeSource::parse("mine", "--zui-color-background: red;", Origin::Bundled);
        assert_eq!(theme.name, "mine");
        assert_eq!(theme.mode, Mode::Dark);
        assert_eq!(theme.root, "--zui-color-background: red;\n");
        assert_eq!(theme.rules, "");
    }
}
