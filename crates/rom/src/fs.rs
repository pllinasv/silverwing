//! The ROM file system: a name table (directories) and an allocation table
//! (where each numbered file starts and ends).

use crate::{bytes, Error, Result, Rom};

/// A named file. `path` uses `/` separators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub id: u16,
    pub path: String,
}

impl Rom {
    pub fn file_count(&self) -> usize {
        self.header.file_allocation.size as usize / 8
    }

    /// Contents of the file with this id, named or not (overlays have no name).
    pub fn file(&self, id: u32) -> Result<&[u8]> {
        let table = self.header.file_allocation;
        if id as usize >= self.file_count() {
            return Err(Error::OutOfBounds("file id"));
        }
        let entry = table.offset as usize + id as usize * 8;
        let start = bytes::u32(self.data(), entry, "file allocation table")?;
        let end = bytes::u32(self.data(), entry + 4, "file allocation table")?;
        let len = end
            .checked_sub(start)
            .ok_or(Error::Invalid("file allocation entry"))?;
        bytes::slice(self.data(), start as usize, len as usize, "file")
    }

    /// Every named file, in name table order.
    pub fn files(&self) -> Result<Vec<FileEntry>> {
        let table = self.header.file_names;
        let names = bytes::slice(
            self.data(),
            table.offset as usize,
            table.size as usize,
            "file name table",
        )?;
        parse_names(names)
    }
}

/// A name becomes part of a path on the PC when extracting, so it must be a
/// plain file name.
fn check_name(name: &[u8]) -> Result<&str> {
    let bad = |c: &u8| !(0x20..0x7F).contains(c) || b"/\\:*?\"<>|".contains(c);
    if name == b"." || name == b".." || name.iter().any(bad) {
        return Err(Error::Invalid("file name"));
    }
    std::str::from_utf8(name).map_err(|_| Error::Invalid("file name"))
}

pub(crate) fn parse_names(names: &[u8]) -> Result<Vec<FileEntry>> {
    const WHAT: &str = "file name table";
    // The root entry's "parent" field holds the number of directories.
    let dir_count = bytes::u16(names, 6, WHAT)? as usize;
    if dir_count == 0 || dir_count > 0x1000 {
        return Err(Error::Invalid("directory count"));
    }

    let mut files = Vec::new();
    let mut visited = vec![false; dir_count];
    let mut pending = vec![(0usize, String::new())];

    while let Some((dir, prefix)) = pending.pop() {
        if std::mem::replace(&mut visited[dir], true) {
            return Err(Error::Invalid("directory loop"));
        }
        let mut at = bytes::u32(names, dir * 8, WHAT)? as usize;
        let mut id = bytes::u16(names, dir * 8 + 4, WHAT)?;
        let mut subdirs = Vec::new();
        loop {
            let kind = bytes::u8(names, at, WHAT)?;
            at += 1;
            if kind == 0 {
                break;
            }
            let len = (kind & 0x7F) as usize;
            let name = check_name(bytes::slice(names, at, len, WHAT)?)?;
            at += len;
            if kind & 0x80 == 0 {
                files.push(FileEntry {
                    id,
                    path: format!("{prefix}{name}"),
                });
                id = id.checked_add(1).ok_or(Error::Invalid("file id"))?;
            } else {
                let child = bytes::u16(names, at, WHAT)?;
                at += 2;
                let child = (child as usize)
                    .checked_sub(0xF000)
                    .filter(|&c| c < dir_count)
                    .ok_or(Error::Invalid("directory id"))?;
                subdirs.push((child, format!("{prefix}{name}/")));
            }
        }
        // Reversed so that directories come out in table order.
        pending.extend(subdirs.into_iter().rev());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Root holds "a" (id 2) and directory "d", which holds `inner` (id 3).
    fn table(inner: &[u8]) -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(&16u32.to_le_bytes()); // root sub-table offset
        t.extend_from_slice(&2u16.to_le_bytes()); // first file id
        t.extend_from_slice(&2u16.to_le_bytes()); // directory count
        t.extend_from_slice(&23u32.to_le_bytes()); // "d" sub-table offset
        t.extend_from_slice(&3u16.to_le_bytes());
        t.extend_from_slice(&0xF000u16.to_le_bytes());
        t.extend_from_slice(&[1, b'a', 0x81, b'd', 0x01, 0xF0, 0]);
        t.push(inner.len() as u8);
        t.extend_from_slice(inner);
        t.push(0);
        t
    }

    #[test]
    fn walks_directories() {
        let files = parse_names(&table(b"b.bin")).unwrap();
        assert_eq!(
            files,
            [
                FileEntry {
                    id: 2,
                    path: "a".into()
                },
                FileEntry {
                    id: 3,
                    path: "d/b.bin".into()
                },
            ]
        );
    }

    #[test]
    fn rejects_names_that_leave_the_folder() {
        for name in [&b".."[..], b"x/y", b"c:"] {
            assert_eq!(parse_names(&table(name)), Err(Error::Invalid("file name")));
        }
    }

    #[test]
    fn rejects_truncated_table() {
        let t = table(b"b.bin");
        assert!(parse_names(&t[..t.len() - 3]).is_err());
    }
}
