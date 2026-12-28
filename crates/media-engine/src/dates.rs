use chrono::{NaiveDate, NaiveDateTime};

/// Finds a capture date in names such as `IMG_20230415_142530.jpg`,
/// `2023-04-15 14.25.30.png`, `IMG-20230415-WA0001.jpg` or `PXL_20230415_…`.
/// Without a time, midday is returned so a timezone cannot move the day.
pub fn date_from_file_name(name: &str) -> Option<NaiveDateTime> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let bytes = stem.as_bytes();
    for start in 0..bytes.len() {
        if start > 0 && bytes[start - 1].is_ascii_digit() {
            continue;
        }
        if let Some((date, used)) = date_at(&bytes[start..]) {
            return time_at(&bytes[start + used..]).and_then(|(h, m, s)| date.and_hms_opt(h, m, s)).or(date.and_hms_opt(12, 0, 0));
        }
    }
    None
}

fn number(bytes: &[u8]) -> Option<u32> {
    bytes.iter().try_fold(0, |n, b| b.is_ascii_digit().then(|| n * 10 + u32::from(b - b'0')))
}

fn is_separator(byte: u8) -> bool {
    matches!(byte, b'-' | b'_' | b'.' | b':' | b' ')
}

fn date_at(bytes: &[u8]) -> Option<(NaiveDate, usize)> {
    let year = number(bytes.get(..4)?)?;
    let separated = is_separator(*bytes.get(4)?);
    let (month, day, used) = if separated {
        if bytes.get(7) != bytes.get(4) {
            return None;
        }
        (bytes.get(5..7)?, bytes.get(8..10)?, 10)
    } else {
        (bytes.get(4..6)?, bytes.get(6..8)?, 8)
    };
    if !(1990..=2100).contains(&year) {
        return None;
    }
    Some((NaiveDate::from_ymd_opt(year as i32, number(month)?, number(day)?)?, used))
}

fn time_at(bytes: &[u8]) -> Option<(u32, u32, u32)> {
    let skip = bytes.iter().take_while(|b| is_separator(**b) || **b == b'T').count();
    if skip > 3 {
        return None;
    }
    let bytes = &bytes[skip..];
    if is_separator(*bytes.get(2)?) {
        Some((number(bytes.get(..2)?)?, number(bytes.get(3..5)?)?, number(bytes.get(6..8)?)?))
    } else {
        Some((number(bytes.get(..2)?)?, number(bytes.get(2..4)?)?, number(bytes.get(4..6)?)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_names() {
        for (name, expected) in [
            ("IMG_20230415_142530.jpg", Some("2023-04-15T14:25:30")),
            ("PXL_20230415_142530123.MP.jpg", Some("2023-04-15T14:25:30")),
            ("2023-04-15 14.25.30.png", Some("2023-04-15T14:25:30")),
            ("Screenshot_2023-04-15-14-25-30.png", Some("2023-04-15T14:25:30")),
            ("IMG-20230415-WA0001.jpg", Some("2023-04-15T12:00:00")),
            ("IMG_20231345_1.jpg", None),
            ("DSC01234.jpg", None),
            ("1234567890123.jpg", None),
            ("foto_ção_20230415.jpg", Some("2023-04-15T12:00:00")),
        ] {
            assert_eq!(date_from_file_name(name).map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string()).as_deref(), expected, "{name}");
        }
    }
}
