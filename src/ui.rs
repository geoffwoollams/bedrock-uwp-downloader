//! The window: the versions with a search box, one download at a time with its
//! progress and a queue of the ones waiting, and what to do with the file afterwards.
use crate::catalog::{self, Version};
use crate::download::{self, Stage};
use crate::{icon, launcher, update, util};
use eframe::egui::{self, Color32, RichText};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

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
    search: String,
    latest_only: bool,
    job: Option<Arc<Mutex<Job>>>,
    /// Downloads waiting for the current one to finish, first in line first.
    queue: Vec<Version>,
    /// Downloads in this run of the queue that failed, with why, so a later download doesn't hide them.
    failed: Vec<(String, String)>,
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
            .with_app_id(crate::desktop::APP_ID)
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
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("delta".into(), Arc::new(egui::FontData::from_static(include_bytes!("../fonts/DeltaBlock-Regular.ttf"))));
        // Delta Block first, egui's own font behind it for any glyph it lacks (✔, …)
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "delta".into());
        ctx.set_fonts(fonts);
        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(12.0, 10.0);
            s.spacing.button_padding = egui::vec2(16.0, 8.0);
            s.spacing.interact_size.y = 38.0;
            s.spacing.icon_spacing = 9.0;
            use egui::{FontFamily::Proportional, FontId, TextStyle};
            s.text_styles = [
                (TextStyle::Heading, FontId::new(28.0, Proportional)),
                (TextStyle::Body, FontId::new(18.0, Proportional)),
                (TextStyle::Button, FontId::new(18.0, Proportional)),
                (TextStyle::Small, FontId::new(15.0, Proportional)),
                (TextStyle::Monospace, FontId::new(17.0, egui::FontFamily::Monospace)),
            ]
            .into();
            s.spacing.scroll = egui::style::ScrollStyle::solid();
            s.spacing.scroll.bar_width = 12.0;
            s.visuals.selection.bg_fill = Color32::from_rgb(52, 140, 60);
            s.visuals.selection.stroke.color = Color32::WHITE;
            s.visuals.hyperlink_color = Color32::from_rgb(70, 160, 255);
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
            search: String::new(),
            latest_only: true,
            job: None,
            queue: Vec::new(),
            failed: Vec::new(),
            update,
            launcher: launcher::find(),
            logo: None,
            note: None,
        }
    }

    fn busy(&self) -> bool {
        self.job.as_ref().map(|j| j.lock().unwrap().result.is_none()).unwrap_or(false)
    }

    /// Start `v` now, or put it in the queue behind the current download.
    fn request(&mut self, ctx: &egui::Context, v: &Version) {
        if self.busy() {
            self.queue.push(v.clone());
        } else {
            self.failed.clear();
            self.start(ctx, v);
        }
    }

    /// When the current download has finished, note a failure and start the next one in the queue.
    fn next(&mut self, ctx: &egui::Context) {
        if self.busy() || self.queue.is_empty() {
            return;
        }
        if let Some(job) = &self.job {
            let j = job.lock().unwrap();
            if let Some(Err(e)) = &j.result {
                if e != "Cancelled" {
                    self.failed.push((j.version.version.clone(), e.clone()));
                }
            }
        }
        let v = self.queue.remove(0);
        self.start(ctx, &v);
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
            ui.add(egui::Image::new(&logo).fit_to_exact_size(egui::vec2(56.0, 56.0)));
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(sp("Bedrock UWP Downloader").size(28.0).color(accent(ui)));
                ui.label(sp("Minecraft Bedrock UWP packages, straight from Microsoft").color(dim(ui)));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                ui.label(sp(format!("v{}", update::VERSION)).color(dim(ui)).small());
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
                    ui.label(sp(text));
                    if let Update::Available(r) = &*u {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let b = ui.add_enabled(!busy, egui::Button::new(sp("Update and restart")));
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
            let search = egui::TextEdit::singleline(&mut self.search)
                .hint_text(sp("Search versions"))
                .margin(egui::Margin::symmetric(10, 9))
                .vertical_align(egui::Align::Center);
            ui.add_sized([280.0, 38.0], search);
            ui.add_space(8.0);
            ui.checkbox(&mut self.latest_only, sp("Latest per series"))
                .on_hover_text("Only the newest release and the newest preview of 1.21, 1.20, 1.19 and so on");
        });
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let q = self.search.trim().to_lowercase();
        let mut shown = if self.latest_only { catalog::latest_per_series(&self.versions) } else { self.versions.clone() };
        shown.retain(|v| q.is_empty() || v.version.contains(&q) || v.kind().to_lowercase().contains(&q));
        let busy = self.busy();
        let active = self.job.as_ref().map(|j| j.lock().unwrap().version.version.clone());
        let mut clicked = None;
        let mut unqueue = None;
        let mut reveal = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible).show(ui, |ui| {
            if shown.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| ui.label(sp("No versions match").color(dim(ui))));
                return;
            }
            // Rows the full width of the list: version, date and size in columns, the button on the right. Room for the
            // widest button is set aside first and the columns share the rest, so nothing overlaps. A narrow list
            // shortens the Release and Preview badges and the longer button labels.
            let width = ui.available_width();
            let narrow = width < 610.0;
            let (gap, pad, button) = if narrow { (8.0, 8.0, 142.0) } else { (12.0, 12.0, 160.0) };
            let need: [f32; 3] = [if narrow { 150.0 } else { 200.0 }, 118.0 - if narrow { 6.0 } else { 0.0 }, 72.0];
            let scale = (width - 2.0 * pad - 3.0 * gap - button) / need.iter().sum::<f32>();
            let cols = need.map(|w| w * scale);
            let row = |ui: &mut egui::Ui, stripe: bool, height: f32, cells: &mut dyn FnMut(&mut egui::Ui)| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
                if stripe {
                    ui.painter().rect_filled(rect, 6.0, ui.visuals().faint_bg_color);
                }
                let mut child = ui.new_child(
                    egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(pad, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                child.spacing_mut().item_spacing.x = gap;
                cells(&mut child);
            };
            let cell = |ui: &mut egui::Ui, w: f32, add: &mut dyn FnMut(&mut egui::Ui)| {
                ui.allocate_ui_with_layout(egui::vec2(w, ui.available_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(w);
                    add(ui)
                });
            };
            row(ui, false, 34.0, &mut |ui| {
                for (w, t) in cols.iter().zip(["Version", "Released", "Size"]) {
                    cell(ui, *w, &mut |ui| {
                        ui.label(sp(t).color(accent(ui)));
                    });
                }
            });
            for (i, v) in shown.iter().enumerate() {
                row(ui, i % 2 == 0, 52.0, &mut |ui| {
                    cell(ui, cols[0], &mut |ui| {
                        ui.label(sp(&v.version).size(19.0).color(version_color(ui))).on_hover_text(&v.package);
                        let bg = if v.preview { Color32::from_rgb(150, 70, 200) } else { Color32::from_rgb(42, 130, 55) };
                        let kind = if narrow { &v.kind()[..1] } else { v.kind() };
                        ui.label(sp(format!(" {kind} ")).small().color(Color32::WHITE).background_color(bg)).on_hover_text(v.kind());
                    });
                    cell(ui, cols[1], &mut |ui| {
                        ui.label(sp(util::date(v.date)).color(blue(ui)));
                    });
                    cell(ui, cols[2], &mut |ui| {
                        ui.label(sp(util::size(v.size)).color(amber(ui)));
                    });
                    let downloaded = download::is_downloaded(v, &self.dir);
                    let partial = download::partial(v, &self.dir);
                    let is_active = busy && active.as_deref() == Some(v.version.as_str());
                    let queued = self.queue.iter().position(|q| q.version == v.version);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if is_active {
                            ui.add_enabled(false, egui::Button::new(sp(if narrow { "Busy" } else { "Downloading…" })));
                        } else if let Some(i) = queued {
                            let b = egui::Button::new(sp(if narrow { "Queued".to_string() } else { format!("Queued ({})", i + 1) }).color(Color32::WHITE)).fill(Color32::from_rgb(110, 110, 120));
                            if ui.add(b).on_hover_text(format!("Number {} in the queue: click to take it out", i + 1)).clicked() {
                                unqueue = Some(i);
                            }
                        } else if downloaded {
                            if ui.add(egui::Button::new(sp("Downloaded").color(Color32::WHITE)).fill(Color32::from_rgb(40, 110, 170))).on_hover_text("Show it in its folder").clicked() {
                                reveal = Some(download::target(v, &self.dir));
                            }
                        } else {
                            let done = format!("{}%", partial * 100 / v.size.max(1));
                            let label = match partial {
                                0 => "Download".to_string(),
                                _ if narrow => "Resume".to_string(),
                                _ => format!("Resume ({done})"),
                            };
                            let fill = if partial > 0 { Color32::from_rgb(190, 110, 20) } else { Color32::from_rgb(42, 130, 55) };
                            let b = ui.add(egui::Button::new(sp(label).color(Color32::WHITE)).fill(fill));
                            let b = if narrow && partial > 0 { b.on_hover_text(format!("{done} downloaded")) } else { b };
                            let b = if busy { b.on_hover_text("Add it to the queue: it downloads after the current one") } else { b };
                            if b.clicked() {
                                clicked = Some(v.clone());
                            }
                        }
                    });
                });
            }
        });
        if let Some(v) = clicked {
            self.request(ui.ctx(), &v);
        }
        if let Some(i) = unqueue {
            self.queue.remove(i);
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
                    let mut title = format!("Downloading {name}");
                    match self.queue.len() {
                        0 => {}
                        1 => title += ", then 1 more",
                        n => title += &format!(", then {n} more"),
                    }
                    ui.label(sp(title).color(accent(ui)));
                    let mut cancel_all = false;
                    ui.horizontal(|ui| {
                        let bar = match frac {
                            Some(f) => egui::ProgressBar::new(f).show_percentage(),
                            None => egui::ProgressBar::new(0.0).animate(true),
                        };
                        let buttons = if self.queue.is_empty() { 120.0 } else { 260.0 };
                        ui.add_sized([ui.available_width() - buttons, 28.0], bar.fill(Color32::from_rgb(52, 160, 70)));
                        let cancel = ui.button(sp(if self.queue.is_empty() { "Cancel" } else { "Skip" }));
                        let cancel = if self.queue.is_empty() { cancel } else { cancel.on_hover_text("Stop this one and go on to the next") };
                        if cancel.clicked() {
                            j.cancel.store(true, Ordering::Relaxed);
                        }
                        if !self.queue.is_empty() && ui.button(sp("Cancel all")).on_hover_text("Stop this one and empty the queue").clicked() {
                            j.cancel.store(true, Ordering::Relaxed);
                            cancel_all = true;
                        }
                    });
                    if cancel_all {
                        self.queue.clear();
                    }
                    ui.label(sp(what).color(dim(ui)));
                    if !self.queue.is_empty() {
                        let next: Vec<&str> = self.queue.iter().map(|v| v.version.as_str()).collect();
                        ui.label(sp(format!("Next: {}", next.join(", "))).color(dim(ui)));
                    }
                }
                Some(Ok(path)) => {
                    let path = path.clone();
                    ui.label(sp(format!("✔ {name} downloaded")).color(ok_color(ui)));
                    ui.label(sp(path.display().to_string()).color(blue(ui)).monospace());
                    ui.horizontal(|ui| {
                        if let Some(exe) = self.launcher.clone() {
                            if ui.button(sp("Open in UWP Launcher")).clicked() {
                                self.note = launcher::open(&exe, &path).err();
                            }
                        }
                        if ui.button(sp("Show in folder")).clicked() {
                            util::reveal(&path);
                        }
                    });
                }
                Some(Err(e)) if e == "Cancelled" => {
                    ui.label(sp(format!("{name}: cancelled. Downloading it again carries on from where it stopped.")).color(dim(ui)));
                }
                Some(Err(e)) => {
                    ui.label(sp(format!("{name} couldn't be downloaded")).color(red(ui)));
                    ui.label(sp(e));
                }
            }
            ui.add_space(6.0);
        }
        for (v, e) in &self.failed {
            ui.label(sp(format!("{v} couldn't be downloaded: {e}")).color(red(ui)));
        }
        if let Some(n) = &self.note {
            ui.label(sp(n).color(red(ui)));
        }
        ui.horizontal(|ui| {
            ui.label(sp(format!("Saving to {}", util::tilde(&self.dir))).color(dim(ui)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(sp("Open folder")).clicked() {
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

/// Text with a little extra room between the letters.
fn sp(t: impl Into<String>) -> RichText {
    RichText::new(t).extra_letter_spacing(1.2)
}

fn accent(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(120, 220, 110) } else { Color32::from_rgb(30, 120, 40) }
}
fn version_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(255, 225, 120) } else { Color32::from_rgb(130, 80, 0) }
}
fn blue(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(120, 190, 255) } else { Color32::from_rgb(20, 90, 170) }
}
fn amber(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(255, 170, 100) } else { Color32::from_rgb(160, 70, 10) }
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
        self.next(ctx);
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
