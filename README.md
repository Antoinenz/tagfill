<div align="center">

<img src="assets/icon-256.png" width="128" alt="Tagfill icon">

# Tagfill

**Finds missing metadata for your downloaded media on the web and writes it in: titles, uploaders, dates, genres, descriptions, covers, chapters and the most-replayed heatmap.**

Tagsort's twin: [Tagsort](https://github.com/Antoinenz/tagsort) sorts files by their metadata, Tagfill fills that metadata in.

</div>

## What it does

Pick a folder of videos or music you downloaded. For each file Tagfill works out which online video it came from, using the first clue it finds:

1. an `.info.json` next to the file (from yt-dlp),
2. a link in the file's tags,
3. a video id in the file name, from about 50 sites: YouTube (`Title [dQw4w9WgXcQ].mp4`), TikTok and X (the long numbers downloaders put in names, told apart by the date hidden in them), Instagram, Vimeo, Bilibili, Niconico, Twitch and Kick clips, Dailymotion, Facebook, Weibo, Rutube, Dzen, Youku, Tencent Video, FC2, Rumble, VK, Loom and more. Sites with plain-looking ids (Reddit, AcFun, OK.ru, Globoplay, Naver, Newgrounds, Streamable, Imgur…) are tried when the file or its folder names the site,
4. otherwise a search on the file's title or name, scored on title, channel and length: YouTube, SoundCloud for music, and any of about 210 video sites through a web search engine if you set one up (see below).

It then shows what it found next to what the file already has. Sure matches are ticked; less sure ones wait for you to check, pick another result, search again or paste the right link. When you press **Write**, the ticked changes go into the files:

- **Tags**: title, artist/uploader, album, date, genre, description, and the link (as the comment).
- **Cover**: the video's thumbnail, cropped square for music if you like. It is embedded in MP4, M4A, MOV, MP3, FLAC and MKV, and saved as `name.jpg` next to WebM, Opus and Ogg files.
- **Chapters**: the video's chapters, optionally with [SponsorBlock](https://sponsor.ajay.app) segments marked as their own chapters.
- **`.info.json`**: everything yt-dlp knows, including the most-replayed heatmap, next to the file. Tagsort and many players read it.

### Finding videos from other sites

YouTube, SoundCloud, Dailymotion and Niconico are searched directly. Free search engines block programs, so searching other sites needs a web search engine, set under **Finding videos**:

- **Brave Search**: get a free API key at [api-dashboard.search.brave.com](https://api-dashboard.search.brave.com/) and paste it in.
- **SearXNG**: the address of your own [SearXNG](https://docs.searxng.org) server, with `json` added to `search.formats` in its `settings.yml`.

Results are kept only when they are on a known video site. If you know where a folder's files came from, pick those sites under **Files in this folder came from**: every file in that folder is then only tried and searched on them, and their plain-looking ids (Reddit, AcFun, Newgrounds…) count without the site's name in the file name. Tagfill remembers the choice for each folder. Instagram, Reddit and some X and Facebook posts only show to signed-in users: choose your browser under **Cookies from** and yt-dlp borrows its cookies to look them up as you. On macOS, Safari's cookies can only be read once Tagfill has Full Disk Access (System Settings › Privacy & Security); Tagfill shows a button to get there.

When a file has no clue at all, **Search by picture** grabs four stills from the video. Click one to copy it, open Google Lens, Bing, Yandex or TinEye from the buttons there, paste it in, and paste the link you find back into Tagfill. (No reverse image search has a free API, so this part is by hand.)

MP4 and M4A tags and covers are written in place: only the small block holding them changes, so even big files on a network share take a moment. Other files, and MP4s getting chapters, are rewritten with ffmpeg, which copies the audio and video as they are (never re-encoded). By default the original is kept as a hidden file until your next write, so **Undo Last Write** puts everything back. Modified dates are kept too.

Tagfill is for people without a media server, or whose player does not fetch metadata by itself. Music lookups (MusicBrainz, AcoustID), movies and TV (TMDB) come next; see the [roadmap](docs/plan/roadmap.md).

## Needs

- **yt-dlp**: Tagfill finds an installed copy, or downloads the official build into its own folder with one click (and can keep that copy up to date).
- **ffmpeg** (with ffprobe), to read and write files: `brew install ffmpeg`, `winget install ffmpeg` or your Linux package manager.

## Install

Download the latest release for your system from [Releases](https://github.com/Antoinenz/tagfill/releases): a `.dmg` for macOS, a setup `.exe` for Windows, a `.deb` or a tarball for Linux. Tagfill checks for updates once a day (you can turn that off) and installs them after checking their signature. `tagfill --update` does the same from a terminal.

## Build

```sh
cargo run --release
cargo test                    # ffmpeg tests skip themselves if ffmpeg is missing
cargo test -- --ignored       # live lookups against YouTube and GitHub
```

Rust 2024, egui/eframe with the OpenGL renderer. `scripts/bundle-macos.sh` builds the macOS app.

## License

[MIT](LICENSE) © Antoine Rossi
