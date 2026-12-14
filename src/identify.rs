//! Working out which online video a file is: from its `.info.json`, a link
//! in its tags, a video id in its name, or a search on its name.

use std::path::Path;

use crate::probe::{self, Current};
use crate::sites::{self, Shape, Site, is_yt_id};

/// Where to look a file up.
#[derive(Clone, Debug, PartialEq)]
pub enum Clue {
    /// A link that names the video exactly.
    Url { url: String, via: &'static str },
    /// Ids in the name that might be from these sites: tried in order, and
    /// if none works, the words are searched for.
    Guesses { guesses: Vec<Guess>, query: String },
    /// Words to search for.
    Search(String),
}

/// A link made from an id in the file name, on a site it might be from.
#[derive(Clone, Debug, PartialEq)]
pub struct Guess {
    pub site: &'static str,
    pub url: String,
}

/// The YouTube id yt-dlp puts in its file names: `Title [id].ext`, or the
/// old default `Title-id.ext`.
pub fn id_in_name(stem: &str) -> Option<String> {
    let mut found = bracketed(stem).into_iter().rfind(|t| is_yt_id(t));
    if found.is_none() && stem.len() > 12 && stem.is_char_boundary(stem.len() - 11) {
        let (head, tail) = stem.split_at(stem.len() - 11);
        if head.ends_with('-') && is_yt_id(tail) {
            found = Some(tail.to_string());
        }
    }
    found
}

/// Everything in `[brackets]`.
fn bracketed(stem: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = stem;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else { break };
        out.push(after[..close].trim().to_string());
        rest = &after[close + 1..];
    }
    out
}

/// Loose words of the name that could be ids.
fn bare(stem: &str) -> Vec<String> {
    stem.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .flat_map(|w| {
            // "snaptik_7301…" and "Title-7301…": try the pieces too.
            let mut v = vec![w.to_string()];
            v.extend(w.split(['_', '-']).map(String::from));
            v
        })
        .filter(|w| w.len() >= 3)
        .collect()
}

/// Links to try for the ids in a name, most likely first. `context` is the
/// name with its folders, for words like "TikTok" that hint at the site.
/// `only`, when not empty, is the sites the user said the folder's files
/// came from: only those are tried, and their plain-looking ids too.
pub fn guesses(stem: &str, context: &str, audio: bool, only: &[&'static Site]) -> Vec<Guess> {
    let hinted = focus(context, only);
    let mut tokens: Vec<(String, bool)> = bracketed(stem).into_iter().map(|t| (t, true)).collect();
    if let Some(id) = id_in_name(stem) {
        tokens.push((id, true));
    }
    tokens.extend(bare(stem).into_iter().map(|t| (t, false)));

    let mut out: Vec<Guess> = Vec::new();
    let mut push = |site: &Site, id: &str| {
        let url = (site.url)(id);
        let real = !url.is_empty();
        if real && !out.iter().any(|g| g.url == url) {
            out.push(Guess {
                site: site.name,
                url,
            });
        }
        real
    };
    let mut any = false;
    // Sites the name or folder mentions come first, whatever the id's shape.
    for site in &hinted {
        for (t, _) in &tokens {
            if (site.is_id)(t) {
                any |= push(site, t);
            }
        }
    }
    // Distinctive shapes first; a bare number on a music file is more
    // likely SoundCloud than Vimeo.
    let mut order: Vec<&Site> = sites::SITES.iter().collect();
    order.sort_by_key(|s| (s.shape, !(audio && s.name == "SoundCloud")));
    for (t, in_brackets) in &tokens {
        for site in &order {
            let ok = match site.shape {
                Shape::Distinct => true,
                Shape::Bracketed => *in_brackets,
                Shape::HintOnly => false,
            };
            if ok && (site.is_id)(t) {
                any |= push(site, t);
            }
        }
    }
    // yt-dlp names files "Title [id].ext", so a bracketed word is almost
    // surely an id even when its shape could be many sites': as a last
    // resort, try the sites with plain-looking ids too.
    if !any {
        for (t, in_brackets) in &tokens {
            if !*in_brackets {
                continue;
            }
            for site in sites::SITES.iter().filter(|s| s.shape == Shape::HintOnly) {
                if (site.is_id)(t) {
                    push(site, t);
                }
            }
        }
    }
    if !only.is_empty() {
        out.retain(|g| only.iter().any(|s| s.name == g.site));
    }
    out.truncate(5);
    out
}

/// The sites to favour: the user's choice for the folder (those named in the
/// file's name first), or else the sites the name and folders mention.
fn focus(context: &str, only: &[&'static Site]) -> Vec<&'static Site> {
    let named = sites::hinted(context);
    if only.is_empty() {
        return named;
    }
    let mut out: Vec<&'static Site> = named
        .into_iter()
        .filter(|s| only.iter().any(|o| o.name == s.name))
        .collect();
    for s in only {
        if !out.iter().any(|o| o.name == s.name) {
            out.push(s);
        }
    }
    out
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
pub fn clue(path: &Path, current: &Current, only: &[&'static Site]) -> Clue {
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
    let query = from_tags.unwrap_or_else(|| clean_name(&stem));
    let audio = probe::AUDIO.contains(&probe::ext_of(path).as_str());
    let guesses = guesses(&stem, &context(path), audio, only);
    if guesses.is_empty() {
        Clue::Search(query)
    } else {
        Clue::Guesses { guesses, query }
    }
}

/// The file's name with its two parent folders: "TikTok/saved/clip.mp4".
pub fn context(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .rev()
        .take(3)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.into_iter().rev().collect::<Vec<_>>().join("/")
}

/// The sites to search for this file: the folder's chosen sites, or else
/// those its name or folders mention.
pub fn hinted_sites(path: &Path, only: &[&'static Site]) -> Vec<&'static Site> {
    focus(&context(path), only)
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
                    && !looks_like_id(g)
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
    if let Some(id) = id_in_name(stem)
        && let Some(cut) = out.trim_end().strip_suffix(&id)
    {
        out = cut.trim_end_matches(['-', ' ']).to_string();
    }
    out.split_whitespace()
        .filter(|w| {
            let l = w.to_lowercase();
            !looks_like_id(w)
                && !(w.len() >= 6 && w.chars().all(|c| c.is_ascii_digit()))
                && !JUNK.contains(&l.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Downloader and site names that end up in file names but not in titles.
const JUNK: &[&str] = &[
    "snaptik",
    "ssstik",
    "musicaldown",
    "tikmate",
    "savetik",
    "tiktokio",
    "snapinsta",
    "igram",
    "savefrom",
    "y2mate",
    "yt1s",
    "ytmp3",
    "ssyoutube",
    "io",
    "com",
    "tiktok",
    "twitter",
    "instagram",
    "reddit",
    "facebook",
    "download",
    "downloaded",
];

/// True for words shaped like an id from a site with a distinctive id.
fn looks_like_id(w: &str) -> bool {
    sites::SITES
        .iter()
        .any(|s| s.shape == Shape::Distinct && (s.is_id)(w))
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

/// For web search results, whose titles ("… | TikTok") and snippets carry
/// many words of their own: the share of the query's words found anywhere
/// in them, with no penalty for extra words.
pub fn loose_score(query: &str, text: &str, file: Option<f64>, hit: Option<f64>) -> f32 {
    let q = words(query);
    if q.is_empty() {
        return 0.0;
    }
    let c = words(text);
    let t = q.iter().filter(|w| c.contains(w)).count() as f32 / q.len() as f32;
    match (file, hit) {
        (Some(a), Some(b)) => t * 0.7 + duration_score(a, b) * 0.3,
        _ => t * 0.85,
    }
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
        assert_eq!(
            id_in_name("Old template-dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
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
        assert_eq!(clean_name("snaptik_7301234567890123456"), "");
        assert_eq!(clean_name("Funny cat [7301234567890123456]"), "Funny cat");
        assert_eq!(clean_name("Some talk-dQw4w9WgXcQ"), "Some talk");
    }

    #[test]
    fn guesses_sites() {
        let sites = |stem: &str, ctx: &str| {
            guesses(stem, ctx, false, &[])
                .into_iter()
                .map(|g| g.site)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            sites("Funny cat [7301234567890123456]", "x/Funny cat"),
            ["TikTok", "Douyin"]
        );
        assert_eq!(
            sites("ssstik.io_7301234567890123456", "dl/a"),
            ["TikTok", "Douyin"]
        );
        assert_eq!(sites("clip [1577855540407197696]", "dl/a"), ["X"]);
        assert_eq!(sites("Song [dQw4w9WgXcQ]", "dl/a")[0], "YouTube");
        // An 11-letter id could be Instagram's too; YouTube is tried first.
        assert_eq!(
            sites("Clip [dQw4w9WgXcQ]", "dl/a"),
            ["YouTube", "Instagram"]
        );
        assert_eq!(sites("Reel [dQw4w9WgXcQ]", "Instagram/a")[0], "Instagram");
        assert_eq!(sites("Talk [76979871]", "dl/a"), ["Vimeo", "SoundCloud"]);
        assert_eq!(sites("Mix [76979871]", "dl/a").len(), 2);
        assert_eq!(sites("Thing [abc123x]", "Reddit/a"), ["Reddit"]);
        // A bracketed id no shape claims: the plain-id sites are tried too.
        assert!(sites("Thing [abc123x]", "dl/a").contains(&"Reddit"));
        assert!(sites("Thing [abc123x]", "dl/a").len() <= 5);
        // Not without brackets.
        assert!(!sites("Thing abc123x", "dl/a").contains(&"Reddit"));
        assert_eq!(sites("Plain name", "dl/a"), Vec::<&str>::new());
        assert_eq!(
            sites("Video [BV13x41117TL]", "dl/a"),
            ["Bilibili", "Instagram"]
        );
        assert_eq!(
            guesses("Mix [76979871]", "dl/a", true, &[])[0].site,
            "SoundCloud"
        );
    }

    #[test]
    fn folder_sites_restrict_guesses() {
        let only = |names: &[&str]| -> Vec<&'static Site> {
            names.iter().map(|n| sites::by_name(n).unwrap()).collect()
        };
        let g = |stem: &str, names: &[&str]| {
            guesses(stem, "dl/a", false, &only(names))
                .into_iter()
                .map(|g| g.site)
                .collect::<Vec<_>>()
        };
        // Only the chosen sites, even when another site's shape fits better.
        assert_eq!(g("Clip [dQw4w9WgXcQ]", &["Instagram"]), ["Instagram"]);
        assert_eq!(
            g("Funny [7301234567890123456]", &["Vimeo"]),
            Vec::<&str>::new()
        );
        // Plain ids count once the site is chosen.
        assert_eq!(g("Thing [abc123x]", &["Reddit"]), ["Reddit"]);
        assert_eq!(g("35457073", &["AcFun", "Reddit"]), ["AcFun", "Reddit"]);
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
