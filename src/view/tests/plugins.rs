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
fn asset_pack_plugins_manage_templates_and_spelling() {
    let (proj_dir, mut ui) = open_app("plugins");
    let base = project::unique_dir(&std::env::temp_dir(), "rustytex-ui-plugins");
    let plugins_dir = base.join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();

    // Build and install a local asset-pack ZIP with a template and Spanish dictionary.
    let zip_path = base.join("academic-starter.zip");
    {
        use std::io::Write;
        let file = fs::File::create(&zip_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, bytes) in [
            (
                "plugin.txt",
                b"id: academic-starter\nname: Academic Starter Pack\nversion: 1.0.0\ntier: assets\nsummary: Template and dict.\n"
                    .as_slice(),
            ),
            ("templates/conference-abstract/template.txt", b"name: Conference abstract\norder: 200\n"),
            ("templates/conference-abstract/main.tex", b"\\documentclass{article}\n\\title{@TITLE@}\n\\begin{document}Hi\\end{document}\n"),
            ("dict/es.txt", b"name: Espa\xc3\xb1ol\nbabel: spanish\n"),
            ("dict/es.aff", b"SET UTF-8\n"),
            ("dict/es.dic", b"2\nhola\nmundo\n"),
        ] {
            zip.start_file(name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }
    crate::plugins::download::install_zip(&zip_path, &plugins_dir).unwrap();
    ui.state_mut().plugins = crate::plugins::Manager::with_folder(plugins_dir.clone());
    ui.run_steps(3);

    // Enabled plugin dictionary appears under View > Spelling.
    click_menu(&mut ui, "View");
    click_menu(&mut ui, "Spelling");
    assert!(has_label(&ui, "Español"), "missing plugin dict; visible={:?}", visible_labels(&ui));
    click_menu(&mut ui, "View");

    // Open Plugins > Manage plugins…, verify entry, disable, enable, and remove.
    click_menu(&mut ui, "Plugins");
    assert!(has_label(&ui, "Manage plugins…"), "Plugins menu should be open; visible={:?}", visible_labels(&ui));
    click_menu(&mut ui, "Manage plugins…");
    ui.run_steps(3);
    assert!(matches!(ui.state().dialog, Dialog::Plugins));
    assert!(has_label(&ui, "Academic Starter Pack"), "visible={:?}", visible_labels(&ui));

    click_menu(&mut ui, "Disable");
    assert!(ui.state().cfg.disabled_plugins.contains("academic-starter"));
    assert!(ui.state().plugins.enabled_templates(&ui.state().cfg.disabled_plugins).is_empty());

    click_menu(&mut ui, "Enable");
    assert!(!ui.state().cfg.disabled_plugins.contains("academic-starter"));
    assert_eq!(ui.state().plugins.enabled_templates(&ui.state().cfg.disabled_plugins).len(), 1);

    click_menu(&mut ui, "Remove");
    assert!(ui.state().plugins.installed.is_empty());
    click_menu(&mut ui, "Close");

    let _ = fs::remove_dir_all(&proj_dir);
    let _ = fs::remove_dir_all(&base);
}
