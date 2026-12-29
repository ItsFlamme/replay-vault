//! The PC going to sleep (or hibernating) and waking up, as the session window hears it from Windows
//! (`session::watch`). The recorder's clock goes on while the PC sleeps, so what instant replay kept
//! holds the gap: once the PC has woken and settled the recorder thread starts it over
//! (`obs::wake_step`). Meanwhile sound devices and monitors go and come back, which isn't news.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long after waking a sound device may take to come back before it's told as disconnected: a USB
/// mixer starts up again like when it's plugged in.
const DEVICES_WITHIN: Duration = Duration::from_secs(20);

/// The PC woke and settled.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Woke {
    /// When Windows said so.
    pub at: Instant,
    /// How long it slept. None when Windows never said it was going to.
    pub slept: Option<Duration>,
}

struct Sleep {
    /// When it went to sleep, until it has settled again: a wake cut short by the next sleep is one
    /// with it.
    since: Option<Instant>,
    /// When it last woke, until it has settled.
    resumed: Option<Instant>,
    settled: Option<Instant>,
    /// For the recorder thread.
    woke: Option<Woke>,
}

impl Sleep {
    const fn new() -> Self {
        Sleep { since: None, resumed: None, settled: None, woke: None }
    }

    fn suspended(&mut self, at: Instant) {
        self.since.get_or_insert(at);
        self.resumed = None;
    }

    fn resumed(&mut self, at: Instant) {
        // Windows may say it twice.
        self.resumed.get_or_insert(at);
    }

    fn settled(&mut self, at: Instant) {
        let Some(resumed) = self.resumed.take() else { return };
        let slept = self.since.take().map(|since| resumed.saturating_duration_since(since));
        (self.settled, self.woke) = (Some(at), Some(Woke { at: resumed, slept }));
    }

    fn waking(&self) -> bool {
        self.since.is_some() || self.resumed.is_some()
    }

    fn devices_until(&self, now: Instant) -> Option<Instant> {
        let from = if self.waking() { Some(now) } else { self.settled };
        from.map(|t| t + DEVICES_WITHIN).filter(|until| *until > now)
    }
}

static NOW: Mutex<Sleep> = Mutex::new(Sleep::new());

fn now<R>(look: impl FnOnce(&mut Sleep) -> R) -> R {
    look(&mut NOW.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Windows says the PC goes to sleep.
pub fn suspended() {
    now(|s| s.suspended(Instant::now()));
}

/// Windows says it woke.
pub fn resumed() {
    now(|s| s.resumed(Instant::now()));
}

/// It has been awake for a moment, and no monitor came or went.
pub fn settled() {
    now(|s| s.settled(Instant::now()));
}

/// From when it goes to sleep until it has settled again: nothing seen meanwhile is worth a popup.
pub fn waking() -> bool {
    now(|s| s.waking())
}

/// The PC woke since the last call.
pub fn take_woke() -> Option<Woke> {
    now(|s| s.woke.take())
}

/// Until when a sound device that's gone may still be starting up after the PC woke.
pub fn devices_until(at: Instant) -> Option<Instant> {
    now(|s| s.devices_until(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(t: Instant, secs: u64) -> Instant {
        t + Duration::from_secs(secs)
    }

    #[test]
    fn a_night_asleep() {
        let (t, mut s) = (Instant::now(), Sleep::new());
        assert!(!s.waking() && s.devices_until(t).is_none());
        s.suspended(t);
        // Windows says both twice: to every window, and to the one that asked.
        s.suspended(t);
        assert!(s.waking() && s.woke.is_none());
        s.resumed(after(t, 28_800));
        s.resumed(after(t, 28_801));
        assert!(s.waking() && s.woke.is_none(), "not settled yet");
        assert_eq!(s.devices_until(after(t, 28_801)), Some(after(t, 28_821)));
        s.settled(after(t, 28_806));
        assert_eq!(s.woke.take(), Some(Woke { at: after(t, 28_800), slept: Some(Duration::from_secs(28_800)) }));
        assert!(!s.waking());
        assert_eq!(s.devices_until(after(t, 28_810)), Some(after(t, 28_826)));
        assert_eq!(s.devices_until(after(t, 28_826)), None);
        s.settled(after(t, 28_900));
        assert!(s.woke.is_none(), "told once");
    }

    /// Short wakes in modern standby, each asleep again before it settled, are one sleep.
    #[test]
    fn short_wakes_are_one_sleep() {
        let (t, mut s) = (Instant::now(), Sleep::new());
        for i in 0..5 {
            s.suspended(after(t, i * 600));
            s.resumed(after(t, i * 600 + 597));
            assert!(s.waking() && s.woke.is_none());
        }
        s.settled(after(t, 3002));
        assert_eq!(s.woke, Some(Woke { at: after(t, 2997), slept: Some(Duration::from_secs(2997)) }));
        // Woken with no word before (the battery ran out).
        s.resumed(after(t, 9000));
        s.settled(after(t, 9005));
        assert_eq!(s.woke, Some(Woke { at: after(t, 9000), slept: None }));
        // The timer ran out just as it went to sleep again.
        s.woke = None;
        s.suspended(after(t, 9100));
        s.settled(after(t, 9100));
        assert!(s.woke.is_none() && s.waking());
    }
}
