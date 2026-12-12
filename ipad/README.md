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
  sheet when the work comes back (ten minutes later, or when nothing else is left). The writer prepares
  each review's question, as on the Mac. Without a key, cards are turned over and graded 1–4.
  Answers handed in offline are marked once Claude can be reached.
- On-device marking (trial). Each handed-in answer is also marked on the iPad by Qwen3-VL 4B
  (4-bit, through MLX Swift, `Tutor/Local/`), with the same grader prompt, beside Claude's mark,
  for comparison: the marked work shows both, and Stats compares them. Only Claude's mark
  schedules reviews. The model (about 3 GB) is downloaded from Hugging Face into
  `Library/Caches` the first time it's needed; it marks while the app is open (the GPU can't be
  used in the background), one answer at a time, and is unloaded when the queue is empty.
  Settings turns it off. The build needs Xcode's Metal toolchain
  (`xcodebuild -downloadComponent MetalToolchain`).
- The corpus. The desk shows the corpus graph as on the Mac: groups, courses and slides as nested
  circles, a dot per concept coloured by how well it's remembered. Tap to go in a level, pinch and
  drag, double-tap to see it all. Studying starts from the corpus, at whatever level is picked: the
  whole corpus, a group, a course or a slide; the sitting then holds only that level's lessons,
  exercises, reviews and marked work. Due reviews come first, then a new lesson; after that,
  "Another lesson" if wanted. There's no daily time budget.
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
- `Model/`: the course format, FSRS-6, the course replay, what's due and groups (ported from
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
- `Local/`: the on-device model.
- `Typst/`: typesetting through the Rust library, and Typst Universe packages.
- `Stats/`: the Stats page.
