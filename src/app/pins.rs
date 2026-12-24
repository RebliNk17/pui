//! Pinned chats live in their own small locked file. Preferences are one blob that every
//! window rewrites from memory, so a stale window or a settings reset used to drop pins.
use super::*;
use std::{
    collections::BTreeSet,
    fs, io,
    io::Write,
    path::Path,
    time::{Instant, SystemTime},
};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const CHECK_EVERY: Duration = Duration::from_secs(2);
type Set = BTreeSet<PathBuf>;

#[derive(Default)]
pub(super) struct Pins {
    /// `None` in demo mode and tests: pins then stay in preferences only.
    home: Option<PathBuf>,
    seen: Option<SystemTime>,
    checked: Option<Instant>,
}

fn key(path: &Path) -> PathBuf {
    crate::runtime::session_path_key(path)
}
fn file(home: &Path) -> PathBuf {
    home.join("pins.json")
}
fn modified(home: &Path) -> Option<SystemTime> {
    fs::metadata(file(home)).ok()?.modified().ok()
}
/// `None` when missing or unreadable: never a reason to unpin anything.
fn load(home: &Path) -> Option<Set> {
    let meta = file(home).symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let saved: Set = serde_json::from_slice(&fs::read(file(home)).ok()?).ok()?;
    Some(saved.iter().map(|path| key(path)).collect())
}
fn private() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}
/// Read-modify-write under a lock. `known` seeds a missing or unreadable file.
fn update(home: &Path, known: Set, edit: impl FnOnce(&mut Set)) -> io::Result<Set> {
    use fs2::FileExt;
    fs::create_dir_all(home)?;
    let lock = private()
        .create(true)
        .truncate(false)
        .open(home.join("pins.lock"))?;
    lock.lock_exclusive()?;
    let saved = load(home);
    let mut pins = saved.clone().unwrap_or(known);
    edit(&mut pins);
    if saved.as_ref() != Some(&pins) {
        let temp = home.join(format!("pins.{}.tmp", uuid::Uuid::new_v4()));
        let written = private()
            .create_new(true)
            .open(&temp)
            .and_then(|mut out| {
                out.write_all(&serde_json::to_vec(&pins)?)?;
                out.sync_all()
            })
            .and_then(|_| fs::rename(&temp, file(home)));
        if let Err(error) = written {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
    }
    Ok(pins)
}

/// Settings that cannot be read are about to be replaced by defaults. Keep the original.
pub(super) fn keep_unreadable_settings(saved: &Path) -> Option<PathBuf> {
    let meta = saved.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let copy = saved.with_file_name(format!(
        "app.ron.unreadable-{}",
        chrono::Local::now().format("%Y-%m-%dT%H-%M-%S")
    ));
    fs::copy(saved, &copy).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&copy, fs::Permissions::from_mode(0o600));
    }
    Some(copy)
}

impl Pui {
    fn preference_pins(&self) -> Set {
        self.prefs
            .chats
            .iter()
            .filter(|(_, meta)| meta.pinned)
            .map(|(path, _)| key(path))
            .collect()
    }
    fn apply_pins(&mut self, pins: &Set) {
        for (path, meta) in &mut self.prefs.chats {
            meta.pinned = pins.contains(&key(path));
        }
        let shown = self.preference_pins();
        for path in pins.difference(&shown) {
            self.prefs.chats.entry(path.clone()).or_default().pinned = true;
        }
    }
    pub(super) fn open_pins(&mut self, home: Option<PathBuf>) {
        self.pins = Pins {
            home,
            ..Default::default()
        };
        if let Some(home) = self.pins.home.clone() {
            // The first launch adopts pins saved by earlier versions.
            if let Ok(pins) = update(&home, self.preference_pins(), |_| {}) {
                self.apply_pins(&pins);
                self.pins.seen = modified(&home);
            }
        }
    }
    /// Pick up pins changed in another window.
    pub(super) fn poll_pins(&mut self) {
        let Some(home) = self.pins.home.clone() else {
            return;
        };
        if self
            .pins
            .checked
            .is_some_and(|at| at.elapsed() < CHECK_EVERY)
        {
            return;
        }
        self.pins.checked = Some(Instant::now());
        let modified = modified(&home);
        if modified != self.pins.seen
            && let Some(pins) = load(&home)
        {
            self.pins.seen = modified;
            self.apply_pins(&pins);
        }
    }
    /// The only way to pin or unpin a chat.
    pub(super) fn set_pinned(&mut self, path: &Path, pinned: bool) {
        if let Some(home) = self.pins.home.clone() {
            let chat = key(path);
            match update(&home, self.preference_pins(), |pins| {
                if pinned {
                    pins.insert(chat);
                } else {
                    pins.remove(&chat);
                }
            }) {
                // A newer change from another window stays unseen until the next poll.
                Ok(pins) => self.apply_pins(&pins),
                Err(error) => {
                    self.state.error = Some(format!("Could not save the pin: {error}"));
                    return;
                }
            }
        }
        let path = self.chat_prefs_path(path);
        self.prefs.chats.entry(path).or_default().pinned = pinned;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(home: &Path) -> Pui {
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(egui::Context::default()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.prefs.chats.clear();
        app.open_pins(Some(home.to_path_buf()));
        app
    }
    fn temp() -> PathBuf {
        std::env::temp_dir().join(format!("pui-pins-{}", uuid::Uuid::new_v4()))
    }
    fn pinned(app: &Pui, path: &Path) -> bool {
        app.chat_prefs(path).is_some_and(|meta| meta.pinned)
    }

    #[test]
    fn stale_windows_and_reset_settings_never_unpin_a_chat() {
        let home = temp();
        let (a, b) = (Path::new("/fixture/a.jsonl"), Path::new("/fixture/b.jsonl"));
        let mut first = window(&home);
        let mut stale = window(&home);
        first.set_pinned(a, true);
        assert!(!pinned(&stale, a));
        // The other window acts on its old view; both pins survive.
        stale.set_pinned(b, true);
        assert!(pinned(&stale, a) && pinned(&stale, b));
        first.pins.checked = None;
        first.pins.seen = None;
        first.poll_pins();
        assert!(pinned(&first, a) && pinned(&first, b));
        // Empty preferences, as after a reset, still restore every pin.
        let mut reopened = window(&home);
        assert!(pinned(&reopened, a) && pinned(&reopened, b));
        reopened.set_pinned(a, false);
        let reopened = window(&home);
        assert!(!pinned(&reopened, a) && pinned(&reopened, b));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn earlier_pins_are_adopted_and_a_damaged_file_keeps_them() {
        let home = temp();
        let chat = Path::new("/fixture/old.jsonl");
        let mut app = window(&temp());
        app.prefs.chats.entry(chat.into()).or_default().pinned = true;
        app.open_pins(Some(home.clone()));
        assert!(pinned(&window(&home), chat));
        fs::write(file(&home), "{broken").unwrap();
        app.pins.checked = None;
        app.pins.seen = None;
        app.poll_pins();
        assert!(pinned(&app, chat));
        app.set_pinned(Path::new("/fixture/new.jsonl"), true);
        assert!(pinned(&window(&home), chat));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn unreadable_settings_are_copied_before_they_are_replaced() {
        let dir = temp();
        fs::create_dir_all(&dir).unwrap();
        let saved = dir.join("app.ron");
        assert!(keep_unreadable_settings(&saved).is_none());
        fs::write(&saved, "{\"preferences\": \"(bad").unwrap();
        let copy = keep_unreadable_settings(&saved).unwrap();
        assert_eq!(fs::read(copy).unwrap(), fs::read(&saved).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn updates_under_the_other_path_spelling_do_not_hide_the_pin() {
        crate::runtime::with_session_path_alias(
            Path::new("/fixture"),
            Path::new("/Fixture"),
            || {
                let mut app = window(&temp());
                app.pins = Default::default();
                app.set_pinned(Path::new("/Fixture/chat.jsonl"), true);
                let other = Path::new("/fixture/chat.jsonl");
                app.record_session_origin(other, crate::remote::SessionOrigin::desktop());
                assert!(pinned(&app, other));
            },
        );
    }
}
