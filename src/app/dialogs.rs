// The windows that ask for something, such as the name of a new project.

use super::*;

pub struct ImportZipForm {
    pub zip_path: String,
    pub placement: crate::placement::PlacementPicker,
    pub error: Option<String>,
}

impl ImportZipForm {
    pub fn new(cfg: &Config, initial_zip: Option<PathBuf>) -> Self {
        let initial_name = initial_zip.as_deref().and_then(|p| p.file_stem()).and_then(|s| s.to_str()).unwrap_or("").trim().to_owned();
        let zip_path = initial_zip.map(|p| p.display().to_string()).unwrap_or_default();
        Self { zip_path, placement: crate::placement::PlacementPicker::new(cfg, &initial_name), error: None }
    }
}

pub enum Dialog {
    None,
    NewProject {
        name: String,
        placement: crate::placement::PlacementPicker,
        gallery: view::Gallery,
        error: Option<String>,
        first: bool,
    },
    ImportZip(ImportZipForm),
    NewFile {
        name: String,
        error: Option<String>,
        first: bool,
    },
    Table(tools::TableEditor),
    Git,
    Clone(sync::CloneForm),
    Share(share::ShareForm),
    /// Confirms replacing in all files.
    ReplaceAll,
    /// The text of a report, which the user can change.
    Report(String),
}

impl App {
    pub fn dialogs(&mut self, ctx: &egui::Context) {
        let mut dlg = std::mem::replace(&mut self.dialog, Dialog::None);
        match &mut dlg {
            Dialog::None => {}
            Dialog::Table(editor) => {
                if self.table_dialog(ctx, editor) {
                    self.dialog = dlg;
                }
            }
            Dialog::Git => {
                if self.git_dialog(ctx) {
                    self.dialog = Dialog::Git;
                }
            }
            Dialog::Share(form) => {
                if self.share_dialog(ctx, form) {
                    self.dialog = dlg;
                }
            }
            Dialog::Clone(form) => {
                if self.clone_dialog(ctx, form) {
                    self.dialog = dlg;
                }
            }
            Dialog::Report(text) => {
                if self.report_dialog(ctx, text) {
                    self.dialog = Dialog::Report(std::mem::take(text));
                }
            }
            Dialog::ReplaceAll => {
                let files = self.find.hits.iter().map(|h| &h.file).collect::<HashSet<_>>().len();
                let mut replace = false;
                let mut keep = true;
                let response = theme::dialog(ctx, "Replace").show(ctx, |ui| {
                    theme::dialog_title(ui, t!("Replace in all files?"), 400.0);
                    let (query, with) = (&self.find.query, &self.find.with);
                    ui.label(t!("\"{query}\" becomes \"{with}\" in {files} files. This cannot be undone.", query, with, files));
                    ui.add_space(14.0);
                    theme::dialog_buttons(ui, |ui| {
                        replace = theme::primary_button(ui, true, t!("Replace all")).clicked();
                        keep = !ui.button(t!("Cancel")).clicked();
                    });
                });
                if replace {
                    self.replace_in_project();
                } else if keep && !response.should_close() {
                    self.dialog = Dialog::ReplaceAll;
                }
            }
            Dialog::NewProject { name, placement, gallery, error, first } => {
                let mut keep = true;
                let mut create = false;
                let response = theme::dialog(ctx, "New project").show(ctx, |ui| {
                    let screen = ctx.content_rect().size();
                    if theme::dialog_header(ui, t!("New project"), (screen.x - 80.0).min(700.0)) {
                        keep = false;
                    }
                    if let Err(e) = gallery.show(ui, (screen.y - 430.0).clamp(140.0, 340.0)) {
                        *error = Some(e);
                    }
                    ui.add_space(10.0);
                    let label = ui.label(RichText::new(t!("Project name")).weak()).id;
                    let resp = ui
                        .add(
                            egui::TextEdit::singleline(name)
                                .hint_text(t!("My thesis"))
                                .margin(egui::Margin::symmetric(10, 7))
                                .desired_width(f32::INFINITY),
                        )
                        .labelled_by(label);
                    if *first {
                        resp.request_focus();
                        *first = false;
                    }
                    if resp.changed() {
                        placement.set_auto_name(name);
                    }
                    ui.add_space(8.0);
                    placement.show(ui, &self.cfg, t!("Location (parent folder)"), t!("Folder name"), t!("my-thesis"), "new_project");
                    if let Some(err) = error {
                        ui.add_space(8.0);
                        ui.label(RichText::new(err.as_str()).color(ui.visuals().error_fg_color));
                    }
                    ui.add_space(14.0);
                    let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                    let can_create = !name.trim().is_empty() && placement.can_submit();
                    theme::dialog_buttons(ui, |ui| {
                        create = theme::primary_button(ui, can_create, t!("Create project")).clicked() || (enter && can_create);
                        keep &= !(ui.button(t!("Cancel")).clicked() || escape);
                    });
                });
                if response.should_close() {
                    keep = false;
                }
                if create {
                    let target = placement.target_path();
                    let title = name.trim();
                    let parent = placement.parent_for_memory();
                    let leaf = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let result = if target.exists() && !project::folder_is_empty(&target) {
                        Err(t!("Folder already exists and is not empty: {folder}", folder = target.display()))
                    } else if let Some(problem) = project::wrong_name(&leaf) {
                        Err(problem)
                    } else {
                        gallery.chosen().create(&target, title).map(|()| target)
                    };
                    match result {
                        Ok(dir) => {
                            keep = false;
                            project::remember_workspace(&mut self.cfg, &parent);
                            self.open_project(dir, ctx, true);
                        }
                        Err(e) => *error = Some(e),
                    }
                }
                if keep {
                    self.dialog = dlg;
                }
            }
            Dialog::ImportZip(form) => {
                let mut keep = true;
                let mut start_import = false;
                let response = theme::dialog(ctx, "Import ZIP").show(ctx, |ui| {
                    if theme::dialog_header(ui, t!("Import ZIP"), 500.0) {
                        keep = false;
                    }
                    let label = ui.label(RichText::new(t!("ZIP archive")).weak()).id;
                    let browse_w = 96.0;
                    let spacing = ui.spacing().item_spacing.x;
                    let input_w = (ui.available_width() - browse_w - spacing).max(160.0);
                    ui.horizontal(|ui| {
                        let resp = ui
                            .add(
                                egui::TextEdit::singleline(&mut form.zip_path)
                                    .hint_text(t!("Choose a .zip file…"))
                                    .margin(egui::Margin::symmetric(10, 7))
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(input_w),
                            )
                            .labelled_by(label);
                        if resp.changed() {
                            if let Some(stem) = Path::new(form.zip_path.trim()).file_stem().and_then(|s| s.to_str()) {
                                form.placement.set_auto_name(stem);
                            }
                        }
                        let btn = format!("{}  {}", theme::icon::FOLDER_OPEN, t!("Browse…"));
                        if ui.add_sized([browse_w, 30.0], egui::Button::new(btn)).clicked() {
                            let start = {
                                let p = Path::new(form.zip_path.trim());
                                p.parent().filter(|d| d.is_dir()).map(Path::to_path_buf).unwrap_or_else(project::downloads_folder)
                            };
                            if let Some(zip) = rfd::FileDialog::new()
                                .set_title(t!("Import project ZIP"))
                                .add_filter("ZIP archive", &["zip"])
                                .set_directory(start)
                                .pick_file()
                            {
                                if let Some(stem) = zip.file_stem().and_then(|s| s.to_str()) {
                                    form.placement.set_auto_name(stem);
                                }
                                form.zip_path = zip.display().to_string();
                                form.error = None;
                            }
                        }
                    });
                    ui.add_space(10.0);
                    form.placement.show(ui, &self.cfg, t!("Location (parent folder)"), t!("Folder name"), "my-project", "import_zip");
                    if let Some(err) = &form.error {
                        ui.add_space(8.0);
                        ui.label(RichText::new(err.as_str()).color(ui.visuals().error_fg_color));
                    }
                    ui.add_space(14.0);
                    let zip_ok = !form.zip_path.trim().is_empty() && Path::new(form.zip_path.trim()).is_file();
                    let can_import = zip_ok && form.placement.can_submit();
                    theme::dialog_buttons(ui, |ui| {
                        start_import = theme::primary_button(ui, can_import, t!("Import")).clicked();
                        keep &= !ui.button(t!("Cancel")).clicked();
                    });
                });
                if response.should_close() {
                    keep = false;
                }
                if start_import {
                    let zip = PathBuf::from(form.zip_path.trim());
                    let target = form.placement.target_path();
                    let parent = form.placement.parent_for_memory();
                    if !zip.is_file() {
                        form.error = Some(t!("Choose an existing ZIP archive.").to_owned());
                    } else {
                        keep = false;
                        project::remember_workspace(&mut self.cfg, &parent);
                        self.import_into(&zip, target, ctx);
                    }
                }
                if keep {
                    self.dialog = dlg;
                }
            }
            Dialog::NewFile { name, error, first } => {
                let mut keep = true;
                let mut create = false;
                theme::dialog(ctx, "New file").show(ctx, |ui| {
                    theme::dialog_title(ui, t!("New file"), 420.0);
                    let label = ui.label(RichText::new(t!("Name, with a folder if needed")).weak()).id;
                    let resp =
                        ui.add(egui::TextEdit::singleline(name).hint_text("chapter1.tex").desired_width(f32::INFINITY)).labelled_by(label);
                    if *first {
                        resp.request_focus();
                        *first = false;
                    }
                    if let Some(err) = error {
                        ui.add_space(8.0);
                        ui.label(RichText::new(err.as_str()).color(ui.visuals().error_fg_color));
                    }
                    ui.add_space(14.0);
                    let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                    theme::dialog_buttons(ui, |ui| {
                        create = theme::primary_button(ui, true, t!("Create file")).clicked() || enter;
                        keep = !(ui.button(t!("Cancel")).clicked() || escape);
                    });
                });
                if create {
                    let rel = name.trim().replace('\\', "/");
                    let valid = !rel.is_empty()
                        && !rel.starts_with('/')
                        && !rel.contains(':')
                        && rel.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
                    if !valid {
                        *error = Some(t!("Enter a valid relative path such as chapter1.tex or sections/intro.tex.").into());
                    } else if let Some(problem) = rel.split('/').find_map(project::wrong_name) {
                        *error = Some(problem);
                    } else if !is_text(&rel) {
                        *error = Some(t!("Use a text/LaTeX extension: .tex, .bib, .sty, .cls, .txt or .md.").into());
                    } else if let Some(p) = self.project.as_ref() {
                        let path = p.root.join(&rel);
                        if path.exists() {
                            *error = Some(t!("A file with this name already exists.").into());
                        } else {
                            let res = path.parent().map(fs::create_dir_all).transpose().and_then(|_| fs::write(&path, b""));
                            match res {
                                Ok(()) => {
                                    keep = false;
                                    let rel2 = rel.clone();
                                    if let Some(p) = self.project.as_mut() {
                                        p.refresh();
                                    }
                                    self.select_file(&rel2);
                                }
                                Err(e) => *error = Some(t!("Could not create the file: {reason}.", reason = store::reason(&e))),
                            }
                        }
                    }
                }
                if keep {
                    self.dialog = dlg;
                }
            }
        }
    }

    pub fn about_window(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let mut close = false;
        let response = theme::dialog(ctx, "About").show(ctx, |ui| {
            theme::dialog_title(ui, "rustyteX", 380.0);
            ui.label(t!("Version {version}", version = env!("CARGO_PKG_VERSION")));
            ui.label(t!("An offline LaTeX reader and editor for Windows and Linux."));
            ui.hyperlink_to(t!("Project page"), env!("CARGO_PKG_REPOSITORY"));
            ui.add_space(8.0);
            if !update::from_store() {
                if ui.checkbox(&mut self.cfg.check_updates, t!("Check for updates at startup")).changed() {
                    save_config(&self.cfg);
                }
                ui.add_space(4.0);
                let mut check_now = false;
                let mut start_update = false;
                let kind = self.effective_install_kind();
                let status = self.update_status.clone();
                match &status {
                    update::Status::Checking => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.label(RichText::new(t!("Checking for updates…")).weak());
                        });
                    }
                    update::Status::Downloading { version, .. } => {
                        ui.label(RichText::new(t!("Downloading rustyteX {version}…", version)).weak());
                    }
                    update::Status::Installing(version) => {
                        ui.label(RichText::new(t!("Installing rustyteX {version}…", version)).weak());
                    }
                    _ => {
                        if let Some(version) = self.update.clone() {
                            ui.horizontal(|ui| {
                                ui.label(t!("rustyteX {version} is available", version));
                                if kind.supports_in_app() {
                                    start_update = theme::primary_button(ui, true, t!("Update")).clicked();
                                } else if ui.button(t!("Download")).clicked() {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(update::RELEASES_URL));
                                }
                            });
                        } else {
                            ui.horizontal(|ui| {
                                check_now = ui.button(t!("Check for updates")).clicked();
                                match &status {
                                    update::Status::UpToDate => {
                                        ui.label(RichText::new(t!("You have the latest version.")).weak());
                                    }
                                    update::Status::CheckFailed(message) => {
                                        ui.label(RichText::new(message).color(ui.visuals().error_fg_color));
                                    }
                                    _ => {}
                                }
                            });
                        }
                    }
                }
                if check_now {
                    self.check_updates_manual(ctx);
                }
                if start_update {
                    self.show_about = false;
                    self.start_update(ctx);
                }
            }
            ui.add_space(8.0);
            ui.separator();
            if let Some(bin) = &self.texbin {
                ui.label(self.tex_version.get().map_or(t!("Looking for the version…"), String::as_str));
                ui.label(RichText::new(bin.display().to_string()).weak());
            } else {
                ui.label(t!("TeX is not installed."));
                ui.label(RichText::new(no_tex_help()).weak());
            }
            ui.add_space(12.0);
            theme::dialog_buttons(ui, |ui| close = ui.button(t!("Close")).clicked());
        });
        if close || response.should_close() {
            self.show_about = false;
        }
    }
}
