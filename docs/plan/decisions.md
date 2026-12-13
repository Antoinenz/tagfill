# Tagfill: decisions

Answered 2026-12-14.

1. **Name:** Tagfill.
2. **Repo:** public from the start, MIT (`Antoinenz/tagfill`).
3. **Order:** online video (YouTube and other yt-dlp sites) first, then music, then movies/TV. Books later.
4. **API keys:** free keys (AcoustID, TMDB, Last.fm…) are bundled with the app; Antoine registers them when those milestones start. A Settings override stays possible.
5. **Where to write:** into the files by default. Sidecars (`.info.json`, cover image, `.nfo`) are options.
6. **Media servers:** no server or Jellyfin integration. Jellyfin, Plex and Kodi already fetch metadata themselves; Tagfill is for people without a media server, or whose player does not fetch it (Apple Music/TV, VLC, IINA, phones, car stereos…). So `.nfo` sidecars are off by default.
7. **Heatmap:** kept in the `.info.json` next to the video (yt-dlp's format), shown in Tagfill.
8. **yt-dlp:** use the one on the PATH; if there is none, Tagfill offers to download the official build into its own folder and keeps it updated.
9. **Lyrics:** off by default (music milestone).
10. **Shared code with Tagsort:** copied for now, shared crate later.

## Still open
- Bundle ffmpeg, or ask people to install it? (Writing tags into video files needs it; mp3/flac/ogg do not.)
