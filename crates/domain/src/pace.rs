use std::collections::VecDeque;
use std::time::Duration;

/// How much of the recent past tells the speed of now.
const WINDOW: Duration = Duration::from_secs(600);
/// Less than this says nothing about the rest.
const LEAST: Duration = Duration::from_secs(10);
const SAMPLE: Duration = Duration::from_secs(1);
/// Below this many finished items their pace is chance.
const FEW: u64 = 20;

/// The work at one moment. Bytes count once for each time they travel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Load {
    /// Queued and running.
    pub open: u64,
    pub open_bytes: u64,
    pub running_bytes: u64,
    pub paused: u64,
    pub paused_bytes: u64,
    /// Everything that went well so far.
    pub finished: u64,
    /// Everything that stopped with a problem so far.
    pub stopped: u64,
    /// Bytes sent and received since the program started.
    pub moved: u64,
    /// What the last item still waits for, when nothing is left to move.
    pub wait: Duration,
}

/// Work from its start until nothing was left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub took: Duration,
    pub items: u64,
    /// Those that stopped with a problem.
    pub stopped: u64,
}

struct Current {
    /// Without the time in which everything was paused.
    worked: Duration,
    seen: Duration,
    before: Load,
    items: u64,
    stopped: u64,
    closed: u64,
    closed_bytes: u64,
    /// Moved bytes that belong to closed items.
    credited: u64,
    done: u64,
    left_bytes: u64,
    /// Time worked, bytes done and items closed.
    samples: VecDeque<(Duration, u64, u64)>,
}

/// Measures how long the transfers take and predicts how long they still need.
#[derive(Default)]
pub struct Pace {
    current: Option<Current>,
    last: Option<Run>,
}

impl Pace {
    /// `now` is any clock that only goes forward.
    pub fn observe(&mut self, now: Duration, load: Load) {
        let Some(run) = &mut self.current else {
            if load.open > 0 {
                self.last = None;
                self.current = Some(Current {
                    worked: Duration::ZERO,
                    seen: now,
                    before: load,
                    items: 0,
                    stopped: 0,
                    closed: 0,
                    closed_bytes: 0,
                    credited: load.moved,
                    done: 0,
                    left_bytes: load.open_bytes,
                    samples: VecDeque::from([(Duration::ZERO, 0, 0)]),
                });
            }
            return;
        };
        if run.before.open > 0 {
            run.worked += now.saturating_sub(run.seen);
        }
        run.seen = now;
        let before = std::mem::replace(&mut run.before, load);
        run.items += load.finished.saturating_sub(before.finished);
        run.stopped += load.stopped.saturating_sub(before.stopped);
        run.closed += (before.open + before.paused).saturating_sub(load.open + load.paused);
        let closed = (before.open_bytes + before.paused_bytes).saturating_sub(load.open_bytes + load.paused_bytes);
        run.closed_bytes += closed;
        // Items that needed no traffic leave nothing to count twice.
        run.credited = (run.credited + closed).min(load.moved);
        let underway = (load.moved - run.credited).min(load.running_bytes);
        run.done = run.done.max(run.closed_bytes + underway);
        run.left_bytes = load.open_bytes.saturating_sub(underway);
        if load.open + load.paused == 0 {
            self.last = Some(Run { took: run.worked, items: run.items, stopped: run.stopped }).filter(|run| run.items + run.stopped > 0);
            self.current = None;
            return;
        }
        if run.samples.back().is_none_or(|(at, ..)| run.worked >= *at + SAMPLE) {
            run.samples.push_back((run.worked, run.done, run.closed));
        }
        while run.samples.get(1).is_some_and(|(at, ..)| *at + WINDOW <= run.worked) {
            run.samples.pop_front();
        }
    }

    /// Time worked since the transfers started.
    pub fn elapsed(&self) -> Option<Duration> {
        self.current.as_ref().map(|run| run.worked)
    }

    /// `None` while there is too little to tell from, or everything is paused.
    pub fn left(&self) -> Option<Duration> {
        let run = self.current.as_ref().filter(|run| run.before.open > 0)?;
        let (from, bytes, closed) = *run.samples.front()?;
        let spent = run.worked.saturating_sub(from);
        if spent < LEAST {
            return None;
        }
        let needs = |left: u64, done: u64| (done > 0).then_some(spent.as_secs_f64() * left as f64 / done as f64);
        let closed = run.closed - closed;
        let by_items = needs(run.before.open, closed).filter(|_| closed >= FEW);
        // Many small files take longer than their bytes say.
        let seconds = needs(run.left_bytes, run.done - bytes).into_iter().chain(by_items).reduce(f64::max)?;
        // A stalled connection would predict years.
        Duration::try_from_secs_f64(seconds).ok().filter(|left| left.as_secs() < 100 * 86_400).map(|left| left + run.before.wait)
    }

    /// The last work that ended, until the next begins.
    pub fn last(&self) -> Option<Run> {
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn at(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    /// Files of 10 MB, one after another, 1 MB each second.
    fn steady(second: u64, files: u64) -> Load {
        let gone = (second / 10).min(files);
        let open = files - gone;
        Load {
            open,
            open_bytes: open * 10 * MB,
            running_bytes: open.min(1) * 10 * MB,
            finished: gone,
            moved: second.min(files * 10) * MB,
            ..Default::default()
        }
    }

    #[test]
    fn a_steady_queue_is_predicted_and_timed() {
        let mut pace = Pace::default();
        assert_eq!((pace.elapsed(), pace.left(), pace.last()), (None, None, None));
        for second in 0..1000 {
            pace.observe(at(second + 7), steady(second, 100));
            assert_eq!(pace.elapsed(), Some(at(second)));
            match pace.left() {
                None => assert!(second < 10, "{second}"),
                Some(left) => {
                    let off = left.as_secs_f64() - (1000 - second) as f64;
                    assert!(off.abs() <= 60., "after {second} s: {left:?}");
                }
            }
        }
        pace.observe(at(1007), steady(1000, 100));
        assert_eq!(pace.last(), Some(Run { took: at(1000), items: 100, stopped: 0 }));
        assert_eq!((pace.elapsed(), pace.left()), (None, None));
    }

    #[test]
    fn one_large_file_is_predicted_before_it_ends() {
        let mut pace = Pace::default();
        let load =
            |second: u64| Load { open: 1, open_bytes: 1000 * MB, running_bytes: 1000 * MB, moved: 5 * MB * second, ..Load::default() };
        (0..=100).for_each(|second| pace.observe(at(second), load(second)));
        assert_eq!(pace.left(), Some(at(100)));
    }

    #[test]
    fn problems_are_counted_apart_from_what_went_well() {
        let mut pace = Pace::default();
        let load = |open, finished, stopped| Load { open, finished, stopped, ..Load::default() };
        pace.observe(at(0), load(3, 50, 7));
        pace.observe(at(5), load(1, 51, 8));
        pace.observe(at(9), load(0, 51, 9));
        assert_eq!(pace.last(), Some(Run { took: at(9), items: 1, stopped: 2 }));
        pace.observe(at(10), load(1, 51, 9));
        pace.observe(at(11), load(0, 51, 9));
        assert_eq!(pace.last(), None, "cancelled ones are neither");
    }

    #[test]
    fn a_pause_stops_the_clock() {
        let mut pace = Pace::default();
        (0..=50).for_each(|second| pace.observe(at(second), steady(second, 10)));
        let load = steady(50, 10);
        let held = Load { open: 0, open_bytes: 0, running_bytes: 0, paused: load.open, paused_bytes: load.open_bytes, ..load };
        (50..=5000).for_each(|second| pace.observe(at(second), held));
        assert_eq!((pace.elapsed(), pace.left()), (Some(at(50)), None));
        (50..=100).for_each(|second| pace.observe(at(second + 4950), steady(second, 10)));
        assert_eq!(pace.last(), Some(Run { took: at(100), items: 10, stopped: 0 }));
    }

    #[test]
    fn cancelled_work_took_no_time() {
        let mut pace = Pace::default();
        pace.observe(at(0), steady(0, 3));
        pace.observe(at(5), Load::default());
        assert_eq!((pace.elapsed(), pace.last()), (None, None));
    }

    #[test]
    fn small_files_go_by_their_number() {
        let mut pace = Pace::default();
        let load = |second: u64| Load { open: 1000 - second, open_bytes: 0, finished: second, ..Load::default() };
        (0..=100).for_each(|second| pace.observe(at(second), load(second)));
        assert_eq!(pace.left(), Some(at(900)));
    }

    #[test]
    fn a_stalled_connection_predicts_nothing() {
        let mut pace = Pace::default();
        (0..=2000).for_each(|second| pace.observe(at(second), steady(second.min(50), 100)));
        assert_eq!(pace.left(), None);
    }

    #[test]
    fn new_files_make_it_longer_and_the_last_check_counts() {
        let mut pace = Pace::default();
        (0..=100).for_each(|second| pace.observe(at(second), steady(second, 100)));
        let before = pace.left().unwrap();
        let more = steady(100, 100);
        pace.observe(at(101), Load { open: more.open + 90, open_bytes: more.open_bytes + 900 * MB, wait: at(120), ..more });
        assert!(pace.left().unwrap() > before + at(800), "{:?}", pace.left());
    }
}
