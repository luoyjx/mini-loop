//! Points in time as text. All take seconds since 1970, and all texts are in UTC.

const MONTHS: [(&str, u64); 12] = [
    ("Jan", 31),
    ("Feb", 28),
    ("Mar", 31),
    ("Apr", 30),
    ("May", 31),
    ("Jun", 30),
    ("Jul", 31),
    ("Aug", 31),
    ("Sep", 30),
    ("Oct", 31),
    ("Nov", 30),
    ("Dec", 31),
];

/// The days of the week from that on which 1970 began.
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

/// `Sat, 26 Dec 2026 10:07:14 GMT`, the only way in which HTTP writes a date.
pub(crate) fn header(time: f64) -> String {
    let days = time as u64 / 86_400;
    let (year, month, day) = date(days);
    let weekday = WEEKDAYS[(days % 7) as usize];
    let month = MONTHS[month].0;
    format!("{weekday}, {day:02} {month} {year} {} GMT", clock(time))
}

/// `2026-12-26 10:07:14 UTC`
pub(crate) fn plain(time: f64) -> String {
    let (year, month, day) = date(time as u64 / 86_400);
    format!("{year}-{:02}-{day:02} {} UTC", month + 1, clock(time))
}

/// `2026-12-26 10:07:14.800923+00:00`
pub(crate) fn precise(time: f64) -> String {
    let (year, month, day) = date(time as u64 / 86_400);
    let (month, microseconds) = (month + 1, (time.fract() * 1e6) as u64);
    let clock = clock(time);
    format!("{year}-{month:02}-{day:02} {clock}.{microseconds:06}+00:00")
}

fn clock(time: f64) -> String {
    let seconds = time as u64 % 86_400;
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    format!("{hour:02}:{minute:02}:{second:02}")
}

/// The year, the month counted from 0, and the day of the month.
fn date(mut days: u64) -> (u64, usize, u64) {
    let mut year = 1970;
    loop {
        let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        for (month, (_, length)) in MONTHS.iter().enumerate() {
            let length = length + u64::from(is_leap && month == 1);
            if days < length {
                return (year, month, days + 1);
            }
            days -= length;
        }
        year += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_follow_the_calendar() {
        // The last and the first second around every kind of leap day.
        for (time, text) in [
            (0.0, "Thu, 01 Jan 1970 00:00:00 GMT"),
            (784_111_777.0, "Sun, 06 Nov 1994 08:49:37 GMT"),
            (951_782_399.0, "Mon, 28 Feb 2000 23:59:59 GMT"),
            (951_782_400.0, "Tue, 29 Feb 2000 00:00:00 GMT"),
            (1_709_251_199.0, "Thu, 29 Feb 2024 23:59:59 GMT"),
            (1_709_251_200.0, "Fri, 01 Mar 2024 00:00:00 GMT"),
            (1_798_761_599.0, "Thu, 31 Dec 2026 23:59:59 GMT"),
            (4_107_542_400.0, "Mon, 01 Mar 2100 00:00:00 GMT"),
        ] {
            assert_eq!(header(time), text);
        }
        let time = 1_798_279_634.5;
        assert_eq!(plain(time), "2026-12-26 10:07:14 UTC");
        assert_eq!(precise(time), "2026-12-26 10:07:14.500000+00:00");
        // The day of the month and each other part has two digits.
        assert_eq!(plain(1_767_585_845.0), "2026-01-05 04:04:05 UTC");
    }
}
