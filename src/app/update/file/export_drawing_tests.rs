use crate::app::{ModalKind, OpenCADStudio};
use crate::ui::messages::SaveMsg;
use std::path::Path;

fn project(folder: &Path) -> OpenCADStudio {
    let mut app = OpenCADStudio::new_for_test();
    app.prefs.save_file_path = folder.join("recovery").to_string_lossy().into_owned();
    app.automation_op(r#"{"op":"new"}"#);
    app.automation_op(r#"{"op":"run","cmd":"CIRCLE 5,5 2"}"#);
    let path = folder.join("plan.ifcx");
    let saved = app.automation_op(&serde_json::json!({"op": "save", "path": path}).to_string());
    assert_eq!(saved["ok"], true, "{saved}");
    app.automation_op(r#"{"op":"run","cmd":"CIRCLE 9,9 1"}"#);
    let autosave = app.on_autosave();
    app.drive_headless_task(autosave).unwrap();
    app
}

fn export_as(app: &mut OpenCADStudio, picked: Option<&Path>) {
    let _ = app.update_save(SaveMsg::Export);
    assert_eq!(app.active_modal, Some(ModalKind::SaveDialog));
    assert_eq!(app.save_dialog.save_dialog_format, "DWG 2018");
    app.save_dialog.preview.confirmed = true;
    app.active_modal = None;
    let task = app.on_save_dialog_path_picked(picked.map(Path::to_path_buf));
    app.drive_headless_task(task).unwrap();
}

#[test]
fn an_export_leaves_the_drawing_with_its_file_and_its_unsaved_mark() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = project(folder.path());
    let i = app.active_tab;
    let file = std::fs::read(folder.path().join("plan.ifcx")).unwrap();
    let copy = app.autosave_target(i);
    let untouched = |app: &OpenCADStudio, why: &str| {
        let tab = &app.tabs[i];
        assert_eq!(tab.current_path.as_deref(), Some(folder.path().join("plan.ifcx").as_path()), "{why}");
        assert!(tab.dirty, "{why}");
        assert!(copy.is_file(), "{why}");
        assert_eq!(std::fs::read(folder.path().join("plan.ifcx")).unwrap(), file, "{why}");
    };
    untouched(&app, "before");

    for (typed, written) in [("out.dwg", "out.dwg"), ("plain", "plain.dwg"), ("drawing.dxf", "drawing.dxf")] {
        export_as(&mut app, Some(&folder.path().join(typed)));
        let circles = crate::io::load_file(&folder.path().join(written)).unwrap().entities().count();
        assert_eq!(circles, 2, "{typed}");
        untouched(&app, typed);
    }
    assert_eq!(crate::io::sniff_dwg_or_dxf(&folder.path().join("drawing.dxf")), "dxf");

    export_as(&mut app, None);
    untouched(&app, "cancelled");
    export_as(&mut app, Some(&folder.path().join("missing/out.dwg")));
    assert!(app.command_line.last_error.is_some());
    untouched(&app, "failed");
    export_as(&mut app, Some(&folder.path().join("other.ifcx")));
    assert!(!folder.path().join("other.ifcx").exists());
    assert_eq!(app.active_modal, Some(ModalKind::SaveDialog), "the window asks again");
    untouched(&app, "another type");
}

#[test]
fn an_export_does_not_write_over_an_open_drawing() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = project(folder.path());
    let i = app.active_tab;
    let open = folder.path().join("open.dwg");
    app.tabs.push(crate::app::tab_document::DocumentTab::new_drawing(2));
    app.active_tab = app.tabs.len() - 1;
    let saved = app.automation_op(&serde_json::json!({"op": "save", "path": open}).to_string());
    assert_eq!(saved["ok"], true, "{saved}");
    app.active_tab = i;
    let before = std::fs::read(&open).unwrap();
    let version = document::DxfVersion::AC1032;
    let task = app.export_drawing(i, open.clone(), version);
    app.drive_headless_task(task).unwrap();
    assert_eq!(std::fs::read(&open).unwrap(), before);
    assert!(app.command_line.last_error.is_some());
}
