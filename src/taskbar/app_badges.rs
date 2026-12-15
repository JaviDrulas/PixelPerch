//! The numbers Store apps (Teams, Xbox, Mail...) put on their own taskbar
//! button. They don't reach us as notifications: Windows keeps them in its
//! notification database, so a background thread reads a copy of it when it
//! changes and reports `AppEvent::AppBadges`.
//!
//! Apps outside the Store (Telegram...) draw their number with an overlay
//! icon instead, which only Explorer gets to see. A few are read some other
//! way: Teams' unread chats through UI Automation, and rusty-teams (a Teams
//! client patched to say "(3) ..." in its title) through its window's title.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_TreeItemControlTypeId};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};
use windows::core::{BOOL, s, w};

use crate::events::{AppEvent, EventSender};
use crate::log;

/// How often the database's date is looked at (reading it is only on change).
const POLL: Duration = Duration::from_secs(3);

/// The last badge of each app.
const QUERY: &CStr = c"select h.PrimaryId, n.Payload from Notification n \
    join NotificationHandler h on h.RecordId = n.HandlerId \
    where n.Type = 'badge' order by n.rowid";

static START: Once = Once::new();

/// Starts the reader once for the whole run.
pub fn start(tx: &EventSender) {
    let tx = tx.clone();
    START.call_once(move || {
        let spawned = std::thread::Builder::new().name("app-badges".into()).spawn(move || watch(tx));
        if let Err(e) = spawned {
            log::debug(&format!("taskbar: no app badges: {e}"));
        }
    });
}

fn watch(tx: EventSender) {
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Notifications")) else { return };
    let Some(sql) = Sqlite::load() else {
        log::debug("taskbar: no winsqlite3, no app badges");
        return;
    };
    let copy = std::env::temp_dir().join("pixelperch-wpn");
    let mut last: Option<(Option<SystemTime>, Option<SystemTime>)> = None;
    let mut db: HashMap<String, usize> = HashMap::new();
    let mut teams = Teams::new();
    let mut sent: Option<HashMap<String, usize>> = None;
    loop {
        let stamp = (modified(&dir.join("wpndatabase.db")), modified(&dir.join("wpndatabase.db-wal")));
        if last != Some(stamp) {
            last = Some(stamp);
            match read(&sql, &dir, &copy) {
                Ok(now) => db = now,
                Err(e) => log::debug(&format!("taskbar: app badges: {e}")),
            }
        }
        // The dock takes one map: the database's numbers plus Teams' own.
        let mut now = db.clone();
        if let Some(n) = teams.unread() {
            now.insert(TEAMS_KEY.to_string(), n);
        }
        now.extend(title_numbers());
        if sent.as_ref() != Some(&now) {
            // Only app ids and numbers: never a chat's name.
            let shown: Vec<String> = now.iter().filter(|(_, n)| **n > 0).map(|(a, n)| format!("{a}={n}")).collect();
            log::debug(&format!("taskbar: app badges: {}", shown.join(", ")));
            tx.send(AppEvent::AppBadges(now.clone()));
            sent = Some(now);
        }
        std::thread::sleep(POLL);
    }
}

/// The new Teams always writes 0 as its badge and draws its real number as an
/// overlay icon, which only Explorer sees. Its window says which chats are
/// unread, though: each is a tree item named "Unread message Chat ..."
/// ("Mensaje sin leer Chat ..." in Spanish), read here through UI Automation.
const TEAMS_EXE: &str = "ms-teams.exe";
/// Its own entry in Teams' package, so it matches the Teams button and the
/// larger of it and the database's 0 wins.
const TEAMS_KEY: &str = "msteams_8wekyb3d8bbwe!unreadchats";
const UNREAD_PREFIXES: [&str; 2] = ["unread message", "mensaje sin leer"];

/// A chat-list item that Teams marks as unread.
fn is_unread_chat(name: &str) -> bool {
    let name = name.trim_start().to_lowercase();
    UNREAD_PREFIXES.iter().any(|p| name.starts_with(p))
}

struct Teams {
    uia: Option<IUIAutomation>,
    last: Option<usize>,
}

impl Teams {
    fn new() -> Teams {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let uia: Option<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok();
        if uia.is_none() {
            log::debug("taskbar: no UI Automation, no Teams number");
        }
        Teams { uia, last: None }
    }

    /// Unread chats in Teams' windows; none while Teams has no window.
    fn unread(&mut self) -> Option<usize> {
        let uia = self.uia.as_ref()?;
        let windows = teams_windows();
        if windows.is_empty() {
            self.last = None;
            return None;
        }
        let tree_item = VARIANT::from(UIA_TreeItemControlTypeId.0);
        let cond = unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &tree_item) }.ok()?;
        let mut any = false;
        let mut n = 0;
        for h in windows {
            let Ok(el) = (unsafe { uia.ElementFromHandle(h) }) else { continue };
            let Ok(items) = (unsafe { el.FindAll(TreeScope_Descendants, &cond) }) else { continue };
            let len = unsafe { items.Length() }.unwrap_or(0);
            any |= len > 0;
            for i in 0..len {
                if let Ok(name) = unsafe { items.GetElement(i).and_then(|e| e.CurrentName()) } {
                    n += usize::from(is_unread_chat(&String::from_utf16_lossy(&name)));
                }
            }
        }
        // Chromium builds a window's tree only once someone asks: an empty
        // answer (or a hidden window) says nothing, so the last number stays.
        if any {
            self.last = Some(n);
        }
        self.last
    }
}

/// Programs whose title number is read: any ".exe" with "teams" in its name
/// but Microsoft's (that one has its own reader above). Browsers stay out on
/// purpose: a "(1)" in a tab's title isn't the browser's unread count.
fn reads_title(exe: &str) -> bool {
    let name = exe.rsplit('\\').next().unwrap_or(exe);
    name.ends_with(".exe") && name.contains("teams") && name != TEAMS_EXE
}

/// The number a title starts with: "(3) rusty-teams" says 3, "(9+) ..." 9.
fn title_number(title: &str) -> Option<usize> {
    let rest = title.trim_start().strip_prefix('(')?;
    let (inside, _) = rest.split_once(')')?;
    let digits = inside.strip_suffix('+').unwrap_or(inside);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The title numbers of visible windows, keyed by their program's path (lower
/// case), which is one of the ids of its dock button. A window without a
/// number says 0, so the dock's number goes away when it's read.
fn title_numbers() -> HashMap<String, usize> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let out = unsafe { &mut *(l.0 as *mut HashMap<String, usize>) };
        if unsafe { IsWindowVisible(h) }.as_bool() {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            let exe = crate::taskmgr::sys::exe_path(pid).unwrap_or_default().to_lowercase();
            if reads_title(&exe) {
                let mut buf = [0u16; 256];
                let len = unsafe { GetWindowTextW(h, &mut buf) }.max(0) as usize;
                let n = title_number(&String::from_utf16_lossy(&buf[..len])).unwrap_or(0);
                let e = out.entry(exe).or_insert(0);
                *e = (*e).max(n);
            }
        }
        BOOL(1)
    }
    let mut out: HashMap<String, usize> = HashMap::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut HashMap<String, usize> as isize));
    }
    out
}

/// Top-level windows of Teams' program with "Teams" in their title.
fn teams_windows() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let out = unsafe { &mut *(l.0 as *mut Vec<HWND>) };
        let mut buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(h, &mut buf) }.max(0) as usize;
        if String::from_utf16_lossy(&buf[..len]).contains("Teams") {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            let exe = crate::taskmgr::sys::exe_path(pid).unwrap_or_default().to_lowercase();
            if exe.ends_with(&format!("\\{TEAMS_EXE}")) {
                out.push(h);
            }
        }
        BOOL(1)
    }
    let mut out: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut Vec<HWND> as isize));
    }
    out
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Windows has the database open: we read our own copy of it (and of its
/// write-ahead log, where the newest changes are).
fn read(sql: &Sqlite, dir: &Path, copy: &Path) -> Result<HashMap<String, usize>, String> {
    std::fs::create_dir_all(copy).map_err(|e| e.to_string())?;
    let db = copy.join("wpndatabase.db");
    for ext in ["", "-wal"] {
        let to = copy.join(format!("wpndatabase.db{ext}"));
        let _ = std::fs::remove_file(&to);
        let from = dir.join(format!("wpndatabase.db{ext}"));
        if from.exists() {
            copy_shared(&from, &to)?;
        }
    }
    let _ = std::fs::remove_file(copy.join("wpndatabase.db-shm"));
    let rows = sql.rows(&db)?;
    Ok(latest(rows))
}

/// Copies a file another process holds open for writing.
fn copy_shared(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
    let mut src = std::fs::OpenOptions::new().read(true).share_mode(7).open(from).map_err(|e| e.to_string())?;
    let mut dst = std::fs::File::create(to).map_err(|e| e.to_string())?;
    std::io::copy(&mut src, &mut dst).map(|_| ()).map_err(|e| e.to_string())
}

/// One number per app (id in lower case) from its badges, oldest first; an
/// app whose last badge is a glyph has none (zero is a number: all read).
fn latest(rows: Vec<(String, String)>) -> HashMap<String, usize> {
    let mut last: HashMap<String, Option<usize>> = HashMap::new();
    for (app, payload) in rows {
        last.insert(app.to_lowercase(), badge_value(&payload));
    }
    last.into_iter().filter_map(|(app, n)| Some((app, n?))).collect()
}

/// The number in `<badge value="4"/>`; glyphs ("busy", "alert"...) are none.
pub fn badge_value(payload: &str) -> Option<usize> {
    let rest = &payload[payload.find("value")? + 5..];
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let inner = &rest[1..];
    inner[..inner.find(quote)?].trim().parse().ok()
}

type Open = unsafe extern "system" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type Prepare = unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
type Step = unsafe extern "system" fn(*mut c_void) -> c_int;
type Column = unsafe extern "system" fn(*mut c_void, c_int) -> *const c_void;
type Bytes = unsafe extern "system" fn(*mut c_void, c_int) -> c_int;
type Close = unsafe extern "system" fn(*mut c_void) -> c_int;

const SQLITE_ROW: c_int = 100;
const SQLITE_OPEN_READWRITE: c_int = 2;

/// Windows' own SQLite (winsqlite3.dll), so no library comes with us.
struct Sqlite {
    open: Open,
    prepare: Prepare,
    step: Step,
    blob: Column,
    bytes: Bytes,
    finalize: Close,
    close: Close,
}

impl Sqlite {
    fn load() -> Option<Sqlite> {
        unsafe {
            let lib = LoadLibraryW(w!("winsqlite3.dll")).ok()?;
            Some(Sqlite {
                open: std::mem::transmute::<unsafe extern "system" fn() -> isize, Open>(GetProcAddress(lib, s!("sqlite3_open_v2"))?),
                prepare: std::mem::transmute::<unsafe extern "system" fn() -> isize, Prepare>(GetProcAddress(lib, s!("sqlite3_prepare_v2"))?),
                step: std::mem::transmute::<unsafe extern "system" fn() -> isize, Step>(GetProcAddress(lib, s!("sqlite3_step"))?),
                blob: std::mem::transmute::<unsafe extern "system" fn() -> isize, Column>(GetProcAddress(lib, s!("sqlite3_column_blob"))?),
                bytes: std::mem::transmute::<unsafe extern "system" fn() -> isize, Bytes>(GetProcAddress(lib, s!("sqlite3_column_bytes"))?),
                finalize: std::mem::transmute::<unsafe extern "system" fn() -> isize, Close>(GetProcAddress(lib, s!("sqlite3_finalize"))?),
                close: std::mem::transmute::<unsafe extern "system" fn() -> isize, Close>(GetProcAddress(lib, s!("sqlite3_close"))?),
            })
        }
    }

    /// (app id, payload) of every badge in the database at `path`.
    fn rows(&self, path: &Path) -> Result<Vec<(String, String)>, String> {
        let name = std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        unsafe {
            let mut db = std::ptr::null_mut();
            // Read-write: SQLite folds our copy of the log into it.
            let rc = (self.open)(name.as_ptr(), &mut db, SQLITE_OPEN_READWRITE, std::ptr::null());
            if rc != 0 {
                (self.close)(db);
                return Err(format!("open {rc}"));
            }
            let mut st = std::ptr::null_mut();
            let rc = (self.prepare)(db, QUERY.as_ptr(), -1, &mut st, std::ptr::null_mut());
            if rc != 0 {
                (self.close)(db);
                return Err(format!("query {rc}"));
            }
            while (self.step)(st) == SQLITE_ROW {
                out.push((self.text(st, 0), self.text(st, 1)));
            }
            (self.finalize)(st);
            (self.close)(db);
        }
        Ok(out)
    }

    /// Column `i` as text, whether stored as text or bytes.
    unsafe fn text(&self, st: *mut c_void, i: c_int) -> String {
        unsafe {
            let p = (self.blob)(st, i) as *const u8;
            let n = (self.bytes)(st, i);
            if p.is_null() || n <= 0 {
                return String::new();
            }
            String::from_utf8_lossy(std::slice::from_raw_parts(p, n as usize)).into_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_and_glyphs_are_not() {
        assert_eq!(badge_value(r#"<badge value="4"/>"#), Some(4));
        assert_eq!(badge_value("<badge version='1' value = '12' />"), Some(12));
        assert_eq!(badge_value(r#"<badge value="busy"/>"#), None);
        assert_eq!(badge_value("<badge/>"), None);
    }

    #[test]
    fn the_last_badge_of_each_app_counts() {
        let rows = vec![
            ("MSTeams_8wekyb3d8bbwe!MSTeams".to_string(), r#"<badge value="3"/>"#.to_string()),
            ("Xbox!App".to_string(), r#"<badge value="4"/>"#.to_string()),
            ("MSTeams_8wekyb3d8bbwe!MSTeams".to_string(), r#"<badge value="1"/>"#.to_string()),
            ("Mail!App".to_string(), r#"<badge value="2"/>"#.to_string()),
            ("Mail!App".to_string(), r#"<badge value="0"/>"#.to_string()),
        ];
        let got = latest(rows);
        assert_eq!(got.get("msteams_8wekyb3d8bbwe!msteams"), Some(&1));
        assert_eq!(got.get("xbox!app"), Some(&4));
        assert_eq!(got.get("mail!app"), Some(&0));
    }

    #[test]
    fn unread_chats_are_known_in_english_and_spanish() {
        assert!(is_unread_chat("Mensaje sin leer Chat Ana"));
        assert!(is_unread_chat("Unread message Chat de grupo Madrid!"));
        assert!(is_unread_chat("  mensaje SIN LEER chat"));
        assert!(!is_unread_chat("Chat Ana"));
        assert!(!is_unread_chat("Equipos y canales No leído"));
    }

    #[test]
    fn a_title_says_its_number() {
        assert_eq!(title_number("(3) rusty-teams"), Some(3));
        assert_eq!(title_number("  (12) Chat"), Some(12));
        assert_eq!(title_number("(9+) rusty-teams"), Some(9));
        assert_eq!(title_number("rusty-teams"), None);
        assert_eq!(title_number("(beta) rusty-teams"), None);
        assert_eq!(title_number("() x"), None);
        assert_eq!(title_number("rusty-teams (3)"), None);
    }

    #[test]
    fn only_teams_programs_have_their_title_read() {
        assert!(reads_title(r"c:\users\x\apps\rusty-teams.exe"));
        assert!(reads_title(r"c:\tools\rusty_teams.exe"));
        assert!(!reads_title(r"c:\program files\windowsapps\msteams_1_x64__8wekyb3d8bbwe\ms-teams.exe"));
        assert!(!reads_title(r"c:\program files\google\chrome\application\chrome.exe"));
        assert!(!reads_title(r"c:\teams\notes.txt"));
    }

    #[test]
    fn the_teams_number_matches_the_teams_button() {
        assert_eq!(crate::taskbar::badges::package_family(TEAMS_KEY).as_deref(), Some("msteams_8wekyb3d8bbwe"));
    }

    /// Unread chats in this PC's Teams (run by hand with --ignored).
    #[test]
    #[ignore]
    fn reads_teams_here() {
        let mut t = Teams::new();
        let first = t.unread();
        std::thread::sleep(Duration::from_secs(2));
        println!("{first:?} then {:?}", t.unread());
    }

    /// Title numbers of this PC's windows (run by hand with --ignored).
    #[test]
    #[ignore]
    fn reads_titles_here() {
        println!("{:?}", title_numbers());
    }

    /// Reads this PC's real database (run by hand with --ignored).
    #[test]
    #[ignore]
    fn reads_this_pc() {
        let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join(r"Microsoft\Windows\Notifications");
        let copy = std::env::temp_dir().join("pixelperch-wpn-test");
        let got = read(&Sqlite::load().unwrap(), &dir, &copy).unwrap();
        println!("{got:?}");
    }
}
