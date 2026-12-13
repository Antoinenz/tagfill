# Tagfill: roadmap

Each milestone ends with a release (the updater and installers exist from M0, so every step reaches users the same way Tagsort does).

## Where it stands (2026-12-14)
- **M0 and M1 done in 0.1.0**, with two changes from the plan: the music spikes (AcoustID, MusicBrainz) moved to M2, and Ogg/Opus/WebM covers are saved as `name.jpg` next to the file instead of embedded (no lofty yet; that comes with M2). mkvpropedit was not needed: ffmpeg writes MKV attachments.
- Next: M2 music.

## M0: shell and spikes
- New repo, CI and release workflow, icon, signing key, updater: copied from Tagsort.
- Window shell: folder bar, list, detail pane, menus, settings persisted.
- Read existing metadata (Tagsort's reader) and classify each file: music, online video, movie, TV, unknown.
- Spikes, each a small test against the real service:
  - fingerprint an mp3 in-process and get a MusicBrainz recording from AcoustID;
  - MusicBrainz search with a 1 request/second limiter and a SQLite cache;
  - `yt-dlp -J` by video id returns chapters and the heatmap;
  - write tags + cover + chapters into an mp4 with ffmpeg `-c copy`, and into an mkv with mkvpropedit.
- Check every source's current terms, keys and limits (open questions).

## M1: online video (first)
- Find the video: `.info.json`, `purl` tag, `[id]` in the file name, then a search by title + uploader.
- yt-dlp metadata: uploader, dates, description, tags, chapters, heatmap, thumbnail.
- SponsorBlock segments as optional chapters.
- Write mp4/mkv/webm/m4a/mp3 (ffmpeg, no re-encode) and flac/ogg/opus (lofty); update or create `.info.json`; heatmap graph in the detail pane.
- Review UI: current vs proposed per field, other search results, cover preview.
- Undo journal; release 0.1.0.

## M2: music
- Identify by IDs, fingerprint, tags and file name; score candidates.
- MusicBrainz + Cover Art Archive; Deezer/iTunes cover fallback.
- Review UI: current vs proposed per field, other candidates, cover picker.
- Write with lofty; undo journal; "only empty fields" vs "replace".

## M3: movies and TV
- File name parser (title, year, SxxEyy, quality tokens ignored).
- TMDB (+ TVmaze fallback): metadata and artwork.
- Jellyfin/Kodi `.nfo` + poster/fanart sidecars; embedded tags and cover in mp4/mkv.

## M4: depth and polish
- More sources: Discogs genres, Last.fm tags, LRCLIB lyrics (synced into SYLT/LRC), fanart.tv, OMDb ratings.
- Bulk rules: auto-accept above N%, never touch certain fields, prefer source X for genres.
- Cache browser and "forget this match".
- Settings window with API keys in the keychain.

## M5: Tagsort together
- "Open in Tagsort" when done, and "Fill metadata first" from Tagsort.
- Extract the shared crate (metadata reader, updater, menus helpers) used by both apps.
- A command-line mode for scripts (`tagfill --auto 95 <folder>`).

## Later
- Books and audiobooks: Open Library, Google Books; covers, authors, series, narrators; EPUB metadata and m4b chapters.
- Podcasts.
