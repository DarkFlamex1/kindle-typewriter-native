//! Notes as plain .md files, and the thread that saves them.
//!
//! A vault is a folder of notes inside the notes folder. It may have a password,
//! which only the app asks for: the files stay plain text.
//!
//! Every save writes the text twice. First to a buffer outside the notes
//! folder, then to the note itself, each as a new file that takes the old one's
//! place once it is safely on the disk. If the Kindle dies at any point, one of
//! the two is whole, and `recover` puts it back at the next start.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// What a typed character becomes in a name: letters, numbers, - and _ stay,
/// a space becomes -, and nothing else is allowed.
pub fn name_char(c: char) -> Option<char> {
    match c {
        ' ' => Some('-'),
        _ if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
        _ => None,
    }
}

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// Keeps a vault's password, salted and hashed. Deleting it removes the password.
const PASSWORD: &str = ".password";

/// What the notes outside any vault are called, so no vault can be.
pub const LOOSE: &str = "Notes";

fn password_hash(salt: u64, password: &str) -> u64 {
    hash(&[&salt.to_le_bytes(), password.as_bytes()].concat())
}

#[derive(Clone, Default)]
pub struct Store {
    notes: PathBuf,
    buffers: PathBuf,
}

/// Flushes the names in a folder. Not every filesystem can, and then the files
/// themselves are still flushed.
fn sync_dir(path: &Path) {
    let _ = File::open(path).and_then(|d| d.sync_all());
}

/// `None` if there is no such file.
fn read_if_there(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl Store {
    pub fn open(notes: &str, buffers: &str) -> io::Result<Store> {
        let store = Store { notes: notes.into(), buffers: buffers.into() };
        fs::create_dir_all(&store.notes)?;
        fs::create_dir_all(&store.buffers)?;
        Ok(store)
    }

    /// The names of the vaults, in alphabetical order.
    pub fn vaults(&self) -> io::Result<Vec<String>> {
        let mut found: Vec<String> = fs::read_dir(&self.notes)?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.'))
            .collect();
        found.sort_by_key(|name| name.to_lowercase());
        Ok(found)
    }

    /// The notes in a vault. Its buffers are apart from all others, so that
    /// lost text can't come back anywhere else.
    pub fn vault(&self, name: &str) -> io::Result<Store> {
        let store = Store { notes: self.notes.join(name), buffers: self.buffers.join(name) };
        fs::create_dir_all(&store.buffers)?;
        Ok(store)
    }

    /// Returns the name, which gets a number if it is taken. An empty
    /// password means none.
    pub fn create_vault(&self, wanted: &str, password: &str) -> io::Result<String> {
        let clean: String = wanted.chars().filter_map(name_char).collect();
        let clean = if clean.is_empty() { "vault" } else { &clean };
        let name = (1..)
            .map(|n| if n == 1 { clean.to_string() } else { format!("{clean}-{n}") })
            .find(|name| !name.eq_ignore_ascii_case(LOOSE) && !self.notes.join(name).exists())
            .unwrap();
        let folder = self.notes.join(&name);
        fs::create_dir(&folder)?;
        if !password.is_empty() {
            let salt = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |t| t.as_nanos() as u64);
            let line = format!("{salt:016x} {:016x}\n", password_hash(salt, password));
            let written = File::create(folder.join(PASSWORD)).and_then(|mut f| {
                f.write_all(line.as_bytes())?;
                f.sync_all()
            });
            if let Err(e) = written {
                // Better no vault than one that is open to everyone.
                let _ = fs::remove_dir_all(&folder);
                return Err(e);
            }
            sync_dir(&folder);
        }
        sync_dir(&self.notes);
        Ok(name)
    }

    pub fn locked(&self, vault: &str) -> bool {
        self.notes.join(vault).join(PASSWORD).try_exists().unwrap_or(true)
    }

    pub fn unlocks(&self, vault: &str, password: &str) -> bool {
        let Ok(line) = fs::read_to_string(self.notes.join(vault).join(PASSWORD)) else { return false };
        let mut parts = line.split_whitespace().map(|p| u64::from_str_radix(p, 16).ok());
        match (parts.next().flatten(), parts.next().flatten()) {
            (Some(salt), Some(sum)) => password_hash(salt, password) == sum,
            _ => false,
        }
    }

    /// `recover`, here and in every vault. Returns the vault and name of each.
    pub fn recover_all(&self) -> io::Result<Vec<(Option<String>, String)>> {
        let mut recovered: Vec<_> = self.recover()?.into_iter().map(|name| (None, name)).collect();
        for entry in fs::read_dir(&self.buffers)?.flatten() {
            let vault = entry.file_name().to_string_lossy().into_owned();
            // Without its folder, the vault was removed or renamed on a laptop.
            // Its text stays in the buffer, out of sight.
            if entry.file_type()?.is_dir() && self.notes.join(&vault).is_dir() {
                for name in self.vault(&vault)?.recover()? {
                    recovered.push((Some(vault.clone()), name));
                }
            }
        }
        Ok(recovered)
    }

    fn note(&self, name: &str) -> PathBuf {
        self.notes.join(format!("{name}.md"))
    }

    fn buffer(&self, name: &str) -> PathBuf {
        self.buffers.join(format!("{name}.md"))
    }

    /// Names without .md, the last written first.
    pub fn list(&self) -> io::Result<Vec<String>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(&self.notes)?.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let Some(name) = file.strip_suffix(".md") else { continue };
            // Macs leave files like ._note.md on USB drives.
            if let (false, Ok(meta)) = (name.starts_with('.') || name.is_empty(), entry.metadata()) {
                if meta.is_file() {
                    found.push((std::cmp::Reverse(meta.modified().ok()), name.to_string()));
                }
            }
        }
        found.sort();
        Ok(found.into_iter().map(|f| f.1).collect())
    }

    /// A name that is free, made only of characters that names can have.
    fn free_name(&self, wanted: &str) -> String {
        let clean: String = wanted.chars().filter_map(name_char).collect();
        let clean = if clean.is_empty() { "untitled" } else { &clean };
        (1..)
            .map(|n| if n == 1 { clean.to_string() } else { format!("{clean}-{n}") })
            .find(|name| !self.note(name).exists())
            .unwrap()
    }

    /// Returns the new name, which gets a number if another note has it.
    pub fn rename(&self, old: &str, wanted: &str) -> io::Result<String> {
        let clean: String = wanted.chars().filter_map(name_char).collect();
        // The Kindle's disk ignores case, so there the old name looks taken.
        let new = if clean.eq_ignore_ascii_case(old) { clean } else { self.free_name(wanted) };
        fs::rename(self.note(old), self.note(&new))?;
        sync_dir(&self.notes);
        Ok(new)
    }

    /// Removes a note that has nothing in it.
    pub fn remove_empty(&self, name: &str) {
        if fs::metadata(self.note(name)).is_ok_and(|m| m.len() == 0) {
            let _ = fs::remove_file(self.note(name));
        }
    }

    pub fn create(&self, wanted: &str) -> io::Result<String> {
        let name = self.free_name(wanted);
        File::create_new(self.note(&name))?.sync_all()?;
        sync_dir(&self.notes);
        Ok(name)
    }

    pub fn load(&self, name: &str) -> io::Result<String> {
        String::from_utf8(fs::read(self.note(name))?)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "it is not UTF-8 text"))
    }

    /// The new contents take the old file's place in one step.
    fn replace(&self, path: &Path, parts: &[&[u8]]) -> io::Result<()> {
        let temp = self.buffers.join("writing.tmp");
        let mut file = File::create(&temp)?;
        for part in parts {
            file.write_all(part)?;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        path.parent().map(sync_dir);
        Ok(())
    }

    /// `base` is the hash of the note as it was last read or saved.
    fn save(&self, name: &str, text: &str, base: u64) -> io::Result<()> {
        let head = format!("typewriter {base:016x} {:016x}\n", hash(text.as_bytes()));
        self.replace(&self.buffer(name), &[head.as_bytes(), text.as_bytes()])?;
        if let Some(there) = read_if_there(&self.note(name))? {
            let there = hash(&there);
            if there != base && there != hash(text.as_bytes()) {
                // Something else changed the file while it was open here.
                let other = self.free_name(&format!("{name}-other-version"));
                println!("{name:?} was changed elsewhere, keeping that as {other:?}");
                fs::rename(self.note(name), self.note(&other))?;
            }
        }
        self.replace(&self.note(name), &[text.as_bytes()])
    }

    fn drop_buffer(&self, name: &str) {
        let _ = fs::remove_file(self.buffer(name));
    }

    /// Buffers are removed when a note is closed. One that is still here means
    /// the program ended early, so check that the note has everything.
    pub fn recover(&self) -> io::Result<Vec<String>> {
        let mut recovered = Vec::new();
        for entry in fs::read_dir(&self.buffers)?.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let Some(name) = file.strip_suffix(".md") else { continue };
            if entry.file_type()?.is_dir() {
                continue;
            }
            let bytes = fs::read(entry.path())?;
            let Some((base, text)) = parse_buffer(&bytes) else {
                // Cut off while it was written, so the note wasn't touched yet.
                println!("buffer for {name:?} is damaged, the note stays as it is");
                fs::rename(entry.path(), entry.path().with_extension("damaged"))?;
                continue;
            };
            let note = read_if_there(&self.note(name))?.unwrap_or_default();
            if note != text {
                let to = if note.is_empty() || hash(&note) == base {
                    name.to_string()
                } else {
                    // The note was damaged, or edited on a laptop since. Keep both.
                    self.free_name(&format!("{name}-recovered"))
                };
                self.replace(&self.note(&to), &[text])?;
                println!("recovered {to:?}");
                recovered.push(to);
            }
            self.drop_buffer(name);
        }
        Ok(recovered)
    }
}

fn parse_buffer(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let end = bytes.iter().position(|&c| c == b'\n')?;
    let mut head = std::str::from_utf8(&bytes[..end]).ok()?.split(' ');
    if head.next()? != "typewriter" {
        return None;
    }
    let mut number = || u64::from_str_radix(head.next()?, 16).ok();
    let (base, sum) = (number()?, number()?);
    let text = &bytes[end + 1..];
    (hash(text) == sum).then_some((base, text))
}

#[derive(Default)]
struct Work {
    /// Where the open note is
    store: Store,
    waiting: Option<(String, String)>,
    busy: bool,
    error: Option<String>,
    /// The open note's name, and its hash on the disk
    open: Option<(String, u64)>,
}

/// Saves in its own thread, because waiting for the disk would hold up typing.
pub struct Saver {
    work: Arc<(Mutex<Work>, Condvar)>,
}

impl Saver {
    pub fn start(store: Store) -> Saver {
        let work: Arc<(Mutex<Work>, Condvar)> = Default::default();
        work.0.lock().unwrap().store = store;
        let shared = work.clone();
        std::thread::spawn(move || {
            let (lock, bell) = &*shared;
            let mut work = lock.lock().unwrap();
            loop {
                let Some((name, text)) = work.waiting.take() else {
                    work = bell.wait(work).unwrap();
                    continue;
                };
                let base = work.open.as_ref().filter(|o| o.0 == name).map_or(0, |o| o.1);
                work.busy = true;
                let disk = work.store.clone();
                drop(work);
                let result = disk.save(&name, &text, base);
                work = lock.lock().unwrap();
                work.busy = false;
                match result {
                    Ok(()) => {
                        work.error = None;
                        work.open = Some((name, hash(text.as_bytes())));
                    }
                    Err(e) => {
                        println!("saving {name:?} failed: {e}");
                        work.error = Some(e.to_string());
                    }
                }
                bell.notify_all();
            }
        });
        Saver { work }
    }

    /// Save somewhere else from now on. Call after `finish`.
    pub fn switch(&self, store: Store) {
        self.work.0.lock().unwrap().store = store;
    }

    /// Call with the text as it was read, before the first `save`.
    pub fn opened(&self, name: &str, text: &str) {
        let mut work = self.work.0.lock().unwrap();
        work.open = Some((name.to_string(), hash(text.as_bytes())));
        work.error = None;
    }

    /// Returns at once. A newer text replaces one that is still waiting.
    pub fn save(&self, name: &str, text: String) {
        self.work.0.lock().unwrap().waiting = Some((name.to_string(), text));
        self.work.1.notify_all();
    }

    pub fn error(&self) -> Option<String> {
        self.work.0.lock().unwrap().error.clone()
    }

    /// Wait until everything is on the disk.
    pub fn finish(&self, longest: Duration) -> Result<(), String> {
        let (lock, bell) = &*self.work;
        let end = Instant::now() + longest;
        let mut work = lock.lock().unwrap();
        while work.busy || work.waiting.is_some() {
            let Some(left) = end.checked_duration_since(Instant::now()) else {
                return Err("the disk is too slow".to_string());
            };
            work = bell.wait_timeout(work, left).unwrap().0;
        }
        work.error.clone().map_or(Ok(()), Err)
    }

    /// Call after `finish`, when the note itself is known to be whole.
    pub fn closed(&self, name: &str) {
        self.work.0.lock().unwrap().store.drop_buffer(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Temp(PathBuf, Store);

    impl Temp {
        fn new() -> Temp {
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let n = COUNT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("typewriter-{}-{n}", std::process::id()));
            let path = |p: &str| dir.join(p).to_string_lossy().into_owned();
            let store = Store::open(&path("writing"), &path("buffers")).unwrap();
            Temp(dir, store)
        }

        fn put(&self, name: &str, text: &str) {
            fs::write(self.1.note(name), text).unwrap();
        }

        fn buffer(&self, name: &str, base: &str, text: &str) {
            let head = format!("typewriter {:016x} {:016x}\n", hash(base.as_bytes()), hash(text.as_bytes()));
            fs::write(self.1.buffer(name), head + text).unwrap();
        }

        fn names(&self) -> Vec<String> {
            let mut names = self.1.list().unwrap();
            names.sort();
            names
        }

        fn no_buffers(&self) -> bool {
            fs::read_dir(&self.1.buffers).unwrap().count() == 0
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn names_are_free_and_safe() {
        let t = Temp::new();
        assert_eq!(t.1.create("a/b: c?").unwrap(), "ab-c");
        assert_eq!(t.1.create("day").unwrap(), "day");
        assert_eq!(t.1.create("day").unwrap(), "day-2");
        assert_eq!(t.1.create("..").unwrap(), "untitled");
        t.put("._day", "");
        fs::write(t.1.notes.join("other.txt"), "").unwrap();
        assert_eq!(t.names(), ["ab-c", "day", "day-2", "untitled"]);
    }

    #[test]
    fn renames_without_overwriting() {
        let t = Temp::new();
        t.put("My old note", "a");
        t.put("day", "b");
        assert_eq!(t.1.rename("My old note", "day").unwrap(), "day-2");
        assert_eq!(t.1.rename("day", "Day").unwrap(), "Day");
        assert_eq!((t.1.load("day-2").unwrap(), t.1.load("Day").unwrap()), ("a".into(), "b".into()));
        t.1.remove_empty("Day");
        assert_eq!(t.names(), ["Day", "day-2"]);
    }

    #[test]
    fn vaults_are_folders_with_an_optional_password() {
        let t = Temp::new();
        assert_eq!(t.1.create_vault("komputer", "se cret").unwrap(), "komputer");
        assert_eq!(t.1.create_vault("open", "").unwrap(), "open");
        assert_eq!(t.1.create_vault("open", "").unwrap(), "open-2");
        assert_eq!(t.1.create_vault("notes", "").unwrap(), "notes-2");
        assert_eq!(t.1.vaults().unwrap(), ["komputer", "notes-2", "open", "open-2"]);
        assert!(t.1.locked("komputer") && !t.1.locked("open"));
        assert!(t.1.unlocks("komputer", "se cret"));
        assert!(!t.1.unlocks("komputer", "secret") && !t.1.unlocks("komputer", ""));
        let file = fs::read_to_string(t.1.notes.join("komputer/.password")).unwrap();
        assert!(!file.contains("se cret"));
        t.1.vault("komputer").unwrap().create("day").unwrap();
        assert_eq!(t.1.vault("komputer").unwrap().list().unwrap(), ["day"]);
        assert!(t.names().is_empty());
    }

    #[test]
    fn lost_text_comes_back_in_its_own_vault() {
        let t = Temp::new();
        t.1.create_vault("a", "pw").unwrap();
        let vault = t.1.vault("a").unwrap();
        fs::write(vault.buffer("n"), format!("typewriter {:016x} {:016x}\nsecret", hash(b""), hash(b"secret"))).unwrap();
        fs::create_dir_all(t.1.buffers.join("gone")).unwrap();
        assert_eq!(t.1.recover_all().unwrap(), [(Some("a".to_string()), "n".to_string())]);
        assert_eq!(vault.load("n").unwrap(), "secret");
        assert!(t.names().is_empty());
        assert_eq!(t.1.vaults().unwrap(), ["a"]);
    }

    #[test]
    fn saves_and_cleans_up() {
        let t = Temp::new();
        t.put("n", "old");
        let saver = Saver::start(t.1.clone());
        saver.opened("n", "old");
        for i in 0..20 {
            saver.save("n", format!("text {i}"));
        }
        saver.finish(Duration::from_secs(5)).unwrap();
        assert_eq!(t.1.load("n").unwrap(), "text 19");
        saver.closed("n");
        assert!(t.no_buffers());
        assert_eq!(t.names(), ["n"]);
    }

    #[test]
    fn keeps_a_version_changed_elsewhere() {
        let t = Temp::new();
        t.put("n", "old");
        let saver = Saver::start(t.1.clone());
        saver.opened("n", "old");
        t.put("n", "from the laptop");
        saver.save("n", "from here".into());
        saver.finish(Duration::from_secs(5)).unwrap();
        assert_eq!(t.1.load("n").unwrap(), "from here");
        assert_eq!(t.1.load("n-other-version").unwrap(), "from the laptop");
    }

    #[test]
    fn reports_a_failed_save_and_then_a_good_one() {
        let t = Temp::new();
        let saver = Saver::start(t.1.clone());
        saver.opened("n", "");
        fs::remove_dir_all(&t.1.buffers).unwrap();
        saver.save("n", "x".into());
        assert!(saver.finish(Duration::from_secs(5)).is_err());
        assert!(saver.error().is_some());
        fs::create_dir(&t.1.buffers).unwrap();
        saver.save("n", "x".into());
        assert_eq!(saver.finish(Duration::from_secs(5)), Ok(()));
        assert_eq!(saver.error(), None);
    }

    #[test]
    fn recovers_a_lost_save() {
        let t = Temp::new();
        // Died between the buffer and the note; note emptied; note gone.
        t.put("late", "old");
        t.buffer("late", "old", "new");
        t.put("emptied", "");
        t.buffer("emptied", "old", "new");
        t.buffer("gone", "old", "new");
        // Died after both were written.
        t.put("fine", "new");
        t.buffer("fine", "old", "new");
        let mut got = t.1.recover().unwrap();
        got.sort();
        assert_eq!(got, ["emptied", "gone", "late"]);
        for name in ["late", "emptied", "gone", "fine"] {
            assert_eq!(t.1.load(name).unwrap(), "new", "{name}");
        }
        assert!(t.no_buffers());
    }

    #[test]
    fn recovery_never_overwrites_other_text() {
        let t = Temp::new();
        t.put("n", "edited on the laptop");
        t.buffer("n", "old", "new");
        assert_eq!(t.1.recover().unwrap(), ["n-recovered"]);
        assert_eq!(t.1.load("n").unwrap(), "edited on the laptop");
        assert_eq!(t.1.load("n-recovered").unwrap(), "new");
    }

    #[test]
    fn a_damaged_buffer_is_not_used() {
        let t = Temp::new();
        t.put("n", "good");
        t.buffer("n", "good", "good and more");
        let bytes = fs::read(t.1.buffer("n")).unwrap();
        fs::write(t.1.buffer("n"), &bytes[..bytes.len() - 3]).unwrap();
        assert!(t.1.recover().unwrap().is_empty());
        assert_eq!(t.1.load("n").unwrap(), "good");
    }
}
