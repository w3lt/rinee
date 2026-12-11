//! Files reached through open folders, never by a path checked earlier.
//!
//! A path is checked, then used: another process that can write to the
//! folders on it can swap a file or a folder between the two, to have rinee
//! read or write outside the document's folder, or wait forever on a FIFO.
//! Here a folder is opened once, as a [`Dir`], and everything in it is
//! reached from that handle, one name at a time: a name is looked at
//! without following it, then opened without following it and without
//! waiting, and what was opened must be what was looked at. The caller gets
//! the open file, and never uses its path again.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::ops::ControlFlow;
use std::path::{Component, Path, PathBuf};

#[cfg(unix)]
#[path = "unix.rs"]
mod sys;
#[cfg(windows)]
#[path = "windows.rs"]
mod sys;

#[cfg(any(windows, test))]
mod reparse;

pub use sys::Dir;

/// What a name in a folder is, a link not followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Link,
    /// A FIFO, a device or a socket: never opened.
    Other,
}

/// What a walk does with each folder: given its path from where the walk
/// began, the folder and what is in it, it returns the names of the
/// folders in it to walk into, or `Break` to stop.
pub type Visitor<'a> = dyn FnMut(&Path, &Dir, Vec<(OsString, Kind)>) -> ControlFlow<(), Vec<OsString>> + 'a;

/// Where a path leads: in a folder, as its path from there, the folder and
/// the name; or at a folder, this one if `None`.
enum Place {
    In(PathBuf, Dir, OsString),
    At(Option<Dir>),
}

/// The most links followed in resolving one path, as Unix allows.
const MAX_LINKS: usize = 32;

/// Why a path was not resolved.
#[derive(Debug)]
pub enum Unresolved {
    /// It leads out of the folder: by `..`, a link that does, a link that
    /// names a place of its own (a root, a drive, a share), or too many
    /// links.
    Outside,
    /// Some part of it is not there.
    NotFound,
    Io(io::Error),
}

impl From<io::Error> for Unresolved {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Unresolved::NotFound,
            _ => Unresolved::Io(e),
        }
    }
}

impl Dir {
    /// Where the relative path `rel` leads in this folder, one part at a
    /// time, each from the folder before it: the folder its last part is
    /// in, and that part's name, not a link. Links are followed as long as
    /// they stay in this folder, `..` never leaves it, and no folder is
    /// reached by a path. Also where that is from here, for showing it.
    pub fn resolve(&self, rel: &Path) -> Result<(PathBuf, Dir, OsString), Unresolved> {
        match self.follow(rel)? {
            Place::In(path, dir, name) => Ok((path, dir, name)),
            // It ends at a folder, not in one, such as with `..`.
            Place::At(_) => Err(Unresolved::Outside),
        }
    }

    /// The folder the relative path `rel` leads to in this folder, as
    /// [`resolve`](Self::resolve) follows it: this one itself, should it
    /// lead back here.
    pub fn resolve_dir(&self, rel: &Path) -> Result<Dir, Unresolved> {
        match self.follow(rel)? {
            Place::In(_, parent, name) => Ok(parent.dir(&name)?),
            Place::At(Some(dir)) => Ok(dir),
            Place::At(None) => Ok(self.try_clone()?),
        }
    }

    /// Where `rel` leads, for [`resolve`](Self::resolve) and
    /// [`resolve_dir`](Self::resolve_dir).
    fn follow(&self, rel: &Path) -> Result<Place, Unresolved> {
        // What is left to resolve, its next part last.
        let mut left: Vec<OsString> = Vec::new();
        push_parts(&mut left, rel)?;
        // The folders opened so far from here, each from the one before, and
        // their names.
        let mut opened: Vec<(OsString, Dir)> = Vec::new();
        let mut links = 0;
        while let Some(part) = left.pop() {
            if part == ".." {
                // Back to the folder before, as it was opened: `..` itself
                // is never opened, nor is a folder opened again by name.
                opened.pop().ok_or(Unresolved::Outside)?;
                continue;
            }
            let here = opened.last().map_or(self, |(_, dir)| dir);
            match here.kind(&part)? {
                Kind::Link => {
                    links += 1;
                    if links > MAX_LINKS {
                        return Err(Unresolved::Outside);
                    }
                    let target = here.read_link(&part).map_err(|e| match e.kind() {
                        io::ErrorKind::InvalidData => Unresolved::Outside,
                        _ => Unresolved::from(e),
                    })?;
                    push_parts(&mut left, &target)?;
                }
                Kind::Dir if !left.is_empty() => {
                    let dir = here.dir(&part)?;
                    #[cfg(test)]
                    tests::opened(&part);
                    opened.push((part, dir));
                }
                // A file, or a folder, or anything else, last: the caller
                // opens it as what it needs.
                _ if left.is_empty() => {
                    let path = opened.iter().map(|(name, _)| name).chain([&part]).collect();
                    let dir = match opened.pop() {
                        Some((_, dir)) => dir,
                        None => self.try_clone()?,
                    };
                    return Ok(Place::In(path, dir, part));
                }
                // A file where a folder should be.
                _ => return Err(Unresolved::NotFound),
            }
        }
        Ok(Place::At(opened.pop().map(|(_, dir)| dir)))
    }

    /// Walks the folders under this one, level by level, nearest first, and
    /// no deeper than `depth` folders below it: `visit` is given each
    /// folder's path from here, the folder and what is in it, and returns
    /// the names of the folders in it to walk into, in order, or `Break` to
    /// stop. Each is opened from the one it is in, and not if a link: one
    /// swapped for a link since it was listed is passed over, as is one
    /// that can't be read. The folders open at once are those on the way to
    /// the one visited: at most `depth`, however many there are.
    pub fn walk(&self, depth: usize, visit: &mut Visitor) {
        let mut level = vec![PathBuf::new()];
        // The folders open, on the way to the one visited.
        let mut open: Vec<(OsString, Dir)> = Vec::new();
        for below in 0..=depth {
            let mut next = Vec::new();
            for path in &level {
                let names: Vec<&OsStr> = path.iter().collect();
                let kept = open.iter().zip(&names).take_while(|((open, _), name)| open == *name).count();
                open.truncate(kept);
                for name in &names[kept..] {
                    match open.last().map_or(self, |(_, dir)| dir).dir(name) {
                        Ok(dir) => open.push((name.to_os_string(), dir)),
                        Err(_) => break,
                    }
                }
                if open.len() != names.len() {
                    continue;
                }
                let here = open.last().map_or(self, |(_, dir)| dir);
                let Ok(entries) = here.entries() else { continue };
                match visit(path, here, entries) {
                    ControlFlow::Break(()) => return,
                    ControlFlow::Continue(folders) if below < depth => {
                        next.extend(folders.into_iter().map(|name| path.join(name)));
                    }
                    ControlFlow::Continue(_) => {}
                }
            }
            if next.is_empty() {
                return;
            }
            level = next;
        }
    }

    /// The file at `rel`, as a walk from here found it: every folder on the
    /// way a folder, not a link, and the last part a file. A link as the
    /// last part is followed only if `follow`, wherever it leads, for the
    /// fonts installed on the system, some of which are links.
    pub fn walked_file(&self, rel: &Path, follow: bool) -> io::Result<fs::File> {
        let mut parts: Vec<&OsStr> = rel.iter().collect();
        let name = parts.pop().ok_or(io::ErrorKind::InvalidInput)?;
        let mut folder: Option<Dir> = None;
        for part in parts {
            folder = Some(folder.as_ref().unwrap_or(self).dir(part)?);
        }
        let folder = folder.as_ref().unwrap_or(self);
        if follow { folder.followed_file(name) } else { folder.file(name, false) }
    }
}

/// Adds the parts of `path` to `left`, its first part last: an error if it
/// names a place of its own, a root, a drive or a share.
fn push_parts(left: &mut Vec<OsString>, path: &Path) -> Result<(), Unresolved> {
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => parts.push(name.to_owned()),
            Component::ParentDir => parts.push(OsString::from("..")),
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return Err(Unresolved::Outside),
        }
    }
    left.extend(parts.into_iter().rev());
    Ok(())
}

/// Names for a new, hidden file beside `name`, for its next contents, to
/// try in turn until one is free: none can be foreseen, so nothing can be
/// put there first.
fn temp_names(name: &OsStr) -> impl Iterator<Item = OsString> {
    use std::hash::{BuildHasher, Hasher};
    (0..16u32).map(move |attempt| {
        // Seeded at random for each process, and differently each time.
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u32(attempt);
        let mut tmp = OsString::from(".");
        tmp.push(name);
        tmp.push(format!(".{:016x}.rinee-tmp", h.finish()));
        tmp
    })
}

/// The error of a save refused because the file is read-only.
#[derive(Debug)]
struct ReadOnly;

impl std::fmt::Display for ReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the file is read-only")
    }
}

impl std::error::Error for ReadOnly {}

fn read_only() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, ReadOnly)
}

/// Whether a save failed because the file is read-only.
pub fn is_read_only(e: &io::Error) -> bool {
    e.get_ref().is_some_and(<dyn std::error::Error + Send + Sync>::is::<ReadOnly>)
}

/// The error of a file written in place that was swapped since it was
/// found.
fn replaced_while_saved(e: io::Error) -> io::Error {
    match e.kind() {
        io::ErrorKind::InvalidInput => io::Error::other("the file was replaced while being saved"),
        _ => e,
    }
}

/// Refuses a name that is not one part of a path: a handle reaches only
/// what is directly in its folder.
fn check_name(name: &OsStr) -> std::io::Result<()> {
    let bytes = name.as_encoded_bytes();
    let separator = |b: &u8| *b == b'/' || *b == 0 || (cfg!(windows) && matches!(*b, b'\\' | b':'));
    if name.is_empty() || name == "." || name == ".." || bytes.iter().any(separator) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a name in the folder"));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// What a test does as `follow` opens a folder, given its name.
    type Hook = Box<dyn FnMut(&OsStr)>;

    std::thread_local! {
        /// Called with the name of each folder `follow` opens on the way, for
        /// a test to change the folders right then.
        static OPENED: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) fn opened(name: &OsStr) {
        OPENED.with_borrow_mut(|hook| {
            if let Some(hook) = hook {
                hook(name)
            }
        });
    }

    /// Runs `f` with `hook` called as `follow` opens each folder.
    fn when_opened<T>(hook: impl FnMut(&OsStr) + 'static, f: impl FnOnce() -> T) -> T {
        OPENED.set(Some(Box::new(hook)));
        let result = f();
        OPENED.set(None);
        result
    }

    /// A new, empty folder for one test.
    pub(crate) fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rinee-beneath-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Runs `f`, which must not wait on the FIFO at `fifo`: if it still
    /// runs after a few seconds, the FIFO is opened for writing, which lets
    /// it go, and the test fails rather than hangs.
    #[cfg(unix)]
    pub(crate) fn within<T: Send + 'static>(fifo: &Path, f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || _ = tx.send(f()));
        rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or_else(|_| {
            let _ = fs::OpenOptions::new().read(true).write(true).open(fifo);
            panic!("blocked on the FIFO at {}", fifo.display())
        })
    }

    #[cfg(unix)]
    pub(crate) fn mkfifo(path: &Path) {
        assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
    }

    /// Makes `link` a link to `target`, read from the link's folder: on
    /// Windows a folder's link if that is a folder. `false`, said, where
    /// this account can't make links (Windows without Developer Mode), for
    /// the test to stop there.
    pub(crate) fn symlink(target: impl AsRef<Path>, link: &Path) -> bool {
        let target = target.as_ref();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(target, link);
        #[cfg(windows)]
        let made = if link.parent().unwrap().join(target).is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        };
        match made {
            Ok(()) => true,
            // ERROR_PRIVILEGE_NOT_HELD
            Err(e) if cfg!(windows) && e.raw_os_error() == Some(1314) => {
                eprintln!("skipped: this account can't make links");
                false
            }
            Err(e) => panic!("{}: {e}", link.display()),
        }
    }

    #[test]
    fn names_are_single_parts() {
        for bad in ["", ".", "..", "a/b", "a\0b"] {
            assert!(check_name(OsStr::new(bad)).is_err(), "{bad:?}");
        }
        assert!(check_name(OsStr::new("a b.png")).is_ok());
        assert_eq!(check_name(OsStr::new("a:b")).is_err(), cfg!(windows));
        assert_eq!(check_name(OsStr::new("a\\b")).is_err(), cfg!(windows));
    }

    /// What `rel` resolves to in `dir`: its path from there and what the
    /// file holds.
    fn read(dir: &Dir, rel: &str) -> Result<(PathBuf, String), Unresolved> {
        let (path, parent, name) = dir.resolve(Path::new(rel))?;
        let file = parent.file(&name, false).map_err(Unresolved::Io)?;
        Ok((path, std::io::read_to_string(file).unwrap()))
    }

    #[test]
    fn links_in_the_folder_are_followed_and_no_others() {
        let d = temp_dir("resolve");
        let root = d.join("doc");
        let (assets, deep) = (root.join("assets"), root.join("assets").join("deep"));
        fs::create_dir_all(&deep).unwrap();
        fs::write(assets.join("a.png"), "inside").unwrap();
        fs::write(d.join("secret.png"), "outside").unwrap();
        let up = |p: &str| Path::new("..").join(p);
        let made = [
            symlink(Path::new("assets").join("a.png"), &root.join("in.png")),
            symlink("assets", &root.join("media")),
            symlink(up("a.png"), &deep.join("back.png")),
            symlink(up("secret.png"), &root.join("out.png")),
            symlink("..", &root.join("up")),
            symlink(assets.join("a.png"), &root.join("absolute.png")),
            symlink("loop.png", &root.join("loop.png")),
        ];
        if made.contains(&false) {
            return;
        }
        let dir = Dir::open(&root).unwrap();
        let inside = |rel: &str| read(&dir, rel).unwrap();
        let a = Path::new("assets").join("a.png");
        assert_eq!(inside("in.png"), (a.clone(), "inside".to_owned()));
        assert_eq!(inside("media/a.png"), (a.clone(), "inside".to_owned()));
        assert_eq!(inside("assets/deep/back.png"), (a.clone(), "inside".to_owned()));
        assert_eq!(inside("assets/deep/../a.png"), (a.clone(), "inside".to_owned()));
        for rel in ["out.png", "up/secret.png", "../secret.png", "absolute.png", "loop.png", "assets/..", "."] {
            assert!(matches!(read(&dir, rel), Err(Unresolved::Outside)), "{rel}");
        }
        assert!(matches!(read(&dir, "missing.png"), Err(Unresolved::NotFound)));
        assert!(matches!(read(&dir, "missing/a.png"), Err(Unresolved::NotFound)));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn no_more_than_32_links_are_followed() {
        let d = temp_dir("resolve-many");
        fs::write(d.join("a.png"), "x").unwrap();
        // l0 leads to l1, and so on, l32 to the file: 33 links from l0.
        for n in 0..33 {
            let next = if n == 32 { "a.png".to_owned() } else { format!("l{}", n + 1) };
            if !symlink(next, &d.join(format!("l{n}"))) {
                return;
            }
        }
        let dir = Dir::open(&d).unwrap();
        assert!(read(&dir, "l1").is_ok());
        assert!(matches!(read(&dir, "l0"), Err(Unresolved::Outside)));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_folder_is_resolved_to_be_made_or_used() {
        let d = temp_dir("resolve-dir");
        fs::create_dir_all(d.join("media")).unwrap();
        if !symlink("media", &d.join("assets")) {
            return;
        }
        let dir = Dir::open(&d).unwrap();
        let (path, parent, name) = dir.resolve(Path::new("assets")).unwrap();
        assert_eq!((path, name.as_os_str()), (PathBuf::from("media"), OsStr::new("media")));
        assert!(parent.dir(&name).is_ok());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_walk_goes_level_by_level_no_deeper_than_asked() {
        let d = temp_dir("walk");
        for f in [["a", "c", "x"], ["b", "d", "y"]] {
            fs::create_dir_all(d.join(f[0]).join(f[1]).join(f[2])).unwrap();
        }
        let mut seen = Vec::new();
        Dir::open(&d).unwrap().walk(1, &mut |path, _, entries| {
            seen.push(path.to_path_buf());
            ControlFlow::Continue(entries.into_iter().filter(|(_, k)| *k == Kind::Dir).map(|(n, _)| n).collect())
        });
        seen.sort();
        assert_eq!(seen, ["", "a", "b"].map(PathBuf::from));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_walk_enters_no_folder_swapped_for_a_link() {
        let (d, outside) = (temp_dir("walk-swap"), temp_dir("walk-swap-outside"));
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("sub").join("b.rin"), "inside").unwrap();
        fs::write(outside.join("c.rin"), "outside").unwrap();
        let mut seen = Vec::new();
        let mut linked = true;
        Dir::open(&d).unwrap().walk(8, &mut |path, _, entries| {
            if path.as_os_str().is_empty() {
                // Listed as a folder, then swapped for a link out.
                fs::rename(d.join("sub"), d.join("moved")).unwrap();
                linked = symlink(&outside, &d.join("sub"));
            }
            seen.extend(entries.iter().map(|(n, _)| path.join(n)));
            ControlFlow::Continue(entries.into_iter().filter(|(_, k)| *k == Kind::Dir).map(|(n, _)| n).collect())
        });
        if linked {
            assert_eq!(seen, [PathBuf::from("sub")]);
        }
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[test]
    fn a_walk_stops_when_asked() {
        let d = temp_dir("walk-stop");
        fs::create_dir_all(d.join("a").join("b")).unwrap();
        let mut visits = 0;
        Dir::open(&d).unwrap().walk(8, &mut |_, _, _| {
            visits += 1;
            ControlFlow::Break(())
        });
        assert_eq!(visits, 1);
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_walked_file_is_read_through_no_link_unless_asked() {
        let (d, outside) = (temp_dir("walked"), temp_dir("walked-outside"));
        fs::create_dir_all(d.join("a")).unwrap();
        fs::write(outside.join("f.ttf"), "outside").unwrap();
        fs::write(d.join("a").join("own.ttf"), "own").unwrap();
        std::os::unix::fs::symlink(outside.join("f.ttf"), d.join("a").join("linked.ttf")).unwrap();
        std::os::unix::fs::symlink("/dev/zero", d.join("a").join("zero.ttf")).unwrap();
        mkfifo(&d.join("a").join("pipe.ttf"));
        let dir = Dir::open(&d).unwrap();
        let read =
            |rel: &str, follow| dir.walked_file(Path::new(rel), follow).map(|f| std::io::read_to_string(f).unwrap());
        assert_eq!(read("a/own.ttf", false).unwrap(), "own");
        assert!(read("a/linked.ttf", false).is_err());
        assert_eq!(read("a/linked.ttf", true).unwrap(), "outside");
        let fifo = d.join("a").join("pipe.ttf");
        let refused = within(&fifo, move || {
            let dir = Dir::open(&d).unwrap();
            [
                dir.walked_file(Path::new("a/zero.ttf"), true).is_err(),
                dir.walked_file(Path::new("a/pipe.ttf"), true).is_err(),
            ]
        });
        assert_eq!(refused, [true, true]);
        fs::remove_dir_all(fifo.parent().unwrap().parent().unwrap()).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[test]
    fn a_save_replaces_the_file_whole() {
        let d = temp_dir("save");
        fs::write(d.join("a.rin"), "old").unwrap();
        let dir = Dir::open(&d).unwrap();
        dir.write_atomic("a.rin".as_ref(), b"new").unwrap();
        dir.write_atomic("b.rin".as_ref(), b"made").unwrap();
        assert_eq!(fs::read_to_string(d.join("a.rin")).unwrap(), "new");
        assert_eq!(fs::read_to_string(d.join("b.rin")).unwrap(), "made");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2, "temp file left behind");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_save_lands_in_the_folder_opened() {
        let (d, outside) = (temp_dir("save-swap"), temp_dir("save-swap-outside"));
        fs::create_dir_all(d.join("a")).unwrap();
        let dir = Dir::open(&d.join("a")).unwrap();
        // The folder moved, and a link out put in its place, once opened.
        fs::rename(d.join("a"), d.join("b")).unwrap();
        if !symlink(&outside, &d.join("a")) {
            return;
        }
        dir.write_atomic("x.rin".as_ref(), b"saved").unwrap();
        assert_eq!(fs::read_to_string(d.join("b").join("x.rin")).unwrap(), "saved");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "saved outside");
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_where_a_file_is_saved_is_replaced_unopened() {
        let d = temp_dir("save-fifo");
        let fifo = d.join("x.rin");
        mkfifo(&fifo);
        let at = d.clone();
        within(&fifo, move || Dir::open(&at).unwrap().write_atomic("x.rin".as_ref(), b"saved")).unwrap();
        assert_eq!(fs::read_to_string(&fifo).unwrap(), "saved");
        // Nor waited on when the folder can't take a temporary copy.
        use std::os::unix::fs::PermissionsExt;
        fs::remove_file(&fifo).unwrap();
        mkfifo(&fifo);
        fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
        let at = d.clone();
        let saved = within(&fifo, move || Dir::open(&at).unwrap().write_atomic("x.rin".as_ref(), b"saved"));
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        // Refused; or, for one the folder's permissions don't bind (root),
        // replaced all the same.
        if saved.is_ok() {
            assert_eq!(fs::read_to_string(&fifo).unwrap(), "saved");
        }
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_temporary_copy_of_a_file_is_private_until_it_takes_its_place() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp_dir("save-private");
        let dir = Dir::open(&d).unwrap();
        let (tmp, _) = dir.new_beside("a.rin".as_ref(), true).unwrap();
        assert_eq!(fs::metadata(d.join(&tmp)).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(tmp.to_str().unwrap().starts_with(".a.rin.") && tmp.to_str().unwrap().ends_with(".rinee-tmp"));
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn fifos_and_devices_in_place_are_refused_unopened() {
        let d = temp_dir("in-place");
        mkfifo(&d.join("pipe.csv"));
        std::os::unix::fs::symlink("/dev/zero", d.join("zero.csv")).unwrap();
        let dir = Dir::open(&d).unwrap();
        assert_eq!(dir.kind("pipe.csv".as_ref()).unwrap(), Kind::Other);
        assert_eq!(dir.kind("zero.csv".as_ref()).unwrap(), Kind::Link);
        let fifo = d.join("pipe.csv");
        let refused = within(&fifo, move || {
            let dir = Dir::open(&d).unwrap();
            [dir.file("pipe.csv".as_ref(), false).is_err(), dir.file("zero.csv".as_ref(), false).is_err()]
        });
        assert_eq!(refused, [true, true]);
        fs::remove_dir_all(fifo.parent().unwrap()).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_swapped_in_after_the_check_does_not_block() {
        let d = temp_dir("fifo-swap");
        let p = d.join("s.csv");
        for write in [false, true] {
            fs::write(&p, "a\n1\n").unwrap();
            let dir = Dir::open(&d).unwrap();
            let found = dir.look("s.csv".as_ref()).unwrap();
            // Swapped once it was looked at, before it is opened.
            fs::remove_file(&p).unwrap();
            mkfifo(&p);
            let opened = within(&p, move || dir.open_found("s.csv".as_ref(), &found, write).map(drop));
            assert!(opened.is_err(), "write: {write}");
            fs::remove_file(&p).unwrap();
        }
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_link_swapped_in_after_the_check_is_not_followed() {
        let (d, outside) = (temp_dir("link-swap"), temp_dir("link-swap-outside"));
        fs::write(outside.join("secret.csv"), "keep").unwrap();
        let p = d.join("s.csv");
        fs::write(&p, "a\n1\n").unwrap();
        let dir = Dir::open(&d).unwrap();
        let found = dir.look("s.csv".as_ref()).unwrap();
        fs::remove_file(&p).unwrap();
        if !symlink(outside.join("secret.csv"), &p) {
            return;
        }
        assert!(dir.open_found("s.csv".as_ref(), &found, false).is_err());
        assert!(dir.open_found("s.csv".as_ref(), &found, true).is_err());
        assert_eq!(fs::read_to_string(outside.join("secret.csv")).unwrap(), "keep");
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[test]
    fn a_file_swapped_for_another_after_the_check_is_refused() {
        let d = temp_dir("file-swap");
        fs::write(d.join("s.csv"), "first").unwrap();
        fs::write(d.join("other.csv"), "second").unwrap();
        let dir = Dir::open(&d).unwrap();
        let found = dir.look("s.csv".as_ref()).unwrap();
        fs::rename(d.join("other.csv"), d.join("s.csv")).unwrap();
        let err = dir.open_found("s.csv".as_ref(), &found, false).unwrap_err();
        assert_eq!(err.to_string(), "the file was replaced");
        // A fresh look finds the one there now.
        assert_eq!(std::io::read_to_string(dir.file("s.csv".as_ref(), false).unwrap()).unwrap(), "second");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_folder_swapped_after_it_was_opened_is_still_the_one_read() {
        let (d, outside) = (temp_dir("dir-swap"), temp_dir("dir-swap-outside"));
        fs::create_dir_all(d.join("a")).unwrap();
        fs::write(d.join("a").join("x.csv"), "inside").unwrap();
        fs::write(outside.join("x.csv"), "outside").unwrap();
        let a = Dir::open(&d).unwrap().dir("a".as_ref()).unwrap();
        fs::rename(d.join("a"), d.join("moved")).unwrap();
        if !symlink(&outside, &d.join("a")) {
            return;
        }
        assert_eq!(std::io::read_to_string(a.file("x.csv".as_ref(), false).unwrap()).unwrap(), "inside");
        // And a folder that is a link now is not opened as one.
        assert_eq!(Dir::open(&d).unwrap().kind("a".as_ref()).unwrap(), Kind::Link);
        assert!(Dir::open(&d).unwrap().dir("a".as_ref()).is_err());
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_can_only_be_passed_through_is_still_used() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp_dir("search-only");
        fs::create_dir_all(d.join("a")).unwrap();
        fs::write(d.join("a/x.png"), "x").unwrap();
        fs::set_permissions(d.join("a"), fs::Permissions::from_mode(0o311)).unwrap();
        let read = Dir::open(&d).unwrap().dir("a".as_ref()).and_then(|a| a.file("x.png".as_ref(), false));
        fs::set_permissions(d.join("a"), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(read.is_ok(), "{read:?}");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_folder_lists_its_names_and_what_they_are() {
        let d = temp_dir("entries");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("a.rin"), "x").unwrap();
        if !(symlink("a.rin", &d.join("link.rin")) && symlink("sub", &d.join("to-sub"))) {
            return;
        }
        #[cfg(unix)]
        mkfifo(&d.join("pipe"));
        let dir = Dir::open(&d).unwrap();
        let mut entries = dir.entries().unwrap();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let names: Vec<(&str, Kind)> = entries.iter().map(|(n, k)| (n.to_str().unwrap(), *k)).collect();
        let mut expected =
            vec![("a.rin", Kind::File), ("link.rin", Kind::Link), ("sub", Kind::Dir), ("to-sub", Kind::Link)];
        if cfg!(unix) {
            expected.insert(2, ("pipe", Kind::Other));
        }
        assert_eq!(names, expected);
        assert_eq!(dir.followed_kind("to-sub".as_ref()).unwrap(), Kind::Dir);
        assert_eq!(dir.followed_kind("link.rin".as_ref()).unwrap(), Kind::File);
        assert_eq!(dir.read_link("to-sub".as_ref()).unwrap(), Path::new("sub"));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_folder_is_resolved_however_it_ends() {
        let d = temp_dir("resolve-ends");
        fs::create_dir_all(d.join("a/b")).unwrap();
        fs::write(d.join("f"), "").unwrap();
        let dir = Dir::open(&d).unwrap();
        let names = |dir: Dir| {
            let mut names: Vec<_> = dir.entries().unwrap().into_iter().map(|(name, _)| name).collect();
            names.sort();
            names
        };
        assert_eq!(names(dir.resolve_dir("a".as_ref()).unwrap()), ["b"]);
        assert_eq!(names(dir.resolve_dir("a/b/..".as_ref()).unwrap()), ["b"]);
        assert_eq!(names(dir.resolve_dir("a/..".as_ref()).unwrap()), ["a", "f"]);
        assert!(matches!(dir.resolve_dir("..".as_ref()), Err(Unresolved::Outside)));
        assert!(matches!(dir.resolve_dir("f".as_ref()), Err(Unresolved::NotFound)));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_folder_gone_back_to_is_the_one_opened() {
        let d = temp_dir("back-to-opened");
        fs::create_dir_all(d.join("a/b")).unwrap();
        fs::write(d.join("a/f"), "opened").unwrap();
        fs::create_dir_all(d.join("other/b")).unwrap();
        fs::write(d.join("other/f"), "put in its place").unwrap();
        let dir = Dir::open(&d).unwrap();
        // Once `b` is opened, `a` is moved and another folder put there:
        // Windows refuses to move a folder with one in it open, which keeps
        // it where it is.
        let swap = {
            let d = d.clone();
            move |name: &OsStr| {
                if name != "b" {
                    return;
                }
                match fs::rename(d.join("a"), d.join("moved")) {
                    Ok(()) => fs::rename(d.join("other"), d.join("a")).unwrap(),
                    Err(e) if cfg!(windows) && e.kind() == io::ErrorKind::PermissionDenied => {}
                    Err(e) => panic!("{e}"),
                }
            }
        };
        let (_, folder, name) = when_opened(swap, || dir.resolve("a/b/../f".as_ref())).unwrap();
        assert_eq!(std::io::read_to_string(folder.file(&name, false).unwrap()).unwrap(), "opened");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_folder_is_not_opened_as_a_file() {
        let d = temp_dir("folder-as-file");
        fs::create_dir(d.join("assets")).unwrap();
        let err = Dir::open(&d).unwrap().file("assets".as_ref(), false).unwrap_err();
        assert_eq!((err.kind(), err.to_string()), (io::ErrorKind::InvalidInput, "not a file".to_owned()));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn files_are_made_and_removed_in_the_folder_only() {
        let (d, outside) = (temp_dir("make"), temp_dir("make-outside"));
        let dir = Dir::open(&d).unwrap();
        dir.create_dir("assets".as_ref()).unwrap();
        assert_eq!(dir.create_dir("assets".as_ref()).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        use std::io::Write;
        dir.create_new("a.png".as_ref()).unwrap().write_all(b"x").unwrap();
        assert_eq!(dir.create_new("a.png".as_ref()).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        // Never through a link put where the new file goes.
        fs::write(outside.join("keep"), "keep").unwrap();
        if !symlink(outside.join("keep"), &d.join("b.png")) {
            return;
        }
        assert!(dir.create_new("b.png".as_ref()).is_err());
        assert_eq!(fs::read_to_string(outside.join("keep")).unwrap(), "keep");
        // A file is removed; a folder, or a link's target, is not.
        dir.remove_file("a.png".as_ref()).unwrap();
        assert!(!d.join("a.png").exists());
        assert!(dir.remove_file("assets".as_ref()).is_err());
        assert!(dir.remove_file("b.png".as_ref()).is_err());
        assert!(outside.join("keep").exists());
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    /// What a save on Windows keeps of the file it replaces.
    #[cfg(windows)]
    mod windows_saves {
        use super::*;
        use std::os::windows::fs::MetadataExt;
        use std::process::Command;

        fn save(d: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
            Dir::open(d).unwrap().write_atomic(name.as_ref(), bytes)
        }

        #[test]
        fn a_save_keeps_named_streams() {
            let d = temp_dir("save-streams");
            let (p, zone) = (d.join("a.rin"), d.join("a.rin:Zone.Identifier"));
            fs::write(&p, "old").unwrap();
            fs::write(&zone, "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
            save(&d, "a.rin", b"new").unwrap();
            assert_eq!(fs::read_to_string(&p).unwrap(), "new");
            assert_eq!(fs::read_to_string(&zone).unwrap(), "[ZoneTransfer]\r\nZoneId=3\r\n");
            assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "temp file left behind");
            fs::remove_dir_all(d).ok();
        }

        #[test]
        fn a_stream_that_cannot_be_copied_fails_the_save() {
            use std::os::windows::fs::OpenOptionsExt;
            let d = temp_dir("save-stream-held");
            let (p, zone) = (d.join("a.rin"), d.join("a.rin:Zone.Identifier"));
            fs::write(&p, "old").unwrap();
            fs::write(&zone, "ZoneId=3").unwrap();
            // Held by another app that shares it with nobody.
            let held = fs::OpenOptions::new().read(true).share_mode(0).open(&zone).unwrap();
            assert!(save(&d, "a.rin", b"new").is_err());
            drop(held);
            assert_eq!(fs::read_to_string(&p).unwrap(), "old");
            assert_eq!(fs::read_to_string(&zone).unwrap(), "ZoneId=3");
            assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "temp file left behind");
            fs::remove_dir_all(d).ok();
        }

        #[test]
        fn a_save_keeps_creation_time_and_attributes() {
            use std::os::windows::fs::FileTimesExt;
            let d = temp_dir("save-basic");
            let p = d.join("a.rin");
            fs::write(&p, "old").unwrap();
            let created = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
            let times = fs::FileTimes::new().set_created(created);
            fs::File::options().write(true).open(&p).unwrap().set_times(times).unwrap();
            assert!(Command::new("attrib").arg("+h").arg(&p).status().unwrap().success());
            save(&d, "a.rin", b"new").unwrap();
            let meta = fs::metadata(&p).unwrap();
            assert_eq!(meta.created().unwrap(), created);
            // FILE_ATTRIBUTE_HIDDEN
            assert_ne!(meta.file_attributes() & 2, 0, "no longer hidden");
            assert_eq!(fs::read_to_string(&p).unwrap(), "new");
            fs::remove_dir_all(d).ok();
        }

        #[test]
        fn a_file_another_app_reads_is_saved() {
            let d = temp_dir("save-held");
            let p = d.join("a.rin");
            fs::write(&p, "old").unwrap();
            // Open as Rust and most apps open files: letting it be replaced.
            let reader = fs::File::open(&p).unwrap();
            save(&d, "a.rin", b"new").unwrap();
            drop(reader);
            assert_eq!(fs::read_to_string(&p).unwrap(), "new");
            fs::remove_dir_all(d).ok();
        }

        #[test]
        fn an_encrypted_or_compressed_file_stays_so() {
            let d = temp_dir("save-efs");
            let p = d.join("a.rin");
            // FILE_ATTRIBUTE_ENCRYPTED, FILE_ATTRIBUTE_COMPRESSED
            for (tool, flag, attribute) in [("cipher", "/e", 0x4000), ("compact", "/c", 0x800)] {
                fs::write(&p, "old").unwrap();
                let made = Command::new(tool).arg(flag).arg(&p).output().is_ok_and(|o| o.status.success());
                if !made || fs::metadata(&p).unwrap().file_attributes() & attribute == 0 {
                    eprintln!("skipped: {tool} {flag} does not work here");
                    continue;
                }
                save(&d, "a.rin", b"new").unwrap();
                assert_ne!(fs::metadata(&p).unwrap().file_attributes() & attribute, 0, "{tool}");
                assert_eq!(fs::read_to_string(&p).unwrap(), "new");
                fs::remove_file(&p).unwrap();
            }
            fs::remove_dir_all(d).ok();
        }

        #[test]
        fn a_save_keeps_a_short_name() {
            use std::os::windows::ffi::OsStrExt;
            let d = temp_dir("save-short");
            let p = d.join("a long document name.rin");
            fs::write(&p, "old").unwrap();
            let set = Command::new("fsutil").args(["file", "setshortname"]).arg(&p).arg("KEPT~9.RIN").output();
            if !set.is_ok_and(|o| o.status.success()) {
                eprintln!("skipped: this volume keeps no short names");
                return;
            }
            save(&d, "a long document name.rin", b"new").unwrap();
            let long: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
            let mut short = vec![0u16; 1024];
            // SAFETY: a NUL-terminated path and a buffer of the size given.
            let n = unsafe {
                windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(long.as_ptr(), short.as_mut_ptr(), 1024)
            };
            let short = String::from_utf16_lossy(&short[..n as usize]);
            assert!(short.ends_with("KEPT~9.RIN"), "{short}");
            fs::remove_dir_all(d).ok();
        }
    }
}
