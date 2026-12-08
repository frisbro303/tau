# Research behind Tutor, and what it suggests

Collected 2026-12-08. What guide.rs already rests on (Matuschak's prompt properties, worked
examples, refuting misconceptions, Rosenshine, interleaving, ~80% success, SuperMemo's rules) is
not repeated here. Effect sizes are as reported; where only secondary sources were read, it says so.

## Findings

### Spacing
- Cepeda, Vul, Rohrer, Wixted & Pashler (2008), Psych. Science 19(11): >1,350 people, gaps up to
  3.5 months, tests up to a year. The optimal gap grows with the retention interval but shrinks as
  a fraction of it: ~20–40% of a 1-week delay, ~5–10% of a 1-year delay. FSRS already does this.
- FSRS desired retention: minimizing workload per unit of knowledge often gives an optimum below
  0.9 (FSRS-6's flexible curve puts it under 0.7 for many users; community data, not a study).
  For exercises, a review is minutes, not seconds, so the trade-off differs from flashcards.
  https://github.com/open-spaced-repetition/fsrs4anki/wiki/The-optimal-retention
- Successive relearning (Rawson & Dunlosky): relearning to a criterion over several sessions is
  strong for facts, but for math procedures the pooled advantage was small (d = 0.28; Rawson,
  Dunlosky & Janes). Criterion level (1 vs 3 correct) stops mattering after ~3 sessions.

### Spacing in a graph: Math Academy's FIRe
- Skycak, "Individualized spaced repetition in hierarchical knowledge structures" and The Math
  Academy Way. Reviews of an advanced topic implicitly review what it encompasses, with fractional
  credit (edge weight 0–1, ≈ how much of the simpler skill an advanced problem exercises), flowing
  down; failures on a simpler topic penalize what builds on it, flowing up. Early implicit credit
  is discounted like early reviews. Weak learners (speed < 1) get no implicit credit. "Compression"
  picks the review or lesson whose implicit credit knocks out the most due reviews; due reviews are
  never postponed to wait for a knockout.
- Encompassing ≠ prerequisite: a prerequisite may only need familiarity (weight 0).
- Evidence: the company's own; no independent study found.

### Testing, before and after
- Retrieval practice: g = 0.50 (Rowland 2014).
- Transfer of test-enhanced learning: d ≈ 0.40 over 192 effects (Pan & Rickard 2018, Psych. Bull.
  144(7)); strongest to application and inference questions and across formats, weakest to
  untested content.
- Pretesting / prequestions: answering before studying, then studying, helps; prequestions on the
  content asked g = 0.54 (k = 97, preregistered meta-analysis 2024, PB&R). Pan & Sana (2021, JEP:
  Applied): pretesting beat posttesting at 5 min and 48 h. Needs a chance to study the answer after.
- Productive failure: solving before instruction beats instruction first for conceptual
  understanding in math (Sinha & Kapur 2021, Rev. Ed. Research, 53 studies), given some prior
  knowledge. A separate meta-analysis found no difference between plain and scaffolded versions.

### Worked examples, fading
- Expertise reversal (Kalyuga 2007): what helps novices (full worked examples) hurts once they know
  the material. Fading (Renkl, Atkinson & Große 2004): remove steps from worked examples one at a
  time, last step first (backward fading), with self-explanation prompts; adaptive fading by the
  learner's progress works (Salden et al. 2010).
- Self-explanation: g = 0.55 (Bisra et al. 2018, 64 reports); generic prompts ("why does this
  step hold?") over specific ones.

### Varying questions
- Variable retrieval practice gave better transfer to new examples in lab studies, and slower
  forgetting (statistics concepts, 2015), while learners judged constant cues more effective. A
  dissertation found the advantage when spaced two days apart in one study, not in another:
  learners may fail to connect variants of the same concept. Classroom transfer from quizzes is
  often weak.

### Feedback
- d = 0.48 overall, strongly dependent on information content (Wisniewski, Zierer & Hattie 2020,
  435 studies). Corrective and elaborated beat right/wrong.
- Timing: delayed feedback often beats immediate because it is a spaced restudy (Butler, Karpicke
  & Roediger 2007), but the literature is split (Smith & Kimball 2010: 16 delayed, 12 immediate,
  11 none). After a correct answer, feedback adds little unless confidence was low (Butler et al.
  2008).
- Hypercorrection: errors made with high confidence are corrected more after feedback (Butterfield
  & Metcalfe 2001), driven by surprise; holds in classrooms; but over a week those errors also
  come back more (Butler, Fazio & Marsh 2011).
- Delayed judgments of learning (rating confidence after a delay, i.e. before turning a card) are
  accurate; whether making them helps learning by itself is mixed.

### Tutoring
- VanLehn (2011): human tutoring d = 0.79; step-based ITS 0.76; answer-based 0.31. Feedback on
  each step, not on the final answer, is what matters.
- Bastani et al. (2025, PNAS): unrestricted GPT-4 raised practice scores and lowered exam scores
  17% once removed (a crutch); a guarded tutor avoided most of the harm.
- Kestin et al. (2025, Sci. Reports): an AI tutor given the solutions and told to make students
  work before revealing gave more than double the median learning gain of active-learning class.
- Socratic error correction (arXiv 2611.20061): letting learners fix their own error with a hint
  beat explanation only, on the practised skills (not on related ones).

### Handwriting, and grading it
- Handwriting vs typing EEG (van der Weel & van der Meer 2024): more connectivity, but no learning
  measured and an odd typing condition. Not evidence for learning. The case for the iPad is that
  math is fluent with a pen, not neural.
- Vision LLMs grading handwritten math: high rubric accuracy; 87% of the best model's errors were
  transcription failures, not misjudged rubrics (arXiv 2605.19043; UC Irvine calculus 2603.00895
  similar). Proof grading by rubric still diverges from TAs (2602.23635).

### Habits
- Implementation intentions ("when X, I'll do Y"): d = 0.65 (Gollwitzer & Sheeran 2006, 94 tests),
  if the goal is wanted.

## What it suggests for Tutor, ranked

1. Implicit credit over `needs`, judged by the grader. The grader already sees the work; it also
   says which prerequisite concepts the answer used, and whether correctly. A correct use credits
   that concept as a partial review (FSRS update at a fraction of the score's weight, discounted
   if early); a wrong use counts as a weak review of it. This is FIRe without hand-set weights.
   Then the review pick prefers a concept that knocks out due prerequisites.
2. Fix your own error first. After a cross, the key stays face down: the marks and one hint are
   shown, and the learner corrects on the same sheet and hands it in again; the key is shown
   after the second try. (Step-based feedback, Socratic correction, hypercorrection.)
3. Confidence before hand-in: sure / unsure / guess, one key or tap. A confident error gets
   emphatic feedback and comes back sooner (it tends to return); a confident correct answer
   gets a short verdict (saves time); an unsure correct answer gets the full feedback.
4. A prequestion before each slide: the slide's opening question, attempted on the sheet for a
   minute, not graded or scheduled; then the slide. (Pretesting, productive failure.)
5. Fading in the writer: the first reviews of a problem can be completion problems (the worked
   solution with the last step, then two, left blank); once stable, cold; then transfer variants.
   Variation kept low for the first two reviews, so the variants are seen as the same idea.
6. Returned work as a spaced restudy: graded work that comes back later is read as its own short
   step. Asynchronous grading (the iPad) is fine, maybe better.
7. A fixed study time: Today puts the study as a fixed event at the user's chosen time, not a
   floating to-do.
8. Later, once there are a few hundred reviews: fit FSRS weights and choose desired retention by
   simulating minutes per concept retained.

## For the iPad

- The grader first transcribes the handwriting to Typst and the transcription is shown, so a
  misreading is seen and can be contested; marks refer to the line bands.
- Step-based: line bands are steps; the grader marks the first wrong step.
