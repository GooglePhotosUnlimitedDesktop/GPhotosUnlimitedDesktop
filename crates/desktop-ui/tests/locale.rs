//! Every sentence the interface asks for exists, in every language and with
//! the same values to fill in.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const LOCALES: &str = include_str!("../locales/app.yml");

/// The languages with a file of their own.
const OTHERS: [(&str, &str); 8] = [
    ("es", include_str!("../locales/es.yml")),
    ("fr", include_str!("../locales/fr.yml")),
    ("de", include_str!("../locales/de.yml")),
    ("id", include_str!("../locales/id.yml")),
    ("ru", include_str!("../locales/ru.yml")),
    ("hi", include_str!("../locales/hi.yml")),
    ("zh-CN", include_str!("../locales/zh-CN.yml")),
    ("ja", include_str!("../locales/ja.yml")),
];

/// Sentences by key, as English and Portuguese.
fn sentences() -> BTreeMap<String, (String, String)> {
    let mut all = BTreeMap::new();
    let mut lines = LOCALES.lines().skip(1).filter(|line| !line.is_empty());
    while let Some(key) = lines.next() {
        let mut text = |tag: &str| {
            let line = lines.next().and_then(|line| line.trim().strip_prefix(tag)).unwrap_or_else(|| panic!("{key} has no {tag}"));
            serde_json::from_str::<String>(line.trim()).unwrap()
        };
        let entry = (text("en:"), text("pt-BR:"));
        assert!(!entry.0.is_empty() && !entry.1.is_empty(), "{key}");
        assert!(all.insert(key.trim_end_matches(':').to_owned(), entry).is_none(), "{key} appears twice");
    }
    all
}

fn sources(folder: &Path, out: &mut String) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else {
            out.push_str(&std::fs::read_to_string(path).unwrap());
        }
    }
}

fn values(text: &str) -> BTreeSet<&str> {
    text.split("%{").skip(1).filter_map(|rest| rest.split_once('}')).map(|(name, _)| name).collect()
}

/// The words to choose from by number, such as `{item|items}`.
fn forms(text: &str) -> Vec<usize> {
    let braces = text.match_indices('{').filter(|(at, _)| !text[..*at].ends_with('%'));
    braces.map(|(at, _)| text[at..].split('}').next().unwrap().split('|').count()).collect()
}

#[test]
fn every_language_says_everything_with_the_same_values() {
    let all = sentences();
    for (key, (english, portuguese)) in &all {
        assert_eq!(values(english), values(portuguese), "{key}");
        assert!(forms(english).iter().chain(&forms(portuguese)).all(|n| *n == 2), "{key}");
    }
    assert_eq!(OTHERS.len() + 2, desktop_ui::text::LANGUAGES.len());
    for (tag, file) in OTHERS {
        assert!(desktop_ui::text::LANGUAGES.iter().any(|(_, known, _)| *known == tag), "{tag}");
        let expected = match tag {
            "ru" => 3,
            "id" | "zh-CN" | "ja" => 0,
            _ => 2,
        };
        let mut known = BTreeSet::new();
        for line in file.lines().skip(1).filter(|line| !line.is_empty()) {
            let (key, text) = line.split_once(": ").unwrap();
            let (key, text): (String, String) = (serde_json::from_str(key).unwrap(), serde_json::from_str(text).unwrap());
            let (english, _) = all.get(&key).unwrap_or_else(|| panic!("{tag}: {key} is not used"));
            assert!(!text.trim().is_empty(), "{tag}: {key}");
            assert_eq!(values(english), values(&text), "{tag}: {key}");
            assert!(forms(&text).iter().all(|n| *n == expected), "{tag}: {key} has the wrong number of forms");
            // What the program really shows, not only what the file has.
            assert_eq!(desktop_ui::text::in_language(tag, &key), text, "{tag}: {key}");
            assert!(known.insert(key), "{tag}: a key appears twice");
        }
        let missing: Vec<_> = all.keys().filter(|key| !known.contains(*key)).collect();
        assert!(missing.is_empty(), "{tag} lacks {missing:#?}");
    }
}

#[test]
fn every_key_in_the_code_exists() {
    let all = sentences();
    let mut code = String::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut code);
    let mut missing = BTreeSet::new();
    // Other macros, such as `format!`, end in the same letters.
    let calls = code.match_indices("t!(").filter(|(at, _)| !code[..*at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_'));
    for call in calls.map(|(at, opening)| &code[at + opening.len()..]) {
        let Some(rest) = call.trim_start().strip_prefix('"') else { continue };
        let (key, rest) = rest.split_once('"').unwrap();
        let Some((english, _)) = all.get(key) else {
            missing.insert(key.to_owned());
            continue;
        };
        // The values are named arguments up to the end of the call.
        let mut depth = 1;
        let end = rest.find(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0
        });
        let arguments = &rest[..end.unwrap()];
        for value in values(english) {
            assert!(arguments.contains(&format!("{value} = ")), "{key} is not given {value}");
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}

#[test]
fn every_step_of_a_transfer_is_translated() {
    desktop_ui::text::set_language(domain::Language::BrazilianPortuguese);
    let steps = domain::RecoveryState::ALL.map(|state| state.as_str());
    for step in steps.into_iter().chain(["album", "checking", "committing", "confirming", "finishing", "hashing", "metadata"]) {
        assert_ne!(desktop_ui::text::stage(step), step.replace('_', " "));
    }
}

#[test]
fn every_state_and_code_has_a_sentence() {
    let all = sentences();
    let mut missing = Vec::new();
    let mut check = |group: &str, names: &[&str]| {
        missing.extend(names.iter().map(|name| format!("{group}.{name}")).filter(|key| !all.contains_key(key)));
    };
    check("state", &domain::TransferState::ALL.map(|state| state.as_str()));
    check("recovery_state", &domain::RecoveryState::ALL.map(|state| state.as_str()));
    check("transfer_kind", &["upload", "download", "recovery", "replicate"]);
    check("kind", &["photo", "video", "unknown"]);
    check("stage", &["album", "checking", "committing", "confirming", "downloading", "finishing", "hashing", "metadata", "uploading"]);
    let months: Vec<_> = (1..=12).map(|month| month.to_string()).collect();
    check("month", &months.iter().map(String::as_str).collect::<Vec<_>>());
    check("nav", &desktop_ui::pages::Destination::ALL.map(|page| page.id()));

    // Codes are string literals of the core, given to these constructors.
    let mut core = String::new();
    for folder in ["application", "media-engine", "domain"] {
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(folder).join("src"), &mut core);
    }
    let literals = |opening: &str| -> Vec<String> {
        let found = core.split(opening).skip(1).filter_map(|rest| rest.split_once('"')).map(|(code, _)| code.to_owned());
        found.filter(|code| code.chars().all(|c| c.is_ascii_lowercase() || c == '_')).collect()
    };
    for opening in ["Refused(\"", "Transient(\"", "Blocked(\"", "Attention(\"", "issues.push(\"", "Err(\""] {
        let codes = literals(opening);
        assert!(!codes.is_empty(), "{opening}");
        check("code", &codes.iter().map(String::as_str).collect::<Vec<_>>());
    }
    for (opening, group) in [
        ("Severity::Good, \"", "finding"),
        ("Severity::Warning, \"", "finding"),
        ("Severity::Problem, \"", "finding"),
        ("add_history(account, \"", "history"),
    ] {
        let codes = literals(opening);
        assert!(!codes.is_empty(), "{opening}");
        check(group, &codes.iter().map(String::as_str).collect::<Vec<_>>());
    }
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "{missing:#?}");
}
