//! Words and numbers as the posts say them: times in the reader's zone, numbers by their `NumberFormat`.

use next_board::pb::chart::NumberFormat;

/// "08:30" for today, "6 Nov, 17:00" for another day this year, "6 Nov 2025" before. `now` in seconds.
pub fn time(seconds: i64, now: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let (Ok(at), Ok(now)) = (jiff::Timestamp::from_second(seconds), jiff::Timestamp::from_second(now)) else {
        return String::new();
    };
    let (at, now) = (at.to_zoned(zone.clone()), now.to_zoned(zone));
    if at.date() == now.date() {
        at.strftime("%H:%M").to_string()
    } else if at.year() == now.year() {
        at.strftime("%-d %b, %H:%M").to_string()
    } else {
        at.strftime("%-d %b %Y").to_string()
    }
}

/// "08:30": a post's time beside its name, its day in the divider above it (Format.swift:72's Fmt.time)
pub fn clock(seconds: i64) -> String {
    jiff::Timestamp::from_second(seconds).map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%H:%M").to_string()).unwrap_or_default()
}

/// The day a post fell on here, as the divider over a day's first post says it (Format.swift:65's Fmt.day): "Today",
/// "Yesterday", else "Monday 3 November".
pub fn day(seconds: i64, now: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let (Ok(at), Ok(now)) = (jiff::Timestamp::from_second(seconds), jiff::Timestamp::from_second(now)) else {
        return String::new();
    };
    let (at, now) = (at.to_zoned(zone.clone()).date(), now.to_zoned(zone).date());
    if at == now {
        "Today".into()
    } else if now.yesterday().is_ok_and(|y| y == at) {
        "Yesterday".into()
    } else {
        at.strftime("%A %-d %B").to_string()
    }
}

/// the day a time fell on here, to compare two posts' days
pub fn date_of(seconds: i64) -> Option<jiff::civil::Date> {
    jiff::Timestamp::from_second(seconds).ok().map(|t| t.to_zoned(jiff::tz::TimeZone::system()).date())
}

/// the time in full, for a tooltip and the accessibility tree
pub fn full(seconds: i64) -> String {
    jiff::Timestamp::from_second(seconds)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%A %-d %B %Y, %H:%M").to_string())
        .unwrap_or_default()
}

pub fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// 1234567.5 as "1,234,567.5"; at most `max` fraction digits, at least `min`
pub fn grouped(n: f64, min: usize, max: usize) -> String {
    let neg = n < 0.0;
    let s = format!("{:.*}", max, n.abs());
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut frac = frac.to_string();
    while frac.len() > min && frac.ends_with('0') {
        frac.pop();
    }
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if !frac.is_empty() {
        out.push('.');
        out.push_str(&frac);
    }
    if neg && out.chars().any(|c| c.is_ascii_digit() && c != '0') { format!("-{out}") } else { out }
}

/// A number the way its chart's format says: decimal, currency, percent, compact.
pub fn number(n: f64, f: Option<&NumberFormat>) -> String {
    let Some(f) = f else { return grouped(n, 0, 2) };
    let min = f.minimum_fraction_digits.unwrap_or(0).max(0) as usize;
    let max = (f.maximum_fraction_digits.unwrap_or(2).max(0) as usize).max(min);
    let compact = f.notation.to_i32() == 2;
    let (v, suffix) = if compact {
        match n.abs() {
            a if a >= 1e9 => (n / 1e9, "B"),
            a if a >= 1e6 => (n / 1e6, "M"),
            a if a >= 1e3 => (n / 1e3, "K"),
            _ => (n, ""),
        }
    } else {
        (n, "")
    };
    match f.style.to_i32() {
        3 => format!("{}%", grouped(v * 100.0, min, max)),
        2 => {
            let sym = match f.currency.as_deref().unwrap_or("") {
                "GBP" => "£".to_string(),
                "USD" => "$".to_string(),
                "EUR" => "€".to_string(),
                "JPY" => "¥".to_string(),
                "" => String::new(),
                c => format!("{c} "),
            };
            format!("{sym}{}{suffix}", grouped(v, min.max(if compact { 0 } else { 2 }), max.max(if compact { 1 } else { 2 })))
        }
        _ => {
            let unit = f.unit.as_deref().map(|u| format!(" {u}")).unwrap_or_default();
            format!("{}{suffix}{unit}", grouped(v, min, if compact { max.min(1) } else { max }))
        }
    }
}

/// "2026-07" as "Jul 2026", "2026-07-14" as "14 Jul"; anything else as it is
pub fn period(s: &str) -> String {
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let p: Vec<&str> = s.get(..10).unwrap_or(s).split('-').collect();
    let month = |m: &str| m.parse::<usize>().ok().filter(|m| (1..=12).contains(m)).map(|m| months[m - 1]);
    match (p.as_slice(), s.len()) {
        ([y, m], 7) if y.len() == 4 => month(m).map(|m| format!("{m} {}", &y[2..])).unwrap_or_else(|| s.to_string()),
        ([_, m, d], 10..) => match (month(m), d.parse::<u32>()) {
            (Some(m), Ok(d)) => format!("{d} {m}"),
            _ => s.to_string(),
        },
        _ => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouping() {
        assert_eq!(grouped(1234567.5, 0, 2), "1,234,567.5");
        assert_eq!(grouped(1204.0, 0, 2), "1,204");
        assert_eq!(grouped(-0.001, 0, 2), "0");
        assert_eq!(grouped(0.5, 2, 2), "0.50");
        assert_eq!(grouped(-12.0, 0, 0), "-12");
    }

    #[test]
    fn formats() {
        assert_eq!(number(42.0, None), "42");
        let pct = NumberFormat { style: next_board::pb::chart::number_format::Style::STYLE_PERCENT.into(), ..Default::default() };
        assert_eq!(number(0.256, Some(&pct)), "25.6%");
        let cur = NumberFormat {
            style: next_board::pb::chart::number_format::Style::STYLE_CURRENCY.into(),
            currency: Some("GBP".into()),
            ..Default::default()
        };
        assert_eq!(number(1234.5, Some(&cur)), "£1,234.50");
        let compact = NumberFormat {
            notation: next_board::pb::chart::number_format::Notation::NOTATION_COMPACT.into(),
            ..Default::default()
        };
        assert_eq!(number(1_500_000.0, Some(&compact)), "1.5M");
        assert_eq!(number(950.0, Some(&compact)), "950");
    }

    #[test]
    fn periods() {
        assert_eq!(period("2026-07"), "Jul 26");
        assert_eq!(period("2026-07-14"), "14 Jul");
        assert_eq!(period("2026-07-14T10:00:00Z"), "14 Jul");
        assert_eq!(period("Q3"), "Q3");
    }

    #[test]
    fn times() {
        let day = 1_793_000_000;
        assert_eq!(time(day, day).len(), 5);
        assert!(time(day - 86_400 * 3, day).contains(','));
        assert!(time(day - 86_400 * 400, day).len() > 8);
    }
}
