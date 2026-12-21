//! Asks Alfred, on this PC only, what its sessions are doing. Alfred holds
//! each question until something changes, so nothing is asked over and over.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::time::{Duration, Instant};

use super::{Look, News, Spot, parse};
use crate::events::{AppEvent, EventSender};
use crate::net::{self, Net};

/// Asked again this long after Alfred didn't answer: it may not be running.
const RETRY: Duration = Duration::from_secs(30);
/// An answer this quick with nothing new isn't a held question: slow down.
const TOO_QUICK: Duration = Duration::from_secs(1);

/// The thread that asks; it ends some time after this is dropped.
pub struct Reader {
    stop: Arc<AtomicBool>,
    port: Arc<AtomicU16>,
}

impl Reader {
    pub fn start(tx: EventSender, port: u16) -> Reader {
        let r = Reader { stop: Arc::new(AtomicBool::new(false)), port: Arc::new(AtomicU16::new(port)) };
        let (stop, port) = (r.stop.clone(), r.port.clone());
        net::spawn("claude", move || run(&tx, &stop, &port));
        r
    }

    /// Another port in the config: used from the next question on.
    pub fn set_port(&self, port: u16) {
        self.port.store(port, Ordering::Relaxed);
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The question also says where the island is: Alfred's order box grows out
/// of it. A held question can carry an old place; the next one puts it right.
pub fn url(port: u16, since: Option<u64>, spot: Option<Spot>, look: Option<Look>) -> String {
    let said: Vec<String> =
        since.map(|v| format!("since={v}")).into_iter().chain(spot.map(|s| s.query())).chain(look.map(|l| l.query())).collect();
    let mark = if said.is_empty() { "" } else { "?" };
    format!("http://127.0.0.1:{port}/state{mark}{}", said.join("&"))
}

/// Sleeps in short steps, to end soon once stopped.
fn nap(stop: &AtomicBool, time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Whether Alfred's key was pressed between two answers. The first answer
/// only says where the count is.
fn key_pressed(before: Option<u64>, now: u64) -> bool {
    before.is_some_and(|b| b != now)
}

fn run(tx: &EventSender, stop: &AtomicBool, port: &AtomicU16) {
    let Ok(net) = Net::new() else { return };
    let mut version = None;
    let mut focus = None;
    let mut projects = Vec::new();
    let mut asked = 0;
    // Said once, not at every try.
    let mut gone = false;
    while !stop.load(Ordering::Relaxed) {
        let p = port.load(Ordering::Relaxed);
        if p != asked {
            (asked, version, focus) = (p, None, None);
        }
        let began = Instant::now();
        let answer = net.json(&url(p, version, super::spot(), super::look()));
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match answer.ok().flatten().as_ref().and_then(parse) {
            Some(a) if version != Some(a.version) => {
                (version, gone) = (Some(a.version), false);
                if projects != a.projects {
                    projects = a.projects;
                    tx.send(AppEvent::Claude(News::Projects(projects.clone())));
                }
                tx.send(AppEvent::Claude(News::Sessions(a.sessions)));
                if key_pressed(focus.replace(a.focus), a.focus) {
                    tx.send(AppEvent::Claude(News::Focus));
                }
            }
            Some(_) if began.elapsed() < TOO_QUICK => nap(stop, TOO_QUICK),
            Some(_) => {}
            None => {
                // Another Alfred counts its key from the start again.
                (version, focus) = (None, None);
                if !gone {
                    gone = true;
                    tx.send(AppEvent::Claude(News::Gone));
                }
                nap(stop, RETRY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_everything_then_only_what_is_new() {
        assert_eq!(url(8770, None, None, None), "http://127.0.0.1:8770/state");
        assert_eq!(url(8771, Some(12), None, None), "http://127.0.0.1:8771/state?since=12");
    }

    #[test]
    fn the_question_says_where_the_island_is() {
        let spot = Spot { x: 860, y: 0, w: 200, h: 34, radius: 17, open_radius: 28, hangs: true };
        assert_eq!(url(8770, None, Some(spot), None), "http://127.0.0.1:8770/state?isla=860,0,200,34,17,28,1");
        assert_eq!(url(8770, Some(3), Some(Spot { x: -1920, hangs: false, ..spot }), None), "http://127.0.0.1:8770/state?since=3&isla=-1920,0,200,34,17,28,0");
    }

    #[test]
    fn the_question_says_what_the_island_looks_like() {
        let w = crate::config::Rgba(255, 255, 255, 255);
        let look = Look { tint: crate::config::Rgba(0x1C, 0x1C, 0x1E, 0x80), text: w, subtext: w, accent: w, glass: false };
        assert_eq!(url(8770, Some(3), None, Some(look)), "http://127.0.0.1:8770/state?since=3&tema=1C1C1E80,FFFFFFFF,FFFFFFFF,FFFFFFFF,0");
    }

    #[test]
    fn the_key_counts_only_once_its_count_is_known() {
        assert!(!key_pressed(None, 3), "pressed before the island listened");
        assert!(!key_pressed(Some(3), 3));
        assert!(key_pressed(Some(3), 4));
    }

    /// Needs a Alfred on `NP_CLAUDE_PORT` (8770). Says how many sessions and
    /// how long the held question took, never what the sessions say.
    #[test]
    #[ignore = "asks the Alfred running on this PC"]
    fn a_held_question_is_waited_for() {
        let port = std::env::var("NP_CLAUDE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8770);
        let net = Net::new().unwrap();
        let first = net.json(&url(port, None, None, None)).unwrap().unwrap();
        let super::super::Answer { version, sessions, .. } = parse(&first).unwrap();
        let began = Instant::now();
        // An error here would be the HTTP client giving up before Alfred answers.
        let held = net.json(&url(port, Some(version), None, None)).unwrap().unwrap();
        let after = parse(&held).unwrap().version;
        println!("{} sessions, version {version} -> {after} after {:.1} s", sessions.len(), began.elapsed().as_secs_f32());
    }
}
