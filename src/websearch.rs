//! Web video search, for files from sites yt-dlp cannot search itself.
//! Most keyless search engines block programs. This uses Google's
//! Programmable Search (the JSON its embeddable search box reads, the way
//! SearXNG's "google cse" engine does), the Brave Search API (a free key) or
//! a SearXNG server the user runs.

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
    Google,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSearch {
    pub engine: Engine,
    /// The user's own Brave key; empty uses the key built into the app, if any.
    pub brave_key: String,
    /// A SearXNG server with the JSON format turned on.
    pub searxng_url: String,
    /// The user's own Programmable Search Engine id; empty uses Tagfill's.
    pub google_cx: String,
}

impl Default for WebSearch {
    fn default() -> Self {
        WebSearch {
            engine: if builtin_cx().is_some() {
                Engine::Google
            } else if bundled_key().is_some() {
                Engine::Brave
            } else {
                Engine::Off
            },
            brave_key: String::new(),
            searxng_url: String::new(),
            google_cx: String::new(),
        }
    }
}

/// A Brave key given to release builds (`TAGFILL_BRAVE_KEY` at build time).
pub fn bundled_key() -> Option<&'static str> {
    option_env!("TAGFILL_BRAVE_KEY").filter(|k| !k.is_empty())
}

/// Tagfill's own Programmable Search Engine id (`TAGFILL_CSE_CX` at build
/// time). It is public, like any search box's.
pub fn builtin_cx() -> Option<&'static str> {
    option_env!("TAGFILL_CSE_CX").filter(|k| !k.is_empty())
}

impl WebSearch {
    pub fn google_cx(&self) -> Option<&str> {
        let own = self.google_cx.trim();
        if own.is_empty() {
            builtin_cx()
        } else {
            Some(own)
        }
    }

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
            Engine::Google => self.google_cx().is_some(),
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
        Engine::Google => google(ws.google_cx().ok_or("No search engine id")?, &q)?,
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

/// The token Google's search box gets from `cse.js`, kept for an hour.
#[derive(Clone)]
struct CseToken {
    cx: String,
    tok: String,
    lib: String,
    exp: String,
    at: Instant,
}

static CSE_TOKEN: Mutex<Option<CseToken>> = Mutex::new(None);

/// Headers like a browser's, the way SearXNG sends them; without them Google
/// answers with its "unusual traffic" page.
const GOOGLE_HEADERS: &[(&str, &str)] = &[
    (
        "User-Agent",
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 15.7; rv:146.0) Gecko/20100101 Firefox/146.0",
    ),
    ("Accept", "*/*"),
    ("Cookie", "CONSENT=YES+"),
    ("Referer", "https://cse.google.com/"),
];

const GOOGLE_BLOCKED: &str = "Google is asking Tagfill to prove it isn't a robot. Try again later, or choose Brave Search or SearXNG under Finding videos";

fn cse_token(cx: &str) -> Result<CseToken, String> {
    {
        let cached = CSE_TOKEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = cached.as_ref()
            && t.cx == cx
            && t.at.elapsed() < Duration::from_secs(3600)
        {
            return Ok(t.clone());
        }
    }
    let url = format!("https://cse.google.com/cse/cse.js?cx={}", net::encode(cx));
    let (status, body) = net::get_with(&url, GOOGLE_HEADERS, 1 << 20)?;
    let text = String::from_utf8_lossy(&body);
    if status != 200 {
        return Err(if status == 429 || text.contains("/sorry/") {
            GOOGLE_BLOCKED.into()
        } else {
            format!("Google's search answered {status}: check the search engine id")
        });
    }
    let opts = parse_cse_js(&text).ok_or("Google's search changed: Tagfill needs an update")?;
    let s = |k: &str| {
        opts.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let token = CseToken {
        cx: cx.to_string(),
        tok: s("cse_token"),
        lib: s("cselibVersion"),
        exp: opts
            .get("exp")
            .and_then(|e| e.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default(),
        at: Instant::now(),
    };
    if token.tok.is_empty() {
        return Err("Google did not accept the search engine id".into());
    }
    *CSE_TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(token.clone());
    Ok(token)
}

/// The options object `cse.js` passes to its loader: `…({ … });`.
fn parse_cse_js(js: &str) -> Option<Value> {
    let start = js.rfind("({")? + 1;
    let end = js.rfind("});")? + 1;
    serde_json::from_str(js.get(start..end)?).ok()
}

fn google(cx: &str, q: &str) -> Result<Vec<Hit>, String> {
    let token = cse_token(cx)?;
    let mut url = format!(
        "https://cse.google.com/cse/element/v1?rsz=filtered_cse&num=20&hl=en&safe=off&callback=_&rurl=&searchtype=&cx={}&q={}&cse_tok={}&cselibv={}",
        net::encode(cx),
        net::encode(q),
        net::encode(&token.tok),
        net::encode(&token.lib),
    );
    if !token.exp.is_empty() {
        url.push_str(&format!("&exp={}", net::encode(&token.exp)));
    }
    let (status, body) = net::get_with(&url, GOOGLE_HEADERS, 4 << 20)?;
    let text = String::from_utf8_lossy(&body);
    if status != 200 || text.contains("/sorry/") {
        // A fresh token next time, in case this one went stale.
        *CSE_TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
        return Err(
            if status == 200 || status == 429 || text.contains("/sorry/") {
                GOOGLE_BLOCKED.into()
            } else {
                format!("Google's search answered {status}")
            },
        );
    }
    let v = parse_jsonp(&text).ok_or("Google's search changed: Tagfill needs an update")?;
    if let Some(e) = v.get("error") {
        *CSE_TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let msg = e.get("message").and_then(|m| m.as_str()).unwrap_or("error");
        return Err(format!("Google's search: {msg}"));
    }
    Ok(google_results(&v))
}

/// `/*O_o*/ _({ … });` to its JSON.
fn parse_jsonp(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')? + 1;
    serde_json::from_str(text.get(start..end)?).ok()
}

fn google_results(v: &Value) -> Vec<Hit> {
    v.get("results")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let s = |k: &str| r.get(k).and_then(|x| x.as_str());
            let url = s("unescapedUrl").or_else(|| s("url"))?.to_string();
            let title = strip_tags(s("titleNoFormatting").or_else(|| s("title"))?);
            let snippet = r.get("richSnippet");
            let rich = |obj: &str, k: &str| {
                snippet
                    .and_then(|x| x.get(obj))
                    .and_then(|o| o.get(k))
                    .and_then(|x| x.as_str())
            };
            let duration = rich("videoobject", "duration").and_then(iso_duration);
            let channel = rich("person", "name")
                .or_else(|| rich("videoobject", "author"))
                .map(String::from);
            let about = s("contentNoFormatting")
                .or_else(|| s("content"))
                .map(strip_tags)
                .filter(|a| !a.trim().is_empty());
            Some(Hit {
                id: url.clone(),
                site: sites::name_of(&url),
                url,
                title,
                channel,
                duration,
                about,
            })
        })
        .collect()
}

/// "PT3M33S", "PT1H2M" to seconds.
fn iso_duration(s: &str) -> Option<f64> {
    let rest = s.strip_prefix("PT")?;
    let mut total = 0.0;
    let mut num = String::new();
    for c in rest.chars() {
        match c {
            '0'..='9' | '.' => num.push(c),
            'H' | 'M' | 'S' => {
                let n: f64 = num.parse().ok()?;
                total += n * match c {
                    'H' => 3600.0,
                    'M' => 60.0,
                    _ => 1.0,
                };
                num.clear();
            }
            _ => return None,
        }
    }
    (total > 0.0).then_some(total)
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
    fn reads_google() {
        assert_eq!(iso_duration("PT3M33S"), Some(213.0));
        assert_eq!(iso_duration("PT1H"), Some(3600.0));
        assert_eq!(iso_duration("3:33"), None);
        let js = r#"(function(){ google.load({"cse_token":"abc","cselibVersion":"v1","exp":["a","b"]}); })();"#;
        let o = parse_cse_js(js).unwrap();
        assert_eq!(o["cse_token"], "abc");
        let page = r#"/*O_o*/
_({"cursor":{},"results":[{"unescapedUrl":"https://www.tiktok.com/@a/video/7301234567890123456","titleNoFormatting":"A clip","contentNoFormatting":"a caption","richSnippet":{"videoobject":{"duration":"PT27S"},"person":{"name":"a"}}}]});"#;
        let hits = google_results(&parse_jsonp(page).unwrap());
        assert_eq!(hits[0].site, Some("TikTok"));
        assert_eq!(hits[0].duration, Some(27.0));
        assert_eq!(hits[0].channel.as_deref(), Some("a"));
        assert_eq!(hits[0].about.as_deref(), Some("a caption"));
    }

    #[test]
    #[ignore = "network; needs TAGFILL_TEST_CX"]
    fn live_google() {
        let cx = std::env::var("TAGFILL_TEST_CX").expect("TAGFILL_TEST_CX");
        let hits = google(&cx, "patrox site:tiktok.com").unwrap();
        assert!(
            hits.iter().any(|h| h.url.contains("tiktok.com")),
            "{hits:?}"
        );
        // The token is reused.
        google(&cx, "funny cat site:tiktok.com").unwrap();
    }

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
