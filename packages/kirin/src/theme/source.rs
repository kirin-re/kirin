//! Parses theme files.
//!
//! A theme file starts with a comment that names the theme and says whether it is light or dark,
//! followed by custom property declarations:
//!
//! ```css
//! /* Kirin theme
//! name: Nord
//! mode: dark */
//! --zui-color-background: #2e3440;
//! --kirin-syntax-keyword: #81a1c1;
//! ```
//!
//! Properties starting with `--zui-` are zgui-ui's tokens, and those starting with `--kirin-` are
//! Kirin's colours for syntax, the listing, the graph and the minimap. The declarations may also be
//! wrapped in `:root { … }`.

use std::path::PathBuf;

/// Surface brightness that a theme is made for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

/// Where a theme came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Bundled,
    File(PathBuf),
}

/// One theme of the catalog.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeSource {
    /// Its file stem: what preferences save.
    pub id: String,
    pub name: String,
    pub mode: Mode,
    pub origin: Origin,
    /// The declarations, without the header comment or a wrapping rule.
    pub css: String,
}

impl ThemeSource {
    /// Reads a theme file's text. `id` is its file stem.
    pub fn parse(id: &str, text: &str, origin: Origin) -> Result<Self, String> {
        let header = text
            .trim_start()
            .strip_prefix("/*")
            .and_then(|rest| rest.split_once("*/"))
            .map(|(header, _)| header)
            .ok_or("A theme starts with a comment that names it (name:, mode:)")?;
        let field = |key: &str| {
            header.lines().find_map(|line| {
                let (k, v) = line.trim().split_once(':')?;
                (k.trim().eq_ignore_ascii_case(key)).then(|| v.trim().to_owned())
            })
        };
        let name = field("name")
            .filter(|n| !n.is_empty())
            .ok_or("The theme has no name:")?;
        let mode = match field("mode").as_deref() {
            Some("light") => Mode::Light,
            Some("dark") => Mode::Dark,
            _ => return Err("The theme's mode: must be light or dark".into()),
        };
        Ok(Self {
            id: id.to_owned(),
            name,
            mode,
            origin,
            css: declarations(text),
        })
    }

    /// Returns only the `--kirin-*` declarations, for the Kirin stylesheet.
    pub fn kirin_declarations(&self) -> String {
        split(&self.css)
            .filter(|d| d.starts_with("--kirin-"))
            .map(|d| format!("{d};\n"))
            .collect()
    }
}

/// Returns every declaration in `text`, without comments or any wrapping rule.
fn declarations(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..]
            .split_once("*/")
            .map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    let body = match (out.find('{'), out.rfind('}')) {
        (Some(open), Some(close)) if open < close => out[open + 1..close].to_owned(),
        _ => out,
    };
    split(&body).map(|d| format!("{d};\n")).collect()
}

fn split(css: &str) -> impl Iterator<Item = &str> {
    css.split(';')
        .map(str::trim)
        .filter(|d| d.starts_with("--"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_header_and_declarations() {
        let theme = ThemeSource::parse(
            "nord",
            "/* Kirin theme\n   name: Nord\n   mode: dark */\n:root { --zui-color-background: #2e3440; /* x */ --kirin-syntax-keyword: #81a1c1 }",
            Origin::Bundled,
        )
        .unwrap();
        assert_eq!(theme.name, "Nord");
        assert_eq!(theme.mode, Mode::Dark);
        assert_eq!(
            theme.css,
            "--zui-color-background: #2e3440;\n--kirin-syntax-keyword: #81a1c1;\n"
        );
        assert_eq!(
            theme.kirin_declarations(),
            "--kirin-syntax-keyword: #81a1c1;\n"
        );
    }

    #[test]
    fn refuses_a_file_without_a_header() {
        assert!(ThemeSource::parse("x", "--zui-color-background: red;", Origin::Bundled).is_err());
    }
}
