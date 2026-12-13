//! Stills from a video, for a reverse image search when a file has no clue
//! at all. No reverse image search has a free API, so the stills go to the
//! clipboard and the user drops them into Google Lens, Bing or Yandex.

use std::path::{Path, PathBuf};

use eframe::egui;

use crate::tools;

/// The reverse image search sites offered, with their upload pages.
pub const ENGINES: &[(&str, &str)] = &[
    ("Google Lens", "https://lens.google.com/"),
    ("Bing", "https://www.bing.com/visualsearch"),
    ("Yandex", "https://yandex.com/images/"),
    ("TinEye", "https://tineye.com/"),
];

pub struct Frame {
    pub path: PathBuf,
    pub at: f64,
    /// A small copy for showing in the window.
    pub thumb: egui::ColorImage,
}

/// Where a file's stills go: a cache folder that is emptied each time.
fn dir_for(path: &Path) -> PathBuf {
    let stem: String = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .take(60)
        .collect();
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Tagfill")
        .join("frames")
        .join(stem)
}

/// Four stills spread through the video, skipping the very start and end
/// where intros and end cards sit.
pub fn grab(ffmpeg: &Path, path: &Path, duration: f64) -> Result<Vec<Frame>, String> {
    let dir = dir_for(path);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut last_err = String::new();
    for (i, share) in [0.12, 0.35, 0.6, 0.85].into_iter().enumerate() {
        let at = (duration * share).max(0.0);
        let file = dir.join(format!("frame-{}.jpg", i + 1));
        let res = tools::command(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin"])
            .args(["-ss", &format!("{at:.2}")])
            .arg("-i")
            .arg(path)
            .args(["-map", "0:V:0", "-frames:v", "1", "-q:v", "2", "-y"])
            .arg(&file)
            .output();
        match res {
            Ok(o) if o.status.success() && file.exists() => match image::open(&file) {
                Ok(img) => {
                    let small = img.thumbnail(320, 320).to_rgba8();
                    let thumb = egui::ColorImage::from_rgba_unmultiplied(
                        [small.width() as usize, small.height() as usize],
                        small.as_raw(),
                    );
                    out.push(Frame {
                        path: file,
                        at,
                        thumb,
                    });
                }
                Err(e) => last_err = e.to_string(),
            },
            Ok(o) => {
                last_err = String::from_utf8_lossy(&o.stderr)
                    .lines()
                    .last()
                    .unwrap_or("ffmpeg failed")
                    .to_string()
            }
            Err(e) => last_err = format!("could not run ffmpeg: {e}"),
        }
    }
    if out.is_empty() {
        Err(if last_err.is_empty() {
            "No pictures in this file".into()
        } else {
            last_err
        })
    } else {
        Ok(out)
    }
}

/// A still at full size, for the clipboard.
pub fn full(path: &Path) -> Result<egui::ColorImage, String> {
    let img = image::open(path).map_err(|e| e.to_string())?.to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    ))
}

pub fn folder_of(frames: &[&Frame]) -> Option<PathBuf> {
    frames
        .first()
        .and_then(|f| f.path.parent())
        .map(Path::to_path_buf)
}
