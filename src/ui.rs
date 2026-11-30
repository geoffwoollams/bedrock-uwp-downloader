//! The window: the versions with a search box and a Release/Preview filter, one download at a time with its
//! progress, and what to do with the file afterwards.
use crate::catalog::{self, Version};
use crate::download::{self, Stage};
use crate::{icon, launcher, update, util};
use eframe::egui::{self, Color32, RichText};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(PartialEq, Clone, Copy)]
enum Filter {
    All,
    Release,
    Preview,
}

struct Job {
    version: Version,
    stage: Stage,
    done: u64,
    total: u64,
    /// Where this attempt's download started, and when, for the speed.
    from: Option<(u64, Instant)>,
    result: Option<Result<PathBuf, String>>,
    cancel: Arc<AtomicBool>,
}

enum Update {
    None,
    Available(update::Release),
    Applying(f32),
    Failed(String),
}

pub struct App {
    versions: Vec<Version>,
    dir: PathBuf,
    filter: Filter,
    search: String,
    job: Option<Arc<Mutex<Job>>>,
    update: Arc<Mutex<Update>>,
    launcher: Option<PathBuf>,
    logo: Option<egui::TextureHandle>,
    note: Option<String>,
}

pub fn icon_data() -> egui::IconData {
    egui::IconData { rgba: icon::rgba(), width: icon::SIZE, height: icon::SIZE }
}

pub fn run() -> Result<(), String> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Bedrock UWP Downloader")
            .with_app_id("bedrock-uwp-downloader")
            .with_inner_size([760.0, 680.0])
            .with_min_inner_size([560.0, 420.0])
            .with_icon(Arc::new(icon_data())),
        ..Default::default()
    };
    eframe::run_native("Bedrock UWP Downloader", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
        .map_err(|e| e.to_string())
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let ctx = cc.egui_ctx.clone();
        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(10.0, 8.0);
            s.spacing.button_padding = egui::vec2(12.0, 5.0);
            s.spacing.interact_size.y = 28.0;
        });
        // egui's own text colours are dim; make the text, button labels and hint text easier to read
        ctx.style_mut_of(egui::Theme::Dark, |s| {
            let w = &mut s.visuals.widgets;
            w.noninteractive.fg_stroke.color = Color32::from_gray(225);
            w.inactive.fg_stroke.color = Color32::from_gray(235);
            w.hovered.fg_stroke.color = Color32::WHITE;
            w.active.fg_stroke.color = Color32::WHITE;
        });
        ctx.style_mut_of(egui::Theme::Light, |s| {
            let w = &mut s.visuals.widgets;
            w.noninteractive.fg_stroke.color = Color32::from_gray(25);
            w.inactive.fg_stroke.color = Color32::from_gray(20);
        });
        let update = Arc::new(Mutex::new(Update::None));
        if update::can_update() {
            let u = update.clone();
            let c = ctx.clone();
            std::thread::spawn(move || {
                if let Ok(Some(r)) = update::check() {
                    *u.lock().unwrap() = Update::Available(r);
                    c.request_repaint();
                }
            });
        }
        App {
            versions: catalog::all(),
            dir: download::downloads_dir(),
            filter: Filter::All,
            search: String::new(),
            job: None,
            update,
            launcher: launcher::find(),
            logo: None,
            note: None,
        }
    }

    fn busy(&self) -> bool {
        self.job.as_ref().map(|j| j.lock().unwrap().result.is_none()).unwrap_or(false)
    }

    fn start(&mut self, ctx: &egui::Context, v: &Version) {
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Arc::new(Mutex::new(Job {
            version: v.clone(),
            stage: Stage::Linking,
            done: 0,
            total: v.size,
            from: None,
            result: None,
            cancel: cancel.clone(),
        }));
        self.job = Some(job.clone());
        self.note = None;
        let (v, dir, c) = (v.clone(), self.dir.clone(), ctx.clone());
        std::thread::spawn(move || {
            let report = |stage: Stage, done: u64, total: u64| {
                let mut j = job.lock().unwrap();
                if stage == Stage::Downloading && (j.stage != Stage::Downloading || j.from.map(|f| done < f.0).unwrap_or(true)) {
                    j.from = Some((done, Instant::now()));
                }
                j.stage = stage;
                j.done = done;
                j.total = total;
                c.request_repaint();
            };
            let r = download::download(&v, &dir, &cancel, report);
            job.lock().unwrap().result = Some(r);
            c.request_repaint();
        });
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let logo = self
            .logo
            .get_or_insert_with(|| {
                let img = egui::ColorImage::from_rgba_unmultiplied([icon::SIZE as usize; 2], &icon::rgba());
                ui.ctx().load_texture("logo", img, egui::TextureOptions::LINEAR)
            })
            .clone();
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(&logo).fit_to_exact_size(egui::vec2(44.0, 44.0)));
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(RichText::new("Bedrock UWP Downloader").size(20.0).strong());
                ui.label(RichText::new("Minecraft Bedrock UWP packages, straight from Microsoft").color(dim(ui)));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                ui.label(RichText::new(format!("v{}", update::VERSION)).color(dim(ui)).small());
            });
        });
    }

    fn update_banner(&mut self, ui: &mut egui::Ui) {
        let busy = self.busy();
        let mut start = None;
        {
            let u = self.update.lock().unwrap();
            let text = match &*u {
                Update::None => return,
                Update::Available(r) => format!("Version {} is available.", r.tag_name.trim_start_matches('v')),
                Update::Applying(p) => format!("Updating… {:.0}%", p * 100.0),
                Update::Failed(e) => format!("The update failed: {e}"),
            };
            egui::Frame::group(ui.style()).fill(banner_color(ui)).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(text);
                    if let Update::Available(r) = &*u {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let b = ui.add_enabled(!busy, egui::Button::new("Update and restart"));
                            if busy {
                                b.on_disabled_hover_text("After the download");
                            } else if b.clicked() {
                                start = Some(r.clone());
                            }
                        });
                    }
                });
            });
        }
        if let Some(r) = start {
            *self.update.lock().unwrap() = Update::Applying(0.0);
            let (u, c) = (self.update.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let res = update::apply(&r, |p| {
                    *u.lock().unwrap() = Update::Applying(p);
                    c.request_repaint();
                });
                match res {
                    Ok(exe) => update::restart(&exe),
                    Err(e) => *u.lock().unwrap() = Update::Failed(e),
                }
                c.request_repaint();
            });
        }
        ui.add_space(4.0);
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search versions").desired_width(220.0));
            ui.add_space(8.0);
            ui.selectable_value(&mut self.filter, Filter::All, "All");
            ui.selectable_value(&mut self.filter, Filter::Release, "Release");
            ui.selectable_value(&mut self.filter, Filter::Preview, "Preview");
        });
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let q = self.search.trim().to_lowercase();
        let shown: Vec<Version> = self
            .versions
            .iter()
            .filter(|v| match self.filter {
                Filter::All => true,
                Filter::Release => !v.preview,
                Filter::Preview => v.preview,
            })
            .filter(|v| q.is_empty() || v.version.contains(&q) || v.kind().to_lowercase().contains(&q))
            .cloned()
            .collect();
        let busy = self.busy();
        let active = self.job.as_ref().map(|j| j.lock().unwrap().version.version.clone());
        let mut clicked = None;
        let mut reveal = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if shown.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| ui.label(RichText::new("No versions match").color(dim(ui))));
                return;
            }
            // Rows the full width of the list: version, date and size in proportional columns, the button on the right.
            let width = ui.available_width();
            let cols = [width * 0.36, width * 0.24, width * 0.16];
            let row = |ui: &mut egui::Ui, stripe: bool, height: f32, cells: &mut dyn FnMut(&mut egui::Ui)| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
                if stripe {
                    ui.painter().rect_filled(rect, 6.0, ui.visuals().faint_bg_color);
                }
                let mut child = ui.new_child(
                    egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(12.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                cells(&mut child);
            };
            let cell = |ui: &mut egui::Ui, w: f32, add: &mut dyn FnMut(&mut egui::Ui)| {
                ui.allocate_ui_with_layout(egui::vec2(w, ui.available_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(w);
                    add(ui)
                });
            };
            row(ui, false, 28.0, &mut |ui| {
                for (w, t) in cols.iter().zip(["Version", "Released", "Size"]) {
                    cell(ui, *w, &mut |ui| {
                        ui.label(RichText::new(t).color(dim(ui)));
                    });
                }
            });
            for (i, v) in shown.iter().enumerate() {
                row(ui, i % 2 == 0, 40.0, &mut |ui| {
                    cell(ui, cols[0], &mut |ui| {
                        ui.label(RichText::new(&v.version).strong().monospace()).on_hover_text(&v.package);
                        if v.preview {
                            ui.label(RichText::new(" Preview ").small().color(Color32::WHITE).background_color(Color32::from_rgb(0, 120, 200)));
                        }
                    });
                    cell(ui, cols[1], &mut |ui| {
                        ui.label(util::date(v.date));
                    });
                    cell(ui, cols[2], &mut |ui| {
                        ui.label(util::size(v.size));
                    });
                    let downloaded = download::is_downloaded(v, &self.dir);
                    let partial = download::partial(v, &self.dir);
                    let is_active = busy && active.as_deref() == Some(v.version.as_str());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if is_active {
                            ui.add_enabled(false, egui::Button::new("Downloading…"));
                        } else if downloaded {
                            if ui.button("✔ Show").on_hover_text("Downloaded: show it in its folder").clicked() {
                                reveal = Some(download::target(v, &self.dir));
                            }
                        } else {
                            let label = if partial > 0 {
                                format!("Resume ({}%)", partial * 100 / v.size.max(1))
                            } else {
                                "Download".to_string()
                            };
                            let b = ui.add_enabled(!busy, egui::Button::new(label));
                            if b.clicked() {
                                clicked = Some(v.clone());
                            }
                        }
                    });
                });
            }
        });
        if let Some(v) = clicked {
            self.start(ui.ctx(), &v);
        }
        if let Some(p) = reveal {
            util::reveal(&p);
        }
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        if let Some(job) = self.job.clone() {
            let j = job.lock().unwrap();
            let name = format!("Minecraft {} {}", j.version.kind(), j.version.version);
            match &j.result {
                None => {
                    let (what, frac) = match j.stage {
                        Stage::Linking => ("Asking Microsoft for the download link".to_string(), None),
                        Stage::Downloading => {
                            let speed = j.from.and_then(|(d0, t0)| {
                                let secs = t0.elapsed().as_secs_f64();
                                (secs > 1.0).then(|| (j.done.saturating_sub(d0)) as f64 / secs)
                            });
                            let mut s = format!("{} of {}", util::size(j.done), util::size(j.total));
                            if let Some(bps) = speed {
                                s += &format!("  ·  {}/s", util::size(bps as u64));
                                if bps > 0.0 {
                                    s += &format!("  ·  {} left", util::duration(((j.total - j.done) as f64 / bps) as u64));
                                }
                            }
                            (s, Some(j.done as f32 / j.total.max(1) as f32))
                        }
                        Stage::Checking => ("Checking the download".to_string(), Some(j.done as f32 / j.total.max(1) as f32)),
                    };
                    ui.label(RichText::new(format!("Downloading {name}")).strong());
                    ui.horizontal(|ui| {
                        let bar = match frac {
                            Some(f) => egui::ProgressBar::new(f).show_percentage(),
                            None => egui::ProgressBar::new(0.0).animate(true),
                        };
                        ui.add_sized([ui.available_width() - 100.0, 22.0], bar);
                        if ui.button("Cancel").clicked() {
                            j.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                    ui.label(RichText::new(what).color(dim(ui)));
                }
                Some(Ok(path)) => {
                    let path = path.clone();
                    ui.label(RichText::new(format!("✔ {name} downloaded")).strong().color(ok_color(ui)));
                    ui.label(RichText::new(path.display().to_string()).color(dim(ui)).monospace());
                    ui.horizontal(|ui| {
                        if let Some(exe) = self.launcher.clone() {
                            if ui.button("Open in UWP Launcher").clicked() {
                                self.note = launcher::open(&exe, &path).err();
                            }
                        }
                        if ui.button("Show in folder").clicked() {
                            util::reveal(&path);
                        }
                    });
                }
                Some(Err(e)) if e == "Cancelled" => {
                    ui.label(RichText::new(format!("{name}: cancelled. Downloading it again carries on from where it stopped.")).color(dim(ui)));
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("{name} couldn't be downloaded")).strong().color(red(ui)));
                    ui.label(e);
                }
            }
            ui.add_space(6.0);
        }
        if let Some(n) = &self.note {
            ui.colored_label(red(ui), n);
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Saving to {}", util::tilde(&self.dir))).color(dim(ui)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Open folder").clicked() {
                    let _ = std::fs::create_dir_all(&self.dir);
                    util::open(&self.dir);
                }
            });
        });
    }
}

/// Secondary text: clearly lighter than the main text, but still easy to read on either background.
fn dim(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_gray(170) } else { Color32::from_gray(85) }
}

fn ok_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(110, 210, 120) } else { Color32::from_rgb(30, 130, 50) }
}
fn red(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::LIGHT_RED } else { Color32::from_rgb(180, 30, 30) }
}
fn banner_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(34, 52, 72) } else { Color32::from_rgb(214, 230, 248) }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let margin = egui::Margin::symmetric(24, 18);
        egui::TopBottomPanel::top("top").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(margin)).show(ctx, |ui| {
            self.header(ui);
            ui.add_space(10.0);
            self.update_banner(ui);
            self.controls(ui);
        });
        egui::TopBottomPanel::bottom("bottom").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(margin)).show(ctx, |ui| {
            self.status(ui);
        });
        egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(24, 12))).show(ctx, |ui| {
            self.list(ui);
        });
        if self.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}
