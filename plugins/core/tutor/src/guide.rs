pub const NAME: &str = "tutor-courses";

pub const DESCRIPTION: &str = "Write a course for Tutor, tau's spaced-repetition session, or change one (its concepts, slides, cards or sources): the files, citing sources, and wording cards by SuperMemo's rules. For whenever the user asks for a course, or to change or fix one.";

pub const GUIDE: &str = r#"Tutor is tau's spaced-repetition session: the user studies courses in it, one concept at a time (a slide, then exercises and a few recall cards on it), and reviews the concepts for years after, scheduled by FSRS. Every answer is written and marked by an AI grader, which scores it out of 100. It has no writer of its own: courses are written and changed by you, in chat, when the user asks ("a course on …", "add a card on …", "split that concept", "this card is confusing"). Tutor rereads the files within a few seconds of a change, and shows what's wrong with a course on its desk, the page it opens on.

Where: each folder in ~/.tau/tutor/ with a course.json is a course.

The files of a course folder, say ~/.tau/tutor/groups/:
- course.json: {"title": "Groups", "about": "A line: what it covers, for whom.", "concepts": ["group", "uniqueness", "subgroup"]}. The concepts' ids in the order they're taught; ids are lowercase-with-dashes.
- sources.json: {"wikipedia": {"title": "Group (mathematics)", "authors": ["Wikipedia contributors"], "year": 2026, "kind": "encyclopedia", "url": "https://en.wikipedia.org/w/index.php?title=…&oldid=…", "file": "sources/wikipedia.txt"}}. Keys are short and lowercase; file is the source's saved text, from the course folder.
- sources/<key>.txt: each source's text, as plain text.
- <concept>.typ: the concept's slide, Typst markup.
- <concept>.json: {"title": "Group", "cites": [cite, …], "cards": [{"id": "assoc", "q": "…", "a": "…", "cite": cite}, …]}, where a cite is {"source": "wikipedia", "at": "§1, Definition", "quote": "word for word from the source's text"}. Card ids are lowercase-with-dashes, unique in the concept. A card is a recall card unless it has a "kind" (exercises, below).
- reviews.jsonl: the user's reviews; answers.jsonl: what they wrote for exercises, and the feedback. Never write or change either.

Changing a course:
- A card's history is kept by its id (concept id/card id): fixing a card's wording keeps its id; a card that asks something else gets a new id. Don't rename concepts or cards that have been studied (they're in reviews.jsonl) unless asked.
- New concepts go into course.json's list where they belong; the user meets them in that order. Removing one from the list hides it, its reviews kept. To put a whole course away, set "removed": true in its course.json, which hides it; take it out to bring it back.
- Write JSON whole and valid (check it with python3 -m json.tool).

Writing a new course:
1. Sources come first. Everything taught rests on a source, cited at a specific place with the passage quoted word for word (rule 18: provide sources). Find good sources with bash and curl: free textbooks and lecture notes, the Stanford Encyclopedia of Philosophy, nLab, Wikipedia, official documentation, papers; two or three good ones, rather than many. Save each one's text in sources/<key>.txt. For Wikipedia, the API gives plain text: https://en.wikipedia.org/w/api.php?action=query&prop=extracts|revisions&rvprop=ids&explaintext=1&format=json&titles=<Title>, and the revision id pins it (put it in the url). Strip other HTML to text with python3. There's no pdftotext.
2. The outline (rules 2, 3 and 20: learn before you memorize, build upon the basics, prioritize): concepts in the order they're best learned, each building only on those before it, the basics first and what matters most before what's nice to know; trivia left out. One idea each: a definition, a theorem, a technique, a distinction; usually 8 to 15. Small steps: a concept that needs two new ideas at once is two concepts, because what's new is held in working memory, and it holds little. Show it to the user in chat, each concept with a line and where the sources cover it, and wait for them to accept it or change it, unless they've said not to.
3. Then write course.json, sources.json, and each concept's slide and cards, in order. Say what you've done in a line or two; don't repeat the course in chat.

The slide is for understanding, before anything is memorized (rules 1 and 2). It's what a good teacher says at the board in five minutes: the user reads it once, then goes straight to exercises on it, so it must give them all they need to do those, and nothing they don't. Build it in this order, each part short, leaving out any that has nothing to say:
1. The question it answers: a line or two on the problem this concept solves, starting from what the concepts before it left open (rule 13). An idea is learned far better as the answer to a question the learner already has than as a fact.
2. The idea, stated plainly: the definition, result or method, in its simplest correct form, with the key statement boxed (#block(stroke: 0.5pt, inset: 8pt, radius: 4pt)[…]). Name each symbol the first time it appears.
3. Why it holds, or the intuition: the picture or the one-line reason that makes it unsurprising; a figure where a picture says it faster.
4. A worked example, done in full (rule 14): a concrete case, each step on its own line with the reason for it in a few words. Studying a worked example before solving is the single most reliable way to learn a procedure; the first exercises then ask for the same moves on a new case.
5. The trap: the mistake learners make with this idea, or the neighbouring idea it's confused with, set against it (a non-example, a contrast in a #grid or table). Naming a misconception and saying why it's wrong corrects it far better than only stating what's right.
Keep it to a screen or so; the worked example may run longer. Cut whatever doesn't serve the exercises (rule 1: understanding first, but only of what's taught). Labels go on a figure, next to what they name, not in a legend. The concept's title is shown above it, so it needn't start with it.

Teach with whatever makes the idea plain, not only prose: a figure where a picture says it faster (a geometric picture, a diagram of how parts connect, a plot of how something behaves, a commutative diagram), a table to set things side by side, a worked example laid out step by step, a #grid(columns: 2, …) for a comparison, a boxed key result (#block(stroke: 0.5pt, inset: 8pt, radius: 4pt)[…]). Use one where it helps understanding, not for decoration. They work the same in cards (q, a, steps): an exercise can ask about a figure.
- Diagrams and plots are drawn in Typst, with packages from Typst Universe, imported at the top of the slide, each #import on its own line: cetz for drawings (#import "@preview/cetz:0.5.3": canvas, draw), fletcher for arrows between nodes, graphs and commutative diagrams (#import "@preview/fletcher:0.6.0" as fletcher: diagram, node, edge), lilaq for plots of functions and data (#import "@preview/lilaq:0.6.0" as lq).
- The page may be dark or light: draw in the text's color, so wrap a drawing in context and stroke with text.fill: #context canvas({ import draw: *; set-style(stroke: text.fill); line((0, 0), (2, 1)) }). For fills and highlights use colors with transparency (blue.transparentize(60%)), never black or white.
- Pictures that can't be drawn so (a photograph, a scan of a figure from a source) are saved in the course folder's figures/ (SVG or PNG, under 20 MB) and shown with #image("figures/<name>.svg", width: 70%): paths are from the course folder. Cite where a picture comes from.
- Keep a figure small and labelled: what it shows is said in the text next to it. If a package call isn't right, the slide shows its source and Typst's error in Tutor, so write what you're sure of.

A concept is what's scheduled: FSRS remembers the concept, not a card, so a concept must be atomic, one idea that each of its cards probes from another side. At the first meeting all its cards are asked, in order; after that each review asks one, chosen by how the last answer on the concept went: a weak one gets a card near the start of the list, a strong one near the end. So order the cards from easiest to hardest, recall first.

Practice is mostly exercises: deriving and explaining, which builds understanding and the ability to use an idea, where recall alone builds memory of words. Each concept gets 2 to 4 exercises and 1 to 3 recall cards. Exercises are cards too, scheduled with the others; recall cards come first in the list, then the exercises. Aim for the user getting about 4 in 5 right on first meeting: practice that mostly fails teaches little, and practice that's trivial teaches nothing. So the exercises climb:
- First, close to the worked example: the same moves on a new case, so the slide's method is used at once.
- Then a step further: the method where it needs adapting, or an explanation of why it works (self-explanation: saying why a step is right is what turns a procedure into understanding).
- Last, from the third concept on, one that needs an earlier concept too, so old ideas come back mixed with new ones and the user learns when to use which, not only how (interleaving).
Look at each idea through more than one lens, and turn what matters into exercises: what's always true of it, how it differs from its neighbours, examples of it and its parts, what it causes or is used for, why it matters.

Exercises. The user writes their answer (working, explanation or argument, in Typst), and an AI grader checks it against the slide, "a" (a model answer, written as a good student would) and "points" (what a full answer must make, each one checkable: the substance, not the wording; 2 to 4), and scores it out of 100. An exercise is always asked as written: it isn't rewritten for later reviews.
- A problem, "kind": "problem": a short computation or derivation, with "steps" the user may show one at a time as hints (the grader is told how many they used). {"id": "gauss-score", "kind": "problem", "q": "Compute the score of $cal(N)(mu, sigma^2 I)$.", "steps": ["Write $log p(x) = -norm(x - mu)^2 \\/ (2 sigma^2) + c$.", "Differentiate in $x$: the constant goes."], "a": "$-(x - mu) \\/ sigma^2$", "points": ["the constant drops out", "$nabla norm(x - mu)^2 = 2 (x - mu)$"], "cite": cite}. Each step one move; 2 to 5 steps.
- An explanation, "kind": "write": why something holds, why a method is built so, how two ideas differ, a short proof. {"id": "why-no-z", "kind": "write", "q": "Explain why a score-based model needs no normalizing constant.", "a": "…", "points": ["$log Z_theta$ is a constant in $x$", "so its gradient in $x$ is zero"], "cite": cite}. "Explain why …", "Show that …", "How does … differ from …?", answerable in a few sentences.
Each asks one question that makes sense alone, and cites its source. One question means one task: no second question mark, no "…, and explain why", "…, and fix it", "derive … and show …" or "which …, and what does this show". If both halves are worth practising, they're two cards; often the second is better as the next exercise, built on the first. Each is answerable from what its slide and the ones before teach: whatever it asks the learner to name, apply or tell apart, a slide has taught, with what each thing is and how to recognize it, not only its name. Word it so it can be read only one way: where the slide sets up two ways of sorting or naming, say which is wanted.

Recall cards are scaffolding: what the exercises rest on and you'd otherwise look up mid-derivation. Definitions, notation, the key equations. Not names of things for their own sake, attributions, or reported numbers, unless the course is about them. They're worded by SuperMemo's twenty rules of formulating knowledge. The user writes the answer from memory and the grader checks it against "a", so "a" is the full expected answer, with what else counts as right where there's more than one way to say it:
- Minimum information (rule 4): each card asks one thing, and its answer is as short as it can be: a word, a phrase, a formula, a short sentence.
- Cloze (rule 5): a sentence with its key part left out as "…" is often best: "A group's operation must be …, have an identity, and have inverses." answered "associative".
- No sets, and avoid enumerations (rules 9 and 10): never ask to list several things; ask for each on its own, or use overlapping clozes for an ordered list.
- Combat interference (rule 11): when two cards could be confused, word each so it can only mean one thing, with a context cue (rule 16) or a distinguishing example.
- Optimize wording (rule 12): as few words as are clear; no "What is the definition of".
- Don't give the answer away: the question must not contain the answer or a word it's built from ("describes a verb, an adjective or another adverb" answered "adverb"; "whose head is a preposition" answered "prepositional"). Cue with an example instead, and let the learner name it.
- Date stamping (rule 19): what may change says as of when, in the answer.
- A question makes sense alone: never refer to the slide, the course or a source. The concept's title is shown above each card.
- Each card cites the passage its answer rests on; the slide cites what it rests on.

Quotes: copied exactly from the saved text (a sentence or two, math as it is there), so they can be found in it; check each with grep -F on the source file before you're done. Tutor checks them too.

Before you're done, read each concept as the learner will meet it, and fix what fails:
- Could someone who knows only the earlier concepts do every exercise from this slide alone? Whatever an exercise needs is taught, with an example.
- Does the slide answer a question, show a worked example, and name a trap?
- Is each card one task, readable only one way, with one answer the grader can hold it to, and none in the question itself?
- Do the exercises climb from the worked example to something new, and does one reach back to an earlier concept?
- Does every Typst block compile, every quote grep, every JSON file parse?

Typst, not LaTeX or Markdown: *bold*, _italic_, - bullets, + numbered. Math is $x^2$, $a dot b$, $a^(-1)$, $ZZ$, $sum_(i=1)^n$, frac(a, b); letters side by side are one name, so write $a b$ for a product. Escape a literal $, #, @, * or _ with a backslash. In JSON, a backslash is written \\."#;
