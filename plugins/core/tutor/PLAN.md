# tutor

A plugin tau ships, opened with ⌘L or from ⌘⇧P: courses that introduce one concept at a
time, as slides with recall cards between them, reviewed with FSRS. It replaces Sheaf, simpler.

## Principles

- A course is fixed once written: plain files, editable by hand.
- One concept at a time: its slide, then its cards, then the next.
- Studying is as tactile as working on paper: a sheet with the question at the top and room to
  write under it, the answer key beside it, face down. Few keys, everything also a click.
- Practice is mostly exercises: deriving and explaining, written out and marked by an AI
  grader, in red pen. Deriving and explaining is retrieval too, the effortful kind, and it
  builds the ability to use an idea, which recalling its words doesn't.
- Recall cards are scaffolding: the definitions, notation and key equations that derivations
  rest on, kept cheaply. One ask, nothing to compute, no reference to the slide or a source.
- Cards are worded by SuperMemo's twenty rules of formulating knowledge: understanding first (the
  slide), minimum information, cloze, no sets or enumerations, interference avoided, wording
  optimized, planned redundancy, sources, date stamps, priorities.
- Every answer is written and scored out of 100 by the grader, in the background, while the
  user goes on; the score feeds FSRS as a continuous rating (under 50 again, then hard at 50
  through good at 75 to easy at 100). By hand, without a model: the four grades.
- FSRS schedules concepts, not cards: a concept is atomic, and each review asks one of its
  cards, low in the list after a weak answer, high after a strong one.
- The review log is the truth. FSRS state is derived from it, never stored as the only copy.
- The format is the contract for other clients (an iPad app later): nothing tau-specific in it.
- Everything taught is tied to a source. The agent finds the sources it wants for a course, but
  every slide and every card cites a specific one, at a specific place in it (a page, a section,
  a theorem number). A claim with no source isn't written.

## Format

Courses are kept in `~/.tau/tutor`.

```
<folder>/<course>/
  course.json     { "title", "about", "concepts": ["<id>", ...] }
  sources.json    { "<key>": { "title", "authors", "year", "kind", "url", "file" } }
  sources/        what was fetched of them, kept: PDFs, pages as text
  <id>.typ        the concept's slide, Typst
  <id>.json       { "title", "cites": [cite], "cards": [{ "id", "kind"?, "q", "steps"?, "a", "points"?, "cite" }] }
  reviews.jsonl   one line per review: { "card": "<concept>/<card>", "at": unix ms, "grade": 1..4, "score"?: 0..100, "via"?: "<course>/<concept>/<card>" }
  answers.jsonl   one line per answer marked: { "card", "at", "q", "a", "answer", "feedback", "grade", "score" (the grader's) }
```

A card's `kind` is `recall` (left out), `problem` (a derivation, with `steps` that can be shown
one at a time as hints) or `write` (an explanation). Both kinds of exercise are graded against
`a`, a model answer, and `points`, what a full answer makes. (`answers.jsonl` may have, from an
older tutor, the question as asked when it was a new version: `q`.)

q and a are Typst. A cite is `{ "source": "<key>", "at": "p. 42" | "§3.2" | "Thm 4.1", "quote" }`:
where in the source, and the passage it rests on, short, so it can be checked without the source
open. A slide's `cites` are what it draws on; each card has the one its answer rests on.

Card ids are stable: editing a card's text keeps its history, a new card gets a new id.
`reviews.jsonl` and `answers.jsonl` are only appended to, so two devices' logs merge by union, sorted by `at`.

## Scheduling

FSRS-6, written in the plugin (about 80 lines; the `fsrs` crate brings in `burn`, too heavy for
a plugin with nothing linked in). The 21 default weights, desired retention 0.9. Same-day reviews
use FSRS-6's short-term stability formula. The time of day comes from tau (`Cmd::Clock`, asked as it opens and every few seconds: UTC and the time zone), and a day
begins at 4 in the morning. Each card's state (stability, difficulty, last review, due) is replayed from the log on open and updated as reviews are added. Fitting the weights to
the log comes later, outside the plugin.

Implied reviews (`via`). An answer to one concept often puts those it builds on (`needs`, and
theirs, two deep, met already) to work. The grader is told of them and says which the work used
and how well (0–100). Each is logged in its own course's `reviews.jsonl` with `via`, the answer
it was shown by, and counts for half of a review: stability and difficulty move half as far as a
review with that score would move them, and it's due again from that day; a weak use doesn't
bring it back the same day. It never begins a concept not yet met, and isn't timed (pace) or
used to pick a card. Of the reviews that fit today, one that builds on others due goes first, and
a due card is passed over when it comes up if a use has counted for it meanwhile, or held back
while an answer that may use it is being marked. (After Math Academy's FIRe; the grader judges
the use, where FIRe has hand-set weights.)

## Studying

Courses introduce; review retains. The two are kept apart.

- Review is one queue across every course: each card due, from the day after it was first
  learned, the least likely to be remembered first. One failed comes back later the same day.
- A course only brings what's new: the cards of its concepts begun today and not yet learned
  (one failed comes back till it's passed), cards added to concepts already seen, then the next
  concept, its slide and its cards.
- Time: the user sets aside minutes a day (20 till they say; − and + on the desk). How long each
  kind of card takes them is learned from the log (the gap since the review before, under ten
  minutes, drawn toward a default till there are enough). Review takes what's due, likeliest
  forgotten first, as far as today's time left goes; the rest wait (Keep going takes them too).
  A new concept comes only if, after those reviews, today's time holds its slide and cards, and
  the next week's reviews, forecast from the cards' states, take under 80% of a day's time.
  Learn one anyway takes one regardless.

## Surfaces

- From anywhere in tau, ⌘L goes to the tutor, and the manager's status says how many are due.
- The desk, where it opens: what's due across every course, Review (↵); then each course, with
  how far it's got and what's next in it (Learn …, Go on, or Learn one anyway past what
  today's time holds), and the time a day, to set. What's wrong with a course is under it. The tutor lists its folder every three
  seconds and reads again what's changed, so what chat writes shows up.
- A slide is a page of the book, its references at its foot: ↵, → or ⌘↵ goes on to its cards.
  Slides and cards teach with figures as well as words: diagrams and plots drawn in Typst
  (cetz, fletcher, lilaq, in the text's color so they read on a dark page or a light one), tables,
  and pictures kept in the course's `figures/`, whose paths are from the course folder.
- Today: once a day, once the courses are read, the day's study time goes into the user's plan
  in Today ("Study in Tutor": how many reviews, and the concept next), if there's anything to
  study: as a fixed event at the time of day the user's set on the desk (At: − 18:00 +), a
  when-then plan, or as a to-do if they haven't set one or it's past.
- Marked work comes back as its own short step ten minutes after it was handed in at the
  soonest, where it doesn't break into a slide's exercises, or when the pile's done: a second
  look, spaced, with the marks, the feedback and a model answer.
- A card is a sheet. The question's typeset at the top, and under it is room to write, in
  Typst, the math typeset in place as it's written, as in the editor, and completed with Tab
  (`alp` → `alpha`). What's written is kept till the card's graded. Beside the sheet is the answer
  key, blank till it's turned to.
  - A recall card: write the answer, or only think it; ⌘↵ turns it over, and the answer's on
    the key. Then 1–4 grade it (again, hard, good, easy), and ⌘↵ is good.
  - An exercise: work it out on the sheet. ⌘. peeks at the next of the solution's steps, on the
    key. ⌘↵ hands it in to the grader, an agent of the tutor's own (Opus, no tools), with the
    slide, the model answer, the points, the cited passage and how many steps were peeked at.
    It marks the sheet in red pen: a tick or a cross on passages of what's written, its note
    shown under the question when the cursor's in one and listed on the key; then a verdict,
    a few lines of feedback, and the grade it suggests, circled. 1–4 grade it, ⌘↵ takes the
    suggestion; written on, ⌘↵ hands it in again. Without models, ⌘↵ shows the solution, to
    mark by hand.
- Asking: ⌘/ (or Ask) opens a chat beside it, told what's on the sheet (the slide, the card,
  what's written, and the answer, not to be given away before it's been turned to), with the
  first question. Asked to fix a card or a slide, it changes the course's files.
- Esc goes back to the desk.

## Writing a course

Tutor has no writer of its own: courses are written and changed in chat ("a course on …", "add a
card on …", "this card is confusing"). Tutor registers a skill, `tutor-courses` (`src/guide.rs`),
which every agent's system prompt lists; the model reads it when asked for a course. It says:

1. The files, and that a card keeps its id (and so its history) when it's only reworded.
2. Sources first: found with the web and `bash`, their text saved in `sources/`, two or three
   good ones.
3. An outline (concepts in order, a line each, where it's covered) shown in chat, and accepted
   or changed by the user before anything's written.
4. Each concept's slide and 3–6 cards, by SuperMemo's rules, every one cited with its passage,
   each quote checked with `grep -F`.

## Order of work

1. Done: the format, sources and cites included, and reading a course written by hand.
2. Done: FSRS-6 and replaying the log.
3. Done: the desk and studying.
4. Done: writing and changing courses in chat, through the tutor's skill; the tutor rereads the files.
5. Done: exercises, worked on the sheet and marked in red pen by the grader; asking in chat.
6. Later: new versions of an exercise for each review; weights fitted to the log; sync and the
   iPad app on the same files.
