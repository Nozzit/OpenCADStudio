use crate::app::{ModalKind, OpenCADStudio};
use crate::ui::messages::SaveMsg;
use document::entities::{Circle, EntityType};
use document::types::Vector3;
use document::{Document, DxfVersion};
use std::path::Path;

pub(super) fn write(path: &Path, reference: Option<&str>) {
    let mut doc = Document::new();
    doc.add_entity(EntityType::Circle(Circle::from_center_radius(Vector3::ZERO, 2.0)))
        .unwrap();
    if let Some(reference) = reference {
        let mut block = document::tables::BlockRecord::new("PART");
        block.handle = doc.allocate_handle();
        block.flags.is_xref = true;
        block.xref_path = reference.to_string();
        doc.block_records.add(block).unwrap();
        let insert = document::entities::Insert::new("PART", Vector3::ZERO);
        doc.add_entity(EntityType::Insert(insert)).unwrap();
    }
    crate::io::save_copy(&doc, path, DxfVersion::AC1032, false, None).unwrap();
}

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
    let task = app.export_drawing(i, open.clone(), version, true);
    app.drive_headless_task(task).unwrap();
    assert_eq!(std::fs::read(&open).unwrap(), before);
    assert!(app.command_line.last_error.is_some());
}

#[test]
fn an_export_does_not_write_over_a_drawing_that_the_drawing_refers_to() {
    for extension in ["dwg", "dxf"] {
        for stored in ["site", "moved/site"] {
            let folder = tempfile::tempdir().unwrap();
            let site = folder.path().join(format!("site.{extension}"));
            let plan = folder.path().join("plan.dwg");
            write(&site, None);
            write(&plan, Some(&format!("{stored}.{extension}")));
            let before = std::fs::read(&site).unwrap();
            let mut app = OpenCADStudio::new_for_test();
            let opened = app.automation_op(&serde_json::json!({"op": "open", "path": plan}).to_string());
            assert_eq!(opened["ok"], true, "{opened}");
            let line = format!("DWGOUT {}", site.display());
            app.automation_op(&serde_json::json!({"op": "run", "cmd": line}).to_string());
            assert!(std::fs::read(&site).unwrap() == before, "typed: {stored}.{extension}");
            let task = app.export_drawing(app.active_tab, site.clone(), DxfVersion::AC1032, true);
            app.drive_headless_task(task).unwrap();
            assert!(std::fs::read(&site).unwrap() == before, "window: {stored}.{extension}");
            assert!(app.pending.pending_export.is_none() && app.command_line.last_error.is_some());
        }
    }
}
