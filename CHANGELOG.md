# Changelog

## [0.1.0] - 2026-12-14

First release: online videos.

- Finds the video a file came from by its `.info.json`, a link in its tags, a YouTube id in its name, or a search scored on title, channel and length.
- Fills in title, artist/uploader, album, date, genre, description and link; cover from the thumbnail (square for music if you like); chapters, with optional SponsorBlock segments; an `.info.json` with the most-replayed heatmap.
- Shows current and new values side by side with tick boxes; sure matches are ticked for you, other results and a search box for the rest.
- Writes with ffmpeg without re-encoding, keeps modified dates, and keeps originals for Undo Last Write.
- Finds yt-dlp and ffmpeg even when opened from the Finder, and can download yt-dlp itself.
- Native menu bar on macOS, in-window menus on Windows and Linux; signed built-in updater.
