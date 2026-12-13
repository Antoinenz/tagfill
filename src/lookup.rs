//! One file's lookup from start to finish: find the video, fetch its
//! details, cover and SponsorBlock segments.

use std::path::Path;

use serde_json::Value;

use crate::fetch::{self, Cover, Hit, Info, Segment};
use crate::identify::{self, Clue};
use crate::probe::{self, Current};

#[derive(Clone, Debug)]
pub enum Want {
    /// Use the file's own clues.
    Auto,
    /// This exact link.
    Url(String),
    /// Search for these words.
    Search(String),
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub covers: bool,
    pub square_audio_covers: bool,
    pub sponsorblock: bool,
}

pub struct Found {
    pub info: Info,
    pub raw: Value,
    pub score: f32,
    pub via: String,
    pub cover: Option<Cover>,
    pub cover_error: Option<String>,
    pub segments: Vec<Segment>,
}

pub struct Outcome {
    /// What was searched for (empty when a link was used).
    pub query: String,
    pub hits: Vec<(Hit, f32)>,
    pub found: Option<Found>,
    pub error: Option<String>,
}

/// Below this, a search's best hit is not even offered.
const MIN_SCORE: f32 = 0.35;

pub fn look_up(
    ytdlp: &Path,
    path: &Path,
    current: &Current,
    want: &Want,
    opts: Options,
) -> Outcome {
    let clue = match want {
        Want::Auto => identify::clue(path, current),
        Want::Url(u) => Clue::Url {
            url: u.clone(),
            via: "chosen link",
        },
        Want::Search(q) => Clue::Search(q.clone()),
    };
    let mut out = Outcome {
        query: String::new(),
        hits: Vec::new(),
        found: None,
        error: None,
    };
    let (url, via, score_hint) = match clue {
        Clue::Url { url, via } => (url, via.to_string(), None),
        Clue::Search(q) => {
            out.query = q.clone();
            if q.trim().is_empty() {
                out.error = Some("Nothing to search for".into());
                return out;
            }
            match fetch::search(ytdlp, &q, 6) {
                Ok(hits) => {
                    let mut scored: Vec<(Hit, f32)> = hits
                        .into_iter()
                        .map(|h| {
                            let s = identify::score(
                                &q,
                                &h.title,
                                h.channel.as_deref(),
                                current.duration,
                                h.duration,
                            );
                            (h, s)
                        })
                        .collect();
                    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
                    out.hits = scored;
                }
                Err(e) => {
                    out.error = Some(e);
                    return out;
                }
            }
            match out.hits.first() {
                Some((h, s)) if *s >= MIN_SCORE => (h.url.clone(), "search".to_string(), Some(*s)),
                Some(_) => {
                    out.error = Some("No close match; pick one below or search again".into());
                    return out;
                }
                None => {
                    out.error = Some("Nothing found".into());
                    return out;
                }
            }
        }
    };

    let (info, raw) = match fetch::info(ytdlp, &url) {
        Ok(x) => x,
        Err(e) => {
            // An .info.json from the download still has everything, offline.
            match local_info(path).filter(|_| via == "info.json") {
                Some(x) => x,
                None => {
                    out.error = Some(e);
                    return out;
                }
            }
        }
    };
    let score = match score_hint {
        // Now the real title, channel and length are known, score once more.
        Some(_) => identify::score(
            &out.query,
            info.title.as_deref().unwrap_or_default(),
            info.uploader(),
            current.duration,
            info.duration,
        ),
        None => identify::exact_score(current.duration, info.duration),
    };

    let audio = probe::AUDIO.contains(&probe::ext_of(path).as_str());
    let (mut cover, mut cover_error) = (None, None);
    if opts.covers
        && let Some(u) = info.thumbnail_url()
    {
        match fetch::download_cover(&u, audio && opts.square_audio_covers) {
            Ok(c) => cover = Some(c),
            Err(e) => cover_error = Some(e),
        }
    }
    let segments = if opts.sponsorblock && info.is_youtube() && !info.id.is_empty() {
        fetch::sponsor_segments(&info.id).unwrap_or_default()
    } else {
        Vec::new()
    };
    out.found = Some(Found {
        info,
        raw,
        score: score.clamp(0.0, 1.0),
        via,
        cover,
        cover_error,
        segments,
    });
    out
}

fn local_info(path: &Path) -> Option<(Info, Value)> {
    let v: Value =
        serde_json::from_slice(&std::fs::read(probe::info_json_path(path)?).ok()?).ok()?;
    Some((serde_json::from_value(v.clone()).ok()?, v))
}

#[cfg(test)]
mod live {
    use super::*;

    /// Real lookups against YouTube: `cargo test -- --ignored live_lookup --nocapture`.
    #[test]
    #[ignore]
    fn live_lookup() {
        let ytdlp = crate::tools::find("yt-dlp").expect("yt-dlp");
        let opts = Options {
            covers: true,
            square_audio_covers: true,
            sponsorblock: true,
        };
        let current = Current {
            duration: Some(213.0),
            ..Default::default()
        };
        let by_id = look_up(
            &ytdlp,
            Path::new("/nowhere/Never Gonna Give You Up [dQw4w9WgXcQ].mp4"),
            &current,
            &Want::Auto,
            opts,
        );
        let f = by_id.found.expect("found by id");
        println!(
            "id: {:?} by {:?}, {}%, via {}, heat {}, cover {:?}, segments {}",
            f.info.title,
            f.info.uploader(),
            f.score * 100.0,
            f.via,
            f.info.heatmap.as_ref().map(|h| h.len()).unwrap_or(0),
            f.cover,
            f.segments.len()
        );
        assert_eq!(f.via, "id in file name");
        assert!(f.score > 0.9);

        let by_search = look_up(
            &ytdlp,
            Path::new("/nowhere/rick_astley-never_gonna_give_you_up.m4a"),
            &current,
            &Want::Auto,
            opts,
        );
        println!("search for {:?}:", by_search.query);
        for (h, s) in &by_search.hits {
            println!(
                "  {:>3.0}% {} · {:?} · {:?}",
                s * 100.0,
                h.title,
                h.channel,
                h.duration
            );
        }
        let f = by_search.found.expect("found by search");
        println!(
            "chose {:?} {}% cover {:?}",
            f.info.title,
            f.score * 100.0,
            f.cover
        );
        assert!(f.cover.as_ref().is_some_and(|c| c.width == c.height));
    }
}
