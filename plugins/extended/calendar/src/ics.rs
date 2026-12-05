use std::collections::BTreeMap;

use crate::time::{DAY, civil_from_days, day_of, days_from_civil, days_in_month, monday, weekday};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Confirmed,
    Tentative,
    Cancelled,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Confirmed => "CONFIRMED",
            Status::Tentative => "TENTATIVE",
            Status::Cancelled => "CANCELLED",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: i64,
    pub count: Option<usize>,
    pub until: Option<i64>,
    pub days: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub file: String,
    pub uid: String,
    pub summary: String,
    pub location: String,
    pub description: String,
    pub from: String,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub status: Status,
    pub rule: Option<Rule>,
    pub except: Vec<i64>,
    pub recurrence: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Occurrence {
    pub event: usize,
    pub start: i64,
    pub end: i64,
}

struct Line {
    name: String,
    value: String,
}

fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        match (raw.strip_prefix(' ').or_else(|| raw.strip_prefix('\t')), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => lines.push(raw.to_string()),
        }
    }
    lines
}

fn split_line(line: &str) -> Option<Line> {
    let mut quoted = false;
    let colon = line.char_indices().find(|&(_, c)| {
        if c == '"' {
            quoted = !quoted;
        }
        c == ':' && !quoted
    })?;
    let (head, value) = (&line[..colon.0], &line[colon.0 + 1..]);
    let name = head.split(';').next()?.trim().to_ascii_uppercase();
    Some(Line { name, value: value.to_string() })
}

pub fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(other) => out.push(other),
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

pub fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n")
}

fn number(text: &str) -> Option<i64> {
    text.parse().ok()
}

pub fn moment(value: &str, offset_minutes: i32) -> Option<(i64, bool)> {
    let value = value.trim();
    let (date, time) = match value.split_once('T') {
        Some((date, time)) => (date, Some(time)),
        None => (value, None),
    };
    if date.len() != 8 {
        return None;
    }
    let days = days_from_civil(number(&date[..4])?, number(&date[4..6])? as u32, number(&date[6..])? as u32);
    let Some(time) = time else { return Some((days * DAY, true)) };
    let utc = time.ends_with('Z');
    let time = time.trim_end_matches('Z');
    if time.len() < 4 {
        return None;
    }
    let seconds = number(&time[..2])? * 3600 + number(&time[2..4])? * 60 + time.get(4..6).and_then(number).unwrap_or(0);
    let at = days * DAY + seconds;
    Some((if utc { at + offset_minutes as i64 * 60 } else { at }, false))
}

fn duration(value: &str) -> Option<i64> {
    let (sign, rest) = match value.trim().strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, value.trim().trim_start_matches('+')),
    };
    let rest = rest.strip_prefix('P')?;
    let (mut total, mut digits, mut timed) = (0i64, String::new(), false);
    for c in rest.chars() {
        match c {
            '0'..='9' => digits.push(c),
            'T' => timed = true,
            _ => {
                let n: i64 = digits.parse().ok()?;
                digits.clear();
                total += n * match (c, timed) {
                    ('W', _) => 7 * DAY,
                    ('D', _) => DAY,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
            }
        }
    }
    Some(sign * total)
}

fn weekday_code(code: &str) -> Option<usize> {
    let code = code.trim_start_matches(|c: char| c.is_ascii_digit() || c == '+' || c == '-');
    ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|day| *day == code)
}

fn rule(value: &str, offset_minutes: i32) -> Option<Rule> {
    let parts: BTreeMap<String, String> = value.split(';').filter_map(|part| part.split_once('=')).map(|(k, v)| (k.to_ascii_uppercase(), v.to_string())).collect();
    let freq = match parts.get("FREQ")?.to_ascii_uppercase().as_str() {
        "DAILY" => Freq::Daily,
        "WEEKLY" => Freq::Weekly,
        "MONTHLY" => Freq::Monthly,
        "YEARLY" => Freq::Yearly,
        _ => return None,
    };
    let interval = parts.get("INTERVAL").and_then(|v| number(v)).filter(|n| *n > 0).unwrap_or(1);
    let count = parts.get("COUNT").and_then(|v| v.parse().ok());
    let until = parts.get("UNTIL").and_then(|v| moment(v, offset_minutes)).map(|(at, all_day)| if all_day { at + DAY - 1 } else { at });
    let mut days: Vec<usize> = parts.get("BYDAY").map(|v| v.split(',').filter_map(weekday_code).collect()).unwrap_or_default();
    days.sort();
    days.dedup();
    Some(Rule { freq, interval, count, until, days })
}

pub fn parse(file: &str, text: &str, offset_minutes: i32) -> Vec<Event> {
    let mut events = vec![];
    let mut current: Option<Vec<Line>> = None;
    let mut depth = 0;
    for line in unfold(text) {
        let Some(line) = split_line(&line) else { continue };
        match (line.name.as_str(), line.value.trim().to_ascii_uppercase().as_str()) {
            ("BEGIN", "VEVENT") if current.is_none() => current = Some(vec![]),
            ("BEGIN", _) if current.is_some() => depth += 1,
            ("END", "VEVENT") if depth == 0 => {
                if let Some(event) = current.take().and_then(|lines| build(file, lines, offset_minutes)) {
                    events.push(event);
                }
            }
            ("END", _) if current.is_some() => depth -= 1,
            _ if depth == 0 => {
                if let Some(lines) = &mut current {
                    lines.push(line);
                }
            }
            _ => {}
        }
    }
    events
}

fn build(file: &str, lines: Vec<Line>, offset_minutes: i32) -> Option<Event> {
    let get = |name: &str| lines.iter().find(|line| line.name == name);
    let text = |name: &str| get(name).map(|line| unescape(&line.value)).unwrap_or_default();
    let start_line = get("DTSTART")?;
    let (start, all_day) = moment(&start_line.value, offset_minutes)?;
    let end = match (get("DTEND").and_then(|line| moment(&line.value, offset_minutes)), get("DURATION").and_then(|line| duration(&line.value))) {
        (Some((end, _)), _) if end >= start => end,
        (_, Some(length)) if length >= 0 => start + length,
        _ if all_day => start + DAY,
        _ => start,
    };
    let status = match text("STATUS").trim().to_ascii_uppercase().as_str() {
        "TENTATIVE" => Status::Tentative,
        "CANCELLED" => Status::Cancelled,
        _ => Status::Confirmed,
    };
    let except = lines
        .iter()
        .filter(|line| line.name == "EXDATE")
        .flat_map(|line| line.value.split(',').filter_map(|value| moment(value, offset_minutes)).map(|(at, _)| at).collect::<Vec<_>>())
        .collect();
    let uid = Some(text("UID")).filter(|uid| !uid.trim().is_empty()).unwrap_or_else(|| format!("{file}#{start}"));
    let summary = Some(text("SUMMARY")).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "(untitled)".into());
    Some(Event {
        file: file.to_string(),
        uid,
        summary,
        location: text("LOCATION"),
        description: text("DESCRIPTION"),
        from: text("X-TAU-FROM"),
        start,
        end,
        all_day,
        status,
        rule: get("RRULE").and_then(|line| rule(&line.value, offset_minutes)),
        except,
        recurrence: get("RECURRENCE-ID").and_then(|line| moment(&line.value, offset_minutes)).map(|(at, _)| at),
    })
}

pub fn link_overrides(events: &mut [Event]) {
    let moved: Vec<(String, i64)> = events.iter().filter_map(|event| Some((event.uid.clone(), event.recurrence?))).collect();
    for event in events.iter_mut().filter(|event| event.recurrence.is_none() && event.rule.is_some()) {
        event.except.extend(moved.iter().filter(|(uid, _)| *uid == event.uid).map(|(_, at)| *at));
    }
}

fn add_months(at: i64, months: i64) -> Option<i64> {
    let (year, month, day) = civil_from_days(day_of(at));
    let total = year * 12 + month as i64 - 1 + months;
    let (year, month) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
    (day <= days_in_month(year, month)).then(|| days_from_civil(year, month, day) * DAY + at.rem_euclid(DAY))
}

pub fn starts(event: &Event, from: i64, to: i64) -> Vec<i64> {
    let length = event.end - event.start;
    let Some(rule) = &event.rule else {
        return if event.start < to && event.end.max(event.start + 1) > from { vec![event.start] } else { vec![] };
    };
    let mut out = vec![];
    let mut seen = 0usize;
    let within = |at: i64| rule.until.is_none_or(|until| at <= until);
    let mut take = |at: i64, out: &mut Vec<i64>| -> bool {
        if at >= to || !within(at) || rule.count.is_some_and(|count| seen >= count) {
            return false;
        }
        seen += 1;
        if at + length.max(1) > from && !event.except.contains(&at) {
            out.push(at);
        }
        true
    };
    let time = event.start.rem_euclid(DAY);
    for k in 0..100_000i64 {
        let step = k * rule.interval;
        let more = match rule.freq {
            Freq::Daily => take(event.start + step * DAY, &mut out),
            Freq::Weekly => {
                let days = if rule.days.is_empty() { vec![weekday(day_of(event.start))] } else { rule.days.clone() };
                let week = monday(day_of(event.start)) + step * 7;
                let mut more = true;
                for day in days {
                    let at = (week + day as i64) * DAY + time;
                    if at < event.start {
                        continue;
                    }
                    if !take(at, &mut out) {
                        more = false;
                        break;
                    }
                }
                more
            }
            Freq::Monthly | Freq::Yearly => {
                let months = if rule.freq == Freq::Monthly { step } else { step * 12 };
                match add_months(event.start, months) {
                    Some(at) => take(at, &mut out),
                    None => true,
                }
            }
        };
        if !more {
            break;
        }
    }
    out
}

pub fn set_status(text: &str, uid: &str, status: Status) -> Option<String> {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = text.split(newline).collect();
    let mut out: Vec<String> = vec![];
    let mut block: Option<Vec<&str>> = None;
    let mut changed = false;
    for line in lines {
        let upper = line.to_ascii_uppercase();
        if upper == "BEGIN:VEVENT" && block.is_none() {
            block = Some(vec![line]);
            continue;
        }
        let Some(lines) = &mut block else {
            out.push(line.to_string());
            continue;
        };
        if upper != "END:VEVENT" {
            lines.push(line);
            continue;
        }
        let ours = unfold(&lines.join("\n")).iter().filter_map(|line| split_line(line)).any(|line| line.name == "UID" && unescape(&line.value) == uid);
        let moved = lines.iter().any(|line| line.to_ascii_uppercase().starts_with("RECURRENCE-ID"));
        let lines = block.take().unwrap_or_default();
        if ours && !moved {
            out.extend(lines.into_iter().filter(|line| !line.to_ascii_uppercase().starts_with("STATUS")).map(str::to_string));
            out.push(format!("STATUS:{}", status.word()));
            changed = true;
        } else {
            out.extend(lines.into_iter().map(str::to_string));
        }
        out.push(line.to_string());
    }
    if let Some(lines) = block {
        out.extend(lines.into_iter().map(str::to_string));
    }
    changed.then(|| out.join(newline))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DENTIST: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:dentist@tau\r\nSUMMARY:Dentist\\, check-up\r\nDTSTART:20261207T100000\r\nDTEND:20261207T103000\r\nLOCATION:Folktandvården\r\nDESCRIPTION:Bring the\r\n  form\\nand ID\r\nSTATUS:TENTATIVE\r\nX-TAU-FROM:Mail: Booking confirmed\r\nBEGIN:VALARM\r\nTRIGGER:-PT1H\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn at(y: i64, m: u32, d: u32, h: i64, min: i64) -> i64 {
        days_from_civil(y, m, d) * DAY + h * 3600 + min * 60
    }

    #[test]
    fn an_event_is_read_whole() {
        let events = parse("dentist.ics", DENTIST, 60);
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!((event.summary.as_str(), event.location.as_str()), ("Dentist, check-up", "Folktandvården"));
        assert_eq!(event.description, "Bring the form\nand ID");
        assert_eq!((event.start, event.end), (at(2026, 12, 7, 10, 0), at(2026, 12, 7, 10, 30)));
        assert_eq!((event.status, event.from.as_str(), event.all_day), (Status::Tentative, "Mail: Booking confirmed", false));
    }

    #[test]
    fn utc_dates_and_durations() {
        let text = "BEGIN:VEVENT\nUID:a\nDTSTART:20261207T090000Z\nDURATION:PT1H30M\nEND:VEVENT\nBEGIN:VEVENT\nUID:b\nDTSTART;VALUE=DATE:20261224\nEND:VEVENT";
        let events = parse("x.ics", text, 60);
        assert_eq!((events[0].start, events[0].end), (at(2026, 12, 7, 10, 0), at(2026, 12, 7, 11, 30)));
        assert!(events[1].all_day);
        assert_eq!(events[1].end - events[1].start, DAY);
    }

    #[test]
    fn weekly_rules_repeat_on_their_days_till_they_end() {
        let text = "BEGIN:VEVENT\nUID:l\nDTSTART:20261201T081500\nDTEND:20261201T100000\nRRULE:FREQ=WEEKLY;BYDAY=TU,TH;UNTIL=20261217\nEXDATE:20261210T081500\nEND:VEVENT";
        let event = &parse("l.ics", text, 0)[0];
        let all = starts(event, at(2026, 11, 1, 0, 0), at(2027, 1, 1, 0, 0));
        let days: Vec<u32> = all.iter().map(|at| civil_from_days(day_of(*at)).2).collect();
        assert_eq!(days, [1, 3, 8, 15, 17]);
        assert_eq!(starts(event, at(2026, 12, 8, 9, 0), at(2026, 12, 9, 0, 0)), [at(2026, 12, 8, 8, 15)], "one under way is in its window");
    }

    #[test]
    fn counted_monthly_and_daily_rules() {
        let monthly = "BEGIN:VEVENT\nUID:m\nDTSTART:20260131T120000\nRRULE:FREQ=MONTHLY;COUNT=3\nEND:VEVENT";
        let event = &parse("m.ics", monthly, 0)[0];
        let months: Vec<u32> = starts(event, 0, at(2028, 1, 1, 0, 0)).iter().map(|at| civil_from_days(day_of(*at)).1).collect();
        assert_eq!(months, [1, 3, 5], "months without a 31st are skipped, and still counted as none");
        let daily = "BEGIN:VEVENT\nUID:d\nDTSTART:20261201T070000\nRRULE:FREQ=DAILY;INTERVAL=2;COUNT=3\nEND:VEVENT";
        assert_eq!(starts(&parse("d.ics", daily, 0)[0], 0, at(2027, 1, 1, 0, 0)).len(), 3);
    }

    #[test]
    fn status_is_set_in_place() {
        let accepted = set_status(DENTIST, "dentist@tau", Status::Confirmed).unwrap();
        assert!(accepted.contains("STATUS:CONFIRMED\r\nEND:VEVENT"));
        assert!(!accepted.contains("TENTATIVE"));
        assert!(accepted.contains("BEGIN:VALARM"));
        assert_eq!(parse("d.ics", &accepted, 0)[0].status, Status::Confirmed);
        assert!(set_status(DENTIST, "other", Status::Confirmed).is_none());
    }
}
