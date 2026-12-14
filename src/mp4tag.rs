//! Writing tags and covers into MP4 files in place, without copying the
//! video. The tags live in the `moov` box, which is small; the media
//! (`mdat`) is never moved, so the offsets inside `moov` stay right.
//!
//! The new `moov` is written where the old one was when it fits (with the
//! free space after it), at the same place when it is the end of the file, or
//! else at the end of the file with the old one turned into free space. Only
//! a few kilobytes are written, which matters on network shares.
//!
//! Undo keeps the bytes that were overwritten and the old length, not a copy
//! of the file.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::write::Field;

/// What to put back to undo an in-place edit.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Patch {
    /// The overwritten bytes, saved on the local disk.
    pub saved: PathBuf,
    pub offset: u64,
    pub len_before: u64,
    /// The file's modified time before, put back on undo.
    #[serde(default)]
    pub mtime: Option<std::time::SystemTime>,
}

pub fn can_edit(path: &Path) -> bool {
    matches!(crate::probe::ext_of(path).as_str(), "mp4" | "m4v" | "m4a")
}

/// The biggest `moov` read into memory; bigger files go the slow way.
const MAX_MOOV: u64 = 64 << 20;

#[derive(Clone, Copy, Debug)]
struct Top {
    pos: u64,
    size: u64,
    kind: [u8; 4],
}

fn top_level(f: &mut File, len: u64) -> Result<Vec<Top>, String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < len {
        if len - pos < 8 {
            // A few stray bytes at the end; leave them be.
            break;
        }
        f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).map_err(|e| e.to_string())?;
        let mut size = u32::from_be_bytes(h[..4].try_into().unwrap()) as u64;
        let kind: [u8; 4] = h[4..8].try_into().unwrap();
        if size == 1 {
            f.read_exact(&mut h[8..16]).map_err(|e| e.to_string())?;
            size = u64::from_be_bytes(h[8..16].try_into().unwrap());
            if size < 16 {
                return Err("unexpected MP4 layout".into());
            }
        } else if size == 0 {
            size = len - pos;
        }
        if size < 8 || pos + size > len {
            return Err("unexpected MP4 layout".into());
        }
        out.push(Top { pos, size, kind });
        pos += size;
        if out.len() > 100_000 {
            return Err("unexpected MP4 layout".into());
        }
    }
    Ok(out)
}

/// A box: its type and its contents (without the size and type).
type Boxed = ([u8; 4], Vec<u8>);

fn children(mut b: &[u8]) -> Result<Vec<Boxed>, String> {
    let bad = || "unexpected MP4 layout".to_string();
    let mut out = Vec::new();
    while !b.is_empty() {
        if b.len() < 8 {
            return Err(bad());
        }
        let mut size = u32::from_be_bytes(b[..4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = b[4..8].try_into().unwrap();
        let mut head = 8;
        if size == 1 {
            if b.len() < 16 {
                return Err(bad());
            }
            size = u64::from_be_bytes(b[8..16].try_into().unwrap()) as usize;
            head = 16;
        } else if size == 0 {
            size = b.len();
        }
        if size < head || size > b.len() {
            return Err(bad());
        }
        out.push((kind, b[head..size].to_vec()));
        b = &b[size..];
    }
    Ok(out)
}

fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 16);
    let size = body.len() + 8;
    if size > u32::MAX as usize {
        v.extend_from_slice(&1u32.to_be_bytes());
        v.extend_from_slice(kind);
        v.extend_from_slice(&((body.len() + 16) as u64).to_be_bytes());
    } else {
        v.extend_from_slice(&(size as u32).to_be_bytes());
        v.extend_from_slice(kind);
    }
    v.extend_from_slice(body);
    v
}

fn join(list: &[Boxed]) -> Vec<u8> {
    list.iter().flat_map(|(k, b)| boxed(k, b)).collect()
}

/// The iTunes item each field is written as (what ffmpeg writes too).
fn item_kind(f: Field) -> [u8; 4] {
    match f {
        Field::Title => *b"\xa9nam",
        Field::Artist => *b"\xa9ART",
        Field::Album => *b"\xa9alb",
        Field::Date => *b"\xa9day",
        Field::Genre => *b"\xa9gen",
        Field::Description => *b"desc",
        Field::Link => *b"\xa9cmt",
    }
}

/// An item's `data` box: type (1 = UTF-8, 13 = JPEG, 14 = PNG), locale, value.
fn data_box(kind: u32, value: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(value.len() + 8);
    body.extend_from_slice(&kind.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(value);
    boxed(b"data", &body)
}

fn hdlr() -> Vec<u8> {
    let mut body = vec![0u8; 8]; // version, flags, pre_defined
    body.extend_from_slice(b"mdirappl");
    body.extend_from_slice(&[0u8; 9]); // reserved, empty name
    body
}

/// The new `moov`, with `tags` and `cover` set in its iTunes item list and
/// everything else as it was.
fn new_moov(
    moov: &[u8],
    tags: &[(Field, String)],
    cover: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let mut items = children(moov)?;
    let udta_at = match items.iter().position(|(k, _)| k == b"udta") {
        Some(i) => i,
        None => {
            items.push((*b"udta", Vec::new()));
            items.len() - 1
        }
    };
    let mut udta = children(&items[udta_at].1)?;
    let meta_at = match udta.iter().position(|(k, _)| k == b"meta") {
        Some(i) => i,
        None => {
            udta.push((*b"meta", vec![0u8; 4]));
            udta.len() - 1
        }
    };
    let meta = &udta[meta_at].1;
    // An MP4 `meta` starts with version and flags; QuickTime's does not.
    if meta.len() < 4 || meta[..4] != [0, 0, 0, 0] {
        return Err("QuickTime-style metadata".into());
    }
    let mut meta_kids = children(&meta[4..])?;
    if !meta_kids.iter().any(|(k, _)| k == b"hdlr") {
        meta_kids.insert(0, (*b"hdlr", hdlr()));
    }
    let ilst_at = match meta_kids.iter().position(|(k, _)| k == b"ilst") {
        Some(i) => i,
        None => {
            meta_kids.push((*b"ilst", Vec::new()));
            meta_kids.len() - 1
        }
    };
    let mut ilst = children(&meta_kids[ilst_at].1)?;
    for (f, v) in tags {
        let kind = item_kind(*f);
        ilst.retain(|(k, _)| *k != kind);
        ilst.push((kind, data_box(1, v.as_bytes())));
    }
    if let Some(c) = cover {
        let kind = if c.starts_with(b"\x89PNG") { 14 } else { 13 };
        ilst.retain(|(k, _)| k != b"covr");
        ilst.push((*b"covr", data_box(kind, c)));
    }
    meta_kids[ilst_at].1 = join(&ilst);
    let mut meta_body = vec![0u8; 4];
    meta_body.extend(join(&meta_kids));
    udta[meta_at].1 = meta_body;
    items[udta_at].1 = join(&udta);
    Ok(boxed(b"moov", &join(&items)))
}

fn read_at(f: &mut File, pos: u64, len: u64) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; len as usize];
    f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

fn write_at(f: &mut File, pos: u64, bytes: &[u8]) -> Result<(), String> {
    f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| e.to_string())
}

/// Sets `tags` and `cover` in the MP4 at `path` without rewriting it. With
/// `undo_dir`, the bytes it overwrites are saved there first. Errors leave
/// the file as it was; the caller can then write it the slow way.
pub fn write_in_place(
    path: &Path,
    tags: &[(Field, String)],
    cover: Option<&[u8]>,
    undo_dir: Option<&Path>,
) -> Result<Option<Patch>, String> {
    let mut f = File::options()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let tops = top_level(&mut f, len)?;
    let mut moovs = tops.iter().enumerate().filter(|(_, t)| &t.kind == b"moov");
    let (at, moov) = match (moovs.next(), moovs.next()) {
        (Some((i, t)), None) => (i, *t),
        _ => return Err("no single moov box".into()),
    };
    if moov.size > MAX_MOOV {
        return Err("moov box too big".into());
    }
    let old = read_at(&mut f, moov.pos, moov.size)?;
    // 16 bytes when the box uses the 64-bit size form.
    let head = if old[..4] == [0, 0, 0, 1] { 16 } else { 8 };
    let new = new_moov(&old[head..], tags, cover)?;
    let new_len = new.len() as u64;

    // Free space straight after `moov` can be used too.
    let mut room = moov.size;
    for t in &tops[at + 1..] {
        if &t.kind == b"free" || &t.kind == b"skip" {
            room += t.size;
        } else {
            break;
        }
    }
    let region_end = moov.pos + room;

    enum Place {
        /// Over the old one, with free space after it if there is any left.
        Over,
        /// Over the old one, then the file ends there.
        End,
        /// At the end of the file; the old one becomes free space.
        Append,
    }
    let place = if new_len == room || new_len + 8 <= room {
        Place::Over
    } else if region_end == len {
        Place::End
    } else {
        Place::Append
    };

    // Save what will be overwritten, before touching the file.
    let (save_at, save_len) = match place {
        Place::Over => (moov.pos, room),
        Place::End => (moov.pos, len - moov.pos),
        Place::Append => (moov.pos, 8),
    };
    let patch = match undo_dir {
        Some(dir) => {
            let bytes = read_at(&mut f, save_at, save_len)?;
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let saved = dir.join(format!(
                "{}-{}.bin",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or_default(),
                std::process::id()
            ));
            fs::write(&saved, bytes).map_err(|e| format!("could not save undo data: {e}"))?;
            Some(Patch {
                saved,
                offset: save_at,
                len_before: len,
                mtime: f.metadata().ok().and_then(|m| m.modified().ok()),
            })
        }
        None => None,
    };

    let result = (|| -> Result<(), String> {
        match place {
            Place::Over => {
                let mut bytes = new;
                let left = room - new_len;
                if left > 0 {
                    bytes.extend_from_slice(&free_header(left));
                }
                write_at(&mut f, moov.pos, &bytes)?;
                // A large leftover keeps its old bytes inside the free box.
            }
            Place::End => {
                write_at(&mut f, moov.pos, &new)?;
                f.set_len(moov.pos + new_len).map_err(|e| e.to_string())?;
            }
            Place::Append => {
                write_at(&mut f, len, &new)?;
                f.sync_data().map_err(|e| e.to_string())?;
                // Only now let go of the old one: its type becomes `free`.
                write_at(&mut f, moov.pos + 4, b"free")?;
            }
        }
        f.sync_data().map_err(|e| e.to_string())?;
        // Check the result reads back before calling it done.
        let len = f.metadata().map_err(|e| e.to_string())?.len();
        let tops = top_level(&mut f, len)?;
        if tops.iter().filter(|t| &t.kind == b"moov").count() != 1 {
            return Err("the file did not read back".into());
        }
        Ok(())
    })();
    if let Err(e) = result {
        if let Some(p) = &patch {
            let _ = restore(p, path);
        }
        return Err(e);
    }
    Ok(patch)
}

/// A `free` box header for `size` bytes (at least 8).
fn free_header(size: u64) -> Vec<u8> {
    if size > u32::MAX as u64 {
        // Never this big after a moov of at most MAX_MOOV, but be exact.
        let mut v = 1u32.to_be_bytes().to_vec();
        v.extend_from_slice(b"free");
        v.extend_from_slice(&size.to_be_bytes());
        v
    } else {
        let mut v = (size as u32).to_be_bytes().to_vec();
        v.extend_from_slice(b"free");
        v
    }
}

/// Puts back what an in-place edit changed.
pub fn restore(p: &Patch, path: &Path) -> Result<(), String> {
    let bytes = fs::read(&p.saved).map_err(|e| format!("undo data is gone: {e}"))?;
    let mut f = File::options()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    write_at(&mut f, p.offset, &bytes)?;
    f.set_len(p.len_before).map_err(|e| e.to_string())?;
    f.sync_data().map_err(|e| e.to_string())?;
    if let Some(t) = p.mtime {
        let _ = f.set_modified(t);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny MP4-shaped file: ftyp, moov (with a stand-in trak), mdat.
    fn sample(moov_first: bool, extra_free: u32) -> Vec<u8> {
        let ftyp = boxed(b"ftyp", b"isom\0\0\x02\0isomiso2mp41");
        let trak = boxed(b"trak", &[7u8; 40]);
        let moov = boxed(b"moov", &trak);
        let mdat = boxed(b"mdat", &[9u8; 1000]);
        let free = if extra_free > 0 {
            let mut v = free_header(extra_free as u64);
            v.resize(extra_free as usize, 0);
            v
        } else {
            Vec::new()
        };
        if moov_first {
            [ftyp, moov, free, mdat].concat()
        } else {
            [ftyp, mdat, moov, free].concat()
        }
    }

    fn ilst_of(bytes: &[u8]) -> Vec<Boxed> {
        let tops = children(bytes).unwrap();
        let moov = tops.iter().find(|(k, _)| k == b"moov").unwrap();
        let udta = children(&moov.1).unwrap();
        let udta = &udta.iter().find(|(k, _)| k == b"udta").unwrap().1;
        let meta = children(udta).unwrap();
        let meta = &meta.iter().find(|(k, _)| k == b"meta").unwrap().1;
        let kids = children(&meta[4..]).unwrap();
        assert!(kids.iter().any(|(k, _)| k == b"hdlr"));
        children(&kids.iter().find(|(k, _)| k == b"ilst").unwrap().1).unwrap()
    }

    fn run(name: &str, data: Vec<u8>) -> (Vec<u8>, Vec<u8>, PathBuf, Option<Patch>) {
        let dir = std::env::temp_dir().join(format!("tagfill-mp4-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.mp4");
        fs::write(&p, &data).unwrap();
        let tags = vec![
            (Field::Title, "Hello".to_string()),
            (Field::Link, "https://example.com/v".to_string()),
        ];
        let patch =
            write_in_place(&p, &tags, Some(b"\xff\xd8jpeg"), Some(&dir.join("undo"))).unwrap();
        let after = fs::read(&p).unwrap();
        (data, after, p, patch)
    }

    fn check(before: &[u8], after: &[u8], p: &Path, patch: Option<Patch>) {
        // The media is where it was.
        let mdat = |b: &[u8]| {
            let at = b.windows(4).position(|w| w == b"mdat").unwrap();
            (at, b[at..at + 1004].to_vec())
        };
        assert_eq!(mdat(before), mdat(after));
        let ilst = ilst_of(after);
        let title = ilst.iter().find(|(k, _)| k == b"\xa9nam").unwrap();
        assert_eq!(&title.1[16..], b"Hello");
        let covr = ilst.iter().find(|(k, _)| k == b"covr").unwrap();
        assert_eq!(&covr.1[8..12], &[0, 0, 0, 13]);
        // Writing again replaces rather than adds.
        write_in_place(p, &[(Field::Title, "Again".into())], None, None).unwrap();
        let ilst = ilst_of(&fs::read(p).unwrap());
        assert_eq!(ilst.iter().filter(|(k, _)| k == b"\xa9nam").count(), 1);
        // Undo puts the first edit's bytes back.
        if let Some(patch) = patch {
            fs::write(p, after).unwrap();
            restore(&patch, p).unwrap();
            assert_eq!(fs::read(p).unwrap(), before);
        }
    }

    #[test]
    fn moov_before_mdat_appends() {
        let (b, a, p, patch) = run("append", sample(true, 0));
        assert!(a.len() > b.len());
        check(&b, &a, &p, patch);
    }

    #[test]
    fn moov_before_mdat_uses_free_space() {
        let (b, a, p, patch) = run("free", sample(true, 4096));
        assert_eq!(a.len(), b.len());
        check(&b, &a, &p, patch);
    }

    #[test]
    fn moov_at_end_is_rewritten_there() {
        let (b, a, p, patch) = run("end", sample(false, 0));
        check(&b, &a, &p, patch);
    }

    #[test]
    fn refuses_odd_files() {
        let dir = std::env::temp_dir().join(format!("tagfill-mp4-odd-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.mp4");
        fs::write(&p, b"not an mp4 at all, just text").unwrap();
        assert!(write_in_place(&p, &[(Field::Title, "x".into())], None, None).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"not an mp4 at all, just text");
    }
}
