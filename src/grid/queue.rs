//! The thumbnail request list: the newest wish list wins, the front is served first.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;

/// One thumbnail to produce: a file at one size tier.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Job {
    pub path: PathBuf,
    /// Long side in pixels (one of `layout::TIERS`).
    pub tier: u32,
    /// How many times the grid was told the file changed when it asked. A result of an
    /// older generation is thrown away (it may show the file as it was).
    pub generation: u32,
}

#[derive(Default)]
pub struct JobQueue {
    pending: VecDeque<Job>,
    /// Being generated right now.
    running: HashSet<Job>,
    /// Finished, but the UI has not collected the result yet.
    uncollected: HashSet<Job>,
}

impl JobQueue {
    /// Replaces the waiting jobs with `wanted` (most important first). Jobs that were
    /// waiting but are not wanted any more are dropped: that is the cheap "cancel" when
    /// the user scrolls away. Running and finished-but-uncollected jobs are not queued again.
    pub fn replace(&mut self, wanted: Vec<Job>) {
        self.pending.clear();
        let mut seen = HashSet::new();
        for job in wanted {
            if !self.running.contains(&job)
                && !self.uncollected.contains(&job)
                && seen.insert(job.clone())
            {
                self.pending.push_back(job);
            }
        }
    }

    /// Takes the most important waiting job and marks it as running.
    pub fn next(&mut self) -> Option<Job> {
        let job = self.pending.pop_front()?;
        self.running.insert(job.clone());
        Some(job)
    }

    /// The job is done; its result waits for `collected`.
    pub fn finished(&mut self, job: &Job) {
        self.running.remove(job);
        self.uncollected.insert(job.clone());
    }

    /// The UI took the result of `job`.
    pub fn collected(&mut self, job: &Job) {
        self.uncollected.remove(job);
    }

    /// Waiting + running jobs.
    #[cfg(test)]
    pub fn outstanding(&self) -> usize {
        self.pending.len() + self.running.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(name: &str) -> Job {
        Job {
            path: PathBuf::from(name),
            tier: 192,
            generation: 0,
        }
    }

    #[test]
    fn a_newer_generation_is_asked_while_the_old_one_runs() {
        let mut q = JobQueue::default();
        q.replace(vec![job("a")]);
        let old = q.next().unwrap();
        let newer = Job {
            generation: 1,
            ..job("a")
        };
        q.replace(vec![newer.clone()]);
        assert_eq!(q.next(), Some(newer), "the file changed: made again");
        q.finished(&old);
        q.collected(&old);
        assert_eq!(q.next(), None);
    }

    #[test]
    fn served_in_the_order_given_without_duplicates() {
        let mut q = JobQueue::default();
        q.replace(vec![job("a"), job("b"), job("a"), job("c")]);
        assert_eq!(q.outstanding(), 3);
        assert_eq!(q.next(), Some(job("a")));
        assert_eq!(q.next(), Some(job("b")));
        assert_eq!(q.next(), Some(job("c")));
        assert_eq!(q.next(), None);
    }

    #[test]
    fn a_new_list_reorders_and_drops_the_stale_ones() {
        let mut q = JobQueue::default();
        q.replace(vec![job("a"), job("b"), job("c")]);
        assert_eq!(q.next(), Some(job("a")));
        // the user scrolled: "c" and "d" are visible now, "b" is not wanted any more
        q.replace(vec![job("d"), job("c"), job("a")]);
        assert_eq!(q.next(), Some(job("d")));
        assert_eq!(q.next(), Some(job("c")));
        assert_eq!(q.next(), None, "a is running, b was dropped");
    }

    #[test]
    fn finished_jobs_are_not_asked_again_until_collected() {
        let mut q = JobQueue::default();
        q.replace(vec![job("a")]);
        let a = q.next().unwrap();
        q.finished(&a);
        q.replace(vec![job("a")]);
        assert_eq!(q.next(), None, "result not collected yet");
        q.collected(&a);
        q.replace(vec![job("a")]);
        assert_eq!(q.next(), Some(job("a")));
        assert_eq!(q.outstanding(), 1);
    }

    #[test]
    fn same_file_at_another_tier_is_another_job() {
        let mut q = JobQueue::default();
        let mut big = job("a");
        big.tier = 384;
        q.replace(vec![job("a"), big.clone()]);
        assert_eq!(q.outstanding(), 2);
        assert_eq!(q.next(), Some(job("a")));
        assert_eq!(q.next(), Some(big));
    }
}
