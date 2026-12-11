//! Claude Code sessions, as Clotch (another app on this PC) tells them: a
//! dot for each on the closed island, and a tab that lists them.

pub mod client;
pub mod panel;

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Working,
    /// It asked something and waits for the answer.
    Waiting,
    Done,
    Ended,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub project: String,
    pub color: Rgba,
    pub state: State,
    /// It said something that hasn't been looked at.
    pub unseen: bool,
    pub last: String,
}

/// The model an order asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Opus,
    Sonnet,
    Fable,
}

impl Model {
    pub const ALL: [Model; 3] = [Model::Opus, Model::Sonnet, Model::Fable];

    /// Its name, as shown.
    pub fn name(self) -> &'static str {
        match self {
            Model::Opus => "Opus",
            Model::Sonnet => "Sonnet",
            Model::Fable => "Fable",
        }
    }
}

/// What Clotch said to an order.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub ok: bool,
    /// For the user, in Clotch's words.
    pub message: String,
    /// Clotch opened its own window to go on there.
    pub window: bool,
}

#[derive(Debug)]
pub enum News {
    Sessions(Vec<Session>),
    /// The projects an order can be for.
    Projects(Vec<String>),
    /// Clotch's key was pressed: the order field wants the keyboard.
    Focus,
    /// The answer to an order; None when Clotch didn't take it.
    Order(Option<Reply>),
    /// Clotch isn't there (any more).
    Gone,
}

/// Clotch's whole answer about its state.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub version: u64,
    pub sessions: Vec<Session>,
    pub projects: Vec<String>,
    /// Goes up each time Clotch's key asks for the order field.
    pub focus: u64,
}

/// The colour of a session whose own is missing or wrong.
const GREY: Rgba = Rgba(0x9A, 0x9A, 0xA0, 0xFF);

/// Clotch's answer: its version and the sessions, in its order. Sessions
/// without an id or a known state are left out. An older Clotch says nothing
/// of projects or its key.
pub fn parse(v: &serde_json::Value) -> Option<Answer> {
    let version = v.get("version")?.as_u64()?;
    let sessions = v.get("sessions")?.as_array()?.iter().filter_map(session).collect();
    let projects = v.get("projects").and_then(|p| p.as_array()).map(|p| p.iter().filter_map(|n| n.as_str()).map(String::from).collect()).unwrap_or_default();
    let focus = v.get("focus").and_then(|f| f.as_u64()).unwrap_or(0);
    Some(Answer { version, sessions, projects, focus })
}

/// What an order is sent as.
pub fn order_body(text: &str, model: Model, quick: bool) -> serde_json::Value {
    let mut body = serde_json::json!({ "text": text, "model": model.name().to_lowercase() });
    if quick {
        body["quick"] = true.into();
    }
    body
}

/// Clotch's answer to an order.
pub fn reply(v: &serde_json::Value) -> Option<Reply> {
    let flag = |k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
    Some(Reply { ok: v.get("ok")?.as_bool()?, message: v.get("message").and_then(|m| m.as_str()).unwrap_or_default().into(), window: flag("window") })
}

fn session(v: &serde_json::Value) -> Option<Session> {
    let word = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    let state = match v.get("state")?.as_str()? {
        "idle" => State::Idle,
        "working" => State::Working,
        "waiting" => State::Waiting,
        "done" => State::Done,
        "ended" => State::Ended,
        _ => return None,
    };
    let id = word("id");
    if id.is_empty() {
        return None;
    }
    Some(Session {
        id,
        project: word("project"),
        color: Rgba::parse(&word("color")).unwrap_or(GREY),
        state,
        unseen: v.get("unseen").and_then(|x| x.as_bool()).unwrap_or(false),
        last: word("last"),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotKind {
    Working,
    Waiting,
    /// Something new to read.
    Fresh,
}

/// A session's mark on the closed island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dot {
    pub color: Rgba,
    pub kind: DotKind,
}

/// The dot of a session, when it is busy or has something new.
pub fn dot_of(s: &Session) -> Option<Dot> {
    let kind = match s.state {
        State::Waiting => DotKind::Waiting,
        State::Working => DotKind::Working,
        _ if s.unseen => DotKind::Fresh,
        _ => return None,
    };
    Some(Dot { color: s.color, kind })
}

/// Dots shown at most; the rest is a "+N".
pub const MOST_DOTS: usize = 5;
const DOT: f32 = 9.0;
const DOT_GAP: f32 = 5.0;
const MORE_W: f32 = 20.0;

/// How many of `n` dots are drawn, and how many are only counted.
pub fn shown(n: usize) -> (usize, usize) {
    (n.min(MOST_DOTS), n.saturating_sub(MOST_DOTS))
}

/// The room `n` dots take.
pub fn dots_width(n: usize) -> f32 {
    let (dots, more) = shown(n);
    if dots == 0 {
        return 0.0;
    }
    dots as f32 * DOT + (dots - 1) as f32 * DOT_GAP + if more > 0 { MORE_W } else { 0.0 }
}

/// One dot in the square `r`: a ring while working, full with a halo while
/// it waits for the user, full when there is something new.
pub fn draw_dot(p: &mut Painter, r: RectF, d: Dot) {
    let (cx, cy, rad) = (r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0);
    match d.kind {
        DotKind::Working => p.round_rect_stroke(r, rad, 2.0, d.color),
        DotKind::Fresh => p.circle(cx, cy, rad, d.color),
        DotKind::Waiting => {
            let halo = p.theme.text;
            p.circle(cx, cy, rad + 2.0, Rgba(halo.0, halo.1, halo.2, 0xE6));
            p.circle(cx, cy, rad - 0.5, d.color);
        }
    }
}

/// The dots in a row that ends at `right`, in the middle of a strip `h` high.
pub fn draw_dots(p: &mut Painter, right: f32, h: f32, dots: &[Dot]) {
    let (n, more) = shown(dots.len());
    let mut x = right - dots_width(dots.len());
    for d in &dots[..n] {
        draw_dot(p, RectF { x, y: (h - DOT) / 2.0, w: DOT, h: DOT }, *d);
        x += DOT + DOT_GAP;
    }
    if more > 0 {
        let st = TextStyle { size: 10.5, weight: 600, color: p.theme.subtext, align: Align::Right, ..TextStyle::default() };
        p.text(&format!("+{more}"), RectF { x: x - DOT_GAP, y: 0.0, w: MORE_W, h }, &st);
    }
}

/// The thin line in pieces, one for each dot, in its colour.
pub fn draw_line(p: &mut Painter, r: RectF, dots: &[Dot]) {
    let (n, _) = shown(dots.len());
    if n == 0 {
        return;
    }
    let gap = 3.0;
    let w = (r.w - gap * (n - 1) as f32) / n as f32;
    for (i, d) in dots[..n].iter().enumerate() {
        let c = d.color;
        let alpha = if d.kind == DotKind::Working { 0x99 } else { 0xF2 };
        p.round_rect(RectF { x: r.x + i as f32 * (w + gap), w, ..r }, r.h / 2.0, Rgba(c.0, c.1, c.2, alpha));
    }
}

/// Where the closed island sits on the screen, in pixels, and how round it
/// is closed and open. Clotch is told, so its order box can grow out of the
/// island the way the open island does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub radius: i32,
    pub open_radius: i32,
    /// It hangs from the screen's edge: square on top.
    pub hangs: bool,
}

impl Spot {
    /// As Clotch reads it in the question.
    pub fn query(&self) -> String {
        format!("isla={},{},{},{},{},{},{}", self.x, self.y, self.w, self.h, self.radius, self.open_radius, u8::from(self.hangs))
    }
}

/// Written by the window's thread, read by the one that asks Clotch.
static SPOT: std::sync::Mutex<Option<Spot>> = std::sync::Mutex::new(None);

pub fn set_spot(s: Spot) {
    if let Ok(mut now) = SPOT.lock() {
        *now = Some(s);
    }
}

pub fn spot() -> Option<Spot> {
    SPOT.lock().ok().and_then(|s| *s)
}

/// The island's colours right now. Clotch is told, so its windows wear the
/// same ones: the wallpaper theme's are worked out here and kept nowhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub tint: Rgba,
    pub text: Rgba,
    pub subtext: Rgba,
    pub accent: Rgba,
    /// See-through, with Windows' blur behind.
    pub glass: bool,
}

impl Look {
    /// As Clotch reads it in the question.
    pub fn query(&self) -> String {
        let hex = |c: Rgba| format!("{:02X}{:02X}{:02X}{:02X}", c.0, c.1, c.2, c.3);
        format!("tema={},{},{},{},{}", hex(self.tint), hex(self.text), hex(self.subtext), hex(self.accent), u8::from(self.glass))
    }
}

static LOOK: std::sync::Mutex<Option<Look>> = std::sync::Mutex::new(None);

pub fn set_look(l: Look) {
    if let Ok(mut now) = LOOK.lock() {
        *now = Some(l);
    }
}

pub fn look() -> Option<Look> {
    LOOK.lock().ok().and_then(|l| *l)
}

/// Room around the dots that still counts as pointing at them.
const DOTS_REACH: f32 = 8.0;

/// Whether `x` (from the island's left edge) points at the `n` dots of a row
/// that ends at `right`.
pub fn over_dots(x: f32, right: f32, n: usize) -> bool {
    n > 0 && x >= right - dots_width(n) - DOTS_REACH && x <= right + DOTS_REACH
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ui::painter::shot;

    pub fn one(project: &str, color: &str, state: State, unseen: bool, last: &str) -> Session {
        Session { id: format!("id-{project}"), project: project.into(), color: Rgba::parse(color).unwrap_or(GREY), state, unseen, last: last.into() }
    }

    #[test]
    fn pointing_at_the_dots_is_told_from_the_rest_of_the_island() {
        // Two dots ending at 188: they take 165..188.
        assert!(over_dots(170.0, 188.0, 2));
        assert!(over_dots(160.0, 188.0, 2), "a little to the left still counts");
        assert!(over_dots(194.0, 188.0, 2));
        assert!(!over_dots(100.0, 188.0, 2), "the time is not the dots");
        assert!(!over_dots(180.0, 188.0, 0), "no dots, nothing to point at");
    }

    #[test]
    fn the_look_goes_in_the_question() {
        let look = Look { tint: Rgba(0x1E, 0x24, 0x2B, 0xB8), text: Rgba(255, 255, 255, 255), subtext: Rgba(255, 255, 255, 0x99), accent: Rgba(0x2B, 0xE4, 0xEA, 255), glass: true };
        assert_eq!(look.query(), "tema=1E242BB8,FFFFFFFF,FFFFFF99,2BE4EAFF,1");
    }

    #[test]
    fn clotchs_answer_is_read() {
        let v = serde_json::json!({
            "version": 7,
            "sessions": [
                { "id": "a1", "project": "Garden", "color": "#33cc88", "state": "working", "unseen": false, "weight": "normal", "last": "Reading files" },
                { "id": "b2", "project": "Shop", "color": "nonsense", "state": "waiting", "unseen": true, "needs": "pregunta", "last": "" },
                { "id": "c3", "project": "Old", "state": "sleeping" },
                { "project": "No id", "state": "idle" },
            ]
        });
        let Answer { version, sessions: got, projects, focus } = parse(&v).unwrap();
        assert_eq!(version, 7);
        assert!(projects.is_empty() && focus == 0, "an older Clotch says neither");
        assert_eq!(got.len(), 2, "an unknown state and a missing id are left out");
        assert_eq!(got[0], one("Garden", "#33cc88", State::Working, false, "Reading files").with_id("a1"));
        assert_eq!(got[1].color, GREY);
        assert!(got[1].unseen);
        assert_eq!(parse(&serde_json::json!({ "sessions": [] })), None, "no version, no answer");
        assert_eq!(parse(&serde_json::json!({ "version": 1 })), None);
    }

    #[test]
    fn the_projects_and_the_key_count_are_read() {
        let v = serde_json::json!({ "version": 2, "sessions": [], "projects": ["Garden", "Shop", 3], "focus": 4 });
        let a = parse(&v).unwrap();
        assert_eq!(a.projects, ["Garden", "Shop"]);
        assert_eq!(a.focus, 4);
    }

    #[test]
    fn an_order_says_its_model_and_only_a_quick_one_says_so() {
        assert_eq!(order_body("garden: water it", Model::Sonnet, false), serde_json::json!({ "text": "garden: water it", "model": "sonnet" }));
        assert_eq!(order_body("why?", Model::Opus, true), serde_json::json!({ "text": "why?", "model": "opus", "quick": true }));
    }

    #[test]
    fn clotchs_answer_to_an_order_is_read() {
        let v = serde_json::json!({ "ok": true, "message": "Lanzada", "window": false });
        assert_eq!(reply(&v), Some(Reply { ok: true, message: "Lanzada".into(), window: false }));
        assert_eq!(reply(&serde_json::json!({ "ok": false, "window": true })), Some(Reply { ok: false, message: String::new(), window: true }));
        assert_eq!(reply(&serde_json::json!({ "error": "no" })), None);
    }

    impl Session {
        fn with_id(mut self, id: &str) -> Session {
            self.id = id.into();
            self
        }
    }

    #[test]
    fn only_busy_or_new_sessions_get_a_dot() {
        let dot = |state, unseen| dot_of(&one("x", "#112233", state, unseen, "")).map(|d| d.kind);
        assert_eq!(dot(State::Working, false), Some(DotKind::Working));
        assert_eq!(dot(State::Waiting, true), Some(DotKind::Waiting));
        assert_eq!(dot(State::Done, true), Some(DotKind::Fresh));
        assert_eq!(dot(State::Idle, true), Some(DotKind::Fresh));
        assert_eq!(dot(State::Done, false), None);
        assert_eq!(dot(State::Idle, false), None);
        assert_eq!(dot(State::Ended, false), None);
    }

    #[test]
    fn more_than_five_dots_are_counted() {
        assert_eq!(shown(0), (0, 0));
        assert_eq!(shown(5), (5, 0));
        assert_eq!(shown(8), (5, 3));
        assert_eq!(dots_width(0), 0.0);
        assert_eq!(dots_width(1), DOT);
        assert_eq!(dots_width(3), 3.0 * DOT + 2.0 * DOT_GAP);
        assert_eq!(dots_width(9), 5.0 * DOT + 4.0 * DOT_GAP + MORE_W);
    }

    pub fn some_dots() -> Vec<Dot> {
        let d = |c: &str, kind| Dot { color: Rgba::parse(c).unwrap_or(GREY), kind };
        vec![d("#4FC3F7", DotKind::Working), d("#FFB74D", DotKind::Waiting), d("#81C784", DotKind::Fresh)]
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture_claude_dots() {
        shot::take("claude-dots", 200, 34, |p| {
            let mut dots = some_dots();
            draw_dots(p, 90.0, 34.0, &dots);
            dots.extend(some_dots());
            dots.extend(some_dots());
            draw_dots(p, 190.0, 34.0, &dots);
        });
        shot::take("claude-line", 120, 12, |p| draw_line(p, RectF { x: 10.0, y: 4.0, w: 100.0, h: 4.0 }, &some_dots()));
    }
}
