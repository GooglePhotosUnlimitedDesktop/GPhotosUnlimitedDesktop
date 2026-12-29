//! Turns values and codes into sentences in the user's language.

use chrono::{DateTime, Local, TimeZone as _};
use domain::Language;
use rust_i18n::t;

/// The languages of the interface: tag, and name in the language itself.
pub const LANGUAGES: [(Language, &str, &str); 10] = [
    (Language::English, "en", "English"),
    (Language::BrazilianPortuguese, "pt-BR", "Português (Brasil)"),
    (Language::Spanish, "es", "Español"),
    (Language::French, "fr", "Français"),
    (Language::German, "de", "Deutsch"),
    (Language::Indonesian, "id", "Bahasa Indonesia"),
    (Language::Russian, "ru", "Русский"),
    (Language::Hindi, "hi", "हिन्दी"),
    (Language::SimplifiedChinese, "zh-CN", "简体中文"),
    (Language::Japanese, "ja", "日本語"),
];

/// The tag that serves a system language such as "es-MX" or "zh_TW".
fn closest(system: &str) -> &'static str {
    let base = |tag: &str| tag.split(['-', '_']).next().unwrap_or_default().to_lowercase();
    LANGUAGES.iter().find(|(_, tag, _)| base(tag) == base(system)).map_or("en", |(_, tag, _)| tag)
}

/// Sets the language of the whole application and returns its tag.
pub fn set_language(language: Language) -> &'static str {
    let tag = LANGUAGES
        .iter()
        .find(|(known, ..)| *known == language)
        .map_or_else(|| closest(&sys_locale::get_locale().unwrap_or_default()), |(_, tag, _)| tag);
    rust_i18n::set_locale(tag);
    gpui_kit::component::set_locale(tag);
    tag
}

/// Fonts for the scripts that Roboto lacks, of Windows, macOS and Linux.
/// Without them, a system in another language mixes fonts within a word.
pub fn script_fonts() -> Option<gpui_kit::FontFallbacks> {
    let names: &[&str] = match &*rust_i18n::locale() {
        "zh-CN" => &["Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC"],
        "ja" => &["Yu Gothic UI", "Hiragino Sans", "Noto Sans CJK JP"],
        "hi" => &["Nirmala UI", "Kohinoor Devanagari", "Noto Sans Devanagari"],
        _ => return None,
    };
    Some(gpui_kit::FontFallbacks::from_fonts(names.iter().map(|name| (*name).to_owned()).collect()))
}

/// A sentence as a language has it, with its values still to fill in.
pub fn in_language(tag: &str, key: &str) -> String {
    t!(key, locale = tag).into_owned()
}

/// What separates thousands and decimals. The space does not break lines.
fn separators() -> (char, char) {
    match &*rust_i18n::locale() {
        "pt-BR" | "es" | "de" | "id" => ('.', ','),
        "fr" | "ru" => ('\u{a0}', ','),
        _ => (',', '.'),
    }
}

fn date_format() -> &'static str {
    match &*rust_i18n::locale() {
        "pt-BR" | "es" | "fr" | "hi" | "id" => "%d/%m/%Y",
        "de" | "ru" => "%d.%m.%Y",
        "zh-CN" | "ja" => "%Y/%m/%d",
        _ => "%Y-%m-%d",
    }
}

/// Which form of a word goes with a number.
fn form(tag: &str, number: u64) -> usize {
    match tag {
        "fr" | "hi" => usize::from(number > 1),
        "ru" => match (number % 10, number % 100) {
            (1, tens) if tens != 11 => 0,
            (2..=4, tens) if !(12..=14).contains(&tens) => 1,
            _ => 2,
        },
        _ => usize::from(number != 1),
    }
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

/// Picks the words that agree with a number: `{item|items}` has one form for
/// each case of the language. The number is the closest one before the words,
/// or the one after them when they start the sentence.
pub fn counted(sentence: &str) -> String {
    let number = |text: &str, last: bool| {
        // Thousands may be separated by a space that does not break.
        let words = text.split(|c: char| c.is_whitespace() && c != '\u{a0}');
        let mut numbers = words.filter(|word| word.starts_with(|c: char| c.is_ascii_digit()));
        let word = if last { numbers.next_back() } else { numbers.next() }?;
        word.chars().filter(char::is_ascii_digit).collect::<String>().parse::<u64>().ok()
    };
    let mut out = String::with_capacity(sentence.len());
    let mut rest = sentence;
    while let Some((before, (forms, after))) = rest.split_once('{').and_then(|(before, rest)| Some((before, rest.split_once('}')?))) {
        out.push_str(before);
        rest = after;
        if !forms.contains('|') {
            out.push_str(&format!("{{{forms}}}"));
            continue;
        }
        let number = number(&out, true).or_else(|| number(after, false)).unwrap_or(0);
        let index = form(&rust_i18n::locale(), number);
        out.push_str(forms.split('|').nth(index).or_else(|| forms.split('|').next_back()).unwrap_or_default());
    }
    out + rest
}

pub fn count(value: u64) -> String {
    let digits = value.to_string();
    let (separator, _) = separators();
    // Hindi groups by two above the thousands: 12,34,567.
    let hindi = &*rust_i18n::locale() == "hi";
    let mut out = String::with_capacity(digits.len() * 2);
    for (index, digit) in digits.chars().enumerate() {
        let left = digits.len() - index;
        if index > 0 && (left == 3 || left > 3 && if hindi { left % 2 == 1 } else { left.is_multiple_of(3) }) {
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
    let number = number.replace('.', &separators().1.to_string());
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
    local(at_ms).map(|at| at.format(date_format()).to_string()).unwrap_or_default()
}

pub fn date_time(at_ms: i64) -> String {
    let format = format!("{} %H:%M", date_format());
    local(at_ms).map(|at| at.format(&format).to_string()).unwrap_or_default()
}

/// The capture date in the zone where the item was taken.
pub fn capture_date(taken_at_ms: i64, offset_s: i64) -> String {
    let format = format!("{} %H:%M", date_format());
    DateTime::from_timestamp_millis(taken_at_ms + offset_s * 1000).map(|at| at.format(&format).to_string()).unwrap_or_default()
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

/// A running clock, such as "1:05:09".
pub fn clock(time: std::time::Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// When something that takes this long is done: the time, and the day if it
/// is not today.
pub fn done_at(left: std::time::Duration) -> String {
    let now = Local::now();
    let at = now + chrono::Duration::from_std(left).unwrap_or_default();
    if at.date_naive() == now.date_naive() { at.format("%H:%M").to_string() } else { date_time(at.timestamp_millis()) }
}

pub fn percent(done: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { (done as f64 / total as f64 * 100.0).min(100.0) as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The language is one for the whole process.
    static LANGUAGE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn words_agree_with_their_number() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        rust_i18n::set_locale("pt-BR");
        assert_eq!(counted("Mover 1 {item|itens} para a lixeira?"), "Mover 1 item para a lixeira?");
        assert_eq!(counted("0 {item|itens}, 1 {selecionado|selecionados}"), "0 itens, 1 selecionado");
        assert_eq!(counted("{Falta|Faltam} 1 {item|itens}"), "Falta 1 item");
        assert_eq!(counted("1.001 {item|itens}, 1 GB"), "1.001 itens, 1 GB");
        assert_eq!(counted("up to {name}"), "up to {name}");
        rust_i18n::set_locale("fr");
        assert_eq!(counted(&format!("{} {{élément|éléments}}", count(1001))), "1\u{a0}001 éléments");
        assert_eq!(counted("0 {élément|éléments}"), "0 élément");
        rust_i18n::set_locale("ru");
        let files = |n| counted(&format!("{} {{файл|файла|файлов}}", count(n)));
        let all = [1, 3, 5, 11, 12, 21, 22, 111, 1001].map(files);
        let words = ["файл", "файла", "файлов", "файлов", "файлов", "файл", "файла", "файлов", "файл"];
        for (text, word) in all.iter().zip(words) {
            assert_eq!(text.split(' ').next_back(), Some(word), "{text}");
        }
        rust_i18n::set_locale("en");
    }

    #[test]
    fn the_system_language_finds_its_closest() {
        let found = ["es-MX", "zh_TW", "zh-Hans-CN", "pt-PT", "ja-JP", "sv-SE", ""].map(closest);
        assert_eq!(found, ["es", "zh-CN", "zh-CN", "pt-BR", "ja", "en", "en"]);
    }

    #[test]
    fn a_clock_is_read_at_a_glance() {
        let shown = [0, 65, 3909, 100 * 3600].map(|s| clock(std::time::Duration::from_secs(s)));
        assert_eq!(shown, ["0:00", "1:05", "1:05:09", "100:00:00"]);
    }

    #[test]
    fn sizes_are_short_and_localized() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        for (tag, thousands, size) in [
            ("de", "1.234.567", "1,5 KB"),
            ("ru", "1\u{a0}234\u{a0}567", "1,5 KB"),
            ("hi", "12,34,567", "1.5 KB"),
            ("ja", "1,234,567", "1.5 KB"),
        ] {
            rust_i18n::set_locale(tag);
            assert_eq!((count(1_234_567).as_str(), bytes(1536).as_str()), (thousands, size), "{tag}");
            assert_eq!(domain::parse_bytes(&bytes(1536)), Ok(Some(1536)));
        }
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
