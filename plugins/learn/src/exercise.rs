use tau_protocol::{Effect, Frame, Heard, Node, Tone};

use crate::course::{Attempt, Card, Concept, Course, Kind, attempts_text};
use crate::grader::{self, Reply};
use crate::{Answering, Item, Learn, Study, button, edit, feedback, grade_buttons, hint, question, reference_answer, steps, text};

pub type Id = (String, String);

#[derive(Clone, Debug)]
pub struct Variant {
    pub card: Card,
    pub used: bool,
}

const AHEAD: usize = 2;

impl Learn {
    pub(crate) fn current_card(&self) -> Option<(&Course, &Concept, &Card, String)> {
        let Some(Item::Card(folder, key)) = self.study.as_ref()?.current.as_ref() else { return None };
        let course = self.course(folder)?;
        let (concept, card) = course.card(key)?;
        Some((course, concept, card, key.clone()))
    }

    pub(crate) fn kind(&self) -> Option<Kind> {
        self.current_card().map(|(_, _, card, _)| card.kind)
    }

    fn current_id(&self) -> Option<Id> {
        let (course, _, _, key) = self.current_card()?;
        Some((course.folder.clone(), key))
    }

    pub(crate) fn as_asked(&self, folder: &str, key: &str, card: &Card) -> Card {
        let current = self.study.as_ref().is_some_and(|study| study.current == Some(Item::Card(folder.into(), key.into())));
        if current && self.study.as_ref().is_some_and(|study| study.original) {
            return card.clone();
        }
        match self.variants.get(&(folder.to_string(), key.to_string())) {
            Some(variant) => variant.card.clone(),
            None => card.clone(),
        }
    }

    pub(crate) fn exercise(&self) -> Option<Card> {
        let (course, _, card, key) = self.current_card()?;
        Some(self.as_asked(&course.folder, &key, card))
    }

    pub(crate) fn fields_of(&mut self, field: &str) -> Option<&mut edit::Editing> {
        match field {
            "answer" => self.answer.as_mut(),
            _ => self.editing.as_mut(),
        }
    }

    pub(crate) fn keep_draft(&mut self) {
        let (Some(answer), Some((_, _, _, key))) = (&self.answer, self.current_card()) else { return };
        let text = answer.text("answer");
        self.drafts.insert(key, text);
    }

    fn needs_variant(&self, id: &Id) -> bool {
        let seen = self.course(&id.0).is_some_and(|course| course.states.contains_key(&id.1));
        seen && self.varier.unavailable.is_none() && !self.variants.get(id).is_some_and(|variant| !variant.used)
    }

    pub(crate) fn begin_exercise(&mut self) {
        let Some(id) = self.current_id() else { return };
        if self.needs_variant(&id) {
            if let Some(study) = &mut self.study {
                study.answering = Answering::Varying;
            }
            self.want_variant(id, true);
        } else {
            self.write(None);
        }
        self.look_ahead();
    }

    fn look_ahead(&mut self) {
        let Some(study) = &self.study else { return };
        let ahead: Vec<Id> = study
            .queue
            .iter()
            .filter_map(|item| match item {
                Item::Card(folder, key) => Some((folder.clone(), key.clone())),
                Item::Slide(..) => None,
            })
            .filter(|(folder, key)| self.course(folder).and_then(|course| course.card(key)).is_some_and(|(_, card)| card.kind != Kind::Recall))
            .take(AHEAD)
            .collect();
        for id in ahead {
            if self.needs_variant(&id) {
                self.want_variant(id, false);
            }
        }
    }

    fn want_variant(&mut self, id: Id, now: bool) {
        if self.varying.as_ref() == Some(&id) {
            return;
        }
        self.to_vary.retain(|wanted| *wanted != id);
        match now {
            true => self.to_vary.push_front(id),
            false => self.to_vary.push_back(id),
        }
        self.vary_next();
    }

    fn vary_next(&mut self) {
        if self.varier.running() {
            return;
        }
        while let Some(id) = self.to_vary.pop_front() {
            let Some(course) = self.course(&id.0) else { continue };
            let Some((concept, card)) = course.card(&id.1) else { continue };
            let mut before: Vec<String> = course.attempts.iter().filter(|attempt| attempt.card == id.1).filter_map(|attempt| attempt.q.clone()).collect();
            if let Some(variant) = self.variants.get(&id) {
                before.push(variant.card.q.clone());
            }
            before.dedup();
            let before: Vec<String> = before.into_iter().rev().take(4).collect();
            let prompt = grader::vary(concept, card, card.cite.as_ref().map(|cite| cite.quote.as_str()), &before);
            self.varying = Some(id);
            self.varier.ask(prompt, true, &mut self.later);
            return;
        }
    }

    pub(crate) fn heard_varier(&mut self, heard: Heard) {
        let Some(reply) = self.varier.heard(heard, &mut self.later) else {
            if self.varier.unavailable.is_some() {
                self.to_vary.clear();
                self.use_original();
            }
            return;
        };
        let Reply::Done(said) = reply else { return };
        let Some(id) = self.varying.take() else { return };
        let original = self.course(&id.0).and_then(|course| course.card(&id.1)).map(|(_, card)| card.clone());
        if let Some(new) = original.and_then(|card| grader::varied(&card, &said)) {
            self.variants.insert(id.clone(), Variant { card: new, used: false });
        }
        let waiting = self.current_id() == Some(id) && self.study.as_ref().is_some_and(|study| study.answering == Answering::Varying);
        if waiting {
            let fresh = self.current_id().and_then(|id| self.variants.get(&id)).is_some_and(|variant| !variant.used);
            match fresh {
                true => self.write(None),
                false => self.use_original(),
            }
        }
        self.vary_next();
    }

    pub(crate) fn use_original(&mut self) {
        let Some(study) = &mut self.study else { return };
        if study.answering == Answering::Varying {
            study.original = true;
            self.write(None);
        }
    }

    pub(crate) fn used(&mut self) {
        if let Some(id) = self.current_id()
            && let Some(variant) = self.variants.get_mut(&id)
            && !self.study.as_ref().is_some_and(|study| study.original)
        {
            variant.used = true;
        }
    }

    pub(crate) fn write(&mut self, text: Option<String>) {
        let Some((_, concept, _, key)) = self.current_card() else { return };
        let text = text.or_else(|| self.drafts.get(&key).cloned()).unwrap_or_default();
        let editing = edit::Editing::new(String::new(), concept.id.clone(), edit::Part::Answer, vec![("answer", text)]);
        self.answer = Some(editing);
        self.answer_open = false;
        if let Some(study) = &mut self.study {
            study.answering = Answering::Writing;
            study.revealed = false;
        }
    }

    pub(crate) fn next_step(&mut self) {
        let steps = self.exercise().map_or(0, |card| card.steps.len());
        if let Some(study) = &mut self.study
            && matches!(study.answering, Answering::Writing | Answering::Failed(_))
            && study.step < steps
        {
            study.step += 1;
        }
    }

    pub(crate) fn check(&mut self, out: &mut Vec<Effect>) {
        let Some(answer) = self.answer.as_ref().map(|answer| answer.text("answer")) else { return };
        if answer.trim().is_empty() {
            return;
        }
        let (Some((_, concept, _, _)), Some(card)) = (self.current_card(), self.exercise()) else { return };
        let (checks, hints) = self.study.as_ref().map_or((0, 0), |study| (study.checks, study.step));
        let prompt = match checks {
            0 => grader::prompt(concept, &card, card.cite.as_ref().map(|cite| cite.quote.as_str()), &answer, hints),
            _ => grader::revised(&answer),
        };
        self.keep_draft();
        self.answer = None;
        let Some(study) = &mut self.study else { return };
        study.answer = answer;
        match &self.grader.unavailable {
            Some(why) => study.answering = Answering::Failed(format!("The grader can't be reached: {why}")),
            None => {
                study.answering = Answering::Checking(String::new());
                self.grader.ask(prompt, checks == 0, out);
            }
        }
    }

    pub(crate) fn revise(&mut self) {
        let Some(study) = &self.study else { return };
        if matches!(study.answering, Answering::Checked(_) | Answering::Failed(_)) {
            let text = study.answer.clone();
            self.write(Some(text));
        }
    }

    pub(crate) fn give_up(&mut self) {
        self.keep_draft();
        self.answer = None;
        if let Some(study) = &mut self.study
            && !matches!(study.answering, Answering::Checking(_) | Answering::Varying)
        {
            study.answering = Answering::Not;
            study.revealed = true;
        }
    }

    pub(crate) fn heard_grader(&mut self, heard: Heard, now: u64, out: &mut Vec<Effect>) {
        let Some(reply) = self.grader.heard(heard, out) else { return };
        let (at, _) = self.wall(now);
        let key = self.current_card().map(|(_, _, card, key)| (key, card.q.clone()));
        let asked = self.exercise().map(|card| card.q);
        let Some(study) = &mut self.study else { return };
        if !matches!(study.answering, Answering::Checking(_)) {
            return;
        }
        match reply {
            Reply::Said(said) => study.answering = Answering::Checking(said),
            Reply::Failed(why) => study.answering = Answering::Failed(why),
            Reply::Done(said) => {
                let verdict = grader::read(&said);
                if verdict.verdict.is_empty() && verdict.feedback.is_empty() {
                    study.answering = Answering::Failed("The grader said nothing.".into());
                    return;
                }
                study.checks += 1;
                study.revealed = true;
                let (card, original) = key.unwrap_or_default();
                let q = asked.filter(|asked| *asked != original);
                let attempt = Attempt { card, at, q, answer: study.answer.clone(), feedback: said, grade: verdict.grade.map(|grade| grade as u8) };
                study.answering = Answering::Checked(verdict);
                if let Some(Item::Card(folder, _)) = &study.current
                    && let Some(course) = self.courses.iter_mut().find(|course| course.folder == *folder)
                {
                    course.attempts.push(attempt);
                    out.push(Effect::Write { path: format!("{}/answers.jsonl", course.folder), text: attempts_text(&course.attempts) });
                }
            }
        }
    }

    pub(crate) fn exercise_view(&self, course: &Course, concept: &Concept, card: &Card, study: &Study) -> (Node, &'static str, Vec<Node>) {
        let original = course.card(&format!("{}/{}", concept.id, card.id)).map(|(_, original)| original.q.clone());
        let new = original.is_some_and(|original| original != card.q);
        let topic = match new {
            true => format!("{} · a new version, written for this review", concept.title),
            false => concept.title.clone(),
        };
        let mut children = vec![hint(&topic)];
        if study.answering != Answering::Varying {
            children.push(question(card));
        }
        let yours = |children: &mut Vec<Node>| {
            children.push(hint("Your answer"));
            children.push(Node::Frame(Frame { children: vec![Node::Typst(study.answer.clone())], pad: (16, 8), rule: Some(Tone::Border), top: 4, ..Frame::default() }));
        };
        let hints = |children: &mut Vec<Node>| children.extend(steps(card, study.step));
        let (keys, buttons) = match &study.answering {
            Answering::Varying => {
                children.push(text("Writing a new version of this exercise, so it's the idea that's practised, not one answer…", Tone::Muted, true));
                ("o the original instead · Esc home", vec![button("Use the original", "original")])
            }
            Answering::Writing => {
                hints(&mut children);
                let said = match (&self.grader.unavailable, card.kind) {
                    (Some(why), _) => format!("The grader can't be reached ({why}): write anyway, then show the answer and grade yourself."),
                    (None, Kind::Problem) => "Work it out below, or on paper. Each step you show yourself is a hint, and the grader is told.".into(),
                    _ => "Explain it, or make the argument, in your own words below. It's checked against what was taught.".into(),
                };
                children.push(text(&said, Tone::Muted, true));
                let mut buttons = vec![];
                if study.step < card.steps.len() {
                    buttons.push(button("Next step", "step"));
                }
                buttons.extend([button("Show the answer", "reveal"), button("Check", "check")]);
                let keys = match study.step < card.steps.len() {
                    true => "⌘↵ check · ⌘. next step · Esc home",
                    false => "⌘↵ check · Esc home",
                };
                (keys, buttons)
            }
            Answering::Checking(said) => {
                hints(&mut children);
                yours(&mut children);
                children.push(feedback(&grader::read(said), true));
                ("Checking… · Esc home", vec![button("Home", "home")])
            }
            Answering::Failed(why) => {
                hints(&mut children);
                yours(&mut children);
                children.push(text(why, Tone::Danger, true));
                ("t try again · Space show the answer · Esc home", vec![button("Try again", "revise"), button("Show the answer", "reveal")])
            }
            Answering::Checked(verdict) => {
                yours(&mut children);
                children.push(feedback(verdict, false));
                children.extend(reference_answer(course, card, study.quote));
                let mut buttons = vec![button("Revise", "revise")];
                buttons.extend(grade_buttons(verdict.grade));
                ("Space take the grade suggested · 1–4 your own · t revise · s source", buttons)
            }
            Answering::Not => {
                if !study.answer.is_empty() {
                    yours(&mut children);
                }
                children.extend(reference_answer(course, card, study.quote));
                ("1 again · 2 hard · 3 good (Space) · 4 easy · s source · ← back", grade_buttons(None))
            }
        };
        (Node::Frame(Frame { children, pad: (24, 16), gap: 12, ..Frame::default() }), keys, buttons)
    }
}
