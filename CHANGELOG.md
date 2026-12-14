# Changelog

## [0.6.0] - 2026-12-14

- Much faster writing to MP4 and M4A files, above all on network shares: tags and covers are written into the file in place, a few kilobytes, instead of the whole file being read and written again. The audio and video are not touched. Undo keeps only the changed bytes, on your Mac. Files getting chapters, and other formats, still go through ffmpeg.

## [0.5.1] - 2026-12-14

- Clicking a file's name in the list selects it (the text used to take the click).
- Web search can use Google's Programmable Search with a search engine id you paste in; a built-in id comes in a later version.

## [0.5.0] - 2026-12-14

- Dailymotion and Niconico are searched through their own search, so files from them are found without a web search engine.
- A bracketed id in a file name (yt-dlp names files `Title [id].ext`) that looks like no particular site's is now also tried on the sites with plain-looking ids (Reddit, Streamable, Imgur…).
- Safari cookies: instead of yt-dlp's "Operation not permitted", Tagfill says that macOS needs Full Disk Access for Tagfill to read them, with a button that opens the right settings page.

## [0.4.2] - 2026-12-14

- macOS: Cmd+C, Cmd+V, Cmd+X and Cmd+A work in text boxes again (the Edit menu used to take those keys without passing them on).
- The "Files in this folder came from" list stays open while you type in its filter or tick sites.
- Update and Restart opens the new version reliably on macOS; before, the app sometimes stayed closed after updating.

## [0.4.1] - 2026-12-14

- Searches on one site (a folder's chosen sites, or a site named in the file) use general web results, where `site:` works; video searches ignore it.
- Web results are scored on their title and the text under them, and the best of the top three is kept after fetching their real details.

## [0.4.0] - 2026-12-14

- **Files in this folder came from**: pick the sites a folder's files are from, and every lookup in that folder only tries ids from them and searches them (one web search per site). Plain-looking ids count once a site is picked. Remembered per folder, with a button to look everything up again.

## [0.3.0] - 2026-12-14

More sites, from Wikipedia's lists of video platforms and most-visited websites.

- Ids in file names from about 20 more sites, including Rutube, Dzen, Xiaohongshu, FC2, Youku, Tencent Video, Weibo, Kick clips, AcFun, Aparat, OK.ru, LinkedIn, Naver TV, Globoplay, Newgrounds and several adult sites.
- Web search keeps results from about 210 video sites, up from 180.

## [0.2.1] - 2026-12-14

- macOS: the Dock shows Tagfill's own icon instead of a generic one while it runs.

## [0.2.0] - 2026-12-14

Videos from sites other than YouTube.

- Recognises video ids from about 30 sites in file names, including TikTok, X, Instagram, Vimeo, Bilibili, Niconico, Twitch, Dailymotion, Facebook, Rumble, VK and Loom, and the names TikTok and Instagram downloaders give files. A site named in the file or folder name is tried first.
- Searches SoundCloud as well as YouTube for music, and any of about 180 video sites through Brave Search or your own SearXNG server.
- Cookies from your browser, for sites that only show videos to signed-in users.
- Search by picture: grabs stills from a video to paste into Google Lens, Bing, Yandex or TinEye.
- Search words leave out ids and downloader names like `ssstik.io`.

## [0.1.0] - 2026-12-14

First release: online videos.

- Finds the video a file came from by its `.info.json`, a link in its tags, a YouTube id in its name, or a search scored on title, channel and length.
- Fills in title, artist/uploader, album, date, genre, description and link; cover from the thumbnail (square for music if you like); chapters, with optional SponsorBlock segments; an `.info.json` with the most-replayed heatmap.
- Shows current and new values side by side with tick boxes; sure matches are ticked for you, other results and a search box for the rest.
- Writes with ffmpeg without re-encoding, keeps modified dates, and keeps originals for Undo Last Write.
- Finds yt-dlp and ffmpeg even when opened from the Finder, and can download yt-dlp itself.
- Native menu bar on macOS, in-window menus on Windows and Linux; signed built-in updater.
