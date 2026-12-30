#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The language files say the same things, and the code uses only keys that exist.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use pecule::{
    agent::forms::FormKind,
    db::{
        admin::{changes::Action, export::Sheet, logins::LoginOutcome},
        agent::Status as ProposalStatus,
    },
    domain::{
        budget::{Kind, Section, Status},
        icons::{IconChoice, Pictogram},
        tax_parameters::TaxParameter,
        wealth::kinds::{TrackingMode, UpdateCategory},
    },
    simulators::{fields::Field, income_tax, loan, rental},
};

/// Keys and texts of a language file. Two spaces per level, as written in `locales/`.
fn texts(lang: &str) -> BTreeMap<String, String> {
    let mut parents: Vec<String> = Vec::new();
    let mut texts = BTreeMap::new();
    for line in fs::read_to_string(format!("locales/{lang}.yml"))
        .unwrap()
        .lines()
    {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let level = (line.len() - line.trim_start().len()) / 2;
        let (key, text) = line.trim().split_once(':').unwrap();
        parents.truncate(level);
        parents.push(key.trim_matches('"').to_owned());
        let text = text.trim();
        if !text.is_empty() {
            // A text between quotes is written as in JSON.
            let text = if text.starts_with('"') {
                serde_json::from_str(text).unwrap()
            } else {
                text.to_owned()
            };
            let known = texts.insert(parents.join("."), text);
            assert!(
                known.is_none(),
                "{lang}: {} is written twice",
                parents.join(".")
            );
        }
    }
    texts
}

fn values(text: &str) -> BTreeSet<&str> {
    text.split("%{")
        .skip(1)
        .filter_map(|rest| rest.split('}').next())
        .collect()
}

fn files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, found);
        } else {
            found.push(path);
        }
    }
}

#[test]
fn both_languages_have_the_same_keys_and_values() {
    let (english, french) = (texts("en"), texts("fr"));
    let keys = |texts: &BTreeMap<String, String>| texts.keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&english), keys(&french));
    for (key, text) in &english {
        assert_eq!(values(text), values(&french[key]), "{key}");
        assert!(!text.is_empty() && !french[key].is_empty(), "{key}");
    }
}

#[test]
fn every_text_is_read_by_the_program_as_written() {
    use pecule::i18n::Lang;
    for lang in Lang::ALL {
        for (key, text) in texts(lang.code()) {
            assert_eq!(lang.text(&key), text, "{}: {key}", lang.code());
        }
    }
}

fn codes<'a, T: Copy>(
    start: &'a str,
    all: &'a [T],
    code: impl Fn(T) -> &'static str + 'a,
) -> impl Iterator<Item = String> + 'a {
    all.iter()
        .map(move |value| format!("{start}.{}", code(*value)))
}

/// Keys that the code makes from the name of a field or of a parameter.
fn built_keys() -> BTreeSet<String> {
    let parameters = TaxParameter::ALL
        .iter()
        .map(|parameter| format!("tax_parameter.{}", parameter.key()));
    let fields = [&loan::FIELDS, &rental::FIELDS, &income_tax::FIELDS]
        .into_iter()
        .flat_map(|fields| fields.iter());
    let forms = FormKind::ALL.iter().flat_map(|form| {
        ["one", "the"].map(|article| format!("agent.form.{}.{article}", form.code()))
    });
    fields
        .flat_map(Field::text_keys)
        .map(ToOwned::to_owned)
        .chain(parameters)
        .chain(forms)
        .chain(codes(
            "agent.status",
            ProposalStatus::ALL,
            ProposalStatus::code,
        ))
        .chain(codes("budget.kind", Kind::ALL, Kind::code))
        .chain(codes("budget.status", Status::ALL, Status::code))
        .chain(codes("budget.section", Section::ALL, Section::code))
        .chain(codes("pictogram", Pictogram::ALL, Pictogram::code))
        .chain(codes("icon_choice", IconChoice::ALL, IconChoice::code))
        .chain(codes(
            "price_category",
            UpdateCategory::ALL,
            UpdateCategory::code,
        ))
        .chain(codes(
            "wealth.tracking_mode",
            TrackingMode::ALL,
            TrackingMode::code,
        ))
        .chain(codes("admin.done", Action::ALL, Action::code))
        .chain(codes("admin.login", LoginOutcome::ALL, LoginOutcome::code))
        .chain(codes("export.file", &Sheet::ALL, Sheet::code))
        .collect()
}

#[test]
fn every_key_used_exists_and_every_key_is_used() {
    let known = texts("en");
    let sections: BTreeSet<_> = known
        .keys()
        .map(|key| key.split('.').next().unwrap())
        .collect();
    let mut sources = Vec::new();
    files(Path::new("src"), &mut sources);
    files(Path::new("templates"), &mut sources);
    let mut used = BTreeSet::new();
    for path in sources {
        let source = fs::read_to_string(&path).unwrap();
        for quoted in source.split('"').skip(1).step_by(1) {
            let looks_like_a_key = quoted.contains('.')
                && sections.contains(quoted.split('.').next().unwrap())
                && quoted
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._".contains(&b));
            // Not a key: the start of several, which end with a code or the name of a field.
            let is_prefix = known.keys().any(|key| {
                key.strip_prefix(quoted)
                    .is_some_and(|end| end.starts_with('.'))
            }) && !["one", "other", "vowel"]
                .iter()
                .any(|end| known.contains_key(&format!("{quoted}.{end}")));
            if looks_like_a_key
                && !is_prefix
                && ![".html", ".com"].iter().any(|end| quoted.ends_with(end))
            {
                // `count` and `of_month` choose between two versions of the same text.
                let versions = [".one", ".other", ".vowel"].map(|end| format!("{quoted}{end}"));
                let found: Vec<_> = std::iter::once(quoted.to_owned())
                    .chain(versions)
                    .filter(|key| known.contains_key(key))
                    .collect();
                assert!(!found.is_empty(), "{}: {quoted}", path.display());
                used.extend(found);
            }
        }
    }
    // These are built in the code: `error.{name}.title`, `date.month.m{number}`, codes...
    let built = built_keys();
    for key in &built {
        assert!(known.contains_key(key), "{key} does not exist");
    }
    let is_built = |key: &str| {
        if built.contains(key) {
            return true;
        }
        [
            // Pages and fields of the administration: its tests look for a key left on a page.
            "admin.field.",
            "admin.subject.",
            "agent.token.help.",
            "budget.source.",
            "error.",
            "export.column.",
            "date.weekday.",
            "date.month.",
            "date.short_month.",
            "income_tax.advice.",
            "rental.compare.",
            "rental.component.",
            "rental.letting.",
            "rental.regime.",
            "rental.section.",
            "rental.short_letting.",
            "rental.situation_note.",
            "wealth.account_kind.",
            "wealth.asset_class.",
            "wealth.asset_kind.",
            "wealth.contribution_kind.",
            "wealth.period.",
            "wealth.region.",
        ]
        .iter()
        .any(|start| key.starts_with(start))
    };
    let unused: Vec<_> = known
        .keys()
        .filter(|key| !used.contains(*key) && !is_built(key))
        .collect();
    assert!(unused.is_empty(), "never used: {unused:?}");
}
