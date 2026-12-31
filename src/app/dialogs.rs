// The windows that ask for something, such as the name of a new project.

use super::*;

pub enum PendingProgramInstall {
    Starter(String),
    Remote(plugins::catalog::RemoteCatalogEntry),
    LocalZip(PathBuf),
}

pub enum Dialog {
    None,
    NewProject {
        name: String,
        location: String,
        gallery: view::Gallery,
        error: Option<String>,
        first: bool,
    },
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
    /// Install, enable, disable, or remove plugins.
    Plugins,
    /// Explicit user agreement before downloading and installing an external plugin program.
    ConfirmPluginProgram(PendingProgramInstall),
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
            Dialog::Plugins => {
                if self.plugins_dialog(ctx) {
                    self.dialog = Dialog::Plugins;
                }
            }
            Dialog::ConfirmPluginProgram(pending) => {
                let mut agree = false;
                let mut cancel = false;
                let asset = plugins::pandoc::platform_asset();
                let response = theme::dialog(ctx, "Confirm plugin program").show(ctx, |ui| {
                    theme::dialog_title(ui, t!("Install Pandoc for Word export?"), 460.0);
                    ui.label(t!(
                        "Export as Word (.docx) downloads and runs the external program Pandoc {version} from GitHub Releases.",
                        version = plugins::pandoc::PANDOC_VERSION
                    ));
                    ui.add_space(8.0);
                    if let Some(asset) = asset {
                        ui.label(t!("rustyteX verifies both the download and the Pandoc program with SHA-256 before running it:"));
                        ui.add_space(4.0);
                        ui.label(RichText::new(asset.binary_sha256).monospace().size(11.5).color(ui.visuals().weak_text_color()));
                    } else {
                        ui.label(RichText::new(t!("No Pandoc download is available for this system.")).color(ui.visuals().error_fg_color));
                    }
                    ui.add_space(14.0);
                    theme::dialog_buttons(ui, |ui| {
                        agree = theme::primary_button(ui, asset.is_some(), t!("Agree and install")).clicked();
                        cancel = ui.button(t!("Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    });
                });
                if agree {
                    self.dialog = Dialog::Plugins;
                    let ctx_bg = ctx.clone();
                    match dlg {
                        Dialog::ConfirmPluginProgram(PendingProgramInstall::Starter(id)) => {
                            match self.plugins.install_starter(&id, move || ctx_bg.request_repaint()) {
                                Ok(true) => {
                                    self.cfg.disabled_plugins.remove(&id);
                                    self.language_for = None;
                                    save_config(&self.cfg);
                                    self.toast(t!("Plugin installed."), false);
                                }
                                Ok(false) => {}
                                Err(e) => {
                                    self.plugins.last_error = Some(e.clone());
                                    self.toast(e, true);
                                }
                            }
                        }
                        Dialog::ConfirmPluginProgram(PendingProgramInstall::Remote(entry)) => {
                            if let Err(e) = self.plugins.install_remote(entry, move || ctx_bg.request_repaint()) {
                                self.plugins.last_error = Some(e.clone());
                                self.toast(e, true);
                            }
                        }
                        Dialog::ConfirmPluginProgram(PendingProgramInstall::LocalZip(zip_path)) => {
                            match self.plugins.install_local_tool_zip(zip_path, move || ctx_bg.request_repaint()) {
                                Ok(true) => {
                                    self.language_for = None;
                                    self.toast(t!("Plugin installed."), false);
                                }
                                Ok(false) => {}
                                Err(e) => {
                                    self.plugins.last_error = Some(e.clone());
                                    self.toast(e, true);
                                }
                            }
                        }
                        _ => {}
                    }
                } else if cancel || response.should_close() {
                    let _ = pending;
                    self.dialog = Dialog::Plugins;
                } else {
                    self.dialog = dlg;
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
            Dialog::NewProject { name, location, gallery, error, first } => {
                let mut keep = true;
                let mut create = false;
                theme::dialog(ctx, "New project").show(ctx, |ui| {
                    let screen = ctx.content_rect().size();
                    theme::dialog_title(ui, t!("New project"), (screen.x - 80.0).min(700.0));
                    if let Err(e) = gallery.show(ui, (screen.y - 380.0).clamp(150.0, 380.0)) {
                        *error = Some(e);
                    }
                    ui.add_space(10.0);
                    let label = ui.label(RichText::new(t!("Project name")).weak()).id;
                    let resp =
                        ui.add(egui::TextEdit::singleline(name).hint_text(t!("My thesis")).desired_width(f32::INFINITY)).labelled_by(label);
                    if *first {
                        resp.request_focus();
                        *first = false;
                    }
                    ui.add_space(8.0);
                    let label = ui.label(RichText::new(t!("Location")).weak()).id;
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(location).desired_width(ui.available_width() - 90.0)).labelled_by(label);
                        if ui.button(t!("Browse…")).clicked() {
                            let start = PathBuf::from(location.trim());
                            if let Some(dir) = rfd::FileDialog::new()
                                .set_title(t!("Choose parent folder"))
                                .set_directory(if start.is_dir() { start } else { project::default_workspace() })
                                .pick_folder()
                            {
                                *location = dir.display().to_string();
                            }
                        }
                    });
                    if let Some(err) = error {
                        ui.add_space(8.0);
                        ui.label(RichText::new(err.as_str()).color(ui.visuals().error_fg_color));
                    }
                    ui.add_space(14.0);
                    let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                    theme::dialog_buttons(ui, |ui| {
                        create = theme::primary_button(ui, true, t!("Create project")).clicked() || enter;
                        keep = !(ui.button(t!("Cancel")).clicked() || escape);
                    });
                });
                if create {
                    let parent = PathBuf::from(location.trim());
                    match create_project(&parent, name, gallery.chosen()) {
                        Ok(dir) => {
                            keep = false;
                            self.open_project(dir, ctx, true);
                        }
                        Err(e) => *error = Some(e),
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

    pub fn plugins_dialog(&mut self, ctx: &egui::Context) -> bool {
        let p = &self.colors();
        let mut keep = true;
        let mut install_starter: Option<String> = None;
        let mut install_remote: Option<plugins::catalog::RemoteCatalogEntry> = None;
        let mut confirm_program: Option<PendingProgramInstall> = None;
        let mut refresh_catalog = false;
        let mut browse_online = false;
        let mut cancel_download = false;
        let mut toggle_id: Option<String> = None;
        let mut remove_id: Option<String> = None;
        let mut install_zip = false;
        let mut open_folder = false;

        let response = theme::dialog(ctx, "Plugins").show(ctx, |ui| {
            let width = (ctx.content_rect().width() - 80.0).clamp(420.0, 620.0);
            theme::dialog_title(ui, t!("Plugins"), width);
            ui.label(
                RichText::new(t!("Optional offline extensions: asset packs, external tools, and sandboxed WebAssembly modules."))
                    .color(p.muted),
            );
            ui.add_space(10.0);

            if let Some(err) = self.plugins.last_error.clone() {
                ui.label(RichText::new(err).color(p.error));
                ui.add_space(8.0);
            }

            let busy_id = self.plugins.installing.as_ref().map(|j| j.plugin_id.clone());
            egui::ScrollArea::vertical().id_salt("plugins_list").max_height(360.0).show(ui, |ui| {
                for entry in &plugins::catalog::STARTER_CATALOG {
                    let installed = self.plugins.find(entry.id);
                    let disabled = self.cfg.disabled_plugins.contains(entry.id);
                    let is_busy = busy_id.as_deref() == Some(entry.id);
                    egui::Frame::new()
                        .fill(p.raised)
                        .corner_radius(egui::CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(theme::semibold(lang::name(entry.name)));
                                ui.label(RichText::new(format!("v{}", entry.version)).size(12.0).color(p.muted));
                                ui.label(RichText::new(format!("• {}", entry.tier.label())).size(12.0).color(p.muted));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if is_busy {
                                        if ui.button(t!("Cancel")).clicked() {
                                            cancel_download = true;
                                        }
                                    } else if let Some(inst) = installed {
                                        if ui.button(t!("Remove")).clicked() {
                                            remove_id = Some(inst.manifest.id.clone());
                                        }
                                        let label = if disabled { t!("Enable") } else { t!("Disable") };
                                        if ui.button(label).clicked() {
                                            toggle_id = Some(inst.manifest.id.clone());
                                        }
                                    } else if theme::primary_button(ui, busy_id.is_none(), t!("Install")).clicked() {
                                        if entry.tier == plugins::Tier::Tool {
                                            confirm_program = Some(PendingProgramInstall::Starter(entry.id.to_owned()));
                                        } else {
                                            install_starter = Some(entry.id.to_owned());
                                        }
                                    }
                                });
                            });
                            ui.add_space(4.0);
                            ui.label(RichText::new(lang::name(entry.summary)).size(12.5).color(p.muted));
                            if is_busy {
                                if let Some(job) = &self.plugins.installing {
                                    ui.add_space(6.0);
                                    if job.installing {
                                        ui.horizontal(|ui| {
                                            ui.add(egui::Spinner::new().size(14.0));
                                            ui.label(RichText::new(t!("Installing…")).size(12.0).color(p.muted));
                                        });
                                    } else if let Some(total) = job.total {
                                        let frac = (job.downloaded as f32 / total as f32).clamp(0.0, 1.0);
                                        let mb = |b: u64| lang::decimal(b as f64 / (1024.0 * 1024.0), 1);
                                        ui.horizontal(|ui| {
                                            ui.add(egui::ProgressBar::new(frac).desired_width(180.0).show_percentage());
                                            ui.label(
                                                RichText::new(format!("{} / {} MB", mb(job.downloaded), mb(total)))
                                                    .size(12.0)
                                                    .color(p.muted),
                                            );
                                        });
                                    } else {
                                        ui.horizontal(|ui| {
                                            ui.add(egui::Spinner::new().size(14.0));
                                            ui.label(RichText::new(t!("Downloading…")).size(12.0).color(p.muted));
                                        });
                                    }
                                }
                            } else if entry.id == "word-export" {
                                ui.add_space(3.0);
                                let note = if installed.is_some_and(|i| i.pandoc_verified) {
                                    t!("Pandoc {version} installed (SHA-256 verified)", version = plugins::pandoc::PANDOC_VERSION)
                                } else if installed.is_some() {
                                    t!(
                                        "Pandoc {version} not installed yet — click Export as Word to review and install.",
                                        version = plugins::pandoc::PANDOC_VERSION
                                    )
                                } else {
                                    t!(
                                        "Requires your agreement to download Pandoc {version} (SHA-256 verified).",
                                        version = plugins::pandoc::PANDOC_VERSION
                                    )
                                };
                                ui.label(RichText::new(note).size(12.0).color(p.muted));
                            }
                        });
                    ui.add_space(8.0);
                }

                for entry in self.plugins.remote_catalog.iter() {
                    if plugins::catalog::STARTER_CATALOG.iter().any(|c| c.id == entry.id) {
                        continue;
                    }
                    let installed = self.plugins.find(&entry.id);
                    let disabled = self.cfg.disabled_plugins.contains(&entry.id);
                    let is_busy = busy_id.as_deref() == Some(entry.id.as_str());
                    egui::Frame::new()
                        .fill(p.raised)
                        .corner_radius(egui::CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(theme::semibold(&entry.name));
                                ui.label(RichText::new(format!("v{}", entry.version)).size(12.0).color(p.muted));
                                ui.label(RichText::new(format!("• {}", entry.tier.label())).size(12.0).color(p.muted));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if is_busy {
                                        if ui.button(t!("Cancel")).clicked() {
                                            cancel_download = true;
                                        }
                                    } else if let Some(inst) = installed {
                                        if ui.button(t!("Remove")).clicked() {
                                            remove_id = Some(inst.manifest.id.clone());
                                        }
                                        let label = if disabled { t!("Enable") } else { t!("Disable") };
                                        if ui.button(label).clicked() {
                                            toggle_id = Some(inst.manifest.id.clone());
                                        }
                                    } else if theme::primary_button(ui, busy_id.is_none(), t!("Install")).clicked() {
                                        if entry.tier == plugins::Tier::Tool {
                                            confirm_program = Some(PendingProgramInstall::Remote(entry.clone()));
                                        } else {
                                            install_remote = Some(entry.clone());
                                        }
                                    }
                                });
                            });
                            if !entry.summary.is_empty() {
                                ui.add_space(4.0);
                                ui.label(RichText::new(&entry.summary).size(12.5).color(p.muted));
                            }
                            if is_busy {
                                if let Some(job) = &self.plugins.installing {
                                    ui.add_space(6.0);
                                    if job.installing {
                                        ui.horizontal(|ui| {
                                            ui.add(egui::Spinner::new().size(14.0));
                                            ui.label(RichText::new(t!("Installing…")).size(12.0).color(p.muted));
                                        });
                                    } else if let Some(total) = job.total {
                                        let frac = (job.downloaded as f32 / total as f32).clamp(0.0, 1.0);
                                        let mb = |b: u64| lang::decimal(b as f64 / (1024.0 * 1024.0), 1);
                                        ui.horizontal(|ui| {
                                            ui.add(egui::ProgressBar::new(frac).desired_width(180.0).show_percentage());
                                            ui.label(
                                                RichText::new(format!("{} / {} MB", mb(job.downloaded), mb(total)))
                                                    .size(12.0)
                                                    .color(p.muted),
                                            );
                                        });
                                    } else {
                                        ui.horizontal(|ui| {
                                            ui.add(egui::Spinner::new().size(14.0));
                                            ui.label(RichText::new(t!("Downloading…")).size(12.0).color(p.muted));
                                        });
                                    }
                                }
                            }
                        });
                    ui.add_space(8.0);
                }

                for inst in &self.plugins.installed {
                    if plugins::catalog::STARTER_CATALOG.iter().any(|c| c.id == inst.manifest.id)
                        || self.plugins.remote_catalog.iter().any(|c| c.id == inst.manifest.id)
                    {
                        continue;
                    }
                    let disabled = self.cfg.disabled_plugins.contains(&inst.manifest.id);
                    egui::Frame::new()
                        .fill(p.raised)
                        .corner_radius(egui::CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(theme::semibold(&inst.manifest.name));
                                ui.label(RichText::new(format!("v{}", inst.manifest.version)).size(12.0).color(p.muted));
                                ui.label(RichText::new(format!("• {}", inst.manifest.tier.label())).size(12.0).color(p.muted));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.button(t!("Remove")).clicked() {
                                        remove_id = Some(inst.manifest.id.clone());
                                    }
                                    let label = if disabled { t!("Enable") } else { t!("Disable") };
                                    if ui.button(label).clicked() {
                                        toggle_id = Some(inst.manifest.id.clone());
                                    }
                                });
                            });
                            if !inst.manifest.summary.is_empty() {
                                ui.add_space(4.0);
                                ui.label(RichText::new(&inst.manifest.summary).size(12.5).color(p.muted));
                            }
                        });
                    ui.add_space(8.0);
                }
            });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(t!("Install from ZIP…")).clicked() {
                    install_zip = true;
                }
                if ui.button(t!("Open plugins folder")).clicked() {
                    open_folder = true;
                }
                if self.plugins.fetching_catalog {
                    ui.add(egui::Spinner::new().size(14.0));
                } else if ui.button(t!("Refresh")).clicked() {
                    refresh_catalog = true;
                }
                if ui.button(t!("Browse online")).clicked() {
                    browse_online = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t!("Close")).clicked() {
                        keep = false;
                    }
                });
            });
        });

        if response.should_close() {
            keep = false;
        }
        if cancel_download {
            self.plugins.cancel_install();
        }
        if refresh_catalog {
            let ctx_bg = ctx.clone();
            self.plugins.refresh_catalog(true, move || ctx_bg.request_repaint());
        }
        if browse_online {
            ctx.open_url(egui::OpenUrl::new_tab(plugins::catalog::PLUGINS_WEB_URL));
        }
        if let Some(entry) = install_remote {
            let ctx_bg = ctx.clone();
            if let Err(e) = self.plugins.install_remote(entry, move || ctx_bg.request_repaint()) {
                self.plugins.last_error = Some(e.clone());
                self.toast(e, true);
            }
        }
        if let Some(id) = install_starter {
            let ctx_bg = ctx.clone();
            match self.plugins.install_starter(&id, move || ctx_bg.request_repaint()) {
                Ok(true) => {
                    self.cfg.disabled_plugins.remove(&id);
                    self.language_for = None;
                    save_config(&self.cfg);
                    self.toast(t!("Plugin installed."), false);
                }
                Ok(false) => {}
                Err(e) => {
                    self.plugins.last_error = Some(e.clone());
                    self.toast(e, true);
                }
            }
        }
        if let Some(id) = toggle_id {
            if !self.cfg.disabled_plugins.remove(&id) {
                self.cfg.disabled_plugins.insert(id);
            }
            self.language_for = None;
            save_config(&self.cfg);
        }
        if let Some(id) = remove_id {
            match self.plugins.remove(&id) {
                Ok(()) => {
                    self.cfg.disabled_plugins.remove(&id);
                    self.language_for = None;
                    save_config(&self.cfg);
                    self.toast(t!("Plugin removed."), false);
                }
                Err(e) => self.toast(e, true),
            }
        }
        if install_zip {
            if let Some(zip_path) =
                rfd::FileDialog::new().set_title(t!("Install plugin ZIP")).add_filter("ZIP archive", &["zip"]).pick_file()
            {
                match plugins::download::peek_zip_manifest(&zip_path) {
                    Ok(manifest) if manifest.tier == plugins::Tier::Tool => {
                        confirm_program = Some(PendingProgramInstall::LocalZip(zip_path));
                    }
                    Ok(_) => match self.plugins.prepare_folder().and_then(|dir| plugins::download::install_zip(&zip_path, &dir)) {
                        Ok(manifest) => {
                            self.cfg.disabled_plugins.remove(&manifest.id);
                            self.plugins.refresh();
                            self.language_for = None;
                            save_config(&self.cfg);
                            self.toast(t!("Installed {name}.", name = manifest.name), false);
                        }
                        Err(e) => {
                            self.plugins.last_error = Some(e.clone());
                            self.toast(e, true);
                        }
                    },
                    Err(e) => {
                        self.plugins.last_error = Some(e.clone());
                        self.toast(e, true);
                    }
                }
            }
        }
        if open_folder {
            match self.plugins.prepare_folder().and_then(|dir| store::show_folder(&dir)) {
                Ok(()) => {}
                Err(e) => self.toast(e, true),
            }
        }
        if let Some(pending) = confirm_program {
            self.dialog = Dialog::ConfirmPluginProgram(pending);
            return false;
        }
        keep
    }
}
