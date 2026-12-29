//! Build with the same sources and pipeline as Play, then deploy over USB.
use super::*;
use std::path::PathBuf;
use std::sync::mpsc;

mod adb;

#[derive(Default)]
pub(super) struct Quest {
    pub(super) apk: Option<PathBuf>,
    adb: Option<PathBuf>,
    apk_only: bool,
    worker: Option<mpsc::Receiver<Message>>,
    status: String,
    failed: bool,
}

enum Message {
    Stage(String),
    Done(anyhow::Result<String>),
}

impl Quest {
    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub(super) fn poll(&mut self) {
        while let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok(Message::Stage(s)) => self.status = s,
                Err(mpsc::TryRecvError::Empty) => return,
                result => {
                    let result = match result {
                        Ok(Message::Done(r)) => r,
                        _ => Err(anyhow::anyhow!("USB worker stopped unexpectedly")),
                    };
                    self.failed = result.is_err();
                    self.status = result.unwrap_or_else(|e| format!("{e:#}"));
                    self.worker = None;
                }
            }
        }
    }

    fn start(&mut self, install: bool, pack: PathBuf, wake: Arc<dyn Fn() + Send + Sync>) {
        let adb = self.adb.clone().unwrap_or_else(|| "adb".into());
        let apk = if install { self.apk.clone() } else { None };
        let pack = (install && !self.apk_only).then_some(pack);
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        self.status = "Checking USB connection...".into();
        self.failed = false;
        std::thread::spawn(move || {
            let result = adb::deploy(
                |args| adb::run(&adb, args),
                apk.as_deref(),
                pack.as_deref(),
                |stage| {
                    let _ = tx.send(Message::Stage(stage.into()));
                    wake();
                },
            );
            let _ = tx.send(Message::Done(result));
            wake();
        });
    }
}

impl LauncherApp {
    pub(super) fn draw_quest_page(&mut self, ui: &mut egui::Ui, building: bool, updating: bool) {
        let pack = self.paths.game_out.with_file_name(pak::PAK_NAME);
        let ready = self.game_ready && self.freshness.playable() && pack.is_file();
        let idle = !building && !updating && !self.quest.busy() && !self.clearing_cache;
        let size = Vec2::new(158., 34.);
        egui::ScrollArea::vertical().show(ui, |ui| {
            page_title(
                ui,
                "Quest 3",
                "Use a matching OpenBF VR APK. Close the game on Quest before installing.",
            );
            card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 7.;
                line(ui, "1   Game data", 17., TEXT_PRIMARY);
                ui.label(
                    "Find your Steam, GOG, EA or retail games. Battlefront II (2005) is required. \
                    Battlefront (2004) adds maps.",
                );
                ui.add_space(2.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    if flat_button(ui, "Find PC installs", size, idle && !self.scanning_sources) {
                        self.find_pc_installs();
                    }
                    if flat_button(ui, "Game files", size, idle) {
                        self.page = Page::GameFiles;
                    }
                    if primary_button(
                        ui,
                        if ready { "Rebuild data" } else { "Build data" },
                        size,
                        idle && self.sources_ok()
                            && self.can_build
                            && !self.scanning_sources
                            && !self.macos_unwritable,
                    ) {
                        self.start_build();
                    }
                });
                if self.scanning_sources {
                    ui.label("Checking game files...");
                } else if self.config.bf2.has_any() {
                    self.draw_selection_summary(ui);
                } else if !ready {
                    ui.label(
                        "If the search misses your games, open Game files and choose Add folder.",
                    );
                }
                if building
                    || self
                        .last_build
                        .as_ref()
                        .is_some_and(|s| !matches!(s.outcome, Some(BuildOutcome::Succeeded)))
                {
                    self.draw_build_progress(ui);
                }
                if ready && !building {
                    ui.label(format!("Ready: {}", pack.display()));
                } else if !building && self.config.bf2.has_any() {
                    ui.label("Build data before the first installation.");
                }
            });
            ui.add_space(10.);
            card_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 7.;
                line(ui, "2   USB installation", 17., TEXT_PRIMARY);
                ui.label("Enable developer mode, connect one Quest 3 and accept USB debugging.");
                ui.hyperlink_to(
                    "Download Android Platform-Tools for adb",
                    "https://developer.android.com/tools/releases/platform-tools",
                );
                ui.add_space(2.);
                let q = &mut self.quest;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    if flat_button(ui, "Choose adb", size, idle) {
                        if let Some(p) = rfd::FileDialog::new()
                            .set_title("Select adb or adb.exe")
                            .pick_file()
                        {
                            if p.file_name()
                                == Some(std::ffi::OsStr::new(&format!(
                                    "adb{}",
                                    std::env::consts::EXE_SUFFIX
                                )))
                            {
                                q.adb = Some(p);
                                q.status.clear();
                            } else {
                                q.failed = true;
                                q.status = "Select adb from Android SDK Platform-Tools.".into();
                            }
                        }
                    }
                    if flat_button(ui, "Check USB", size, idle) {
                        q.start(false, pack.clone(), self.wake.clone());
                    }
                    if flat_button(ui, "Choose APK", size, idle) {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("OpenBF VR", &["apk"])
                            .pick_file()
                        {
                            q.apk = Some(p);
                            q.status.clear();
                        }
                    }
                });
                if let Some(p) = &q.adb {
                    ui.label(format!("ADB: {}", p.display()));
                }
                if let Some(p) = &q.apk {
                    ui.label(format!("APK: {}", p.display()));
                }
                ui.add_enabled(
                    idle,
                    egui::Checkbox::new(
                        &mut q.apk_only,
                        "Update APK only (keep existing Quest data)",
                    ),
                );
                if !q.apk_only {
                    ui.label(
                        "Installation replaces openbf.pak after verification. Saves are kept.",
                    );
                }
                ui.add_space(2.);
                if primary_button(
                    ui,
                    if q.apk_only {
                        "Install APK only"
                    } else {
                        "Install on Quest 3"
                    },
                    Vec2::new(208., 42.),
                    idle && (ready || q.apk_only) && q.apk.as_ref().is_some_and(|p| p.is_file()),
                ) {
                    q.start(true, pack, self.wake.clone());
                }
                if q.busy() {
                    ui.spinner();
                }
                if !q.status.is_empty() {
                    ui.colored_label(
                        if q.failed {
                            DOT_MISSING
                        } else if q.busy() {
                            TEXT_PRIMARY
                        } else {
                            DOT_READY
                        },
                        &q.status,
                    );
                }
            });
        });
    }
}
