//! What a Windows link says: its reparse data, as `FSCTL_GET_REPARSE_POINT`
//! returns it, read without trusting any of it. Plain bytes in, so that it
//! is tested on every platform.

/// The tags of a symbolic link and of a junction (a mount point).
pub const SYMLINK: u32 = 0xA000_000C;
pub const MOUNT_POINT: u32 = 0xA000_0003;
/// A symbolic link's flag for a target relative to its folder.
const RELATIVE: u32 = 1;

/// Why a link is not followed.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// It names a place of its own (a drive, a share, a root), which can
    /// only be outside the folder.
    Absolute,
    /// It is not a link: another kind of reparse point.
    NotALink,
    /// Its data is not what a link's must be.
    Malformed,
}

/// The target of the relative symbolic link whose reparse data is `data`,
/// its parts separated by `/`.
pub fn link_target(data: &[u8]) -> Result<String, Refused> {
    use Refused::{Absolute, Malformed, NotALink};
    let u16_at = |b: &[u8], at: usize| b.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |b: &[u8], at: usize| b.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let tag = u32_at(data, 0).ok_or(Malformed)?;
    let length = usize::from(u16_at(data, 4).ok_or(Malformed)?);
    let body = data.get(8..8 + length).ok_or(Malformed)?;
    match tag {
        SYMLINK => {}
        MOUNT_POINT => return Err(Absolute),
        _ => return Err(NotALink),
    }
    // The substitute name's offset and length, the print name's, the
    // flags, then the names.
    let (offset, length) = (u16_at(body, 0).ok_or(Malformed)?, u16_at(body, 2).ok_or(Malformed)?);
    let flags = u32_at(body, 8).ok_or(Malformed)?;
    if flags & RELATIVE == 0 {
        return Err(Absolute);
    }
    let (offset, length) = (usize::from(offset), usize::from(length));
    let name = body.get(12..).and_then(|names| names.get(offset..offset + length)).ok_or(Malformed)?;
    if name.is_empty() || !name.len().is_multiple_of(2) {
        return Err(Malformed);
    }
    let units = name.as_chunks::<2>().0.iter().map(|u| u16::from_le_bytes(*u));
    let name = char::decode_utf16(units).collect::<Result<String, _>>().map_err(|_| Malformed)?;
    if name.starts_with(['\\', '/']) {
        return Err(Absolute);
    }
    // A drive (`C:x`), a stream (`x:y`), or a NUL that would cut it short.
    if name.contains([':', '\0']) {
        return Err(Malformed);
    }
    Ok(name.replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reparse data as Windows writes it for a link: `flags` only for a
    /// symbolic link, not for a junction.
    fn data(tag: u32, flags: Option<u32>, substitute: &str, print: &str) -> Vec<u8> {
        let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let (sub, pr) = (wide(substitute), wide(print));
        let mut body = Vec::new();
        for n in [0, sub.len(), sub.len(), pr.len()] {
            body.extend((n as u16).to_le_bytes());
        }
        if let Some(flags) = flags {
            body.extend(flags.to_le_bytes());
        }
        body.extend(sub);
        body.extend(pr);
        let mut out = tag.to_le_bytes().to_vec();
        out.extend((body.len() as u16).to_le_bytes());
        out.extend([0, 0]);
        out.extend(body);
        out
    }

    #[test]
    fn reads_a_relative_symbolic_link() {
        let link = data(SYMLINK, Some(RELATIVE), r"..\assets\a b.png", r"..\assets\a b.png");
        assert_eq!(link_target(&link), Ok("../assets/a b.png".to_owned()));
        assert_eq!(link_target(&data(SYMLINK, Some(RELATIVE), "x.png", "")), Ok("x.png".to_owned()));
    }

    #[test]
    fn refuses_links_that_name_a_place_of_their_own() {
        for link in [
            data(SYMLINK, Some(0), r"\??\C:\secret.png", r"C:\secret.png"),
            data(MOUNT_POINT, None, r"\??\C:\Users", r"C:\Users"),
            data(SYMLINK, Some(RELATIVE), r"\secret.png", r"\secret.png"),
            data(SYMLINK, Some(RELATIVE), "/secret.png", "/secret.png"),
        ] {
            assert_eq!(link_target(&link), Err(Refused::Absolute), "{link:?}");
        }
        // Not a link, such as a file kept in the cloud.
        assert_eq!(link_target(&data(0x9000_001A, Some(RELATIVE), "x", "x")), Err(Refused::NotALink));
    }

    #[test]
    fn refuses_malformed_data() {
        let good = data(SYMLINK, Some(RELATIVE), "x.png", "x.png");
        let mut cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            good[..7].to_vec(),
            good[..19].to_vec(),
            // The data shorter than it says.
            good[..good.len() - 1].to_vec(),
            // A name of no length, or an odd one.
            data(SYMLINK, Some(RELATIVE), "", ""),
            // Not one part of a path, or not Unicode.
            data(SYMLINK, Some(RELATIVE), "C:x.png", "C:x.png"),
            data(SYMLINK, Some(RELATIVE), "x.png:secret", "x.png:secret"),
            data(SYMLINK, Some(RELATIVE), "x\0.png", "x\0.png"),
        ];
        let mut odd = good.clone();
        odd[10] = 9; // the substitute name's length
        cases.push(odd);
        let mut past = good.clone();
        past[8] = 200; // the substitute name's offset
        cases.push(past);
        let mut lone = good.clone();
        lone[20..22].copy_from_slice(&0xD800u16.to_le_bytes()); // half a surrogate pair
        cases.push(lone);
        for case in cases {
            assert_eq!(link_target(&case), Err(Refused::Malformed), "{case:?}");
        }
    }
}
