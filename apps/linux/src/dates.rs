//! Dates in the app's language, which can differ from the desktop's locale.
//! Days are local calendar days, counted from the Unix epoch.

use crate::i18n::{spanish, tr};

const MONTHS_EN: [(&str, &str); 12] = [
    ("Jan", "January"),
    ("Feb", "February"),
    ("Mar", "March"),
    ("Apr", "April"),
    ("May", "May"),
    ("Jun", "June"),
    ("Jul", "July"),
    ("Aug", "August"),
    ("Sep", "September"),
    ("Oct", "October"),
    ("Nov", "November"),
    ("Dec", "December"),
];
const MONTHS_ES: [(&str, &str); 12] = [
    ("ene", "enero"),
    ("feb", "febrero"),
    ("mar", "marzo"),
    ("abr", "abril"),
    ("may", "mayo"),
    ("jun", "junio"),
    ("jul", "julio"),
    ("ago", "agosto"),
    ("sep", "septiembre"),
    ("oct", "octubre"),
    ("nov", "noviembre"),
    ("dic", "diciembre"),
];
const WEEKDAYS_EN: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const WEEKDAYS_ES: [&str; 7] = [
    "Domingo",
    "Lunes",
    "Martes",
    "Miércoles",
    "Jueves",
    "Viernes",
    "Sábado",
];

pub fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| crate::app::local_day(d.as_secs() as i64))
        .unwrap_or(0)
}

/// Howard Hinnant's civil_from_days: days since epoch -> (y, m, d).
pub fn civil(day: i64) -> (i32, u32, u32) {
    let z = day + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

fn names(day: i64) -> (&'static str, &'static str) {
    let table = if spanish() { MONTHS_ES } else { MONTHS_EN };
    table[(civil(day).1 - 1) as usize]
}

pub fn month(day: i64) -> &'static str {
    names(day).0
}

/// 0 is Sunday.
pub fn weekday_index(day: i64) -> i64 {
    (day + 4).rem_euclid(7)
}

fn weekday(day: i64) -> &'static str {
    let table = if spanish() { WEEKDAYS_ES } else { WEEKDAYS_EN };
    table[weekday_index(day) as usize]
}

fn short(day: i64) -> String {
    let date = civil(day).2;
    if spanish() {
        format!("{date} {}", month(day))
    } else {
        format!("{} {date}", month(day))
    }
}

fn relative(day: i64, today: i64) -> Option<&'static str> {
    match today - day {
        0 => Some(tr("home.today")),
        1 => Some(tr("home.yesterday")),
        _ => None,
    }
}

/// The name of a day in the history, and what goes below it.
pub fn heading(day: i64, today: i64) -> (String, String) {
    if let Some(name) = relative(day, today) {
        return (name.to_string(), String::new());
    }
    if (2..7).contains(&(today - day)) {
        return (weekday(day).to_string(), short(day));
    }
    let year = civil(day).0;
    if year == civil(today).0 {
        (short(day), weekday(day).to_string())
    } else {
        (short(day), format!("{}, {year}", weekday(day)))
    }
}

/// "Tuesday, November 3", with the year when it is another one.
pub fn long(day: i64, today: i64) -> String {
    if let Some(name) = relative(day, today) {
        return name.to_string();
    }
    let (year, _, date) = civil(day);
    let month = names(day).1;
    let this_year = year == civil(today).0;
    match (spanish(), this_year) {
        (true, true) => format!("{}, {date} de {month}", weekday(day)),
        (true, false) => format!("{}, {date} de {month} de {year}", weekday(day)),
        (false, true) => format!("{}, {month} {date}", weekday(day)),
        (false, false) => format!("{}, {month} {date}, {year}", weekday(day)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_have_short_and_long_names() {
        // December 24, 2026, a Thursday.
        let today = 20_811;
        assert_eq!(civil(today), (2026, 12, 24));
        assert_eq!(heading(today, today).0, "Today");
        assert_eq!(heading(today - 1, today).0, "Yesterday");
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(heading(today - 2, today), pair("Tuesday", "Dec 22"));
        assert_eq!(heading(today - 7, today), pair("Dec 17", "Thursday"));
        assert_eq!(
            heading(today - 365, today),
            pair("Dec 24", "Wednesday, 2025")
        );
        assert_eq!(long(today - 51, today), "Tuesday, November 3");
        assert_eq!(long(today - 365, today), "Wednesday, December 24, 2025");
    }
}
