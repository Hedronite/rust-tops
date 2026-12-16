//! Validation of `YYYY-MM-DD` expiry dates for exemptions.
//!
//! Kept as a leaf module so property tests can compile it on its own.

const DAYS_IN_MONTH: [u8; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/// Whether `text` is a real `YYYY-MM-DD` day.
pub(crate) fn valid_expiry(text: &str) -> bool {
    let Some((year, month, day)) = parse_ymd(text) else {
        return false;
    };
    let Some(max) = days_in_month(year, month) else {
        return false;
    };
    (1..=max).contains(&day)
}

pub(crate) fn parse_ymd(text: &str) -> Option<(i32, u8, u8)> {
    let bytes = text.as_bytes();
    let dashed = bytes.len() == 10 && bytes.get(4) == Some(&b'-') && bytes.get(7) == Some(&b'-');
    if !dashed {
        return None;
    }
    let year = text.get(0..4)?.parse().ok()?;
    let month = text.get(5..7)?.parse().ok()?;
    let day = text.get(8..10)?.parse().ok()?;
    Some((year, month, day))
}

fn days_in_month(year: i32, month: u8) -> Option<u8> {
    let index = usize::from(month.checked_sub(1)?);
    let normal = *DAYS_IN_MONTH.get(index)?;
    match month == 2 && leap(year) {
        true => Some(29),
        false => Some(normal),
    }
}

fn leap(year: i32) -> bool {
    let by4 = year % 4 == 0;
    let by100 = year % 100 == 0;
    let by400 = year % 400 == 0;
    by4 && (!by100 || by400)
}
