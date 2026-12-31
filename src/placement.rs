// Shared PC folder placement picker used by Clone, New Project, Import ZIP, and Share dialogs.

use std::path::{Path, PathBuf};

use eframe::egui::{self, vec2, CornerRadius, FontId, Frame, Margin, RichText, Stroke};

use crate::project::{self, Config};
use crate::theme::{icon, icon_font, ACCENT};

/// State for choosing a parent folder and local project folder name on the user's PC.
pub struct PlacementPicker {
    pub location: String,
    pub name: String,
    pub name_edited: bool,
    /// When the user picked an empty folder in Explorer and chose to use it directly.
    pub direct_empty: Option<PathBuf>,
    /// Recently browsed empty folder that differs from `name`, so we can offer to use it directly.
    pub empty_candidate: Option<PathBuf>,
}

impl PlacementPicker {
    pub fn new(cfg: &Config, initial_name: &str) -> Self {
        let location = project::active_workspace(cfg).display().to_string();
        Self { location, name: initial_name.to_owned(), name_edited: false, direct_empty: None, empty_candidate: None }
    }

    /// Updates the suggested folder name automatically while the user hasn't edited it by hand.
    pub fn set_auto_name(&mut self, suggested: &str) {
        if !self.name_edited {
            self.name = suggested.trim().to_owned();
            if self.direct_empty.is_some() {
                // Keep direct empty folder intact unless user switches back.
            }
        }
    }

    /// The exact destination folder that will be created or populated on disk.
    pub fn target_path(&self) -> PathBuf {
        if let Some(direct) = &self.direct_empty {
            return direct.clone();
        }
        let parent = PathBuf::from(self.location.trim());
        let name = self.name.trim();
        if name.is_empty() {
            parent
        } else {
            parent.join(name)
        }
    }

    /// The parent folder to remember as the new default workspace.
    pub fn parent_for_memory(&self) -> PathBuf {
        if let Some(direct) = &self.direct_empty {
            return direct.parent().unwrap_or(direct).to_path_buf();
        }
        PathBuf::from(self.location.trim())
    }

    /// Validates the current target path. Returns `Err(message)` if the folder exists and is non-empty,
    /// or if the folder name is invalid.
    pub fn validation_error(&self) -> Option<(String, Option<String>)> {
        let loc = self.location.trim();
        if loc.is_empty() {
            return Some((t!("Choose a parent folder.").to_owned(), None));
        }
        if let Some(direct) = &self.direct_empty {
            if direct.exists() && !project::folder_is_empty(direct) {
                return Some((t!("This folder already exists and is not empty.").to_owned(), None));
            }
            return None;
        }
        let name = self.name.trim();
        if name.is_empty() {
            return None;
        }
        if let Some(problem) = project::wrong_name(name) {
            return Some((problem, None));
        }
        let parent = PathBuf::from(loc);
        let target = parent.join(name);
        if target.exists() && !project::folder_is_empty(&target) {
            let suggested = project::suggested_unique_name(&parent, name);
            let msg = t!("\"{name}\" already exists and is not empty.", name);
            return Some((msg, Some(suggested)));
        }
        None
    }

    pub fn can_submit(&self) -> bool {
        if self.location.trim().is_empty() {
            return false;
        }
        if self.direct_empty.is_none() && self.name.trim().is_empty() {
            return false;
        }
        self.validation_error().is_none()
    }

    /// Applies a folder chosen by the user via the native OS picker, with double-nesting guard.
    fn apply_browsed(&mut self, picked: PathBuf) {
        self.direct_empty = None;
        self.empty_candidate = None;
        let current_name = self.name.trim().to_owned();
        let picked_name = picked.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // Auto-split when the picked folder already matches the project/repo name (e.g. D:\Work\documents).
        if !current_name.is_empty() && picked_name.eq_ignore_ascii_case(&current_name) {
            if let Some(parent) = picked.parent() {
                self.location = parent.display().to_string();
                self.name = picked_name;
                return;
            }
        }
        self.location = picked.display().to_string();
        if project::folder_is_empty(&picked) {
            self.empty_candidate = Some(picked);
        }
    }

    /// Renders the full placement picker: `Location` row, `Folder name`, smart empty-folder banner,
    /// live destination preview, and inline collision guard with one-click `Use <name>-2`.
    pub fn show(&mut self, ui: &mut egui::Ui, cfg: &Config, location_label: &str, name_label: &str, name_hint: &str, id_salt: &str) {
        let p = ui.visuals();
        let muted = p.weak_text_color();
        let error_color = p.error_fg_color;

        // Parent folder row
        let changed = location_row(ui, location_label, &mut self.location, cfg, id_salt);
        if let Some(picked) = changed {
            self.apply_browsed(picked);
        }
        ui.add_space(8.0);

        // Editable folder name
        let name_label_id = ui.label(RichText::new(name_label).color(muted)).id;
        let mut display_name = if let Some(direct) = &self.direct_empty {
            direct.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.name.clone())
        } else {
            self.name.clone()
        };
        let validation = self.validation_error();
        let has_error = validation.is_some() && !self.name.trim().is_empty();
        let edit_resp = ui
            .scope(|ui| {
                if has_error {
                    let w = &mut ui.visuals_mut().widgets;
                    w.inactive.bg_stroke = Stroke::new(1.0, error_color);
                    w.hovered.bg_stroke = Stroke::new(1.0, error_color);
                    w.active.bg_stroke = Stroke::new(1.0, error_color);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut display_name)
                        .hint_text(name_hint)
                        .margin(Margin::symmetric(10, 7))
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(name_label_id)
            })
            .inner;
        if edit_resp.changed() {
            self.direct_empty = None;
            self.name = display_name;
            self.name_edited = true;
        }

        // Smart empty-folder guard banner
        if let Some(candidate) = self.empty_candidate.clone() {
            if self.direct_empty.is_none() && Path::new(self.location.trim()) == candidate {
                ui.add_space(6.0);
                let folder_name = candidate.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let banner_frame = Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .stroke(Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Margin::symmetric(10, 6));
                let resp = banner_frame.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (bar_rect, _) = ui.allocate_exact_size(vec2(3.0, 22.0), egui::Sense::hover());
                        ui.painter().rect_filled(bar_rect, CornerRadius::same(1), ACCENT);
                        ui.label(
                            RichText::new(t!("Selected folder \"{folder}\" is empty.", folder = folder_name))
                                .size(12.5)
                                .color(ui.visuals().text_color()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(t!("Use this empty folder directly")).clicked() {
                                self.direct_empty = Some(candidate.clone());
                                self.name_edited = true;
                            }
                        });
                    });
                });
                let _ = resp;
            }
        }

        // Inline collision warning + one-click fix chip
        if let Some((msg, suggested)) = validation {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(icon::ERROR).font(icon_font(13.0)).color(error_color));
                ui.label(RichText::new(msg).size(12.5).color(error_color));
                if let Some(alt) = suggested {
                    if ui.small_button(t!("Use {name}", name = alt)).clicked() {
                        self.direct_empty = None;
                        self.name = alt;
                        self.name_edited = true;
                    }
                }
            });
        } else if !self.location.trim().is_empty() && (self.direct_empty.is_some() || !self.name.trim().is_empty()) {
            // Live destination preview
            ui.add_space(6.0);
            let target = self.target_path();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(RichText::new(icon::FOLDER).font(icon_font(13.0)).color(muted));
                let prefix = if self.direct_empty.is_some() { t!("Using empty folder:") } else { t!("Will create:") };
                ui.label(RichText::new(prefix).size(12.0).color(muted));
                let parent_text = target
                    .parent()
                    .map(|p| {
                        let sep = if cfg!(windows) { "\\" } else { "/" };
                        format!("{}{sep}", p.display())
                    })
                    .unwrap_or_default();
                let leaf = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let mut job = egui::text::LayoutJob::default();
                let font = FontId::monospace(11.5);
                if self.direct_empty.is_none() && !parent_text.is_empty() {
                    job.append(&parent_text, 0.0, egui::TextFormat { font_id: font.clone(), color: muted, ..Default::default() });
                    job.append(&leaf, 0.0, egui::TextFormat { font_id: font, color: ui.visuals().text_color(), ..Default::default() });
                } else {
                    job.append(
                        &target.display().to_string(),
                        0.0,
                        egui::TextFormat { font_id: font, color: ui.visuals().text_color(), ..Default::default() },
                    );
                }
                ui.add(egui::Label::new(job).truncate());
            });
        }
    }
}

/// Renders a reusable parent-folder input with a recent-locations dropdown (`▾`) and native `Browse…` button.
/// Returns `Some(picked)` if the user picked a folder via `Browse…`.
pub fn location_row(ui: &mut egui::Ui, label: &str, location: &mut String, cfg: &Config, id_salt: &str) -> Option<PathBuf> {
    let muted = ui.visuals().weak_text_color();
    let label_id = ui.label(RichText::new(label).color(muted)).id;
    let mut browsed = None;
    let browse_width = 96.0;
    let drop_width = 28.0;
    let spacing = ui.spacing().item_spacing.x;
    let input_width = (ui.available_width() - browse_width - drop_width - spacing * 2.0).max(120.0);

    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(location)
                .margin(Margin::symmetric(10, 7))
                .font(egui::TextStyle::Monospace)
                .desired_width(input_width),
        )
        .labelled_by(label_id);

        // Quick recent-locations dropdown
        let popup_id = egui::Id::unique(("recent_ws", id_salt));
        let drop_btn = ui.add_sized([drop_width, 30.0], egui::Button::new(RichText::new(icon::DOWN).font(icon_font(12.0))));
        drop_btn.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("Recent folders")));
        egui::Popup::menu(&drop_btn).id(popup_id).show(|ui| {
            ui.set_min_width(280.0);
            let default_ws = project::default_workspace();
            let mut choices: Vec<(PathBuf, bool)> = Vec::new();
            for p in &cfg.recent_workspaces {
                if !choices.iter().any(|(c, _)| c == p) {
                    choices.push((p.clone(), p == &default_ws));
                }
            }
            if !choices.iter().any(|(c, _)| c == &default_ws) {
                choices.push((default_ws.clone(), true));
            }
            for (path, is_default) in choices {
                let is_current = Path::new(location.trim()) == path;
                let mut text = path.display().to_string();
                if is_default {
                    text = format!("{text}  ({})", t!("Default"));
                }
                if ui.selectable_label(is_current, text).clicked() {
                    *location = path.display().to_string();
                    ui.close();
                }
            }
        });

        // Native OS folder picker
        let browse_label = format!("{}  {}", icon::FOLDER_OPEN, t!("Browse…"));
        let browse_btn = ui.add_sized([browse_width, 30.0], egui::Button::new(browse_label));
        if browse_btn.clicked() {
            let start = PathBuf::from(location.trim());
            let dir = if start.is_dir() { start } else { project::active_workspace(cfg) };
            let _ = std::fs::create_dir_all(&dir);
            if let Some(picked) = rfd::FileDialog::new().set_title(t!("Choose parent folder")).set_directory(dir).pick_folder() {
                browsed = Some(picked);
            }
        }
    });
    browsed
}

/// Draws a small shortcut keycap badge (e.g. `Ctrl+N`) aligned right.
pub fn shortcut_badge(ui: &egui::Ui, rect: egui::Rect, text: &str) {
    let v = ui.visuals();
    let font = FontId::monospace(10.5);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, v.weak_text_color());
    let badge_size = galley.size() + vec2(10.0, 5.0);
    let badge_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - badge_size.x / 2.0 - 4.0, rect.center().y), badge_size);
    ui.painter().rect_filled(badge_rect, CornerRadius::same(3), v.widgets.inactive.weak_bg_fill);
    ui.painter().rect_stroke(badge_rect, CornerRadius::same(3), v.widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
    ui.painter().galley(badge_rect.center() - galley.size() / 2.0, galley, v.weak_text_color());
}

/// Renders a subtle muted helper caption.
pub fn helper_text(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(ui.visuals().weak_text_color()));
}
