//! Translated text of the interface.
//!
//! Each crate with user-facing text keeps its messages in Fluent files under `locales/<locale>/`
//! and embeds them as a [`Catalog`]. Code looks up a message with the `tr!` macro of its crate,
//! which calls [`localize!`](crate::localize) with that crate's catalog.
//!
//! The language is chosen once per process with [`select`], before the first message is looked up.
//! Changing the language therefore takes effect after a restart. A process that never calls
//! `select`, such as a test, shows English. A message that a translation lacks also falls back to
//! English.
//!
//! The locale `en-XA` is a pseudo-locale for testing. It shows the English messages with accented
//! letters and doubled vowels, so text that is not translated stands out, and so does a layout that
//! cannot fit longer text.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fluent_bundle::FluentResource;
use fluent_bundle::concurrent::FluentBundle;
use fluent_langneg::{NegotiationStrategy, negotiate_languages};
use fluent_syntax::ast;
use unic_langid::LanguageIdentifier;

pub use fluent_bundle::FluentArgs;

/// Locale of the source messages. Every other locale translates it.
pub const SOURCE_LOCALE: &str = "en-US";

/// Locale that shows the source messages in pseudo-translation.
pub const PSEUDO_LOCALE: &str = "en-XA";

/// Environment variable that overrides the language preference (e.g. `KIRIN_LANGUAGE=en-XA`).
pub const LANGUAGE_VARIABLE: &str = "KIRIN_LANGUAGE";

/// Embedded Fluent file of one locale.
pub struct Resource {
    pub locale: &'static str,
    /// File name, which appears in error messages.
    pub name: &'static str,
    pub source: &'static str,
}

/// Languages that the user prefers, most preferred first.
struct Selection {
    locales: Vec<LanguageIdentifier>,
    pseudo: bool,
}

static SELECTION: OnceLock<Selection> = OnceLock::new();

/// Chooses the language of the interface for the rest of the process.
///
/// The language is the first of these that is set:
///
/// - the `KIRIN_LANGUAGE` environment variable
/// - `preference`, a BCP 47 tag from the preferences (e.g. `de` or `pt-BR`)
/// - the languages of the operating system
///
/// Each catalog then uses the best of its locales for that language, and English for the rest.
///
/// # Panics
///
/// Panics if a message was looked up before this call, or if it is called twice. Either would
/// mix messages of two languages in one interface.
pub fn select(preference: Option<&str>) {
    let requested: Vec<String> = match std::env::var(LANGUAGE_VARIABLE) {
        Ok(tag) => vec![tag],
        Err(_) => match preference {
            Some(tag) => vec![tag.to_string()],
            None => sys_locale::get_locales().collect(),
        },
    };
    let pseudo = requested.first().is_some_and(|tag| tag == PSEUDO_LOCALE);
    let locales = requested
        .iter()
        .filter_map(|tag| match tag.parse() {
            Ok(locale) => Some(locale),
            Err(error) => {
                log::warn!(target: "kirin::i18n", "Language {tag:?} is not a valid tag: {error}");
                None
            }
        })
        .collect();
    let selection = Selection { locales, pseudo };
    assert!(
        SELECTION.set(selection).is_ok(),
        "the language is selected once, before any message is looked up",
    );
}

fn selection() -> &'static Selection {
    SELECTION.get_or_init(|| Selection {
        locales: Vec::new(),
        pseudo: false,
    })
}

/// Formats a message of a [`Catalog`] with named arguments.
///
/// `id` is a message ID, or `message.attribute` for an attribute. Each argument is a name and
/// a value that converts into a Fluent value, such as a string or a number:
///
/// ```ignore
/// localize!(CATALOG, "selection-instructions", count = instructions.len())
/// ```
///
/// Each crate wraps this macro in its own `tr!`, which supplies the catalog of the crate.
#[macro_export]
macro_rules! localize {
    ($catalog:expr, $id:expr $(,)?) => {
        $catalog.message($id, None)
    };
    ($catalog:expr, $id:expr, $($name:ident = $value:expr),+ $(,)?) => {{
        let mut arguments = $crate::i18n::FluentArgs::new();
        $(arguments.set(stringify!($name), $value);)+
        $catalog.message($id, Some(&arguments))
    }};
}

/// Fluent messages of one crate in every locale that the crate ships.
pub struct Catalog {
    resources: &'static [&'static [Resource]],
    // Bundles to search for a message, in order. The last one is always the source locale.
    bundles: OnceLock<Vec<FluentBundle<FluentResource>>>,
}

impl Catalog {
    // Returns every resource of the catalog.
    fn resources(&self) -> impl Iterator<Item = &'static Resource> {
        self.resources.iter().flat_map(|set| set.iter())
    }

    /// Creates a catalog of the sets of `resources`, which must include the source locale.
    ///
    /// The desktop passes the resources of `kirin-app` and its own, so that it can use the
    /// messages of both crates and translators translate each message once.
    pub const fn new(resources: &'static [&'static [Resource]]) -> Self {
        Self {
            resources,
            bundles: OnceLock::new(),
        }
    }

    /// Returns the message `id` in the selected language.
    ///
    /// Formatting errors are logged, and the message is shown as far as it could be formatted.
    /// A message missing from every bundle is a bug that the catalog test catches. It is logged
    /// and shown as its ID.
    pub fn message(&self, id: &str, arguments: Option<&FluentArgs>) -> String {
        let (name, attribute) = match id.split_once('.') {
            Some((name, attribute)) => (name, Some(attribute)),
            None => (id, None),
        };
        for bundle in self.bundles() {
            let Some(message) = bundle.get_message(name) else {
                continue;
            };
            let pattern = match attribute {
                Some(attribute) => message.get_attribute(attribute).map(|a| a.value()),
                None => message.value(),
            };
            let Some(pattern) = pattern else {
                continue;
            };
            let mut errors = Vec::new();
            let text = bundle.format_pattern(pattern, arguments, &mut errors);
            if !errors.is_empty() {
                log::error!(target: "kirin::i18n", "Message {id} has errors: {errors:?}");
            }
            return text.into_owned();
        }
        log::error!(target: "kirin::i18n", "Message {id} is missing");
        id.to_string()
    }

    /// Returns the locales of the catalog, sorted, with the pseudo-locale.
    pub fn locales(&self) -> Vec<&'static str> {
        let mut locales: BTreeSet<&str> = self.resources().map(|r| r.locale).collect();
        locales.insert(PSEUDO_LOCALE);
        locales.into_iter().collect()
    }

    /// Returns the name of `locale` in its own language (e.g. `Deutsch`).
    ///
    /// The name is the message `language-name` of the locale.
    pub fn language_name(&self, locale: &str) -> String {
        if locale == PSEUDO_LOCALE {
            return "Pseudo-locale (en-XA)".to_string();
        }
        let Ok(identifier) = locale.parse() else {
            return locale.to_string();
        };
        let bundle = self.bundle(&identifier, false);
        bundle
            .get_message("language-name")
            .and_then(|message| message.value())
            .map(|pattern| {
                let mut errors = Vec::new();
                bundle
                    .format_pattern(pattern, None, &mut errors)
                    .into_owned()
            })
            .unwrap_or_else(|| locale.to_string())
    }

    fn bundles(&self) -> &[FluentBundle<FluentResource>] {
        self.bundles.get_or_init(|| {
            let source: LanguageIdentifier = SOURCE_LOCALE.parse().expect("valid source locale");
            let selection = selection();
            if selection.pseudo {
                return vec![self.bundle(&source, true)];
            }
            let available: Vec<LanguageIdentifier> = self
                .locales()
                .into_iter()
                .filter(|locale| *locale != PSEUDO_LOCALE)
                .map(|locale| locale.parse().expect("locale folders have valid names"))
                .collect();
            let mut chosen: Vec<&LanguageIdentifier> = negotiate_languages(
                &selection.locales,
                &available,
                None,
                NegotiationStrategy::Filtering,
            );
            chosen.retain(|locale| **locale != source);
            chosen
                .into_iter()
                .chain([&source])
                .map(|locale| self.bundle(locale, false))
                .collect()
        })
    }

    // Builds the bundle of `locale` from the resources of that locale.
    fn bundle(&self, locale: &LanguageIdentifier, pseudo: bool) -> FluentBundle<FluentResource> {
        let mut bundle = FluentBundle::new_concurrent(vec![locale.clone()]);
        // Fluent wraps each argument in Unicode isolation marks for text of mixed direction. Kirin
        // shows only left-to-right languages, and the marks would end up in copied text.
        bundle.set_use_isolating(false);
        if pseudo {
            bundle.set_transform(Some(pseudo_translate));
        }
        let tag = locale.to_string();
        for resource in self.resources().filter(|r| r.locale == tag) {
            let parsed = FluentResource::try_new(resource.source.to_string()).unwrap_or_else(
                |(parsed, errors)| {
                    log::error!(
                        target: "kirin::i18n",
                        "{}/{} has syntax errors: {errors:?}", resource.locale, resource.name,
                    );
                    parsed
                },
            );
            if let Err(errors) = bundle.add_resource(parsed) {
                log::error!(
                    target: "kirin::i18n",
                    "{}/{} repeats messages: {errors:?}", resource.locale, resource.name,
                );
            }
        }
        bundle
    }

    /// Returns the problems of the catalog files, and of the `tr!` calls in the Rust files under
    /// `source`.
    ///
    /// Each crate runs this in a test. The problems are:
    ///
    /// - a file that does not parse
    /// - a message ID that is defined twice in one locale
    /// - a translated message that the source locale does not define
    /// - a translated message that uses a variable that the source message does not have
    /// - a `tr!` call whose literal ID the source locale does not define
    /// - a source message that no `tr!` call uses, unless its ID starts with one of `dynamic`
    ///
    /// `sources` are the folders of Rust code that use the catalog. `dynamic` lists the prefixes
    /// of IDs that the code builds at run time (e.g. `command-`).
    pub fn problems(&self, sources: &[PathBuf], dynamic: &[&str]) -> Vec<String> {
        let mut problems = Vec::new();
        // Variables of each message ID (with its attribute), by locale.
        let mut locales: BTreeMap<&str, BTreeMap<String, BTreeSet<String>>> = BTreeMap::new();
        for resource in self.resources() {
            let messages = locales.entry(resource.locale).or_default();
            let file = format!("{}/{}", resource.locale, resource.name);
            let parsed = match fluent_syntax::parser::parse(resource.source) {
                Ok(parsed) => parsed,
                Err((parsed, errors)) => {
                    problems.push(format!("{file} has syntax errors: {errors:?}"));
                    parsed
                }
            };
            for entry in parsed.body {
                let ast::Entry::Message(message) = entry else {
                    continue;
                };
                let id = message.id.name;
                if messages.contains_key(id) {
                    problems.push(format!("{file} defines {id} again"));
                }
                let mut variables = BTreeSet::new();
                if let Some(value) = &message.value {
                    pattern_variables(value, &mut variables);
                }
                messages.insert(id.to_string(), variables);
                for attribute in &message.attributes {
                    let mut variables = BTreeSet::new();
                    pattern_variables(&attribute.value, &mut variables);
                    messages.insert(format!("{id}.{}", attribute.id.name), variables);
                }
            }
        }
        let empty = BTreeMap::new();
        let english = locales.get(SOURCE_LOCALE).unwrap_or(&empty);
        for (locale, messages) in &locales {
            if *locale == SOURCE_LOCALE {
                continue;
            }
            for (id, variables) in messages {
                match english.get(id) {
                    None if id != "language-name" => problems.push(format!(
                        "{locale} translates {id}, which {SOURCE_LOCALE} lacks"
                    )),
                    Some(known) => {
                        for unknown in variables.difference(known) {
                            problems.push(format!("{locale}/{id} uses the unknown ${unknown}"));
                        }
                    }
                    None => {}
                }
            }
        }
        let used: BTreeSet<String> = sources
            .iter()
            .flat_map(|source| source_ids(source))
            .collect();
        for id in &used {
            if !english.contains_key(id) {
                problems.push(format!("tr!(\"{id}\") has no {SOURCE_LOCALE} message"));
            }
        }
        for id in english.keys() {
            let message = id.split('.').next().unwrap_or(id);
            let is_used = used
                .iter()
                .any(|used| used.split('.').next() == Some(message));
            if !is_used
                && id != "language-name"
                && !dynamic.iter().any(|prefix| id.starts_with(prefix))
            {
                problems.push(format!("{SOURCE_LOCALE}/{id} is not used"));
            }
        }
        problems
    }
}

// Shows the source messages in pseudo-translation, with accents and longer words.
fn pseudo_translate(text: &str) -> Cow<'_, str> {
    fluent_pseudo::transform(text, false, true)
}

// Adds the names of the variables that `pattern` refers to.
fn pattern_variables(pattern: &ast::Pattern<&str>, variables: &mut BTreeSet<String>) {
    for element in &pattern.elements {
        if let ast::PatternElement::Placeable { expression } = element {
            expression_variables(expression, variables);
        }
    }
}

fn expression_variables(expression: &ast::Expression<&str>, variables: &mut BTreeSet<String>) {
    match expression {
        ast::Expression::Select { selector, variants } => {
            inline_variables(selector, variables);
            for variant in variants {
                pattern_variables(&variant.value, variables);
            }
        }
        ast::Expression::Inline(inline) => inline_variables(inline, variables),
    }
}

fn inline_variables(inline: &ast::InlineExpression<&str>, variables: &mut BTreeSet<String>) {
    match inline {
        ast::InlineExpression::VariableReference { id } => {
            variables.insert(id.name.to_string());
        }
        ast::InlineExpression::FunctionReference { arguments, .. } => {
            arguments_variables(arguments, variables);
        }
        ast::InlineExpression::TermReference {
            arguments: Some(arguments),
            ..
        } => arguments_variables(arguments, variables),
        ast::InlineExpression::Placeable { expression } => {
            expression_variables(expression, variables);
        }
        _ => {}
    }
}

fn arguments_variables(arguments: &ast::CallArguments<&str>, variables: &mut BTreeSet<String>) {
    for argument in &arguments.positional {
        inline_variables(argument, variables);
    }
    for argument in &arguments.named {
        inline_variables(&argument.value, variables);
    }
}

// Returns the literal message IDs of the `tr!` calls in the Rust files under `folder`.
fn source_ids(folder: &Path) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return ids;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            ids.extend(source_ids(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).expect("source files are readable");
            for (at, _) in text.match_indices("tr!(") {
                // `include_str!(` and other macros also end in `tr!(`.
                let macro_name = text[..at].chars().next_back();
                if macro_name.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let call = text[at + "tr!(".len()..].trim_start();
                if let Some(rest) = call.strip_prefix('"')
                    && let Some(end) = rest.find('"')
                    && is_message_id(&rest[..end])
                {
                    ids.insert(rest[..end].to_string());
                }
            }
        }
    }
    ids
}

// Returns `true` if `text` is a Fluent message ID, with an optional attribute.
fn is_message_id(text: &str) -> bool {
    text.split('.').all(|part| {
        part.starts_with(|c: char| c.is_ascii_alphabetic())
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}

/// Embedded Fluent files of `kirin-app`.
pub static RESOURCES: &[Resource] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));

/// Messages of `kirin-app`.
pub static CATALOG: Catalog = Catalog::new(&[RESOURCES]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_no_problems() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        // Commands and menus build their message IDs from their own IDs. `commands` tests them.
        let problems = CATALOG.problems(&[source], &["command-", "menu-"]);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}
