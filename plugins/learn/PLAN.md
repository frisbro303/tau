# learn

A session plugin (`wit/session.wit`), opened from ⌘P: courses that introduce one concept at a
time, as slides with recall cards between them, reviewed with FSRS. It replaces Sheaf, simpler.

## Principles

- A course is fixed once written: plain files, editable by hand.
- One concept at a time: its slide, then its cards, then the next.
- Practice is mostly exercises: deriving and explaining, written out and checked by an AI
  grader. Deriving and explaining is retrieval too, the effortful kind, and it builds the
  ability to use an idea, which recalling its words doesn't. Each review of an exercise is a new
  version of it, so the idea is practised, not one answer memorized.
- Recall cards are scaffolding: the definitions, notation and key equations that derivations
  rest on, kept cheaply. One ask, nothing to compute, no reference to the slide or a source.
- Cards are worded by SuperMemo's twenty rules of formulating knowledge: understanding first (the
  slide), minimum information, cloze, no sets or enumerations, interference avoided, wording
  optimized, planned redundancy, sources, date stamps, priorities.
- Rate with all four of FSRS's grades: again, hard, good, easy.
- The review log is the truth. FSRS state is derived from it, never stored as the only copy.
- The format is the contract for other clients (an iPad app later): nothing tau-specific in it.
- Everything taught is tied to a source. The agent finds the sources it wants for a course, but
  every slide and every card cites a specific one, at a specific place in it (a page, a section,
  a theorem number). A claim with no source isn't written.

## Format

Courses are kept in `~/.tau/learn`, or another folder picked (iCloud Drive, say, for the iPad later), remembered.

```
<folder>/<course>/
  course.json     { "title", "about", "concepts": ["<id>", ...] }
  sources.json    { "<key>": { "title", "authors", "year", "kind", "url", "file" } }
  sources/        what was fetched of them, kept: PDFs, pages as text
  <id>.typ        the concept's slide, Typst
  <id>.json       { "title", "cites": [cite], "cards": [{ "id", "kind"?, "q", "steps"?, "a", "points"?, "cite" }] }
  reviews.jsonl   one line per review: { "card": "<concept>/<card>", "at": unix ms, "grade": 1..4 }
  answers.jsonl   one line per answer checked: { "card", "at", "answer", "feedback", "grade" (the grader's) }
```

A card's `kind` is `recall` (left out), `problem` (a derivation, with `steps` that can be shown
one at a time as hints) or `write` (an explanation). Both kinds of exercise are graded against
`a`, a model answer, and `points`, what a full answer makes. `answers.jsonl` keeps, with each
answer, the question as asked when it was a new version (`q`).

q and a are Typst. A cite is `{ "source": "<key>", "at": "p. 42" | "§3.2" | "Thm 4.1", "quote" }`:
where in the source, and the passage it rests on, short, so it can be checked without the source
open. A slide's `cites` are what it draws on; each card has the one its answer rests on.

Card ids are stable: editing a card's text keeps its history, a new card gets a new id.
`reviews.jsonl` and `answers.jsonl` are only appended to, so two devices' logs merge by union, sorted by `at`.

## Scheduling

FSRS-6, written in the plugin (about 80 lines; the `fsrs` crate brings in `burn`, too heavy for
a plugin with nothing linked in). The 21 default weights, desired retention 0.9. Same-day reviews
use FSRS-6's short-term stability formula. The time of day comes from tau (`Event::Clock`, told as it opens and asked again as it rereads: UTC and the time zone), and a day
begins at 4 in the morning. Each card's state (stability, difficulty, last review, due) is replayed from the log on open and updated as reviews are added. Fitting the weights to
the log comes later, outside the plugin.

## Studying

Courses introduce; review retains. The two are kept apart.

- Review is one queue across every course: each card due, from the day after it was first
  learned, the least likely to be remembered first. One failed comes back later the same day.
- A course only brings what's new: the cards of its concepts begun today and not yet learned
  (one failed comes back till it's passed), cards added to concepts already seen, then the next
  concept, its slide and its cards. New concepts are limited per day across all courses
  (default 3), so review stays manageable; `n` takes another anyway.

## Surfaces

- From anywhere in tau: ⌘L shows learn (a key it asks the manager for), and tau's status bar says
  how many cards are due while another session is shown.
- Home: Review first, with what's due across every course; then the courses, each with concepts
  seen / total. `r` reviews; Space opens the one picked. Tau watches the course folder and learn
  rereads it when it changes, so what chat writes shows up, and what's wrong with a course is shown on its row (a quote not
  found in its source's saved text, say).
- Study: one thing at a time, a slide or a card. ← goes back through what's been seen this session
  (cards shown with their answers and grades), → forward; ↑↓ scroll. On a card, Space or Enter
  shows the answer, then `1` again, `2` hard, `3` good (also Space), `4` easy, as Anki (also
  buttons). On a slide, Space or → goes on. A slide ends with its references; a card's shows under
  its answer, small, never in the question. `s` shows the cited passage, and opens the source at
  its place if it's kept.
- An exercise, a problem or an explanation: an editor under the question, Typst as everywhere
  (math in `$…$`), its draft kept till it's graded. A problem's steps are hints, ⌘. one more;
  the grader is told how many were seen. ⌘↵ sends it to the grader, an agent of learn's own (Opus, no tools),
  with the slide, the model answer, the points and the cited passage. Its verdict and feedback
  stream in, and it suggests a grade: Space takes it, 1–4 another, `t` revises the answer and
  checks it again (the grader remembers the first). Without models it says so, and the answer
  is shown to grade by hand.
- New versions: the first time an exercise is met, it's as written. After that, learn's second
  agent (Opus, no tools) writes a new version for each review, from the slide, the exercise, its
  source and the versions asked before: another setting, the same idea and difficulty, with its
  own model answer, steps and points. It's written ahead, for the next two exercises in the
  queue, one at a time; one not ready yet can be done as written (`o`). A version is used once.
- Asking: `?` (or "Ask about this in chat") opens a chat that learn owns, shown next to it, and
  tells its agent what's in front of the user (the slide, or the card, its answer, what they
  wrote and the grader's feedback; the answer not to be given away before it's shown), as it
  changes. Asked to fix a slide or a card, the agent changes the course's files, which learn
  rereads.
- Sources: a course's references, each with what cites it.
- Editing: clicking a slide, a question or an answer opens it in place, the cursor there, in
  sezai's editor: its page, its highlighting and Typst problems marked. A card is its question
  and answer, Tab between them. It's saved half a second after typing stops, and on ⌘S or Esc,
  which also closes it. The id is kept, so the history stays.

## Writing a course

Learn has no writer of its own: courses are written and changed in chat ("a course on …", "add a
card on …", "this card is confusing"). Learn registers a skill, `learn-courses` (`src/guide.rs`),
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
3. Done: the study loop and home.
4. Done: writing and changing courses in chat, through learn's skill; learn rereads the files.
5. Done: editing in place, as sezai does.
6. Done: exercises (worked problems; written answers checked by an AI grader) and asking in chat.
7. Later: weights fitted to the log; sync and the iPad app on the same files.
