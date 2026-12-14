//! One file's lookup from start to finish: find the video, fetch its
//! details, cover and SponsorBlock segments.

use std::path::Path;

use serde_json::Value;

use crate::fetch::{self, Cover, Hit, Info, Segment};
use crate::identify::{self, Clue};
use crate::probe::{self, Current};
use crate::sites::{self, Site};
use crate::sitesearch;
use crate::websearch::{self, WebSearch};

#[derive(Clone, Debug)]
pub enum Want {
    /// Use the file's own clues.
    Auto,
    /// This exact link.
    Url(String),
    /// Search for these words.
    Search(String),
}

#[derive(Clone, Debug)]
pub struct Options {
    pub covers: bool,
    pub square_audio_covers: bool,
    pub sponsorblock: bool,
    pub web: WebSearch,
    /// True when yt-dlp borrows a browser's cookies.
    pub cookies: bool,
    /// The sites the folder's files came from (empty: any site).
    pub only: Vec<&'static Site>,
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
    opts: &Options,
) -> Outcome {
    let clue = match want {
        Want::Auto => identify::clue(path, current, &opts.only),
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
    let mut failures: Vec<String> = Vec::new();
    let resolved: Option<(Info, Value, String, f32)> = match clue {
        Clue::Url { url, via } => match fetch::info(ytdlp, &url) {
            Ok((info, raw)) => {
                let s = identify::exact_score(current.duration, info.duration);
                Some((info, raw, via.to_string(), s))
            }
            // An .info.json from the download still has everything, offline.
            Err(e) => match local_info(path).filter(|_| via == "info.json") {
                Some((info, raw)) => Some((info, raw, via.to_string(), 1.0)),
                None => {
                    out.error = Some(explain(&e, opts));
                    return out;
                }
            },
        },
        Clue::Guesses { guesses, query } => {
            let mut best: Option<(Info, Value, String, f32)> = None;
            for g in &guesses {
                match fetch::info(ytdlp, &g.url) {
                    Ok((info, raw)) => {
                        let s = identify::exact_score(current.duration, info.duration);
                        if best.as_ref().is_none_or(|b| s > b.3) {
                            best = Some((info, raw, format!("{} id in file name", g.site), s));
                        }
                        if s >= 0.9 {
                            break;
                        }
                    }
                    Err(e) => failures.push(format!("{}: {e}", g.site)),
                }
            }
            match best {
                Some(b) => Some(b),
                None => {
                    out.query = query.clone();
                    search_and_pick(ytdlp, path, current, &query, opts, &mut out, &mut failures)
                }
            }
        }
        Clue::Search(q) => {
            out.query = q.clone();
            search_and_pick(ytdlp, path, current, &q, opts, &mut out, &mut failures)
        }
    };
    let Some((info, raw, via, score)) = resolved else {
        if out.error.is_none() {
            out.error = Some(match failures.first() {
                Some(f) => explain(f, opts),
                None => "Nothing found".into(),
            });
        }
        return out;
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

/// Searches every place that can be searched for this file, best first.
fn search_all(
    ytdlp: &Path,
    path: &Path,
    current: &Current,
    q: &str,
    opts: &Options,
    failures: &mut Vec<String>,
) -> Vec<(Hit, f32)> {
    let hinted = identify::hinted_sites(path, &opts.only);
    let named = |n: &str| hinted.iter().any(|s| s.name == n);
    let audio = probe::AUDIO.contains(&probe::ext_of(path).as_str());
    let mut hits: Vec<Hit> = Vec::new();
    let mut add = |r: Result<Vec<Hit>, String>, failures: &mut Vec<String>| match r {
        Ok(h) => hits.extend(h),
        Err(e) => failures.push(e),
    };
    // A file whose name or folder names another site is not searched on YouTube.
    let elsewhere = hinted.iter().any(|s| s.name != "YouTube");
    if !elsewhere || named("YouTube") {
        add(fetch::search(ytdlp, q, 6), failures);
    }
    if audio || named("SoundCloud") {
        add(
            fetch::site_search(ytdlp, "scsearch", "SoundCloud", q, 4),
            failures,
        );
    }
    // Sites with their own open search are searched there, engine or not.
    for site in hinted.iter().filter(|s| sitesearch::can_search(s.name)) {
        add(sitesearch::search(site.name, q, 5), failures);
    }
    let searched_directly =
        |n: &str| matches!(n, "YouTube" | "SoundCloud") || sitesearch::can_search(n);
    if opts.web.ready() {
        let others: Vec<&str> = hinted
            .iter()
            .filter(|s| !searched_directly(s.name))
            .map(|s| s.domain)
            .collect();
        if opts.only.is_empty() || others.is_empty() {
            if opts.only.is_empty() {
                add(
                    websearch::search(&opts.web, q, others.first().copied()),
                    failures,
                );
            }
        } else {
            // One search per chosen site, so each gets its share of results.
            let mut done: Vec<&str> = Vec::new();
            for d in others.into_iter().take(4) {
                if !done.contains(&d) {
                    add(websearch::search(&opts.web, q, Some(d)), failures);
                    done.push(d);
                }
            }
        }
    } else {
        let names: Vec<&str> = hinted
            .iter()
            .map(|s| s.name)
            .filter(|n| !searched_directly(n))
            .collect();
        if !names.is_empty() {
            failures.push(format!(
            "{} can't be searched without a web search engine: set one up under Finding videos, or paste the link",
            names.join(" and ")
        ));
        }
    }
    let mut seen: Vec<String> = Vec::new();
    let mut scored: Vec<(Hit, f32)> = hits
        .into_iter()
        .filter(|h| opts.only.is_empty() || sites::link_on(&h.url, &opts.only))
        .filter(|h| {
            let new = !seen.contains(&h.url);
            seen.push(h.url.clone());
            new
        })
        .map(|h| {
            let s = match &h.about {
                // A web result: its caption may be in the snippet.
                Some(about) => identify::loose_score(
                    q,
                    &format!("{} {about}", h.title),
                    current.duration,
                    h.duration,
                ),
                None => identify::score(
                    q,
                    &h.title,
                    h.channel.as_deref(),
                    current.duration,
                    h.duration,
                ),
            };
            (h, s)
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(10);
    scored
}

/// Searches, then fetches the best hits until one works.
fn search_and_pick(
    ytdlp: &Path,
    path: &Path,
    current: &Current,
    q: &str,
    opts: &Options,
    out: &mut Outcome,
    failures: &mut Vec<String>,
) -> Option<(Info, Value, String, f32)> {
    if q.trim().is_empty() {
        out.error = Some(match failures.first() {
            Some(f) => explain(f, opts),
            None => "Nothing to search for: paste the video's link below".into(),
        });
        return None;
    }
    out.hits = search_all(ytdlp, path, current, q, opts, failures);
    if out.hits.is_empty() {
        out.error = Some(match failures.last() {
            Some(f) => explain(f, opts),
            None => "Nothing found".into(),
        });
        return None;
    }
    let good: Vec<Hit> = out
        .hits
        .iter()
        .filter(|(_, s)| *s >= MIN_SCORE)
        .take(3)
        .map(|(h, _)| h.clone())
        .collect();
    if good.is_empty() {
        out.error = Some("No close match; pick one below or search again".into());
        return None;
    }
    // Fetch the likeliest few and keep the one that matches best once the
    // real title, channel and length are known.
    let mut best: Option<(Info, Value, String, f32)> = None;
    for h in good {
        match fetch::info(ytdlp, &h.url) {
            Ok((info, raw)) => {
                let s = identify::score(
                    q,
                    info.title.as_deref().unwrap_or_default(),
                    info.uploader(),
                    current.duration,
                    info.duration,
                );
                let via = match h.site {
                    Some(site) if site != "YouTube" => format!("search ({site})"),
                    _ => "search".to_string(),
                };
                if best.as_ref().is_none_or(|b| s > b.3) {
                    best = Some((info, raw, via, s));
                }
                if s >= 0.9 {
                    break;
                }
            }
            Err(e) => failures.push(e),
        }
    }
    if best.is_some() {
        return best;
    }
    out.error = Some(explain(
        failures
            .last()
            .map(String::as_str)
            .unwrap_or("Nothing found"),
        opts,
    ));
    None
}

/// yt-dlp's error, with what to do about logins.
fn explain(err: &str, opts: &Options) -> String {
    if fetch::safari_refused(err) {
        format!("{}.", fetch::SAFARI_HELP)
    } else if fetch::needs_login(err) && !opts.cookies {
        format!(
            "{err}. This site wants you signed in: choose your browser under Cookies, then look it up again."
        )
    } else {
        err.to_string()
    }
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
            web: WebSearch::default(),
            cookies: false,
            only: Vec::new(),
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
            &opts,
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
        assert_eq!(f.via, "YouTube id in file name");
        assert!(f.score > 0.9);

        let by_search = look_up(
            &ytdlp,
            Path::new("/nowhere/rick_astley-never_gonna_give_you_up.m4a"),
            &current,
            &Want::Auto,
            &opts,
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

    /// Ids from other sites in file names: `cargo test -- --ignored live_other_sites --nocapture`.
    #[test]
    #[ignore]
    fn live_other_sites() {
        let ytdlp = crate::tools::find("yt-dlp").expect("yt-dlp");
        let opts = Options {
            covers: false,
            square_audio_covers: false,
            sponsorblock: false,
            web: WebSearch::default(),
            cookies: false,
            only: Vec::new(),
        };
        for (name, len, site) in [
            ("/dl/Tag a friend [6742501081818877190].mp4", 27.0, "TikTok"),
            ("/dl/ssstik.io_6742501081818877190.mp4", 27.0, "TikTok"),
            ("/dl/twitter_1577855540407197696.mp4", 30.0, "X"),
            ("/dl/The New Vimeo Player [76979871].mp4", 62.0, "Vimeo"),
            ("/dl/BV13x41117TL.mp4", 554.0, "Bilibili"),
            ("/dl/sm9.mp4", 320.0, "Niconico"),
            (
                "/dl/Kangaroo [3eac3b4561676c17df9132a9a1e62e3e].mp4",
                81.0,
                "Rutube",
            ),
            ("/dl/clip_01GYXVB5Y8PWAPWCWMSBCFB05X.mp4", 35.0, "Kick clip"),
            ("/dl/AcFun/35457073.mp4", 174.0, "AcFun"),
            ("/dl/clip [4910815147462302].mp4", 918.0, "Weibo"),
            ("/dl/globo/3607726.mp4", 103.0, "Globoplay"),
        ] {
            let current = Current {
                duration: Some(len),
                ..Default::default()
            };
            let o = look_up(&ytdlp, Path::new(name), &current, &Want::Auto, &opts);
            let f = o.found.unwrap_or_else(|| panic!("{name}: {:?}", o.error));
            println!(
                "{name}: {:?} by {:?}, {:.0}% via {}",
                f.info.title,
                f.info.uploader(),
                f.score * 100.0,
                f.via
            );
            assert!(f.via.starts_with(site), "{name} went via {}", f.via);
            assert!(f.score > 0.9);
        }
    }

    /// A no-id file found by web search on one site, through SearXNG:
    /// `TAGFILL_SEARXNG=https://… cargo test -- --ignored live_searxng --nocapture`.
    #[test]
    #[ignore]
    fn live_searxng() {
        let Ok(url) = std::env::var("TAGFILL_SEARXNG") else {
            eprintln!("TAGFILL_SEARXNG not set; skipped");
            return;
        };
        let ytdlp = crate::tools::find("yt-dlp").expect("yt-dlp");
        let opts = Options {
            covers: false,
            square_audio_covers: false,
            sponsorblock: false,
            web: WebSearch {
                engine: crate::websearch::Engine::Searxng,
                brave_key: String::new(),
                searxng_url: url,
            },
            cookies: false,
            only: vec![sites::by_name("TikTok").unwrap()],
        };
        let current = Current {
            duration: Some(27.0),
            ..Default::default()
        };
        let o = look_up(
            &ytdlp,
            Path::new("/dl/Tag 1 Friend reverse this Video and look what happens.mp4"),
            &current,
            &Want::Auto,
            &opts,
        );
        for (h, s) in &o.hits {
            println!("  {:>3.0}% {:?} {}", s * 100.0, h.site, h.url);
        }
        let f = o.found.unwrap_or_else(|| panic!("{:?}", o.error));
        println!(
            "found {:?} {:.0}% via {}",
            f.info.title,
            f.score * 100.0,
            f.via
        );
        // Search engines' results vary from run to run; what must hold is
        // that only TikTok was searched, and a wrong video is not "sure".
        assert!(f.via.contains("TikTok"), "{}", f.via);
        assert!(f.info.id == "6742501081818877190" || f.score < 0.8);
    }
}
