//! Searches that go straight to a site's own public search, no key and no web
//! search engine needed. Only sites with an open, keyless search API are here.

use serde_json::Value;

use crate::fetch::Hit;
use crate::net;

/// Sites this module can search.
pub const SITES: &[&str] = &["Dailymotion", "Niconico"];

pub fn can_search(site: &str) -> bool {
    SITES.contains(&site)
}

/// Searches `site` for `q`, best matches first.
pub fn search(site: &str, q: &str, n: usize) -> Result<Vec<Hit>, String> {
    match site {
        "Dailymotion" => dailymotion(q, n),
        "Niconico" => niconico(q, n),
        _ => Ok(Vec::new()),
    }
}

fn json(url: &str, site: &str) -> Result<Value, String> {
    let (status, body) = net::get_with(url, &[("Accept", "application/json")], 4 << 20)
        .map_err(|e| format!("{site} search: {e}"))?;
    if status != 200 {
        return Err(format!("{site} search answered {status}"));
    }
    serde_json::from_slice(&body).map_err(|_| format!("{site} search did not answer with JSON"))
}

fn dailymotion(q: &str, n: usize) -> Result<Vec<Hit>, String> {
    let url = format!(
        "https://api.dailymotion.com/videos?search={}&fields=id,title,url,duration,owner.screenname,description&limit={n}",
        net::encode(q)
    );
    let v = json(&url, "Dailymotion")?;
    Ok(parse_dailymotion(&v))
}

fn parse_dailymotion(v: &Value) -> Vec<Hit> {
    let list = v.get("list").and_then(|l| l.as_array());
    list.into_iter()
        .flatten()
        .filter_map(|r| {
            let s = |k: &str| r.get(k).and_then(|x| x.as_str()).map(String::from);
            let id = s("id")?;
            Some(Hit {
                url: s("url").unwrap_or_else(|| format!("https://www.dailymotion.com/video/{id}")),
                id,
                title: s("title")?.trim().to_string(),
                channel: s("owner.screenname"),
                duration: r.get("duration").and_then(|d| d.as_f64()),
                site: Some("Dailymotion"),
                about: None,
            })
        })
        .collect()
}

fn niconico(q: &str, n: usize) -> Result<Vec<Hit>, String> {
    let url = format!(
        "https://snapshot.search.nicovideo.jp/api/v2/snapshot/video/contents/search?q={}&targets=title,description,tags&fields=contentId,title,lengthSeconds&_sort=-viewCounter&_limit={n}&_context=tagfill",
        net::encode(q)
    );
    let v = json(&url, "Niconico")?;
    Ok(parse_niconico(&v))
}

fn parse_niconico(v: &Value) -> Vec<Hit> {
    let list = v.get("data").and_then(|l| l.as_array());
    list.into_iter()
        .flatten()
        .filter_map(|r| {
            let id = r.get("contentId")?.as_str()?.to_string();
            Some(Hit {
                url: format!("https://www.nicovideo.jp/watch/{id}"),
                title: r.get("title")?.as_str()?.to_string(),
                id,
                channel: None,
                duration: r.get("lengthSeconds").and_then(|d| d.as_f64()),
                site: Some("Niconico"),
                about: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let d: Value = serde_json::from_str(
            r#"{"list":[{"id":"x8qdsa6","title":" Lofi ","url":"https://www.dailymotion.com/video/x8qdsa6","duration":137,"owner.screenname":"LOFI HIP"}]}"#,
        )
        .unwrap();
        let h = parse_dailymotion(&d);
        assert_eq!(h[0].id, "x8qdsa6");
        assert_eq!(h[0].title, "Lofi");
        assert_eq!(h[0].channel.as_deref(), Some("LOFI HIP"));
        assert_eq!(h[0].duration, Some(137.0));

        let n: Value = serde_json::from_str(
            r#"{"data":[{"contentId":"sm15630734","lengthSeconds":244,"title":"千本桜"}]}"#,
        )
        .unwrap();
        let h = parse_niconico(&n);
        assert_eq!(h[0].url, "https://www.nicovideo.jp/watch/sm15630734");
        assert_eq!(h[0].duration, Some(244.0));
    }

    #[test]
    #[ignore = "network"]
    fn live() {
        assert!(!search("Dailymotion", "lofi hip hop", 3).unwrap().is_empty());
        assert!(!search("Niconico", "初音ミク 千本桜", 3).unwrap().is_empty());
    }
}
