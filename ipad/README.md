# Tutor for iPad

Tutor: courses studied a concept at a time on the iPad, remembered with FSRS-6, with answers
written by hand with Apple Pencil on ruled, numbered paper and marked by Claude. (It began as a
plugin of tau on the Mac, since removed; the iPad app is the only Tutor now.)

- Self-contained, and nothing of anyone's built in: the app ships with no courses and no Typst
  packages. Courses are written on the iPad (Write) or put in its Files folder; slides and
  questions are typeset on the iPad by Typst itself (`typeset/`, a Rust static library, the same
  Typst 0.15.1 as tau), which downloads a Typst Universe package the first time a slide needs it.
- Marking. With an Anthropic API key (Settings), Claude reads the handwriting: it transcribes it
  to Typst (shown under "Read as", so a misreading can be seen), then marks it: a score out of 100 feeding FSRS, and ticks and crosses by line number, drawn in red on the
  sheet when the work comes back (at the end of the queue, at least ten minutes later, or when
  nothing else is left). Without
  a key there's no studying.
  Answers handed in offline are marked once Claude can be reached.
- The corpus. The desk shows the corpus graph: groups, courses and slides as nested
  circles, a dot per concept coloured by how well it's remembered. Tap to go in a level, pinch and
  drag, double-tap to see it all. Studying starts from the corpus, at whatever level is picked: the
  whole corpus, a group, a course or a slide; the sitting then holds only that level's lessons,
  exercises, reviews and marked work. Nothing is ever due: a sitting is one queue, filled as
  you go: concepts whose recall has fallen below the level set in Settings (75% by default; the
  FSRS curve itself is unchanged) and new concepts take turns, one each (the least remembered first), as Anki mixes new cards in with reviews. Marked work
  joins the end once it's ten minutes old, and a failed concept is retried after its marked work is
  read. A question can be skipped from the … menu by it: too easy (an easy pass), a bad question
  (logged to skipped.jsonl for the course writer) or not now.
  A new concept comes as a small step: its slide the first time, then the concept's own `teach`
  (its worked example) and its card; a later concept of a begun slide shows only its `teach` (or the whole slide if it has
  none). A new concept waits until the concepts it needs are passed and not faded; one that has
  faded is reviewed first. Reviews show only the course above the card, not the topic, and avoid
  following a review from the same slide.
- Cards. Each concept has two: a problem, which introduces it (you write the solution on the blank
  ruled sheet and Claude marks it), and a recall card (front, back), which reviews it as in Anki:
  recall, show the answer, grade yourself Again, Hard, Good or Easy (1 to 4). Every fifth time a
  concept comes up it's its problem instead, and Again brings its problem back three items later. A concept without a
  recall card is reviewed with its problem's question and model answer.
- Chapter problems. A course's exercises.json holds problems that join three or four concepts. One
  comes up, in place of a new concept, once all it needs is learned and remembered; it's marked
  like any problem, credits each concept it used, and once passed it's done.
- Stats. Time studied is clocked per slide, card and marked work (an idle stretch counts at most
  ten minutes) into `study.jsonl`, on the iPad only; the Stats page shows it with cards answered,
  recall, what's coming due, and memory per course.
- Writing courses. "Write" on the desk opens a chat with Claude that writes and changes courses
  by the guide in `Writing/Guide.swift`, with tools: files in the tutor folder, `fetch` (pages, PDFs, the Wikipedia API, as text),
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
- `Model/`: the course format, FSRS-6, the course replay and groups; the files on the iPad (`Store`) and the keychain.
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
- `Writing/`: the course writer: its chat, its tools (files, fetch), the course check and the guide.
- `Typst/`: typesetting through the Rust library, and Typst Universe packages.
- `Stats/`: the Stats page.
