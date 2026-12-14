//! Menus. On macOS: the native menu bar (muda). On Windows and Linux: a menu
//! bar at the top of the window (egui), with Ctrl shortcuts.

use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(target_os = "macos", allow(dead_code))] // About comes from the native menu there
pub enum Cmd {
    OpenFolder,
    Rescan,
    Reveal,
    Close,
    Find,
    ToggleSubfolders,
    LookUpAll,
    LookUpSelected,
    Stop,
    Write,
    UndoLastRun,
    About,
    Website,
    CheckUpdates,
    ToggleAutoUpdate,
}

/// What the menus need to know to enable, tick and label their items.
#[derive(Clone, PartialEq, Default)]
pub struct MenuState {
    pub busy: bool,
    pub has_folder: bool,
    pub can_look_up: bool,
    pub has_selection: bool,
    pub looking: bool,
    pub write_label: String,
    pub can_write: bool,
    pub can_undo: bool,
    pub subfolders: bool,
    pub auto_update: bool,
    pub checking: bool,
}

pub const REVEAL_LABEL: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else if cfg!(windows) {
    "Show in Explorer"
} else {
    "Open in File Manager"
};

// ------------------------------------------------------------------ macOS

#[cfg(target_os = "macos")]
pub use native::NativeMenu;

#[cfg(target_os = "macos")]
mod native {
    use super::{Cmd, MenuState, REVEAL_LABEL, egui};
    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{
        AboutMetadata, CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem,
        Submenu,
    };
    use std::sync::mpsc::{Receiver, channel};

    #[derive(Clone, Copy)]
    enum Edit {
        Cut,
        Copy,
        Paste,
        SelectAll,
    }

    impl Edit {
        fn event(self) -> Option<egui::Event> {
            Some(match self {
                Edit::Cut => egui::Event::Cut,
                Edit::Copy => egui::Event::Copy,
                Edit::Paste => egui::Event::Paste(
                    arboard::Clipboard::new()
                        .and_then(|mut c| c.get_text())
                        .ok()
                        .filter(|t| !t.is_empty())?,
                ),
                Edit::SelectAll => egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
            })
        }
    }

    pub struct NativeMenu {
        _menu: Menu,
        ids: Vec<(MenuId, Cmd)>,
        edit: Vec<(MenuId, Edit)>,
        /// Commands that arrived while `edit_events` drained the channel.
        queued: Vec<MenuId>,
        rx: Receiver<MenuId>,
        state: Option<MenuState>,
        open: MenuItem,
        rescan: MenuItem,
        reveal: MenuItem,
        subfolders: CheckMenuItem,
        look_all: MenuItem,
        look_one: MenuItem,
        stop: MenuItem,
        write: MenuItem,
        undo: MenuItem,
        check_updates: MenuItem,
        auto_update: CheckMenuItem,
    }

    fn acc(mods: Modifiers, code: Code) -> Option<Accelerator> {
        Some(Accelerator::new(mods, code))
    }

    impl NativeMenu {
        /// Builds the menu bar. Call once, on the main thread, after the app has launched.
        pub fn install(ctx: &eframe::egui::Context) -> Self {
            let cmd = Modifiers::META;
            let shift_cmd = Modifiers::META | Modifiers::SHIFT;

            let open = MenuItem::new("Open Folder…", true, acc(cmd, Code::KeyO));
            let rescan = MenuItem::new("Rescan", true, acc(cmd, Code::KeyR));
            let reveal = MenuItem::new(REVEAL_LABEL, true, acc(shift_cmd, Code::KeyR));
            let close = MenuItem::new("Close Window", true, acc(cmd, Code::KeyW));
            let quit = MenuItem::new("Quit Tagfill", true, acc(cmd, Code::KeyQ));
            let find = MenuItem::new("Find…", true, acc(cmd, Code::KeyF));
            // Not muda's predefined items: those send copy: and friends to the
            // window's view, which ignores them, and they take the keys away
            // from egui. These hand egui the matching events instead.
            let cut = MenuItem::new("Cut", true, acc(cmd, Code::KeyX));
            let copy = MenuItem::new("Copy", true, acc(cmd, Code::KeyC));
            let paste = MenuItem::new("Paste", true, acc(cmd, Code::KeyV));
            let select_all = MenuItem::new("Select All", true, acc(cmd, Code::KeyA));
            let subfolders = CheckMenuItem::new("Include Subfolders", true, false, None);
            let look_all = MenuItem::new("Look Up All", false, acc(cmd, Code::KeyL));
            let look_one = MenuItem::new("Look Up Selected", false, acc(shift_cmd, Code::KeyL));
            let stop = MenuItem::new("Stop Looking Up", false, acc(cmd, Code::Period));
            let write = MenuItem::new("Write Changes…", false, acc(cmd, Code::Enter));
            let undo = MenuItem::new("Undo Last Write", false, None);
            let website = MenuItem::new("Tagfill on GitHub", true, None);
            let check_updates = MenuItem::new("Check for Updates…", true, None);
            let auto_update =
                CheckMenuItem::new("Check for Updates Automatically", true, true, None);

            let about = PredefinedMenuItem::about(
                Some("About Tagfill"),
                Some(AboutMetadata {
                    name: Some("Tagfill".into()),
                    version: Some(env!("CARGO_PKG_VERSION").into()),
                    copyright: Some("© 2026 Antoine Rossi".into()),
                    ..Default::default()
                }),
            );
            let sep = PredefinedMenuItem::separator;

            let app_menu = Submenu::with_items(
                "Tagfill",
                true,
                &[
                    &about,
                    &check_updates,
                    &auto_update,
                    &sep(),
                    &PredefinedMenuItem::services(None),
                    &sep(),
                    &PredefinedMenuItem::hide(Some("Hide Tagfill")),
                    &PredefinedMenuItem::hide_others(None),
                    &PredefinedMenuItem::show_all(None),
                    &sep(),
                    &quit,
                ],
            )
            .unwrap();
            let file_menu = Submenu::with_items(
                "File",
                true,
                &[&open, &rescan, &sep(), &reveal, &sep(), &close],
            )
            .unwrap();
            let edit_menu = Submenu::with_items(
                "Edit",
                true,
                &[&cut, &copy, &paste, &select_all, &sep(), &find],
            )
            .unwrap();
            let view_menu = Submenu::with_items(
                "View",
                true,
                &[&subfolders, &sep(), &PredefinedMenuItem::fullscreen(None)],
            )
            .unwrap();
            let meta_menu = Submenu::with_items(
                "Metadata",
                true,
                &[&look_all, &look_one, &stop, &sep(), &write, &sep(), &undo],
            )
            .unwrap();
            let window_menu = Submenu::with_items(
                "Window",
                true,
                &[
                    &PredefinedMenuItem::minimize(None),
                    &PredefinedMenuItem::maximize(Some("Zoom")),
                    &sep(),
                    &PredefinedMenuItem::bring_all_to_front(None),
                ],
            )
            .unwrap();
            let help_menu = Submenu::with_items("Help", true, &[&website]).unwrap();

            let menu = Menu::with_items(&[
                &app_menu,
                &file_menu,
                &edit_menu,
                &view_menu,
                &meta_menu,
                &window_menu,
                &help_menu,
            ])
            .unwrap();
            menu.init_for_nsapp();
            window_menu.set_as_windows_menu_for_nsapp();
            help_menu.set_as_help_menu_for_nsapp();

            let (tx, rx) = channel();
            let ctx = ctx.clone();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
                let _ = tx.send(e.id);
                ctx.request_repaint();
            })));

            let ids = vec![
                (open.id().clone(), Cmd::OpenFolder),
                (rescan.id().clone(), Cmd::Rescan),
                (reveal.id().clone(), Cmd::Reveal),
                (close.id().clone(), Cmd::Close),
                // Quit closes the window like Close does, so settings are saved.
                (quit.id().clone(), Cmd::Close),
                (find.id().clone(), Cmd::Find),
                (subfolders.id().clone(), Cmd::ToggleSubfolders),
                (look_all.id().clone(), Cmd::LookUpAll),
                (look_one.id().clone(), Cmd::LookUpSelected),
                (stop.id().clone(), Cmd::Stop),
                (write.id().clone(), Cmd::Write),
                (undo.id().clone(), Cmd::UndoLastRun),
                (website.id().clone(), Cmd::Website),
                (check_updates.id().clone(), Cmd::CheckUpdates),
                (auto_update.id().clone(), Cmd::ToggleAutoUpdate),
            ];
            let edit = vec![
                (cut.id().clone(), Edit::Cut),
                (copy.id().clone(), Edit::Copy),
                (paste.id().clone(), Edit::Paste),
                (select_all.id().clone(), Edit::SelectAll),
            ];
            NativeMenu {
                _menu: menu,
                ids,
                edit,
                queued: Vec::new(),
                rx,
                state: None,
                open,
                rescan,
                reveal,
                subfolders,
                look_all,
                look_one,
                stop,
                write,
                undo,
                check_updates,
                auto_update,
            }
        }

        /// Text-editing events for the Edit menu items chosen since the last
        /// frame. Call before the frame runs (eframe's `raw_input_hook`), so text
        /// boxes see them like key presses; other commands wait for `commands`.
        pub fn edit_events(&mut self) -> Vec<egui::Event> {
            let mut out = Vec::new();
            for id in self.rx.try_iter() {
                match self.edit.iter().find(|(i, _)| *i == id) {
                    Some((_, e)) => out.extend(e.event()),
                    None => self.queued.push(id),
                }
            }
            out
        }

        /// Menu commands chosen since the last frame.
        pub fn commands(&mut self) -> Vec<Cmd> {
            let mut ids = std::mem::take(&mut self.queued);
            ids.extend(self.rx.try_iter());
            ids.into_iter()
                .filter_map(|id| self.ids.iter().find(|(i, _)| *i == id).map(|(_, c)| *c))
                .collect()
        }

        /// Brings items' enabled, ticked and label state up to date (only when it changed).
        pub fn sync(&mut self, s: &MenuState) {
            if self.state.as_ref() == Some(s) {
                return;
            }
            self.open.set_enabled(!s.busy);
            self.rescan.set_enabled(!s.busy && s.has_folder);
            self.reveal.set_enabled(s.has_folder);
            self.subfolders.set_checked(s.subfolders);
            self.subfolders.set_enabled(!s.busy);
            self.look_all.set_enabled(s.can_look_up);
            self.look_one.set_enabled(s.can_look_up && s.has_selection);
            self.stop.set_enabled(s.looking);
            self.write.set_text(format!("{}…", s.write_label));
            self.write.set_enabled(s.can_write);
            self.undo.set_enabled(s.can_undo);
            self.check_updates.set_enabled(!s.checking);
            self.auto_update.set_checked(s.auto_update);
            self.state = Some(s.clone());
        }
    }
}

// --------------------------------------------------------- Windows / Linux

/// Ctrl shortcuts for the in-window menu (macOS gets them from the native menu).
#[cfg(not(target_os = "macos"))]
pub fn shortcuts(ctx: &egui::Context, s: &MenuState) -> Vec<Cmd> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    let ctrl = Modifiers::COMMAND;
    let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let table = [
        (ctrl_shift, Key::R, Cmd::Reveal, s.has_folder),
        (
            ctrl_shift,
            Key::L,
            Cmd::LookUpSelected,
            s.can_look_up && s.has_selection,
        ),
        (ctrl, Key::O, Cmd::OpenFolder, !s.busy),
        (ctrl, Key::R, Cmd::Rescan, !s.busy && s.has_folder),
        (ctrl, Key::W, Cmd::Close, true),
        (ctrl, Key::F, Cmd::Find, true),
        (ctrl, Key::L, Cmd::LookUpAll, s.can_look_up),
        (ctrl, Key::Period, Cmd::Stop, s.looking),
        (ctrl, Key::Enter, Cmd::Write, s.can_write),
    ];
    ctx.input_mut(|i| {
        table
            .iter()
            .filter(|(m, k, _, on)| *on && i.consume_shortcut(&KeyboardShortcut::new(*m, *k)))
            .map(|(_, _, c, _)| *c)
            .collect()
    })
}

#[cfg(target_os = "macos")]
pub fn shortcuts(_ctx: &egui::Context, _s: &MenuState) -> Vec<Cmd> {
    Vec::new()
}

/// The in-window menu bar for Windows and Linux.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn menu_bar(ui: &mut egui::Ui, s: &MenuState) -> Vec<Cmd> {
    let mut out = Vec::new();
    let mut item = |ui: &mut egui::Ui, label: &str, shortcut: &str, enabled: bool, cmd: Cmd| {
        let mut b = egui::Button::new(label);
        if !shortcut.is_empty() {
            b = b.shortcut_text(shortcut);
        }
        if ui.add_enabled(enabled, b).clicked() {
            out.push(cmd);
            ui.close();
        }
    };
    let tick = |on: bool, t: &str| {
        if on {
            format!("✔ {t}")
        } else {
            format!("    {t}")
        }
    };
    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button("File", |ui| {
            item(ui, "Open Folder…", "Ctrl+O", !s.busy, Cmd::OpenFolder);
            item(ui, "Rescan", "Ctrl+R", !s.busy && s.has_folder, Cmd::Rescan);
            ui.separator();
            item(ui, REVEAL_LABEL, "Ctrl+Shift+R", s.has_folder, Cmd::Reveal);
            ui.separator();
            item(ui, "Exit", "Ctrl+W", true, Cmd::Close);
        });
        ui.menu_button("View", |ui| {
            item(ui, "    Find…", "Ctrl+F", true, Cmd::Find);
            item(
                ui,
                &tick(s.subfolders, "Include Subfolders"),
                "",
                !s.busy,
                Cmd::ToggleSubfolders,
            );
        });
        ui.menu_button("Metadata", |ui| {
            item(ui, "Look Up All", "Ctrl+L", s.can_look_up, Cmd::LookUpAll);
            item(
                ui,
                "Look Up Selected",
                "Ctrl+Shift+L",
                s.can_look_up && s.has_selection,
                Cmd::LookUpSelected,
            );
            item(ui, "Stop Looking Up", "Ctrl+.", s.looking, Cmd::Stop);
            ui.separator();
            item(
                ui,
                &format!("{}…", s.write_label),
                "Ctrl+Enter",
                s.can_write,
                Cmd::Write,
            );
            ui.separator();
            item(ui, "Undo Last Write", "", s.can_undo, Cmd::UndoLastRun);
        });
        ui.menu_button("Help", |ui| {
            item(ui, "Tagfill on GitHub", "", true, Cmd::Website);
            ui.separator();
            item(ui, "Check for Updates…", "", !s.checking, Cmd::CheckUpdates);
            item(
                ui,
                &tick(s.auto_update, "Check Automatically"),
                "",
                true,
                Cmd::ToggleAutoUpdate,
            );
            ui.separator();
            item(ui, "About Tagfill", "", true, Cmd::About);
        });
    });
    out
}
