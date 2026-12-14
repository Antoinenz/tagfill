# Built-in web search (idea, not started)

Most people will never set up a Brave key or a SearXNG server, so files from
sites without their own search (TikTok, X, Instagram…) can't be searched for
them. This note records what was tried on 2026-12-14 and the options.

## What works without a key today

- YouTube and SoundCloud: yt-dlp's `ytsearch` and `scsearch`.
- Dailymotion and Niconico: their own public search APIs (`src/sitesearch.rs`).
- Most other yt-dlp site searches are broken (Bilibili 412, Yahoo 500, Google
  video search empty).

## Search engines from a plain request (home connection, 2026-12-14)

| Engine | Result |
|---|---|
| DuckDuckGo (html, lite) | 202 bot check |
| Mojeek | captcha |
| Startpage | "verify" page |
| Bing HTML | results drawn by JavaScript, nothing to read |
| Bing RSS (`format=rss`) | answers, but unrelated results |
| Yahoo | 500 |
| Google Custom Search element (`cse.google.com/cse/element/v1`) | **works** with the headers SearXNG sends: `Accept: */*`, a `CONSENT=YES+` cookie, a Firefox user agent; without them Google's "Sorry…" page |
| Reddit, Vimeo search | 403 |

Our own SearXNG (LXC 118) gets every general result from its `google cse`
engine; its DuckDuckGo engine is stuck on a captcha too. So "SearXNG" in
practice means "Google Custom Search through a public search-engine id".

## Options

1. **Native Google Custom Search in Rust** (recommended to try first).
   About 100 lines: fetch `cse.js?cx=…` for a token (cache an hour), then
   `element/v1` with SearXNG's headers, parse the JSONP. Runs from each user's
   own connection, so volume per address is tiny. Needs a search-engine id
   (`cx`): SearXNG borrows blackle.com's, which Tagfill should not ship.
   Antoine would make Tagfill its own Programmable Search Engine (free, a few
   minutes, the id is public), ideally limited to the video sites in
   `sites::VIDEO_DOMAINS` (Google is ending "search the whole web" for new
   engines). Caveats: the free tier expects Google's search box with its ads,
   so calling the endpoint directly is a grey area, the same one SearXNG is in;
   Google can change the endpoint at any time, so it would ship as "may stop
   working", with updates through the built-in updater.
2. **Bundle SearXNG.** A standalone Python (python-build-standalone) plus
   SearXNG and its native packages (lxml and others), started on demand on
   127.0.0.1. Roughly 60–100 MB per platform on top of a ~10 MB app, a second
   process to manage, AGPL-3.0 notices and a source offer to ship. It would
   reach the same engines from the same connection, so it gets the same
   captchas; its one working engine is option 1. Only worth it if option 1
   turns out to need SearXNG's constant engine fixes.
3. **Bundled Brave key** (already possible at build time with
   `TAGFILL_BRAVE_KEY`). The free plan is about 2,000 searches a month shared
   by every user, so it runs out quickly; paid is per thousand searches.
4. **A shared Tagfill relay** (our SearXNG made public with limits). All users'
   searches from one address get it blocked fast, and it costs upkeep.

## Next step

Decide on option 1. If yes: Antoine creates the Programmable Search Engine and
gives its id; Tagfill adds a "Built-in (Google)" engine, made the default, with
Brave and SearXNG still available.
