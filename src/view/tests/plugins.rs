use super::*;

fn node_text(n: &egui_kittest::Node<'_>) -> Option<String> {
    let ak = n.accesskit_node();
    ak.label().or_else(|| ak.value())
}

fn has_label(ui: &Harness<'static, App>, label: &str) -> bool {
    visible_labels(ui).iter().any(|l| l.trim() == label)
}

fn click_menu(ui: &mut Harness<'static, App>, label: &str) {
    let node = ui
        .root()
        .children_recursive()
        .find(|n| node_text(n).is_some_and(|l| l.trim() == label))
        .unwrap_or_else(|| panic!("menu/button '{label}' not found in {:?}", visible_labels(ui)));
    let pos = node.rect().center();
    ui.event(Event::PointerMoved(pos));
    ui.run_steps(1);
    for pressed in [true, false] {
        ui.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        ui.run_steps(1);
    }
    ui.run_steps(3);
}

fn visible_labels(ui: &Harness<'static, App>) -> Vec<String> {
    ui.root().children_recursive().filter_map(|n| node_text(&n)).collect()
}

#[test]
fn plugins_menu_installs_toggles_and_runs_bibtex_clean() {
    let (proj_dir, mut ui) = open_app("plugins");
    let plugins_dir = project::unique_dir(&std::env::temp_dir(), "rustytex-ui-plugins");
    fs::create_dir_all(&plugins_dir).unwrap();

    // Put a messy BibTeX file in the project and open it.
    let messy = "@ARTICLE{zhao2024,\nTITLE=\"Deep Learning\",\nauthor={Zhao, Li}\n}\n\n@book{adams2020, title={Guide}}\n";
    fs::write(proj_dir.join("refs.bib"), messy).unwrap();
    ui.state_mut().project.as_mut().unwrap().refresh();
    assert!(ui.state_mut().select_file("refs.bib"));

    // Point the plugin manager at an isolated temp folder.
    ui.state_mut().plugins = crate::plugins::Manager::with_folder(plugins_dir.clone());
    ui.run_steps(3);

    // Before installing word-export, File menu must NOT show Export as Word (.docx)….
    click_menu(&mut ui, "File");
    assert!(has_label(&ui, "Close project"), "File menu should be open; visible={:?}", visible_labels(&ui));
    assert!(!has_label(&ui, "Export as Word (.docx)…"));
    click_menu(&mut ui, "File");
    assert!(!has_label(&ui, "Close project"), "File menu should be closed");

    // Install all three starter plugins (supplying a mock Pandoc 3.15 binary for word-export).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let word_bin = plugins_dir.join("word-export/bin");
        fs::create_dir_all(&word_bin).unwrap();
        let mock_pandoc = word_bin.join("pandoc");
        fs::write(&mock_pandoc, "#!/bin/sh\necho 'pandoc 3.15'\n").unwrap();
        let mut perms = fs::metadata(&mock_pandoc).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_pandoc, perms).unwrap();
        assert!(ui.state_mut().plugins.install_starter("word-export", || {}).unwrap());
    }
    assert!(ui.state_mut().plugins.install_starter("bibtex-clean", || {}).unwrap());
    assert!(ui.state_mut().plugins.install_starter("academic-starter", || {}).unwrap());
    ui.run_steps(3);

    // After installing word-export, Export as Word (.docx)… appears in the File menu.
    #[cfg(unix)]
    {
        click_menu(&mut ui, "File");
        assert!(has_label(&ui, "Close project"), "File menu should be open; visible={:?}", visible_labels(&ui));
        assert!(has_label(&ui, "Export as Word (.docx)…"));
        click_menu(&mut ui, "File");
        assert!(!has_label(&ui, "Close project"), "File menu should be closed");

        // Disabling hides it again while keeping it installed on disk.
        ui.state_mut().cfg.disabled_plugins.insert("word-export".to_owned());
        ui.run_steps(2);
        click_menu(&mut ui, "File");
        assert!(has_label(&ui, "Close project"), "File menu should be open; visible={:?}", visible_labels(&ui));
        assert!(!has_label(&ui, "Export as Word (.docx)…"));
        click_menu(&mut ui, "File");
        assert!(!has_label(&ui, "Close project"), "File menu should be closed");

        ui.state_mut().cfg.disabled_plugins.remove("word-export");
        ui.run_steps(2);
    }

    // Open Plugins menu and click Clean & Format BibTeX.
    click_menu(&mut ui, "Plugins");
    assert!(has_label(&ui, "Manage plugins…"), "Plugins menu should be open; visible={:?}", visible_labels(&ui));
    assert!(has_label(&ui, "Insert snippet"));
    click_menu(&mut ui, "Clean & Format BibTeX");
    finish_work(&mut ui);

    let formatted = source(&ui);
    let pos_adams = formatted.find("@book{adams2020,").expect("adams2020 should be sorted first");
    let pos_zhao = formatted.find("@article{zhao2024,").expect("zhao2024 should be formatted lowercase");
    assert!(pos_adams < pos_zhao, "{formatted}");

    // Open Manage plugins… dialog via Plugins menu and verify all three entries render.
    click_menu(&mut ui, "Plugins");
    click_menu(&mut ui, "Manage plugins…");
    ui.run_steps(3);
    let is_open = matches!(ui.state().dialog, Dialog::Plugins);
    assert!(is_open, "Dialog::Plugins should be open; visible={:?}", visible_labels(&ui));
    assert!(has_label(&ui, "Export as Word (.docx)"), "missing word-export; visible={:?}", visible_labels(&ui));
    assert!(has_label(&ui, "Clean & Format BibTeX"), "missing bibtex-clean; visible={:?}", visible_labels(&ui));
    assert!(has_label(&ui, "Academic Starter Pack"), "missing academic-starter; visible={:?}", visible_labels(&ui));
    click_menu(&mut ui, "Close");

    let _ = fs::remove_dir_all(&proj_dir);
    let _ = fs::remove_dir_all(&plugins_dir);
}
