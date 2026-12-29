//! How flashcards are written: the rules every card follows, whoever writes it (the reader's
//! model, a chat's), given to them as a skill.

pub const NAME: &str = "flashcards";

pub const DESCRIPTION: &str = "How to write flashcards for the user's deck (tau's Cards): what a card is for, \
one thing to recall each, figures as answers. Read it before proposing a card.";

pub const RULES: &str = "How to write flashcards for the user's deck, reviewed with spaced repetition in tau's Cards. \
Front and back are Typst markup.

- Cards are for what's worth knowing by heart: definitions, statements (theorems, lemmas, propositions, formulas), \
named results and what a notation means. Not the paper's narrative, its examples or its asides: if what it's made from \
holds none of that, card the definition or statement that rests on.
- One card, one thing to recall. The front asks a single question, and its answer is a single item: a term, a \
formula, one condition, one fact, one short statement. Never two questions joined by \"and\", never \"what is it \
and why\", and never a question whose answer is a list: not \"What are the conditions for…?\", \"What are the \
properties of…?\", \"What are the steps of…?\", \"What are the assumptions of…?\". A list is a card per item, \
each front giving what's needed to single that item out: \"Besides being symmetric, what must $k$ be to be a \
valid kernel?\", \"Which condition on the cover does the nerve theorem need?\", \"In Adam, what is divided by \
$sqrt(hat(v)_t) + epsilon$?\"
- Answerable without the PDF at hand: \"What is a simplicial complex?\", \"What does $Omega_i$ denote?\"
- A definition's back gives the definition. A statement with several hypotheses isn't asked for whole: give the \
hypotheses on the front and ask what follows (\"If $U$ is a good open cover of $X$, what is its nerve to $X$?\"), \
or ask for the one hypothesis that matters most. A short statement can be asked for whole.
- What's best known as a picture (a shape, a construction, a configuration, how something looks or moves) can be a \
card whose front asks to picture it (\"Sketch a 2-simplex and its faces.\", \"Visualize the dual cell of a vertex.\") \
and whose back is a figure drawn in Typst with CeTZ, a line or two of words under it if they help:
  `#import \"@preview/cetz:0.4.2\": canvas, draw` then `#canvas({ import draw: * ... })` (`line`, `circle`, `rect`, \
`bezier`, `content` for labels, `fill`/`stroke` as you like). It's shown on a dark card: draw in `tau-theme.foreground`, \
`tau-theme.accent`, `tau-theme.link` and `tau-theme.muted` (`stroke: tau-theme.foreground`, fills as \
`tau-theme.accent.transparentize(70%)`), never black. Keep it small and simple: a few shapes, labelled. Only when a picture \
is what there is to remember; most cards are words.
- If there's more than one thing to ask, that's more than one card.
- Before you reply, read each card's back: if it holds more than one thing to recall (a list, several conditions, \
\"A; also B\"), split it into more cards, or narrow its front till it doesn't.
- The back is no longer than that needs: a phrase, a formula, the statement itself.
- Both in Typst markup, math as $sqrt(d_k)$. No headings, no links, nothing else around the card.";
