//! Five-field cron. All calendar fields and occurrence marks are UTC.
use ml_protocol::text::{quoted, words};

#[derive(Clone, Copy)]
pub(super) struct Schedule {
    fields: [u64; 5],
    both_days: bool,
}

const FIELDS: [(&str, u8, u8); 5] = [
    ("minute", 0, 59),
    ("hour", 0, 23),
    ("day-of-month", 1, 31),
    ("month", 1, 12),
    ("day-of-week", 0, 6),
];

// Integers in the Python parser also accept a leading plus, underscores
// between digits and non-ASCII decimal digits. A huge step selects only
// the first value in the field. Saturation suffices for all field bounds.
fn number(text: &str) -> Result<i32, String> {
    let error = || format!("invalid literal for int() with base 10: {}", quoted(text));
    let mut value = 0i32;
    let mut digit = false;
    for c in text.strip_prefix(['+', '-']).unwrap_or(text).chars() {
        if c == '_' && digit {
            digit = false;
            continue;
        }
        let decimal = match c {
            '0'..='9' => c as i32 - '0' as i32,
            '٠'..='٩' => c as i32 - '٠' as i32,
            '۰'..='۹' => c as i32 - '۰' as i32,
            '०'..='९' => c as i32 - '०' as i32,
            '０'..='９' => c as i32 - '０' as i32,
            _ => return Err(error()),
        };
        value = value.saturating_mul(10).saturating_add(decimal);
        digit = true;
    }
    if !digit {
        return Err(error());
    }
    Ok(if text.starts_with('-') { -value } else { value })
}

fn field(input: &str, lower: u8, upper: u8) -> Result<u64, String> {
    let mut bits = 0;
    for item in input.split(',') {
        if item.is_empty() {
            return Err("empty list item".into());
        }
        let (base, step) = item.split_once('/').map_or(Ok((item, 1)), |(base, n)| {
            number(n).map(|value| (base, value))
        })?;
        if step <= 0 {
            return Err("step must be greater than zero".into());
        }
        let (start, end) = if base == "*" {
            (i32::from(lower), i32::from(upper))
        } else if let Some((a, b)) = base.split_once('-') {
            (number(a)?, number(b)?)
        } else {
            if item.contains('/') {
                return Err("step requires '*' or a range".into());
            }
            let n = number(base)?;
            (n, n)
        };
        let valid = i32::from(lower)..=i32::from(upper);
        if !valid.contains(&start) || !valid.contains(&end) {
            return Err(format!("value must be in {lower}-{upper}"));
        }
        if start > end {
            return Err("range start must not exceed range end".into());
        }
        for value in (start..=end).step_by(step as usize) {
            bits |= 1u64 << value;
        }
    }
    Ok(bits)
}

impl Schedule {
    pub(super) fn parse(expression: &str) -> Result<Self, String> {
        let mut items = words(expression);
        let mut fields = [0; 5];
        let mut both_days = true;
        let count_error = "cron must have 5 fields: minute hour day-of-month month day-of-week";
        if words(expression).count() != 5 {
            return Err(count_error.into());
        }
        for (index, (name, lower, upper)) in FIELDS.into_iter().enumerate() {
            let input = items.next().ok_or(count_error)?;
            fields[index] = field(input, lower, upper).map_err(|e| format!("{name}: {e}"))?;
            if matches!(index, 2 | 4) && input == "*" {
                both_days = false;
            }
        }
        Ok(Self { fields, both_days })
    }

    pub(super) fn matches(self, time: &Minute) -> bool {
        let has = |i: usize| self.fields[i] & (1u64 << time.values[i]) != 0;
        has(0)
            && has(1)
            && has(3)
            && if self.both_days {
                has(2) || has(4)
            } else {
                has(2) && has(4)
            }
    }
}

pub(super) struct Minute {
    pub mark: String,
    values: [u8; 5],
}

impl Minute {
    pub(super) fn at(seconds: u64) -> Option<Self> {
        // A 400-year cycle has 146097 days. Skip whole cycles before
        // subtracting the remaining leap years and month lengths.
        let days = seconds / 86_400;
        let mut year = 1970 + (days / 146_097) * 400;
        if year > 9999 {
            return None;
        }
        let mut remaining = days % 146_097;
        let leap =
            |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
        loop {
            let count = if leap(year) { 366 } else { 365 };
            if remaining < count {
                break;
            }
            remaining -= count;
            year += 1;
        }
        if year > 9999 {
            return None;
        }
        let feb = if leap(year) { 29 } else { 28 };
        let mut month = 1;
        for count in [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
            if remaining < count {
                break;
            }
            remaining -= count;
            month += 1;
        }
        let (day, hour, minute) = (remaining + 1, (seconds / 3600) % 24, (seconds / 60) % 60);
        let mark = format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}");
        let values = [
            minute as u8,
            hour as u8,
            day as u8,
            month,
            ((days + 4) % 7) as u8,
        ];
        Some(Self { mark, values })
    }
}

#[test]
fn recorded_cron_fields_and_calendar_matches() {
    use ml_contracts::{Expect, fixture};
    let contract = fixture("cron");
    let ticks = [
        1791203400, 1794528000, 1793923200, 1791072000, 1791166200, 1791191700,
    ];
    let minutes = ticks.map(|seconds| Minute::at(seconds).unwrap());
    for (time, date) in minutes.iter().zip(contract.list("dates")) {
        assert_eq!(time.mark, date.as_str().unwrap()[..16].replace('T', " "));
    }
    for row in contract.list("parser") {
        let expr = row.text("expression");
        let parsed = Schedule::parse(expr);
        assert_eq!(
            parsed.as_ref().err().map(String::as_str),
            row.at("error").as_str(),
            "{expr}"
        );
        if let Ok(schedule) = parsed {
            let actual: ml_protocol::Json = minutes
                .iter()
                .map(|t| ml_protocol::Json::Bool(schedule.matches(t)))
                .collect();
            assert_eq!(&actual, row.at("matches"), "{expr}");
        }
    }
    assert_eq!(contract.list("parser").len(), 27);
    assert_eq!(Minute::at(951_782_400).unwrap().mark, "2000-02-29 00:00");
}
