//! Working out which online video a file is: from its `.info.json`, a link
//! in its tags, a video id in its name, or a search on its name.

use std::path::Path;

use crate::probe::{self, Current};

/// Where to look a file up.
#[derive(Clone, Debug, PartialEq)]
pub enum Clue {
    /// A link or id that names the video exactly.
    Url { url: String, via: &'static str },
    /// Words to search for.
    Search(String),
}

pub fn yt_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

fn is_yt_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        // Plain words of 11 letters are not ids; real ids nearly always mix.
        && s.bytes().any(|b| b.is_ascii_digit() || b == b'-' || b == b'_' || b.is_ascii_uppercase())
        && s.bytes().any(|b| b.is_ascii_lowercase())
}

/// The YouTube id yt-dlp puts in its default file names: `Title [id].ext`.
pub fn id_in_name(stem: &str) -> Option<String> {
    let mut rest = stem;
    let mut found = None;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else { break };
        let inner = &after[..close];
        if is_yt_id(inner) {
            found = Some(inner.to_string());
        }
        rest = &after[close + 1..];
    }
    found
}

/// The first http(s) link in some text.
pub fn first_url(text: &str) -> Option<String> {
    let start = text.find("https://").or_else(|| text.find("http://"))?;
    let url: String = text[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '<' | '>' | ')' | ']'))
        .collect();
    (url.len() > 10).then_some(url)
}

/// The best clue for a file, strongest first.
pub fn clue(path: &Path, current: &Current) -> Clue {
    if let Some(info) = probe::info_json_path(path)
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    {
        let s = |k: &str| info.get(k).and_then(|v| v.as_str()).map(String::from);
        if let Some(url) = s("webpage_url").or_else(|| s("original_url")) {
            return Clue::Url {
                url,
                via: "info.json",
            };
        }
    }
    for key in ["purl", "comment", "url", "description", "synopsis"] {
        if let Some(url) = current.tags.get(key).and_then(|t| first_url(t)) {
            return Clue::Url {
                url,
                via: "link in tags",
            };
        }
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(id) = id_in_name(&stem) {
        return Clue::Url {
            url: yt_url(&id),
            via: "id in file name",
        };
    }
    let from_tags = match (
        current.tag(&["artist", "album_artist"]),
        current.tag(&["title"]),
    ) {
        (Some(a), Some(t)) if !t.to_lowercase().contains(&a.to_lowercase()) => {
            Some(format!("{a} {t}"))
        }
        (_, Some(t)) => Some(t.to_string()),
        _ => None,
    };
    Clue::Search(from_tags.unwrap_or_else(|| clean_name(&stem)))
}

/// A file name made into search words: no brackets with ids or junk, no
/// underscores, no download-site leftovers.
pub fn clean_name(stem: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    let mut group = String::new();
    for c in stem.chars() {
        match c {
            '[' | '(' | '{' => {
                depth += 1;
                group.clear();
            }
            ']' | ')' | '}' if depth > 0 => {
                depth -= 1;
                // Keep groups that carry meaning, like "(feat. X)" or "(Live)".
                let g = group.trim();
                let lower = g.to_lowercase();
                if !is_yt_id(g)
                    && !g.chars().all(|c| c.is_ascii_digit())
                    && ![
                        "official", "lyric", "audio", "video", "hd", "4k", "1080p", "720p",
                    ]
                    .iter()
                    .any(|w| lower.contains(w))
                {
                    out.push(' ');
                    out.push_str(g);
                    out.push(' ');
                }
            }
            _ if depth > 0 => group.push(c),
            '_' | '.' => out.push(' '),
            _ => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !matches!(*w, "the" | "a" | "and" | "of" | "ft" | "feat"))
        .map(String::from)
        .collect()
}

/// How much of the query's words appear in the candidate (0..1).
pub fn title_score(query: &str, candidate: &str) -> f32 {
    let q = words(query);
    if q.is_empty() {
        return 0.0;
    }
    let c = words(candidate);
    let hit = q.iter().filter(|w| c.contains(w)).count() as f32;
    // A little penalty when the candidate has lots of extra words.
    let extra = c.iter().filter(|w| !q.contains(w)).count() as f32;
    (hit / q.len() as f32 - extra * 0.02).clamp(0.0, 1.0)
}

/// 1 when the lengths agree within 2 s, falling to 0 at 30 s apart.
pub fn duration_score(a: f64, b: f64) -> f32 {
    let d = (a - b).abs();
    if d <= 2.0 {
        1.0
    } else {
        (1.0 - (d - 2.0) / 28.0).clamp(0.0, 1.0) as f32
    }
}

/// How sure a search hit is the file (0..1).
pub fn score(
    query: &str,
    title: &str,
    channel: Option<&str>,
    file: Option<f64>,
    hit: Option<f64>,
) -> f32 {
    let full = match channel {
        Some(ch) => format!("{title} {ch}"),
        None => title.to_string(),
    };
    let t = title_score(query, &full);
    let base = match (file, hit) {
        (Some(a), Some(b)) => t * 0.7 + duration_score(a, b) * 0.3,
        _ => t * 0.85,
    };
    // The artist's own channel beats re-uploads with the same title.
    (base
        + if channel_matches(query, channel) {
            0.05
        } else {
            0.0
        })
    .min(1.0)
}

/// True when the channel's name (minus "VEVO", "- Topic"…) is in the query.
fn channel_matches(query: &str, channel: Option<&str>) -> bool {
    let Some(ch) = channel else { return false };
    let q = words(query);
    let c: Vec<String> = words(ch)
        .into_iter()
        .filter(|w| !matches!(w.as_str(), "vevo" | "topic" | "official" | "music" | "tv"))
        .collect();
    if !c.is_empty() && c.iter().all(|w| q.contains(w)) {
        return true;
    }
    // "RickAstleyVEVO" style names, written as one word.
    let squash = |s: &str| -> String {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect()
    };
    let ch = squash(ch);
    let ch = ch.strip_suffix("vevo").unwrap_or(&ch);
    ch.len() >= 4 && squash(query).contains(ch)
}

/// How sure an exact link is the file: certain, unless the lengths differ.
pub fn exact_score(file: Option<f64>, found: Option<f64>) -> f32 {
    match (file, found) {
        (Some(a), Some(b)) if (a - b).abs() > 5.0 => 0.6,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ids() {
        assert_eq!(
            id_in_name("Rick Astley - Never Gonna Give You Up [dQw4w9WgXcQ]").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(id_in_name("Some song [Remastered]"), None);
        assert_eq!(id_in_name("no brackets"), None);
    }

    #[test]
    fn cleans_names() {
        assert_eq!(
            clean_name("Artist_-_Song (Official Video) [dQw4w9WgXcQ]"),
            "Artist - Song"
        );
        assert_eq!(
            clean_name("Song (feat. Someone) (2009)"),
            "Song feat. Someone"
        );
        assert_eq!(clean_name("01. Track name"), "01 Track name");
    }

    #[test]
    fn finds_links() {
        assert_eq!(
            first_url("Downloaded from https://youtu.be/abc123 today").as_deref(),
            Some("https://youtu.be/abc123")
        );
        assert_eq!(first_url("nothing here"), None);
    }

    #[test]
    fn scores() {
        let s = score(
            "Rick Astley Never Gonna Give You Up",
            "Rick Astley - Never Gonna Give You Up (Official Video)",
            Some("Rick Astley"),
            Some(213.0),
            Some(212.0),
        );
        assert!(s > 0.85, "{s}");
        let bad = score(
            "Rick Astley Never Gonna Give You Up",
            "Cooking pasta",
            None,
            Some(213.0),
            Some(900.0),
        );
        assert!(bad < 0.2, "{bad}");
        assert!(channel_matches(
            "rick astley never gonna",
            Some("RickAstleyVEVO")
        ));
        assert!(channel_matches(
            "rick astley never gonna",
            Some("Rick Astley - Topic")
        ));
        assert!(!channel_matches(
            "rick astley never gonna",
            Some("Amazing Lyrics")
        ));
        assert_eq!(exact_score(Some(100.0), Some(130.0)), 0.6);
        assert_eq!(exact_score(None, Some(130.0)), 1.0);
    }
}
