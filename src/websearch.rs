//! Web video search, for files from sites yt-dlp cannot search itself.
//! Free, keyless search engines block programs, so this uses either the
//! Brave Search API (a free key) or a SearXNG server the user runs.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::fetch::Hit;
use crate::net;
use crate::sites;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    #[default]
    Off,
    Brave,
    Searxng,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSearch {
    pub engine: Engine,
    /// The user's own Brave key; empty uses the key built into the app, if any.
    pub brave_key: String,
    /// A SearXNG server with the JSON format turned on.
    pub searxng_url: String,
}

impl Default for WebSearch {
    fn default() -> Self {
        WebSearch {
            engine: if bundled_key().is_some() {
                Engine::Brave
            } else {
                Engine::Off
            },
            brave_key: String::new(),
            searxng_url: String::new(),
        }
    }
}

/// A Brave key given to release builds (`TAGFILL_BRAVE_KEY` at build time).
pub fn bundled_key() -> Option<&'static str> {
    option_env!("TAGFILL_BRAVE_KEY").filter(|k| !k.is_empty())
}

impl WebSearch {
    pub fn brave_key(&self) -> Option<&str> {
        let own = self.brave_key.trim();
        if own.is_empty() {
            bundled_key()
        } else {
            Some(own)
        }
    }

    /// True when searching would do something.
    pub fn ready(&self) -> bool {
        match self.engine {
            Engine::Off => false,
            Engine::Brave => self.brave_key().is_some(),
            Engine::Searxng => !self.searxng_url.trim().is_empty(),
        }
    }
}

/// Searches the web for videos. `site` narrows it to one domain.
pub fn search(ws: &WebSearch, query: &str, site: Option<&str>) -> Result<Vec<Hit>, String> {
    let q = match site {
        Some(d) => format!("{query} site:{d}"),
        None => query.to_string(),
    };
    let hits = match ws.engine {
        Engine::Off => return Ok(Vec::new()),
        // Video searches ignore `site:`, so a search on one site uses the
        // general web results, where it works.
        Engine::Brave => brave(
            ws.brave_key().ok_or("No Brave Search key")?,
            &q,
            site.is_some(),
        )?,
        Engine::Searxng => searxng(ws.searxng_url.trim(), &q, site.is_some())?,
    };
    let mut seen = Vec::new();
    Ok(hits
        .into_iter()
        .filter(|h| sites::is_video_link(&h.url))
        .filter(|h| {
            let new = !seen.contains(&h.url);
            seen.push(h.url.clone());
            new
        })
        .take(8)
        .collect())
}

/// Brave's free plan allows one request a second; lookups run three at a time.
fn wait_turn() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = *last {
        let gap = Duration::from_millis(1100);
        let since = t.elapsed();
        if since < gap {
            std::thread::sleep(gap - since);
        }
    }
    *last = Some(Instant::now());
}

fn brave(key: &str, q: &str, web: bool) -> Result<Vec<Hit>, String> {
    let url = format!(
        "https://api.search.brave.com/res/v1/{}/search?q={}&count=20&safesearch=off",
        if web { "web" } else { "videos" },
        net::encode(q)
    );
    wait_turn();
    let (status, body) = net::get_with(
        &url,
        &[
            ("Accept", "application/json"),
            ("X-Subscription-Token", key),
        ],
        4 << 20,
    )?;
    match status {
        200 => {}
        401 | 403 => return Err("Brave Search did not accept the key".into()),
        429 => return Err("Brave Search: out of searches for now".into()),
        s => return Err(format!("Brave Search answered {s}")),
    }
    let mut v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    if web {
        // Web results sit under "web"; same shape otherwise.
        v = v.get("web").cloned().unwrap_or_default();
    }
    Ok(results(&v, |r| {
        let video = r.get("video");
        let vs = |k: &str| video.and_then(|v| v.get(k)).and_then(|x| x.as_str());
        (
            vs("creator").or_else(|| vs("publisher")).map(String::from),
            video.and_then(|v| v.get("duration")).and_then(parse_length),
        )
    }))
}

fn searxng(base: &str, q: &str, web: bool) -> Result<Vec<Hit>, String> {
    let base = base.trim_end_matches('/');
    let base = if base.starts_with("http") {
        base.to_string()
    } else {
        format!("https://{base}")
    };
    let url = format!(
        "{base}/search?q={}&format=json&categories={}",
        net::encode(q),
        if web { "general" } else { "videos" }
    );
    let (status, body) = net::get_with(&url, &[("Accept", "application/json")], 4 << 20)?;
    match status {
        200 => {}
        403 => {
            return Err(
                "The SearXNG server refused: turn on the json format in its settings.yml".into(),
            );
        }
        429 => return Err("The SearXNG server is rate limiting Tagfill".into()),
        s => return Err(format!("The SearXNG server answered {s}")),
    }
    let v: Value = serde_json::from_slice(&body)
        .map_err(|_| "The SearXNG server did not answer with JSON".to_string())?;
    Ok(results(&v, |r| {
        let s = |k: &str| r.get(k).and_then(|x| x.as_str()).map(String::from);
        (
            s("author"),
            r.get("length")
                .or_else(|| r.get("duration"))
                .and_then(parse_length),
        )
    }))
}

fn results(v: &Value, extra: impl Fn(&Value) -> (Option<String>, Option<f64>)) -> Vec<Hit> {
    v.get("results")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let url = r.get("url")?.as_str()?.to_string();
            let title = r.get("title")?.as_str()?.to_string();
            let (channel, duration) = extra(r);
            let about = ["description", "content"]
                .iter()
                .find_map(|k| r.get(*k).and_then(|x| x.as_str()))
                .map(strip_tags)
                .filter(|a| !a.trim().is_empty());
            Some(Hit {
                id: url.clone(),
                site: sites::name_of(&url),
                url,
                title: strip_tags(&title),
                channel,
                duration,
                about,
            })
        })
        .collect()
}

/// "3:33", "01:02:03", "0:03:33.5" or a number of seconds.
fn parse_length(v: &Value) -> Option<f64> {
    if let Some(n) = v.as_f64() {
        return (n > 0.0).then_some(n);
    }
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    let mut total = 0.0;
    for part in s.split(':') {
        total = total * 60.0 + part.trim().parse::<f64>().ok()?;
    }
    (total > 0.0).then_some(total)
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in s.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lengths() {
        assert_eq!(parse_length(&json!("3:33")), Some(213.0));
        assert_eq!(parse_length(&json!("1:00:00")), Some(3600.0));
        assert_eq!(parse_length(&json!(12.5)), Some(12.5));
        assert_eq!(parse_length(&json!("")), None);
        assert_eq!(parse_length(&json!("soon")), None);
    }

    #[test]
    fn reads_brave_results() {
        let v = json!({"results": [
            {"url": "https://www.tiktok.com/@a/video/1", "title": "A <strong>clip</strong>",
             "video": {"duration": "00:27", "creator": "a"}},
            {"url": "https://example.com/page", "title": "Not a video"}
        ]});
        let hits = results(&v, |r| {
            let video = r.get("video");
            (
                video
                    .and_then(|v| v.get("creator"))
                    .and_then(|x| x.as_str())
                    .map(String::from),
                video.and_then(|v| v.get("duration")).and_then(parse_length),
            )
        });
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "A clip");
        assert_eq!(hits[0].duration, Some(27.0));
        assert_eq!(hits[0].site, Some("TikTok"));
        assert!(sites::is_video_link(&hits[0].url));
        assert!(!sites::is_video_link(&hits[1].url));
    }
}
