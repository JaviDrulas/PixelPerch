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
        let fams = families(app_ids);
        self.seen.extend(self.items.iter().filter(|(_, a)| is_of(a, app_ids, &fams)).map(|(id, _)| *id));
    }

    /// The numbers Store apps set on their buttons changed.
    pub fn set_apps(&mut self, apps: HashMap<String, usize>) {
        self.apps = apps;
    }

    /// An app's own number when it sets one (Teams knows what is unread),
    /// else its notifications not seen yet.
    pub fn count(&self, app_ids: &[String]) -> usize {
        let fams = families(app_ids);
        // Teams leaves its number at 0 (its real count goes to the taskbar's
        // overlay icon, which can't be read), so a 0 must not hide the
        // notifications not yet seen: the bigger of the two counts.
        let own = self.apps.iter().filter(|(a, _)| is_of(a, app_ids, &fams)).map(|(_, n)| *n).max().unwrap_or(0);
        let unseen = self.items.iter().filter(|(id, a)| !self.seen.contains(id) && is_of(a, app_ids, &fams)).count();
        own.max(unseen)
    }
}

/// Whether a notification's app id (lower case) is one of these apps': the
/// same id, or the same Store package (Teams' window and its notifications
/// don't carry the same id).
fn is_of(aumid: &str, app_ids: &[String], fams: &[String]) -> bool {
    app_ids.iter().any(|a| a == aumid) || package_family(aumid).is_some_and(|f| fams.contains(&f))
}

fn families(app_ids: &[String]) -> Vec<String> {
    app_ids.iter().filter_map(|a| package_family(a)).collect()
}

/// The Store package (lower case) an app id ("Pkg_hash!App") or a program
/// under WindowsApps (...\WindowsApps\Pkg_1.2_x64__hash\app.exe) is from.
pub fn package_family(id: &str) -> Option<String> {
    let id = id.to_lowercase();
    if let Some(i) = id.find("\\windowsapps\\") {
        let folder = id[i + 13..].split('\\').next()?;
        let name = folder.split('_').next()?;
        let publisher = folder.rsplit_once("__")?.1;
        return (!name.is_empty() && !publisher.is_empty()).then(|| format!("{name}_{publisher}"));
    }
    let (fam, _) = id.split_once('!')?;
    // A Store family always ends in its publisher's hash.
    fam.contains('_').then(|| fam.to_string())
}

/// What a badge says; nothing for none.
pub fn label(n: usize) -> Option<String> {
    match n {
        0 => None,
        n if n > MAX_SHOWN => Some(format!("{MAX_SHOWN}+")),
        n => Some(n.to_string()),
    }
}

/// What an app's button carries: its number, or a plain dot (no text) when
/// one of its windows asks for attention and nothing can be counted (Teams:
/// its number goes to the taskbar's overlay icon and it leaves nothing in
/// Windows' notification centre, but its window does flash).
pub fn mark(n: usize, flashing: bool) -> Option<String> {
    label(n).or_else(|| flashing.then(String::new))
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
    fn a_flashing_app_with_nothing_counted_gets_a_dot() {
        assert_eq!(mark(0, false), None);
        assert_eq!(mark(0, true).as_deref(), Some(""));
        assert_eq!(mark(3, true).as_deref(), Some("3"));
        assert_eq!(mark(3, false).as_deref(), Some("3"));
    }

    #[test]
    fn the_bigger_of_app_number_and_notifications_wins() {
        let mut b = Badges::default();
        b.update(&[note(1, "Teams!App"), note(2, "teams!app"), note(3, "Mail")]);
        b.set_apps(HashMap::from([("teams!app".to_string(), 7), ("xbox!app".to_string(), 0)]));
        assert_eq!(b.count(&["teams!app".into()]), 7);
        assert_eq!(b.count(&["xbox!app".into()]), 0);
        b.set_apps(HashMap::from([("teams!app".to_string(), 0)]));
        assert_eq!(b.count(&["teams!app".into()]), 2);
        assert_eq!(b.count(&["mail".into()]), 1);
    }

    #[test]
    fn store_apps_match_by_package_too() {
        assert_eq!(package_family(r"C:\Program Files\WindowsApps\MSTeams_26334.1703.5459.7547_x64__8wekyb3d8bbwe\ms-teams.exe").as_deref(), Some("msteams_8wekyb3d8bbwe"));
        assert_eq!(package_family("MSTeams_8wekyb3d8bbwe!MSTeams").as_deref(), Some("msteams_8wekyb3d8bbwe"));
        assert_eq!(package_family("Telegram.TelegramDesktop"), None);
        assert_eq!(package_family(r"C:\Apps\x.exe"), None);
        let mut b = Badges::default();
        b.update(&[note(1, "MSTeams_8wekyb3d8bbwe!MSTeams")]);
        let window = [r"c:\program files\windowsapps\msteams_26334.1703.5459.7547_x64__8wekyb3d8bbwe\ms-teams.exe".to_string()];
        assert_eq!(b.count(&window), 1);
        b.set_apps(HashMap::from([("msteams_8wekyb3d8bbwe!msteams".to_string(), 5)]));
        assert_eq!(b.count(&window), 5);
        assert_eq!(b.count(&["other_hash!app".into()]), 0);
    }
}
