use crate::app::{Message, OpenCADStudio};
use super::export_drawing_tests::write;
use crate::ui::window::import_dialogs::{ImportDialogMsg, FORMATS};
use document::Document;
use std::path::Path;

fn listing(folder: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .map(|path| (path.clone(), std::fs::read(path).unwrap()))
        .collect();
    files.sort();
    files
}

fn reference(doc: &Document) -> String {
    doc.block_records.get("PART").unwrap().xref_path.clone()
}

fn import(source: &Path, folder: &Path, with_window: bool) -> OpenCADStudio {
    let mut app = OpenCADStudio::new_for_test();
    app.prefs.save_file_path = folder.join("recovery").to_string_lossy().into_owned();
    app.prefs.default_save_format = "IFCX".to_string();
    app.prefs.default_save_format_chosen = true;
    let task = if with_window {
        app.open_import_file_dialog();
        let window = app.dialogs.import_dialogs.file.as_mut().unwrap();
        assert_eq!(FORMATS[window.format].name, "Drawing", "the one import without an open drawing");
        window.format = 0;
        window.path = source.display().to_string();
        app.update(Message::ImportDialog(ImportDialogMsg::ImportOk))
    } else {
        app.dispatch_command(&format!("IMPORT {}", source.display()))
    };
    app.drive_headless_task(task).unwrap();
    app
}

#[test]
fn an_imported_dwg_is_a_new_unsaved_drawing_and_keeps_its_references() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("refs")).unwrap();
    std::fs::create_dir(folder.path().join("project")).unwrap();
    write(&folder.path().join("refs/part.dwg"), None);
    let source = folder.path().join("site.dwg");
    write(&source, Some("refs/part.dwg"));
    let before = listing(folder.path());

    for with_window in [true, false] {
        let mut app = import(&source, folder.path(), with_window);
        let i = app.active_tab;
        let tab = &app.tabs[i];
        assert_eq!(tab.current_path, None);
        assert_eq!(tab.tab_display_name(), "site");
        assert!(tab.dirty, "closing an import asks to save");
        assert_eq!(tab.xref_missing, 0);
        assert_eq!(
            Path::new(&reference(&tab.scene.session.document)),
            folder.path().join("refs/part.dwg")
        );
        assert!(app.tab_showing(&source).is_none(), "the DWG itself is not open");
        assert_eq!(listing(folder.path()), before);

        let project = folder.path().join(format!("project/{with_window}.ifcx"));
        if with_window {
            let _ = app.save_with_default_format(i);
            assert_eq!(app.save_dialog.save_dialog_filename, "site.ifcx");
            let _ = app.refresh_save_preview(i);
            app.save_dialog.preview.confirmed = true;
            app.active_modal = None;
            let task = app.on_save_dialog_path_picked(Some(project.clone()));
            app.drive_headless_task(task).unwrap();
        } else {
            let save = serde_json::json!({"op": "save", "path": project}).to_string();
            let saved = app.automation_op(&save);
            assert_eq!(saved["ok"], true, "{saved}");
        }
        assert_eq!(app.tabs[i].current_path.as_deref(), Some(project.as_path()));
        assert!(!app.tabs[i].dirty);
        let stored = reference(&crate::io::load_file(&project).unwrap());
        assert_eq!(stored.replace('\\', "/"), "../refs/part.dwg");
        assert_eq!(reference(&app.tabs[i].scene.session.document), stored);
        assert_eq!(listing(folder.path()), before);
    }
}
