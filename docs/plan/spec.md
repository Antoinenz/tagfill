# Tagfill: spec

Tagfill is Tagsort's twin. Tagsort *uses* metadata to sort files; Tagfill *finds* missing or wrong metadata on the web and writes it into the files (or next to them). Same stack, same look, same release and update setup, its own repo.

## The problem

Tagfill is for people without a media server, or whose player does not fetch metadata itself (Apple Music/TV, VLC, IINA, phones, car stereos). Jellyfin, Plex and Kodi already do this on their own.

Downloaded or ripped media often has thin metadata: a YouTube rip with only a title, an mp3 with no album or cover, a movie called `the.matrix.1999.1080p.mkv`, a podcast with no chapters. Players (Jellyfin, Apple Music, Plex, Kodi) then show it badly, and Tagsort has nothing to sort on.

Tagfill picks a folder, works out what each file is, looks it up, shows what it found next to what the file has now, and writes what you accept. Undo is one click, as in Tagsort.

## What it fills in

| Kind | Fields |
|---|---|
| Music | title, artist, album artist, album, track/disc numbers, year/date, genres, label, ISRC, MusicBrainz IDs, cover art (front, optionally back), lyrics (plain and synced), composer, BPM where known |
| Online video (YouTube and others yt-dlp supports) | title, uploader/channel, upload date, description, tags, categories, chapters, **heatmap** ("most replayed"), thumbnail as cover, source URL, SponsorBlock segments as chapters |
| Movies | title, original title, year, overview, genres, director, cast, studio, rating, poster, backdrop, logo, IMDb/TMDB IDs |
| TV episodes | show, season, episode, episode title, air date, overview, show and season posters, episode still |
| Books and audiobooks (later) | title, author, series, narrator, publisher, ISBN, cover; EPUB metadata, m4b chapters |
| Podcasts (later) | show, episode, chapters, cover |

## How it identifies a file

In order, stopping as soon as one is confident:

1. **IDs already present:** MusicBrainz IDs in tags, a yt-dlp `.info.json` (id + extractor), a `purl`/comment URL tag, an IMDb/TMDB ID in an `.nfo`.
2. **Acoustic fingerprint (music):** Chromaprint, computed in-process (`rusty-chromaprint` with `symphonia` decoding, so no `fpcalc` needed), looked up on AcoustID → MusicBrainz recording.
3. **Tags + file name:** existing artist/title/album, or a parsed name: `Artist - Title [id]`, `Movie.Name.1999.1080p`, `Show.S02E05.Title` (a small guessit-style parser).
4. **Duration** as a tie-breaker (a 3:32 recording is not the 7:10 remix).

Each candidate gets a **confidence score** (how many fields agree, duration delta, fingerprint score). High scores can be accepted in bulk; low ones wait for review.

## Sources

Keyless sources work out of the box. Sources that need a key use Tagfill's own built-in key where the terms allow it, or the user's own key from Settings (kept in the OS keychain).

| Source | For | Key | Notes |
|---|---|---|---|
| MusicBrainz | music: the backbone (recordings, releases, artists, IDs) | none (User-Agent required) | 1 request/second limit |
| Cover Art Archive | music covers | none | tied to MusicBrainz release IDs |
| AcoustID | fingerprint → MusicBrainz | app key (free) | |
| Deezer / iTunes Search | covers in higher resolution, fallback matches | none | |
| Discogs | genres and styles, label, vinyl/indie releases | token for images | |
| Last.fm | genre tags by popularity | app key (free) | |
| LRCLIB | lyrics, plain and synced | none | |
| yt-dlp | online video: everything incl. chapters and heatmap | none | external binary, same as spool; detected or downloaded |
| SponsorBlock | segments to chapters | none | |
| TMDB | movies and TV: the backbone, images | app key (free, attribution) | |
| fanart.tv | logos, clear art, extra backdrops | app key | optional |
| TVmaze | TV fallback | none | |
| OMDb | IMDb / Rotten Tomatoes ratings | user key | optional |

All of this needs checking against current terms and limits in M0 (see open questions).

## Writing

- **Audio** (mp3, m4a, flac, ogg, opus, wav…): through `lofty`, in place: ID3v2.4, MP4 atoms, Vorbis comments, embedded pictures.
- **mp4/m4v/mov:** ffmpeg remux with `-c copy` (no re-encode) for tags, cover (`attached_pic`) and chapters.
- **mkv/webm:** `mkvpropedit` when present (in-place, fast: tags, cover attachment, chapters), ffmpeg remux otherwise.
- **Sidecars** (options): yt-dlp-style `.info.json` updated with the new fields (on for online video, it holds the heatmap); cover image next to the file; Kodi-style `.nfo` (off: media servers fetch their own metadata, and Tagfill is for people without one).
- **Heatmap:** there is no standard tag for it. Kept in the `.info.json` (yt-dlp's own format, so other tools read it) and optionally as an embedded JSON tag; Tagfill shows it as a little graph over the file's timeline.
- **Chapters:** embedded (mp4/mkv/m4a/mp3 CHAP frames) and listed in the sidecar.

Safety, as in Tagsort: a preview of every change; files rewritten to a temporary name and swapped in when complete; the original tags (and, for remuxes, the original file until the run is accepted) recorded in an undo journal on disk; nothing written until you click Apply.

## The window

Same shell as Tagsort: folder bar on top, settings on the left, results in the middle, status bar, native menus on macOS and in-window menus elsewhere, update banner.

- **Left:** what to look up (kinds, sources on/off, which fields to fill: "only empty fields" or "replace everything"), cover size, sidecars on/off, auto-accept threshold.
- **Middle, list:** one row per file with its cover thumbnail, what it is ("Music · MusicBrainz · 97%"), and a status: matched, needs review, no match, written.
- **Middle, detail** (select a file): current vs proposed, field by field, each with a tick box; other candidates in a drop-down; cover picker with all covers found and their sizes; chapter list; heatmap graph; "Search again" with an editable query.
- **Bottom:** "Write N files" and "Undo last run".

## Not in scope (for now)

- Renaming or moving files: that is Tagsort's job. Tagfill can hand a folder to Tagsort when done.
- Downloading media, transcoding, or editing audio.
- Subtitles (maybe later through OpenSubtitles).

## Stack (same as Tagsort)

Rust, egui/eframe on the OpenGL renderer, `lofty`, `ureq` + rustls (ring), `rusqlite` for a lookup cache, `rusty-chromaprint` + `symphonia` for fingerprints, `keyring` for user API keys, muda menus on macOS, the same Icon Composer icon pipeline, the same updater (signed SHA256SUMS, its own signing key), the same release workflow (dmg, Windows installer, deb, tarballs), MIT.

Tagsort's metadata reader (`meta.rs`) and updater (`update.rs`) are copied at first; once both apps settle, they move to a small shared crate used by both repos.
