//! What a plugin's XDATA write does to the drawing on screen: a record the
//! program reads redraws, a record of the plugin's own does not, and either
//! way the document counts as changed.

use super::*;

const FOREIGN: &str = "DEMO_SURVEY";

/// One name for each kind of record that shows in the drawing or its panels.
const READ: [&str; 22] = [
    "",
    "ACAD",
    "ACAD_DSTYLE",
    "ACAD_DSTYLE_DIMINSPECT",
    "ACAD_DSTYLE_DIMJAG_POSITION",
    "ACAD_MATERIAL_MAPPER",
    "AcadAnnotative",
    "AcAnnotativeData",
    "AcDbBlockRepETag",
    "HATCHBACKGROUNDCOLOR",
    "IsSlice",
    "ThicknessDepth",
    "OCS_BLOCK_CONSTRUCTION",
    "OCS_DRAWVIEW",
    "OCS_GRADING",
    "OCS_PDF_PAGE",
    "OCS_SURFACE_PROPERTIES",
    "OPENAEC_IFC_SOURCE",
    "PE_URL",
    "RevcloudProps",
    "StringName",
    "TEXTMASK",
];

fn drawing() -> (OpenCADStudio, Handle) {
    let mut app = OpenCADStudio::new_for_test();
    app.tabs[0].is_start = false;
    let handle = HostSession::new(&mut app, 0).add_entity(EntityType::Point(Point::new()));
    app.tabs[0].take_document_boundary(None, false);
    (app, handle)
}

fn record(application: &str, value: &str) -> ExtendedDataRecord {
    let mut record = ExtendedDataRecord::new(application);
    record.add_value(XDataValue::String(value.to_string()));
    record
}

fn write_undoable(app: &mut OpenCADStudio, handle: Handle, record: ExtendedDataRecord) {
    let mut host = HostSession::new(app, 0);
    host.begin_undo_group("WRITE");
    assert!(host.write_record(handle, record));
    host.end_undo_group();
}

fn value(app: &OpenCADStudio, handle: Handle, application: &str) -> Option<XDataValue> {
    let entity = app.tabs[0].scene.session.document.get_entity(handle)?;
    entity.common().extended_data.get_record(application)?.values.first().cloned()
}

/// Runs `step`; whether it made the drawing on screen stale.
fn redraws(app: &mut OpenCADStudio, step: impl FnOnce(&mut OpenCADStudio)) -> bool {
    let before = app.tabs[0].scene.epochs.geometry_epoch;
    let document = app.tabs[0].scene.epochs.document_epoch();
    step(app);
    let scene = &app.tabs[0].scene;
    assert!(scene.epochs.document_epoch() > document, "the document changed");
    let moved = scene.epochs.geometry_epoch != before;
    let named = scene.replay_since(before).is_none_or(|changes| !changes.is_empty());
    assert_eq!(moved, named, "the number and the journal agree");
    moved
}

#[test]
fn a_record_the_program_reads_redraws() {
    for application in READ {
        let (mut app, handle) = drawing();
        assert!(
            redraws(&mut app, |app| write_undoable(app, handle, record(application, "a"))),
            "write {application:?}"
        );
        assert!(redraws(&mut app, |app| app.undo_steps_reported(1, false)), "U {application:?}");
        assert!(value(&app, handle, application).is_none());
        assert!(redraws(&mut app, |app| app.redo_steps(1)), "REDO {application:?}");
        assert!(value(&app, handle, application).is_some());
        assert!(
            redraws(&mut app, |app| {
                assert!(HostSession::new(app, 0).remove_record(handle, application));
            }),
            "remove {application:?}"
        );
    }
}

#[test]
fn a_class_stamp_redraws() {
    let (mut app, handle) = drawing();
    let class = traverse_class();
    let id = class.class_id.clone();
    app.tabs[0].plugin_classes.declare("opencad.example", class).unwrap();
    assert!(redraws(&mut app, |app| write_undoable(app, handle, record(&id, "a"))));
    assert!(redraws(&mut app, |app| app.undo_steps_reported(1, false)));
    assert!(redraws(&mut app, |app| app.redo_steps(1)));
}

#[test]
fn a_foreign_record_leaves_the_drawing_and_tells_the_plugins() {
    let (mut app, handle) = drawing();
    let told = |app: &mut OpenCADStudio, step: &str| {
        let boundary = app.tabs[0].take_document_boundary(None, false);
        assert_eq!(boundary.modified, vec![handle], "{step}");
        assert!(boundary.added.is_empty() && boundary.deleted.is_empty(), "{step}");
        assert!(!boundary.full_refresh_required, "{step}");
    };
    let text = |value: &str| Some(XDataValue::String(value.to_string()));

    assert!(!redraws(&mut app, |app| {
        assert!(HostSession::new(app, 0).write_record_quiet(handle, record(FOREIGN, "a")));
    }));
    told(&mut app, "write");
    assert!(!redraws(&mut app, |app| write_undoable(app, handle, record(FOREIGN, "b"))));
    app.tabs[0].take_document_boundary(None, false);

    assert!(!redraws(&mut app, |app| app.undo_steps_reported(1, false)));
    assert_eq!(value(&app, handle, FOREIGN), text("a"));
    told(&mut app, "U");
    assert!(!redraws(&mut app, |app| app.redo_steps(1)));
    assert_eq!(value(&app, handle, FOREIGN), text("b"));
    told(&mut app, "REDO");
    assert!(!redraws(&mut app, |app| {
        assert!(HostSession::new(app, 0).remove_record(handle, FOREIGN));
    }));
}

#[test]
fn a_moved_object_with_a_foreign_record_redraws() {
    let (mut app, handle) = drawing();
    let both = |app: &mut OpenCADStudio| {
        let mut host = HostSession::new(app, 0);
        host.begin_undo_group("BOTH");
        assert!(host.write_record(handle, record(FOREIGN, "a")));
        let mut entity = host.document().get_entity(handle).unwrap().clone();
        let EntityType::Point(point) = &mut entity else { unreachable!() };
        point.location.x += 5.0;
        assert!(host.update_entity(entity));
        host.end_undo_group();
    };
    assert!(redraws(&mut app, both));
    assert!(redraws(&mut app, |app| app.undo_steps_reported(1, false)));
    assert!(redraws(&mut app, |app| app.redo_steps(1)));
}

#[test]
fn many_foreign_records_are_all_named() {
    let (mut app, first) = drawing();
    let mut handles = vec![first];
    for _ in 0..600 {
        handles.push(HostSession::new(&mut app, 0).add_entity(EntityType::Point(Point::new())));
    }
    app.tabs[0].take_document_boundary(None, false);
    assert!(!redraws(&mut app, |app| {
        let mut host = HostSession::new(app, 0);
        for &handle in &handles {
            assert!(host.write_record_quiet(handle, record(FOREIGN, "a")));
        }
    }));
    let mut boundary = app.tabs[0].take_document_boundary(None, false);
    boundary.modified.sort_unstable();
    handles.sort_unstable();
    assert_eq!(boundary.modified, handles);
    assert!(!boundary.full_refresh_required);
}

/// The file on disk lacks what is written after its copy was taken.
#[test]
fn a_foreign_record_written_during_a_save_keeps_the_drawing_unsaved() {
    use iced::futures::StreamExt;

    let folder = std::env::temp_dir().join(format!("ocs-record-save-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("scratch folder");
    for written_meanwhile in [false, true] {
        let (mut app, handle) = drawing();
        app.tabs[0].dirty = true;
        let task = app.queue_native_save(
            0,
            folder.join(format!("{written_meanwhile}.dxf")),
            document::DxfVersion::AC1027,
            crate::app::SavePurpose::Manual,
            crate::app::SaveContinuation::None,
            true,
            false,
        );
        if written_meanwhile {
            assert!(HostSession::new(&mut app, 0).write_record(handle, record(FOREIGN, "a")));
        }
        let stream = iced_runtime::task::into_stream(task).expect("the save runs a task");
        let actions: Vec<_> = iced::futures::executor::block_on(stream.collect());
        for action in actions {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
        assert_eq!(app.tabs[0].dirty, written_meanwhile);
    }
    let _ = std::fs::remove_dir_all(&folder);
}
