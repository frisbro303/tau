//! What's likely typed next, as its plugin marks it (`Look::Ghost`): shown grey at its place
//! while the cursor's there. Asking for it, and taking it, are the plugin's.

use tau_protocol::{Color, Look, Mark, MarkStyle};

use super::Editor;

impl Editor {
    /// `mark` as it's drawn now: a ghost only at the cursor, grey.
    pub(super) fn shown(&self, mark: &Mark) -> Option<Mark> {
        match &mark.look {
            Look::Ghost { text } => (mark.from == self.cursor() && self.selected.is_empty() && mark.from <= self.text.len()).then(|| Mark {
                look: Look::Show { text: text.clone(), style: MarkStyle { color: Some(Color::Dim), ..MarkStyle::default() } },
                ..mark.clone()
            }),
            _ => Some(mark.clone()),
        }
    }
}
