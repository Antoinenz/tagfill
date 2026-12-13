# Tagfill: open questions

Answers decide the first milestones. Recommended answers first.

1. **Name.** Tagfill (working name, pairs with Tagsort)? Alternatives: Tagfind, Fillin, Metafill.
2. **Repo.** Public from the start like Tagsort is now (so the updater works without tokens), MIT?
3. **What matters most first?** The roadmap goes music → online video → movies/TV. If YouTube rips are the main pain, swap M1 and M2.
4. **Built-in API keys.** Ship Tagfill's own free keys for AcoustID, TMDB and Last.fm so it works out of the box (common for open-source apps; TMDB asks for attribution), with an override in Settings? Or bring-your-own only?
5. **Where to write by default.** Into the files (players see it everywhere) plus sidecars for video (Jellyfin reads `.nfo`)? Or sidecars only, never touching the media?
6. **Heatmap.** Keep it in `.info.json` only (recommended: yt-dlp's format, other tools read it), or also embed it as a custom tag?
7. **yt-dlp.** Use the one on the PATH and offer to download it if missing (spool already manages one), or always use a bundled copy?
8. **Jellyfin.** Should one target be the Jellyfin library on akl-104 (headless mode on the server), or is this a desktop-only tool?
9. **Lyrics.** Embed lyrics (LRCLIB) by default, or off by default?
10. **Shared code with Tagsort.** Copy now and extract a shared crate later (recommended), or set up the shared crate first?
