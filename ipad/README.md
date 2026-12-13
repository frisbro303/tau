# Tutor for iPad

Tau's Tutor as an iPad app of its own: the same courses, the same FSRS-6 schedule and the same
grader, with answers written by hand with Apple Pencil on ruled, numbered paper.

- Self-contained, and nothing of anyone's built in: the app ships with no courses and no Typst
  packages. Courses are written on the iPad (Write) or put in its Files folder; slides and
  questions are typeset on the iPad by Typst itself (`typeset/`, a Rust static library, the same
  Typst 0.15.1 as tau), which downloads a Typst Universe package the first time a slide needs it.
- Marking. With an Anthropic API key (Settings), Claude reads the handwriting: it transcribes it
  to Typst (shown under "Read as", so a misreading can be seen), then marks it as the Mac's grader
  does, a score out of 100 feeding FSRS, and ticks and crosses by line number, drawn in red on the
  sheet when the work comes back (at the end of the queue, at least ten minutes later, or when
  nothing else is left). The writer prepares each review's question, as on the Mac. Without
  a key there's no studying.
  Answers handed in offline are marked once Claude can be reached.
- The corpus. The desk shows the corpus graph as on the Mac: groups, courses and slides as nested
  circles, a dot per concept coloured by how well it's remembered. Tap to go in a level, pinch and
  drag, double-tap to see it all. Studying starts from the corpus, at whatever level is picked: the
  whole corpus, a group, a course or a slide; the sitting then holds only that level's lessons,
  exercises, reviews and marked work. Nothing is ever due: a sitting is one queue, filled as
  you go with reviews of concepts that have faded below 90% recall (least remembered first) and
  new concepts, in a ratio set in Settings (3 to 1 by default). Marked work joins the end once
  it's ten minutes old, and a failed concept is retried after its marked work is read. When nothing
  has faded, the sheet says "Everything's fresh" and new concepts are there if wanted.
  A new concept comes as a small step: its slide the first time (after an optional unmarked "try
  it first" problem, a slide's `try`), then the concept's own `teach` (its worked example) and its
  card; a later concept of a begun slide shows only its `teach` (or the whole slide if it has
  none). A new concept waits until the concepts it needs are passed and not faded; one that has
  faded is reviewed first. Reviews show only the course above the card, not the topic, and avoid
  following a review from the same slide. The writer fades worked steps out of problems as
  answers get good, and puts them back after a weak one.
- Formats. Besides the blank ruled sheet: a card's `sheet` is Typst printed on the top lines of the
  paper to write on (a solution to correct, gaps to fill, a half-done problem, a figure), sent to
  the grader with the handwriting on it; a `choose` card (options and the index of the right one)
  is tapped and marked on the spot without Claude (85 right, 20 wrong, retried in the sitting).
- Stats. Time studied is clocked per slide, card and marked work (an idle stretch counts at most
  ten minutes) into `study.jsonl`, on the iPad only; the Stats page shows it with cards answered,
  recall, what's coming due, and memory per course.
- Writing courses. "Write" on the desk opens a chat with Claude that writes and changes courses as
  tau does on the Mac, by the same guide (`Tutor/Guide.swift`, from `guide.rs`), with tools in place
  of the shell: files in the tutor folder, `fetch` (pages, PDFs, the Wikipedia API, as text),
  web search, `find` for quotes, and `check`, which reads a course as Tutor does and typesets all
  of it on the iPad (downloading Typst packages it lacks from Typst Universe).
- iPad only: there's no sync; the iPad keeps its courses, reviews and answers itself.

## Scripts

- `script/install`: builds and installs the app on a connected iPad (unlocked, Developer Mode on).
- `script/build [sim]`: builds the app (Release for the iPad, or Debug for the simulator).
- `script/build-typeset`: rebuilds the Typst library (`build/TutorTypeset.xcframework`, ~10 min).

The Xcode project is generated from `project.yml` by `xcodegen`.

## Files

In `Tutor/`, by folder:

- `App/`: the app, the root view and the button style.
- `Model/`: the course format, FSRS-6, the course replay and groups (ported from
  `plugins/core/tutor/src/{course,fsrs}.rs`); the files on the iPad (`Store`) and the keychain.
- `Study/`: studying a part of the corpus. `Tutor.swift` holds the state; its extensions are the
  sheet (`+Studying`: reviews, new lessons, hand-in), drafts, going back through the slides
  (`+Shelf`), the study clock, background marking and implied reviews (`+Marking`) and the review
  question writer (`+Writer`), from `lib.rs` and `sheet.rs`; the views are the slide, card,
  feedback and done pages.
- `Claude/`: the Messages API; the grader's and writer's prompts.
- `Paper/`: the PencilKit sheet, its pictures for the grader, and marks drawn back on them.
- `Corpus/`: the corpus map: its layout (from `corpus.rs`), the SwiftUI view and its bar, and the
  UIKit board it's drawn on.
- `Desk/`: the desk and Settings.
- `Writing/`: the course writer: its chat, its tools (files, fetch), the course check (from
  `checks.rs`, `course.rs` and `lib.rs`) and the guide (from `guide.rs`).
- `Typst/`: typesetting through the Rust library, and Typst Universe packages.
- `Stats/`: the Stats page.
