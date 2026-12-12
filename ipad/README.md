# Tutor for iPad

Tau's Tutor as an iPad app of its own: the same courses, the same FSRS-6 schedule and the same
grader, with answers written by hand with Apple Pencil on ruled, numbered paper.

- Self-contained. The courses, their progress and the Typst packages they use are built into the
  app (`Seed/`, from `~/.tau/tutor` at build time); slides and questions are typeset on the iPad by
  Typst itself (`typeset/`, a Rust static library, the same Typst 0.15.1 as tau).
- Marking. With an Anthropic API key (Settings), Claude reads the handwriting: it transcribes it
  to Typst (shown under "Read as", so a misreading can be seen), then marks it as the Mac's grader
  does, a score out of 100 feeding FSRS, and ticks and crosses by line number, drawn in red on the
  sheet when the work comes back (ten minutes later, or when nothing else is left). The writer prepares
  each review's question, as on the Mac. Without a key, cards are turned over and graded 1–4.
  Answers handed in offline are marked once Claude can be reached.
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
- Sync. `tutor-sync` on the Mac (`sync/`) serves `~/.tau/tutor` on the local network, advertised
  by Bonjour and guarded by a code. Course files go both ways: the iPad keeps the sha each file
  had when last in step (`sync-base.json`), so a file changed on one side only is copied to the
  other; changed on both, the Mac's is kept and the iPad's saved in `conflicts/` (Files → Tutor).
  The Mac's server refuses a write over a file changed since. `reviews.jsonl` and
  `answers.jsonl` go both ways and are merged by union, as PLAN.md says they can be. The iPad's
  answers reach the Mac as the transcription, in the Mac's format. Sync runs when the app opens,
  shortly after each review, and from the Sync button.

## Scripts

- `script/install-sync`: builds `tutor-sync`, installs it as a LaunchAgent
  (`~/Library/LaunchAgents/com.frisbro.tutor-sync.plist`, log in `~/.tau/logs`), and prints the code.
  `~/.tau/bin/tutor-sync code` prints it again. To remove it:
  `launchctl bootout gui/$(id -u)/com.frisbro.tutor-sync && rm ~/Library/LaunchAgents/com.frisbro.tutor-sync.plist`.
- `script/install`: builds and installs the app on a connected iPad (unlocked, Developer Mode on).
- `script/build [sim]`: builds the app (Release for the iPad, or Debug for the simulator).
- `script/build-typeset`: rebuilds the Typst library (`build/TutorTypeset.xcframework`, ~10 min).
- `script/seed`: copies the courses and packages into `Seed/`.

The Xcode project is generated from `project.yml` by `xcodegen`.

## Files

- `Tutor/Model.swift`: the format, FSRS-6, the course replay, what's due and groups (ported from
  `plugins/core/tutor/src/{course,fsrs,pace}.rs`).
- `Tutor/Tutor.swift`: studying a part of the corpus: reviews and new concepts, the study clock, hand-in, background marking,
  implied reviews, the writer (from `lib.rs` and `sheet.rs`).
- `Tutor/Claude.swift`: the Messages API; the grader's and writer's prompts.
- `Tutor/Paper.swift`: the PencilKit sheet, its pictures for the grader, and marks drawn back on them.
- `Tutor/Map.swift`: the corpus map (from `corpus.rs`).
- `Tutor/Author.swift`, `Tutor/AuthorView.swift`: the course writer, its tools and the course check
  (from `checks.rs`, `course.rs` and `lib.rs`).
- `Tutor/Stats.swift`: the Stats page.
- `Tutor/Sync.swift`, `Tutor/Store.swift`, `Tutor/Views.swift`, `Tutor/Typeset.swift`.
