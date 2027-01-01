//! One place for each server that answers (`llm/lane.ts`): a server of the person does one thing after the
//! other. A dictation is always the next, and a meeting waits until the person is quiet. Where more than one
//! call can run, a meeting starts nothing beside a dictation.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::Notify;

#[derive(Default)]
pub struct Lanes(Mutex<HashMap<String, Arc<Lane>>>);

#[derive(Default)]
struct Lane {
    now: Mutex<Now>,
    changed: Notify,
}

#[derive(Default)]
struct Now {
    meetings: usize,
    dictations: usize,
    /// Dictations that wait.
    urgent: usize,
}

impl Lane {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The place is free again when this value goes, also after a cancel.
pub struct Place {
    lane: Arc<Lane>,
    urgent: bool,
}

impl Drop for Place {
    fn drop(&mut self) {
        {
            let mut now = self.lane.now();
            match self.urgent {
                true => now.dictations -= 1,
                false => now.meetings -= 1,
            }
        }
        self.lane.changed.notify_waiters();
    }
}

struct Urgent(Arc<Lane>);

impl Drop for Urgent {
    fn drop(&mut self) {
        self.0.now().urgent -= 1;
        self.0.changed.notify_waiters();
    }
}

impl Lanes {
    fn lane(&self, key: &str) -> Arc<Lane> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.entry(key.into()).or_default().clone()
    }

    /// For a dictation. `most`: how many calls this server takes at once.
    pub async fn urgent(&self, key: &str, most: usize) -> Place {
        let lane = self.lane(key);
        lane.now().urgent += 1;
        let _urgent = Urgent(lane.clone());
        loop {
            let mut changed = std::pin::pin!(lane.changed.notified());
            changed.as_mut().enable(); // before the look, so that no change is missed
            if Self::enter(&lane, most, true) {
                let lane = lane.clone();
                return Place { lane, urgent: true };
            }
            changed.await;
        }
    }

    /// For a meeting. `calm` ends when no dictation needs this Mac.
    pub async fn patient(&self, key: &str, most: usize, calm: impl AsyncFn()) -> Place {
        let lane = self.lane(key);
        loop {
            let mut changed = std::pin::pin!(lane.changed.notified());
            changed.as_mut().enable();
            calm().await;
            if Self::enter(&lane, most, false) {
                let lane = lane.clone();
                return Place {
                    lane,
                    urgent: false,
                };
            }
            // The place can be free again while `calm` still waits, so it also looks from time to time.
            let _ = tokio::time::timeout(Duration::from_secs(1), changed).await;
        }
    }

    fn enter(lane: &Lane, most: usize, urgent: bool) -> bool {
        let mut now = lane.now();
        let all = now.meetings + now.dictations;
        if urgent {
            let free = all < most; // the next free place, but never more calls than the server takes
            now.dictations += usize::from(free);
            return free;
        }
        let free = all < most && now.urgent == 0 && now.dictations == 0;
        now.meetings += usize::from(free);
        free
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_dictation_is_the_next() {
        let lanes = Arc::new(Lanes::default());
        let order = Arc::new(Mutex::new(vec![]));
        let first = lanes.patient("a", 1, async || ()).await;
        let wait = |urgent: bool, name: &'static str| {
            let (lanes, order) = (lanes.clone(), order.clone());
            tokio::spawn(async move {
                let place = match urgent {
                    true => lanes.urgent("a", 1).await,
                    false => lanes.patient("a", 1, async || ()).await,
                };
                order.lock().unwrap().push(name);
                tokio::time::sleep(Duration::from_millis(5)).await;
                drop(place);
            })
        };
        let meeting = wait(false, "meeting");
        tokio::time::sleep(Duration::from_millis(20)).await;
        let dictation = wait(true, "dictation");
        // One that goes away holds nothing.
        let gone = wait(true, "gone");
        tokio::time::sleep(Duration::from_millis(20)).await;
        gone.abort();
        let _ = gone.await;
        // Another server does not wait for this one.
        drop(lanes.patient("b", 1, async || ()).await);
        drop(first);
        dictation.await.unwrap();
        meeting.await.unwrap();
        assert_eq!(*order.lock().unwrap(), ["dictation", "meeting"]);
    }

    #[tokio::test]
    async fn a_cloud_takes_two_at_once() {
        let lanes = Lanes::default();
        let (a, _b) = (
            lanes.patient("c", 2, async || ()).await,
            lanes.patient("c", 2, async || ()).await,
        );
        let third = lanes.patient("c", 2, async || ());
        let mut third = std::pin::pin!(third);
        let soon = Duration::from_millis(30);
        assert!(tokio::time::timeout(soon, &mut third).await.is_err());
        drop(a);
        assert!(tokio::time::timeout(soon, &mut third).await.is_ok());
    }

    /// A cloud with two places never gets three calls. The next free place is for a dictation, and no meeting
    /// starts beside one.
    #[tokio::test]
    async fn meetings_and_dictations_share_a_cloud() {
        let lanes = Lanes::default();
        let soon = Duration::from_millis(30);
        let meeting = lanes.patient("c", 2, async || ()).await;
        let first = tokio::time::timeout(soon, lanes.urgent("c", 2)).await;
        let first = first.expect("one place is free");
        let second = lanes.urgent("c", 2);
        let mut second = std::pin::pin!(second);
        assert!(tokio::time::timeout(soon, &mut second).await.is_err());
        let next = lanes.patient("c", 2, async || ());
        let mut next = std::pin::pin!(next);
        assert!(tokio::time::timeout(soon, &mut next).await.is_err());
        drop(meeting);
        let second = tokio::time::timeout(soon, &mut second).await;
        let second = second.expect("before the meeting");
        drop(first);
        // A place is free, but the person still dictates.
        assert!(tokio::time::timeout(soon, &mut next).await.is_err());
        drop(second);
        assert!(tokio::time::timeout(soon, &mut next).await.is_ok());
    }
}
