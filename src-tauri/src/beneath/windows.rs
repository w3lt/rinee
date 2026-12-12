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
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NAME_INFORMATION, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
    FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_REPARSE_POINT, FILE_RENAME_INFORMATION, FILE_RENAME_POSIX_SEMANTICS,
    FILE_RENAME_REPLACE_IF_EXISTS, FILE_STREAM_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT, FileAlternateNameInformation,
    FileRenameInformation, FileRenameInformationEx, FileStreamInformation, NtCreateFile, NtQueryInformationFile,
    NtQuerySecurityObject, NtSetInformationFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_NO_MORE_FILES, HANDLE, NTSTATUS, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, STATUS_BUFFER_OVERFLOW,
    STATUS_BUFFER_TOO_SMALL, STATUS_FILE_IS_A_DIRECTORY, STATUS_INVALID_INFO_CLASS, STATUS_INVALID_PARAMETER,
    STATUS_NOT_IMPLEMENTED, STATUS_NOT_SUPPORTED, UNICODE_STRING,
};
use windows_sys::Win32::Security::{
    ATTRIBUTE_SECURITY_INFORMATION, DACL_SECURITY_INFORMATION, SE_SACL_PRESENT, SetKernelObjectSecurity,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, COMPRESSION_FORMAT_DEFAULT, DELETE, FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_COMPRESSED,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_ENCRYPTED, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FULL_DIR_INFO,
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, FileAttributeTagInfo, FileBasicInfo, FileDispositionInfo,
    FileFullDirectoryInfo, FileFullDirectoryRestartInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    MAXIMUM_REPARSE_DATA_BUFFER_SIZE, READ_CONTROL, SYNCHRONIZE, SetFileInformationByHandle, SetFileShortNameW,
    WRITE_DAC,
};
use windows_sys::Win32::System::IO::{DeviceIoControl, IO_STATUS_BLOCK};
use windows_sys::Win32::System::Ioctl::{FSCTL_GET_REPARSE_POINT, FSCTL_SET_COMPRESSION};

use super::{Kind, check_name, read_only, reparse, replaced_while_saved, temp_names};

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
    let done = unsafe {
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
    };
    // A folder opened as a file: Windows calls it access denied.
    if done == STATUS_FILE_IS_A_DIRECTORY {
        return Err(not_a_file());
    }
    nt(done)?;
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

    /// The file `name`, looked at: an error unless it is a file. Only the
    /// tests look without opening here: a save takes the identity of the
    /// file it replaces from the handle it holds.
    #[cfg(test)]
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

    /// Writes the file `name` atomically: a crash mid-write never leaves it
    /// truncated, but for a file in a folder that takes no new file, which
    /// is written in place, as other editors do. A file made read-only is
    /// left alone; one replaced keeps
    /// what `ReplaceFileW` kept of it (see [`Old`]), the new file made with
    /// its access list so it is never more open than the file was. Anything
    /// else in its place, such as a link, is replaced, never written
    /// through. Every step is taken from this folder's handle or the files'
    /// own.
    pub fn write_atomic(&self, name: &OsStr, bytes: &[u8]) -> io::Result<()> {
        let old = self.old(name)?;
        if old.as_ref().is_some_and(|old| old.attributes & FILE_ATTRIBUTE_READONLY != 0) {
            return Err(read_only());
        }
        let tmp = match (self.new_beside(name, old.as_ref()), &old) {
            // A writable file in a folder that isn't (no room for the
            // temporary copy) is written in place, as other editors do.
            (Err(e), Some(old)) if e.kind() == io::ErrorKind::PermissionDenied => {
                return self.write_in_place(name, old, bytes);
            }
            (tmp, _) => tmp?,
        };
        let result = self.fill_and_rename(&tmp, name, old, bytes);
        if result.is_err() {
            let _ = delete(&tmp);
        }
        result
    }

    /// The file `name` there now, if it is a file, and what of it a save
    /// keeps.
    fn old(&self, name: &OsStr) -> io::Result<Option<Old>> {
        let handle = match self.open_at(name, FILE_READ_ATTRIBUTES | READ_CONTROL, 0) {
            Ok(handle) => handle,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if kind_of(&handle)? != Kind::File {
            return Ok(None);
        }
        let basic = basic_info(&handle)?;
        Ok(Some(Old {
            attributes: basic.FileAttributes,
            created: basic.CreationTime,
            access: security(&handle, DACL_SECURITY_INFORMATION)?,
            claims: claims(&handle),
            streams: streams(&handle)?,
            short_name: short_name(&handle),
            handle,
        }))
    }

    /// A new, hidden file beside `name`, for its next contents. One
    /// replacing `old` is made with its access list, attributes and
    /// encryption: encrypted from its first byte, and readable by nobody
    /// who couldn't read the file.
    fn new_beside(&self, name: &OsStr, old: Option<&Old>) -> io::Result<OwnedHandle> {
        let kept = FILE_ATTRIBUTE_HIDDEN
            | FILE_ATTRIBUTE_SYSTEM
            | FILE_ATTRIBUTE_ARCHIVE
            | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED
            | FILE_ATTRIBUTE_ENCRYPTED;
        let attributes = old.map_or(0, |old| old.attributes & kept);
        let attributes = if attributes == 0 { FILE_ATTRIBUTE_NORMAL } else { attributes };
        let security = old.map_or(null(), |old| old.access.as_ptr().cast());
        let access = FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE | WRITE_DAC;
        // Backup intent, which `SetFileShortNameW` asks of the handle.
        let options = FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_OPEN_FOR_BACKUP_INTENT;
        let mut taken = None;
        for tmp in temp_names(name) {
            match open_at(self.0.as_raw_handle(), &wide(&tmp)?, access, FILE_CREATE, options, attributes, security) {
                Ok(handle) => return Ok(handle),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => taken = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(taken.unwrap_or_else(|| io::ErrorKind::AlreadyExists.into()))
    }

    /// Gives the new file `tmp` what `old` keeps and `bytes`, then puts it
    /// in the place of `name`.
    fn fill_and_rename(&self, tmp: &OwnedHandle, name: &OsStr, old: Option<Old>, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        if let Some(old) = &old {
            if old.attributes & FILE_ATTRIBUTE_COMPRESSED != 0 {
                compress(tmp)?;
            }
            if let Some(claims) = &old.claims {
                // SAFETY: an open handle with WRITE_DAC, and a descriptor
                // as the system returned it.
                win32(unsafe {
                    SetKernelObjectSecurity(
                        tmp.as_raw_handle(),
                        ATTRIBUTE_SECURITY_INFORMATION,
                        claims.as_ptr().cast_mut().cast(),
                    )
                })?;
            }
            // Every stream, or the save fails: none is lost unsaid.
            for stream in &old.streams {
                let from = open_at(old.handle.as_raw_handle(), stream, FILE_GENERIC_READ, FILE_OPEN, 0, 0, null())?;
                let to = open_at(tmp.as_raw_handle(), stream, FILE_GENERIC_WRITE, FILE_CREATE, 0, 0, null())?;
                io::copy(&mut fs::File::from(from), &mut fs::File::from(to))?;
            }
        }
        let mut file = fs::File::from(tmp.try_clone()?);
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let short_name = old.as_ref().and_then(|old| old.short_name.clone());
        if let Some(old) = old {
            let basic = FILE_BASIC_INFO { CreationTime: old.created, ..Default::default() };
            // SAFETY: an open handle and the information of the size given.
            win32(unsafe {
                SetFileInformationByHandle(
                    tmp.as_raw_handle(),
                    FileBasicInfo,
                    (&raw const basic).cast(),
                    size_of::<FILE_BASIC_INFO>() as u32,
                )
            })?;
            // Closed, so that it can be replaced.
            drop(old);
        }
        self.rename(tmp, &wide(name)?)?;
        // Once the old file has gone, its short name is free to take again.
        // Should another file have taken it since, or the volume keep none,
        // the file keeps the one it was given: the save is done.
        if let Some(mut short_name) = short_name {
            short_name.push(0);
            // SAFETY: an open handle with DELETE and backup intent, and a
            // NUL-terminated name.
            unsafe { SetFileShortNameW(tmp.as_raw_handle(), short_name.as_ptr()) };
        }
        Ok(())
    }

    /// Writes `bytes` over the file `name`, which `old` describes: an error
    /// if something else is there now.
    fn write_in_place(&self, name: &OsStr, old: &Old, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let mut file = self.open_found(name, &found(&old.handle)?, true).map_err(replaced_while_saved)?;
        file.set_len(0)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    /// Puts the open file `file` in this folder as `to`, over what is there:
    /// as POSIX does, over a file open in another app that lets it go, or,
    /// on a volume that can't, as Windows always did.
    fn rename(&self, file: &OwnedHandle, to: &[u16]) -> io::Result<()> {
        let header = std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName);
        let length = header + size_of_val(to);
        let mut buf = vec![0u64; length.div_ceil(8)];
        let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
        // SAFETY: `buf` holds the header and the name, and is aligned for
        // the struct.
        unsafe {
            (*info).RootDirectory = self.0.as_raw_handle();
            (*info).FileNameLength = size_of_val(to) as u32;
            std::ptr::copy_nonoverlapping(to.as_ptr(), info.cast::<u8>().add(header).cast::<u16>(), to.len());
        }
        let set = |flags: u32, class| {
            // SAFETY: as above.
            unsafe { (*info).Anonymous.Flags = flags };
            let mut status = IO_STATUS_BLOCK::default();
            // SAFETY: an open handle with DELETE, and the information of the
            // length given.
            unsafe { NtSetInformationFile(file.as_raw_handle(), &mut status, info.cast(), length as u32, class) }
        };
        match set(FILE_RENAME_REPLACE_IF_EXISTS | FILE_RENAME_POSIX_SEMANTICS, FileRenameInformationEx) {
            STATUS_INVALID_PARAMETER | STATUS_NOT_SUPPORTED | STATUS_INVALID_INFO_CLASS | STATUS_NOT_IMPLEMENTED => {
                // `ReplaceIfExists`, the first byte of the flags.
                nt(set(1, FileRenameInformation))
            }
            status => nt(status),
        }
    }

    /// Removes the file `name`: an error if it is a folder or a link.
    pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        let handle = self.open_at(name, DELETE | FILE_READ_ATTRIBUTES, FILE_NON_DIRECTORY_FILE)?;
        if kind_of(&handle)? != Kind::File {
            return Err(not_a_file());
        }
        delete(&handle)
    }
}

/// What a save keeps of the file it replaces, as `ReplaceFileW` did: its
/// access list and claims (security resource attributes), its attributes,
/// encryption and compression among them, its creation time, its named
/// streams and its short name. Not its object ID, which only a backup tool
/// may set. Holds the file open until the save replaces it.
struct Old {
    handle: OwnedHandle,
    attributes: u32,
    created: i64,
    /// A self-relative security descriptor of its access list.
    access: Vec<u64>,
    claims: Option<Vec<u64>>,
    /// As `:name:$DATA`, to open from the file's handle.
    streams: Vec<Vec<u16>>,
    short_name: Option<Vec<u16>>,
}

fn basic_info(handle: &impl AsRawHandle) -> io::Result<FILE_BASIC_INFO> {
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: an open handle and a buffer of the size given.
    win32(unsafe {
        GetFileInformationByHandleEx(
            handle.as_raw_handle(),
            FileBasicInfo,
            (&raw mut info).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    })?;
    Ok(info)
}

/// The parts `what` of the security descriptor of the open `handle`, as a
/// self-relative descriptor.
fn security(handle: &impl AsRawHandle, what: u32) -> io::Result<Vec<u64>> {
    let mut buf: Vec<u64> = Vec::new();
    loop {
        let mut needed = 0;
        let size = size_of_val(buf.as_slice()) as u32;
        // SAFETY: an open handle with READ_CONTROL and a buffer of the size
        // given.
        match unsafe { NtQuerySecurityObject(handle.as_raw_handle(), what, buf.as_mut_ptr().cast(), size, &mut needed) }
        {
            STATUS_BUFFER_TOO_SMALL if needed > size => buf.resize((needed as usize).div_ceil(8), 0),
            status => return nt(status).map(|()| buf),
        }
    }
}

/// The claims (security resource attributes) of the open `handle`, if it
/// has any; most files have none, and are made with none.
fn claims(handle: &impl AsRawHandle) -> Option<Vec<u64>> {
    let descriptor = security(handle, ATTRIBUTE_SECURITY_INFORMATION).ok()?;
    let bytes: Vec<u8> = descriptor.iter().flat_map(|word| word.to_ne_bytes()).collect();
    (aces_in_sacl(&bytes)? > 0).then_some(descriptor)
}

/// How many entries the system access list of the self-relative security
/// descriptor `bytes` holds, read from its bytes and trusting none of them:
/// `None` if it has no list, or is malformed.
fn aces_in_sacl(bytes: &[u8]) -> Option<u16> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    // SECURITY_DESCRIPTOR_RELATIVE: its control at 2, the SACL's offset at 12.
    if u16_at(2)? & SE_SACL_PRESENT == 0 {
        return None;
    }
    match u32_at(12)? as usize {
        0 => None,
        // ACL: its count of entries at 4.
        sacl => u16_at(sacl.checked_add(4)?),
    }
}

/// The named streams of the open `handle`, the file's own data left out.
fn streams(handle: &impl AsRawHandle) -> io::Result<Vec<Vec<u16>>> {
    let mut buf = vec![0u64; 512];
    let mut status = IO_STATUS_BLOCK::default();
    loop {
        let size = size_of_val(buf.as_slice()) as u32;
        // SAFETY: an open handle and a buffer of the size given.
        match unsafe {
            NtQueryInformationFile(
                handle.as_raw_handle(),
                &mut status,
                buf.as_mut_ptr().cast(),
                size,
                FileStreamInformation,
            )
        } {
            STATUS_BUFFER_OVERFLOW | STATUS_BUFFER_TOO_SMALL if buf.len() < 1 << 20 => buf.resize(buf.len() * 2, 0),
            // A volume without streams, such as FAT.
            STATUS_INVALID_PARAMETER | STATUS_NOT_SUPPORTED | STATUS_INVALID_INFO_CLASS | STATUS_NOT_IMPLEMENTED => {
                return Ok(Vec::new());
            }
            done => {
                nt(done)?;
                break;
            }
        }
    }
    let bytes = (status.Information).min(size_of_val(buf.as_slice()));
    let header = std::mem::offset_of!(FILE_STREAM_INFORMATION, StreamName);
    let (mut at, mut out) = (0, Vec::new());
    if bytes == 0 {
        return Ok(out);
    }
    loop {
        if at + header > bytes || !at.is_multiple_of(8) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: in bounds, and 8-byte aligned as the struct needs.
        let entry = unsafe { &*buf.as_ptr().cast::<u8>().add(at).cast::<FILE_STREAM_INFORMATION>() };
        let length = entry.StreamNameLength as usize;
        if at + header + length > bytes || !length.is_multiple_of(2) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: in bounds, as checked, and 2-byte aligned.
        let name =
            unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(at + header).cast::<u16>(), length / 2) };
        // `::$DATA` is the file's own data.
        if name.get(..2) != Some(&[u16::from(b':'), u16::from(b':')]) {
            out.push(name.to_vec());
        }
        match entry.NextEntryOffset as usize {
            0 => break,
            next => at += next,
        }
    }
    Ok(out)
}

/// The short (8.3) name of the open `handle`, if it has one.
fn short_name(handle: &impl AsRawHandle) -> Option<Vec<u16>> {
    let mut buf = [0u64; 16];
    let mut status = IO_STATUS_BLOCK::default();
    let size = size_of_val(&buf) as u32;
    // SAFETY: an open handle and a buffer of the size given.
    let done = unsafe {
        NtQueryInformationFile(
            handle.as_raw_handle(),
            &mut status,
            buf.as_mut_ptr().cast(),
            size,
            FileAlternateNameInformation,
        )
    };
    nt(done).ok()?;
    let header = std::mem::offset_of!(FILE_NAME_INFORMATION, FileName);
    // SAFETY: the buffer is aligned for the struct, and the system wrote it.
    let length = unsafe { (*buf.as_ptr().cast::<FILE_NAME_INFORMATION>()).FileNameLength } as usize;
    if length == 0 || header + length > size_of_val(&buf) {
        return None;
    }
    // SAFETY: in bounds, as checked, and 2-byte aligned.
    let name = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(header).cast::<u16>(), length / 2) };
    Some(name.to_vec())
}

/// Compresses the file open at `handle`, as NTFS does.
fn compress(handle: &impl AsRawHandle) -> io::Result<()> {
    let format: u16 = COMPRESSION_FORMAT_DEFAULT;
    let mut returned = 0;
    // SAFETY: a synchronous handle, and the format of the size given.
    win32(unsafe {
        DeviceIoControl(
            handle.as_raw_handle(),
            FSCTL_SET_COMPRESSION,
            (&raw const format).cast(),
            size_of::<u16>() as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        )
    })
}

/// Deletes the file open at `handle`, by that handle.
fn delete(handle: &impl AsRawHandle) -> io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::aces_in_sacl;

    /// A self-relative descriptor of `control`, with a SACL of `aces`
    /// entries at `sacl` (0 for none).
    fn descriptor(control: u16, sacl: u32, aces: u16) -> Vec<u8> {
        let mut bytes = vec![1, 0];
        bytes.extend(control.to_le_bytes());
        bytes.extend([0; 8]);
        bytes.extend(sacl.to_le_bytes());
        bytes.extend([0; 4]);
        if sacl != 0 {
            bytes.extend([2, 0, 8, 0]);
            bytes.extend(aces.to_le_bytes());
            bytes.extend([0, 0]);
        }
        bytes
    }

    #[test]
    fn counts_the_entries_of_a_system_access_list() {
        assert_eq!(aces_in_sacl(&descriptor(0x10, 20, 3)), Some(3));
        assert_eq!(aces_in_sacl(&descriptor(0x10, 20, 0)), Some(0));
        // None present, or none there.
        assert_eq!(aces_in_sacl(&descriptor(0, 20, 3)), None);
        assert_eq!(aces_in_sacl(&descriptor(0x10, 0, 0)), None);
    }

    #[test]
    fn trusts_no_offset_in_a_descriptor() {
        let mut out_of_bounds = descriptor(0x10, 20, 3);
        out_of_bounds[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(aces_in_sacl(&out_of_bounds), None);
        let whole = descriptor(0x10, 20, 3);
        // Cut anywhere before the end of the count of entries, at 26.
        for cut in 0..26 {
            assert_eq!(aces_in_sacl(&whole[..cut]), None, "{cut}");
        }
        assert_eq!(aces_in_sacl(&[]), None);
    }
}
