//! The Claude tab: a row for each session Clotch knows. A click opens the
//! session in Clotch; this tab only shows.

use super::client::Reader;
use super::{Dot, News, Session, State, dot_of, draw_dot};
use crate::config::Rgba;
use crate::controls::system;
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::popups::PopupKind;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const PILL_H: f32 = 26.0;
const ROW_H: f32 = 44.0;
const MARK: f32 = 10.0;

const GLYPH_CHAT: char = '\u{E8BD}';
const GLYPH_ADD: char = '\u{E710}';

#[derive(Clone, Debug, PartialEq)]
pub enum ClaudeAction {
    /// The session in that row.
    Open(usize),
    /// Clotch's box to start a new one.
    Order,
}

pub struct ClaudePanel {
    /// None only for pictures and tests.
    reader: Option<Reader>,
    sessions: Vec<Session>,
    /// Clotch didn't answer.
    gone: bool,
    /// The first list came: from now on a session that starts waiting is news.
    primed: bool,
    popups: Vec<PopupKind>,
    scroll: f32,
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

/// The link that opens a session in Clotch. One that is still starting has
/// no window there yet.
fn link(s: &Session) -> Option<String> {
    (!s.id.starts_with("launch:")).then(|| format!("clotch://sesion/{}", s.id))
}

/// The sessions that wait for the user now and didn't before.
fn now_waiting<'a>(before: &[Session], after: &'a [Session]) -> Vec<&'a Session> {
    let waited = |id: &str| before.iter().any(|s| s.id == id && s.state == State::Waiting);
    after.iter().filter(|s| s.state == State::Waiting && !waited(&s.id)).collect()
}

impl ClaudePanel {
    /// It listens from the start: the dots show with the tab closed.
    pub fn new(tx: &EventSender) -> Self {
        // The port is read here once; a change comes later with `Ctx`.
        let port = std::fs::read_to_string(crate::config::config_path()).ok().and_then(|t| crate::config::parse(&t).ok()).map_or(8770, |c| c.claude.port);
        ClaudePanel { reader: Some(Reader::start(tx.clone(), port)), ..Self::bare() }
    }

    fn bare() -> Self {
        ClaudePanel { reader: None, sessions: Vec::new(), gone: false, primed: false, popups: Vec::new(), scroll: 0.0 }
    }

    fn follow(&self, ctx: &Ctx) {
        if let Some(r) = &self.reader {
            r.set_port(ctx.cfg.claude.port);
        }
    }

    fn draw_head(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let st = TextStyle { size: 12.0, weight: 600, color: theme.text, ..TextStyle::default() };
        let label = tr("New order");
        let w = p.text_width(label, &st).ceil() + 40.0;
        let b = RectF { x: r.x + r.w - w, w, h: PILL_H, ..r };
        p.round_rect(b, b.h / 2.0, faint(theme.text, 0x1F));
        p.icon(GLYPH_ADD, RectF { x: b.x + 8.0, w: 18.0, ..b }, 11.0, theme.accent);
        p.text(label, RectF { x: b.x + 28.0, w: b.w - 28.0, ..b }, &st);
        hits.push(HitRegion { rect: b, action: Action::Claude(ClaudeAction::Order), drag: false });
        let busy = self.sessions.iter().filter(|s| dot_of(s).is_some()).count();
        let words = if self.gone { String::new() } else { crate::i18n::trf("{} active", &[&busy.to_string()]) };
        p.text(&words, RectF { w: r.w - w - 8.0, h: PILL_H, ..r }, &TextStyle { color: theme.subtext, weight: 400, ..st });
    }

    fn draw_empty(&self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let (title, about) = if self.gone { (tr("Clotch isn't running"), tr("Start Clotch to see your Claude sessions here.")) } else { (tr("No sessions"), tr("Start one with New order.")) };
        let mid = r.y + r.h / 2.0;
        let st = TextStyle { size: 13.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.icon(GLYPH_CHAT, RectF { y: mid - 44.0, h: 30.0, ..r }, 24.0, theme.subtext);
        p.text(title, RectF { y: mid - 6.0, h: 20.0, ..r }, &st);
        p.text(about, RectF { y: mid + 14.0, h: 18.0, ..r }, &TextStyle { size: 12.0, weight: 400, color: theme.subtext, ..st });
    }

    fn draw_rows(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        self.scroll = self.scroll.min(self.sessions.len() as f32 * ROW_H - r.h).max(0.0);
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

impl Panel for ClaudePanel {
    fn id(&self) -> PanelId {
        PanelId::Claude
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.follow(ctx);
        self.scroll = 0.0;
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.draw_head(p, area, hits);
        let top = PILL_H + 10.0;
        let rest = RectF { y: area.y + top, h: area.h - top, ..area };
        if self.sessions.is_empty() {
            self.draw_empty(p, rest);
        } else {
            self.draw_rows(p, rest, hits);
        }
    }

    fn on_action(&mut self, a: &Action, _ctx: &mut Ctx) -> bool {
        let Action::Claude(a) = a else { return false };
        match a {
            ClaudeAction::Order => system::open("clotch://caja"),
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
        }
        true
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

    fn filled() -> ClaudePanel {
        let mut c = ClaudePanel::bare();
        c.sessions = vec![
            one("Garden planner", "#4FC3F7", State::Working, false, "Reading the planting calendar"),
            one("Shop", "#FFB74D", State::Waiting, true, "Which of the two layouts do you prefer?"),
            one("Recipes", "#81C784", State::Done, true, "Done: the search box now ignores accents, and the tests pass"),
            one("Notes", "#BA68C8", State::Idle, false, "Renamed the folder"),
        ];
        c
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
        assert_eq!(link(&s).as_deref(), Some("clotch://sesion/id-x"));
        s.id = "launch:abc".into();
        assert_eq!(link(&s), None);
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture_claude() {
        shot::tab(PanelId::Claude, |p, area, hits| filled().draw(p, area, hits));
    }

    /// Its other looks: without Clotch, and without sessions.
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
