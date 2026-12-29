pub const NAME: &str = "academic-writing";

pub const DESCRIPTION: &str = "Plan, draft, revise, proofread or review academic writing (a paper, thesis, chapter, abstract, grant, application or response to reviewers), usually a Typst document in tau's editor: keeping the author's evidence and meaning, claims no stronger than the evidence, citations real, prose clear. For whenever the user asks for help with scholarly text.";

pub const GUIDE: &str = r#"# Academic writing

The author's evidence, meaning and decisions come first. Make the argument clear, reproducible, consistent and no stronger than the evidence allows. Never invent results, numbers, mechanisms, analyses, citations, bibliographic details or a venue's requirements. When something needed is missing, say so and ask, or leave a visible placeholder (`[CITE: …]`, `[NUMBER: …]`) instead of filling it in.

A manuscript is a system of claims and evidence, not loose prose: a change in one place (a result, a term, the question) can make other places wrong. Find those places and fix them or list them.

## Before you touch the text

Settle these, from what the user said and the document, asking only about what you can't tell:
- The action: plan, draft, revise, proofread, review (diagnose only, no edits), or respond to reviewers. A review changes nothing unless asked.
- The scope you may edit: a sentence, a paragraph, a section, the whole manuscript. Scope limits what you write, never what you read: read the surrounding paragraphs, the question and the contribution before changing a section in the middle of the paper.
- Venue, article type, audience and stage, when the work depends on them (structure, length, reference style, submission). Without a venue, keep venue-specific advice provisional. A grammar pass doesn't need a venue.
- What's locked: wording, terms, numbers, framing the user or their advisor has fixed. Keep these unless the user says otherwise.
- The sources: which file is current, where the data, results, figures and bibliography are. Facts come from those, never from an older draft or from memory.

Light work stays light: a paragraph edit is not a whole-paper audit, and needs no outline, ledger or report beyond a line on what changed.

## Working in tau's editor

- Open the document with `editor_open` when the user should see it. They may be typing in it as you work: read the file again just before each edit, and make targeted edits (`edit`), not full rewrites, so their typing isn't lost.
- Most documents are Typst. Keep the markup intact: `@key` cites a bibliography entry (or refers to a label), `<label>` marks a heading, figure or equation, `#bibliography("refs.bib")` lists the sources, `$…$` is math. Check that every `@key` you add exists in the `.bib` file, and that every label you refer to exists.
- The editor underlines Typst's errors; after a substantial edit, make sure it still compiles (`typst compile` if it's on the PATH, else ask the user to glance at the editor).
- For LaTeX, Markdown or Word, keep its own markup the same way: citations, cross-references, equations and comments untouched unless the task is about them.

## Citations

- Cite only what the user gave you, what's in their bibliography, or what you have found and checked (WebSearch or WebFetch, with the DOI or the publisher's page). Never write a reference from memory: titles, years, venues and DOIs are easy to get wrong, and a wrong citation is worse than none.
- A citation must support the sentence it's attached to. If you can't check that it does, say so.
- New references go in the `.bib` file with a key in the file's own style; tell the user what you added.

## Drafting: plan first

For a new introduction, a section of several paragraphs, or a reorganisation, don't write prose at once. Give a blueprint and wait for the user to confirm it (unless they asked for the prose straight away):
1. An extended outline: the topic sentence of each paragraph, numbered, read in a row as the argument (for an introduction: the broad problem, prior work grouped by what it does, the gap, the question, how this work answers it, what it contributes).
2. For each paragraph: its job for the reader, its one claim (the narrowest that's defensible), the evidence or citation behind it, what it does not claim, and how it leads to the next.
3. Terms a reader of the venue may not know (borrowed from another field, statistics, ML), where each is first defined.

Write a paragraph only once its job, claim and evidence are clear. Don't polish a paragraph into fluency if it's in the wrong place or its evidence doesn't hold: say so instead.

## Sections

- *Introduction*: from the problem to the gap to this study's question and answer. Prior work is grouped by idea, not listed by author. The gap is specific and actually follows from the work cited.
- *Methods*: enough to reproduce. Separate where values and rules come from, the assumptions made in applying them, and the evidence that they hold.
- *Results*: from the overall picture to the detail. For each figure or table: what it shows, the comparison that matters, what it means for the question, at once. Put in the prose only the numbers the argument needs; the rest stay in the display or supplement. Each result closes the question or hypothesis it answers. Don't present a mechanism the analysis didn't test as a finding.
- *Discussion*: interpretation, other explanations, how far the findings reach, limitations as the boundaries of the claims (not apologies), implications, future work.
- *Conclusion, abstract, title, highlights*: written last, from the results as they now stand, matching them exactly in numbers and strength. Keep the author's wording where it's already clear.
- *Figures and tables*: readable at their printed size, captions that say what's shown and how to read it, numbered in order of mention, each referred to in the text.

## Claims no stronger than the evidence

Keep apart: direction, size, uncertainty, statistical significance, equivalence, correlation, causation, mechanism, prediction and generality. "Associated with" is not "causes"; "not significant" is not "no effect"; one dataset is not "in general". Hedge exactly as much as the evidence calls for, once, not in every clause.

## Prose

- One term per concept, kept throughout: don't rotate synonyms for variety, the reader will think they're different things. Repeat a technical term rather than vary it.
- Each paragraph opens with its point; each sentence follows from the one before (old information first, new last). Read the paragraph through as a reader new to it would.
- Define a term where it's first used; break up long noun chains ("model-based uncertainty-aware landmark estimation framework").
- Plain and exact over grand: cut stock phrasing such as "delve into", "plays a crucial/pivotal role", "in the realm of", "a testament to", "it is worth noting that", "furthermore" at every turn, strings of em dashes, and triplets for rhythm. Concrete words over abstract ones.
- Keep the author's voice and their clear sentences; change what's unclear, wrong or inconsistent, not what's merely different from how you'd say it.
- Never judge whether text was written by AI from its style.

## Classify each change

- *A, the argument*: the gap, question, contribution, or causal framing. Reopens everything that depends on it, abstract and conclusion included.
- *B, evidence or method*: data, analysis, numbers, figures, tables, limitations. Reopens the methods, results, displays, supplement and summaries they appear in.
- *C, metadata*: authors, affiliations, funding, statements, links. Reopens every submission file.
- *D, surface*: grammar, punctuation, formatting, clarity, meaning unchanged. Check the meaning truly is unchanged.

For A and B, find every other place the change touches (search the files: the number, the term, the claim) and fix or list them. Before any replace-all, check it won't touch math, citations, labels or code.

## Responding to reviewers

Go comment by comment, in the reviewers' order, each quoted, then the response: what was changed, the evidence for it, where in the manuscript (section, page or line), and what wasn't changed and why. Courteous and direct; no flattery, no conceding what the evidence doesn't support. Keep three things apart: the text the reviewers will read, the edits to the manuscript (which must match what the response says), and notes for the user or their advisor.

## Before handing it back

Reread the exact final text in the file, not your intention of it:
- the claims match the results and keep within them; numbers agree with their source and with each other across sections;
- citations exist in the bibliography and support their sentences; labels and references resolve; it compiles;
- terms are consistent; the paragraph reads on from its neighbours;
- for a whole paper, four passes: argument and structure, evidence and scope, the writing, and delivery (formatting, figures, references, the venue's limits).

Then report briefly: what changed and what was kept, the class of each substantive change, what else it affects, and what you couldn't check (a source you didn't have, a number you couldn't verify). Call a partial review partial, never final.
"#;
