// Everything that menus, keys and the command palette can do.

use super::*;

pub enum TopAction {
    NewProject,
    NewFile,
    OpenFolder,
    OpenRecent(PathBuf),
    OpenExample,
    CloseProject,
    ImportZip,
    ExportZip,
    Save,
    ExportPdf,
    About,
    CheckUpdates,
    Report,
    Quit,
    Compile,
    Palette,
    Find,
    Replace,
    FindInProject,
    ShowInPdf,
    Present,
    Focus,
    ToggleFiles,
    ToggleOutline,
    TogglePdf,
    ToggleThumbs,
    ToggleLog,
    ToggleLive,
    ToggleVisual,
    SwitchTheme,
    FontSize(f32),
    Spelling(Language),
    OpenFile(String),
    GoTo(String, usize),
    CloseTab,
    Tool(tools::Tool),
    Git,
    Clone(git::Host),
    Share,
    ManagePlugins,
    RunPlugin(String),
    InsertSnippet(String),
}

impl App {
    pub fn handle_action(&mut self, action: TopAction, ctx: &egui::Context) {
        match action {
            TopAction::NewProject => {
                let ws = project::default_workspace();
                let extra = self.plugins.enabled_templates(&self.cfg.disabled_plugins);
                self.dialog = Dialog::NewProject {
                    name: String::new(),
                    location: ws.display().to_string(),
                    gallery: view::Gallery::with_extra("article", extra),
                    error: None,
                    first: true,
                };
            }
            TopAction::NewFile => {
                if self.project.is_some() {
                    self.dialog = Dialog::NewFile { name: String::new(), error: None, first: true };
                } else {
                    self.handle_action(TopAction::NewProject, ctx);
                }
            }
            TopAction::OpenFolder => {
                let start = self
                    .project
                    .as_ref()
                    .map(|p| p.root.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| p.root.clone()))
                    .unwrap_or_else(project::default_workspace);
                if let Some(dir) = rfd::FileDialog::new().set_title(t!("Open LaTeX project folder")).set_directory(start).pick_folder() {
                    self.open_project(dir, ctx, true);
                }
            }
            TopAction::OpenRecent(path) => {
                self.open_project(path, ctx, true);
            }
            TopAction::OpenExample => self.open_example(ctx),
            TopAction::CloseProject => self.close_project(),
            TopAction::ImportZip => {
                let start = project::default_workspace();
                let _ = fs::create_dir_all(&start);
                if let Some(zip) = rfd::FileDialog::new()
                    .set_title(t!("Import project ZIP"))
                    .add_filter("ZIP archive", &["zip"])
                    .set_directory(&start)
                    .pick_file()
                {
                    self.import(&zip, ctx);
                }
            }
            TopAction::ExportZip => {
                let Some((root, name, start)) = self.project.as_ref().map(|p| {
                    (p.root.clone(), p.name(), p.root.parent().map(|d| d.to_path_buf()).unwrap_or_else(project::default_workspace))
                }) else {
                    self.toast(t!("No project open."), true);
                    return;
                };
                let default_name = format!("{name}.zip");
                if let Some(mut path) = rfd::FileDialog::new()
                    .set_title(t!("Export project as ZIP"))
                    .add_filter("ZIP archive", &["zip"])
                    .set_directory(&start)
                    .set_file_name(&default_name)
                    .save_file()
                {
                    if path.extension().is_none() {
                        path.set_extension("zip");
                    }
                    self.export_zip(root, path, ctx);
                }
            }
            TopAction::Save => {
                if self.project.is_some() && self.save_active() {
                    self.toast(t!("File saved"), false);
                }
            }
            TopAction::ExportPdf => self.export_pdf(),
            TopAction::About => self.show_about = true,
            TopAction::CheckUpdates => self.check_updates_manual(ctx),
            TopAction::Report => self.open_report(),
            TopAction::Compile => {
                self.start_compile(ctx);
            }
            TopAction::Palette => self.palette = Some(CommandPalette::new()),
            TopAction::Find => self.open_find(false, false),
            TopAction::Replace => self.open_find(true, false),
            TopAction::FindInProject => self.open_find(self.find.replacing, true),
            TopAction::ShowInPdf => self.show_in_pdf(true),
            TopAction::Present => self.start_presentation(ctx),
            TopAction::Focus => {
                self.focus = !self.focus;
                if self.focus {
                    self.toast(t!("Press F11 or Esc to leave focus mode"), false);
                }
            }
            TopAction::ToggleFiles => self.show_files = !self.show_files,
            TopAction::ToggleOutline => self.show_outline = !self.show_outline,
            TopAction::TogglePdf => self.show_pdf = !self.show_pdf,
            TopAction::ToggleThumbs => self.show_thumbs = !self.show_thumbs,
            TopAction::ToggleLog => self.toggle_log(),
            TopAction::ToggleLive => {
                self.cfg.live_preview = !self.cfg.live_preview;
                save_config(&self.cfg);
            }
            TopAction::ToggleVisual => {
                self.cfg.visual = !self.cfg.visual;
                save_config(&self.cfg);
            }
            TopAction::SwitchTheme => self.switch_theme(),
            TopAction::FontSize(delta) => self.change_font_size(delta),
            TopAction::Spelling(language) => {
                self.cfg.spelling = language;
                self.language_for = None;
                save_config(&self.cfg);
            }
            TopAction::OpenFile(rel) => {
                self.select_file(&rel);
            }
            TopAction::GoTo(rel, line) => {
                if self.select_file(&rel) {
                    self.goto = Some(editor::Goto::Line(line));
                }
            }
            TopAction::CloseTab => match self.project.as_ref().and_then(|p| p.active.clone()) {
                Some(rel) => self.close_tab(&rel),
                None => self.close_project(),
            },
            TopAction::Tool(tool) => self.run_tool(tool, ctx),
            TopAction::Share => self.dialog = Dialog::Share(share::ShareForm::new(&self.cfg)),
            TopAction::Git => self.open_git(ctx),
            TopAction::Clone(host) => self.dialog = Dialog::Clone(sync::CloneForm::new(host)),
            TopAction::ManagePlugins => {
                self.plugins.refresh();
                if !cfg!(test) && !self.plugins.fetched_once {
                    let ctx_bg = ctx.clone();
                    self.plugins.refresh_catalog(false, move || ctx_bg.request_repaint());
                }
                self.dialog = Dialog::Plugins;
            }
            TopAction::RunPlugin(id) => self.run_plugin(&id, ctx),
            TopAction::InsertSnippet(insert) => self.insert_snippet(&insert),
            TopAction::Quit => {
                save_config(&self.cfg);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    pub fn poll_plugins(&mut self, ctx: &egui::Context) {
        if let Some(Err((message, true))) = self.plugins.poll_catalog() {
            self.toast(message, true);
        }
        if let Some(result) = self.plugins.poll() {
            match result {
                Ok(id) => {
                    self.cfg.disabled_plugins.remove(&id);
                    self.language_for = None;
                    save_config(&self.cfg);
                    self.toast(t!("Plugin installed."), false);
                }
                Err(message) => {
                    if message != t!("Download cancelled.") {
                        self.toast(message, true);
                    }
                }
            }
        }
        if self.plugins.installing.is_some() || self.plugins.fetching_catalog {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    pub fn insert_snippet(&mut self, insert: &str) {
        if self.project.as_ref().and_then(|p| p.active.as_ref()).is_none() {
            self.toast(t!("Open a file first."), false);
            return;
        }
        let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
        let range = match &self.selection {
            Some(sel) => editor::byte_at(text, sel.start)..editor::byte_at(text, sel.end),
            None => {
                let at = editor::byte_at(text, self.caret);
                at..at
            }
        };
        let (clean, cursor_off) = match insert.find('\u{0}') {
            Some(pos) => (insert.replacen('\u{0}', "", 1), pos),
            None => (insert.to_owned(), insert.len()),
        };
        self.apply(format::Edit { range, insert: clean, select: cursor_off..cursor_off }, &[]);
    }

    pub fn run_plugin(&mut self, id: &str, ctx: &egui::Context) {
        let (manifest, plugin_dir, pandoc_bin) = {
            let Some(plugin) = self.plugins.find(id) else {
                self.toast(t!("This plugin is not installed."), true);
                return;
            };
            (plugin.manifest.clone(), plugin.dir.clone(), plugin.pandoc.as_ref().map(|(p, _, _)| p.clone()))
        };
        if self.cfg.disabled_plugins.contains(id) {
            self.toast(t!("Enable this plugin first in Plugins."), false);
            return;
        }
        if self.project.is_none() {
            self.toast(t!("No project open."), true);
            return;
        }
        if !self.save_active() {
            return;
        }

        if manifest.runner == "pandoc-docx" {
            self.run_word_export(&manifest, &plugin_dir, pandoc_bin, ctx);
            return;
        }
        match manifest.tier {
            plugins::Tier::Assets => {
                self.toast(t!("This plugin provides templates, dictionaries, and snippets automatically."), false);
            }
            plugins::Tier::Wasm => self.run_wasm_plugin(&manifest, &plugin_dir, ctx),
            plugins::Tier::Tool => {
                let Some((root, name, active_rel)) = self.project.as_ref().map(|p| (p.root.clone(), p.name(), p.active.clone())) else {
                    return;
                };
                let output_path = if manifest.kind == plugins::Kind::Exporter {
                    let default_name = format!("{name}.{}", manifest.extension);
                    let Some(mut path) = rfd::FileDialog::new()
                        .set_title(lang::name(&manifest.command))
                        .add_filter(&manifest.filter_name, &[manifest.extension.as_str()])
                        .set_directory(&root)
                        .set_file_name(&default_name)
                        .save_file()
                    else {
                        return;
                    };
                    if path.extension().is_none() {
                        path.set_extension(&manifest.extension);
                    }
                    Some(path)
                } else {
                    None
                };
                let label = t!("Running {name}…", name = lang::name(&manifest.name));
                self.work(
                    ctx,
                    label,
                    move || plugins::run_generic_tool(&plugin_dir, &manifest, &root, active_rel.as_deref(), output_path.as_deref()),
                    |app, _, result| match result {
                        Ok(outcome) => app.apply_plugin_outcome(outcome, None),
                        Err((message, log)) => {
                            if !log.is_empty() {
                                app.log = log;
                                app.bottom_tab = BottomTab::Log;
                                app.show_log = true;
                            }
                            app.toast(message, true);
                        }
                    },
                );
            }
        }
    }

    fn run_word_export(&mut self, manifest: &plugins::Manifest, plugin_dir: &Path, pandoc_bin: Option<PathBuf>, ctx: &egui::Context) {
        let Some(pandoc) = pandoc_bin.or_else(|| plugins::pandoc::find_pandoc(Some(plugin_dir)).map(|(p, _, _)| p)) else {
            let ctx_bg = ctx.clone();
            match self.plugins.install_starter("word-export", move || ctx_bg.request_repaint()) {
                Ok(true) => self.toast(t!("Pandoc is ready. Click Export as Word again."), false),
                Ok(false) => self.dialog = Dialog::Plugins,
                Err(e) => {
                    self.plugins.last_error = Some(e.clone());
                    self.dialog = Dialog::Plugins;
                }
            }
            return;
        };
        let Some((root, name, main_rel, pic_folders)) = self.project.as_ref().and_then(|p| {
            let main_rel = p.document().or_else(|| p.active.clone())?;
            Some((p.root.clone(), p.name(), main_rel, self.picture_folders()))
        }) else {
            self.toast(t!("Open a .tex or .typ project to export as Word."), true);
            return;
        };
        let default_name = format!("{name}.docx");
        let Some(mut dest) = rfd::FileDialog::new()
            .set_title(lang::name(&manifest.command))
            .add_filter(t!("Word document"), &["docx"])
            .set_directory(&root)
            .set_file_name(&default_name)
            .save_file()
        else {
            return;
        };
        if dest.extension().is_none() {
            dest.set_extension("docx");
        }
        let dest_for_msg = dest.clone();
        self.work(
            ctx,
            t!("Exporting to Word…").to_owned(),
            move || plugins::pandoc::export_docx(&pandoc, &root, &main_rel, &dest, &pic_folders),
            move |app, _, result| match result {
                Ok(log) => {
                    if !log.trim().is_empty() {
                        app.log = log;
                    }
                    app.toast(t!("Word document saved to {path}", path = dest_for_msg.display()), false);
                }
                Err((message, log)) => {
                    if !log.trim().is_empty() {
                        app.log = log;
                        app.bottom_tab = BottomTab::Log;
                        app.show_log = true;
                    }
                    app.toast(message, true);
                }
            },
        );
    }

    fn run_wasm_plugin(&mut self, manifest: &plugins::Manifest, plugin_dir: &Path, ctx: &egui::Context) {
        let wasm_path = plugin_dir.join(&manifest.wasm);
        let wasm_bytes = match fs::read(&wasm_path) {
            Ok(b) => b,
            Err(e) => {
                self.toast(t!("Could not read {name}: {reason}.", name = manifest.wasm, reason = store::reason(&e)), true);
                return;
            }
        };
        let Some(project) = self.project.as_ref() else { return };
        let active_rel = project.active.clone().unwrap_or_default();
        let input_range = match (manifest.input, &self.selection) {
            (plugins::WasmInput::Selection, Some(sel)) => {
                let start = editor::byte_at(&project.buffer, sel.start);
                let end = editor::byte_at(&project.buffer, sel.end);
                Some(start..end)
            }
            _ if !project.buffer.is_empty() => Some(0..project.buffer.len()),
            _ => None,
        };
        let input = input_range.as_ref().map(|r| project.buffer[r.clone()].to_owned()).unwrap_or_default();
        let mut files = Vec::new();
        for item in project.items.iter().filter(|i| !i.is_dir && project::is_text(&i.rel)) {
            if item.rel == active_rel {
                files.push((item.rel.clone(), project.buffer.as_bytes().to_vec()));
            } else {
                let path = project.root.join(&item.rel);
                if fs::metadata(&path).is_ok_and(|m| m.len() <= project::LARGEST_SOURCE) {
                    if let Ok(bytes) = fs::read(&path) {
                        files.push((item.rel.clone(), bytes));
                    }
                }
            }
        }
        let label = t!("Running {name}…", name = lang::name(&manifest.name));
        self.work(
            ctx,
            label,
            move || plugins::wasm::run_wasm(&wasm_bytes, &active_rel, &input, files),
            move |app, _, result| match result {
                Ok(out) => {
                    let outcome = plugins::RunOutcome {
                        replace: out.replace,
                        insert: out.insert,
                        toast: out.toast,
                        log: out.log,
                        saved_bytes: out.saved_bytes,
                    };
                    app.apply_plugin_outcome(outcome, input_range);
                }
                Err(message) => app.toast(message, true),
            },
        );
    }

    pub fn apply_plugin_outcome(&mut self, outcome: plugins::RunOutcome, input_range: Option<std::ops::Range<usize>>) {
        if !outcome.log.trim().is_empty() {
            self.log = outcome.log;
            self.bottom_tab = BottomTab::Log;
            self.show_log = true;
        }
        if let Some(replacement) = outcome.replace {
            let range = input_range.unwrap_or_else(|| {
                let len = self.project.as_ref().map_or(0, |p| p.buffer.len());
                0..len
            });
            let end = replacement.len();
            self.apply(format::Edit { range, insert: replacement, select: end..end }, &[]);
        } else if let Some(insert) = outcome.insert {
            self.insert_snippet(&insert);
        }
        if let Some(bytes) = outcome.saved_bytes {
            let start = self.project.as_ref().map(|p| p.root.clone()).unwrap_or_else(project::default_workspace);
            if let Some(path) = rfd::FileDialog::new().set_title(t!("Save plugin output")).set_directory(&start).save_file() {
                match store::write(&path, &bytes) {
                    Ok(()) => self.toast(t!("Saved to {path}", path = path.display()), false),
                    Err(e) => self.toast(
                        t!(
                            "Could not save {name}: {reason}.",
                            name = path.file_name().unwrap_or_default().to_string_lossy(),
                            reason = store::reason(&e)
                        ),
                        true,
                    ),
                }
            }
        }
        if let Some((msg, is_err)) = outcome.toast {
            self.toast(msg, is_err);
        }
    }

    pub fn export_pdf(&mut self) {
        if self.drafted.is_some() {
            self.toast(t!("The rest of the document is still being compiled. Try again in a moment."), true);
            return;
        }
        let Some(pdf) = self.pdf.as_ref() else {
            self.toast(t!("Compile first to produce a PDF."), true);
            return;
        };
        let default_name = self.project.as_ref().map(|p| format!("{}.pdf", p.name())).unwrap_or_else(|| "document.pdf".into());
        let start = self.project.as_ref().map(|p| p.root.clone()).unwrap_or_else(project::default_workspace);
        if let Some(mut path) = rfd::FileDialog::new()
            .set_title(t!("Export PDF"))
            .add_filter("PDF document", &["pdf"])
            .set_directory(&start)
            .set_file_name(&default_name)
            .save_file()
        {
            if path.extension().is_none() {
                path.set_extension("pdf");
            }
            match store::write(&path, pdf.bytes.as_slice()) {
                Ok(()) => self.toast(t!("PDF saved to {path}", path = path.display()), false),
                Err(e) => self.toast(
                    t!(
                        "Could not save {name}: {reason}.",
                        name = path.file_name().unwrap_or_default().to_string_lossy(),
                        reason = store::reason(&e)
                    ),
                    true,
                ),
            }
        }
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context) {
        if !matches!(self.dialog, Dialog::None) {
            return;
        }
        if self.palette.is_some() || self.presentation.is_some() {
            return;
        }
        use egui::{Key, Modifiers};
        let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        let (ctrl, shift, none) = (Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::NONE);
        if pressed(shift, Key::P) {
            self.handle_action(TopAction::Palette, ctx);
        }
        if pressed(ctrl, Key::O) {
            self.handle_action(TopAction::OpenFolder, ctx);
        }
        if pressed(ctrl, Key::N) {
            self.handle_action(TopAction::NewFile, ctx);
        }
        // The rest needs an open project.
        if self.project.is_none() {
            return;
        }
        // Keys with Shift come first, because Ctrl+F would also accept Ctrl+Shift+F.
        for (modifiers, key, action) in [
            (shift, Key::F, TopAction::FindInProject),
            (ctrl, Key::F, TopAction::Find),
            (ctrl, Key::H, TopAction::Replace),
            (ctrl, Key::J, TopAction::ShowInPdf),
            (ctrl, Key::S, TopAction::Save),
            (ctrl, Key::W, TopAction::CloseTab),
            (shift, Key::E, TopAction::ToggleFiles),
            (ctrl, Key::E, TopAction::ExportPdf),
            (ctrl, Key::B, TopAction::Tool(Tool::Style("textbf"))),
            (ctrl, Key::I, TopAction::Tool(Tool::Style("emph"))),
            (shift, Key::M, TopAction::Tool(Tool::Formula { display: true })),
            (ctrl, Key::M, TopAction::Tool(Tool::Formula { display: false })),
            (ctrl, Key::L, TopAction::ToggleLog),
            (ctrl, Key::Enter, TopAction::Compile),
            (none, Key::F5, TopAction::Present),
            (none, Key::F11, TopAction::Focus),
        ] {
            if pressed(modifiers, key) {
                self.handle_action(action, ctx);
            }
        }
        if let Some(name) = self.project.as_ref().and_then(|p| p.active.clone()).filter(|_| self.share.is_some()) {
            if ctx.memory(|m| m.has_focus(editor::editor_id(&name))) {
                if pressed(shift, Key::Z) || pressed(ctrl, Key::Y) {
                    self.undo_shared(ctx, true);
                }
                if pressed(ctrl, Key::Z) {
                    self.undo_shared(ctx, false);
                }
            }
        }
        if pressed(shift, Key::Tab) {
            self.next_tab(-1);
        }
        if pressed(ctrl, Key::Tab) {
            self.next_tab(1);
        }
        if self.focus && !self.find.open && self.completion.is_none() && pressed(none, Key::Escape) {
            self.focus = false;
        }
        // Pick up files added or removed by other programs.
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
            self.reload_from_disk();
            self.git.refresh = true;
        }
    }
}
