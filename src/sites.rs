//! Video sites Tagfill knows: what their ids look like in file names, the
//! link yt-dlp needs for an id, and the words that hint a file came from one.

/// How safe it is to try an id shape without other evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shape {
    /// So distinctive it can be tried even when it is not in brackets
    /// (`BV1xx…`, `sm123`, a TikTok or X snowflake with a sensible date).
    Distinct,
    /// Tried when it is in yt-dlp's `[id]` brackets.
    Bracketed,
    /// Too plain to guess: tried only when the name or folder names the site.
    HintOnly,
}

pub struct Site {
    pub name: &'static str,
    /// Words in a file or folder name that say the file came from here.
    pub hints: &'static [&'static str],
    /// The domain to restrict a web search to.
    pub domain: &'static str,
    pub shape: Shape,
    pub is_id: fn(&str) -> bool,
    pub url: fn(&str) -> String,
}

fn charset(s: &str, extra: &[u8]) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

fn digits(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

fn lower_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(4_000_000_000)
}

/// TikTok and Douyin ids carry their upload time in the top 32 bits.
fn tiktok_time(s: &str) -> bool {
    digits(s, 18, 19)
        && s.parse::<u64>()
            .is_ok_and(|n| (1_451_606_400..=now_secs() + 86_400).contains(&(n >> 32)))
}

/// X (Twitter) snowflakes: milliseconds since 2010-11-04 in the top bits.
fn x_time(s: &str) -> bool {
    digits(s, 17, 20)
        && s.parse::<u64>().is_ok_and(|n| {
            let secs = ((n >> 22) + 1_288_834_974_657) / 1000;
            (1_288_834_974..=now_secs() + 86_400).contains(&secs)
        })
}

pub fn is_yt_id(s: &str) -> bool {
    s.len() == 11
        && charset(s, b"-_")
        // Plain words of 11 letters are not ids; real ids nearly always mix.
        && s.bytes().any(|b| b.is_ascii_digit() || b == b'-' || b == b'_' || b.is_ascii_uppercase())
        && s.bytes().any(|b| b.is_ascii_lowercase())
}

fn lower_alnum(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

/// Shapes that mix letters and digits, so plain words are not taken as ids.
fn mixed(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_digit()) && s.bytes().any(|b| b.is_ascii_alphabetic())
}

pub static SITES: &[Site] = &[
    Site {
        name: "YouTube",
        hints: &["youtube", "yt"],
        domain: "youtube.com",
        shape: Shape::Bracketed,
        is_id: is_yt_id,
        url: |id| format!("https://www.youtube.com/watch?v={id}"),
    },
    Site {
        name: "TikTok",
        hints: &[
            "tiktok",
            "tik tok",
            "snaptik",
            "ssstik",
            "musicaldown",
            "tikmate",
        ],
        domain: "tiktok.com",
        shape: Shape::Distinct,
        is_id: tiktok_time,
        url: |id| format!("https://www.tiktok.com/@/video/{id}"),
    },
    Site {
        name: "X",
        hints: &["twitter", "tweet", "x.com"],
        domain: "x.com",
        shape: Shape::Distinct,
        is_id: x_time,
        url: |id| format!("https://x.com/i/status/{id}"),
    },
    Site {
        name: "Douyin",
        hints: &["douyin", "抖音"],
        domain: "douyin.com",
        shape: Shape::Distinct,
        is_id: tiktok_time,
        url: |id| format!("https://www.douyin.com/video/{id}"),
    },
    Site {
        name: "Instagram",
        hints: &["instagram", "insta", "reel", "snapinsta", "igram"],
        domain: "instagram.com",
        shape: Shape::Bracketed,
        is_id: |s| (10..=14).contains(&s.len()) && charset(s, b"-_") && mixed(s),
        url: |id| format!("https://www.instagram.com/p/{id}/"),
    },
    Site {
        name: "Bilibili",
        hints: &["bilibili", "哔哩哔哩"],
        domain: "bilibili.com",
        shape: Shape::Distinct,
        is_id: |s| {
            let s = s.split("_p").next().unwrap_or(s);
            (s.len() == 12 && s.starts_with("BV") && charset(s, b""))
                || (s.len() > 3
                    && s.starts_with("av")
                    && s[2..].bytes().all(|b| b.is_ascii_digit()))
        },
        url: |id| {
            let id = id.split("_p").next().unwrap_or(id);
            format!("https://www.bilibili.com/video/{id}")
        },
    },
    Site {
        name: "Niconico",
        hints: &["niconico", "nicovideo", "ニコニコ"],
        domain: "nicovideo.jp",
        shape: Shape::Distinct,
        is_id: |s| {
            ["sm", "nm", "so"]
                .iter()
                .any(|p| s.starts_with(p) && digits(&s[2..], 1, 12))
        },
        url: |id| format!("https://www.nicovideo.jp/watch/{id}"),
    },
    Site {
        name: "Vimeo",
        hints: &["vimeo"],
        domain: "vimeo.com",
        shape: Shape::Bracketed,
        is_id: |s| digits(s, 6, 10),
        url: |id| format!("https://player.vimeo.com/video/{id}"),
    },
    Site {
        name: "SoundCloud",
        hints: &["soundcloud"],
        domain: "soundcloud.com",
        shape: Shape::Bracketed,
        is_id: |s| digits(s, 6, 11),
        url: |id| format!("https://api.soundcloud.com/tracks/{id}"),
    },
    Site {
        name: "Dailymotion",
        hints: &["dailymotion"],
        domain: "dailymotion.com",
        shape: Shape::Bracketed,
        is_id: |s| s.starts_with('x') && lower_alnum(s, 5, 9) && mixed(&s[1..]),
        url: |id| format!("https://www.dailymotion.com/video/{id}"),
    },
    Site {
        name: "Twitch",
        hints: &["twitch", "vod"],
        domain: "twitch.tv",
        shape: Shape::Distinct,
        is_id: |s| s.starts_with('v') && digits(&s[1..], 6, 12),
        url: |id| format!("https://www.twitch.tv/videos/{}", &id[1..]),
    },
    Site {
        name: "Twitch clip",
        hints: &["twitch"],
        domain: "clips.twitch.tv",
        shape: Shape::HintOnly,
        is_id: |s| s.len() >= 12 && charset(s, b"-_") && s.bytes().any(|b| b.is_ascii_uppercase()),
        url: |id| format!("https://clips.twitch.tv/{id}"),
    },
    Site {
        name: "Facebook",
        hints: &["facebook", "fb"],
        domain: "facebook.com",
        shape: Shape::Bracketed,
        is_id: |s| digits(s, 15, 17),
        url: |id| format!("https://www.facebook.com/watch/?v={id}"),
    },
    Site {
        name: "Rumble",
        hints: &["rumble"],
        domain: "rumble.com",
        shape: Shape::Bracketed,
        is_id: |s| s.starts_with('v') && lower_alnum(s, 5, 8) && mixed(&s[1..]),
        url: |id| format!("https://rumble.com/embed/{id}/"),
    },
    Site {
        name: "VK",
        hints: &["vk", "vkontakte", "vkvideo"],
        domain: "vk.com",
        shape: Shape::Distinct,
        is_id: |s| {
            let s = s.strip_prefix('-').unwrap_or(s);
            s.split_once('_')
                .is_some_and(|(a, b)| digits(a, 3, 12) && digits(b, 3, 12))
        },
        url: |id| format!("https://vk.com/video{id}"),
    },
    Site {
        name: "Loom",
        hints: &["loom"],
        domain: "loom.com",
        shape: Shape::Bracketed,
        is_id: |s| {
            s.len() == 32
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        },
        url: |id| format!("https://www.loom.com/share/{id}"),
    },
    Site {
        name: "Reddit",
        hints: &["reddit", "redd.it", "v.redd"],
        domain: "reddit.com",
        shape: Shape::HintOnly,
        is_id: |s| lower_alnum(s, 5, 8),
        url: |id| format!("https://www.reddit.com/comments/{id}"),
    },
    Site {
        name: "Streamable",
        hints: &["streamable"],
        domain: "streamable.com",
        shape: Shape::HintOnly,
        is_id: |s| lower_alnum(s, 4, 7),
        url: |id| format!("https://streamable.com/{id}"),
    },
    Site {
        name: "Imgur",
        hints: &["imgur"],
        domain: "imgur.com",
        shape: Shape::HintOnly,
        is_id: |s| (5..=8).contains(&s.len()) && charset(s, b""),
        url: |id| format!("https://imgur.com/{id}"),
    },
    Site {
        name: "BitChute",
        hints: &["bitchute"],
        domain: "bitchute.com",
        shape: Shape::HintOnly,
        is_id: |s| (8..=14).contains(&s.len()) && charset(s, b"-_"),
        url: |id| format!("https://www.bitchute.com/video/{id}/"),
    },
    Site {
        name: "9GAG",
        hints: &["9gag"],
        domain: "9gag.com",
        shape: Shape::HintOnly,
        is_id: |s| s.len() == 7 && charset(s, b""),
        url: |id| format!("https://9gag.com/gag/{id}"),
    },
    Site {
        name: "Pinterest",
        hints: &["pinterest", "pin"],
        domain: "pinterest.com",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 12, 20),
        url: |id| format!("https://www.pinterest.com/pin/{id}/"),
    },
    Site {
        name: "Internet Archive",
        hints: &["archive.org", "internet archive"],
        domain: "archive.org",
        shape: Shape::HintOnly,
        is_id: |s| s.len() >= 4 && charset(s, b"-_."),
        url: |id| format!("https://archive.org/details/{id}"),
    },
    Site {
        name: "Odysee",
        hints: &["odysee", "lbry"],
        domain: "odysee.com",
        shape: Shape::HintOnly,
        is_id: |s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()),
        url: |id| format!("https://odysee.com/$/embed/_/{id}"),
    },
    Site {
        name: "Kick",
        hints: &["kick"],
        domain: "kick.com",
        shape: Shape::HintOnly,
        is_id: |s| s.len() == 36 && s.matches('-').count() == 4,
        url: |id| format!("https://kick.com/video/{id}"),
    },
    Site {
        name: "Bandcamp",
        hints: &["bandcamp"],
        domain: "bandcamp.com",
        shape: Shape::HintOnly,
        is_id: |_| false,
        url: |_| String::new(),
    },
    Site {
        name: "Mixcloud",
        hints: &["mixcloud"],
        domain: "mixcloud.com",
        shape: Shape::HintOnly,
        is_id: |_| false,
        url: |_| String::new(),
    },
    Site {
        name: "Threads",
        hints: &["threads"],
        domain: "threads.net",
        shape: Shape::HintOnly,
        is_id: |_| false,
        url: |_| String::new(),
    },
    Site {
        name: "Rutube",
        hints: &["rutube"],
        domain: "rutube.ru",
        shape: Shape::Bracketed,
        is_id: |s| lower_hex(s, 32),
        url: |id| format!("https://rutube.ru/video/{id}/"),
    },
    Site {
        name: "Dzen",
        hints: &["dzen", "дзен"],
        domain: "dzen.ru",
        shape: Shape::Bracketed,
        is_id: |s| lower_hex(s, 24),
        url: |id| format!("https://dzen.ru/video/watch/{id}"),
    },
    Site {
        name: "Xiaohongshu",
        hints: &["xiaohongshu", "rednote", "小红书", "xhs"],
        domain: "xiaohongshu.com",
        shape: Shape::Bracketed,
        is_id: |s| lower_hex(s, 24),
        url: |id| format!("https://www.xiaohongshu.com/explore/{id}"),
    },
    Site {
        name: "FC2",
        hints: &["fc2"],
        domain: "fc2.com",
        shape: Shape::Distinct,
        // A date, then eight letters and digits: 20121103kUan1KHs.
        is_id: |s| {
            s.len() == 16
                && (s.starts_with("19") || s.starts_with("20"))
                && digits(&s[..8], 8, 8)
                && charset(&s[8..], b"")
                && s[8..].bytes().any(|b| b.is_ascii_alphabetic())
        },
        url: |id| format!("https://video.fc2.com/content/{id}"),
    },
    Site {
        name: "Youku",
        hints: &["youku", "优酷", "tudou"],
        domain: "youku.com",
        shape: Shape::Bracketed,
        // Base64 of a number: XNjA1NzA2Njgw.
        is_id: |s| {
            (12..=16).contains(&s.len())
                && s.starts_with('X')
                && matches!(s.as_bytes()[1], b'M' | b'N' | b'O' | b'T' | b'z')
                && charset(s, b"=")
        },
        url: |id| format!("https://v.youku.com/v_show/id_{id}.html"),
    },
    Site {
        name: "Tencent Video",
        hints: &["tencent", "qq", "腾讯"],
        domain: "v.qq.com",
        shape: Shape::Bracketed,
        is_id: |s| {
            s.len() == 11
                && s.as_bytes()[0].is_ascii_lowercase()
                && lower_alnum(s, 11, 11)
                && mixed(s)
        },
        url: |id| format!("https://v.qq.com/x/page/{id}.html"),
    },
    Site {
        name: "Weibo",
        hints: &["weibo", "微博"],
        domain: "weibo.com",
        shape: Shape::Bracketed,
        is_id: |s| digits(s, 16, 16),
        url: |id| format!("https://m.weibo.cn/status/{id}"),
    },
    Site {
        name: "Kick clip",
        hints: &["kick"],
        domain: "kick.com",
        shape: Shape::Distinct,
        is_id: |s| s.len() == 31 && s.starts_with("clip_") && charset(&s[5..], b""),
        url: |id| format!("https://kick.com/_/clips/{id}"),
    },
    Site {
        name: "AcFun",
        hints: &["acfun"],
        domain: "acfun.cn",
        shape: Shape::HintOnly,
        is_id: |s| digits(s.strip_prefix("ac").unwrap_or(s), 5, 10),
        url: |id| {
            format!(
                "https://www.acfun.cn/v/ac{}",
                id.strip_prefix("ac").unwrap_or(id)
            )
        },
    },
    Site {
        name: "Aparat",
        hints: &["aparat"],
        domain: "aparat.com",
        shape: Shape::HintOnly,
        is_id: |s| (5..=7).contains(&s.len()) && charset(s, b""),
        url: |id| format!("https://www.aparat.com/v/{id}"),
    },
    Site {
        name: "OK.ru",
        hints: &["ok.ru", "odnoklassniki", "одноклассники"],
        domain: "ok.ru",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 9, 16),
        url: |id| format!("https://ok.ru/video/{id}"),
    },
    Site {
        name: "LinkedIn",
        hints: &["linkedin"],
        domain: "linkedin.com",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 18, 20),
        url: |id| format!("https://www.linkedin.com/feed/update/urn:li:activity:{id}/"),
    },
    Site {
        name: "Naver TV",
        hints: &["naver", "네이버"],
        domain: "naver.com",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 4, 10),
        url: |id| format!("https://tv.naver.com/v/{id}"),
    },
    Site {
        name: "Globoplay",
        hints: &["globoplay", "globo"],
        domain: "globo.com",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 6, 9),
        url: |id| format!("https://globoplay.globo.com/v/{id}/"),
    },
    Site {
        name: "Newgrounds",
        hints: &["newgrounds"],
        domain: "newgrounds.com",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 3, 8),
        url: |id| format!("https://www.newgrounds.com/portal/view/{id}"),
    },
    Site {
        name: "Pornhub",
        hints: &["pornhub"],
        domain: "pornhub.com",
        shape: Shape::Bracketed,
        is_id: |s| {
            s.starts_with("ph")
                && (12..=16).contains(&s.len())
                && s[2..]
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        },
        url: |id| format!("https://www.pornhub.com/view_video.php?viewkey={id}"),
    },
    Site {
        name: "XVideos",
        hints: &["xvideos"],
        domain: "xvideos.com",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 5, 10) || lower_alnum(s, 8, 12),
        url: |id| {
            if id.bytes().all(|b| b.is_ascii_digit()) {
                format!("https://www.xvideos.com/video{id}/")
            } else {
                format!("https://www.xvideos.com/video.{id}/")
            }
        },
    },
    Site {
        name: "XNXX",
        hints: &["xnxx"],
        domain: "xnxx.com",
        shape: Shape::HintOnly,
        is_id: |s| lower_alnum(s, 5, 9),
        url: |id| format!("https://www.xnxx.com/video-{id}/"),
    },
    Site {
        name: "xHamster",
        hints: &["xhamster"],
        domain: "xhamster.com",
        shape: Shape::HintOnly,
        is_id: |s| (5..=12).contains(&s.len()) && charset(s, b""),
        url: |id| format!("https://xhamster.com/videos/x-{id}"),
    },
    Site {
        name: "RedTube",
        hints: &["redtube"],
        domain: "redtube.com",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 5, 10),
        url: |id| format!("https://www.redtube.com/{id}"),
    },
    Site {
        name: "YouPorn",
        hints: &["youporn"],
        domain: "youporn.com",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 5, 10),
        url: |id| format!("https://www.youporn.com/watch/{id}/"),
    },
    Site {
        name: "Eporner",
        hints: &["eporner"],
        domain: "eporner.com",
        shape: Shape::HintOnly,
        is_id: |s| s.len() == 11 && charset(s, b""),
        url: |id| format!("https://www.eporner.com/video-{id}/"),
    },
    Site {
        name: "ManyVids",
        hints: &["manyvids"],
        domain: "manyvids.com",
        shape: Shape::HintOnly,
        is_id: |s| digits(s, 4, 10),
        url: |id| format!("https://www.manyvids.com/Video/{id}/"),
    },
    Site {
        name: "Snapchat",
        hints: &["snapchat", "spotlight"],
        domain: "snapchat.com",
        shape: Shape::HintOnly,
        is_id: |_| false,
        url: |_| String::new(),
    },
];

impl std::fmt::Debug for Site {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

pub fn by_name(name: &str) -> Option<&'static Site> {
    SITES.iter().find(|s| s.name == name)
}

/// Site names in alphabetical order, for pickers.
pub fn names() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = SITES.iter().map(|s| s.name).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// True when a link is on one of these sites.
pub fn link_on(url: &str, on: &[&'static Site]) -> bool {
    let lower = url.to_lowercase();
    on.iter().any(|s| {
        lower.contains(s.domain)
            || (s.name == "YouTube" && lower.contains("youtu.be"))
            || (s.name == "X" && lower.contains("twitter.com"))
    })
}

/// Sites named in a file's name or the folders it sits in.
pub fn hinted(text: &str) -> Vec<&'static Site> {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '.')
        .filter(|w| !w.is_empty())
        .collect();
    SITES
        .iter()
        .filter(|s| {
            s.hints.iter().any(|h| {
                // Short hints ("yt", "fb", "vk", "pin") must be whole words;
                // longer ones may sit inside words like "snaptik_123".
                if h.len() <= 3 || *h == "kick" || *h == "clip" || *h == "reel" {
                    words.contains(h)
                } else {
                    lower.contains(h)
                }
            })
        })
        .collect()
}

/// Video and audio sites yt-dlp can read; web search results on other
/// domains are ignored. Well over a hundred, from the big platforms to
/// news, broadcasters and podcast hosts.
pub static VIDEO_DOMAINS: &[&str] = &[
    // Big platforms
    "youtube.com",
    "youtu.be",
    "tiktok.com",
    "douyin.com",
    "x.com",
    "twitter.com",
    "instagram.com",
    "facebook.com",
    "fb.watch",
    "vimeo.com",
    "dailymotion.com",
    "dai.ly",
    "twitch.tv",
    "reddit.com",
    "redd.it",
    "bilibili.com",
    "b23.tv",
    "nicovideo.jp",
    "nico.ms",
    "rumble.com",
    "streamable.com",
    "vk.com",
    "vkvideo.ru",
    "ok.ru",
    "rutube.ru",
    "dzen.ru",
    "bitchute.com",
    "odysee.com",
    "kick.com",
    "loom.com",
    "imgur.com",
    "9gag.com",
    "pinterest.com",
    "pin.it",
    "tumblr.com",
    "archive.org",
    "threads.net",
    "snapchat.com",
    "linkedin.com",
    "bsky.app",
    "truthsocial.com",
    "gettr.com",
    "minds.com",
    "rokfin.com",
    "locals.com",
    "substack.com",
    "patreon.com",
    "floatplane.com",
    "nebula.tv",
    // Music and audio
    "soundcloud.com",
    "bandcamp.com",
    "mixcloud.com",
    "audiomack.com",
    "audius.co",
    "music.youtube.com",
    "podcasts.apple.com",
    "iheart.com",
    "podbean.com",
    "spreaker.com",
    "castbox.fm",
    "anchor.fm",
    "acast.com",
    "simplecast.com",
    "libsyn.com",
    "buzzsprout.com",
    "npr.org",
    "jamendo.com",
    "hearthis.at",
    "freesound.org",
    // Clips and gaming
    "medal.tv",
    "gamejolt.com",
    "newgrounds.com",
    "streamja.com",
    "streamff.com",
    "sendvid.com",
    "vidlii.com",
    "veoh.com",
    "metacafe.com",
    "coub.com",
    "triller.co",
    "likee.video",
    "bigo.tv",
    "afreecatv.com",
    "sooplive.co.kr",
    "huya.com",
    "douyu.com",
    "trovo.live",
    "dlive.tv",
    "kakao.com",
    "tv.naver.com",
    "naver.com",
    // Asia
    "youku.com",
    "iqiyi.com",
    "v.qq.com",
    "mgtv.com",
    "acfun.cn",
    "ixigua.com",
    "kuaishou.com",
    "weibo.com",
    "xiaohongshu.com",
    "abema.tv",
    "tver.jp",
    "nhk.or.jp",
    "viki.com",
    "hotstar.com",
    "zee5.com",
    "mxplayer.in",
    // News and broadcasters
    "bbc.co.uk",
    "bbc.com",
    "cnn.com",
    "nbcnews.com",
    "nbc.com",
    "cbsnews.com",
    "cbs.com",
    "abcnews.go.com",
    "foxnews.com",
    "nytimes.com",
    "washingtonpost.com",
    "theguardian.com",
    "reuters.com",
    "bloomberg.com",
    "aljazeera.com",
    "dw.com",
    "france24.com",
    "euronews.com",
    "arte.tv",
    "zdf.de",
    "ardmediathek.de",
    "rai.it",
    "raiplay.it",
    "rtve.es",
    "svtplay.se",
    "nrk.no",
    "dr.dk",
    "yle.fi",
    "cbc.ca",
    "abc.net.au",
    "iview.abc.net.au",
    "sbs.com.au",
    "9now.com.au",
    "7plus.com.au",
    "tvnz.co.nz",
    "threenow.co.nz",
    "rnz.co.nz",
    "nzherald.co.nz",
    "stuff.co.nz",
    "itv.com",
    "channel4.com",
    "pbs.org",
    "c-span.org",
    "vice.com",
    "ted.com",
    "cnbc.com",
    "msnbc.com",
    "skynews.com",
    "news.sky.com",
    "independent.co.uk",
    "telegraph.co.uk",
    // Sport
    "espn.com",
    "nfl.com",
    "nba.com",
    "mlb.com",
    "nhl.com",
    "wwe.com",
    "olympics.com",
    "fifa.com",
    "redbull.com",
    "redbull.tv",
    // Streaming and hosting
    "pluto.tv",
    "tubitv.com",
    "crunchyroll.com",
    "vevo.com",
    "vidyard.com",
    "wistia.com",
    "wistia.net",
    "brightcove.com",
    "jwplayer.com",
    "kaltura.com",
    "flickr.com",
    "gopro.com",
    "peertube.tv",
    "framatube.org",
    "tilvids.com",
    // From Wikipedia's lists of video platforms and most-visited sites
    "56.com",
    "aparat.com",
    "fc2.com",
    "younow.com",
    "wetv.vip",
    "commons.wikimedia.org",
    "vhx.tv",
    "globo.com",
    "mail.ru",
    "vk.ru",
    "t.me",
    "yahoo.co.jp",
    "yandex.ru",
    "yandex.com",
    "myspace.com",
    "pornhub.com",
    "redtube.com",
    "youporn.com",
    "xvideos.com",
    "xnxx.com",
    "xhamster.com",
    "eporner.com",
    "manyvids.com",
    "bongacams.com",
    "cam4.com",
    "camsoda.com",
    "chaturbate.com",
    "stripchat.com",
];

/// True when a link is on a site in [`VIDEO_DOMAINS`].
pub fn is_video_link(url: &str) -> bool {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    VIDEO_DOMAINS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// The site a link is on, by name, for showing next to search results.
pub fn name_of(url: &str) -> Option<&'static str> {
    let lower = url.to_lowercase();
    SITES
        .iter()
        .find(|s| lower.contains(s.domain))
        .map(|s| s.name)
        .or_else(|| lower.contains("youtu.be").then_some("YouTube"))
        .or_else(|| lower.contains("twitter.com").then_some("X"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(name: &str) -> &'static Site {
        SITES.iter().find(|s| s.name == name).unwrap()
    }

    #[test]
    fn snowflakes_tell_tiktok_from_x() {
        let tiktok = "7301234567890123456";
        let x = "1577855540407197696";
        assert!((site("TikTok").is_id)(tiktok));
        assert!(!(site("X").is_id)(tiktok));
        assert!((site("X").is_id)(x));
        assert!(!(site("TikTok").is_id)(x));
    }

    #[test]
    fn shapes() {
        assert!((site("Bilibili").is_id)("BV13x41117TL"));
        assert!((site("Bilibili").is_id)("BV13x41117TL_p2"));
        assert!((site("Niconico").is_id)("sm9"));
        assert!((site("Twitch").is_id)("v6528877"));
        assert!((site("Dailymotion").is_id)("x5kesuj"));
        assert!(!(site("Dailymotion").is_id)("xxxxxxx"));
        assert!((site("VK").is_id)("-12345_456789"));
        assert!(!(site("Niconico").is_id)("something"));
        assert!((site("Rutube").is_id)("3eac3b4561676c17df9132a9a1e62e3e"));
        assert!((site("Dzen").is_id)("6295ac3a6c7a4c5e5f0b4c0d"));
        assert!((site("FC2").is_id)("20121103kUan1KHs"));
        assert!(!(site("FC2").is_id)("2012110312345678"));
        assert!((site("Youku").is_id)("XNjA1NzA2Njgw"));
        assert!((site("Tencent Video").is_id)("q326831cny0"));
        assert!((site("Weibo").is_id)("4910815147462302"));
        assert!((site("Kick clip").is_id)("clip_01GYXVB5Y8PWAPWCWMSBCFB05X"));
        assert!((site("AcFun").is_id)("ac35457073"));
        assert!((site("Pornhub").is_id)("ph5a9634c9a827e"));
        assert_eq!(
            (site("XVideos").url)("65982001"),
            "https://www.xvideos.com/video65982001/"
        );
    }

    #[test]
    fn hints() {
        let names = |t: &str| hinted(t).iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names("snaptik_7301234567890123456"), ["TikTok"]);
        assert_eq!(names("Downloads/Twitter/clip"), ["X"]);
        assert!(names("my pinned song").is_empty());
        assert!(names("kickflip").is_empty());
    }

    #[test]
    fn video_links() {
        assert!(is_video_link("https://www.tiktok.com/@a/video/1"));
        assert!(is_video_link("https://m.youtube.com/watch?v=x"));
        assert!(is_video_link("https://player.vimeo.com/video/1"));
        assert!(!is_video_link("https://en.wikipedia.org/wiki/Video"));
        assert!(is_video_link("https://globoplay.globo.com/v/3607726/"));
        assert!(VIDEO_DOMAINS.len() >= 200);
        let mut d = VIDEO_DOMAINS.to_vec();
        d.sort();
        d.dedup();
        assert_eq!(d.len(), VIDEO_DOMAINS.len(), "a domain is listed twice");
    }
}
