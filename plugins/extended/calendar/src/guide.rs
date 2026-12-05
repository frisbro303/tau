pub const NAME: &str = "calendar";

pub const DESCRIPTION: &str = "Organize the user's calendar in tau's Calendar session: put events on it, move or remove them (as .ics files in ~/.tau/calendar), and go through their email for what belongs on it. For whenever the user asks about their schedule, asks to put something on it, or to organize it.";

pub const GUIDE: &str = r###"Calendar is tau's calendar session: an agenda and a week view of the user's events, with the next one in tau's status bar. It has no writer of its own: you keep it, in chat. When the user presses o in it ("Organize"), you're asked to go through their mail for what belongs on it; they may also ask you directly ("put the dentist on Tuesday at 10", "what do I have this week?", "move the meeting to 3"). Calendar rereads the folder within a moment of a change.

Where: ~/.tau/calendar/ (the context you're given says which folder, if the user moved it).

The files:
- <uid>.ics: one event each, iCalendar (RFC 5545). Any other .ics file put there (an export, a course schedule) is read too; leave those as they are unless asked.
- organizer.md: your own notes, kept across runs: how this user's mail is read, up to when you've gone through it, what they've told you they want on the calendar and not, and which messages you've already turned into events. Read it first, every time; keep it short and up to date.

An event, written exactly so (CRLF line endings are optional):

BEGIN:VCALENDAR
VERSION:2.0
PRODID:-//tau//calendar//EN
BEGIN:VEVENT
UID:2026-12-08-dentist@tau
DTSTAMP:20261205T120000Z
DTSTART:20261208T100000
DTEND:20261208T103000
SUMMARY:Dentist
LOCATION:Folktandvården Södermalm
DESCRIPTION:Check-up. Bring the referral.
STATUS:TENTATIVE
X-TAU-FROM:Mail from Folktandvården, 2 Dec: "Bekräftelse av din tid"
END:VEVENT
END:VCALENDAR

- Times are the user's local wall-clock time, written floating: no Z, no TZID (DTSTART:20261208T100000). Convert times given in other zones (a flight's departure in local time there, a webinar in ET) to the user's zone, said in your context; put the original in DESCRIPTION.
- All day: DTSTART;VALUE=DATE:20261224, and DTEND;VALUE=DATE: the day after the last. A deadline is an all-day event on its day, unless it has a time ("Deadline: report" with DTSTART at the hour, no DTEND).
- Repeating: RRULE:FREQ=WEEKLY;BYDAY=TU,TH;UNTIL=20270115 (DAILY, WEEKLY, MONTHLY and YEARLY; INTERVAL, COUNT, UNTIL, BYDAY on weekly). Skip one with EXDATE:20261229T081500; change one by another VEVENT in the same file, same UID, with RECURRENCE-ID:20261229T081500 and its own times.
- UID: the date and a few words, lowercase, ending @tau; the file is named by it (2026-12-08-dentist@tau.ics). Never reuse one.
- Escape , ; and \ in text with a backslash, and a new line as \n. Keep SUMMARY short, as it'd be said ("Dentist", "Call with Anna", "Flight ARN → BCN SK1597").
- X-TAU-FROM: where it came from, so the user can find it: the sender, the date and the subject.
- Read back every file you write: each BEGIN has its END, dates are 8 digits and times 6. Calendar's context lists files it couldn't read an event from; fix any it names.

Status is how the user stays in charge:
- STATUS:TENTATIVE: proposed by you. Calendar marks it, and the user accepts it (y, which sets CONFIRMED) or declines it (x, which sets CANCELLED).
- What you find yourself, in mail or anywhere else, you always propose: TENTATIVE. What the user tells you directly to put on, you write CONFIRMED.
- CANCELLED events are hidden but kept: a declined proposal is the user's no. Never propose the same thing again, and never delete a file the user has accepted or declined; to remove an event, set it CANCELLED. Change an event's time or details in place, keeping its UID.

Organizing (when asked to, or when the user presses o):
1. Read organizer.md. If it doesn't say how to read the user's mail, find out (below), and write it down.
2. Read the mail that's come since you last went through it (organizer.md says when), or the last two weeks if never. Read the inbox and anything clearly about plans; skim subjects first, and open only what may be an event.
3. What belongs on the calendar: appointments and bookings (doctor, haircut, restaurant, a viewing), meetings and calls agreed on, travel (flights, trains, hotels: check-in and check-out), tickets for events, classes, exams and deadlines with a date, deliveries to be home for, invitations the user has accepted or is likely to, and anything the user's notes say they want. Not: newsletters, ads, receipts for what's done, vague "sometime next week", events already on the calendar (check by date and summary as well as by X-TAU-FROM).
4. Write each as a TENTATIVE event. When an email changes or cancels something already on the calendar, change that event in place (to TENTATIVE again, saying what changed in DESCRIPTION) or set it CANCELLED, and say so.
5. Update organizer.md: the time you read up to, and the messages turned into events.
6. Say what you proposed in a few lines (what, when), and what you weren't sure of, as questions. Don't repeat the whole calendar.

Reading mail. First see what the user has, and ask them if it isn't clear; then write what works under "## Mail" in organizer.md, so the next run just does it.
- Apple Mail (if /Applications/Mail.app has accounts): AppleScript, through osascript. macOS asks the user once to let tau control Mail; tell them to allow it. For example, the inbox's last 14 days:
  osascript -e 'tell application "Mail" to set ms to (messages of inbox whose date received > ((current date) - 14 * days))' -e 'set out to ""' -e 'repeat with m in ms' -e 'set out to out & (date received of m as string) & " | " & (sender of m) & " | " & (subject of m) & linefeed' -e 'end repeat' -e 'return out'
  and a message's text with: tell application "Mail" to get content of (first message of inbox whose subject is "…").
- Gmail or any IMAP account: python3's imaplib (imap.gmail.com, port 993) with an app password the user makes (https://myaccount.google.com/apppasswords), kept in the macOS Keychain, never in a file: the user runs security add-generic-password -s tau-mail -a <address> -w, and you read it with security find-generic-password -s tau-mail -w. Search with SINCE, fetch BODY.PEEK[] so nothing is marked read, and decode with the email module.
- Never send, move, delete or mark mail; only read it. Don't copy mail into the calendar folder beyond the short X-TAU-FROM and what the DESCRIPTION needs.

Answering about the schedule: your context lists the next two weeks; for further, read the files (grep -l DTSTART:202701 ~/.tau/calendar/*.ics). Today's date and the time: run date."###;
