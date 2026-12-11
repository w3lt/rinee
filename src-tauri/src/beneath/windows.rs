//! The Windows half of [`super`]: `NtCreateFile` relative to a folder's
//! handle (its `RootDirectory`), which Win32 has no call for.

use std::ffi::{OsStr, OsString, c_void};
use std::fs;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
    FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_NO_MORE_FILES, HANDLE, NTSTATUS, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_TAG_INFO, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FULL_DIR_INFO, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_TRAVERSE, FileAttributeTagInfo, FileDispositionInfo, FileFullDirectoryInfo,
    FileFullDirectoryRestartInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    MAXIMUM_REPARSE_DATA_BUFFER_SIZE, SYNCHRONIZE, SetFileInformationByHandle,
};
use windows_sys::Win32::System::IO::{DeviceIoControl, IO_STATUS_BLOCK};
use windows_sys::Win32::System::Ioctl::FSCTL_GET_REPARSE_POINT;

use super::{Kind, check_name, reparse};

/// What a folder is opened with to reach what is in it, as on Unix: to
/// pass through it, not to list it.
const TRAVERSE: u32 = FILE_TRAVERSE | FILE_READ_ATTRIBUTES;

/// Shared as Rust's own files are, so that rinee never keeps another app
/// from renaming or removing a file it has open.
const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

/// The flag of a reparse tag that makes it a link (a name surrogate).
const NAME_SURROGATE: u32 = 0x2000_0000;

/// The reparse tag of a Unix socket, which is not a file to read.
const AF_UNIX: u32 = 0x8000_0023;

/// An open folder.
#[derive(Debug)]
pub struct Dir(OwnedHandle);

/// A file as it was found, to check that what is opened is that file.
#[derive(Debug)]
pub struct Found {
    volume: u32,
    index: u64,
}

fn nt(status: NTSTATUS) -> io::Result<()> {
    if status >= 0 {
        return Ok(());
    }
    // SAFETY: a plain translation of a status code.
    Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32))
}

fn win32(ok: windows_sys::core::BOOL) -> io::Result<()> {
    if ok != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

fn not_a_file() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "not a file")
}

fn wide(name: &OsStr) -> io::Result<Vec<u16>> {
    check_name(name)?;
    Ok(name.encode_wide().collect())
}

/// Opens `name` in the folder `root`, or `root` itself again if `name` is
/// empty, with `NtCreateFile`, which reaches it from `root`'s handle, not
/// by a path. Synchronous, and shared as Rust's files are.
fn open_at(
    root: HANDLE,
    name: &[u16],
    access: u32,
    disposition: u32,
    options: u32,
    attributes: u32,
    security: *const c_void,
) -> io::Result<OwnedHandle> {
    let length = u16::try_from(std::mem::size_of_val(name)).map_err(|_| io::ErrorKind::InvalidInput)?;
    let object_name = UNICODE_STRING { Length: length, MaximumLength: length, Buffer: name.as_ptr().cast_mut() };
    let object = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: root,
        ObjectName: &object_name,
        // As Win32 opens files: names differing in case alone are one.
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: security.cast(),
        SecurityQualityOfService: null(),
    };
    let mut handle: HANDLE = null_mut();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: every pointer is to a live local; the name outlives the call.
    nt(unsafe {
        NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &object,
            &mut status,
            null(),
            attributes,
            SHARE_ALL,
            disposition,
            options | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    })?;
    // SAFETY: just opened, and owned by nothing else.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// What the open `handle` is, a link not followed.
fn kind_of(handle: &impl AsRawHandle) -> io::Result<Kind> {
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: an open handle and a buffer of the size given.
    win32(unsafe {
        GetFileInformationByHandleEx(
            handle.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    })?;
    Ok(kind_from(info.FileAttributes, info.ReparseTag))
}

/// What a file of `attributes`, and `tag` if a reparse point, is: a link
/// only if its tag says so; a file kept in the cloud, say, is a file.
fn kind_from(attributes: u32, tag: u32) -> Kind {
    let reparse = attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    if reparse && tag & NAME_SURROGATE != 0 {
        Kind::Link
    } else if reparse && tag == AF_UNIX {
        Kind::Other
    } else if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        Kind::Dir
    } else {
        Kind::File
    }
}

fn found(handle: &impl AsRawHandle) -> io::Result<Found> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: an open handle and a buffer for its answer.
    win32(unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) })?;
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok(Found { volume: info.dwVolumeSerialNumber, index })
}

impl Dir {
    /// Opens the folder at `path`, following links on the way: the path of
    /// a root, which the user chose.
    pub fn open(path: &Path) -> io::Result<Dir> {
        let file = fs::OpenOptions::new()
            .access_mode(TRAVERSE | SYNCHRONIZE)
            .share_mode(SHARE_ALL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        Self::checked(OwnedHandle::from(file))
    }

    /// `handle` if it is a folder, not a link.
    fn checked(handle: OwnedHandle) -> io::Result<Dir> {
        match kind_of(&handle)? {
            Kind::Dir => Ok(Dir(handle)),
            _ => Err(io::Error::from_raw_os_error(267)), // ERROR_DIRECTORY
        }
    }

    /// Opens `name`, not following it if a link.
    fn open_at(&self, name: &OsStr, access: u32, options: u32) -> io::Result<OwnedHandle> {
        let options = options | FILE_OPEN_REPARSE_POINT;
        open_at(self.0.as_raw_handle(), &wide(name)?, access, FILE_OPEN, options, 0, null())
    }

    /// This folder, as another handle.
    pub fn try_clone(&self) -> io::Result<Dir> {
        Ok(Dir(self.0.try_clone()?))
    }

    /// What `name` is, not followed if a link.
    pub fn kind(&self, name: &OsStr) -> io::Result<Kind> {
        kind_of(&self.open_at(name, FILE_READ_ATTRIBUTES, 0)?)
    }

    /// What `name` leads to, followed if a link: only to show it, never to
    /// open it.
    pub fn followed_kind(&self, name: &OsStr) -> io::Result<Kind> {
        let handle = open_at(self.0.as_raw_handle(), &wide(name)?, FILE_READ_ATTRIBUTES, FILE_OPEN, 0, 0, null())?;
        kind_of(&handle)
    }

    /// The folder `name`, never a link to one.
    pub fn dir(&self, name: &OsStr) -> io::Result<Dir> {
        Self::checked(self.open_at(name, TRAVERSE, 0)?)
    }

    /// The file `name`, looked at: an error unless it is a file.
    pub fn look(&self, name: &OsStr) -> io::Result<Found> {
        let handle = self.open_at(name, FILE_READ_ATTRIBUTES, 0)?;
        if kind_of(&handle)? != Kind::File {
            return Err(not_a_file());
        }
        found(&handle)
    }

    /// Opens the file `name`, which `found` describes: an error if
    /// something else is there now, such as a link put in its place.
    pub fn open_found(&self, name: &OsStr, was: &Found, write: bool) -> io::Result<fs::File> {
        let file = self.file(name, write)?;
        let now = found(&file)?;
        if (now.volume, now.index) != (was.volume, was.index) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the file was replaced"));
        }
        Ok(file)
    }

    /// The file `name`, never a link or a folder.
    pub fn file(&self, name: &OsStr, write: bool) -> io::Result<fs::File> {
        let access = if write { FILE_GENERIC_WRITE } else { FILE_GENERIC_READ };
        let handle = self.open_at(name, access | FILE_READ_ATTRIBUTES, FILE_NON_DIRECTORY_FILE)?;
        match kind_of(&handle)? {
            Kind::File => Ok(fs::File::from(handle)),
            _ => Err(not_a_file()),
        }
    }

    /// The file `name` leads to, followed if a link, wherever it leads:
    /// still only a file.
    pub fn followed_file(&self, name: &OsStr) -> io::Result<fs::File> {
        let root = self.0.as_raw_handle();
        let access = FILE_GENERIC_READ | FILE_READ_ATTRIBUTES;
        let handle = open_at(root, &wide(name)?, access, FILE_OPEN, FILE_NON_DIRECTORY_FILE, 0, null())?;
        match kind_of(&handle)? {
            Kind::File => Ok(fs::File::from(handle)),
            _ => Err(not_a_file()),
        }
    }

    /// Where the link `name` leads, from its reparse data: an error of kind
    /// `InvalidData` if it is not a relative symbolic link.
    pub fn read_link(&self, name: &OsStr) -> io::Result<PathBuf> {
        let handle = self.open_at(name, FILE_READ_ATTRIBUTES, 0)?;
        let mut data = vec![0u8; MAXIMUM_REPARSE_DATA_BUFFER_SIZE as usize];
        let mut read = 0;
        // SAFETY: a synchronous handle and a buffer of the size given.
        win32(unsafe {
            DeviceIoControl(
                handle.as_raw_handle(),
                FSCTL_GET_REPARSE_POINT,
                null(),
                0,
                data.as_mut_ptr().cast(),
                data.len() as u32,
                &mut read,
                null_mut(),
            )
        })?;
        let data = data.get(..read as usize).ok_or(io::ErrorKind::InvalidData)?;
        reparse::link_target(data)
            .map(PathBuf::from)
            .map_err(|refused| io::Error::new(io::ErrorKind::InvalidData, format!("{refused:?} link")))
    }

    /// The names in the folder and what each is, links not followed.
    pub fn entries(&self) -> io::Result<Vec<(OsString, Kind)>> {
        // The folder itself, opened again to be listed.
        let options = FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT;
        let listing = open_at(self.0.as_raw_handle(), &[], FILE_LIST_DIRECTORY, FILE_OPEN, options, 0, null())?;
        // Entries are 8-byte aligned in it.
        let mut buf = vec![0u64; 8192];
        let mut out = Vec::new();
        let mut class = FileFullDirectoryRestartInfo;
        loop {
            // SAFETY: an open folder and a buffer of the size given.
            let ok = unsafe {
                GetFileInformationByHandleEx(
                    listing.as_raw_handle(),
                    class,
                    buf.as_mut_ptr().cast(),
                    size_of_val(buf.as_slice()) as u32,
                )
            };
            if ok == 0 {
                let e = io::Error::last_os_error();
                return if e.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) { Ok(out) } else { Err(e) };
            }
            class = FileFullDirectoryInfo;
            read_entries(&buf, &mut out)?;
        }
    }

    /// Makes the folder `name`.
    pub fn create_dir(&self, name: &OsStr) -> io::Result<()> {
        let root = self.0.as_raw_handle();
        open_at(root, &wide(name)?, FILE_LIST_DIRECTORY, FILE_CREATE, FILE_DIRECTORY_FILE, 0, null()).map(drop)
    }

    /// Makes the file `name`, which must not exist yet, not even as a link.
    pub fn create_new(&self, name: &OsStr) -> io::Result<fs::File> {
        let root = self.0.as_raw_handle();
        let options = FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT;
        let handle =
            open_at(root, &wide(name)?, FILE_GENERIC_WRITE, FILE_CREATE, options, FILE_ATTRIBUTE_NORMAL, null())?;
        Ok(fs::File::from(handle))
    }

    /// Removes the file `name`: an error if it is a folder or a link.
    pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        let handle = self.open_at(name, DELETE | FILE_READ_ATTRIBUTES, FILE_NON_DIRECTORY_FILE)?;
        if kind_of(&handle)? != Kind::File {
            return Err(not_a_file());
        }
        let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        // SAFETY: an open handle and the information of the size given.
        win32(unsafe {
            SetFileInformationByHandle(
                handle.as_raw_handle(),
                FileDispositionInfo,
                (&raw const info).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        })
    }
}

/// Adds the entries in `buf`, as `GetFileInformationByHandleEx` lists a
/// folder, to `out`, every offset checked.
fn read_entries(buf: &[u64], out: &mut Vec<(OsString, Kind)>) -> io::Result<()> {
    let bytes = size_of_val(buf);
    let header = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileName);
    let mut at = 0;
    loop {
        if at + header > bytes || !at.is_multiple_of(8) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: in bounds, and 8-byte aligned as the struct needs.
        let entry = unsafe { &*buf.as_ptr().cast::<u8>().add(at).cast::<FILE_FULL_DIR_INFO>() };
        let length = entry.FileNameLength as usize;
        if at + header + length > bytes || !length.is_multiple_of(2) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: in bounds, as checked, and 2-byte aligned.
        let name =
            unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(at + header).cast::<u16>(), length / 2) };
        let name = OsString::from_wide(name);
        if name != "." && name != ".." {
            // A reparse point's tag is in place of the size of its extended
            // attributes.
            out.push((name, kind_from(entry.FileAttributes, entry.EaSize)));
        }
        match entry.NextEntryOffset as usize {
            0 => return Ok(()),
            next => at += next,
        }
    }
}
