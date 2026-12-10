# Tutor for iPad

Tau's Tutor as an iPad app of its own: the same courses, the same FSRS-6 schedule and the same
grader, with answers written by hand with Apple Pencil on ruled, numbered paper.

- Self-contained. The courses, their progress and the Typst packages they use are built into the
  app (`Seed/`, from `~/.tau/tutor` at build time); slides and questions are typeset on the iPad by
  Typst itself (`typeset/`, a Rust static library, the same Typst 0.15.1 as tau).
- Marking. With an Anthropic API key (Settings), Claude reads the handwriting: it transcribes it
  to Typst (shown under "Read as", so a misreading can be seen), then marks it as the Mac's grader
  does, a score out of 100 feeding FSRS, and ticks and crosses by line number, drawn in red on the
  sheet when the work comes back (ten minutes later, or when the pile's done). The writer prepares
  each review's question, as on the Mac. Without a key, cards are turned over and graded 1–4.
  Answers handed in offline are marked once Claude can be reached.
- Sync. `tutor-sync` on the Mac (`sync/`) serves `~/.tau/tutor` on the local network, advertised
  by Bonjour and guarded by a code. Courses come from the Mac; `reviews.jsonl` and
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

- `Tutor/Model.swift`: the format, FSRS-6, the course replay, pace and groups (ported from
  `plugins/core/tutor/src/{course,fsrs,pace}.rs`).
- `Tutor/Tutor.swift`: studying: the pile, reviews and new concepts, hand-in, background marking,
  implied reviews, the writer (from `lib.rs` and `sheet.rs`).
- `Tutor/Claude.swift`: the Messages API; the grader's and writer's prompts.
- `Tutor/Paper.swift`: the PencilKit sheet, its pictures for the grader, and marks drawn back on them.
- `Tutor/Sync.swift`, `Tutor/Store.swift`, `Tutor/Views.swift`, `Tutor/Typeset.swift`.
