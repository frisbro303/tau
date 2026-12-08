//! How the tutor looks: the desk, a slide as a page of the book, and the sheet with the answer
//! key beside it.

use tau_protocol::size;
use tau_protocol::{Action, Color, Div, Editor, Node, Presence, Shown, View, div, text};
use tau_sdk::block;

use crate::course::{Card, Concept, Course, Kind, grade_of};
use crate::fsrs::Grade;
use crate::grader::Grader;
use crate::sheet::{Item, Returned};
use crate::{SHEET, Tutor, page};

/// How wide a page is, and the answer key beside the sheet.
/// The sheet's text size, in pixels, for Typst's default 11pt.
const SHEET_SIZE: f32 = 15.;
const PAGE: u16 = 640;
const KEY: u16 = 340;
/// The sheet's page, as part of the document's column: the editor scales the page to fit, so a
/// narrower one is written larger.

pub fn view(tutor: &Tutor) -> View {
    let (ui, blocks) = match &tutor.sheet {
        None if tutor.home() => (tutor.home_layout(), vec![]),
        None => (desk_layout(), tutor.waiting()),
        Some(sheet) => match &sheet.current {
            None => (desk_layout(), tutor.finished()),
            Some(_) if sheet.book.is_some() => (tutor.slide_layout(), tutor.slide()),
            Some(Item::Slide(..)) => (tutor.slide_layout(), tutor.slide()),
            Some(Item::Card(..)) => (tutor.sheet_layout(), tutor.answer_key()),
            Some(Item::Feedback(at)) => (tutor.feedback_layout(), tutor.feedback_page(*at)),
        },
    };
    let title = match (tutor.concept(), tutor.card()) {
        (_, Some((_, concept, _))) if tutor.sheet.as_ref().is_some_and(|sheet| sheet.book.is_none()) => format!("Tutor · {}", concept.title),
        (Some((_, concept)), _) => format!("Tutor · {}", concept.heading),
        _ => "Tutor".into(),
    };
    let agents = if tutor.able { vec![Grader::declared(), crate::writer::declared()] } else { vec![] };
    View { title, listed: true, ui: Some(ui), blocks, presence: Some(tutor.presence()), agents, ..View::default() }
}

fn desk_layout() -> Node {
    div().grow().child(Node::Blocks { empty: None }).into()
}

/// A button: `primary`, filled.
fn button(label: &str, keys: &str, press: impl Into<String>, primary: bool) -> Div {
    let mut button = div().row().gap(6).center().pad(12, 5).round(6).press(press);
    button = match primary {
        true => button.fill(Color::Accent).color(Color::Background).bold(),
        false => button.border(Color::Border).hover(Color::Surface),
    };
    button = button.child(text(label));
    if !keys.is_empty() {
        button = button.child(text(keys).size(size::SMALL).color(if primary { Color::Background } else { Color::Dim }));
    }
    button
}

fn label(said: &str) -> Node {
    text(said.to_uppercase()).size(size::SMALL).color(Color::Dim).bold().into()
}

/// A course's Typst: its pictures' paths (`figures/x.svg`) from its folder.
fn taught(course: &Course, source: &str) -> Node {
    typst(&located(&course.folder, source))
}

/// `source` with the paths of what it shows from `folder`, unless they're whole already.
pub fn located(folder: &str, source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find("image(\"") {
        let (before, after) = rest.split_at(at + "image(\"".len());
        out.push_str(before);
        if !after.starts_with(['/', '~']) && !after.starts_with("http") {
            out.push_str(folder.trim_end_matches('/'));
            out.push('/');
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn typst(source: &str) -> Node {
    Node::Typst { source: source.to_string(), whole: false }
}

/// A page's column, in the middle.
fn page_of(children: Vec<Node>, gap: u16) -> Node {
    div().center().child(div().width(PAGE).pad(28, 12).gap(gap).children(children)).into()
}

fn grade_name(grade: Grade) -> &'static str {
    match grade {
        Grade::Again => "Again",
        Grade::Hard => "Hard",
        Grade::Good => "Good",
        Grade::Easy => "Easy",
    }
}

impl Tutor {
    fn waiting(&self) -> Vec<Shown> {
        let page = match self.loaded {
            false => vec![text("Reading your courses…").color(Color::Dim).into()],
            true => vec![
                text("No courses yet").size(size::HEADING).bold().into(),
                text("Ask any chat for a course on something you want to learn: it writes one here, with its sources, slides and exercises.").color(Color::Muted).into(),
            ],
        };
        vec![block(0, page_of(page, 8), false)]
    }

    /// The time a day, to set, and how much of today's is left.
    fn time_row(&self) -> Div {
        let left = (self.left() / 60.).round().max(0.);
        let step = |said: &str, by: i32| div().pad(8, 1).round(4).border(Color::Border).hover(Color::Surface).press(format!("budget:{by}")).child(text(said));
        let said = if left > 0. { format!("{left} min left today") } else { "today's time is used".to_string() };
        div()
            .row()
            .gap(8)
            .center()
            .pad(4, 0)
            .size(size::SMALL)
            .child(text(said).color(Color::Dim).grow())
            .child(text("A day:").color(Color::Muted))
            .child(step("−", -5))
            .child(text(format!("{} min", self.budget)).bold())
            .child(step("+", 5))
            .child(self.when_row())
    }

    /// The time of day to study at, which the day's plan holds it at: to set, move or clear.
    fn when_row(&self) -> Div {
        let press = |said: &str, what: String| div().pad(8, 1).round(4).border(Color::Border).hover(Color::Surface).press(what).child(text(said));
        let row = div().row().gap(8).center().pad(12, 0).child(text("At:").color(Color::Muted));
        match self.when {
            None => row.child(press("any time", "when:set".into())),
            Some(when) => {
                let step = crate::WHEN_STEP as i32;
                row.child(press("−", format!("when:-{step}")))
                    .child(text(format!("{:02}:{:02}", when / 60, when % 60)).bold())
                    .child(press("+", format!("when:{step}")))
                    .child(press("×", "when:none".into()))
            }
        }
    }

    /// The pile's done.
    fn finished(&self) -> Vec<Shown> {
        let Some(sheet) = &self.sheet else { return vec![] };
        let said = match sheet.done {
            0 => "Nothing here for now.".to_string(),
            1 => "One card done.".to_string(),
            done => format!("{done} cards done."),
        };
        let (due, fit) = self.reviews();
        let used = self.left() <= 0.;
        let title = if used { "That's today's time ✓" } else { "All done ✓" };
        let mut buttons = div().row().gap(8).child(button("Back to the corpus", "↵", "desk", true));
        let another = match sheet.scope.as_deref() {
            Some(scope) => self.scoped_next(scope).is_some(),
            None => self.next_course(sheet.course.as_deref()).is_some(),
        };
        if another {
            buttons = buttons.child(button("One more concept", "", "more", false));
        }
        if sheet.scope.is_none() && due.len() > fit {
            buttons = buttons.child(button(&format!("Keep going ({} more due)", due.len() - fit), "", "more-due", false));
        }
        let mut page = vec![text(title).size(size::TITLE).bold().into(), text(said).color(Color::Muted).into(), buttons.into()];
        let waiting = self.grader.jobs().len();
        if waiting > 0 {
            page.push(text(format!("Marking {waiting} more…")).color(Color::Dim).into());
        }
        vec![block(0, page_of(page, 12), false)]
    }

    /// An answer handed back: the question, what was written, the grader's marks and what it
    /// said, and the score.
    fn feedback_layout(&self) -> Node {
        let bar = div().row().gap(8).center().pad(16, 8).rule(Color::Border).child(div().grow()).child(button("Go on", "↵", "on", true));
        div().grow().child(self.header()).child(Node::Blocks { empty: None }).child(bar).into()
    }

    fn feedback_page(&self, at: i64) -> Vec<Shown> {
        let Some(returned) = self.feedback(at) else { return vec![] };
        vec![block(0, page_of(vec![label("Marked"), self.handed_back(&returned)], 12), false)]
    }

    fn handed_back(&self, returned: &Returned) -> Node {
        let Some((concept, card)) = self.course(&returned.folder).and_then(|course| course.card(&returned.key)) else { return div().into() };
        let card = returned.card.as_ref().unwrap_or(card);
        let course = self.course(&returned.folder).expect("found above");
        let mut column = div().gap(8).pad(20, 14).round(10).border(Color::Border).child(label(&concept.title)).child(taught(course, &card.q));
        column = column.child(div().pad(12, 8).round(6).fill(Color::Surface).child(taught(course, &returned.answer)));
        match &returned.marked {
            Ok(verdict) => {
                let score = verdict.score.unwrap_or(75.0);
                let grade = grade_name(grade_of(score));
                let badge = div().pad(8, 2).round(10).border(Color::Danger).child(text(format!("{score:.0} · {grade}")).color(Color::Danger));
                column = column.child(div().row().gap(8).center().child(text(&verdict.verdict).bold().grow()).child(badge));
                if !verdict.feedback.is_empty() {
                    column = column.child(typst(&verdict.feedback));
                }
                for (quote, ok, note) in &verdict.marks {
                    let quote: String = quote.chars().take(60).collect();
                    let color = if *ok { Color::Success } else { Color::Danger };
                    let line = div().row().gap(8).child(text(if *ok { "✓" } else { "✗" }).color(color).bold()).child(
                        div().grow().gap(2).child(text(quote).size(size::SMALL).color(Color::Dim)).child(typst(note)),
                    );
                    column = column.child(line);
                }
                if !card.a.trim().is_empty() {
                    column = column.child(div().gap(4).pad(0, 6).child(label("A model answer")).child(taught(course, &card.a)));
                }
            }
            Err(why) => column = column.child(text(format!("It couldn't be marked ({why}), so it'll be asked again.")).color(Color::Danger)),
        }
        column.into()
    }

    pub(crate) fn home(&self) -> bool {
        self.loaded && !self.courses.is_empty()
    }

    pub(crate) fn next_up(&self) -> Option<(&Course, &Concept)> {
        let course = self.next_course(None)?;
        Some((course, &course.concepts[self.next_new(course)?]))
    }

    fn study_row(&self) -> Div {
        let (due, fit) = self.reviews();
        let next = self.next_up();
        let room = next.is_some_and(|(course, _)| self.room_for(course));
        let reviews = |n: usize| if n == 1 { "1 review".to_string() } else { format!("{n} reviews") };
        let keys = if self.cursor.is_some() { "s" } else { "↵" };
        let go = match next {
            Some((course, concept)) if course.concept(&concept.id).is_some_and(|(at, _)| !self.lesson(course, at).1) => "Go on",
            _ => "Study",
        };
        let (said, about, action) = match (fit, next, room) {
            (0, Some((course, concept)), false) if due.is_empty() && self.left() >= 60. => (
                format!("Next: {}", concept.heading),
                format!("{}, a little more than the {} min left today", course.outline.title, (self.left() / 60.).floor()),
                Some(button("Study", keys, format!("more:{}", course.folder), true)),
            ),
            (0, Some((course, concept)), false) if due.is_empty() => (
                "Today's time is used ✓".to_string(),
                format!("Next is {} in {}.", concept.heading, course.outline.title),
                Some(button("Study anyway", keys, format!("more:{}", course.folder), false)),
            ),
            (0, _, _) if due.len() > fit => ("Today's time is used ✓".to_string(), format!("{} more wait for another day.", reviews(due.len() - fit)), Some(button("Keep going", "", "review-more", false))),
            (0, None, _) => ("All learned ✓".to_string(), "Nothing is due, and nothing new is left.".to_string(), None),
            (0, Some((course, concept)), true) => (format!("Next: {}", concept.heading), course.outline.title.clone(), Some(button(go, keys, "go", true))),
            (n, Some((course, concept)), true) => (format!("Next: {}", concept.heading), format!("{}, with {} mixed in", course.outline.title, reviews(n)), Some(button(go, keys, "go", true))),
            (n, _, _) => (format!("{} to do", reviews(n)), "The likeliest forgotten first; then something new, if there's time.".to_string(), Some(button("Study", keys, "go", true))),
        };
        let mut row = div().row().gap(16).center().child(div().grow().gap(2).child(text(said).size(size::HEADING).bold()).child(text(about).size(size::SMALL).color(Color::Muted)));
        match self.cursor_name() {
            Some((name, _)) => {
                let name: String = if name.chars().count() > 32 { name.chars().take(31).chain(['…']).collect() } else { name };
                row = row.child(button(&format!("Study {name}"), "s", "go", true));
            }
            None => {
                if let Some(action) = action {
                    row = row.child(action);
                }
            }
        }
        row
    }

    pub(crate) fn corpus(&self) -> crate::corpus::Corpus {
        let today = self.today();
        let print = crate::corpus::fingerprint(&self.courses, today);
        let kept = self.laid.borrow().as_ref().filter(|(had, _)| *had == print).map(|(_, corpus)| corpus.clone());
        let mut corpus = kept.unwrap_or_else(|| {
            let members: Vec<&Course> = self.courses.iter().collect();
            let corpus = crate::corpus::graph("all", &members, today);
            *self.laid.borrow_mut() = Some((print, corpus.clone()));
            corpus
        });
        let at = self.cursor.as_deref().and_then(|id| corpus.find(id));
        let graph = &mut corpus.graph;
        graph.selected = at.and_then(|at| corpus.spots[at].dot);
        graph.area = at.and_then(|at| corpus.spots[at].area);
        graph.frame = at.and_then(|at| corpus.spots[at].parent).and_then(|parent| corpus.spots[parent].area);
        graph.zooms = self.zooms;
        graph.fits = self.fits;
        corpus
    }

    fn cursor_name(&self) -> Option<(String, bool)> {
        let corpus = self.corpus();
        let at = corpus.find(self.cursor.as_deref()?)?;
        let spot = &corpus.spots[at];
        match (spot.dot, spot.area) {
            (Some(dot), _) => Some((corpus.graph.dots[dot].name.clone(), false)),
            (None, Some(area)) => Some((corpus.graph.areas[area].name.clone(), true)),
            _ => None,
        }
    }

    fn home_layout(&self) -> Node {
        let members: Vec<&Course> = self.courses.iter().collect();
        let today = self.today();
        let (sure, fading, lost, all) = crate::corpus::tally(&members, today);
        let key = |color: Color, hollow: bool, said: String| div().row().gap(4).center().child(text(if hollow { "○" } else { "●" }).color(color)).child(text(said).color(Color::Muted));
        let legend = div()
            .row()
            .gap(14)
            .center()
            .size(size::SMALL)
            .child(key(Color::Success, false, format!("{sure} remembered")))
            .child(key(Color::Warning, false, format!("{fading} fading")))
            .child(key(Color::Danger, false, format!("{lost} slipping")))
            .child(key(Color::Accent, true, "next".into()))
            .child(key(Color::Dim, true, format!("{} to learn", all - sure - fading - lost)));
        let top = div().gap(10).pad(20, 12).rule(Color::Border).child(self.study_row()).child(self.time_row()).child(legend);
        let said = match self.cursor_name() {
            Some((name, true)) => format!("{name} · h j k l move beside it, Tab ⇧Tab in order · ↵ goes in · Esc goes out · = − zoom, 0 fits · s studies"),
            Some((name, false)) => format!("{name} · h j k l move beside it, Tab ⇧Tab in order · ↵ opens its slide · Esc goes out · s studies"),
            None => "h j k l or Tab pick a cluster, ↵ goes in, Esc out; n picks the next to learn. Or drag, scroll and click.".to_string(),
        };
        let hint = div().pad(20, 6).child(text(said).size(size::SMALL).color(Color::Dim));
        let graph = self.corpus().graph;
        div().grow().child(top).child(graph).child(hint).into()
    }

    fn header(&self) -> Node {
        let Some(sheet) = &self.sheet else { return div().into() };
        let place = match self.concept() {
            Some((course, concept)) => format!("{} · {}", course.outline.title, concept.title),
            None => String::new(),
        };
        let left = sheet.queue.len() + usize::from(sheet.current.is_some());
        let count = match sheet.done {
            0 => format!("{left} to go"),
            done => format!("{done} done · {left} to go"),
        };
        div()
            .row()
            .gap(12)
            .center()
            .pad(16, 6)
            .size(size::SMALL)
            .child(div().pad(6, 2).round(4).hover(Color::Surface).press("desk").child(text("‹ Corpus").color(Color::Muted)))
            .child(text(place).color(Color::Muted).grow())
            .child(text(count).color(Color::Dim))
            .into()
    }

    fn reading(&self) -> bool {
        self.sheet.as_ref().is_some_and(|sheet| sheet.book.is_some())
    }

    fn slide_layout(&self) -> Node {
        let (at, len) = self.shelved().unwrap_or((0, 1));
        let mut bar = div().row().gap(8).center().pad(16, 8).rule(Color::Border);
        if at > 0 {
            bar = bar.child(button(if self.reading() { "‹ Before" } else { "‹ Slides read" }, "⌃H", "back", false));
        }
        if self.reading() && at + 1 < len {
            bar = bar.child(button("Next ›", "⌃L", "forth", false));
        }
        bar = bar.child(div().grow());
        let browsing = self.sheet.as_ref().is_some_and(|sheet| sheet.browsing);
        if browsing && let Some((course, concept)) = self.concept() {
            let learn = format!("learn:{}|{}", course.folder, concept.id);
            let fresh = course.lesson(&concept.lesson).any(|c| !course.seen(c));
            return div()
                .grow()
                .child(self.header())
                .child(Node::Blocks { empty: None })
                .child(match fresh {
                    true => bar.child(button("Back to the corpus", "Esc", "close", false)).child(button("Learn this slide", "", learn, true)),
                    false => bar.child(button("Practise this slide", "", learn, false)).child(button("Back to the corpus", "↵", "close", true)),
                })
                .into();
        }
        bar = match self.reading() {
            true if self.card().is_some() => bar.child(button("Back to the card", "↵", "close", true)),
            true => bar.child(button("Back to the new slide", "↵", "close", true)),
            false => bar.child(button("On to the cards", "↵", "on", true)),
        };
        div().grow().child(self.header()).child(Node::Blocks { empty: None }).child(bar).into()
    }

    /// A slide: a page of the book, its references at the foot.
    fn slide(&self) -> Vec<Shown> {
        let Some((course, concept)) = self.concept() else { return vec![] };
        let said = match self.shelved() {
            Some((at, len)) if self.reading() => format!("Read · {} of {len}", at + 1),
            _ => "New".into(),
        };
        let mut page = vec![label(&said), text(&concept.heading).size(size::TITLE).bold().into(), taught(course, &concept.slide)];
        if !concept.cites.is_empty() {
            let refs = concept.cites.iter().map(|cite| text(course.reference(cite)).size(size::SMALL).color(Color::Dim).into());
            page.push(div().gap(2).pad(0, 10).rule(Color::Border).children(refs.collect::<Vec<Node>>()).into());
        }
        vec![block(0, page_of(page, 14), false)]
    }

    /// The sheet: the question, typeset, over the room to write; the answer key beside it.
    fn sheet_layout(&self) -> Node {
        let Some((course, _, card)) = self.card() else { return div().into() };
        let kind = match card.kind {
            Kind::Recall => "Recall",
            Kind::Problem => "Problem",
            Kind::Write => "Explain",
        };
        let question = div().gap(8).pad(28, 16).child(label(kind)).child(taught(course, &format!("#set text(size: 1.1em)\n{}", card.q)));
        let measure = page::read(&self.text);
        let editor = Node::Editor(Editor {
            id: SHEET.into(),
            width: None,
            page: None,
            font: Some(measure.font.clone()),
            size: Some((measure.size * SHEET_SIZE / 11.).round() as u8),
            leading: Some((measure.leading * 100.).round() as u16),
            keys: self.keys(),
        });
        let hint = div().pad(28, 0).child(text(self.hint()).size(size::SMALL).color(Color::Dim));
        let paper = div().grow().child(question).child(hint).child(editor);
        let mut desk = div().row().grow().child(paper);
        if self.sheet.as_ref().is_some_and(|sheet| sheet.turned) {
            desk = desk.child(div().grow().width(KEY).fill(Color::Surface).child(Node::Blocks { empty: None }));
        }
        div().grow().child(self.header()).child(desk).child(self.bar()).into()
    }

    /// What's said under the question: how to go on, or what the cursor's in.
    fn hint(&self) -> String {
        let at = self.selected.0;
        if let Some(problem) = self.problems.iter().find(|problem| problem.error && problem.from <= at && at <= problem.to.max(problem.from + 1)) {
            return problem.message.clone();
        }
        if let Some(completion) = &self.completion {
            let choice = completion.choice();
            return format!("Tab: {} {}", choice.glyph, choice.name);
        }
        match (self.kind(), self.grading()) {
            (_, true) => "1–4 grades it: again, hard, good, easy · ⌘↵ good".into(),
            (Some(Kind::Recall), _) if self.able => "Write the answer from memory: ⌘↵ hands it in, and it's marked while you go on".into(),
            (Some(Kind::Recall), _) => "Write it down, or only think it: ⌘↵ turns the card".into(),
            _ if self.able => "Work it out here, math in $…$: ⌘↵ hands it in, and it's marked while you go on".into(),
            _ => "Work it out here, math in $…$: ⌘↵ shows the solution".into(),
        }
    }

    /// The other side of the sheet, once it's turned: the answer.
    fn answer_key(&self) -> Vec<Shown> {
        let (Some(sheet), Some((course, _, card))) = (&self.sheet, self.card()) else { return vec![] };
        let side = |children: Vec<Node>| div().pad(20, 12).gap(8).children(children).into();
        let mut blocks = vec![];
        if sheet.turned {
            blocks.push(block(200, side(solution(course, card)), false));
        }
        blocks
    }

    /// What can be done now, under the sheet.
    fn bar(&self) -> Node {
        if self.sheet.is_none() {
            return div().into();
        }
        let mut bar = div().row().gap(8).center().pad(16, 8).rule(Color::Border);
        let errors = self.problems.iter().filter(|problem| problem.error).count();
        bar = match &self.failed {
            Some(failed) => bar.child(text(failed).color(Color::Danger).grow()),
            None if errors > 0 => bar.child(text(format!("{errors} Typst {}", if errors == 1 { "error" } else { "errors" })).size(size::SMALL).color(Color::Danger).grow()),
            None => bar.child(div().grow()),
        };
        let waiting = self.grader.jobs().len();
        if waiting > 0 {
            bar = bar.child(text(format!("Marking {waiting}…")).size(size::SMALL).color(Color::Dim));
        }
        bar = bar.child(button("Slide", "⌘[", "back", false));
        if self.grading() {
            for grade in [Grade::Again, Grade::Hard, Grade::Good, Grade::Easy] {
                let keys = if grade == Grade::Good { "3 ⌘↵".to_string() } else { (grade as u8).to_string() };
                bar = bar.child(button(grade_name(grade), &keys, format!("grade:{}", grade as u8), grade == Grade::Good));
            }
            return bar.into();
        }
        let (said, press) = match (self.able, self.kind()) {
            (true, _) => ("Hand in", "hand-in"),
            (false, Some(Kind::Recall)) => ("Turn over", "turn"),
            (false, _) => ("Show the solution", "hand-in"),
        };
        bar.child(button(said, "⌘↵", press, true)).into()
    }

    fn presence(&self) -> Presence {
        let action = |id: &str, name: &str, about: &str| Action { id: id.into(), name: name.into(), about: about.into() };
        let mut actions = vec![];
        match &self.sheet {
            None if !self.courses.is_empty() => actions.push(action("go", "Study", "↵")),
            None => {}
            Some(_) => actions.extend([action("ask", "Ask about this in chat", "⌘/"), action("desk", "Back to the corpus", "Esc")]),
        }
        let due = self.due();
        let status = (due > 0).then(|| text(format!("{due} to review")).size(size::SMALL).color(Color::Accent).into());
        Presence { actions, status, ..Presence::default() }
    }
}

/// The solution: its steps, the model answer, what a full one makes, and where it's from.
fn solution(course: &Course, card: &Card) -> Vec<Node> {
    let mut said = vec![label(if card.kind == Kind::Recall { "Answer" } else { "Solution" })];
    if card.kind != Kind::Recall && !card.steps.is_empty() {
        let steps: Vec<String> = card.steps.iter().map(|step| format!("+ {}", step.trim())).collect();
        said.push(taught(course, &steps.join("\n")));
    }
    if !card.a.trim().is_empty() {
        said.push(taught(course, &card.a));
    }
    if !card.points.is_empty() {
        said.push(label("A full answer"));
        let points: Vec<String> = card.points.iter().map(|point| format!("- {}", point.trim())).collect();
        said.push(taught(course, &points.join("\n")));
    }
    if let Some(cite) = &card.cite {
        said.push(text(course.reference(cite)).size(size::SMALL).color(Color::Dim).into());
    }
    said
}
