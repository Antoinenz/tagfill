//! Writing found metadata into files with ffmpeg (streams are copied, never
//! re-encoded), keeping the original aside so a run can be undone.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use crate::mp4tag;
use crate::probe::{self, Chapter, Current};
use crate::tools;

/// Tag fields Tagfill fills in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Field {
    Title,
    Artist,
    Album,
    Date,
    Genre,
    Description,
    Link,
}

impl Field {
    pub const ALL: [Field; 7] = [
        Field::Title,
        Field::Artist,
        Field::Album,
        Field::Date,
        Field::Genre,
        Field::Description,
        Field::Link,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Field::Title => "Title",
            Field::Artist => "Artist / uploader",
            Field::Album => "Album",
            Field::Date => "Date",
            Field::Genre => "Genre",
            Field::Description => "Description",
            Field::Link => "Link (comment)",
        }
    }

    /// The ffmpeg tag key written.
    pub fn key(self) -> &'static str {
        match self {
            Field::Title => "title",
            Field::Artist => "artist",
            Field::Album => "album",
            Field::Date => "date",
            Field::Genre => "genre",
            Field::Description => "description",
            Field::Link => "comment",
        }
    }

    /// Keys that count as the file already having this field.
    pub fn read_keys(self) -> &'static [&'static str] {
        match self {
            Field::Title => &["title"],
            Field::Artist => &["artist", "album_artist"],
            Field::Album => &["album"],
            Field::Date => &["date", "year", "creation_time"],
            Field::Genre => &["genre"],
            Field::Description => &["description", "synopsis"],
            Field::Link => &["comment", "purl"],
        }
    }
}

/// How a container takes covers and chapters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverWay {
    /// As an attached picture stream (MP4, M4A, MOV, MP3, FLAC).
    AttachedPic,
    /// As a Matroska attachment (MKV, MKA).
    Attachment,
    /// Not in the file: as `name.jpg` next to it.
    Sidecar,
}

pub fn cover_way(path: &Path) -> CoverWay {
    match probe::ext_of(path).as_str() {
        "mp4" | "m4v" | "m4a" | "mov" | "mp3" | "flac" | "aac" | "alac" => CoverWay::AttachedPic,
        "mkv" | "mka" => CoverWay::Attachment,
        _ => CoverWay::Sidecar,
    }
}

pub fn takes_chapters(path: &Path) -> bool {
    matches!(
        probe::ext_of(path).as_str(),
        "mp4" | "m4v" | "m4a" | "mov" | "mkv" | "mka" | "webm" | "mp3" | "ogg" | "opus" | "oga"
    )
}

/// Everything to change in one file.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub path: PathBuf,
    pub tags: Vec<(Field, String)>,
    pub cover: Option<Vec<u8>>,
    pub chapters: Option<Vec<Chapter>>,
    /// Text of an `.info.json` to write next to the file.
    pub info_json: Option<String>,
    pub keep_mtime: bool,
    pub keep_original: bool,
}

impl Change {
    pub fn touches_file(&self) -> bool {
        !self.tags.is_empty()
            || self.chapters.is_some()
            || (self.cover.is_some() && cover_way(&self.path) != CoverWay::Sidecar)
    }

    pub fn is_empty(&self) -> bool {
        !self.touches_file() && self.cover.is_none() && self.info_json.is_none()
    }
}

/// What a run did, for undo.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Undo {
    pub done: Vec<Done>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Done {
    pub path: PathBuf,
    /// The original, kept aside (None when no backup was kept).
    pub backup: Option<PathBuf>,
    /// Files Tagfill created next to it (cover, info.json).
    pub created: Vec<PathBuf>,
    /// For a file edited in place: the bytes to put back.
    #[serde(default)]
    pub patch: Option<mp4tag::Patch>,
}

/// Where in-place edits keep what they overwrote, on the local disk.
fn patch_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("Tagfill").join("undo"))
}

pub fn journal_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("Tagfill").join("last-run.json"))
}

pub fn load_journal(p: &Path) -> Option<Undo> {
    let u: Undo = serde_json::from_slice(&fs::read(p).ok()?).ok()?;
    (!u.done.is_empty()).then_some(u)
}

pub fn save_journal(p: &Path, u: &Undo) {
    if u.done.is_empty() {
        let _ = fs::remove_file(p);
        return;
    }
    if let Some(d) = p.parent() {
        let _ = fs::create_dir_all(d);
    }
    let tmp = p.with_extension("json.part");
    if fs::write(&tmp, serde_json::to_vec_pretty(u).unwrap_or_default()).is_ok() {
        let _ = fs::rename(tmp, p);
    }
}

fn hidden_sibling(path: &Path, tag: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = probe::ext_of(path);
    // The extension stays last so ffmpeg knows which container to write.
    path.with_file_name(format!(".{name}.{tag}.{ext}"))
}

fn esc_ffmeta(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if matches!(c, '=' | ';' | '#' | '\\' | '\n') {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// Chapters in ffmpeg's metadata file format.
pub fn ffmetadata(chapters: &[Chapter]) -> String {
    let mut s = String::from(";FFMETADATA1\n");
    for c in chapters {
        s.push_str(&format!(
            "[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={}\ntitle={}\n",
            (c.start * 1000.0).round() as i64,
            (c.end * 1000.0).round() as i64,
            esc_ffmeta(&c.title)
        ));
    }
    s
}

/// Builds the ffmpeg arguments that write `change` from `input` to `output`.
/// `cover_file` and `chapters_file` are the temporary files holding them.
pub fn ffmpeg_args(
    change: &Change,
    current: &Current,
    input: &Path,
    output: &Path,
    cover_file: Option<&Path>,
    chapters_file: Option<&Path>,
) -> Vec<String> {
    let way = cover_way(&change.path);
    let mut a: Vec<String> = vec!["-v".into(), "error".into(), "-y".into()];
    a.extend(["-i".into(), input.to_string_lossy().into_owned()]);
    let mut next_input = 1;
    let cover_input = cover_file.filter(|_| way != CoverWay::Sidecar).map(|f| {
        if way == CoverWay::AttachedPic {
            a.extend(["-i".into(), f.to_string_lossy().into_owned()]);
            next_input += 1;
            Some(next_input - 1)
        } else {
            None
        }
    });
    let chapters_input = chapters_file.map(|f| {
        a.extend([
            "-f".into(),
            "ffmetadata".into(),
            "-i".into(),
            f.to_string_lossy().into_owned(),
        ]);
        next_input += 1;
        next_input - 1
    });
    // Data streams (like MP4 chapter tracks) are left out: ffmpeg rebuilds
    // chapters itself and cannot copy those tracks back in.
    a.extend(["-map".into(), "0".into(), "-map".into(), "-0:d?".into()]);
    if cover_file.is_some() && way != CoverWay::Sidecar {
        // The new cover replaces the old ones.
        for idx in &current.cover_streams {
            a.extend(["-map".into(), format!("-0:{idx}")]);
        }
    }
    if let Some(Some(i)) = cover_input {
        a.extend(["-map".into(), format!("{i}")]);
        let v = current.video_streams;
        a.extend([format!("-disposition:v:{v}"), "attached_pic".into()]);
    }
    if let (Some(f), CoverWay::Attachment) = (cover_file, way) {
        // Old image attachments were dropped above; the new one comes after the rest.
        let kept = current.attachments - current.image_attachments;
        a.extend(["-attach".into(), f.to_string_lossy().into_owned()]);
        a.extend([
            format!("-metadata:s:t:{kept}"),
            "mimetype=image/jpeg".into(),
        ]);
        a.extend([format!("-metadata:s:t:{kept}"), "filename=cover.jpg".into()]);
    }
    a.extend(["-map_metadata".into(), "0".into()]);
    match chapters_input {
        Some(i) => a.extend(["-map_chapters".into(), format!("{i}")]),
        None => a.extend(["-map_chapters".into(), "0".into()]),
    }
    a.extend(["-c".into(), "copy".into(), "-ignore_unknown".into()]);
    if probe::ext_of(&change.path) == "mp3" {
        a.extend(["-id3v2_version".into(), "3".into()]);
    }
    for (f, v) in &change.tags {
        a.extend(["-metadata".into(), format!("{}={}", f.key(), v)]);
    }
    a.push(output.to_string_lossy().into_owned());
    a
}

/// Writes one file. Returns what was done, for undo.
pub fn write_one(ffmpeg: &Path, ffprobe: Option<&Path>, change: &Change) -> Result<Done, String> {
    let path = &change.path;
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    let mtime = meta.modified().ok();
    let mut created = Vec::new();
    let mut backup = None;
    let mut patch = None;
    let mut done_in_place = false;

    // MP4 tags and covers go in without copying the file: a few kilobytes
    // written instead of the whole file read and written again, which is
    // what makes network shares slow. Chapters still need ffmpeg.
    if change.touches_file() && change.chapters.is_none() && mp4tag::can_edit(path) {
        let undo_dir = patch_dir().filter(|_| change.keep_original);
        if change.keep_original && undo_dir.is_none() {
            // Nowhere to keep undo data: take the slow way, which keeps the original.
        } else if let Ok(p) = mp4tag::write_in_place(
            path,
            &change.tags,
            change.cover.as_deref(),
            undo_dir.as_deref(),
        ) {
            if let Some(t) = mtime.filter(|_| change.keep_mtime) {
                let _ = fs::File::options()
                    .write(true)
                    .open(path)
                    .and_then(|f| f.set_modified(t));
            }
            patch = p;
            done_in_place = true;
        }
    }

    if change.touches_file() && !done_in_place {
        let current = probe::read(ffprobe, path);
        if let Some(e) = &current.error {
            return Err(format!("could not read the file: {e}"));
        }
        let part = hidden_sibling(path, "tagfill-part");
        let cover_file = hidden_sibling(path, "tagfill-cover").with_extension("jpg");
        let chapters_file = hidden_sibling(path, "tagfill-chapters").with_extension("txt");
        let cleanup = || {
            let _ = fs::remove_file(&cover_file);
            let _ = fs::remove_file(&chapters_file);
        };
        let use_cover = change
            .cover
            .as_ref()
            .filter(|_| cover_way(path) != CoverWay::Sidecar);
        if let Some(c) = use_cover {
            fs::write(&cover_file, c).map_err(|e| e.to_string())?;
        }
        if let Some(ch) = &change.chapters {
            fs::write(&chapters_file, ffmetadata(ch)).map_err(|e| e.to_string())?;
        }
        let args = ffmpeg_args(
            change,
            &current,
            path,
            &part,
            use_cover.map(|_| cover_file.as_path()),
            change.chapters.as_ref().map(|_| chapters_file.as_path()),
        );
        let out = tools::command(ffmpeg).args(&args).output();
        cleanup();
        let out = out.map_err(|e| format!("could not run ffmpeg: {e}"))?;
        if !out.status.success() {
            let _ = fs::remove_file(&part);
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(err.lines().last().unwrap_or("ffmpeg failed").to_string());
        }
        // A sanity check before the original is touched.
        let new_len = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if new_len < meta.len() / 2 {
            let _ = fs::remove_file(&part);
            return Err("ffmpeg's output was much smaller than the file; left it alone".into());
        }
        if let Some(t) = mtime.filter(|_| change.keep_mtime) {
            let _ = fs::File::options()
                .write(true)
                .open(&part)
                .and_then(|f| f.set_modified(t));
        }
        if change.keep_original {
            let b = hidden_sibling(path, "tagfill-orig");
            fs::rename(path, &b).map_err(|e| {
                let _ = fs::remove_file(&part);
                format!("could not keep the original: {e}")
            })?;
            if let Err(e) = fs::rename(&part, path) {
                let _ = fs::rename(&b, path);
                let _ = fs::remove_file(&part);
                return Err(format!("could not put the new file in place: {e}"));
            }
            backup = Some(b);
        } else {
            replace(&part, path).inspect_err(|_| {
                let _ = fs::remove_file(&part);
            })?;
        }
    }

    if let Some(c) = &change.cover
        && cover_way(path) == CoverWay::Sidecar
    {
        let p = path.with_extension("jpg");
        if !p.exists() {
            fs::write(&p, c).map_err(|e| e.to_string())?;
            created.push(p);
        }
    }
    if let Some(j) = &change.info_json
        && let Some(p) = probe::info_json_path(path)
        && !p.exists()
    {
        let mut f = fs::File::create(&p).map_err(|e| e.to_string())?;
        f.write_all(j.as_bytes()).map_err(|e| e.to_string())?;
        created.push(p);
    }
    Ok(Done {
        path: path.clone(),
        backup,
        created,
        patch,
    })
}

/// Replaces `dest` with `src` (rename where the system allows replacing).
fn replace(src: &Path, dest: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let _ = fs::remove_file(dest);
    }
    fs::rename(src, dest).map_err(|e| format!("could not put the new file in place: {e}"))
}

pub struct Outcome {
    pub written: usize,
    pub errors: Vec<String>,
    pub undo: Undo,
}

/// Writes every change, one file at a time (kind to network shares). The
/// journal is saved after each file so a crash can still be undone.
pub fn apply(
    ffmpeg: &Path,
    ffprobe: Option<&Path>,
    changes: &[Change],
    done_count: &AtomicUsize,
    journal: Option<&Path>,
) -> Outcome {
    let mut undo = Undo::default();
    let mut errors = Vec::new();
    for c in changes {
        match write_one(ffmpeg, ffprobe, c) {
            Ok(d) => {
                undo.done.push(d);
                if let Some(j) = journal {
                    save_journal(j, &undo);
                }
            }
            Err(e) => errors.push(format!(
                "{}: {e}",
                c.path.file_name().unwrap_or_default().to_string_lossy()
            )),
        }
        done_count.fetch_add(1, Ordering::Relaxed);
    }
    Outcome {
        written: undo.done.len(),
        errors,
        undo,
    }
}

/// Puts originals back and removes created files. Returns errors and what
/// could not be undone (to try again).
pub fn undo(u: &Undo, done_count: &AtomicUsize) -> (Vec<String>, Undo) {
    let mut errors = Vec::new();
    let mut left = Undo::default();
    for d in &u.done {
        let mut ok = true;
        if let Some(p) = &d.patch {
            match mp4tag::restore(p, &d.path) {
                Ok(()) => {
                    let _ = fs::remove_file(&p.saved);
                }
                Err(e) => {
                    errors.push(format!("{}: {e}", d.path.display()));
                    ok = false;
                }
            }
        }
        if let Some(b) = &d.backup {
            if b.exists() {
                if let Err(e) = replace(b, &d.path) {
                    errors.push(format!("{}: {e}", d.path.display()));
                    ok = false;
                }
            } else if !d.path.exists() {
                errors.push(format!("{}: the original is gone", d.path.display()));
            }
        }
        for c in &d.created {
            let _ = fs::remove_file(c);
        }
        if !ok {
            left.done.push(d.clone());
        }
        done_count.fetch_add(1, Ordering::Relaxed);
    }
    (errors, left)
}

/// Deletes the originals kept by an earlier run (it can no longer be undone).
pub fn forget(u: &Undo) {
    for d in &u.done {
        if let Some(b) = &d.backup {
            let _ = fs::remove_file(b);
        }
        if let Some(p) = &d.patch {
            let _ = fs::remove_file(&p.saved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn ffmetadata_escapes() {
        let s = ffmetadata(&[Chapter {
            start: 0.0,
            end: 1.5,
            title: "A=B; #1".into(),
        }]);
        assert!(s.contains("START=0\nEND=1500\ntitle=A\\=B\\; \\#1\n"));
    }

    fn have(p: &str) -> Option<PathBuf> {
        tools::find(p)
    }

    /// Writes tags, a cover and chapters into small test files of several
    /// kinds, reads them back, then undoes. Skipped without ffmpeg.
    /// `TAGFILL_TEST_MP4=/path/to/copy.mp4 cargo test -- --ignored mp4_real_file`
    /// (the file is changed, then put back).
    #[test]
    #[ignore = "needs TAGFILL_TEST_MP4"]
    fn mp4_real_file() {
        let p = PathBuf::from(std::env::var("TAGFILL_TEST_MP4").unwrap());
        let ffmpeg = have("ffmpeg").unwrap();
        let ffprobe = have("ffprobe").unwrap();
        let before = fs::read(&p).unwrap();
        let change = Change {
            path: p.clone(),
            tags: vec![(Field::Title, "Real file".into())],
            cover: Some(vec![0xff, 0xd8, 0xff, 0xe0]),
            keep_original: true,
            ..Default::default()
        };
        let n = AtomicUsize::new(0);
        let out = apply(&ffmpeg, Some(&ffprobe), &[change], &n, None);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert!(out.undo.done[0].patch.is_some());
        let c = probe::read(Some(&ffprobe), &p);
        assert_eq!(c.tag(&["title"]), Some("Real file"));
        let decoded = Command::new(&ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(&p)
            .args(["-f", "null", "-"])
            .output()
            .unwrap();
        assert!(
            decoded.status.success(),
            "{}",
            String::from_utf8_lossy(&decoded.stderr)
        );
        if std::env::var("TAGFILL_TEST_KEEP").is_err() {
            undo(&out.undo, &n);
            assert_eq!(fs::read(&p).unwrap(), before);
        }
    }

    #[test]
    fn mp4_in_place() {
        let (Some(ffmpeg), Some(ffprobe)) = (have("ffmpeg"), have("ffprobe")) else {
            eprintln!("ffmpeg not found; skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("tagfill-inplace-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cover = {
            let img = image::RgbImage::from_pixel(32, 32, image::Rgb([200, 20, 20]));
            let mut v = Vec::new();
            image::DynamicImage::ImageRgb8(img)
                .write_to(&mut std::io::Cursor::new(&mut v), image::ImageFormat::Jpeg)
                .unwrap();
            v
        };
        for (name, faststart, video) in [
            ("start.mp4", true, true),
            ("end.mp4", false, true),
            ("song.m4a", false, false),
        ] {
            let p = dir.join(name);
            let mut cmd = Command::new(&ffmpeg);
            cmd.args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=d=2"]);
            if video {
                cmd.args(["-f", "lavfi", "-i", "color=c=red:s=64x64:d=2"]);
            }
            if faststart {
                cmd.args(["-movflags", "+faststart"]);
            }
            cmd.args(["-metadata", "album=Kept"]);
            assert!(cmd.arg(&p).status().unwrap().success());
            let before = fs::read(&p).unwrap();
            let change = Change {
                path: p.clone(),
                tags: vec![
                    (Field::Title, "In place".into()),
                    (Field::Artist, "Uploader".into()),
                    (Field::Description, "Line one\nline two".into()),
                    (Field::Link, "https://example.com/v".into()),
                ],
                cover: Some(cover.clone()),
                keep_mtime: true,
                keep_original: true,
                ..Default::default()
            };
            let n = AtomicUsize::new(0);
            let out = apply(&ffmpeg, Some(&ffprobe), &[change], &n, None);
            assert!(out.errors.is_empty(), "{name}: {:?}", out.errors);
            let d = &out.undo.done[0];
            assert!(
                d.patch.is_some() && d.backup.is_none(),
                "{name}: not in place"
            );
            let c = probe::read(Some(&ffprobe), &p);
            assert_eq!(c.tag(&["title"]), Some("In place"), "{name}");
            assert_eq!(c.tag(&["artist"]), Some("Uploader"), "{name}");
            assert_eq!(c.tag(&["album"]), Some("Kept"), "{name}");
            assert_eq!(c.tag(&["comment"]), Some("https://example.com/v"), "{name}");
            assert!(c.has_cover(), "{name}: no cover");
            // Still plays from start to end.
            let decoded = Command::new(&ffmpeg)
                .args(["-v", "error", "-xerror", "-i"])
                .arg(&p)
                .args(["-f", "null", "-"])
                .output()
                .unwrap();
            assert!(
                decoded.status.success() && decoded.stderr.is_empty(),
                "{name}: {}",
                String::from_utf8_lossy(&decoded.stderr)
            );
            let (errors, left) = undo(&out.undo, &n);
            assert!(
                errors.is_empty() && left.done.is_empty(),
                "{name}: {errors:?}"
            );
            assert_eq!(fs::read(&p).unwrap(), before, "{name}: undo");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_and_undoes() {
        let (Some(ffmpeg), Some(ffprobe)) = (have("ffmpeg"), have("ffprobe")) else {
            eprintln!("ffmpeg not found; skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("tagfill-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cover = {
            let img = image::RgbImage::from_pixel(32, 32, image::Rgb([10, 120, 200]));
            let mut v = Vec::new();
            image::DynamicImage::ImageRgb8(img)
                .write_to(&mut std::io::Cursor::new(&mut v), image::ImageFormat::Jpeg)
                .unwrap();
            v
        };
        let chapters = vec![
            Chapter {
                start: 0.0,
                end: 1.0,
                title: "One".into(),
            },
            Chapter {
                start: 1.0,
                end: 2.0,
                title: "Two".into(),
            },
        ];
        for ext in ["mp4", "mkv", "m4a", "mp3", "webm", "opus"] {
            let p = dir.join(format!("clip.{ext}"));
            let video = matches!(ext, "mp4" | "mkv" | "webm");
            let mut cmd = Command::new(&ffmpeg);
            cmd.args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=d=2"]);
            if video {
                cmd.args(["-f", "lavfi", "-i", "color=c=red:s=64x64:d=2"]);
            }
            if ext == "webm" {
                cmd.args(["-c:v", "libvpx-vp9", "-c:a", "libopus"]);
            }
            let ok = cmd.arg(&p).status().map(|s| s.success()).unwrap_or(false);
            if !ok {
                eprintln!("could not make a .{ext} test file; skipped");
                continue;
            }
            let before = fs::read(&p).unwrap();
            let change = Change {
                path: p.clone(),
                tags: vec![
                    (Field::Title, "New = title".into()),
                    (Field::Artist, "Uploader".into()),
                    (Field::Link, "https://example.com/v".into()),
                ],
                cover: Some(cover.clone()),
                chapters: takes_chapters(&p).then(|| chapters.clone()),
                info_json: Some("{}".into()),
                keep_mtime: true,
                keep_original: true,
            };
            let n = AtomicUsize::new(0);
            let out = apply(&ffmpeg, Some(&ffprobe), &[change], &n, None);
            assert!(out.errors.is_empty(), "{ext}: {:?}", out.errors);
            let c = probe::read(Some(&ffprobe), &p);
            assert_eq!(c.tag(&["title"]), Some("New = title"), "{ext}");
            assert_eq!(c.tag(&["artist"]), Some("Uploader"), "{ext}");
            match cover_way(&p) {
                CoverWay::Sidecar => assert!(p.with_extension("jpg").exists(), "{ext}"),
                _ => assert!(c.has_cover(), "{ext}: no cover"),
            }
            if takes_chapters(&p) {
                assert_eq!(c.chapters.len(), 2, "{ext}: chapters");
                assert_eq!(c.chapters[1].title, "Two");
            }
            if video {
                assert_eq!(c.video_streams, 1, "{ext}: video stream kept");
            }
            // Writing again replaces the cover rather than adding one.
            let again = Change {
                path: p.clone(),
                tags: vec![(Field::Genre, "Music".into())],
                cover: Some(cover.clone()),
                keep_original: false,
                keep_mtime: true,
                ..Default::default()
            };
            if let Err(e) = write_one(&ffmpeg, Some(&ffprobe), &again) {
                panic!("{ext} again: {e}")
            }
            let c2 = probe::read(Some(&ffprobe), &p);
            if cover_way(&p) != CoverWay::Sidecar {
                assert_eq!(c2.cover_streams.len(), 1, "{ext}: one cover");
            }
            assert_eq!(c2.tag(&["title"]), Some("New = title"), "{ext}: kept");
            let (errs, left) = undo(&out.undo, &n);
            assert!(errs.is_empty() && left.done.is_empty());
            assert_eq!(fs::read(&p).unwrap(), before, "{ext}: undo restores");
            assert!(!probe::info_json_path(&p).unwrap().exists());
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
