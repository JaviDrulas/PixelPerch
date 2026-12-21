//! The Claude tab: a field to write an order for Alfred, and a row for each
//! session it knows. A click opens the session in Alfred.

use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

use super::client::Reader;
use super::{Dot, Model, News, Reply, Session, State, dot_of, draw_dot, order_body, reply};
use crate::config::Rgba;
use crate::controls::system;
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::net::{self, Net};
use crate::panels::{Ctx, Panel, PanelId};
use crate::popups::PopupKind;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::textbox::TextBox;

const BAR_H: f32 = 32.0;
const LINE_H: f32 = 18.0;
const PILL_H: f32 = 24.0;
const GAP: f32 = 8.0;
/// Project names offered while one is typed.
const MAX_SUGGESTED: usize = 4;
const ROW_H: f32 = 44.0;
/// The scroll bar beside the rows when they don't all fit: its width, the
/// room it keeps from them, and its shortest thumb.
const SCROLL_W: f32 = 3.0;
const SCROLL_GAP: f32 = 6.0;
const THUMB_MIN: f32 = 16.0;
const MARK: f32 = 10.0;

const GLYPH_CHAT: char = '\u{E8BD}';
const GLYPH_ADD: char = '\u{E710}';
const GLYPH_QUICK: char = '\u{E945}';

#[derive(Clone, Debug, PartialEq)]
pub enum ClaudeAction {
    /// The session in that row.
    Open(usize),
    /// Write the order here.
    Focus,
    Model(Model),
    /// A question for no project, or back.
    Quick,
    /// That project, of the ones offered.
    Suggest(usize),
}

pub struct ClaudePanel {
    /// None only for pictures and tests.
    reader: Option<Reader>,
    sessions: Vec<Session>,
    /// Alfred didn't answer.
    gone: bool,
    /// The first list came: from now on a session that starts waiting is news.
    primed: bool,
    popups: Vec<PopupKind>,
    scroll: f32,
    /// The order being written. It stays as a draft when the island closes.
    text: TextBox,
    model: Model,
    quick: bool,
    /// The projects Alfred can start a session in.
    projects: Vec<String>,
    /// An order is on its way to Alfred.
    sending: bool,
    /// What Alfred said to the last one, and whether it took it.
    said: Option<(String, bool)>,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// What a session is doing, in a few words.
fn state_text(s: &Session) -> &'static str {
    match s.state {
        State::Waiting => tr("Waiting for you"),
        State::Working => tr("Working"),
        _ if s.unseen => tr("New"),
        State::Done => tr("Done"),
        State::Ended => tr("Ended"),
        State::Idle => tr("Idle"),
    }
}

/// The link that opens a session in Alfred. One that is still starting has
/// no window there yet.
fn link(s: &Session) -> Option<String> {
    (!s.id.starts_with("launch:")).then(|| format!("alfred://sesion/{}", s.id))
}

/// The sessions that wait for the user now and didn't before.
fn now_waiting<'a>(before: &[Session], after: &'a [Session]) -> Vec<&'a Session> {
    let waited = |id: &str| before.iter().any(|s| s.id == id && s.state == State::Waiting);
    after.iter().filter(|s| s.state == State::Waiting && !waited(&s.id)).collect()
}

/// The projects whose name starts with what is typed, while it can still be
/// a name: a quick question has none, and after the colon it is written.
fn suggestions<'a>(text: &str, quick: bool, projects: &'a [String]) -> Vec<&'a str> {
    let typed = text.trim().to_lowercase();
    if quick || typed.is_empty() || text.contains([':', '\n']) {
        return Vec::new();
    }
    projects.iter().map(String::as_str).filter(|p| p.to_lowercase().starts_with(&typed)).take(MAX_SUGGESTED).collect()
}

/// A rounded label to click; how wide it came out.
fn pill(p: &mut Painter, hits: &mut Vec<HitRegion>, at: (f32, f32), label: &str, glyph: Option<char>, on: bool, action: ClaudeAction) -> f32 {
    let theme = p.theme.clone();
    let st = TextStyle { size: 11.5, weight: 600, color: if on { theme.text } else { theme.subtext }, align: Align::Center, ..TextStyle::default() };
    let lead = if glyph.is_some() { 14.0 } else { 0.0 };
    let b = RectF { x: at.0, y: at.1, w: p.text_width(label, &st).ceil() + 22.0 + lead, h: PILL_H };
    p.round_rect(b, b.h / 2.0, if on { faint(theme.accent, 0x66) } else { faint(theme.text, 0x14) });
    if let Some(g) = glyph {
        p.icon(g, RectF { x: b.x + 6.0, w: 18.0, ..b }, 10.0, if on { theme.text } else { theme.accent });
    }
    p.text(label, RectF { x: b.x + lead, w: b.w - lead, ..b }, &st);
    hits.push(HitRegion { rect: b, action: Action::Claude(action), drag: false });
    b.w
}

impl ClaudePanel {
    /// It listens from the start: the dots show with the tab closed.
    pub fn new(tx: &EventSender) -> Self {
        // The port is read here once; a change comes later with `Ctx`.
        let port = std::fs::read_to_string(crate::config::config_path()).ok().and_then(|t| crate::config::parse(&t).ok()).map_or(8770, |c| c.claude.port);
        ClaudePanel { reader: Some(Reader::start(tx.clone(), port)), ..Self::bare() }
    }

    fn bare() -> Self {
        ClaudePanel {
            reader: None,
            sessions: Vec::new(),
            gone: false,
            primed: false,
            popups: Vec::new(),
            scroll: 0.0,
            text: TextBox::default(),
            model: Model::Opus,
            quick: false,
            projects: Vec::new(),
            sending: false,
            said: None,
        }
    }

    fn follow(&self, ctx: &Ctx) {
        if let Some(r) = &self.reader {
            r.set_port(ctx.cfg.claude.port);
        }
    }

    /// Puts the project's name where its start was typed.
    fn complete(&mut self, i: usize) {
        let name = suggestions(self.text.text(), self.quick, &self.projects).get(i).map(|n| format!("{n}: "));
        if let Some(n) = name {
            self.text.set(&n);
        }
    }

    /// Hands the order to Alfred; its answer comes back as news.
    fn send(&mut self, ctx: &Ctx) {
        let text = self.text.text().trim();
        if text.is_empty() || self.sending {
            return;
        }
        let (body, url, tx) = (order_body(text, self.model, self.quick), format!("http://127.0.0.1:{}/order", ctx.cfg.claude.port), ctx.tx.clone());
        (self.sending, self.said) = (true, None);
        net::spawn("order", move || {
            let got = Net::new().ok().and_then(|n| n.post_json(&url, ("x-clotch", "1"), &body).ok().flatten());
            tx.send(AppEvent::Claude(News::Order(got.as_ref().and_then(reply))));
        });
    }

    /// Alfred answered the order; whether the island is done with it.
    fn answered(&mut self, got: &Option<Reply>) -> bool {
        self.sending = false;
        let Some(r) = got else {
            self.said = Some((tr("Alfred didn't take the order").into(), false));
            return false;
        };
        if r.ok || r.window {
            self.text.set("");
        }
        self.said = (!r.window && !r.message.is_empty()).then(|| (r.message.clone(), r.ok));
        r.window
    }

    /// The field, the model and what was offered; how high it all is.
    fn draw_order(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) -> f32 {
        let theme = p.theme.clone();
        let bar = RectF { h: BAR_H, ..r };
        p.round_rect(bar, 12.0, faint(theme.text, if self.text.keys.active() { 0x26 } else { 0x1A }));
        p.icon(if self.quick { GLYPH_QUICK } else { GLYPH_ADD }, RectF { x: bar.x + 6.0, w: 26.0, ..bar }, 12.0, theme.accent);
        let line = RectF { x: bar.x + 34.0, y: bar.y + (BAR_H - LINE_H) / 2.0, w: bar.w - 46.0, h: LINE_H };
        self.text.draw(p, line, "", 13.0);
        if self.text.text().is_empty() {
            // Shown while typing starts too: the box's own hint goes away with the caret in it.
            let hint = if self.quick { tr("Ask anything") } else { tr("project: what to do") };
            p.text(hint, line, &TextStyle { size: 13.0, color: theme.subtext, ellipsis: true, ..TextStyle::default() });
        }
        hits.push(HitRegion { rect: bar, action: Action::Claude(ClaudeAction::Focus), drag: false });

        let mut y = bar.y + BAR_H + GAP;
        let mut x = r.x;
        for m in Model::ALL {
            x += pill(p, hits, (x, y), m.name(), None, m == self.model, ClaudeAction::Model(m)) + 6.0;
        }
        x += pill(p, hits, (x, y), tr("Quick"), Some(GLYPH_QUICK), self.quick, ClaudeAction::Quick) + 10.0;
        let busy = self.sessions.iter().filter(|s| dot_of(s).is_some()).count();
        let (words, color) = match &self.said {
            _ if self.sending => (tr("Sending…").to_string(), theme.subtext),
            Some((m, ok)) => (m.clone(), if *ok { theme.text } else { theme.accent }),
            None if self.gone => (String::new(), theme.subtext),
            None => (crate::i18n::trf("{} active", &[&busy.to_string()]), theme.subtext),
        };
        p.text(&words, RectF { x, y, w: (r.x + r.w - x).max(0.0), h: PILL_H }, &TextStyle { size: 12.0, color, align: Align::Right, ellipsis: true, ..TextStyle::default() });
        y += PILL_H;

        let names: Vec<String> = suggestions(self.text.text(), self.quick, &self.projects).into_iter().map(String::from).collect();
        if !names.is_empty() {
            y += GAP;
            let mut x = r.x;
            for (i, n) in names.iter().enumerate() {
                // The first is what Tab takes.
                x += pill(p, hits, (x, y), n, None, i == 0, ClaudeAction::Suggest(i)) + 6.0;
            }
            y += PILL_H;
        }
        y - r.y
    }

    fn draw_empty(&self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let (title, about) = if self.gone { (tr("Alfred isn't running"), tr("Start Alfred to see your Claude sessions here.")) } else { (tr("No sessions"), tr("Type an order above.")) };
        let mid = r.y + r.h / 2.0;
        let st = TextStyle { size: 13.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.icon(GLYPH_CHAT, RectF { y: mid - 44.0, h: 30.0, ..r }, 24.0, theme.subtext);
        p.text(title, RectF { y: mid - 6.0, h: 20.0, ..r }, &st);
        p.text(about, RectF { y: mid + 14.0, h: 18.0, ..r }, &TextStyle { size: 12.0, weight: 400, color: theme.subtext, ..st });
    }

    fn draw_rows(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let content = self.sessions.len() as f32 * ROW_H;
        self.scroll = self.scroll.min(content - r.h).max(0.0);
        // With rows out of sight, a thin bar on the right says so (and where we are).
        let thumb = scroll_thumb(r, content, self.scroll);
        let r = if thumb.is_some() { RectF { w: r.w - SCROLL_W - SCROLL_GAP, ..r } } else { r };
        if let Some((track, thumb)) = thumb {
            p.round_rect(track, SCROLL_W / 2.0, faint(theme.text, 0x14));
            p.round_rect(thumb, SCROLL_W / 2.0, faint(theme.text, 0x66));
        }
        p.push_clip(r);
        for (i, s) in self.sessions.iter().enumerate() {
            let row = RectF { y: r.y + i as f32 * ROW_H - self.scroll, h: ROW_H - 4.0, ..r };
            if row.y + row.h <= r.y || row.y >= r.y + r.h {
                continue;
            }
            p.round_rect(row, 10.0, faint(theme.text, 0x0F));
            let mark = RectF { x: row.x + 12.0, y: row.y + (row.h - MARK) / 2.0, w: MARK, h: MARK };
            match dot_of(s) {
                Some(d) => draw_dot(p, mark, d),
                // Nothing going on: its colour, quiet.
                None => p.circle(mark.x + MARK / 2.0, mark.y + MARK / 2.0, MARK / 2.0 - 1.5, faint(s.color, 0x80)),
            }
            let x = mark.x + MARK + 12.0;
            let soft = TextStyle { size: 11.5, color: if s.state == State::Waiting { theme.accent } else { theme.subtext }, align: Align::Right, ..TextStyle::default() };
            let state = state_text(s);
            let sw = p.text_width(state, &soft).ceil() + 2.0;
            let line = RectF { x, y: row.y + 4.0, w: row.x + row.w - x - 12.0, h: 18.0 };
            let name = TextStyle { size: 12.5, weight: 600, color: theme.text, ellipsis: true, ..TextStyle::default() };
            p.text(&s.project, RectF { w: line.w - sw - 8.0, ..line }, &name);
            p.text(state, RectF { x: line.x + line.w - sw, w: sw, ..line }, &soft);
            let last = TextStyle { size: 11.5, weight: 400, color: theme.subtext, ..name };
            p.text(&s.last, RectF { y: row.y + 20.0, h: 16.0, ..line }, &last);
            // Only what is seen can be clicked.
            let top = row.y.max(r.y);
            let seen = RectF { y: top, h: (row.y + row.h).min(r.y + r.h) - top, ..row };
            hits.push(HitRegion { rect: seen, action: Action::Claude(ClaudeAction::Open(i)), drag: false });
        }
        p.pop_clip();
    }
}

/// The scroll bar's track and thumb at the right of `r`, when `content`
/// (the rows' height) doesn't fit in it; `scroll` is how far down it is.
fn scroll_thumb(r: RectF, content: f32, scroll: f32) -> Option<(RectF, RectF)> {
    if content <= r.h + 0.5 || r.h <= 0.0 {
        return None;
    }
    // The last row has 4 px of air under it: the track ends with the row.
    let track = RectF { x: r.x + r.w - SCROLL_W, y: r.y, w: SCROLL_W, h: r.h - 4.0 };
    let h = (track.h * r.h / content).max(THUMB_MIN).min(track.h);
    let y = track.y + (track.h - h) * (scroll / (content - r.h)).clamp(0.0, 1.0);
    Some((track, RectF { y, h, ..track }))
}

impl Panel for ClaudePanel {
    fn id(&self) -> PanelId {
        PanelId::Claude
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.follow(ctx);
        self.scroll = 0.0;
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.text.keys.release();
        self.said = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let top = self.draw_order(p, area, hits) + 10.0;
        let rest = RectF { y: area.y + top, h: area.h - top, ..area };
        if self.sessions.is_empty() {
            self.draw_empty(p, rest);
        } else {
            self.draw_rows(p, rest, hits);
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Claude(a) = a else { return false };
        match a {
            ClaudeAction::Focus => self.text.keys.focus(ctx.hwnd),
            ClaudeAction::Model(m) => self.model = *m,
            ClaudeAction::Quick => self.quick = !self.quick,
            ClaudeAction::Suggest(i) => {
                self.complete(*i);
                self.text.keys.focus(ctx.hwnd);
            }
            ClaudeAction::Open(i) => {
                if let Some(l) = self.sessions.get(*i).and_then(link) {
                    system::open(&l);
                }
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        self.follow(ctx);
        let AppEvent::Claude(news) = e else { return false };
        match news {
            News::Sessions(now) => {
                if self.primed && ctx.cfg.claude.popup {
                    for s in now_waiting(&self.sessions, now) {
                        self.popups.push(PopupKind::Note { glyph: GLYPH_CHAT, title: s.project.clone(), detail: tr("Waiting for you").into() });
                    }
                }
                (self.sessions, self.gone, self.primed) = (now.clone(), false, true);
            }
            News::Gone => {
                self.sessions.clear();
                (self.gone, self.primed) = (true, false);
            }
            News::Projects(p) => self.projects = p.clone(),
            News::Order(got) => {
                if self.answered(got) {
                    // Alfred goes on in its own window, which takes the keyboard.
                    self.text.keys.let_go();
                    ctx.tx.send(AppEvent::CloseIsland);
                }
            }
            // The app's: it opens this tab and asks for the field.
            News::Focus => return false,
        }
        true
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.text.keys.active() {
            return false;
        }
        match c {
            '\r' => self.send(ctx),
            '\t' => self.complete(0),
            // Escape: first the text, then the island.
            '\u{1b}' if self.text.text().is_empty() => {
                self.text.keys.release();
                ctx.tx.send(AppEvent::CloseIsland);
            }
            '\u{1b}' => self.text.set(""),
            c => {
                self.text.on_char(c, ctx.hwnd);
                self.said = None;
            }
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        self.text.keys.active() && self.text.on_key(key)
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if !self.text.press(x, y) {
            return false;
        }
        self.text.keys.focus(ctx.hwnd);
        true
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        self.text.drag(x, y);
    }

    fn holds_open(&self) -> bool {
        self.text.keys.has_keyboard()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        self.scroll -= delta as f32 / 120.0 * ROW_H;
        true
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    fn dots(&self) -> Vec<Dot> {
        self.sessions.iter().filter_map(dot_of).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::DotKind;
    use crate::claude::tests::one;
    use crate::ui::painter::shot;

    #[test]
    fn a_scroll_bar_shows_only_when_rows_are_hidden() {
        let r = RectF { x: 0.0, y: 100.0, w: 400.0, h: 132.0 };
        // Three rows fit: no bar.
        assert_eq!(scroll_thumb(r, 3.0 * ROW_H, 0.0), None);
        // Six rows: the thumb is about half the track, at the top...
        let (track, top) = scroll_thumb(r, 6.0 * ROW_H, 0.0).expect("a bar");
        assert_eq!((track.x, track.w, top.y), (400.0 - SCROLL_W, SCROLL_W, 100.0));
        assert!((top.h - track.h / 2.0).abs() < 0.01);
        // ...and at the bottom when scrolled to the end.
        let (_, end) = scroll_thumb(r, 6.0 * ROW_H, 6.0 * ROW_H - r.h).unwrap();
        assert!((end.y + end.h - (track.y + track.h)).abs() < 0.01);
        // Many rows: never thinner than THUMB_MIN.
        assert_eq!(scroll_thumb(r, 100.0 * ROW_H, 0.0).unwrap().1.h, THUMB_MIN);
    }

    fn filled() -> ClaudePanel {
        let mut c = ClaudePanel::bare();
        c.sessions = vec![
            one("Garden planner", "#4FC3F7", State::Working, false, "Reading the planting calendar"),
            one("Shop", "#FFB74D", State::Waiting, true, "Which of the two layouts do you prefer?"),
            one("Recipes", "#81C784", State::Done, true, "Done: the search box now ignores accents, and the tests pass"),
            one("Notes", "#BA68C8", State::Idle, false, "Renamed the folder"),
        ];
        c.projects = ["Garden planner", "Shop", "Shed", "Recipes"].map(String::from).to_vec();
        c
    }

    #[test]
    fn projects_are_offered_while_a_name_is_being_typed() {
        let c = filled();
        let offered = |t: &str, quick| suggestions(t, quick, &c.projects);
        assert_eq!(offered("sh", false), ["Shop", "Shed"]);
        assert_eq!(offered(" GARD", false), ["Garden planner"]);
        assert!(offered("", false).is_empty());
        assert!(offered("shop: fix it", false).is_empty(), "the name is written");
        assert!(offered("sh", true).is_empty(), "a quick question has no project");
    }

    #[test]
    fn taking_a_project_writes_its_name_and_a_colon() {
        let mut c = filled();
        c.text.set("she");
        c.complete(0);
        assert_eq!(c.text.text(), "Shed: ");
        c.complete(0);
        assert_eq!(c.text.text(), "Shed: ", "nothing is offered any more");
    }

    #[test]
    fn an_order_taken_empties_the_field_and_one_refused_stays() {
        let mut c = filled();
        c.text.set("shop: fix it");
        c.sending = true;
        assert!(!c.answered(&Some(Reply { ok: false, message: "No such project".into(), window: false })));
        assert_eq!((c.text.text(), c.sending), ("shop: fix it", false));
        assert_eq!(c.said, Some(("No such project".into(), false)));
        assert!(!c.answered(&None), "Alfred is older, or gone");
        assert_eq!(c.text.text(), "shop: fix it");
        assert!(!c.answered(&Some(Reply { ok: true, message: "Started".into(), window: false })));
        assert_eq!((c.text.text(), c.said.clone()), ("", Some(("Started".into(), true))));
        c.text.set("something odd");
        assert!(c.answered(&Some(Reply { ok: false, message: "x".into(), window: true })), "Alfred's window goes on");
        assert_eq!((c.text.text(), c.said.clone()), ("", None));
    }

    #[test]
    fn a_session_that_starts_waiting_is_news_once() {
        let before = filled().sessions;
        let mut after = before.clone();
        assert!(now_waiting(&before, &after).is_empty(), "it waited already");
        after[0].state = State::Waiting;
        let news: Vec<&str> = now_waiting(&before, &after).iter().map(|s| s.project.as_str()).collect();
        assert_eq!(news, ["Garden planner"]);
        assert_eq!(now_waiting(&[], &after).len(), 2, "new ones that wait count too");
    }

    #[test]
    fn the_dots_are_the_busy_and_the_new_sessions() {
        let kinds: Vec<DotKind> = filled().dots().iter().map(|d| d.kind).collect();
        assert_eq!(kinds, [DotKind::Working, DotKind::Waiting, DotKind::Fresh]);
    }

    #[test]
    fn a_session_still_starting_has_no_link() {
        let mut s = one("x", "#112233", State::Working, false, "");
        assert_eq!(link(&s).as_deref(), Some("alfred://sesion/id-x"));
        s.id = "launch:abc".into();
        assert_eq!(link(&s), None);
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture_claude() {
        shot::tab(PanelId::Claude, |p, area, hits| {
            let mut c = filled();
            // The other look: a name half typed, with its projects offered.
            if std::env::var("NP_WIDTH").is_ok_and(|w| w == "520") {
                c.text.set("sh");
            }
            c.draw(p, area, hits);
        });
    }

    /// Its other looks: without Alfred, and without sessions.
    #[test]
    #[ignore = "pictures to look at"]
    fn look_claude() {
        let gone = std::env::var("NP_WIDTH").is_ok_and(|w| w == "520");
        shot::tab(PanelId::Claude, |p, area, hits| {
            let mut c = ClaudePanel::bare();
            c.gone = gone;
            c.draw(p, area, hits);
        });
    }
}
