//! Looking videos up online: yt-dlp for the details, SponsorBlock for
//! sponsor segments, and the thumbnail for the cover.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::net;
use crate::probe::Chapter;
use crate::tools;

/// The parts of yt-dlp's JSON that Tagfill uses. The whole JSON is kept as
/// well, for the `.info.json` sidecar.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Info {
    pub id: String,
    pub title: Option<String>,
    pub fulltitle: Option<String>,
    pub track: Option<String>,
    pub artist: Option<String>,
    pub artists: Option<Vec<String>>,
    pub creator: Option<String>,
    pub album: Option<String>,
    pub uploader: Option<String>,
    pub channel: Option<String>,
    pub upload_date: Option<String>,
    pub release_date: Option<String>,
    pub release_year: Option<i64>,
    pub description: Option<String>,
    pub tags: Option<Vec<String>>,
    pub categories: Option<Vec<String>>,
    pub genres: Option<Vec<String>>,
    pub chapters: Option<Vec<RawChapter>>,
    pub heatmap: Option<Vec<HeatPoint>>,
    pub thumbnail: Option<String>,
    pub thumbnails: Option<Vec<Thumb>>,
    pub duration: Option<f64>,
    pub webpage_url: Option<String>,
    pub original_url: Option<String>,
    pub extractor_key: Option<String>,
    pub view_count: Option<u64>,
    pub like_count: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RawChapter {
    pub start_time: f64,
    pub end_time: f64,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct HeatPoint {
    pub start_time: f64,
    pub end_time: f64,
    pub value: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Thumb {
    pub url: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub preference: Option<i64>,
}

impl Info {
    pub fn is_youtube(&self) -> bool {
        self.extractor_key
            .as_deref()
            .is_some_and(|k| k.starts_with("Youtube"))
    }

    pub fn url(&self) -> Option<&str> {
        self.webpage_url.as_deref().or(self.original_url.as_deref())
    }

    /// Music videos and YouTube Music tracks carry track/artist; plain videos
    /// fall back to the title and the channel.
    pub fn best_title(&self) -> Option<&str> {
        self.track
            .as_deref()
            .or(self.title.as_deref())
            .or(self.fulltitle.as_deref())
    }

    pub fn best_artist(&self) -> Option<String> {
        if let Some(a) = self.artists.as_ref().filter(|a| !a.is_empty()) {
            return Some(a.join(", "));
        }
        self.artist
            .clone()
            .or_else(|| self.creator.clone())
            .or_else(|| self.channel.clone())
            .or_else(|| self.uploader.clone())
    }

    pub fn uploader(&self) -> Option<&str> {
        self.channel.as_deref().or(self.uploader.as_deref())
    }

    /// The upload (or release) date as YYYY-MM-DD.
    pub fn date(&self) -> Option<String> {
        let d = self.release_date.as_deref().or(self.upload_date.as_deref());
        match d {
            Some(d) if d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()) => {
                Some(format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]))
            }
            _ => self.release_year.map(|y| y.to_string()),
        }
    }

    pub fn genre(&self) -> Option<String> {
        self.genres
            .as_ref()
            .filter(|g| !g.is_empty())
            .map(|g| g.join(", "))
            .or_else(|| self.categories.as_ref().and_then(|c| c.first().cloned()))
    }

    pub fn chapters(&self) -> Vec<Chapter> {
        self.chapters
            .iter()
            .flatten()
            .enumerate()
            .map(|(i, c)| Chapter {
                start: c.start_time,
                end: c.end_time,
                title: c
                    .title
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| format!("Chapter {}", i + 1)),
            })
            .collect()
    }

    /// The biggest thumbnail (yt-dlp's own pick when sizes are unknown).
    pub fn thumbnail_url(&self) -> Option<String> {
        let best = self
            .thumbnails
            .iter()
            .flatten()
            .filter(|t| t.width.is_some() && !t.url.is_empty())
            .max_by_key(|t| {
                (
                    t.width.unwrap_or(0) as u64 * t.height.unwrap_or(0) as u64,
                    t.preference.unwrap_or(0),
                )
            });
        best.map(|t| t.url.clone())
            .or_else(|| self.thumbnail.clone())
    }
}

/// One search result (from a flat search: no details yet).
#[derive(Clone, Debug, Default)]
pub struct Hit {
    pub url: String,
    pub id: String,
    pub title: String,
    pub channel: Option<String>,
    pub duration: Option<f64>,
    /// The site it is on, when known.
    pub site: Option<&'static str>,
    /// The text under a web search result, which often has the caption.
    pub about: Option<String>,
}

/// The browser whose cookies yt-dlp borrows, for sites that need a login
/// (Instagram, Reddit, some X and Facebook posts). Empty means none.
static COOKIES: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

pub fn set_cookies_browser(browser: &str) {
    *COOKIES.write().unwrap_or_else(|e| e.into_inner()) = browser.trim().to_string();
}

fn run_json(ytdlp: &Path, args: &[&str]) -> Result<Value, String> {
    let out = tools::command(ytdlp)
        .args(["--no-warnings", "--ignore-config", "--no-playlist", "-J"])
        .args(["--socket-timeout", "20"])
        .args(cookie_args())
        .args(args)
        .output()
        .map_err(|e| format!("could not run yt-dlp: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .rev()
            .find(|l| l.contains("ERROR"))
            .or_else(|| err.lines().last())
            .unwrap_or("yt-dlp failed")
            .trim_start_matches("ERROR: ")
            .to_string();
        return Err(line);
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("yt-dlp gave odd output: {e}"))
}

fn cookie_args() -> Vec<String> {
    let b = COOKIES.read().unwrap_or_else(|e| e.into_inner()).clone();
    if b.is_empty() {
        Vec::new()
    } else {
        vec!["--cookies-from-browser".into(), b]
    }
}

/// True when yt-dlp's error means the site wants a signed-in user.
/// macOS only lets apps with Full Disk Access read Safari's cookies. True
/// when Tagfill (and so yt-dlp, which it starts) is not allowed to.
pub fn safari_cookies_blocked() -> bool {
    #[cfg(target_os = "macos")]
    {
        let Some(home) = std::env::var_os("HOME") else {
            return false;
        };
        let file = std::path::Path::new(&home)
            .join("Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies");
        matches!(
            std::fs::File::open(file),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied
        )
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// The Full Disk Access list in System Settings.
pub const FULL_DISK_ACCESS_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

/// yt-dlp's error when macOS keeps Safari's cookies from it.
pub fn safari_refused(err: &str) -> bool {
    err.contains("Cookies.binarycookies") && err.contains("not permitted")
}

pub const SAFARI_HELP: &str = "macOS only lets apps with Full Disk Access read Safari's cookies. \
     Add Tagfill under System Settings › Privacy & Security › Full Disk Access, \
     then quit and reopen Tagfill. Or choose another browser under Cookies";

pub fn needs_login(err: &str) -> bool {
    let e = err.to_lowercase();
    e.contains("cookies")
        || e.contains("login")
        || e.contains("log in")
        || e.contains("authentication")
}

/// Full details for one URL (or `ytsearch1:` query).
pub fn info(ytdlp: &Path, url: &str) -> Result<(Info, Value), String> {
    let v = run_json(ytdlp, &["--skip-download", url])?;
    let info: Info = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
    Ok((info, v))
}

/// A quick YouTube search: titles, channels and lengths of the first `n` hits.
pub fn search(ytdlp: &Path, query: &str, n: usize) -> Result<Vec<Hit>, String> {
    site_search(ytdlp, "ytsearch", "YouTube", query, n)
}

/// A search on one of the sites yt-dlp can search itself (`ytsearch`,
/// `scsearch`…).
pub fn site_search(
    ytdlp: &Path,
    prefix: &str,
    site: &'static str,
    query: &str,
    n: usize,
) -> Result<Vec<Hit>, String> {
    let q = format!("{prefix}{n}:{query}");
    let v = run_json(ytdlp, &["--flat-playlist", &q])?;
    Ok(v.get("entries")
        .and_then(|e| e.as_array())
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let id = e.get("id")?.as_str()?.to_string();
            let s = |k: &str| e.get(k).and_then(|x| x.as_str()).map(String::from);
            Some(Hit {
                url: s("url")
                    .or_else(|| s("webpage_url"))
                    .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={id}")),
                title: s("title").unwrap_or_default(),
                channel: s("channel").or_else(|| s("uploader")),
                duration: e.get("duration").and_then(|d| d.as_f64()),
                site: Some(site),
                about: None,
                id,
            })
        })
        .collect())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub category: String,
}

pub fn segment_label(category: &str) -> &str {
    match category {
        "sponsor" => "Sponsor",
        "selfpromo" => "Self-promotion",
        "interaction" => "Subscribe reminder",
        "intro" => "Intro",
        "outro" => "Outro",
        "preview" => "Preview",
        "music_offtopic" => "Non-music",
        "filler" => "Filler",
        _ => "Skip",
    }
}

/// SponsorBlock segments for a YouTube video (empty when it has none).
pub fn sponsor_segments(video_id: &str) -> Result<Vec<Segment>, String> {
    let cats =
        r#"["sponsor","selfpromo","interaction","intro","outro","preview","music_offtopic"]"#;
    let url = format!(
        "https://sponsor.ajay.app/api/skipSegments?videoID={}&categories={}",
        net::encode(video_id),
        net::encode(cats)
    );
    let (status, body) = net::get(&url, 1 << 20)?;
    match status {
        404 => Ok(Vec::new()),
        200 => {
            let v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
            let mut segs: Vec<Segment> = v
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| {
                    let seg = s.get("segment")?.as_array()?;
                    Some(Segment {
                        start: seg.first()?.as_f64()?,
                        end: seg.get(1)?.as_f64()?,
                        category: s.get("category")?.as_str()?.to_string(),
                    })
                })
                .filter(|s| s.end > s.start)
                .collect();
            segs.sort_by(|a, b| a.start.total_cmp(&b.start));
            Ok(segs)
        }
        s => Err(format!("SponsorBlock answered {s}")),
    }
}

/// Puts SponsorBlock segments into a chapter list: chapters are cut where a
/// segment starts and ends, and the segment gets its own chapter.
pub fn merge_segments(chapters: &[Chapter], segs: &[Segment], duration: f64) -> Vec<Chapter> {
    if segs.is_empty() {
        return chapters.to_vec();
    }
    let base: Vec<Chapter> = if chapters.is_empty() {
        vec![Chapter {
            start: 0.0,
            end: duration,
            title: "Video".into(),
        }]
    } else {
        chapters.to_vec()
    };
    let end = base.last().map(|c| c.end).unwrap_or(duration).max(duration);
    let mut cuts: Vec<f64> = base.iter().map(|c| c.start).collect();
    for s in segs {
        cuts.push(s.start.max(0.0));
        cuts.push(s.end.min(end));
    }
    cuts.push(end);
    cuts.sort_by(|a, b| a.total_cmp(b));
    cuts.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    let mut out: Vec<Chapter> = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b - a < 0.5 {
            continue;
        }
        let mid = (a + b) / 2.0;
        let title = segs
            .iter()
            .find(|s| s.start <= mid && mid < s.end)
            .map(|s| segment_label(&s.category).to_string())
            .or_else(|| {
                base.iter()
                    .rev()
                    .find(|c| c.start <= mid)
                    .map(|c| c.title.clone())
            })
            .unwrap_or_else(|| "Video".into());
        // Pieces of the same chapter on either side of nothing stay one.
        if let Some(last) = out.last_mut()
            && last.title == title
            && (last.end - a).abs() < 0.5
        {
            last.end = b;
            continue;
        }
        out.push(Chapter {
            start: a,
            end: b,
            title,
        });
    }
    out
}

/// A cover picture, re-encoded as JPEG so every container takes it.
#[derive(Clone)]
pub struct Cover {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// RGBA pixels of a small preview, for the window.
    pub preview: (u32, u32, Vec<u8>),
}

impl std::fmt::Debug for Cover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cover {}x{}", self.width, self.height)
    }
}

pub fn cover_from_bytes(bytes: &[u8], square: bool) -> Result<Cover, String> {
    let mut img = image::load_from_memory(bytes).map_err(|e| format!("odd picture: {e}"))?;
    if square {
        let (w, h) = (img.width(), img.height());
        let side = w.min(h);
        img = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    }
    let rgb = img.to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 92)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    let small = img.thumbnail(480, 480).to_rgba8();
    Ok(Cover {
        jpeg,
        width: img.width(),
        height: img.height(),
        preview: (small.width(), small.height(), small.into_raw()),
    })
}

pub fn download_cover(url: &str, square: bool) -> Result<Cover, String> {
    let bytes = net::get_bytes(url, 20 << 20)?;
    cover_from_bytes(&bytes, square)
}

/// The yt-dlp JSON trimmed for an `.info.json` sidecar: everything except
/// the long download lists.
pub fn sidecar_json(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        for k in [
            "formats",
            "requested_formats",
            "requested_downloads",
            "automatic_captions",
            "subtitles",
            "http_headers",
            "_format_sort_fields",
            "storyboards",
        ] {
            o.remove(k);
        }
    }
    v
}

/// Small pause between web requests in a batch, to be polite.
pub fn pause() {
    std::thread::sleep(Duration::from_millis(250));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(s: f64, e: f64, t: &str) -> Chapter {
        Chapter {
            start: s,
            end: e,
            title: t.into(),
        }
    }

    #[test]
    fn segments_become_chapters() {
        let segs = vec![Segment {
            start: 30.0,
            end: 60.0,
            category: "sponsor".into(),
        }];
        let out = merge_segments(&[], &segs, 120.0);
        assert_eq!(
            out,
            vec![
                ch(0.0, 30.0, "Video"),
                ch(30.0, 60.0, "Sponsor"),
                ch(60.0, 120.0, "Video")
            ]
        );
        let chapters = vec![ch(0.0, 50.0, "One"), ch(50.0, 120.0, "Two")];
        let out = merge_segments(&chapters, &segs, 120.0);
        assert_eq!(
            out,
            vec![
                ch(0.0, 30.0, "One"),
                ch(30.0, 60.0, "Sponsor"),
                ch(60.0, 120.0, "Two")
            ]
        );
    }

    #[test]
    fn reads_info() {
        let v: Value = serde_json::from_str(
            r#"{"id":"abc","title":"Song (Official Video)","track":"Song","artists":["A","B"],
                "channel":"A - Topic","upload_date":"20091025","categories":["Music"],
                "chapters":[{"start_time":0,"end_time":10,"title":""}],
                "thumbnails":[{"url":"s","width":120,"height":90},{"url":"b","width":1280,"height":720},{"url":"x"}],
                "extractor_key":"Youtube","webpage_url":"https://www.youtube.com/watch?v=abc"}"#,
        )
        .unwrap();
        let i: Info = serde_json::from_value(v).unwrap();
        assert_eq!(i.best_title(), Some("Song"));
        assert_eq!(i.best_artist().as_deref(), Some("A, B"));
        assert_eq!(i.date().as_deref(), Some("2009-10-25"));
        assert_eq!(i.genre().as_deref(), Some("Music"));
        assert_eq!(i.thumbnail_url().as_deref(), Some("b"));
        assert_eq!(i.chapters()[0].title, "Chapter 1");
        assert!(i.is_youtube());
    }

    #[test]
    fn cover_is_reencoded() {
        let img = image::RgbImage::from_pixel(64, 36, image::Rgb([200, 10, 10]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let c = cover_from_bytes(&png, true).unwrap();
        assert_eq!((c.width, c.height), (36, 36));
        assert_eq!(&c.jpeg[..2], &[0xFF, 0xD8]);
    }
}

#[cfg(test)]
mod safari_tests {
    #[test]
    fn spots_refused_safari_cookies() {
        let e = "ERROR: [Errno 1] Operation not permitted: '/Users/a/Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies'";
        assert!(super::safari_refused(e));
        assert!(!super::safari_refused(
            "ERROR: Requested format is not available"
        ));
    }
}
