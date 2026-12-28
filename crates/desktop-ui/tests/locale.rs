//! Every sentence the interface asks for exists, in both languages and with
//! the same values to fill in.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const LOCALES: &str = include_str!("../locales/app.yml");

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

#[test]
fn both_languages_fill_in_the_same_values() {
    for (key, (english, portuguese)) in sentences() {
        assert_eq!(values(&english), values(&portuguese), "{key}");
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
