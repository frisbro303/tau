//! Background jobs: watched as they change (`shell.jobs`), each told the model when it ends, and
//! listed in a panel, its output shown, to kill.

use tau_protocol::calls::shell::{JobShown, Watch};
use tau_protocol::calls::{self, Told};
use tau_protocol::{Cmd, Error};
use tau_sdk::tasks::{self, Stream, Task, then};

use crate::items::Item;
use crate::{Chat, JOBS, JOBS_EVERY, text};

impl Chat {
    /// Its jobs, as they are now.
    fn jobs_changed(&mut self, jobs: Vec<JobShown>, out: &mut Vec<Cmd>) {
        {
            self.jobs = jobs.iter().filter(|job| job.ended.is_none()).count();
            let ended: Vec<JobShown> =
                jobs.iter().filter(|job| job.ended.is_some() && self.jobs_seen.iter().any(|seen| seen.id == job.id && seen.ended.is_none())).cloned().collect();
            if self.job_list.is_some() {
                self.job_list = Some(jobs.clone());
            }
            self.jobs_seen = jobs;
            for job in ended {
                self.job_finished(job.id, job.ended.unwrap_or_default(), &job.command, out);
            }
        }
    }

    pub(crate) fn toggle_jobs(&mut self, out: &mut Vec<Cmd>) {
        match self.job_list.take() {
            Some(_) => self.job_output = None,
            None => {
                self.job_list = Some(self.jobs_seen.clone());
                out.push(Cmd::Wake { after: JOBS_EVERY, tag: JOBS.into() });
            }
        }
    }

    pub(crate) fn jobs_ticked(&mut self, out: &mut Vec<Cmd>) {
        if self.job_list.is_none() {
            return;
        }
        if let Some((id, _)) = self.job_output {
            self.job_output(id);
        }
        out.push(Cmd::Wake { after: JOBS_EVERY, tag: JOBS.into() });
    }

    pub(crate) fn job_pressed(&mut self, what: &str) {
        let (what, id) = what.split_once(':').unwrap_or((what, ""));
        let id = id.parse::<u64>().ok();
        match (what, id) {
            ("jobs-close", _) => {
                (self.job_list, self.job_output) = (None, None);
            }
            ("jobs-kill-all", _) => {
                let running: Vec<u64> = self.jobs_seen.iter().filter(|job| job.ended.is_none()).map(|job| job.id).collect();
                for id in running {
                    self.kill(id);
                }
            }
            ("job-kill", Some(id)) => self.kill(id),
            ("job-output", Some(id)) => match self.job_output.as_ref().is_some_and(|(shown, _)| *shown == id) {
                true => self.job_output = None,
                false => {
                    self.job_output = Some((id, String::new()));
                    self.job_output(id);
                }
            },
            _ => {}
        }
    }

    pub(crate) fn kill(&mut self, id: u64) {
        self.using(calls::shell::Jobs { action: calls::shell::Action::Kill, id: Some(id) }, |_, _, _| {}).detach();
    }

    /// The end of job `id`'s output, for the panel, if it still shows it.
    pub(crate) fn job_output(&mut self, id: u64) {
        let said = move |chat: &mut Chat, said: Result<Told, Error>, _: &mut Vec<Cmd>| {
            let said = text(&said);
            if let Some((shown, shows)) = &mut chat.job_output
                && *shown == id
            {
                *shows = said.split_once('\n').map_or(String::new(), |(_, rest)| rest.to_string());
            }
        };
        self.using(calls::shell::Jobs { action: calls::shell::Action::Output, id: Some(id) }, said).detach();
    }

    fn job_finished(&mut self, id: u64, ended: String, command: &str, out: &mut Vec<Cmd>) {
        let command = command.lines().next().unwrap_or_default();
        self.push(Item::Note(format!("Background job {id} finished ({ended}): {command}")));
        // Idle, the model hears of it now; working, at its next step.
        if !self.working {
            self.start_turn(String::new(), out);
        }
    }
}

/// Its jobs, watched: each time they change, told the chat.
pub(crate) fn watch(mut jobs: Stream<Watch>) -> Task {
    let next = async move {
        let changed = jobs.next_part().await;
        (changed, jobs)
    };
    tasks::spawn(
        next,
        then(|chat: &mut Chat, (changed, jobs): (Option<Result<Vec<JobShown>, Error>>, Stream<Watch>), out: &mut Vec<Cmd>| {
            let Some(changed) = changed else { return };
            if let Ok(changed) = changed {
                chat.jobs_changed(changed, out);
            }
            chat.watching = Some(watch(jobs));
        }),
    )
}
