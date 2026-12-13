//! Finding the helper programs Tagfill drives: yt-dlp (looks things up) and
//! ffmpeg/ffprobe (read and write the files). Apps opened from the Finder do
//! not get the shell's PATH, so the usual install folders are searched too.
//! yt-dlp can be downloaded into Tagfill's own folder if it is missing.

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

#[derive(Clone, Default, Debug)]
pub struct Tools {
    pub ytdlp: Option<PathBuf>,
    pub ytdlp_version: Option<String>,
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
}

impl Tools {
    pub fn find() -> Tools {
        let ytdlp = find("yt-dlp");
        let ytdlp_version = ytdlp.as_deref().and_then(|p| {
            let out = command(p).arg("--version").output().ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        });
        Tools {
            ytdlp,
            ytdlp_version,
            ffmpeg: find("ffmpeg"),
            ffprobe: find("ffprobe"),
        }
    }

    /// True when yt-dlp is the copy Tagfill downloaded (so Tagfill may update it).
    pub fn ytdlp_is_ours(&self) -> bool {
        match (&self.ytdlp, bin_dir()) {
            (Some(p), Some(d)) => p.starts_with(d),
            _ => false,
        }
    }
}

/// Tagfill's own folder for downloaded helpers.
pub fn bin_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("Tagfill").join("bin"))
}

fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// Folders searched besides PATH.
fn extra_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = bin_dir() {
        v.push(d);
    }
    if cfg!(target_os = "macos") {
        v.push("/opt/homebrew/bin".into());
        v.push("/usr/local/bin".into());
        v.push("/opt/local/bin".into());
    } else if cfg!(unix) {
        v.push("/usr/local/bin".into());
        v.push("/usr/bin".into());
        v.push("/snap/bin".into());
    }
    if let Some(h) = dirs::home_dir() {
        v.push(h.join(".local").join("bin"));
        if cfg!(windows) {
            v.push(h.join("scoop").join("shims"));
            v.push(
                h.join("AppData")
                    .join("Local")
                    .join("Microsoft")
                    .join("WinGet")
                    .join("Links"),
            );
        }
    }
    v
}

/// Finds a program: Tagfill's folder first, then PATH, then the usual places.
pub fn find(name: &str) -> Option<PathBuf> {
    let file = exe(name);
    let mut dirs: Vec<PathBuf> = bin_dir().into_iter().collect();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.extend(extra_dirs());
    dirs.into_iter()
        .map(|d| d.join(&file))
        .find(|p| p.is_file())
}

/// A Command that does not flash a console window on Windows.
pub fn command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// The yt-dlp release file for this platform.
fn ytdlp_asset() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("yt-dlp_macos")
    } else if cfg!(windows) {
        Some("yt-dlp.exe")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("yt-dlp_linux")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("yt-dlp_linux_aarch64")
    } else {
        None
    }
}

/// Downloads the latest yt-dlp into Tagfill's folder, checked against the
/// release's SHA2-256SUMS. Returns where it was put.
pub fn download_ytdlp() -> Result<PathBuf, String> {
    let asset = ytdlp_asset().ok_or("yt-dlp has no ready-made build for this system")?;
    let base = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
    let sums = crate::net::get_text(&format!("{base}/SHA2-256SUMS"))?;
    let want = sums
        .lines()
        .find_map(|l| {
            let mut it = l.split_whitespace();
            let (h, n) = (it.next()?, it.next()?);
            (n.trim_start_matches('*') == asset).then(|| h.to_lowercase())
        })
        .ok_or("yt-dlp's checksum list does not mention this build")?;
    let bytes = crate::net::get_bytes(&format!("{base}/{asset}"), 256 << 20)?;
    let got: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if got != want {
        return Err("the downloaded yt-dlp did not match its checksum".into());
    }
    let dir = bin_dir().ok_or("no folder to put yt-dlp in")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(exe("yt-dlp"));
    let part = dir.join(format!("{}.part", exe("yt-dlp")));
    std::fs::write(&part, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// How to install ffmpeg on this system, in one line.
pub fn ffmpeg_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "Install it with Homebrew: brew install ffmpeg"
    } else if cfg!(windows) {
        "Install it with: winget install ffmpeg"
    } else {
        "Install it with your package manager, e.g. sudo apt install ffmpeg"
    }
}
