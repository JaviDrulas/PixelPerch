//! How many notifications an app has that the person hasn't seen: counted
//! from the ones the notch already mirrors, until they go away in Windows
//! or the app is brought to the front.

use std::collections::{HashMap, HashSet};

use crate::notifications::store::NotifItem;

/// The highest number a badge spells out.
const MAX_SHOWN: usize = 99;

#[derive(Default)]
pub struct Badges {
    /// (notification, its app's id in lower case).
    items: Vec<(u32, String)>,
    seen: HashSet<u32>,
    /// The number each Store app puts on its own button (see `app_badges`).
    apps: HashMap<String, usize>,
}

impl Badges {
    /// Windows' notifications changed.
    pub fn update(&mut self, all: &[NotifItem]) {
        self.items = all.iter().map(|n| (n.id, n.aumid.to_lowercase())).collect();
        let live: HashSet<u32> = all.iter().map(|n| n.id).collect();
        self.seen.retain(|id| live.contains(id));
    }

    /// The app with these ids (lower case) is in front: all of its are seen.
    pub fn saw(&mut self, app_ids: &[String]) {
        self.seen.extend(self.items.iter().filter(|(_, a)| app_ids.contains(a)).map(|(id, _)| *id));
    }

    /// The numbers Store apps set on their buttons changed.
    pub fn set_apps(&mut self, apps: HashMap<String, usize>) {
        self.apps = apps;
    }

    /// An app's own number when it sets one (Teams knows what is unread),
    /// else its notifications not seen yet.
    pub fn count(&self, app_ids: &[String]) -> usize {
        if let Some(n) = app_ids.iter().filter_map(|a| self.apps.get(a)).max() {
            return *n;
        }
        self.items.iter().filter(|(id, a)| !self.seen.contains(id) && app_ids.contains(a)).count()
    }
}

/// What a badge says; nothing for none.
pub fn label(n: usize) -> Option<String> {
    match n {
        0 => None,
        n if n > MAX_SHOWN => Some(format!("{MAX_SHOWN}+")),
        n => Some(n.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32, aumid: &str) -> NotifItem {
        NotifItem { id, aumid: aumid.into(), app: String::new(), title: String::new(), body: String::new(), at_ms: 0 }
    }

    #[test]
    fn unseen_notifications_are_counted_per_app_in_any_case() {
        let mut b = Badges::default();
        b.update(&[note(1, "Chat.App!Main"), note(2, "chat.app!main"), note(3, "Mail")]);
        let chat = ["chat.app!main".to_string()];
        assert_eq!((b.count(&chat), b.count(&["mail".into()]), b.count(&["x".into()])), (2, 1, 0));
        // Opening it clears them; a new one counts from one again.
        b.saw(&chat);
        assert_eq!(b.count(&chat), 0);
        b.update(&[note(1, "chat.app!main"), note(4, "chat.app!main")]);
        assert_eq!(b.count(&chat), 1);
        b.update(&[]);
        assert_eq!(b.count(&chat), 0);
    }

    #[test]
    fn a_badge_stays_short() {
        assert_eq!(label(0), None);
        assert_eq!(label(7).as_deref(), Some("7"));
        assert_eq!(label(250).as_deref(), Some("99+"));
    }

    #[test]
    fn an_app_number_wins_over_its_notifications() {
        let mut b = Badges::default();
        b.update(&[note(1, "Teams!App"), note(2, "teams!app"), note(3, "Mail")]);
        b.set_apps(HashMap::from([("teams!app".to_string(), 7), ("xbox!app".to_string(), 0)]));
        assert_eq!(b.count(&["teams!app".into()]), 7);
        assert_eq!(b.count(&["xbox!app".into()]), 0);
        assert_eq!(b.count(&["mail".into()]), 1);
    }
}
