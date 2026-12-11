//! The Unix half of [`super`]: `openat` and its kin, relative to a folder's
//! descriptor.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use libc::c_int;

use super::{Kind, check_name, read_only, replaced_while_saved, temp_names};

/// How a folder is opened to reach what is in it: to search it, not to
/// read it, so that one that can be passed through but not listed still
/// can be, as with a path.
#[cfg(target_os = "macos")]
const SEARCH: c_int = libc::O_SEARCH;
#[cfg(any(target_os = "linux", target_os = "android"))]
const SEARCH: c_int = libc::O_PATH;
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
const SEARCH: c_int = libc::O_RDONLY;

/// An open folder.
#[derive(Debug)]
pub struct Dir(OwnedFd);

/// A file as it was found, to check that what is opened is that file.
#[derive(Debug)]
pub struct Found {
    dev: libc::dev_t,
    ino: libc::ino_t,
}

fn cvt(r: c_int) -> io::Result<c_int> {
    if r == -1 { Err(io::Error::last_os_error()) } else { Ok(r) }
}

fn c_name(name: &OsStr) -> io::Result<CString> {
    check_name(name)?;
    CString::new(name.as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

fn kind_of(mode: libc::mode_t) -> Kind {
    match mode & libc::S_IFMT {
        libc::S_IFREG => Kind::File,
        libc::S_IFDIR => Kind::Dir,
        libc::S_IFLNK => Kind::Link,
        _ => Kind::Other,
    }
}

fn not_a_file() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "not a file")
}

fn fstat(fd: RawFd) -> io::Result<libc::stat> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `fd` is open, and `st` is written whole on success.
    cvt(unsafe { libc::fstat(fd, st.as_mut_ptr()) })?;
    // SAFETY: as above.
    Ok(unsafe { st.assume_init() })
}

impl Dir {
    /// Opens the folder at `path`, following links on the way: the path of
    /// a root, which the user chose.
    pub fn open(path: &Path) -> io::Result<Dir> {
        let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput)?;
        // SAFETY: a NUL-terminated path; the descriptor returned is owned.
        let fd = cvt(unsafe { libc::open(path.as_ptr(), SEARCH | libc::O_DIRECTORY | libc::O_CLOEXEC) })?;
        // SAFETY: just opened, and owned by nothing else.
        Self::checked(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// `fd` if it is a folder.
    fn checked(fd: OwnedFd) -> io::Result<Dir> {
        match kind_of(fstat(fd.as_raw_fd())?.st_mode) {
            Kind::Dir => Ok(Dir(fd)),
            _ => Err(io::Error::from_raw_os_error(libc::ENOTDIR)),
        }
    }

    fn stat(&self, name: &OsStr, follow: bool) -> io::Result<libc::stat> {
        let name = c_name(name)?;
        let flags = if follow { 0 } else { libc::AT_SYMLINK_NOFOLLOW };
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: an open folder, a NUL-terminated name, and `st` written
        // whole on success.
        cvt(unsafe { libc::fstatat(self.0.as_raw_fd(), name.as_ptr(), st.as_mut_ptr(), flags) })?;
        // SAFETY: as above.
        Ok(unsafe { st.assume_init() })
    }

    fn open_at(&self, name: &OsStr, flags: c_int, mode: libc::mode_t) -> io::Result<OwnedFd> {
        let name = c_name(name)?;
        let mode = libc::c_uint::from(mode);
        // SAFETY: an open folder and a NUL-terminated name; the descriptor
        // returned is owned.
        let fd = cvt(unsafe { libc::openat(self.0.as_raw_fd(), name.as_ptr(), flags | libc::O_CLOEXEC, mode) })?;
        // SAFETY: just opened, and owned by nothing else.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// This folder, as another handle.
    pub fn try_clone(&self) -> io::Result<Dir> {
        Ok(Dir(self.0.try_clone()?))
    }

    /// What `name` is, not followed if a link.
    pub fn kind(&self, name: &OsStr) -> io::Result<Kind> {
        Ok(kind_of(self.stat(name, false)?.st_mode))
    }

    /// What `name` leads to, followed if a link: only to show it, never to
    /// open it.
    pub fn followed_kind(&self, name: &OsStr) -> io::Result<Kind> {
        Ok(kind_of(self.stat(name, true)?.st_mode))
    }

    /// The folder `name`, never a link to one.
    pub fn dir(&self, name: &OsStr) -> io::Result<Dir> {
        Self::checked(self.open_at(name, SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW, 0)?)
    }

    /// The file `name`, looked at: an error unless it is a file, so that
    /// nothing else, such as a FIFO or a device, is opened.
    pub fn look(&self, name: &OsStr) -> io::Result<Found> {
        let st = self.stat(name, false)?;
        if kind_of(st.st_mode) != Kind::File {
            return Err(not_a_file());
        }
        Ok(Found { dev: st.st_dev, ino: st.st_ino })
    }

    /// Opens the file `name`, which `found` describes: an error if
    /// something else is there now. A link put in its place is not
    /// followed, and a FIFO is not waited on.
    pub fn open_found(&self, name: &OsStr, found: &Found, write: bool) -> io::Result<fs::File> {
        let access = if write { libc::O_WRONLY } else { libc::O_RDONLY };
        self.open_checked(name, found, access | libc::O_NOFOLLOW)
    }

    /// Opens `name` with `flags`, without waiting: an error unless it is the
    /// file `found` describes.
    fn open_checked(&self, name: &OsStr, found: &Found, flags: c_int) -> io::Result<fs::File> {
        let fd = self.open_at(name, flags | libc::O_NONBLOCK | libc::O_NOCTTY, 0)?;
        let st = fstat(fd.as_raw_fd())?;
        if kind_of(st.st_mode) != Kind::File || (st.st_dev, st.st_ino) != (found.dev, found.ino) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the file was replaced"));
        }
        // Waiting means nothing for a file, but the flag is cleared all the
        // same, as the file is handed on.
        // SAFETY: an open descriptor.
        let flags = cvt(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) })?;
        // SAFETY: as above.
        cvt(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) })?;
        Ok(fs::File::from(fd))
    }

    /// The file `name` leads to, followed if a link, wherever it leads:
    /// still only a file, never waited on.
    pub fn followed_file(&self, name: &OsStr) -> io::Result<fs::File> {
        let st = self.stat(name, true)?;
        if kind_of(st.st_mode) != Kind::File {
            return Err(not_a_file());
        }
        self.open_checked(name, &Found { dev: st.st_dev, ino: st.st_ino }, libc::O_RDONLY)
    }

    /// The file `name`, opened as [`look`](Self::look) then
    /// [`open_found`](Self::open_found) do.
    pub fn file(&self, name: &OsStr, write: bool) -> io::Result<fs::File> {
        self.open_found(name, &self.look(name)?, write)
    }

    /// What the link `name` says, read as it is.
    pub fn read_link(&self, name: &OsStr) -> io::Result<PathBuf> {
        let c = c_name(name)?;
        let mut buf = vec![0u8; 256];
        loop {
            // SAFETY: an open folder, a NUL-terminated name, and a buffer of
            // `buf.len()` bytes.
            let n = unsafe { libc::readlinkat(self.0.as_raw_fd(), c.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
            let n = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
            if n < buf.len() {
                buf.truncate(n);
                return Ok(PathBuf::from(OsString::from_vec(buf)));
            }
            buf.resize(buf.len() * 2, 0);
        }
    }

    /// The names in the folder and what each is, links not followed.
    pub fn entries(&self) -> io::Result<Vec<(OsString, Kind)>> {
        // The folder itself, opened again to be read.
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
        // SAFETY: an open folder and a NUL-terminated name.
        let fd = cvt(unsafe { libc::openat(self.0.as_raw_fd(), c".".as_ptr(), flags) })?;
        // SAFETY: just opened, and owned by nothing else.
        let listing = Listing::new(unsafe { OwnedFd::from_raw_fd(fd) })?;
        let mut out = Vec::new();
        while let Some((name, d_type)) = listing.next()? {
            if name == "." || name == ".." {
                continue;
            }
            let kind = match d_type {
                libc::DT_REG => Kind::File,
                libc::DT_DIR => Kind::Dir,
                libc::DT_LNK => Kind::Link,
                libc::DT_UNKNOWN => match self.kind(&name) {
                    Ok(kind) => kind,
                    // Gone since it was listed.
                    Err(_) => continue,
                },
                _ => Kind::Other,
            };
            out.push((name, kind));
        }
        Ok(out)
    }

    /// Makes the folder `name`.
    pub fn create_dir(&self, name: &OsStr) -> io::Result<()> {
        let name = c_name(name)?;
        // SAFETY: an open folder and a NUL-terminated name.
        cvt(unsafe { libc::mkdirat(self.0.as_raw_fd(), name.as_ptr(), 0o777) }).map(drop)
    }

    /// Makes the file `name`, which must not exist yet, not even as a link.
    pub fn create_new(&self, name: &OsStr) -> io::Result<fs::File> {
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
        Ok(fs::File::from(self.open_at(name, flags, 0o666)?))
    }

    /// Writes the file `name` atomically: a crash mid-write never leaves it
    /// truncated, but for a file in a folder that takes no new file, which
    /// is written in place, as other editors do. A file made read-only is
    /// left alone, and one replaced keeps its permissions. Anything else in its place, such as a link or
    /// a FIFO, is replaced, never written through or waited on. Every step
    /// is taken in this folder, from its handle.
    pub fn write_atomic(&self, name: &OsStr, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let old = self.stat(name, false).ok().filter(|st| kind_of(st.st_mode) == Kind::File);
        if old.as_ref().is_some_and(|st| st.st_mode & 0o222 == 0) {
            return Err(read_only());
        }
        let mut made = None;
        let result = (|| {
            let (tmp, mut file) = match (self.new_beside(name, old.is_some()), &old) {
                // A writable file in a folder that isn't (no room for the
                // temporary copy) is written in place, as other editors do.
                (Err(e), Some(old)) if e.kind() == io::ErrorKind::PermissionDenied => {
                    return self.write_in_place(name, old, bytes);
                }
                (made, _) => made?,
            };
            let tmp = made.insert(tmp);
            if let Some(old) = &old {
                // SAFETY: an open file.
                cvt(unsafe { libc::fchmod(file.as_raw_fd(), old.st_mode & 0o7777) })?;
            }
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            self.rename(tmp, name)
        })();
        if let (Err(_), Some(tmp)) = (&result, &made) {
            let _ = self.remove_file(tmp);
        }
        result
    }

    /// A new, hidden file beside `name`, for its next contents, and its
    /// name. One `replacing` a file is readable by its owner alone, until
    /// it takes that file's permissions, so nobody can open it who couldn't
    /// open the file.
    pub(super) fn new_beside(&self, name: &OsStr, replacing: bool) -> io::Result<(OsString, fs::File)> {
        let mode = if replacing { 0o600 } else { 0o666 };
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
        let mut taken = None;
        for tmp in temp_names(name) {
            match self.open_at(&tmp, flags, mode) {
                Ok(fd) => return Ok((tmp, fs::File::from(fd))),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => taken = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(taken.unwrap_or_else(|| io::ErrorKind::AlreadyExists.into()))
    }

    /// Writes `bytes` over the file `name`, which `old` describes: an error
    /// if something else is there now.
    fn write_in_place(&self, name: &OsStr, old: &libc::stat, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let found = Found { dev: old.st_dev, ino: old.st_ino };
        let mut file = self.open_found(name, &found, true).map_err(replaced_while_saved)?;
        file.set_len(0)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    /// Renames `from` to `to`, both in this folder, over what `to` is.
    fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let (from, to) = (c_name(from)?, c_name(to)?);
        let fd = self.0.as_raw_fd();
        // SAFETY: an open folder and two NUL-terminated names.
        cvt(unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) }).map(drop)
    }

    /// Removes the file `name`: an error if it is a folder or a link.
    pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        self.look(name)?;
        let name = c_name(name)?;
        // SAFETY: an open folder and a NUL-terminated name. Should the file
        // have been swapped for a link since, the link is what goes, never
        // what it leads to.
        cvt(unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), 0) }).map(drop)
    }
}

/// A folder being read, closed when dropped.
struct Listing(*mut libc::DIR);

impl Listing {
    fn new(fd: OwnedFd) -> io::Result<Listing> {
        // SAFETY: an open folder, which the listing owns on success.
        let dir = unsafe { libc::fdopendir(fd.as_raw_fd()) };
        if dir.is_null() {
            return Err(io::Error::last_os_error());
        }
        // The listing closes it now, with `closedir`.
        let _ = fd.into_raw_fd();
        Ok(Listing(dir))
    }

    /// The next entry's name and type, `None` at the end.
    fn next(&self) -> io::Result<Option<(OsString, u8)>> {
        set_errno(0);
        // SAFETY: an open listing.
        let entry = unsafe { libc::readdir(self.0) };
        if entry.is_null() {
            return match io::Error::last_os_error() {
                e if e.raw_os_error() == Some(0) => Ok(None),
                e => Err(e),
            };
        }
        // SAFETY: `readdir` returned it, valid until the next call on this
        // listing; its name is copied out before then.
        let (name, d_type) = unsafe { (CStr::from_ptr((*entry).d_name.as_ptr()), (*entry).d_type) };
        Ok(Some((OsStr::from_bytes(name.to_bytes()).to_owned(), d_type)))
    }
}

impl Drop for Listing {
    fn drop(&mut self) {
        // SAFETY: opened by `fdopendir`, and closed once, here.
        unsafe { libc::closedir(self.0) };
    }
}

/// Sets `errno`, which `readdir` leaves alone at the end of a folder.
fn set_errno(value: c_int) {
    // SAFETY: the calling thread's own `errno`.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    unsafe {
        *libc::__errno_location() = value;
    }
    // SAFETY: the calling thread's own `errno`.
    #[cfg(target_vendor = "apple")]
    unsafe {
        *libc::__error() = value;
    }
}
