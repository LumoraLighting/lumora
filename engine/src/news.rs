//! Tells clients what has changed, so that they need not ask all the time.
//!
//! After a frame the main loop puts a [`Snapshot`] on the [`Board`], if anybody
//! follows. That only costs it a few pointers. Each follower has a thread of its
//! own that compares the latest snapshot with what its client knows and sends
//! the difference. One that is slow skips what it missed, and holds up nobody.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::effects::SPEED_UNIT;
use crate::shown::Shown;
use crate::wire::{Follow, List, Look, News, RigUnit, Topic};

/// No client gets news more often than this, in milliseconds.
const SHORTEST: u32 = 25;
/// How long a follower waits before it looks whether its client is still there.
const LOOK_UP: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct Snapshot {
    pub now_us: i64,
    pub look: Arc<Look>,
    pub values: Shown,
    pub rig: Arc<Vec<RigUnit>>,
    pub lists: Arc<Vec<List>>,
}

#[derive(Default)]
pub struct Board {
    followers: AtomicUsize,
    /// How many there have been, and the latest.
    latest: Mutex<(u64, Option<Snapshot>)>,
    new: Condvar,
}

impl Board {
    pub fn is_followed(&self) -> bool {
        self.followers.load(Ordering::SeqCst) > 0
    }

    fn latest(&self) -> MutexGuard<'_, (u64, Option<Snapshot>)> {
        self.latest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn put(&self, snapshot: Snapshot) {
        let mut latest = self.latest();
        latest.0 += 1;
        latest.1 = Some(snapshot);
        drop(latest);
        self.new.notify_all();
    }

    /// The latest one after number `seen`, if there is one before long.
    fn after(&self, seen: u64) -> (u64, Option<Snapshot>) {
        let latest = self.latest();
        let wait = self
            .new
            .wait_timeout_while(latest, LOOK_UP, |(count, _)| *count <= seen);
        let (latest, _) = wait.unwrap_or_else(PoisonError::into_inner);
        match latest.0 > seen {
            true => latest.clone(),
            false => (seen, None),
        }
    }

    /// Send what `follow` asks for until `is_on` says no or `say` fails. It starts
    /// with everything.
    pub fn follow(&self, follow: &Follow, is_on: impl Fn() -> bool, say: impl Fn(News) -> bool) {
        let mut seen = self.latest().0;
        self.followers.fetch_add(1, Ordering::SeqCst);
        let every = Duration::from_millis(u64::from(follow.every_ms.max(SHORTEST)));
        let mut last: Option<Snapshot> = None;
        while is_on() {
            let start = Instant::now();
            let (count, Some(mut now)) = self.after(seen) else {
                continue;
            };
            seen = count;
            let told = |topic: &Topic| {
                let news = news(topic, last.as_ref(), &now);
                news.is_none_or(|n| is_on() && say(n))
            };
            if !follow.topics.iter().all(told) {
                break;
            }
            if let Some(last) = last.as_ref().filter(|l| same_look(l, &now)) {
                // Count on from what was told, or small differences would add up.
                now.look = Arc::new(foretell(last, now.now_us));
            }
            last = Some(now);
            std::thread::sleep(every.saturating_sub(start.elapsed()));
        }
        self.followers.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the client can work out by itself: the beat and the time until the next
/// cue go on.
fn foretell(last: &Snapshot, now_us: i64) -> Look {
    let mut look = Look::clone(&last.look);
    if look.paused {
        return look;
    }
    let since = now_us - last.now_us;
    let beats = |tempo| since as f64 / 60e6 * f64::from(tempo) / SPEED_UNIT;
    look.beat += beats(look.tempo);
    for master in &mut look.speed_masters {
        master.beat += beats(master.tempo);
    }
    let lefts = look.lists.iter_mut().map(|l| &mut l.follow_left_us);
    for left in lefts.chain([&mut look.follow_left_us]).flatten() {
        *left -= since;
    }
    look
}

fn same_look(last: &Snapshot, now: &Snapshot) -> bool {
    let mut told = foretell(last, now.now_us);
    let near = |a: Option<i64>, b: Option<i64>| match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() < 20_000,
        (a, b) => a == b,
    };
    let look = &now.look;
    let lists = told.lists.iter_mut().zip(&look.lists);
    for (told, now) in lists {
        if near(told.follow_left_us, now.follow_left_us) {
            told.follow_left_us = now.follow_left_us;
        }
    }
    if near(told.follow_left_us, look.follow_left_us) {
        told.follow_left_us = look.follow_left_us;
    }
    if (told.beat - look.beat).abs() < 0.02 {
        told.beat = look.beat;
    }
    for (told, now) in told.speed_masters.iter_mut().zip(&look.speed_masters) {
        if (told.beat - now.beat).abs() < 0.02 {
            told.beat = now.beat;
        }
    }
    told == **look
}

/// What is new about the topic.
fn news(topic: &Topic, last: Option<&Snapshot>, now: &Snapshot) -> Option<News> {
    fn is_new<T: PartialEq>(last: Option<&Arc<T>>, now: &Arc<T>) -> bool {
        last.is_none_or(|l| !Arc::ptr_eq(l, now) && l != now)
    }
    match topic {
        Topic::Look => {
            let same = last.is_some_and(|l| same_look(l, now));
            (!same).then(|| News::Look(Look::clone(&now.look)))
        }
        Topic::Values => difference(last.map(|l| &l.values), &now.values),
        Topic::Rig => is_new(last.map(|l| &l.rig), &now.rig).then(|| News::Rig(now.rig.to_vec())),
        Topic::Lists => {
            let new = is_new(last.map(|l| &l.lists), &now.lists);
            new.then(|| News::Lists(now.lists.to_vec()))
        }
    }
}

fn difference(last: Option<&Shown>, now: &Shown) -> Option<News> {
    let Some(last) = last else {
        return Some(News::Values {
            whole: true,
            set: now.to_values(),
            gone: Vec::new(),
        });
    };
    let (set, gone) = now.since(last);
    let whole = false;
    (!set.is_empty() || !gone.is_empty()).then_some(News::Values { whole, set, gone })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shown::Names;
    use crate::wire::SpeedMaster;

    fn snapshot(now_us: i64, look: Look, values: &[(&str, u16)]) -> Snapshot {
        let attributes = values.iter().map(|(a, _)| a.to_string()).collect();
        let names = Names::new([("one".to_string(), Arc::new(attributes))].into_iter());
        let values = values.iter().map(|(_, v)| Some(*v)).collect();
        Snapshot {
            now_us,
            look: Arc::new(look),
            values: Shown::new(Arc::new(names), values),
            rig: Arc::default(),
            lists: Arc::default(),
        }
    }

    #[test]
    fn only_what_nobody_could_know_is_told() {
        let look = |beat, left, paused| Look {
            tempo: 12_000,
            beat,
            speed_masters: vec![SpeedMaster {
                tempo: 12_000,
                beat,
                ..SpeedMaster::default()
            }],
            paused,
            follow_left_us: Some(left),
            ..Look::default()
        };
        let first = snapshot(0, look(0.0, 5_000_000, false), &[]);
        let told = |now: &Snapshot| news(&Topic::Look, Some(&first), now).is_some();
        // Two beats in a second, and the cue is a second closer.
        assert!(!told(&snapshot(
            1_000_000,
            look(2.0, 4_000_000, false),
            &[]
        )));
        assert!(told(&snapshot(1_000_000, look(1.5, 4_000_000, false), &[])));
        assert!(told(&snapshot(1_000_000, look(2.0, 5_000_000, false), &[])));
        assert!(told(&snapshot(1_000_000, look(2.0, 4_000_000, true), &[])));
    }

    #[test]
    fn values_come_as_differences() {
        let a = snapshot(0, Look::default(), &[("cyan", 1), ("dimmer", 2)]);
        let b = snapshot(1, Look::default(), &[("dimmer", 3), ("zoom", 4)]);
        let topic = Topic::Values;
        let Some(News::Values { whole, set, gone }) = news(&topic, None, &a) else {
            panic!()
        };
        assert!(whole && set == a.values.to_values() && gone.is_empty());
        let Some(News::Values { whole, set, gone }) = news(&topic, Some(&a), &b) else {
            panic!()
        };
        assert!(!whole && set == b.values.to_values());
        assert_eq!(gone, [("one".to_string(), "cyan".to_string())]);
        assert_eq!(news(&topic, Some(&b), &b), None);
        assert_eq!(news(&Topic::Rig, Some(&a), &b), None);
    }
}
