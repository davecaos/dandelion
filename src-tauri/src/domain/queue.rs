use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

/// How long a download may receive nothing before it leaves its place to another one.
const STALLED_AFTER: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Activity {
    Waiting,
    /// Running, but receiving nothing.
    Idle,
    Receiving,
}

/// Decides which of the unfinished downloads run.
#[derive(Default)]
pub struct Queue {
    last_received: HashMap<String, Instant>,
}

impl Queue {
    /// Takes the downloads from the highest priority to the lowest, and returns the ones that may
    /// run. A stalled one goes on, because it can still find peers, but it does not take a place.
    pub fn choose(
        &mut self,
        downloads: Vec<(String, Activity)>,
        max_downloads: Option<NonZeroU32>,
        now: Instant,
    ) -> HashSet<String> {
        let mut free_places = max_downloads.map_or(u32::MAX, NonZeroU32::get);
        let mut last_received = HashMap::new();
        let mut chosen = HashSet::new();
        for (info_hash, activity) in downloads {
            let last = match activity {
                Activity::Idle => *self.last_received.get(&info_hash).unwrap_or(&now),
                Activity::Waiting | Activity::Receiving => now,
            };
            let stalled = now.duration_since(last) >= STALLED_AFTER;
            if !stalled {
                if free_places == 0 {
                    continue;
                }
                free_places -= 1;
            }
            last_received.insert(info_hash.clone(), last);
            chosen.insert(info_hash);
        }
        self.last_received = last_received;
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::Activity::*;
    use super::*;

    /// Runs the queue as the session would: a chosen download that was waiting is idle next time.
    struct Clock {
        queue: Queue,
        now: Instant,
    }

    impl Clock {
        fn new() -> Self {
            Self {
                queue: Queue::default(),
                now: Instant::now(),
            }
        }

        fn wait(&mut self, seconds: u64) {
            self.now += Duration::from_secs(seconds);
        }

        fn choose(&mut self, downloads: &[(&str, Activity)], max: u32) -> Vec<String> {
            let downloads = downloads
                .iter()
                .map(|&(info_hash, activity)| (info_hash.to_owned(), activity))
                .collect();
            let chosen = self.queue.choose(downloads, NonZeroU32::new(max), self.now);
            let mut chosen: Vec<_> = chosen.into_iter().collect();
            chosen.sort();
            chosen
        }
    }

    #[test]
    fn runs_the_downloads_at_the_top() {
        let mut clock = Clock::new();
        let waiting = [("c", Waiting), ("a", Waiting), ("b", Waiting)];

        assert_eq!(clock.choose(&waiting, 2), ["a", "c"]);
    }

    #[test]
    fn stops_the_lowest_one_when_another_moves_above_it() {
        let mut clock = Clock::new();
        clock.choose(&[("a", Receiving), ("b", Receiving), ("c", Waiting)], 2);

        let moved = [("c", Waiting), ("a", Receiving), ("b", Receiving)];

        assert_eq!(clock.choose(&moved, 2), ["a", "c"]);
    }

    #[test]
    fn runs_every_download_when_there_is_no_limit() {
        let mut clock = Clock::new();

        assert_eq!(
            clock.choose(&[("a", Waiting), ("b", Waiting)], 0),
            ["a", "b"]
        );
    }

    #[test]
    fn a_stalled_download_goes_on_without_taking_a_place() {
        let mut clock = Clock::new();
        clock.choose(&[("a", Waiting), ("b", Waiting), ("c", Waiting)], 1);
        let idle = [("a", Idle), ("b", Waiting), ("c", Waiting)];

        clock.wait(59);
        assert_eq!(clock.choose(&idle, 1), ["a"]);
        clock.wait(1);
        assert_eq!(clock.choose(&idle, 1), ["a", "b"]);
    }

    #[test]
    fn a_download_takes_its_place_back_when_it_receives_again() {
        let mut clock = Clock::new();
        clock.choose(&[("a", Waiting), ("b", Waiting)], 1);
        clock.wait(60);
        clock.choose(&[("a", Idle), ("b", Waiting)], 1);

        assert_eq!(
            clock.choose(&[("a", Receiving), ("b", Receiving)], 1),
            ["a"]
        );
    }

    #[test]
    fn a_download_that_starts_again_has_time_to_find_peers() {
        let mut clock = Clock::new();
        clock.choose(&[("a", Waiting)], 1);
        clock.wait(120);
        clock.choose(&[("b", Receiving), ("a", Waiting)], 1);

        clock.choose(&[("a", Waiting), ("b", Receiving)], 1);
        clock.wait(1);
        assert_eq!(clock.choose(&[("a", Idle), ("b", Waiting)], 1), ["a"]);
    }
}
