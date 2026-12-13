//! Listing media files and reading what they already carry (tags, chapters,
//! cover, length) with ffprobe.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::tools;

pub const VIDEO: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "ts", "mpg", "mpeg", "3gp",
];
pub const AUDIO: &[&str] = &[
    "mp3", "m4a", "aac", "flac", "opus", "ogg", "oga", "wav", "wma", "aiff", "aif", "alac", "mka",
];

pub fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn is_media(p: &Path) -> bool {
    let e = ext_of(p);
    VIDEO.contains(&e.as_str()) || AUDIO.contains(&e.as_str())
}

/// Media files in a folder (and its subfolders, if asked), sorted by path.
/// Hidden files are skipped, which also skips Tagfill's own backups.
pub fn list_media(root: &Path, recursive: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            match entry.file_type() {
                Ok(t) if t.is_dir() => {
                    if recursive {
                        dirs.push(p);
                    }
                }
                Ok(_) if is_media(&p) => out.push(p),
                _ => {}
            }
        }
    }
    out.sort();
    out
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Chapter {
    pub start: f64,
    pub end: f64,
    pub title: String,
}

/// What a file already has.
#[derive(Clone, Debug, Default)]
pub struct Current {
    /// Tags with lower-case keys (format tags, plus the first audio stream's
    /// for Ogg/Opus, where tags live on the stream).
    pub tags: BTreeMap<String, String>,
    pub duration: Option<f64>,
    pub chapters: Vec<Chapter>,
    /// Stream indexes of embedded covers (attached pictures, or image
    /// attachments in Matroska).
    pub cover_streams: Vec<usize>,
    /// Number of video streams that are real video (not covers).
    pub video_streams: usize,
    /// Number of attachment streams (Matroska), and how many are pictures.
    pub attachments: usize,
    pub image_attachments: usize,
    pub error: Option<String>,
}

impl Current {
    pub fn tag(&self, keys: &[&str]) -> Option<&str> {
        keys.iter()
            .find_map(|k| self.tags.get(*k))
            .map(|s| s.as_str())
            .filter(|s| !s.trim().is_empty())
    }

    pub fn has_cover(&self) -> bool {
        !self.cover_streams.is_empty()
    }
}

/// The sidecar picture next to a file, if any (`name.jpg`, `cover.jpg`…).
pub fn sidecar_cover(path: &Path) -> Option<PathBuf> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let dir = path.parent()?;
    ["jpg", "jpeg", "png", "webp"]
        .iter()
        .map(|e| dir.join(format!("{stem}.{e}")))
        .find(|p| p.is_file())
}

pub fn info_json_path(path: &Path) -> Option<PathBuf> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    Some(path.parent()?.join(format!("{stem}.info.json")))
}

pub fn read(ffprobe: Option<&Path>, path: &Path) -> Current {
    let Some(ffprobe) = ffprobe else {
        return Current {
            error: Some("ffprobe is missing".into()),
            ..Default::default()
        };
    };
    let out = tools::command(ffprobe)
        .args(["-v", "error", "-print_format", "json"])
        .args(["-show_format", "-show_streams", "-show_chapters"])
        .arg(path)
        .output();
    match out {
        Ok(o) if o.status.success() => match serde_json::from_slice::<Value>(&o.stdout) {
            Ok(v) => parse(&v),
            Err(e) => Current {
                error: Some(e.to_string()),
                ..Default::default()
            },
        },
        Ok(o) => Current {
            error: Some(
                String::from_utf8_lossy(&o.stderr)
                    .lines()
                    .last()
                    .unwrap_or("ffprobe failed")
                    .to_string(),
            ),
            ..Default::default()
        },
        Err(e) => Current {
            error: Some(e.to_string()),
            ..Default::default()
        },
    }
}

fn add_tags(into: &mut BTreeMap<String, String>, v: &Value) {
    if let Some(t) = v.get("tags").and_then(|t| t.as_object()) {
        for (k, val) in t {
            if let Some(s) = val.as_str() {
                into.entry(k.to_lowercase())
                    .or_insert_with(|| s.to_string());
            }
        }
    }
}

pub fn parse(v: &Value) -> Current {
    let mut c = Current::default();
    if let Some(f) = v.get("format") {
        add_tags(&mut c.tags, f);
        c.duration = f
            .get("duration")
            .and_then(|d| d.as_str())
            .and_then(|d| d.parse().ok());
    }
    let mut audio_tags_done = false;
    for s in v
        .get("streams")
        .and_then(|s| s.as_array())
        .into_iter()
        .flatten()
    {
        let idx = s.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
        let kind = s.get("codec_type").and_then(|t| t.as_str()).unwrap_or("");
        let attached = s
            .pointer("/disposition/attached_pic")
            .and_then(|d| d.as_i64())
            == Some(1);
        match kind {
            "video" if attached => c.cover_streams.push(idx),
            "video" => c.video_streams += 1,
            "attachment" => {
                c.attachments += 1;
                let mime = s
                    .pointer("/tags/mimetype")
                    .and_then(|m| m.as_str())
                    .unwrap_or("");
                if mime.starts_with("image/") {
                    c.cover_streams.push(idx);
                    c.image_attachments += 1;
                }
            }
            "audio" if !audio_tags_done => {
                add_tags(&mut c.tags, s);
                audio_tags_done = true;
            }
            _ => {}
        }
    }
    for ch in v
        .get("chapters")
        .and_then(|c| c.as_array())
        .into_iter()
        .flatten()
    {
        let num = |k: &str| {
            ch.get(k)
                .and_then(|x| x.as_str())
                .and_then(|x| x.parse::<f64>().ok())
        };
        if let (Some(start), Some(end)) = (num("start_time"), num("end_time")) {
            let title = ch
                .pointer("/tags/title")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string();
            c.chapters.push(Chapter { start, end, title });
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffprobe_json() {
        let v: Value = serde_json::from_str(
            r#"{
              "streams": [
                {"index": 0, "codec_type": "audio", "tags": {"TITLE": "Stream title"}},
                {"index": 1, "codec_type": "video", "disposition": {"attached_pic": 1}},
                {"index": 2, "codec_type": "attachment", "tags": {"mimetype": "image/jpeg"}}
              ],
              "chapters": [
                {"start_time": "0.000000", "end_time": "12.5", "tags": {"title": "Intro"}}
              ],
              "format": {"duration": "212.1", "tags": {"title": "Format title", "ARTIST": "Someone"}}
            }"#,
        )
        .unwrap();
        let c = parse(&v);
        assert_eq!(c.tag(&["title"]), Some("Format title"));
        assert_eq!(c.tag(&["artist"]), Some("Someone"));
        assert_eq!(c.duration, Some(212.1));
        assert_eq!(c.cover_streams, vec![1, 2]);
        assert_eq!(c.attachments, 1);
        assert_eq!(c.video_streams, 0);
        assert_eq!(c.chapters[0].title, "Intro");
        assert_eq!(c.chapters[0].end, 12.5);
    }
}
