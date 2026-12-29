//! Turns values and codes into sentences in the user's language.

use chrono::{DateTime, Local, TimeZone as _};
use domain::Language;
use rust_i18n::t;

/// Sets the language of the whole application and returns its tag.
pub fn set_language(language: Language) -> &'static str {
    let system = || sys_locale::get_locale().unwrap_or_default().to_lowercase();
    let tag = match language {
        Language::English => "en",
        Language::BrazilianPortuguese => "pt-BR",
        Language::System if system().starts_with("pt") => "pt-BR",
        Language::System => "en",
    };
    rust_i18n::set_locale(tag);
    gpui_kit::component::set_locale(tag);
    tag
}

fn is_portuguese() -> bool {
    rust_i18n::locale().starts_with("pt")
}

/// A sentence that depends on data: `group` is a section of the locale file.
pub fn dynamic(group: &str, name: &str) -> String {
    let key = format!("{group}.{name}");
    let text = t!(&key).into_owned();
    // A missing entry comes back as its key; the bare code is more honest.
    if text.ends_with(&key) { name.replace('_', " ") } else { text }
}

/// What a running transfer is doing. A recovery goes through steps of its own.
pub fn stage(name: &str) -> String {
    let own = format!("recovery_state.{name}");
    let text = t!(&own).into_owned();
    let is_step = !text.ends_with(&own);
    let common = dynamic("stage", name);
    if is_step && common == name.replace('_', " ") { text } else { common }
}

/// Explains an error, warning or state code of the core.
pub fn code(code: &str) -> String {
    dynamic("code", code)
}

/// What the user can do about an error.
pub fn advice(code: &str) -> String {
    let key = format!("fix.{code}");
    let text = t!(&key).into_owned();
    if text.ends_with(&key) { t!("fix.other").into_owned() } else { text }
}

/// Picks the words that agree with a number: in `{item|items}` the first is
/// for exactly one. The number is the closest one before the words, or the
/// one after them when they start the sentence.
pub fn counted(sentence: &str) -> String {
    let is_number = |word: &&str| word.starts_with(|c: char| c.is_ascii_digit());
    let trim = |word: &str| word.trim_matches(|c: char| !c.is_ascii_digit()).to_owned();
    let mut out = String::with_capacity(sentence.len());
    let mut rest = sentence;
    while let Some((before, (forms, after))) = rest.split_once('{').and_then(|(before, rest)| Some((before, rest.split_once('}')?))) {
        out.push_str(before);
        let Some((one, many)) = forms.split_once('|') else {
            out.push_str(&format!("{{{forms}}}"));
            rest = after;
            continue;
        };
        let number = out.split_whitespace().rev().find(is_number).or_else(|| after.split_whitespace().find(is_number)).map(trim);
        out.push_str(if number.as_deref() == Some("1") { one } else { many });
        rest = after;
    }
    out + rest
}

pub fn count(value: u64) -> String {
    let digits = value.to_string();
    let separator = if is_portuguese() { '.' } else { ',' };
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
}

/// Binary units, the way the operating system shows file sizes.
pub fn bytes(value: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if value < 1024 {
        return format!("{value} B");
    }
    let mut scaled = value as f64 / 1024.0;
    let mut unit = 0;
    while scaled >= 999.5 && unit + 1 < UNITS.len() {
        scaled /= 1024.0;
        unit += 1;
    }
    let decimals = if scaled >= 99.95 { 0 } else { usize::from(scaled < 9.995) + 1 };
    let number = format!("{scaled:.decimals$}");
    let number = if decimals > 0 { number.trim_end_matches('0').trim_end_matches('.') } else { &number };
    let number = if is_portuguese() { number.replace('.', ",") } else { number.to_owned() };
    format!("{number} {}", UNITS[unit])
}

/// What the notification area says about the work in progress.
pub fn tray_line(running: u64, upload_speed: u64, download_speed: u64) -> String {
    if running == 0 {
        return t!("tray.idle").into_owned();
    }
    t!("tray.busy", n = count(running), up = speed(upload_speed), down = speed(download_speed)).into_owned()
}

pub fn speed(bytes_per_s: u64) -> String {
    format!("{}/s", bytes(bytes_per_s))
}

/// What a size field shows: nothing means no limit.
pub fn optional_bytes(value: Option<u64>) -> String {
    value.map(bytes).unwrap_or_default()
}

fn local(at_ms: i64) -> Option<DateTime<Local>> {
    Local.timestamp_millis_opt(at_ms).single()
}

pub fn date(at_ms: i64) -> String {
    let format = if is_portuguese() { "%d/%m/%Y" } else { "%Y-%m-%d" };
    local(at_ms).map(|at| at.format(format).to_string()).unwrap_or_default()
}

pub fn date_time(at_ms: i64) -> String {
    let format = if is_portuguese() { "%d/%m/%Y %H:%M" } else { "%Y-%m-%d %H:%M" };
    local(at_ms).map(|at| at.format(format).to_string()).unwrap_or_default()
}

/// The capture date in the zone where the item was taken.
pub fn capture_date(taken_at_ms: i64, offset_s: i64) -> String {
    let format = if is_portuguese() { "%d/%m/%Y %H:%M" } else { "%Y-%m-%d %H:%M" };
    DateTime::from_timestamp_millis(taken_at_ms + offset_s * 1000).map(|at| at.format(format).to_string()).unwrap_or_default()
}

pub fn date_time_or_never(at_ms: Option<i64>) -> String {
    at_ms.map(date_time).unwrap_or_else(|| t!("common.never").into_owned())
}

pub fn duration(seconds: u64) -> String {
    match seconds {
        0..60 => t!("common.seconds", n = seconds).into_owned(),
        60..3600 => t!("common.minutes", n = seconds / 60).into_owned(),
        _ => t!("common.hours", h = seconds / 3600, m = seconds % 3600 / 60).into_owned(),
    }
}

pub fn percent(done: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { (done as f64 / total as f64 * 100.0).min(100.0) as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_agree_with_their_number() {
        assert_eq!(counted("Mover 1 {item|itens} para a lixeira?"), "Mover 1 item para a lixeira?");
        assert_eq!(counted("0 {item|itens}, 1 {selecionado|selecionados}"), "0 itens, 1 selecionado");
        assert_eq!(counted("{Falta|Faltam} 1 {item|itens}"), "Falta 1 item");
        assert_eq!(counted("1.001 {item|itens}, 1 GB"), "1.001 itens, 1 GB");
        assert_eq!(counted("up to {name}"), "up to {name}");
    }

    #[test]
    fn sizes_are_short_and_localized() {
        rust_i18n::set_locale("en");
        let shown = |value: u64| bytes(value);
        assert_eq!(shown(1023), "1023 B");
        assert_eq!(shown(1536), "1.5 KB");
        assert_eq!(shown(10 << 30), "10 GB");
        assert_eq!(shown(1_048_575), "1 MB");
        assert_eq!(shown(1_288_490_189), "1.2 GB");
        assert_eq!(shown(120 << 20), "120 MB");
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(count(999), "999");
        // What is shown can be typed back.
        assert_eq!(domain::parse_bytes(&shown(1536)), Ok(Some(1536)));
    }
}
