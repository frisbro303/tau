# calendar

A session plugin (`wit/session.wit`), opened from ⌘P or ⌘E: the user's calendar, kept by an
agent. The plugin shows it and lets the user decide; the organizer (a chat it owns, following the
`calendar` skill) writes it, going through the user's mail for what belongs on it.

## Principles

- Plain files, standard ones: one `.ics` per event, readable by any calendar app, and by a
  later EventKit sync that mirrors Calendar.app's calendars into the same folder.
- The user stays in charge: what the agent finds itself is proposed (`STATUS:TENTATIVE`), and
  only becomes the user's when accepted (`y`). Declined is `CANCELLED`, kept, so it isn't
  proposed again. Nothing is deleted.
- The plugin has no network and no mail: the organizer reads mail with its tools (AppleScript for
  Mail.app, or IMAP with an app password in the Keychain) and records how in `organizer.md`.

## Format

```
~/.tau/calendar/            (or a folder picked, remembered)
  <uid>.ics       VEVENT: UID, SUMMARY, DTSTART/DTEND or DURATION, LOCATION, DESCRIPTION,
                  STATUS, RRULE, EXDATE, RECURRENCE-ID, X-TAU-FROM (where the agent found it)
  organizer.md    the agent's notes: how mail is read, read up to when, the user's preferences
```

Times are floating local time. UTC times (`Z`) are moved by the current offset; `TZID` is read as
local. Rules: DAILY, WEEKLY (BYDAY), MONTHLY, YEARLY with INTERVAL, COUNT, UNTIL.

## Surfaces

- Agenda (two weeks from today) and week view (`w`); `h`/`l` a week back and on, `t` today,
  `j`/`k` pick, ↵ details.
- Proposals marked; `n` the next, `y` accept, `x` decline, `Y` accept all. `x` on an accepted
  event asks twice.
- `o` Organize: the organizer chat, shown beside, asked to go through the mail. `?` opens it to ask.
  It's told the next two weeks and what's picked (`Context`).
- Status bar: what's on now or next; the notice is an event within 15 minutes, else proposals.

## Later

- EventKit sync: a small Swift helper mirroring Calendar.app's calendars into the folder, and
  accepted events back.
- Organize on its own, once a day (the first open after 6 in the morning, say).
- Reminders before events (a notice is all tau has; a system notification would need tau).
- Time zones properly (`TZID` with a zone table).
