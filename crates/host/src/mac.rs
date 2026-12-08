use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(110);
const INBOXES: &str = "INBOX\nInbox\nIndbakke\nIndbakken";
const SENT: &str = "Sent\nSent Messages\nSent Mail\nSent Items\nSendt post\nSendte elementer\nSendte beskeder";

const LIST: &str = r#"on iso(d)
	return (d as «class isot» as string)
end iso

on run argv
	set cutoff to (current date) - ((item 1 of argv) as integer) * days
	set wanted to paragraphs of (item 2 of argv)
	set outgoing to (item 3 of argv) is "sent"
	set out to ""
	tell application "Mail"
		repeat with a in accounts
			set aname to name of a
			repeat with mb in mailboxes of a
				set mname to name of mb
				if wanted contains mname then
					if outgoing then
						set ms to (messages of mb whose date sent > cutoff)
					else
						set ms to (messages of mb whose date received > cutoff)
					end if
					repeat with m in ms
						if outgoing then
							set who to ""
							repeat with r in to recipients of m
								set who to who & (address of r) & " "
							end repeat
							set d to date sent of m
						else
							set who to sender of m
							set d to date received of m
						end if
						set out to out & my iso(d) & tab & aname & tab & mname & tab & (id of m) & tab & who & tab & (subject of m) & linefeed
					end repeat
				end if
			end repeat
		end repeat
	end tell
	return out
end run
"#;

const READ: &str = r#"on iso(d)
	return (d as «class isot» as string)
end iso

on run argv
	tell application "Mail"
		set m to first message of mailbox (item 2 of argv) of account (item 1 of argv) whose id is ((item 3 of argv) as integer)
		if (item 4 of argv) is "source" then return source of m
		set who to ""
		repeat with r in to recipients of m
			set who to who & (address of r) & " "
		end repeat
		set c to content of m
		if c is missing value then set c to ""
		return "From: " & (sender of m) & linefeed & "To: " & who & linefeed & "Date: " & my iso(date received of m) & linefeed & "Subject: " & (subject of m) & linefeed & linefeed & c
	end tell
end run
"#;

const EVENTS: &str = r#"on iso(d)
	return (d as «class isot» as string)
end iso

on run argv
	set d0 to current date
	set time of d0 to 0
	set d1 to d0 + ((item 1 of argv) as integer) * days
	set out to ""
	tell application "Calendar"
		repeat with c in calendars
			set cname to name of c
			repeat with e in (every event of c whose start date < d1 and end date > d0)
				set loc to location of e
				if loc is missing value then set loc to ""
				set t to summary of e
				if t is missing value then set t to ""
				set out to out & my iso(start date of e) & tab & my iso(end date of e) & tab & (allday event of e) & tab & t & tab & loc & tab & cname & linefeed
			end repeat
		end repeat
	end tell
	return out
end run
"#;

pub fn names() -> [&'static str; 2] {
    ["mail", "calendar"]
}

pub fn schema() -> Vec<Value> {
    vec![
        json!({
            "name": "mail",
            "description": "Read the user's mail in Apple Mail; it can't send or change anything. `list`: the messages of the last `days` in every account's inbox, or with `sent: true` its sent mailbox, a line each: date (local time), account, mailbox, id, sender (or recipients), subject. `read`: one message, by the account, mailbox and id its line gave; an invitation with no text is given as its calendar part.",
            "input_schema": { "type": "object", "properties": {
                "action": { "type": "string", "enum": ["list", "read"] },
                "days": { "type": "integer", "description": "For list: how many days back, 1 to 30 (3 if not given)" },
                "sent": { "type": "boolean", "description": "For list: the sent mailboxes instead of the inboxes" },
                "account": { "type": "string", "description": "For read" },
                "mailbox": { "type": "string", "description": "For read" },
                "id": { "type": "integer", "description": "For read" }
            }, "required": ["action"] }
        }),
        json!({
            "name": "calendar",
            "description": "The user's events in Calendar from the start of today, for `days` days; it can't change anything. A line each: start, end (local time), all day, title, location, calendar. Repeating events may be missing.",
            "input_schema": { "type": "object", "properties": {
                "days": { "type": "integer", "description": "1 to 31 (7 if not given)" }
            } }
        }),
    ]
}

pub fn describe(name: &str, input: &Value) -> Option<String> {
    let days = |default: u64| input["days"].as_u64().unwrap_or(default);
    match name {
        "mail" if input["action"] == "read" => Some(format!("read {} {} {}", input["account"].as_str().unwrap_or_default(), input["mailbox"].as_str().unwrap_or_default(), input["id"])),
        "mail" if input["sent"] == true => Some(format!("sent, {} days", days(3))),
        "mail" => Some(format!("inbox, {} days", days(3))),
        "calendar" => Some(format!("{} days", days(7))),
        _ => None,
    }
}

pub fn run(name: &str, input: &Value, cancel: &AtomicBool) -> Option<Result<String, String>> {
    let ran = match name {
        "mail" => mail(input, cancel),
        "calendar" => {
            let days = input["days"].as_u64().unwrap_or(7).clamp(1, 31).to_string();
            script(EVENTS, &[&days], cancel).map(|out| said(out, "no events"))
        }
        _ => return None,
    };
    Some(ran)
}

fn mail(input: &Value, cancel: &AtomicBool) -> Result<String, String> {
    match input["action"].as_str() {
        Some("list") => {
            let days = input["days"].as_u64().unwrap_or(3).clamp(1, 30).to_string();
            let (boxes, which) = if input["sent"] == true { (SENT, "sent") } else { (INBOXES, "inbox") };
            let out = script(LIST, &[&days, boxes, which], cancel)?;
            let mut lines: Vec<&str> = out.lines().filter(|line| !line.trim().is_empty()).collect();
            lines.sort_by(|a, b| b.cmp(a));
            Ok(said(lines.join("\n"), "no messages"))
        }
        Some("read") => {
            let text = |key: &str| input[key].as_str().filter(|s| !s.is_empty()).ok_or(format!("give the `{key}` its line in `list` gave"));
            let (account, mailbox) = (text("account")?, text("mailbox")?);
            let id = input["id"].as_u64().or_else(|| input["id"].as_str().and_then(|id| id.parse().ok())).ok_or("give the `id` its line in `list` gave")?.to_string();
            let out = script(READ, &[account, mailbox, &id, "text"], cancel)?;
            let (head, body) = out.split_once("\n\n").unwrap_or((&out, ""));
            if !body.trim().is_empty() {
                return Ok(crate::tools::head(&out));
            }
            let source = script(READ, &[account, mailbox, &id, "source"], cancel)?;
            let parts = calendar_parts(&source);
            let shown = if parts.is_empty() { "(no text, and no calendar part)".to_string() } else { parts.join("\n\n") };
            Ok(crate::tools::head(&format!("{head}\n\n{shown}")))
        }
        _ => Err("`action` is `list` or `read`".into()),
    }
}

fn said(out: String, none: &str) -> String {
    if out.trim().is_empty() { format!("({none})") } else { crate::tools::head(out.trim_end()) }
}

fn calendar_parts(source: &str) -> Vec<String> {
    let source = source.replace("\r\n", "\n");
    let lower = source.to_lowercase();
    let mut parts = vec![];
    let mut from = 0;
    while let Some(at) = lower[from..].find("content-type: text/calendar").map(|at| at + from) {
        let Some(start) = lower[at..].find("\n\n").map(|end| at + end + 2) else { break };
        let headers = &lower[at..start];
        let end = source[start..].find("\n--").map_or(source.len(), |end| start + end);
        let body = &source[start..end];
        let text = if headers.contains("base64") {
            let packed: String = body.chars().filter(|c| !c.is_whitespace()).collect();
            base64::engine::general_purpose::STANDARD.decode(packed).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_else(|_| body.to_string())
        } else {
            body.to_string()
        };
        parts.push(text.trim().to_string());
        from = end;
    }
    parts
}

fn script(text: &str, args: &[&str], cancel: &AtomicBool) -> Result<String, String> {
    if !cfg!(target_os = "macos") {
        return Err("Mail and Calendar are read only on macOS".into());
    }
    let mut child = Command::new("/usr/bin/osascript")
        .arg("-")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("couldn't run osascript: {e}"))?;
    child.stdin.take().expect("piped").write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let pid = child.id() as i32;
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(child.wait_with_output()).ok());
    let start = Instant::now();
    let output = loop {
        match finished.recv_timeout(Duration::from_millis(50)) {
            Ok(output) => break output.map_err(|e| e.to_string())?,
            Err(_) if cancel.load(Ordering::SeqCst) || start.elapsed() > TIMEOUT => {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
                return Err(if cancel.load(Ordering::SeqCst) { "stopped".into() } else { format!("timed out after {}s", TIMEOUT.as_secs()) });
            }
            Err(_) => {}
        }
    };
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}
