#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod fetch;
mod frames;
mod identify;
mod lookup;
mod menu;
mod mp4tag;
mod net;
mod probe;
mod sites;
mod sitesearch;
mod tools;
mod update;
mod websearch;
mod write;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

use eframe::egui::{self, Color32, RichText};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};

use lookup::{Outcome, Want};
use menu::{Cmd, MenuState};
use probe::{Chapter, Current};
use write::{CoverWay, Field};

fn main() -> eframe::Result {
    env_logger::init();
    update::init_tls();
    if std::env::args().nth(1).as_deref() == Some("--update") {
        std::process::exit(update_from_cli());
    }
    #[allow(unused_mut)]
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1360.0, 840.0])
        .with_min_inner_size([960.0, 540.0])
        .with_title("Tagfill");
    // macOS takes the icon from the app bundle (Liquid Glass); elsewhere the window carries it.
    #[cfg(not(target_os = "macos"))]
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")) {
        viewport = viewport.with_icon(icon);
    }
    // An empty icon stops eframe from putting its own default logo in the
    // Dock at runtime, which would hide the bundle's icon.
    #[cfg(target_os = "macos")]
    {
        viewport = viewport.with_icon(egui::IconData::default());
    }
    let options = eframe::NativeOptions {
        viewport,
        // OpenGL: the wgpu backend draws a blank window on current macOS.
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Tagfill",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

/// `tagfill --update`: the same check, download, verification and install as
/// the app's banner, without a window. Returns the exit code.
fn update_from_cli() -> i32 {
    println!(
        "Tagfill {}: checking for updates…",
        update::current_version()
    );
    let rel = match update::check() {
        Ok(Some(rel)) => rel,
        Ok(None) => {
            println!("Already up to date.");
            return 0;
        }
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let method = update::method();
    if let update::Method::Manual(reason) = &method {
        eprintln!("Tagfill {} is available, but {reason}", rel.version);
        eprintln!("Download it from {}", rel.page);
        return 1;
    }
    println!("Installing Tagfill {}…", rel.version);
    match update::install(&rel, &method, &update::Progress::new(), false) {
        Ok(()) => {
            println!("Updated to {}.", rel.version);
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

// ------------------------------------------------------------------ settings

/// What to fill in and how. Changing it re-ticks the proposed changes.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Fill {
    fields: Vec<Field>,
    replace: bool,
    covers: bool,
    square_audio_covers: bool,
    chapters: bool,
    sponsorblock: bool,
    info_json: bool,
    /// Matches at least this sure are ticked to be written.
    auto_accept: f32,
}

impl Default for Fill {
    fn default() -> Self {
        Fill {
            fields: Field::ALL.to_vec(),
            replace: false,
            covers: true,
            square_audio_covers: true,
            chapters: true,
            sponsorblock: false,
            info_json: true,
            auto_accept: 0.8,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    source: String,
    recursive: bool,
    fill: Fill,
    keep_originals: bool,
    keep_mtime: bool,
    auto_update: bool,
    last_update_check: u64,
    skipped_version: String,
    web: websearch::WebSearch,
    /// A browser whose cookies yt-dlp borrows ("" for none).
    cookies_browser: String,
    /// For each folder, the sites its files came from (none: any site).
    folder_sites: std::collections::BTreeMap<String, Vec<String>>,
}

impl Default for Saved {
    fn default() -> Self {
        Saved {
            source: String::new(),
            recursive: false,
            fill: Fill::default(),
            keep_originals: true,
            keep_mtime: true,
            auto_update: true,
            last_update_check: 0,
            skipped_version: String::new(),
            web: websearch::WebSearch::default(),
            cookies_browser: String::new(),
            folder_sites: Default::default(),
        }
    }
}

// --------------------------------------------------------------------- files

#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    Tag(Field),
    Cover,
    Chapters,
    InfoJson,
}

impl What {
    fn label(self) -> &'static str {
        match self {
            What::Tag(f) => f.label(),
            What::Cover => "Cover",
            What::Chapters => "Chapters",
            What::InfoJson => "Sidecar .info.json",
        }
    }
}

/// One proposed change, shown with a tick box.
struct Row {
    what: What,
    current: String,
    new: String,
    accept: bool,
}

#[derive(Clone, PartialEq, Debug)]
enum State {
    New,
    Queued,
    Looking,
    Looked,
    Written,
}

struct Item {
    path: PathBuf,
    rel: String,
    current: Current,
    state: State,
    outcome: Option<Outcome>,
    rows: Vec<Row>,
    /// Chapters that would be written (with SponsorBlock segments merged).
    chapters: Vec<Chapter>,
    tex: Option<egui::TextureHandle>,
}

impl Item {
    fn found(&self) -> Option<&lookup::Found> {
        self.outcome.as_ref().and_then(|o| o.found.as_ref())
    }

    fn accepted(&self) -> usize {
        self.rows.iter().filter(|r| r.accept).count()
    }

    fn sidecar_cover(&self) -> bool {
        probe::sidecar_cover(&self.path).is_some()
    }
}

fn short(s: &str, n: usize) -> String {
    let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() > n {
        format!("{}…", one_line.chars().take(n).collect::<String>())
    } else {
        one_line
    }
}

/// Works out the proposed changes for a looked-up file.
fn make_rows(item: &mut Item, fill: &Fill) {
    item.rows.clear();
    item.chapters.clear();
    let Some(f) = item.outcome.as_ref().and_then(|o| o.found.as_ref()) else {
        return;
    };
    let sure = f.score >= fill.auto_accept;
    let info = &f.info;
    for field in Field::ALL {
        if !fill.fields.contains(&field) {
            continue;
        }
        let new = match field {
            Field::Title => info.best_title().map(String::from),
            Field::Artist => info.best_artist(),
            Field::Album => info.album.clone(),
            Field::Date => info.date(),
            Field::Genre => info.genre(),
            Field::Description => info.description.clone(),
            Field::Link => info.url().map(String::from),
        };
        let Some(new) = new.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let current = item
            .current
            .tag(field.read_keys())
            .unwrap_or_default()
            .to_string();
        if current == new {
            continue;
        }
        let accept = sure && (current.is_empty() || fill.replace);
        item.rows.push(Row {
            what: What::Tag(field),
            current,
            new,
            accept,
        });
    }
    if fill.covers
        && let Some(c) = &f.cover
    {
        let current = if item.current.has_cover() {
            "embedded".to_string()
        } else if item.sidecar_cover() {
            "picture next to the file".to_string()
        } else {
            String::new()
        };
        let place = match write::cover_way(&item.path) {
            CoverWay::Sidecar => " (saved next to the file)",
            _ => "",
        };
        item.rows.push(Row {
            what: What::Cover,
            accept: sure && (current.is_empty() || fill.replace),
            current,
            new: format!("{}×{} thumbnail{place}", c.width, c.height),
        });
    }
    if fill.chapters && write::takes_chapters(&item.path) {
        let segs = if fill.sponsorblock {
            f.segments.as_slice()
        } else {
            &[]
        };
        let dur = info.duration.or(item.current.duration).unwrap_or_default();
        item.chapters = fetch::merge_segments(&info.chapters(), segs, dur);
        if !item.chapters.is_empty() {
            let n_cur = item.current.chapters.len();
            let new = if segs.is_empty() {
                format!("{} chapters", item.chapters.len())
            } else {
                format!(
                    "{} chapters, {} SponsorBlock",
                    item.chapters.len(),
                    segs.len()
                )
            };
            item.rows.push(Row {
                what: What::Chapters,
                accept: sure && (n_cur == 0 || fill.replace),
                current: if n_cur == 0 {
                    String::new()
                } else {
                    format!("{n_cur} chapters")
                },
                new,
            });
        }
    }
    if fill.info_json && probe::info_json_path(&item.path).is_some_and(|p| !p.exists()) {
        let heat = info.heatmap.as_ref().map(|h| h.len()).unwrap_or(0);
        item.rows.push(Row {
            what: What::InfoJson,
            accept: sure,
            current: String::new(),
            new: if heat > 0 {
                format!("all details, with the heatmap ({heat} points)")
            } else {
                "all details".into()
            },
        });
    }
}

fn change_for(item: &Item, keep_originals: bool, keep_mtime: bool) -> Option<write::Change> {
    let f = item.found()?;
    let mut c = write::Change {
        path: item.path.clone(),
        keep_mtime,
        keep_original: keep_originals,
        ..Default::default()
    };
    for r in item.rows.iter().filter(|r| r.accept) {
        match r.what {
            What::Tag(field) => c.tags.push((field, r.new.clone())),
            What::Cover => c.cover = f.cover.as_ref().map(|c| c.jpeg.clone()),
            What::Chapters => c.chapters = Some(item.chapters.clone()),
            What::InfoJson => {
                c.info_json = serde_json::to_string_pretty(&fetch::sidecar_json(&f.raw)).ok()
            }
        }
    }
    (!c.is_empty()).then_some(c)
}

// ---------------------------------------------------------------------- jobs

struct Job<T> {
    done: Arc<AtomicUsize>,
    total: usize,
    rx: Receiver<T>,
}

struct Req {
    idx: usize,
    generation: u64,
    path: PathBuf,
    current: Current,
    want: Want,
    opts: lookup::Options,
    ytdlp: PathBuf,
}

enum Msg {
    Started(usize, u64),
    Done(usize, u64, Box<Outcome>),
}

/// Up to three lookups at a time, fed from a queue.
struct Looker {
    /// Waiting requests, and how many workers are running.
    queue: Arc<Mutex<(VecDeque<Req>, usize)>>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

const WORKERS: usize = 3;

impl Looker {
    fn new() -> Self {
        let (tx, rx) = channel();
        Looker {
            queue: Arc::new(Mutex::new((VecDeque::new(), 0))),
            tx,
            rx,
        }
    }

    fn add(&self, ctx: &egui::Context, reqs: Vec<Req>) {
        let mut q = self.queue.lock().unwrap();
        q.0.extend(reqs);
        while q.1 < WORKERS && q.1 < q.0.len() {
            q.1 += 1;
            let (queue, tx, ctx) = (self.queue.clone(), self.tx.clone(), ctx.clone());
            thread::spawn(move || {
                loop {
                    let req = {
                        let mut q = queue.lock().unwrap();
                        match q.0.pop_front() {
                            Some(r) => r,
                            None => {
                                q.1 -= 1;
                                return;
                            }
                        }
                    };
                    let _ = tx.send(Msg::Started(req.idx, req.generation));
                    ctx.request_repaint();
                    let out =
                        lookup::look_up(&req.ytdlp, &req.path, &req.current, &req.want, &req.opts);
                    let _ = tx.send(Msg::Done(req.idx, req.generation, Box::new(out)));
                    ctx.request_repaint();
                    fetch::pause();
                }
            });
        }
    }

    /// Drops what has not started yet; returns those files.
    fn clear(&self) -> Vec<usize> {
        let mut q = self.queue.lock().unwrap();
        q.0.drain(..).map(|r| r.idx).collect()
    }

    fn running(&self) -> bool {
        let q = self.queue.lock().unwrap();
        q.1 > 0 || !q.0.is_empty()
    }
}

enum Upd {
    Idle,
    Checking {
        manual: bool,
        rx: Receiver<Result<Option<update::Release>, String>>,
    },
    Available(update::Release),
    UpToDate,
    Installing {
        version: String,
        progress: Arc<update::Progress>,
        rx: Receiver<Result<(), String>>,
    },
    Failed(String),
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(PartialEq, Clone, Copy)]
enum Filter {
    All,
    Ready,
    Check,
}

/// Files re-read after a write or an undo.
type Reread = Vec<(PathBuf, Current)>;

struct App {
    saved: Saved,
    tools: Tools,
    tools_job: Option<Receiver<Result<Tools, String>>>,
    items: Vec<Item>,
    generation: u64,
    scanned_root: Option<PathBuf>,
    scan: Option<Job<Vec<Item>>>,
    looker: Looker,
    look_total: usize,
    look_done: usize,
    write_job: Option<Job<(write::Outcome, Reread)>>,
    undo_job: Option<Job<(Vec<String>, write::Undo, Reread)>>,
    last_undo: Option<write::Undo>,
    filled_with: Option<Fill>,
    selected: Option<usize>,
    filter: Filter,
    search: String,
    focus_search: bool,
    find_text: String,
    status: String,
    errors: Vec<String>,
    confirm_write: bool,
    show_about: bool,
    upd: Upd,
    upd_method: update::Method,
    show_notes: Option<update::Release>,
    /// Stills being grabbed for a picture search, for this file.
    frames_job: Option<(PathBuf, FramesRx)>,
    /// Stills grabbed for this file, with their textures.
    frames: Option<(PathBuf, Vec<(frames::Frame, egui::TextureHandle)>)>,
    frames_note: String,
    site_filter: String,
    /// The folder's sites changed after files were looked up.
    sites_dirty: bool,
    #[cfg(target_os = "macos")]
    native_menu: menu::NativeMenu,
}

use tools::Tools;
use websearch::Engine;

type FramesRx = Receiver<Result<Vec<frames::Frame>, String>>;

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut saved: Saved = cc
            .storage
            .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
            .unwrap_or_default();
        let arg = std::env::args().nth(1).filter(|a| Path::new(a).is_dir());
        if let Some(a) = &arg {
            saved.source = a.clone();
        }
        let mut app = App {
            saved,
            tools: Tools::find(),
            tools_job: None,
            items: Vec::new(),
            generation: 0,
            scanned_root: None,
            scan: None,
            looker: Looker::new(),
            look_total: 0,
            look_done: 0,
            write_job: None,
            undo_job: None,
            last_undo: write::journal_path().and_then(|p| write::load_journal(&p)),
            filled_with: None,
            selected: None,
            filter: Filter::All,
            search: String::new(),
            focus_search: false,
            find_text: String::new(),
            status: "Choose a folder to start.".into(),
            errors: Vec::new(),
            confirm_write: false,
            show_about: false,
            frames_job: None,
            frames: None,
            frames_note: String::new(),
            site_filter: String::new(),
            sites_dirty: false,
            upd: Upd::Idle,
            upd_method: update::method(),
            show_notes: None,
            #[cfg(target_os = "macos")]
            native_menu: menu::NativeMenu::install(&cc.egui_ctx),
        };
        if arg.is_some() {
            app.start_scan();
        }
        if app.saved.auto_update && now_secs().saturating_sub(app.saved.last_update_check) > 86_400
        {
            app.start_update_check(&cc.egui_ctx, false);
        }
        app
    }

    fn looking(&self) -> bool {
        self.looker.running()
    }

    fn busy(&self) -> bool {
        self.scan.is_some() || self.write_job.is_some() || self.undo_job.is_some()
    }

    fn can_look_up(&self) -> bool {
        !self.busy() && self.tools.ytdlp.is_some() && !self.items.is_empty()
    }

    fn writable(&self) -> Vec<usize> {
        (0..self.items.len())
            .filter(|&i| self.items[i].state == State::Looked && self.items[i].accepted() > 0)
            .collect()
    }

    fn start_scan(&mut self) {
        let root = PathBuf::from(self.saved.source.trim());
        if !root.is_dir() {
            self.status = "That folder does not exist.".into();
            return;
        }
        for i in self.looker.clear() {
            let _ = i;
        }
        self.generation += 1;
        let files = probe::list_media(&root, self.saved.recursive);
        let ffprobe = self.tools.ffprobe.clone();
        let done = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = channel();
        let total = files.len();
        let d = done.clone();
        let r = root.clone();
        thread::spawn(move || {
            let n = thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .min(6);
            let mut chunks: Vec<Vec<(usize, PathBuf)>> = vec![Vec::new(); n];
            for (i, f) in files.into_iter().enumerate() {
                chunks[i % n].push((i, f));
            }
            let mut out: Vec<(usize, Item)> = thread::scope(|s| {
                let hs: Vec<_> = chunks
                    .into_iter()
                    .map(|chunk| {
                        let (d, ffprobe, r) = (&d, &ffprobe, &r);
                        s.spawn(move || {
                            chunk
                                .into_iter()
                                .map(|(i, p)| {
                                    let current = probe::read(ffprobe.as_deref(), &p);
                                    d.fetch_add(1, Ordering::Relaxed);
                                    let rel = p
                                        .strip_prefix(r)
                                        .unwrap_or(&p)
                                        .to_string_lossy()
                                        .into_owned();
                                    (
                                        i,
                                        Item {
                                            path: p,
                                            rel,
                                            current,
                                            state: State::New,
                                            outcome: None,
                                            rows: Vec::new(),
                                            chapters: Vec::new(),
                                            tex: None,
                                        },
                                    )
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                hs.into_iter()
                    .flat_map(|h| h.join().unwrap_or_default())
                    .collect()
            });
            out.sort_by_key(|x| x.0);
            let _ = tx.send(out.into_iter().map(|x| x.1).collect());
        });
        self.scan = Some(Job { done, total, rx });
        self.scanned_root = Some(root);
        self.items.clear();
        self.selected = None;
        self.status = format!("Reading {total} files…");
    }

    fn look_up(&mut self, ctx: &egui::Context, which: Vec<(usize, Want)>) {
        let Some(ytdlp) = self.tools.ytdlp.clone() else {
            self.status = "yt-dlp is needed to look things up.".into();
            return;
        };
        let opts = lookup::Options {
            covers: self.saved.fill.covers,
            square_audio_covers: self.saved.fill.square_audio_covers,
            sponsorblock: self.saved.fill.sponsorblock,
            web: self.saved.web.clone(),
            cookies: !self.saved.cookies_browser.is_empty(),
            only: self.only_sites(),
        };
        fetch::set_cookies_browser(&self.saved.cookies_browser);
        if !self.looking() {
            self.look_total = 0;
            self.look_done = 0;
        }
        let mut reqs = Vec::new();
        for (idx, want) in which {
            let it = &mut self.items[idx];
            if matches!(it.state, State::Queued | State::Looking) {
                continue;
            }
            it.state = State::Queued;
            reqs.push(Req {
                idx,
                generation: self.generation,
                path: it.path.clone(),
                current: it.current.clone(),
                want,
                opts: opts.clone(),
                ytdlp: ytdlp.clone(),
            });
        }
        self.look_total += reqs.len();
        if !reqs.is_empty() {
            self.status = format!("Looking up {} files…", self.look_total);
        }
        self.looker.add(ctx, reqs);
    }

    /// The folder these files are from, as the key for its settings.
    fn folder_key(&self) -> String {
        self.scanned_root
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.saved.source.trim().to_string())
    }

    /// The sites chosen for this folder (empty: any site).
    fn only_sites(&self) -> Vec<&'static sites::Site> {
        self.saved
            .folder_sites
            .get(&self.folder_key())
            .into_iter()
            .flatten()
            .filter_map(|n| sites::by_name(n))
            .collect()
    }

    fn look_up_all(&mut self, ctx: &egui::Context) {
        let which = (0..self.items.len())
            .filter(|&i| matches!(self.items[i].state, State::New))
            .map(|i| (i, Want::Auto))
            .collect::<Vec<_>>();
        if which.is_empty() {
            self.status =
                "Everything has been looked up. Select a file to look it up again.".into();
        }
        self.look_up(ctx, which);
    }

    fn stop(&mut self) {
        for i in self.looker.clear() {
            if let Some(it) = self.items.get_mut(i)
                && it.state == State::Queued
            {
                it.state = if it.outcome.is_some() {
                    State::Looked
                } else {
                    State::New
                };
            }
        }
        self.status = "Stopped. Lookups already under way will finish.".into();
    }

    fn poll_lookups(&mut self) {
        while let Ok(m) = self.looker.rx.try_recv() {
            match m {
                Msg::Started(i, g) if g == self.generation => {
                    if let Some(it) = self.items.get_mut(i) {
                        it.state = State::Looking;
                    }
                }
                Msg::Done(i, g, out) if g == self.generation => {
                    self.look_done += 1;
                    if let Some(it) = self.items.get_mut(i) {
                        it.outcome = Some(*out);
                        it.state = State::Looked;
                        it.tex = None;
                        make_rows(it, &self.saved.fill);
                    }
                    if self.look_done >= self.look_total {
                        let found = self.items.iter().filter(|i| i.found().is_some()).count();
                        let ready = self.writable().len();
                        self.status = format!(
                            "Looked up {} files: {found} found, {ready} with changes ticked.",
                            self.look_done
                        );
                    } else {
                        self.status =
                            format!("Looking up… {} of {}", self.look_done, self.look_total);
                    }
                }
                _ => {}
            }
        }
    }

    fn start_write(&mut self) {
        let Some(ffmpeg) = self.tools.ffmpeg.clone() else {
            self.status = "ffmpeg is needed to write.".into();
            return;
        };
        let changes: Vec<write::Change> = self
            .writable()
            .into_iter()
            .filter_map(|i| {
                change_for(
                    &self.items[i],
                    self.saved.keep_originals,
                    self.saved.keep_mtime,
                )
            })
            .collect();
        // Originals kept by the run before this one are let go now.
        if let Some(u) = self.last_undo.take() {
            write::forget(&u);
        }
        let ffprobe = self.tools.ffprobe.clone();
        let done = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = channel();
        let total = changes.len();
        let d = done.clone();
        thread::spawn(move || {
            let journal = write::journal_path();
            let out = write::apply(
                &ffmpeg,
                ffprobe.as_deref(),
                &changes,
                &d,
                journal.as_deref(),
            );
            let reread = out
                .undo
                .done
                .iter()
                .map(|x| (x.path.clone(), probe::read(ffprobe.as_deref(), &x.path)))
                .collect();
            let _ = tx.send((out, reread));
        });
        self.write_job = Some(Job { done, total, rx });
        self.status = format!("Writing {total} files…");
    }

    fn start_undo(&mut self) {
        let Some(u) = self.last_undo.take() else {
            return;
        };
        let ffprobe = self.tools.ffprobe.clone();
        let done = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = channel();
        let total = u.done.len();
        let d = done.clone();
        thread::spawn(move || {
            let (errors, left) = write::undo(&u, &d);
            if let Some(p) = write::journal_path() {
                write::save_journal(&p, &left);
            }
            let reread = u
                .done
                .iter()
                .map(|x| (x.path.clone(), probe::read(ffprobe.as_deref(), &x.path)))
                .collect();
            let _ = tx.send((errors, left, reread));
        });
        self.undo_job = Some(Job { done, total, rx });
        self.status = format!("Undoing {total} files…");
    }

    fn apply_reread(&mut self, reread: Reread, state: State) {
        for (p, c) in reread {
            if let Some(it) = self.items.iter_mut().find(|i| i.path == p) {
                it.current = c;
                if state == State::Written || it.state == State::Written {
                    it.state = state.clone();
                }
                make_rows(it, &self.saved.fill);
            }
        }
    }

    fn poll_jobs(&mut self, ctx: &egui::Context) {
        if let Some(job) = &self.scan {
            if let Ok(items) = job.rx.try_recv() {
                let unreadable = items.iter().filter(|i| i.current.error.is_some()).count();
                self.status = format!(
                    "{} media files.{}",
                    items.len(),
                    if self.tools.ffprobe.is_none() {
                        " ffprobe is missing, so their current tags are unknown.".to_string()
                    } else if unreadable > 0 {
                        format!(" {unreadable} could not be read.")
                    } else {
                        String::new()
                    }
                );
                self.items = items;
                self.selected = (!self.items.is_empty()).then_some(0);
                self.scan = None;
                // Debug builds: TAGFILL_AUTOLOOKUP=1 looks everything up after a scan.
                #[cfg(debug_assertions)]
                if std::env::var_os("TAGFILL_AUTOLOOKUP").is_some() {
                    self.look_up_all(ctx);
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        if let Some(job) = &self.write_job {
            if let Ok((out, reread)) = job.rx.try_recv() {
                self.status = format!(
                    "Wrote {} files{}.",
                    out.written,
                    if out.errors.is_empty() {
                        String::new()
                    } else {
                        format!(", {} could not be written", out.errors.len())
                    }
                );
                self.errors = out.errors;
                self.last_undo = (!out.undo.done.is_empty()).then_some(out.undo);
                self.write_job = None;
                self.apply_reread(reread, State::Written);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        if let Some(job) = &self.undo_job {
            if let Ok((errors, left, reread)) = job.rx.try_recv() {
                self.status = if errors.is_empty() {
                    "Undone: the files are as they were.".into()
                } else {
                    format!("Undone, but {} files could not be put back.", errors.len())
                };
                self.errors = errors;
                self.last_undo = (!left.done.is_empty()).then_some(left);
                self.undo_job = None;
                self.apply_reread(reread, State::Looked);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        if let Some((path, rx)) = &self.frames_job {
            match rx.try_recv() {
                Ok(Ok(list)) => {
                    let loaded = list
                        .into_iter()
                        .enumerate()
                        .map(|(i, f)| {
                            let tex = ctx.load_texture(
                                format!("frame-{i}"),
                                f.thumb.clone(),
                                egui::TextureOptions::LINEAR,
                            );
                            (f, tex)
                        })
                        .collect();
                    self.frames = Some((path.clone(), loaded));
                    self.frames_note =
                        "Click a picture to copy it, then paste it into a search site.".into();
                    self.frames_job = None;
                }
                Ok(Err(e)) => {
                    self.frames_note = format!("Could not grab pictures: {e}");
                    self.frames_job = None;
                }
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        if let Some(rx) = &self.tools_job
            && let Ok(r) = rx.try_recv()
        {
            match r {
                Ok(t) => {
                    self.status = format!(
                        "yt-dlp {} is ready.",
                        t.ytdlp_version.clone().unwrap_or_default()
                    );
                    self.tools = t;
                }
                Err(e) => self.status = format!("Could not get yt-dlp: {e}"),
            }
            self.tools_job = None;
        }
    }

    fn get_ytdlp(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let r = tools::download_ytdlp().map(|_| Tools::find());
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.tools_job = Some(rx);
        self.status = "Downloading yt-dlp…".into();
    }

    // -------------------------------------------------------------- updates

    fn start_update_check(&mut self, ctx: &egui::Context, manual: bool) {
        if matches!(self.upd, Upd::Checking { .. } | Upd::Installing { .. }) {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(update::check());
            ctx.request_repaint();
        });
        self.upd = Upd::Checking { manual, rx };
    }

    fn start_update_install(&mut self, ctx: &egui::Context, rel: update::Release) {
        let progress = Arc::new(update::Progress::new());
        let (tx, rx) = channel();
        let (p, m, c) = (progress.clone(), self.upd_method.clone(), ctx.clone());
        let version = rel.version.clone();
        thread::spawn(move || {
            let _ = tx.send(update::install(&rel, &m, &p, true));
            c.request_repaint();
        });
        self.upd = Upd::Installing {
            version,
            progress,
            rx,
        };
    }

    fn poll_update(&mut self, ctx: &egui::Context) {
        match &self.upd {
            Upd::Checking { manual, rx } => match rx.try_recv() {
                Ok(result) => {
                    let manual = *manual;
                    if result.is_ok() {
                        self.saved.last_update_check = now_secs();
                    }
                    self.upd = match result {
                        Ok(Some(rel)) if manual || rel.version != self.saved.skipped_version => {
                            Upd::Available(rel)
                        }
                        Ok(None) if manual => Upd::UpToDate,
                        Err(e) if manual => Upd::Failed(e),
                        _ => Upd::Idle,
                    };
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => self.upd = Upd::Idle,
            },
            Upd::Installing { rx, .. } => match rx.try_recv() {
                Ok(Ok(())) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Ok(Err(e)) => self.upd = Upd::Failed(e),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100))
                }
                Err(_) => self.upd = Upd::Idle,
            },
            _ => {}
        }
    }

    fn update_banner(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut next: Option<Upd> = None;
        let mut install: Option<update::Release> = None;
        ui.add_space(4.0);
        ui.horizontal(|ui| match &self.upd {
            Upd::Checking { manual: true, .. } => {
                ui.spinner();
                ui.label("Checking for updates…");
            }
            Upd::Available(rel) => {
                ui.label(RichText::new(format!("Tagfill {} is available", rel.version)).strong());
                ui.label(RichText::new(format!("(you have {})", update::current_version())).weak());
                if ui.button("What’s New").clicked() {
                    self.show_notes = Some(rel.clone());
                }
                if self.upd_method.automatic() {
                    if ui
                        .button(RichText::new("Update and Restart").strong())
                        .clicked()
                    {
                        install = Some(rel.clone());
                    }
                } else {
                    if let update::Method::Manual(reason) = &self.upd_method {
                        ui.label(RichText::new(reason).weak());
                    }
                    if ui.button("Download…").clicked() {
                        open_path(&rel.page);
                    }
                }
                if ui.button("Skip This Version").clicked() {
                    self.saved.skipped_version = rel.version.clone();
                    next = Some(Upd::Idle);
                }
                if ui.button("Later").clicked() {
                    next = Some(Upd::Idle);
                }
            }
            Upd::Installing {
                version, progress, ..
            } => {
                let done = progress.done.load(Ordering::Relaxed);
                let total = progress.total.load(Ordering::Relaxed);
                ui.label(format!("Updating to Tagfill {version}…"));
                ui.add(
                    egui::ProgressBar::new(if total == 0 {
                        0.0
                    } else {
                        done as f32 / total as f32
                    })
                    .desired_width(240.0)
                    .text(format!("{:.1} MB", done as f64 / 1e6)),
                );
            }
            Upd::UpToDate => {
                ui.label(format!(
                    "Tagfill {} is the latest version.",
                    update::current_version()
                ));
                if ui.button("OK").clicked() {
                    next = Some(Upd::Idle);
                }
            }
            Upd::Failed(e) => {
                ui.label(RichText::new(format!("Update failed: {e}")).color(Color32::LIGHT_RED));
                if ui.button("Try Again").clicked() {
                    next = Some(Upd::Idle);
                    self.start_update_check(&ctx, true);
                }
                if ui.button("Dismiss").clicked() {
                    next = Some(Upd::Idle);
                }
            }
            _ => {}
        });
        ui.add_space(4.0);
        if let Some(rel) = install {
            self.start_update_install(&ctx, rel);
        } else if let Some(n) = next
            && !matches!(self.upd, Upd::Checking { .. })
        {
            self.upd = n;
        }
    }

    // ---------------------------------------------------------------- menus

    fn menu_state(&self) -> MenuState {
        let n = self.writable().len();
        MenuState {
            busy: self.busy(),
            has_folder: Path::new(self.saved.source.trim()).is_dir(),
            can_look_up: self.can_look_up(),
            has_selection: self.selected.is_some(),
            looking: self.looking(),
            write_label: format!("Write {n} File{}", if n == 1 { "" } else { "s" }),
            can_write: !self.busy() && n > 0 && self.tools.ffmpeg.is_some(),
            can_undo: !self.busy() && self.last_undo.is_some(),
            subfolders: self.saved.recursive,
            auto_update: self.saved.auto_update,
            checking: matches!(self.upd, Upd::Checking { .. } | Upd::Installing { .. }),
        }
    }

    fn run(&mut self, ctx: &egui::Context, cmd: Cmd) {
        let s = self.menu_state();
        match cmd {
            Cmd::OpenFolder if !s.busy => {
                if let Some(p) = pick_folder(&self.saved.source) {
                    self.saved.source = p;
                    self.start_scan();
                }
            }
            Cmd::Rescan if !s.busy => self.start_scan(),
            Cmd::Reveal => reveal(Path::new(self.saved.source.trim())),
            Cmd::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Cmd::Find => self.focus_search = true,
            Cmd::ToggleSubfolders if !s.busy => {
                self.saved.recursive = !self.saved.recursive;
                if s.has_folder {
                    self.start_scan();
                }
            }
            Cmd::LookUpAll if s.can_look_up => self.look_up_all(ctx),
            Cmd::LookUpSelected if s.can_look_up => {
                if let Some(i) = self.selected {
                    self.look_up(ctx, vec![(i, Want::Auto)]);
                }
            }
            Cmd::Stop => self.stop(),
            Cmd::Write if s.can_write => self.confirm_write = true,
            Cmd::UndoLastRun if s.can_undo => self.start_undo(),
            Cmd::About => self.show_about = true,
            Cmd::Website => open_path("https://github.com/Antoinenz/tagfill"),
            Cmd::CheckUpdates => self.start_update_check(ctx, true),
            Cmd::ToggleAutoUpdate => self.saved.auto_update = !self.saved.auto_update,
            _ => {}
        }
    }
}

fn pick_folder(start: &str) -> Option<String> {
    let mut d = rfd::FileDialog::new();
    if Path::new(start).is_dir() {
        d = d.set_directory(start);
    }
    d.pick_folder().map(|p| p.to_string_lossy().into_owned())
}

/// Opens a folder in the file manager, or a URL in the browser.
fn open_path(target: &str) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(target).spawn();
}

fn reveal(dir: &Path) {
    if dir.is_dir() {
        open_path(&dir.to_string_lossy());
    }
}

/// Browsers yt-dlp can read cookies from.
const BROWSERS: &[&str] = &[
    "chrome", "firefox", "safari", "edge", "brave", "opera", "vivaldi", "chromium", "whale",
];

fn chosen_changed_since_lookup(before: &[String], now: Option<&Vec<String>>) -> bool {
    let now: &[String] = now.map(|v| v.as_slice()).unwrap_or(&[]);
    let mut a = before.to_vec();
    a.sort_by_key(|n| n.to_lowercase());
    a != now
}

const GREEN: Color32 = Color32::from_rgb(90, 180, 110);
const AMBER: Color32 = Color32::from_rgb(210, 160, 60);
const RED: Color32 = Color32::from_rgb(220, 100, 90);
const BLUE: Color32 = Color32::from_rgb(90, 150, 230);

fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// The "most replayed" graph, with chapter marks and SponsorBlock segments.
fn heatmap_ui(ui: &mut egui::Ui, f: &lookup::Found, chapters: &[Chapter], show_segments: bool) {
    let heat = f.info.heatmap.as_deref().unwrap_or_default();
    let dur = f
        .info
        .duration
        .or_else(|| heat.last().map(|h| h.end_time))
        .unwrap_or(0.0);
    if dur <= 0.0 || (heat.is_empty() && chapters.is_empty()) {
        return;
    }
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 56.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    let x = |t: f64| rect.left() + (t / dur).clamp(0.0, 1.0) as f32 * rect.width();
    if show_segments {
        for s in &f.segments {
            p.rect_filled(
                egui::Rect::from_x_y_ranges(x(s.start)..=x(s.end), rect.y_range()),
                0.0,
                AMBER.gamma_multiply(0.35),
            );
        }
    }
    if !heat.is_empty() {
        let mut pts = vec![egui::pos2(rect.left(), rect.bottom())];
        for h in heat {
            let mid = (h.start_time + h.end_time) / 2.0;
            pts.push(egui::pos2(
                x(mid),
                rect.bottom() - (h.value.clamp(0.0, 1.0) as f32) * (rect.height() - 6.0),
            ));
        }
        pts.push(egui::pos2(rect.right(), rect.bottom()));
        p.add(egui::Shape::line(pts, egui::Stroke::new(1.5, BLUE)));
    }
    for c in chapters.iter().skip(1) {
        let cx = x(c.start);
        p.line_segment(
            [egui::pos2(cx, rect.top()), egui::pos2(cx, rect.bottom())],
            egui::Stroke::new(1.0, ui.visuals().weak_text_color()),
        );
    }
    if let Some(pos) = resp.hover_pos() {
        let t = ((pos.x - rect.left()) / rect.width()) as f64 * dur;
        let ch = chapters
            .iter()
            .rev()
            .find(|c| c.start <= t)
            .map(|c| format!(" · {}", c.title))
            .unwrap_or_default();
        resp.on_hover_text(format!("{}{ch}", fmt_time(t)));
    }
    ui.label(
        RichText::new(if heat.is_empty() {
            "Chapters"
        } else {
            "Most replayed, with chapter marks"
        })
        .small()
        .weak(),
    );
}

impl eframe::App for App {
    /// The native Edit menu's Cut, Copy, Paste and Select All become egui
    /// events here, before the frame, so text boxes handle them as keys.
    #[cfg(target_os = "macos")]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        raw_input.events.extend(self.native_menu.edit_events());
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.saved);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.poll_jobs(ctx);
        self.poll_lookups();
        self.poll_update(ctx);
        if self.filled_with.as_ref() != Some(&self.saved.fill) {
            for it in &mut self.items {
                make_rows(it, &self.saved.fill);
            }
            self.filled_with = Some(self.saved.fill.clone());
        }

        // ------------------------------------------------------------- menus
        let state = self.menu_state();
        #[allow(unused_mut)]
        let mut cmds = menu::shortcuts(ctx, &state);
        #[cfg(target_os = "macos")]
        {
            self.native_menu.sync(&state);
            cmds.extend(self.native_menu.commands());
        }
        #[cfg(not(target_os = "macos"))]
        egui::Panel::top("menu").show(ui, |ui| {
            cmds.extend(menu::menu_bar(ui, &state));
        });
        for c in cmds {
            self.run(ctx, c);
        }
        // Up and down arrows move through the files when no text box has focus.
        if !ctx.egui_wants_keyboard_input() && !self.items.is_empty() {
            let (up, down) = ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::ArrowDown),
                )
            });
            let rows = self.visible_rows();
            if (up || down)
                && !rows.is_empty()
                && let Some(pos) = self
                    .selected
                    .and_then(|s| rows.iter().position(|&r| r == s))
                    .or(Some(0))
            {
                let next = if up {
                    pos.saturating_sub(1)
                } else {
                    (pos + 1).min(rows.len() - 1)
                };
                self.selected = Some(rows[next]);
            }
        }
        let banner = match &self.upd {
            Upd::Idle => false,
            Upd::Checking { manual, .. } => *manual,
            _ => true,
        };
        if banner {
            egui::Panel::top("update").show(ui, |ui| self.update_banner(ui));
        }
        let busy = self.busy();

        // ------------------------------------------------------------ top bar
        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Folder");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.saved.source)
                        .desired_width(ui.available_width() - 300.0)
                        .hint_text("/path/to/downloads"),
                );
                if ui
                    .add_enabled(!busy, egui::Button::new("Choose…"))
                    .clicked()
                    && let Some(p) = pick_folder(&self.saved.source)
                {
                    self.saved.source = p;
                    self.start_scan();
                }
                if ui
                    .add_enabled(
                        !busy,
                        egui::Checkbox::new(&mut self.saved.recursive, "Include subfolders"),
                    )
                    .changed()
                {
                    self.start_scan();
                }
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.add_enabled(!busy, egui::Button::new("Scan")).clicked() || (enter && !busy) {
                    self.start_scan();
                }
            });
            self.tools_ui(ui, ctx);
            ui.add_space(4.0);
        });

        // --------------------------------------------------------- status bar
        egui::Panel::bottom("bottom").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let progress = self
                    .scan
                    .as_ref()
                    .map(|j| (j.done.load(Ordering::Relaxed), j.total))
                    .or_else(|| {
                        self.write_job
                            .as_ref()
                            .map(|j| (j.done.load(Ordering::Relaxed), j.total))
                    })
                    .or_else(|| {
                        self.undo_job
                            .as_ref()
                            .map(|j| (j.done.load(Ordering::Relaxed), j.total))
                    })
                    .or_else(|| {
                        self.looking()
                            .then_some((self.look_done, self.look_total.max(1)))
                    });
                if let Some((d, t)) = progress {
                    ui.add(
                        egui::ProgressBar::new(d as f32 / t.max(1) as f32)
                            .desired_width(200.0)
                            .text(format!("{d}/{t}")),
                    );
                    ctx.request_repaint_after(std::time::Duration::from_millis(150));
                }
                ui.label(&self.status);
                if !self.errors.is_empty() {
                    ui.menu_button(
                        RichText::new(format!("{} problems", self.errors.len())).color(RED),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(300.0)
                                .show(ui, |ui| {
                                    for e in &self.errors {
                                        ui.label(e);
                                    }
                                });
                        },
                    );
                }
            });
            ui.add_space(4.0);
        });

        // ------------------------------------------------------------ options
        egui::Panel::left("options")
            .resizable(true)
            .default_size(270.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.options_ui(ui, ctx, busy));
            });

        // ------------------------------------------------------------- detail
        egui::Panel::right("detail")
            .resizable(true)
            .default_size(460.0)
            .min_size(360.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| self.detail_ui(ui, ctx));
            });

        // -------------------------------------------------------------- files
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Filter…")
                        .desired_width(200.0),
                );
                if std::mem::take(&mut self.focus_search) {
                    search.request_focus();
                }
                ui.separator();
                ui.selectable_value(&mut self.filter, Filter::All, "All");
                ui.selectable_value(&mut self.filter, Filter::Ready, "Ready to write");
                ui.selectable_value(&mut self.filter, Filter::Check, "Needs a look");
            });
            ui.separator();
            if self.items.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(if self.scan.is_some() {
                        "Reading files…"
                    } else {
                        "No media files scanned yet."
                    });
                });
                return;
            }
            self.files_ui(ui);
        });

        self.windows(ctx);
    }
}

impl App {
    fn tools_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            let ok = |ui: &mut egui::Ui, t: &str| {
                ui.label(RichText::new(format!("✔ {t}")).color(GREEN).small());
            };
            match (&self.tools.ytdlp, &self.tools.ytdlp_version) {
                (Some(_), v) => {
                    ok(ui, &format!("yt-dlp {}", v.clone().unwrap_or_default()));
                    if self.tools.ytdlp_is_ours()
                        && ui
                            .add_enabled(
                                self.tools_job.is_none(),
                                egui::Button::new("Update").small(),
                            )
                            .on_hover_text("Download the latest yt-dlp (sites change often)")
                            .clicked()
                    {
                        self.get_ytdlp(ctx);
                    }
                }
                (None, _) => {
                    ui.label(RichText::new("yt-dlp is missing").color(AMBER).small());
                    if ui
                        .add_enabled(
                            self.tools_job.is_none(),
                            egui::Button::new("Download yt-dlp").small(),
                        )
                        .on_hover_text("Puts the official yt-dlp build in Tagfill's own folder")
                        .clicked()
                    {
                        self.get_ytdlp(ctx);
                    }
                }
            }
            if self.tools_job.is_some() {
                ui.spinner();
            }
            ui.separator();
            match (&self.tools.ffmpeg, &self.tools.ffprobe) {
                (Some(_), Some(_)) => ok(ui, "ffmpeg"),
                _ => {
                    ui.label(
                        RichText::new(format!(
                            "ffmpeg is missing: files can be looked up but not written. {}",
                            tools::ffmpeg_hint()
                        ))
                        .color(AMBER)
                        .small(),
                    );
                    if ui.small_button("Check Again").clicked() {
                        self.tools = Tools::find();
                    }
                }
            }
        });
    }

    fn options_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, busy: bool) {
        ui.add_space(6.0);
        let look_label = {
            let n = self.items.iter().filter(|i| i.state == State::New).count();
            if n == 0 {
                "Look Up All".to_string()
            } else {
                format!("Look Up {n} Files")
            }
        };
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.can_look_up(),
                    egui::Button::new(RichText::new(look_label).strong()),
                )
                .clicked()
            {
                self.look_up_all(ctx);
            }
            if self.looking() && ui.button("Stop").clicked() {
                self.stop();
            }
        });
        let n = self.writable().len();
        if ui
            .add_enabled(
                !busy && n > 0 && self.tools.ffmpeg.is_some(),
                egui::Button::new(RichText::new(format!(
                    "Write {n} File{}…",
                    if n == 1 { "" } else { "s" }
                ))),
            )
            .clicked()
        {
            self.confirm_write = true;
        }
        if let Some(u) = &self.last_undo
            && ui
                .add_enabled(
                    !busy,
                    egui::Button::new(format!("Undo last write ({} files)", u.done.len())),
                )
                .clicked()
        {
            self.start_undo();
        }

        ui.add_space(10.0);
        ui.heading("Fill in");
        let f = &mut self.saved.fill;
        for field in Field::ALL {
            let mut on = f.fields.contains(&field);
            if ui.checkbox(&mut on, field.label()).changed() {
                if on {
                    f.fields.push(field);
                } else {
                    f.fields.retain(|x| *x != field);
                }
            }
        }
        ui.checkbox(&mut f.covers, "Cover (the video's thumbnail)");
        ui.add_enabled(
            f.covers,
            egui::Checkbox::new(&mut f.square_audio_covers, "Crop covers square for music"),
        );
        ui.checkbox(&mut f.chapters, "Chapters");
        ui.add_enabled(
            f.chapters,
            egui::Checkbox::new(&mut f.sponsorblock, "Mark sponsor segments as chapters"),
        )
        .on_hover_text("From SponsorBlock, for YouTube videos");
        ui.checkbox(&mut f.info_json, "Save an .info.json next to the file")
            .on_hover_text(
                "Everything yt-dlp knows, including the most-replayed heatmap. \
                 Tagsort and many players read it.",
            );

        ui.add_space(10.0);
        ui.heading("When a file already has a value");
        ui.radio_value(&mut f.replace, false, "Keep it (only fill gaps)");
        ui.radio_value(&mut f.replace, true, "Replace it");

        ui.add_space(10.0);
        ui.heading("Tick automatically");
        let mut pct = (f.auto_accept * 100.0).round() as u32;
        ui.horizontal(|ui| {
            ui.label("Matches at least");
            if ui
                .add(egui::DragValue::new(&mut pct).range(0..=100).suffix("%"))
                .changed()
            {
                f.auto_accept = pct as f32 / 100.0;
            }
            ui.label("sure");
        });
        ui.label(
            RichText::new("Less sure matches are found but left unticked for you to check.")
                .small()
                .weak(),
        );

        ui.add_space(10.0);
        ui.heading("Writing");
        ui.checkbox(
            &mut self.saved.keep_originals,
            "Keep originals so I can undo",
        )
        .on_hover_text(
            "The original stays as a hidden file next to the new one until the next write.",
        );
        ui.checkbox(&mut self.saved.keep_mtime, "Keep modified dates");
        ui.label(
            RichText::new(
                "Files are rewritten with ffmpeg; audio and video are copied, never re-encoded.",
            )
            .small()
            .weak(),
        );

        ui.add_space(10.0);
        ui.heading("Finding videos");
        ui.label(
            RichText::new(
                "YouTube and SoundCloud are searched by name. Other sites need a web \
                 search engine; ids in file names work without one.",
            )
            .small()
            .weak(),
        );
        self.folder_sites_ui(ui, ctx);
        let w = &mut self.saved.web;
        ui.horizontal(|ui| {
            ui.label("Web search:");
            egui::ComboBox::from_id_salt("web-engine")
                .selected_text(match w.engine {
                    Engine::Off => "Off",
                    Engine::Google => "Built-in (Google)",
                    Engine::Brave => "Brave Search",
                    Engine::Searxng => "SearXNG",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut w.engine, Engine::Off, "Off");
                    ui.selectable_value(&mut w.engine, Engine::Google, "Built-in (Google)");
                    ui.selectable_value(&mut w.engine, Engine::Brave, "Brave Search");
                    ui.selectable_value(&mut w.engine, Engine::Searxng, "SearXNG");
                });
        });
        match w.engine {
            Engine::Off => {}
            Engine::Google => {
                let hint = if websearch::builtin_cx().is_some() {
                    "Tagfill's own; or paste a search engine id"
                } else {
                    "paste a Programmable Search Engine id"
                };
                ui.add(
                    egui::TextEdit::singleline(&mut w.google_cx)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(
                            "Google's free Programmable Search, no key needed. Google may \
                             sometimes ask for a break.",
                        )
                        .small()
                        .weak(),
                    );
                    if ui.small_button("Make an id").clicked() {
                        open_path(
                            "https://programmablesearchengine.google.com/controlpanel/create",
                        );
                    }
                });
            }
            Engine::Brave => {
                let hint = if websearch::bundled_key().is_some() {
                    "built-in key; or paste your own"
                } else {
                    "paste your API key"
                };
                ui.add(
                    egui::TextEdit::singleline(&mut w.brave_key)
                        .password(true)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Brave gives free monthly searches.")
                            .small()
                            .weak(),
                    );
                    if ui.small_button("Get a key").clicked() {
                        open_path("https://api-dashboard.search.brave.com/");
                    }
                });
            }
            Engine::Searxng => {
                ui.add(
                    egui::TextEdit::singleline(&mut w.searxng_url)
                        .hint_text("https://searx.example.com")
                        .desired_width(f32::INFINITY),
                );
                ui.label(
                    RichText::new(
                        "Your own SearXNG server, with the json format turned on in settings.yml.",
                    )
                    .small()
                    .weak(),
                );
            }
        }
        if w.engine != Engine::Off && !w.ready() {
            ui.label(
                RichText::new("Not set up yet, so it is not used.")
                    .small()
                    .color(AMBER),
            );
        }

        ui.horizontal(|ui| {
            ui.label("Cookies from:");
            let b = &mut self.saved.cookies_browser;
            egui::ComboBox::from_id_salt("cookies")
                .selected_text(if b.is_empty() { "None" } else { b.as_str() })
                .show_ui(ui, |ui| {
                    ui.selectable_value(b, String::new(), "None");
                    for name in BROWSERS {
                        ui.selectable_value(b, name.to_string(), *name);
                    }
                });
        })
        .response
        .on_hover_text(
            "Instagram, Reddit and some X and Facebook posts only show to signed-in \
             users. yt-dlp can read your browser's cookies to look them up as you. \
             They are only sent to those sites.",
        );
        if self.saved.cookies_browser == "safari" && fetch::safari_cookies_blocked() {
            ui.label(
                RichText::new(fetch::SAFARI_HELP.to_string() + ".")
                    .small()
                    .color(AMBER),
            );
            if ui.button("Open Full Disk Access Settings").clicked() {
                let _ = std::process::Command::new("open")
                    .arg(fetch::FULL_DISK_ACCESS_SETTINGS)
                    .spawn();
            }
        }
    }

    fn visible_rows(&self) -> Vec<usize> {
        let q = self.search.to_lowercase();
        (0..self.items.len())
            .filter(|&i| {
                let it = &self.items[i];
                let ok = match self.filter {
                    Filter::All => true,
                    Filter::Ready => it.state == State::Looked && it.accepted() > 0,
                    Filter::Check => {
                        it.state == State::Looked
                            && it
                                .found()
                                .is_none_or(|f| f.score < self.saved.fill.auto_accept)
                    }
                };
                ok && (q.is_empty()
                    || it.rel.to_lowercase().contains(&q)
                    || it
                        .found()
                        .and_then(|f| f.info.title.as_deref())
                        .is_some_and(|t| t.to_lowercase().contains(&q)))
            })
            .collect()
    }

    fn files_ui(&mut self, ui: &mut egui::Ui) {
        let rows = self.visible_rows();
        let mut clicked = None;
        // Selectable text would take the click, so a click on a file's name
        // did not select its row.
        ui.style_mut().interaction.selectable_labels = false;
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .auto_shrink(false)
            .sense(egui::Sense::click())
            .column(Column::initial(300.0).at_least(80.0).clip(true))
            .column(Column::initial(110.0).at_least(60.0).clip(true))
            .column(Column::initial(56.0).at_least(40.0))
            .column(Column::remainder().at_least(80.0).clip(true))
            .header(22.0, |mut h| {
                for t in ["File", "Status", "Match", "Found"] {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(22.0, rows.len(), |mut row| {
                    let i = rows[row.index()];
                    let it = &self.items[i];
                    row.set_selected(self.selected == Some(i));
                    row.col(|ui| {
                        ui.label(&it.rel).on_hover_text(it.path.to_string_lossy());
                    });
                    row.col(|ui| {
                        let (t, c) = match &it.state {
                            State::New => ("–".to_string(), ui.visuals().weak_text_color()),
                            State::Queued => ("waiting".into(), ui.visuals().weak_text_color()),
                            State::Looking => ("looking…".into(), BLUE),
                            State::Written => ("written".into(), GREEN),
                            State::Looked => match it.found() {
                                None => ("not found".into(), RED),
                                Some(_) if it.rows.is_empty() => {
                                    ("nothing to add".into(), ui.visuals().weak_text_color())
                                }
                                Some(_) => {
                                    let n = it.accepted();
                                    if n > 0 {
                                        (format!("{n} changes"), GREEN)
                                    } else {
                                        ("check".into(), AMBER)
                                    }
                                }
                            },
                        };
                        if it.state == State::Looking {
                            ui.spinner();
                        }
                        ui.label(RichText::new(t).color(c));
                    });
                    row.col(|ui| {
                        if let Some(f) = it.found() {
                            let pct = (f.score * 100.0).round();
                            let c = if f.score >= self.saved.fill.auto_accept {
                                GREEN
                            } else {
                                AMBER
                            };
                            ui.label(RichText::new(format!("{pct}%")).color(c))
                                .on_hover_text(format!("Found by {}", f.via));
                        }
                    });
                    row.col(|ui| {
                        if let Some(f) = it.found() {
                            let t = f.info.title.clone().unwrap_or_default();
                            let by = f.info.uploader().unwrap_or_default();
                            ui.label(format!("{t}  ·  {by}"));
                        } else if let Some(e) = it.outcome.as_ref().and_then(|o| o.error.as_ref()) {
                            ui.label(RichText::new(e).weak());
                        }
                    });
                    if row.response().clicked() {
                        clicked = Some(i);
                    }
                });
            });
        if let Some(i) = clicked {
            self.selected = Some(i);
        }
    }

    fn detail_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(idx) = self.selected.filter(|&i| i < self.items.len()) else {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Select a file to see what was found.").weak());
            });
            return;
        };
        let can_look = self.can_look_up();
        let accept_bar = self.saved.fill.auto_accept;
        let show_segments = self.saved.fill.sponsorblock;
        let only = self.only_sites();
        let mut want: Option<Want> = None;
        let it = &mut self.items[idx];
        ui.add_space(6.0);
        ui.label(RichText::new(&it.rel).strong());
        if let Some(e) = &it.current.error {
            ui.label(RichText::new(format!("Could not read the file: {e}")).color(RED));
        }
        ui.add_space(4.0);

        if let Some(f) = it.outcome.as_ref().and_then(|o| o.found.as_ref()) {
            if it.tex.is_none()
                && let Some(c) = &f.cover
            {
                let (w, h, px) = &c.preview;
                it.tex = Some(ctx.load_texture(
                    format!("cover-{idx}"),
                    egui::ColorImage::from_rgba_unmultiplied([*w as usize, *h as usize], px),
                    Default::default(),
                ));
            }
            ui.horizontal_top(|ui| {
                if let Some(t) = &it.tex {
                    ui.add(
                        egui::Image::new(t)
                            .max_width(170.0)
                            .max_height(130.0)
                            .corner_radius(6.0),
                    );
                }
                ui.vertical(|ui| {
                    let title = f.info.title.clone().unwrap_or_else(|| "(no title)".into());
                    match f.info.url() {
                        Some(u) => {
                            ui.hyperlink_to(RichText::new(title).strong(), u);
                        }
                        None => {
                            ui.label(RichText::new(title).strong());
                        }
                    }
                    if let Some(by) = f.info.uploader() {
                        ui.label(by);
                    }
                    let mut bits = Vec::new();
                    if let Some(d) = f.info.date() {
                        bits.push(d);
                    }
                    if let Some(d) = f.info.duration {
                        bits.push(fmt_time(d));
                    }
                    if let Some(v) = f.info.view_count {
                        bits.push(format!("{} views", group_digits(v)));
                    }
                    ui.label(RichText::new(bits.join(" · ")).weak());
                    let c = if f.score >= accept_bar { GREEN } else { AMBER };
                    ui.label(
                        RichText::new(format!(
                            "{}% sure · found by {}",
                            (f.score * 100.0).round(),
                            f.via
                        ))
                        .color(c),
                    );
                    if let (Some(a), Some(b)) = (it.current.duration, f.info.duration)
                        && (a - b).abs() > 5.0
                    {
                        ui.label(
                            RichText::new(format!(
                                "The file is {} long, the video {}",
                                fmt_time(a),
                                fmt_time(b)
                            ))
                            .color(AMBER),
                        );
                    }
                    if let Some(e) = &f.cover_error {
                        ui.label(RichText::new(format!("No cover: {e}")).weak());
                    }
                });
            });
            ui.add_space(6.0);
            heatmap_ui(ui, f, &it.chapters, show_segments);
            ui.add_space(6.0);

            if it.rows.is_empty() {
                ui.label(RichText::new("The file already has everything that was found.").weak());
            } else {
                ui.horizontal(|ui| {
                    ui.strong("Changes");
                    if ui.small_button("Tick All").clicked() {
                        it.rows.iter_mut().for_each(|r| r.accept = true);
                    }
                    if ui.small_button("Untick All").clicked() {
                        it.rows.iter_mut().for_each(|r| r.accept = false);
                    }
                });
                egui::Grid::new(("rows", idx))
                    .num_columns(3)
                    .striped(true)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        for r in &mut it.rows {
                            ui.checkbox(&mut r.accept, r.what.label());
                            let cur = if r.current.is_empty() {
                                RichText::new("empty").weak().italics()
                            } else {
                                RichText::new(short(&r.current, 40)).weak().strikethrough()
                            };
                            ui.label(cur).on_hover_text(&r.current);
                            ui.label(short(&r.new, 60)).on_hover_text(&r.new);
                            ui.end_row();
                        }
                    });
            }
            if !it.chapters.is_empty() {
                egui::CollapsingHeader::new(format!("Chapters ({})", it.chapters.len()))
                    .id_salt(("ch", idx))
                    .show(ui, |ui| {
                        for c in &it.chapters {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(fmt_time(c.start)).monospace().weak());
                                ui.label(&c.title);
                            });
                        }
                    });
            }
            if let Some(d) = f.info.description.as_deref().filter(|d| !d.is_empty()) {
                egui::CollapsingHeader::new("Description")
                    .id_salt(("desc", idx))
                    .show(ui, |ui| {
                        ui.label(d);
                    });
            }
        } else if let Some(o) = &it.outcome {
            ui.label(
                RichText::new(o.error.clone().unwrap_or_else(|| "Not found".into())).color(RED),
            );
        } else if it.state == State::New {
            ui.label(RichText::new("Not looked up yet.").weak());
            let clue = identify::clue(&it.path, &it.current, &only);
            ui.label(
                RichText::new(match clue {
                    identify::Clue::Url { url, via } => format!("Will use the {via}: {url}"),
                    identify::Clue::Search(q) => format!("Will search for “{q}”"),
                    identify::Clue::Guesses { guesses, query } => {
                        let sites: Vec<&str> = guesses.iter().map(|g| g.site).collect();
                        format!(
                            "Will try the id in the name on {}, then search for “{query}”",
                            sites.join(", ")
                        )
                    }
                })
                .small()
                .weak(),
            );
        }

        // Other candidates from the search.
        if let Some(o) = &it.outcome
            && !o.hits.is_empty()
        {
            ui.add_space(8.0);
            ui.strong(if o.query.is_empty() {
                "Other results".to_string()
            } else {
                format!("Results for “{}”", o.query)
            });
            let chosen = it.found().and_then(|f| f.info.url()).map(String::from);
            for (h, s) in &o.hits {
                ui.horizontal(|ui| {
                    let is_chosen = chosen.as_deref().is_some_and(|c| c.contains(&h.id));
                    if ui
                        .add_enabled(can_look && !is_chosen, egui::Button::new("Use").small())
                        .clicked()
                    {
                        want = Some(Want::Url(h.url.clone()));
                    }
                    ui.label(RichText::new(format!("{:>3}%", (s * 100.0).round())).monospace());
                    let mut t = h.title.clone();
                    if let Some(site) = h.site.filter(|s| *s != "YouTube") {
                        t = format!("{site}: {t}");
                    }
                    if let Some(c) = &h.channel {
                        t.push_str(&format!(" · {c}"));
                    }
                    if let Some(d) = h.duration {
                        t.push_str(&format!(" · {}", fmt_time(d)));
                    }
                    let l = if is_chosen {
                        RichText::new(t).strong()
                    } else {
                        RichText::new(t)
                    };
                    ui.label(l);
                });
            }
        }

        ui.add_space(8.0);
        ui.separator();
        ui.label("Not right? Search for other words, or paste the video's link:");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut self.find_text)
                .hint_text("words or https://…")
                .desired_width(f32::INFINITY),
        );
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            let t = self.find_text.trim().to_string();
            if (ui
                .add_enabled(can_look && !t.is_empty(), egui::Button::new("Search"))
                .clicked()
                || (enter && can_look && !t.is_empty()))
                && want.is_none()
            {
                want = Some(if t.starts_with("http://") || t.starts_with("https://") {
                    Want::Url(t)
                } else {
                    Want::Search(t)
                });
            }
            if ui
                .add_enabled(can_look, egui::Button::new("Look Up Again"))
                .clicked()
            {
                want = Some(Want::Auto);
            }
        });
        if let Some(w) = want {
            self.find_text.clear();
            self.look_up(ctx, vec![(idx, w)]);
        }
        self.picture_search_ui(ui, ctx, idx);
    }

    /// "Files in this folder came from": sites that restrict every lookup in it.
    fn folder_sites_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let key = self.folder_key();
        if key.is_empty() {
            return;
        }
        let mut chosen = self
            .saved
            .folder_sites
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let before = chosen.clone();
        ui.label("Files in this folder came from:");
        let summary = match chosen.len() {
            0 => "Any site".to_string(),
            1..=3 => chosen.join(", "),
            n => format!("{n} sites"),
        };
        // Stays open while typing in the filter and ticking sites.
        let config = egui::containers::menu::MenuConfig::new()
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let (button, _) = egui::containers::menu::MenuButton::new(format!("{summary} ⏷"))
            .config(config)
            .ui(ui, |ui| {
                ui.set_min_width(220.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.site_filter)
                        .hint_text("Filter sites…")
                        .desired_width(f32::INFINITY),
                );
                if ui
                    .add_enabled(!chosen.is_empty(), egui::Button::new("Any site"))
                    .clicked()
                {
                    chosen.clear();
                }
                ui.separator();
                let q = self.site_filter.to_lowercase();
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for name in sites::names() {
                            if !q.is_empty() && !name.to_lowercase().contains(&q) {
                                continue;
                            }
                            let mut on = chosen.iter().any(|c| c == name);
                            if ui.checkbox(&mut on, name).changed() {
                                if on {
                                    chosen.push(name.to_string());
                                } else {
                                    chosen.retain(|c| c != name);
                                }
                            }
                        }
                    });
            });
        button.on_hover_text(
            "Only these sites are tried for every file in this folder: ids in file \
             names, and searches. Plain ids like Reddit's count once a site is chosen.",
        );
        if chosen != before {
            chosen.sort_by_key(|n| n.to_lowercase());
            if chosen.is_empty() {
                self.saved.folder_sites.remove(&key);
            } else {
                self.saved.folder_sites.insert(key, chosen);
            }
        }
        let looked: Vec<usize> = (0..self.items.len())
            .filter(|&i| self.items[i].state == State::Looked)
            .collect();
        if chosen_changed_since_lookup(&before, self.saved.folder_sites.get(&self.folder_key()))
            && !looked.is_empty()
        {
            self.sites_dirty = true;
        }
        if self.sites_dirty
            && !looked.is_empty()
            && ui
                .add_enabled(
                    self.can_look_up(),
                    egui::Button::new("Look Up Everything Again"),
                )
                .on_hover_text("Look up the files already looked up, with these sites")
                .clicked()
        {
            self.sites_dirty = false;
            self.look_up(ctx, looked.into_iter().map(|i| (i, Want::Auto)).collect());
        }
        ui.add_space(4.0);
    }

    /// Stills from the video to drop into a reverse image search.
    fn picture_search_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, idx: usize) {
        let it = &self.items[idx];
        let is_video = probe::VIDEO.contains(&probe::ext_of(&it.path).as_str())
            && it.current.video_streams > 0;
        if !is_video {
            return;
        }
        let path = it.path.clone();
        let duration = it.current.duration.unwrap_or(0.0);
        ui.add_space(10.0);
        egui::CollapsingHeader::new("Search by picture")
            .id_salt(("picture-search", &path))
            .default_open(it.found().is_none() && it.state == State::Looked)
            .show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "No name or id to go on? Grab a few pictures from the video, paste one \
                         into a reverse image search, and paste the link you find above.",
                    )
                    .small()
                    .weak(),
                );
                let grabbing = self.frames_job.as_ref().is_some_and(|(p, _)| *p == path);
                let ffmpeg = self.tools.ffmpeg.clone();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            ffmpeg.is_some() && !grabbing,
                            egui::Button::new(if grabbing {
                                "Grabbing…"
                            } else {
                                "Grab Pictures"
                            }),
                        )
                        .clicked()
                        && let Some(ff) = ffmpeg
                    {
                        let (tx, rx) = channel();
                        let (p, c) = (path.clone(), ctx.clone());
                        thread::spawn(move || {
                            let _ = tx.send(frames::grab(&ff, &p, duration));
                            c.request_repaint();
                        });
                        self.frames_job = Some((path.clone(), rx));
                        self.frames = None;
                        self.frames_note.clear();
                    }
                    for (name, url) in frames::ENGINES {
                        if ui.button(*name).on_hover_text(*url).clicked() {
                            open_path(url);
                        }
                    }
                });
                let mine = self.frames.as_ref().filter(|(p, _)| *p == path);
                if let Some((_, list)) = mine {
                    let mut copy = None;
                    ui.horizontal_wrapped(|ui| {
                        for (f, tex) in list {
                            let size = tex.resolution_vec2();
                            let scale = 150.0 / size.x.max(1.0);
                            let r = ui
                                .add(
                                    egui::Image::new((tex.id(), size * scale))
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text(format!("At {}. Click to copy.", fmt_time(f.at)));
                            if r.clicked() {
                                copy = Some(f.path.clone());
                            }
                        }
                    });
                    let folder = frames::folder_of(&list.iter().map(|x| &x.0).collect::<Vec<_>>());
                    if ui.small_button("Show in folder").clicked()
                        && let Some(d) = folder
                    {
                        reveal(&d);
                    }
                    if let Some(p) = copy {
                        match frames::full(&p) {
                            Ok(img) => {
                                ctx.copy_image(img);
                                self.frames_note =
                                    "Copied. Open a search site and paste it in.".into();
                            }
                            Err(e) => self.frames_note = format!("Could not copy: {e}"),
                        }
                    }
                }
                if !self.frames_note.is_empty() && (mine.is_some() || self.frames_job.is_none()) {
                    ui.label(RichText::new(&self.frames_note).small());
                }
            });
    }

    fn windows(&mut self, ctx: &egui::Context) {
        if let Some(rel) = self.show_notes.clone() {
            let mut open = true;
            egui::Window::new(format!("What’s New in Tagfill {}", rel.version))
                .open(&mut open)
                .collapsible(false)
                .default_width(520.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .show(ui, |ui| {
                            ui.label(if rel.notes.is_empty() {
                                "No release notes."
                            } else {
                                &rel.notes
                            });
                        });
                    if ui.link("Open the release page").clicked() {
                        open_path(&rel.page);
                    }
                });
            if !open {
                self.show_notes = None;
            }
        }

        if self.show_about {
            egui::Window::new("About Tagfill")
                .open(&mut self.show_about)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!(
                            "../assets/icon-256.png"
                        )) {
                            let tex = ctx.load_texture(
                                "about-icon",
                                egui::ColorImage::from_rgba_unmultiplied(
                                    [icon.width as usize, icon.height as usize],
                                    &icon.rgba,
                                ),
                                Default::default(),
                            );
                            ui.add(egui::Image::new(&tex).max_width(96.0));
                        }
                        ui.heading("Tagfill");
                        ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                        ui.label(RichText::new("© 2026 Antoine Rossi · MIT License").weak());
                        ui.label(
                            RichText::new("Looks things up with yt-dlp and SponsorBlock.")
                                .small()
                                .weak(),
                        );
                    });
                });
        }

        if self.confirm_write {
            let n = self.writable().len();
            let forget = self
                .last_undo
                .as_ref()
                .is_some_and(|u| u.done.iter().any(|d| d.backup.is_some()));
            egui::Window::new("Write changes")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!("Write the ticked changes into {n} files?"));
                    if self.saved.keep_originals {
                        ui.label(
                            RichText::new("The originals are kept, so you can undo this.").weak(),
                        );
                    } else {
                        ui.label(
                            RichText::new("Originals are not kept: this cannot be undone.")
                                .color(AMBER),
                        );
                    }
                    if forget {
                        ui.label(
                            RichText::new(
                                "The originals kept from the last write will be deleted.",
                            )
                            .weak(),
                        );
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Write").clicked() {
                            self.confirm_write = false;
                            self.start_write();
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_write = false;
                        }
                    });
                });
        }
    }
}

fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
