//! How the tutor looks: the desk, a slide as a page of the book, and the sheet with the answer
//! key beside it.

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
        None => (desk_layout(), tutor.desk_blocks()),
        Some(sheet) => match &sheet.current {
            None => (desk_layout(), tutor.finished()),
            Some(_) if sheet.book.is_some() => (tutor.slide_layout(), tutor.slide()),
            Some(Item::Slide(..)) => (tutor.slide_layout(), tutor.slide()),
            Some(Item::Card(..)) => (tutor.sheet_layout(), tutor.answer_key()),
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
        button = button.child(text(keys).size(11).color(if primary { Color::Background } else { Color::Dim }));
    }
    button
}

fn label(said: &str) -> Node {
    text(said.to_uppercase()).size(11).color(Color::Dim).bold().into()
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
    fn desk_blocks(&self) -> Vec<Shown> {
        if !self.loaded {
            return vec![block(0, page_of(vec![text("Reading your courses…").color(Color::Dim).into()], 8), false)];
        }
        let (due, fit) = self.reviews();
        let minutes: f64 = due.iter().take(fit).map(|(.., seconds)| seconds).sum::<f64>() / 60.;
        let waiting = due.len() - fit;
        let mut top = vec![self.time_row().into()];
        if !self.courses.is_empty() {
            top.insert(0, div().row().size(13).child(div().pad(6, 2).round(4).hover(Color::Surface).press("desk").child(text("‹ Map").color(Color::Muted))).into());
        }
        let mut blocks = vec![block(0, page_of(top, 8), false)];
        let review = match fit {
            0 if self.courses.is_empty() => div().child(text("No courses yet").size(18).bold()).child(
                text("Ask any chat for a course on something you want to learn: it writes one here, with its sources, slides and exercises.").color(Color::Muted),
            ),
            0 if waiting > 0 => div()
                .row()
                .gap(16)
                .center()
                .child(div().grow().gap(4).child(text("Today's time is used ✓").size(18).bold()).child(text(format!("{waiting} more are due; they wait for another day.")).color(Color::Muted)))
                .child(button("Keep going", "", "review-more", false)),
            0 => div().gap(4).child(text("Nothing to review ✓").size(18).bold()).child(text("Everything learned is fresh. Study something new below.").color(Color::Muted)),
            fit => {
                let mut said = div().grow().gap(4).child(text(format!("{fit} to review · about {} min", minutes.ceil().max(1.))).size(20).bold());
                said = said.child(text(match waiting {
                    0 => "From every course, the likeliest forgotten first.".to_string(),
                    waiting => format!("The likeliest forgotten first; {waiting} more wait for another day."),
                }).color(Color::Muted));
                div().row().gap(16).center().child(said).child(button("Review", "↵", "review", true))
            }
        };
        blocks.push(block(1, page_of(vec![div().pad(20, 16).round(10).border(Color::Border).child(review).into()], 0), false));
        let today = self.today();
        for (at, course) in self.courses.iter().enumerate() {
            let group = course.outline.group.as_str();
            let members: Vec<&Course> = self.courses.iter().filter(|other| !group.is_empty() && other.outline.group == group).collect();
            if !group.is_empty() && self.courses[..at].iter().all(|before| before.outline.group != group) {
                blocks.push(block(2 + 2 * at as u64, page_of(vec![group_row(group, &members, self.folded.contains(group)).into()], 0), false));
            }
            if !group.is_empty() && self.folded.contains(group) {
                continue;
            }
            let next = self.next_new(course).map(|at| (&course.concepts[at], !self.lesson(course, at).1));
            let row = course_row(course, &self.problems_of(course), next, self.room_for(course), today);
            let row = if group.is_empty() { row } else { div().pad(24, 0).child(row) };
            blocks.push(block(3 + 2 * at as u64, page_of(vec![row.into()], 0), false));
        }
        blocks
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
            .size(13)
            .child(text(said).color(Color::Dim).grow())
            .child(text("A day:").color(Color::Muted))
            .child(step("−", -5))
            .child(text(format!("{} min", self.budget)).bold())
            .child(step("+", 5))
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
        let mut buttons = div().row().gap(8).child(button("Back to the map", "↵", "desk", true));
        if self.next_course(sheet.course.as_deref()).is_some() {
            buttons = buttons.child(button("One more concept", "", "more", false));
        }
        if due.len() > fit {
            buttons = buttons.child(button(&format!("Keep going ({} more due)", due.len() - fit), "", "more-due", false));
        }
        let mut page = vec![text(title).size(22).bold().into(), text(said).color(Color::Muted).into(), buttons.into()];
        let waiting = self.grader.jobs().len();
        if waiting > 0 {
            page.push(text(format!("Marking {waiting} more…")).color(Color::Dim).into());
        }
        let mut blocks = vec![block(0, page_of(page, 12), false)];
        for (at, returned) in self.returned.iter().enumerate().rev() {
            blocks.push(block(1 + at as u64, page_of(vec![self.handed_back(returned)], 0), false));
        }
        blocks
    }

    /// An answer handed back: the question, what was written, the grader's marks and what it
    /// said, and the score.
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
                        div().grow().gap(2).child(text(quote).size(12).color(Color::Dim)).child(typst(note)),
                    );
                    column = column.child(line);
                }
            }
            Err(why) => column = column.child(text(format!("It couldn't be marked ({why}), so it'll be asked again.")).color(Color::Danger)),
        }
        column.into()
    }

    pub(crate) fn home(&self) -> bool {
        self.loaded && !self.courses.is_empty() && !self.list
    }

    fn next_up(&self) -> Option<(&Course, &Concept)> {
        let course = self.next_course(None)?;
        Some((course, &course.concepts[self.next_new(course)?]))
    }

    fn study_row(&self) -> Div {
        let (due, fit) = self.reviews();
        let next = self.next_up();
        let room = next.is_some_and(|(course, _)| self.room_for(course));
        let reviews = |n: usize| if n == 1 { "1 review".to_string() } else { format!("{n} reviews") };
        let go = match next {
            Some((course, concept)) if course.concept(&concept.id).is_some_and(|(at, _)| !self.lesson(course, at).1) => "Go on",
            _ => "Study",
        };
        let (said, about, action) = match (fit, next, room) {
            (0, Some((course, concept)), false) if due.is_empty() => (
                "Today's time is used ✓".to_string(),
                format!("Next is {} in {}.", concept.heading, course.outline.title),
                Some(button("Learn one anyway", "", format!("more:{}", course.folder), false)),
            ),
            (0, _, _) if due.len() > fit => ("Today's time is used ✓".to_string(), format!("{} more wait for another day.", reviews(due.len() - fit)), Some(button("Keep going", "", "review-more", false))),
            (0, None, _) => ("All learned ✓".to_string(), "Nothing is due, and nothing new is left.".to_string(), None),
            (0, Some((course, concept)), true) => (format!("Next: {}", concept.heading), course.outline.title.clone(), Some(button(go, "↵", "go", true))),
            (n, Some((course, concept)), true) => (format!("Next: {}", concept.heading), format!("{}, with {} mixed in", course.outline.title, reviews(n)), Some(button(go, "↵", "go", true))),
            (n, _, _) => (format!("{} to do", reviews(n)), "The likeliest forgotten first; then something new, if there's time.".to_string(), Some(button("Study", "↵", "go", true))),
        };
        let mut row = div().row().gap(16).center().child(div().grow().gap(2).child(text(said).size(18).bold()).child(text(about).size(12).color(Color::Muted)));
        if let Some(action) = action {
            row = row.child(action);
        }
        row
    }

    fn home_layout(&self) -> Node {
        let members: Vec<&Course> = self.courses.iter().collect();
        let today = self.today();
        let (sure, fading, lost, all) = crate::map::tally(&members, today);
        let key = |color: Color, hollow: bool, said: String| div().row().gap(4).center().child(text(if hollow { "○" } else { "●" }).color(color)).child(text(said).color(Color::Muted));
        let legend = div()
            .row()
            .gap(14)
            .center()
            .size(12)
            .child(key(Color::Success, false, format!("{sure} remembered")))
            .child(key(Color::Warning, false, format!("{fading} fading")))
            .child(key(Color::Danger, false, format!("{lost} slipping")))
            .child(key(Color::Accent, true, "next".into()))
            .child(key(Color::Dim, true, format!("{} to learn", all - sure - fading - lost)))
            .child(div().grow());
        let troubled = self.courses.iter().filter(|course| !self.problems_of(course).is_empty()).count();
        let mut tools = div().row().gap(10).center().child(legend);
        if troubled > 0 {
            let said = if troubled == 1 { "1 course has problems".to_string() } else { format!("{troubled} courses have problems") };
            tools = tools.child(div().pad(6, 2).round(4).hover(Color::Surface).press("list").child(text(said).size(12).color(Color::Warning)));
        }
        tools = tools.child(button("Courses", "", "list", false));
        let top = div().gap(10).pad(20, 12).rule(Color::Border).child(self.study_row()).child(self.time_row()).child(tools);
        let hint = div().pad(20, 6).child(text("Drag to move, scroll to zoom; over a concept, what it builds on and leads to light up. Click one to read its slide, and learn or practise it.").size(11).color(Color::Dim));
        let graph = crate::map::graph("all", &members, today);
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
            .size(13)
            .child(div().pad(6, 2).round(4).hover(Color::Surface).press("desk").child(text("‹ Map").color(Color::Muted)))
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
                    true => bar.child(button("Back to the map", "Esc", "close", false)).child(button("Learn this slide", "", learn, true)),
                    false => bar.child(button("Practise this slide", "", learn, false)).child(button("Back to the map", "↵", "close", true)),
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
        let mut page = vec![label(&said), text(&concept.heading).size(24).bold().into(), taught(course, &concept.slide)];
        if !concept.cites.is_empty() {
            let refs = concept.cites.iter().map(|cite| text(course.reference(cite)).size(12).color(Color::Dim).into());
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
        let hint = div().pad(28, 0).child(text(self.hint()).size(12).color(Color::Dim));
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
            None if errors > 0 => bar.child(text(format!("{errors} Typst {}", if errors == 1 { "error" } else { "errors" })).size(12).color(Color::Danger).grow()),
            None => bar.child(div().grow()),
        };
        let waiting = self.grader.jobs().len();
        if waiting > 0 {
            bar = bar.child(text(format!("Marking {waiting}…")).size(12).color(Color::Dim));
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
            Some(_) => actions.extend([action("ask", "Ask about this in chat", "⌘/"), action("desk", "Back to the map", "Esc")]),
        }
        let due = self.due();
        let status = (due > 0).then(|| text(format!("{due} to review")).size(12).color(Color::Accent).into());
        Presence { actions, status, ..Presence::default() }
    }
}

/// A course on the desk: how far it's got, and what's next in it.
/// `next` is the next new concept, and whether its slide's been read.
/// A group's heading: its name, how far through its courses the user is, and whether all of them
/// are shown or, folded, none.
fn group_row(group: &str, members: &[&Course], folded: bool) -> Div {
    let seen: usize = members.iter().map(|course| course.concepts_seen()).sum();
    let all: usize = members.iter().map(|course| course.concepts.len()).sum();
    let done = members.iter().filter(|course| !course.concepts.is_empty() && course.concepts_seen() == course.concepts.len()).count();
    let filled = (160 * seen).checked_div(all).unwrap_or(0) as u16;
    let progress = div().row().width(160).fill(Color::Border).round(2).child(div().width(filled.max(1)).pad(0, 2).round(2).fill(Color::Accent));
    let said = format!("{done} of {} courses · {seen} of {all} concepts", members.len());
    let about = div().grow().gap(4).child(text(group).size(18).bold()).child(div().row().gap(10).center().child(progress).child(text(said).size(12).color(Color::Dim)));
    let toggle = if folded { format!("Show its {} courses", members.len()) } else { "Fold".to_string() };
    div().row().gap(16).center().pad(4, 8).child(about).child(button(&toggle, "", format!("group:{group}"), false))
}

fn course_row(course: &Course, problems: &[String], next: Option<(&Concept, bool)>, room: bool, today: i64) -> Div {
    let (seen, all) = (course.concepts_seen(), course.concepts.len());
    let filled = (160 * seen).checked_div(all).unwrap_or(0) as u16;
    let progress = div().row().width(160).fill(Color::Border).round(2).child(div().width(filled.max(1)).pad(0, 2).round(2).fill(Color::Accent));
    let mut about = div().grow().gap(4).child(text(&course.outline.title).size(16).bold());
    if !course.outline.about.is_empty() {
        about = about.child(text(&course.outline.about).size(12).color(Color::Muted));
    }
    about = about.child(div().row().gap(10).center().child(progress).child(text(format!("{seen} of {all} concepts")).size(12).color(Color::Dim)));
    let learning = course.learning(today).len();
    let action = match (learning, next) {
        (1.., _) | (0, Some((_, true))) => Some(button("Go on", "", format!("study:{}", course.folder), true)),
        (0, Some((concept, false))) if room => Some(button(&format!("Learn {}", concept.heading), "", format!("study:{}", course.folder), false)),
        (0, Some(_)) => Some(button("Learn one anyway", "", format!("more:{}", course.folder), false)),
        (0, None) => None,
    };
    let mut row = div().row().gap(16).center().pad(20, 14).round(10).border(Color::Border).child(about);
    if let Some(action) = action {
        row = row.child(action);
    }
    let mut column = div().gap(6).child(row);
    if !problems.is_empty() {
        let shown: Vec<&str> = problems.iter().take(3).map(String::as_str).collect();
        let more = problems.len().saturating_sub(3);
        let said = if more > 0 { format!("{} (and {more} more)", shown.join(" · ")) } else { shown.join(" · ") };
        column = column.child(div().pad(20, 0).child(text(said).size(12).color(Color::Warning)));
    }
    column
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
        said.push(text(course.reference(cite)).size(12).color(Color::Dim).into());
    }
    said
}
