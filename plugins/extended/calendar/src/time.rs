pub const DAY: i64 = 86_400;

pub const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
pub const MONTH_NAMES: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let month = month as i64;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, month, day)
}

pub fn days_in_month(year: i64, month: u32) -> u32 {
    let next = if month == 12 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, month + 1, 1) };
    (next - days_from_civil(year, month, 1)) as u32
}

pub fn weekday(days: i64) -> usize {
    (days + 3).rem_euclid(7) as usize
}

pub fn monday(days: i64) -> i64 {
    days - weekday(days) as i64
}

pub fn day_of(at: i64) -> i64 {
    at.div_euclid(DAY)
}

pub fn clock(at: i64) -> String {
    let seconds = at.rem_euclid(DAY);
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

pub fn date(days: i64) -> String {
    let (_, month, day) = civil_from_days(days);
    format!("{} {day} {}", WEEKDAYS[weekday(days)], MONTHS[month as usize - 1])
}

pub fn iso(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn iso_time(at: i64) -> String {
    format!("{} {}", iso(day_of(at)), clock(at))
}

pub fn month_title(days: i64) -> String {
    let (year, month, _) = civil_from_days(days);
    format!("{} {year}", MONTH_NAMES[month as usize - 1])
}

pub fn relative(days: i64, today: i64) -> String {
    match days - today {
        0 => format!("Today · {}", date(days)),
        1 => format!("Tomorrow · {}", date(days)),
        -1 => format!("Yesterday · {}", date(days)),
        _ => date(days),
    }
}

pub fn span(minutes: i64) -> String {
    match minutes {
        ..1 => "now".into(),
        1..60 => format!("{minutes} min"),
        60..1440 if minutes % 60 == 0 => format!("{} h", minutes / 60),
        60..1440 => format!("{} h {} min", minutes / 60, minutes % 60),
        _ => format!("{} days", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip_and_weekdays_are_right() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        let today = days_from_civil(2026, 12, 5);
        assert_eq!(civil_from_days(today), (2026, 12, 5));
        assert_eq!(WEEKDAYS[weekday(today)], "Sat");
        assert_eq!(date(monday(today)), "Mon 30 Nov");
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(clock(today * DAY + 9 * 3600 + 5 * 60), "09:05");
        assert_eq!(civil_from_days(days_from_civil(2000, 2, 29)), (2000, 2, 29));
    }
}
