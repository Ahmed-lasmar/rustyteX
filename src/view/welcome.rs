// The page before a project is open, the pictures of the templates, and the note about a new version.

use super::*;
use crate::templates::{self, Template};

impl App {
    /// The first page: start something new or continue a recent project.
    pub fn welcome(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = &self.colors();
        let mut action = None;
        let mut reveal_path: Option<PathBuf> = None;
        let mut remove_recent: Option<PathBuf> = None;
        let mut change_workspace = false;
        let mut open_workspace = false;
        let shown = ease_out((self.welcome_since.elapsed().as_secs_f32() / 0.35).min(1.0));
        if shown < 1.0 {
            ctx.request_repaint();
        }
        egui::CentralPanel::default().frame(Frame::new().fill(p.editor)).show(ui, |ui| {
            ui.multiply_opacity(shown);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let full = ui.available_size();
                let side_by_side = full.x >= 720.0;
                let target_w = (full.x * 0.62).clamp(820.0, 1080.0);
                let width = if side_by_side { target_w } else { 440.0_f32 }.min((full.x - 48.0).max(200.0));
                let left = ((full.x - width) / 2.0).max(0.0);
                ui.add_space((full.y * 0.16).clamp(24.0, 140.0) + 12.0 * (1.0 - shown));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(left);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(semibold("rustyteX").size(28.0));
                        ui.add_space(4.0);
                        ui.label(RichText::new(t!("Write LaTeX and read the PDF, offline.")).size(14.0).color(p.muted));
                        if self.texbin.is_none() {
                            ui.add_space(12.0);
                            ui.label(RichText::new(no_tex_help()).color(p.error));
                        }
                        ui.add_space(28.0);
                        let card_frame = Frame::new()
                            .fill(p.chrome)
                            .stroke(Stroke::new(1.0, p.border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(18));
                        if side_by_side {
                            let gap = (width * 0.025).clamp(18.0, 28.0);
                            let start = (width * 0.38).clamp(320.0, 400.0);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                card_frame.show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(start - 36.0);
                                        ui.set_min_height(216.0);
                                        welcome_start(ui, p, &mut action);
                                    });
                                });
                                ui.add_space(gap);
                                card_frame.show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(width - start - gap - 36.0);
                                        ui.set_min_height(216.0);
                                        welcome_recent(ui, p, &self.cfg.recent, &mut action, &mut reveal_path, &mut remove_recent);
                                    });
                                });
                            });
                        } else {
                            card_frame.show(ui, |ui| {
                                ui.set_width(width - 36.0);
                                welcome_start(ui, p, &mut action);
                            });
                            ui.add_space(14.0);
                            card_frame.show(ui, |ui| {
                                ui.set_width(width - 36.0);
                                welcome_recent(ui, p, &self.cfg.recent, &mut action, &mut reveal_path, &mut remove_recent);
                            });
                        }
                        ui.add_space(14.0);
                        let ws = project::active_workspace(&self.cfg);
                        let bar_frame = Frame::new()
                            .fill(p.chrome)
                            .stroke(Stroke::new(1.0, p.border))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(14, 10));
                        bar_frame.show(ui, |ui| {
                            ui.set_width(width - 28.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.label(RichText::new(icon::FOLDER).font(icon_font(15.0)).color(p.muted));
                                ui.label(RichText::new(t!("Projects folder:")).size(12.5).color(p.muted));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if ui.button(t!("Open")).clicked() {
                                        open_workspace = true;
                                    }
                                    if ui.button(t!("Change…")).clicked() {
                                        change_workspace = true;
                                    }
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        let ws_text = ws.display().to_string();
                                        ui.add(
                                            egui::Label::new(RichText::new(&ws_text).font(FontId::monospace(12.0)).color(p.text))
                                                .truncate(),
                                        )
                                        .on_hover_text(ws_text);
                                    });
                                });
                            });
                        });
                        ui.add_space(24.0);
                    });
                });
            });
        });
        if change_workspace {
            let start = project::active_workspace(&self.cfg);
            let _ = fs::create_dir_all(&start);
            if let Some(dir) = rfd::FileDialog::new().set_title(t!("Choose default projects folder")).set_directory(start).pick_folder() {
                project::remember_workspace(&mut self.cfg, &dir);
            }
        }
        if open_workspace {
            let ws = project::active_workspace(&self.cfg);
            let _ = fs::create_dir_all(&ws);
            if let Err(e) = store::show_folder(&ws) {
                self.toast(e, true);
            }
        }
        if let Some(path) = reveal_path {
            if let Err(e) = store::show_folder(&path) {
                self.toast(e, true);
            }
        }
        if let Some(path) = remove_recent {
            self.cfg.recent.retain(|p| p != &path);
            save_config(&self.cfg);
        }
        if let Some(action) = action {
            self.handle_action(action, ctx);
        }
    }

    pub fn update_banner(&mut self, ui: &mut egui::Ui) {
        let Some(new_version) = self.update.clone() else {
            return;
        };
        let p = &self.colors();
        let kind = self.effective_install_kind();
        let mut open = self.show_update;
        let mut later = false;
        let mut start = false;
        let mut cancel = false;
        let mut hide = false;
        let mut notes = false;
        let mut open_browser = false;
        let status = self.update_status.clone();
        // The download goes on without the note; the status bar then shows how far it is.
        let can_hide = self.project.is_some();
        let rate = self.update_speed.and_then(|speed| speed.rate(Instant::now()));
        let mark = if matches!(status, update::Status::Failed { .. }) { p.error } else { p.accent_fg };
        const RIGHT: i8 = 10;
        let frame = Frame::new().fill(p.raised).inner_margin(Margin { left: 0, right: RIGHT, top: 0, bottom: 0 });
        egui::Panel::top("update_banner").exact_size(40.0).frame(frame).show_collapsible(ui, &mut open, |ui| {
            let whole = ui.max_rect().with_max_x(ui.max_rect().right() + f32::from(RIGHT));
            theme::edge_mark(ui.painter(), whole, mark, 0);
            ui.painter().hline(whole.x_range(), whole.bottom() - 0.5, Stroke::new(1.0, p.border));
            ui.horizontal_centered(|ui| {
                ui.add_space(12.0);
                // The buttons come first, from the right, so they always have room. The text gets what is left.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    match &status {
                        update::Status::Downloading { .. } => {
                            if can_hide {
                                hide = icon_button(ui, icon::CLOSE, t!("Hide"), true).clicked();
                            }
                            cancel = ui.button(t!("Cancel")).clicked();
                        }
                        update::Status::Installing(_) => {}
                        update::Status::Failed { .. } => {
                            later = ui.button(t!("Later")).clicked();
                            open_browser = ui.button(t!("Download")).clicked();
                            start = theme::primary_button(ui, true, t!("Try again")).clicked();
                        }
                        _ => {
                            later = ui.button(t!("Later")).clicked();
                            if kind.supports_in_app() {
                                start = theme::primary_button(ui, true, t!("Update")).clicked();
                            } else {
                                open_browser = ui.button(t!("Download")).clicked();
                            }
                        }
                    }
                    ui.add_space(6.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        match &status {
                            update::Status::Downloading { version, downloaded, total } => {
                                theme::glyph_badge(ui, theme::Glyph::Download, p.accent_fg);
                                ui.add(egui::Label::new(semibold(t!("Updating to {version}", version))).truncate());
                                let done = total.map(|total| (*downloaded as f32 / total.max(1) as f32).clamp(0.0, 1.0));
                                banner_bar(ui, done, p);
                                fitting_label(ui, &download_details(*downloaded, *total, rate), p.muted);
                            }
                            update::Status::Installing(version) => {
                                theme::glyph_badge(ui, theme::Glyph::Download, p.accent_fg);
                                ui.add(egui::Label::new(semibold(t!("Installing rustyteX {version}…", version))).truncate());
                                banner_bar(ui, None, p);
                                let reopen = t!("rustyteX will reopen by itself.");
                                let mut details = vec![reopen.to_owned()];
                                if cfg!(target_os = "linux") {
                                    details.insert(0, format!("{reopen} {}", t!("Your system may ask for your password.")));
                                }
                                fitting_label(ui, &details, p.muted);
                            }
                            update::Status::Failed { message, .. } => {
                                theme::glyph_badge(ui, theme::Glyph::Warning, p.error);
                                ui.label(semibold(t!("Update failed")));
                                ui.add(egui::Label::new(RichText::new(message).color(p.error)).truncate()).on_hover_text(message);
                            }
                            _ => {
                                theme::glyph_badge(ui, theme::Glyph::Upgrade, p.accent_fg);
                                ui.add(egui::Label::new(semibold(t!("rustyteX {version} is available", version = new_version))).truncate());
                                let have = t!("You have {version}", version = env!("CARGO_PKG_VERSION"));
                                let link = t!("What's new");
                                let width = |ui: &egui::Ui, text: &str| {
                                    ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(13.0), p.muted).size().x
                                };
                                let (have_w, link_w) = (width(ui, &have), width(ui, link));
                                if ui.available_width() >= have_w + link_w + 20.0 {
                                    ui.label(RichText::new(have).color(p.muted));
                                }
                                if ui.available_width() >= link_w {
                                    notes = ui.link(link).on_hover_text(update::release_notes_url(&new_version)).clicked();
                                }
                            }
                        }
                    });
                });
            });
        });
        if notes {
            ui.ctx().open_url(egui::OpenUrl::new_tab(update::release_notes_url(&new_version)));
        }
        if hide {
            open = false;
        }
        if open_browser {
            ui.ctx().open_url(egui::OpenUrl::new_tab(update::RELEASES_URL));
        }
        if start {
            self.start_update(ui.ctx());
        }
        if cancel {
            self.cancel_update();
        }
        self.show_update = open && !later;
        if later && matches!(self.update_status, update::Status::Failed { .. }) {
            self.update_status = update::Status::Idle;
        }
    }
}

/// The bar of the update note: shorter when there is little room, and gone when there is none.
fn banner_bar(ui: &mut egui::Ui, done: Option<f32>, p: &Palette) {
    let room = ui.available_width();
    let width = match room {
        r if r >= 380.0 => 140.0,
        r if r >= 220.0 => 90.0,
        r if r >= 120.0 => 56.0,
        _ => return,
    };
    theme::progress_bar(ui, done, width, p.accent_fg);
}

/// Shows the first of `texts`, longest first, that fits into the room that is left.
fn fitting_label(ui: &mut egui::Ui, texts: &[String], color: egui::Color32) {
    let room = ui.available_width();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let fits = texts.iter().find(|text| ui.painter().layout_no_wrap((*text).clone(), font.clone(), color).size().x <= room);
    if let Some(text) = fits {
        let label = ui.label(RichText::new(text).color(color));
        if let Some(full) = texts.first().filter(|full| *full != text) {
            label.on_hover_text(full);
        }
    }
}

/// What the note says about a download, from the most to the least: "62% · 153 of 247 MB · 4.1 MB/s · 23 s left".
pub fn download_details(downloaded: u64, total: Option<u64>, rate: Option<f64>) -> Vec<String> {
    let speed = rate.map(|r| t!("{speed} MB/s", speed = lang::decimal(r / 1_000_000.0, 1)));
    let join = |parts: &[Option<String>]| parts.iter().flatten().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
    let Some(total) = total else {
        let size = Some(format!("{} MB", update::megabytes(downloaded)));
        return vec![join(&[size.clone(), speed]), join(&[size])];
    };
    let percent = Some(format!("{}%", (downloaded.min(total) * 100).checked_div(total).unwrap_or(0)));
    let size = Some(t!("{done} of {total} MB", done = update::megabytes(downloaded), total = update::megabytes(total)));
    let left = rate.map(|r| update::time_left(total.saturating_sub(downloaded), r));
    let mut texts = vec![
        join(&[percent.clone(), size.clone(), speed, left.clone()]),
        join(&[percent.clone(), size, left.clone()]),
        join(&[percent.clone(), left]),
        join(&[percent]),
    ];
    texts.dedup();
    texts
}

/// Pictures of all templates to choose from.
pub struct Gallery {
    templates: Vec<Template>,
    extra: Vec<Template>,
    /// The folder of the chosen one.
    chosen: String,
    pictures: HashMap<String, Option<egui::TextureHandle>>,
    /// When the user's own templates were looked up.
    looked: Instant,
}

impl Gallery {
    pub fn with_extra(chosen: &str, extra: Vec<Template>) -> Self {
        let mut templates = templates::all();
        templates.extend(extra.iter().cloned());
        Self { templates, extra, chosen: chosen.to_owned(), pictures: HashMap::new(), looked: Instant::now() }
    }

    pub fn chosen(&self) -> &Template {
        self.templates.iter().find(|t| t.id == self.chosen).unwrap_or(&self.templates[0])
    }

    /// Returns why the folder for the user's own templates could not be opened.
    pub fn show(&mut self, ui: &mut egui::Ui, height: f32) -> Result<(), String> {
        const COLUMNS: usize = 5;
        // Somebody may just have put a new one into the folder.
        if self.looked.elapsed() > Duration::from_secs(1) {
            let mut templates = templates::all();
            templates.extend(self.extra.iter().cloned());
            *self = Self {
                templates,
                extra: std::mem::take(&mut self.extra),
                looked: Instant::now(),
                chosen: self.chosen.clone(),
                pictures: std::mem::take(&mut self.pictures),
            };
        }
        let mut result = Ok(());
        egui::ScrollArea::vertical().id_salt("templates").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            let gap = 10.0;
            ui.spacing_mut().item_spacing = vec2(gap, gap);
            let width = (ui.available_width() - 14.0 - gap * (COLUMNS - 1) as f32) / COLUMNS as f32;
            let picture = vec2(width, width * 1.18);
            // The last place is for adding one.
            for first in (0..=self.templates.len()).step_by(COLUMNS) {
                ui.horizontal(|ui| {
                    for place in first..(first + COLUMNS).min(self.templates.len() + 1) {
                        let (rect, response) = ui.allocate_exact_size(picture + vec2(0.0, 24.0), Sense::click());
                        let Some(template) = self.templates.get(place) else {
                            if add_card(ui, rect, picture, &response) {
                                result = templates::prepare_own_folder().and_then(|folder| crate::store::show_folder(&folder));
                            }
                            continue;
                        };
                        let selected = self.chosen == template.id;
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, lang::name(&template.name))
                        });
                        if response.clicked() {
                            self.chosen.clone_from(&template.id);
                        }
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        let image = self.pictures.entry(template.id.clone()).or_insert_with(|| load_picture(ui, template));
                        let on = ui.ctx().animate_bool_responsive(response.id.with("on"), selected);
                        let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered() || response.has_focus());
                        let v = ui.visuals();
                        let card = Rect::from_min_size(rect.min, picture);
                        ui.painter().rect_filled(card, CornerRadius::same(6), v.widgets.hovered.weak_bg_fill);
                        // The page keeps its shape and is lifted a little under the pointer.
                        let room = card.shrink(12.0 - 3.0 * hover);
                        let size = image.as_ref().map_or(vec2(210.0, 297.0), |image| image.resolution_vec2());
                        let page = Rect::from_center_size(card.center(), size * (room.width() / size.x).min(room.height() / size.y));
                        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        match image {
                            Some(image) => ui.painter().image(image.id(), page, whole, egui::Color32::WHITE),
                            None => ui.painter().rect_filled(page, 0.0, egui::Color32::WHITE),
                        };
                        let border = v.widgets.noninteractive.bg_stroke.color.lerp_to_gamma(ACCENT, on);
                        ui.painter().rect_stroke(card, CornerRadius::same(6), Stroke::new(1.0 + on, border), egui::StrokeKind::Inside);
                        let color = if selected { v.text_color() } else { v.weak_text_color() };
                        name_below(ui, rect, lang::name(&template.name), color);
                    }
                });
            }
        });
        result
    }
}

/// The name under a card, on one line.
fn name_below(ui: &egui::Ui, rect: Rect, name: &str, color: egui::Color32) {
    let mut job = LayoutJob::simple_singleline(name.to_owned(), FontId::proportional(12.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let text = ui.painter().layout_job(job);
    ui.painter().galley(pos2(rect.center().x - text.size().x / 2.0, rect.bottom() - 8.0 - text.size().y / 2.0), text, color);
}

fn load_picture(ui: &egui::Ui, template: &Template) -> Option<egui::TextureHandle> {
    let decoded = image::load_from_memory(&template.preview()?).ok()?.to_rgba8();
    let size = [decoded.width() as usize, decoded.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &decoded);
    Some(ui.ctx().load_texture("template", image, egui::TextureOptions::LINEAR))
}

/// The empty card at the end, which opens the folder for the user's own templates.
fn add_card(ui: &egui::Ui, rect: Rect, picture: egui::Vec2, response: &egui::Response) -> bool {
    let name = t!("Add your own");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if ui.is_rect_visible(rect) {
        let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered() || response.has_focus());
        let v = ui.visuals();
        let color = v.weak_text_color().lerp_to_gamma(v.text_color(), hover);
        let card = Rect::from_min_size(rect.min, picture);
        ui.painter().rect_stroke(card, CornerRadius::same(6), v.widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
        ui.painter().text(card.center(), Align2::CENTER_CENTER, icon::PLUS, icon_font(20.0), color);
        name_below(ui, rect, name, color);
    }
    response.clicked()
}

fn welcome_start(ui: &mut egui::Ui, p: &Palette, action: &mut Option<TopAction>) {
    ui.label(semibold(t!("Start")));
    ui.add_space(10.0);
    if welcome_start_row(ui, p, icon::NEW_FILE, t!("New project"), Some("Ctrl+N")).clicked() {
        *action = Some(TopAction::NewProject);
    }
    if welcome_start_row(ui, p, icon::FOLDER_OPEN, t!("Open folder"), Some("Ctrl+O")).clicked() {
        *action = Some(TopAction::OpenFolder);
    }
    if welcome_start_row(ui, p, icon::ZIP, t!("Import ZIP"), None).clicked() {
        *action = Some(TopAction::ImportZip);
    }
    if welcome_start_row(ui, p, icon::PEOPLE, t!("Join a shared project"), None).clicked() {
        *action = Some(TopAction::Share);
    }
    if welcome_start_row(ui, p, icon::BRANCH, t!("Clone Git repository"), None).clicked() {
        *action = Some(TopAction::Clone);
    }
}

fn welcome_start_row(ui: &mut egui::Ui, p: &Palette, glyph: &str, title: &str, shortcut: Option<&str>) -> egui::Response {
    let height = 36.0;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered() || response.has_focus());
    let back = rect.expand2(vec2(6.0, 0.0));
    ui.painter().rect_filled(back, CornerRadius::same(6), p.hover.gamma_multiply(hover));
    ui.painter().text(pos2(rect.left() + 4.0, rect.center().y), Align2::LEFT_CENTER, glyph, icon_font(17.0), p.muted);
    let x = rect.left() + 32.0;
    let right_limit = if shortcut.is_some() { rect.right() - 56.0 } else { rect.right() - 4.0 };
    let mut job = LayoutJob::simple_singleline(title.to_owned(), FontId::proportional(14.0), p.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right_limit - x).max(20.0));
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, p.text);
    if let Some(key) = shortcut {
        crate::placement::shortcut_badge(ui, rect, key);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn welcome_recent(
    ui: &mut egui::Ui,
    p: &Palette,
    recent: &[PathBuf],
    action: &mut Option<TopAction>,
    reveal_path: &mut Option<PathBuf>,
    remove_recent: &mut Option<PathBuf>,
) {
    ui.label(semibold(t!("Recent projects")));
    ui.add_space(10.0);
    if recent.is_empty() {
        ui.label(RichText::new(t!("Projects you open will be listed here.")).color(p.muted));
        ui.add_space(8.0);
        if welcome_start_row(ui, p, icon::TEXT_FILE, t!("Open the example project"), None).clicked() {
            *action = Some(TopAction::OpenExample);
        }
        return;
    }
    for path in recent {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
        let folder = path.parent().map(project::short_path).unwrap_or_default();
        let height = 46.0;
        let (rect, row_resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        row_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        let btn_rect = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(26.0, 26.0));
        let btn_resp = ui.interact(btn_rect, row_resp.id.with("reveal"), Sense::click());
        let is_hovered = row_resp.hovered() || row_resp.has_focus() || btn_resp.hovered() || btn_resp.has_focus();
        let hover = ui.ctx().animate_bool_responsive(row_resp.id, is_hovered);
        let back = rect.expand2(vec2(6.0, 0.0));
        ui.painter().rect_filled(back, CornerRadius::same(6), p.hover.gamma_multiply(hover));
        ui.painter().text(pos2(rect.left() + 4.0, rect.center().y), Align2::LEFT_CENTER, icon::FOLDER, icon_font(17.0), p.muted);
        let x = rect.left() + 32.0;
        let text_right = if is_hovered { btn_rect.left() - 6.0 } else { rect.right() - 4.0 };
        let line = |text: &str, size: f32, color| {
            let mut job = LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width((text_right - x).max(20.0));
            ui.painter().layout_job(job)
        };
        let title_galley = line(&name, 14.0, p.text);
        let detail_galley = line(&folder, 12.0, p.muted);
        let top = rect.center().y - (title_galley.size().y + detail_galley.size().y + 2.0) / 2.0;
        let below = top + title_galley.size().y + 2.0;
        ui.painter().galley(pos2(x, top), title_galley, p.text);
        ui.painter().galley(pos2(x, below), detail_galley, p.muted);

        if is_hovered {
            let btn_hover = ui.ctx().animate_bool_responsive(btn_resp.id, btn_resp.hovered());
            ui.painter().rect_filled(btn_rect, CornerRadius::same(4), p.selected.gamma_multiply(btn_hover.max(0.4)));
            ui.painter().text(btn_rect.center(), Align2::CENTER_CENTER, icon::FOLDER_OPEN, icon_font(14.0), p.text);
            if btn_resp.on_hover_text(t!("Open project folder")).clicked() {
                *reveal_path = Some(path.clone());
            }
        }
        row_resp.context_menu(|ui| {
            if ui.button(t!("Open project")).clicked() {
                *action = Some(TopAction::OpenRecent(path.clone()));
                ui.close();
            }
            if ui.button(t!("Open project folder")).clicked() {
                *reveal_path = Some(path.clone());
                ui.close();
            }
            ui.separator();
            if ui.button(t!("Remove from recent")).clicked() {
                *remove_recent = Some(path.clone());
                ui.close();
            }
        });
        if row_resp.on_hover_text(path.display().to_string()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            *action = Some(TopAction::OpenRecent(path.clone()));
        }
    }
}
