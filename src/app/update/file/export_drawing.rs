//! `DWGOUT`: a DWG or DXF copy of the drawing for someone else. The drawing
//! keeps its file, its name, its recovery copy and its unsaved mark.
use super::*;
use crate::ui::messages::SaveMsg;
use std::path::PathBuf;

fn is_exchange_format(ext: &str) -> bool {
    matches!(ext, "dwg" | "dxf")
}

impl OpenCADStudio {
    pub(in crate::app) fn open_export_dialog(&mut self) -> Task<Message> {
        if self.lifecycle.read_only {
            self.command_line.push_error(
                crate::t!("Read-only session (--read-only): saving is disabled.").as_ref(),
            );
            return Task::none();
        }
        let i = self.active_tab;
        if self.tabs[i].is_start {
            return Task::none();
        }
        self.save_dialog.save_dialog_for_unsaved = false;
        let _ = self.open_save_dialog_window(i);
        if self.active_modal != Some(crate::app::ModalKind::SaveDialog) {
            return Task::none();
        }
        self.save_dialog.exporting = true;
        let format = self
            .current_file_format(i)
            .filter(|format| is_exchange_format(crate::io::parse_save_format(format).0))
            .unwrap_or_else(|| crate::io::DEFAULT_SAVE_FORMAT.to_string());
        self.update_save(SaveMsg::DialogFormatChanged(format))
    }

    pub(in crate::app) fn on_export_path_picked(&mut self, picked: PathBuf) -> Task<Message> {
        let i = self.active_tab;
        if self.save_dialog.preview.owner != Some(self.preview_owner(i)) {
            return self.open_export_dialog();
        }
        let listed = self.save_dialog.save_dialog_format.clone();
        let (mut path, taken) = self.follow_typed_extension(picked);
        let (ext, version) = crate::io::parse_save_format(&self.save_dialog.save_dialog_format);
        if !is_exchange_format(ext) {
            self.command_line
                .push_error(crate::t!("Export writes a DWG or a DXF. Use Save As for another type.").as_ref());
            let _ = self.update_save(SaveMsg::DialogFormatChanged(listed));
            return self.ask_export_again(&path.with_extension(""));
        }
        if taken {
            return self.on_save_dialog_confirm();
        }
        if !crate::io::names_save_format(&path) {
            let mut name = path.into_os_string();
            name.push(".");
            name.push(ext);
            path = name.into();
            if path.exists() {
                self.command_line
                    .push_error(crate::tf!("{} already exists.", path.display()).as_ref());
                return self.ask_export_again(&path);
            }
        }
        if self.save_dialog.save_dialog_format != listed {
            // The typed name chose another format than the one reviewed.
            let _ = self.refresh_save_preview(i);
            let preview = &self.save_dialog.preview;
            if preview.error.is_some() || !preview.losses.is_empty() {
                return self.ask_export_again(&path);
            }
        }
        self.export_drawing(i, path, version)
    }

    /// Shows the window again with the name and the folder the user chose.
    fn ask_export_again(&mut self, path: &std::path::Path) -> Task<Message> {
        let (ext, _) = crate::io::parse_save_format(&self.save_dialog.save_dialog_format);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.save_dialog.save_dialog_filename = match path.extension() {
            Some(own) if own.eq_ignore_ascii_case(ext) => name.into_owned(),
            _ => format!("{name}.{ext}"),
        };
        self.save_dialog.typed_folder = path.parent().map(std::path::Path::to_path_buf);
        self.save_dialog.preview.confirmed = false;
        self.active_modal = Some(crate::app::ModalKind::SaveDialog);
        Task::none()
    }

    /// The answer on the command line. There is no window that shows the losses
    /// first, so they are named there.
    pub(in crate::app) fn export_to_typed_path(&mut self, i: usize, name: &str) -> Task<Message> {
        if self.lifecycle.read_only {
            return self.open_export_dialog();
        }
        let mut path = PathBuf::from(name);
        if !crate::io::names_save_format(&path) {
            path = format!("{name}.dwg").into();
        }
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        if !is_exchange_format(&ext) {
            self.command_line
                .push_error(crate::t!("Export writes a DWG or a DXF. Use Save As for another type.").as_ref());
            return Task::none();
        }
        let version = document::DxfVersion::AC1032;
        for loss in self.conversion_losses_to_confirm(i, &ext, version).unwrap_or_default() {
            self.command_line.push_error(&loss);
        }
        self.export_drawing(i, path, version)
    }

    pub(in crate::app) fn export_drawing(
        &mut self,
        i: usize,
        path: PathBuf,
        version: document::DxfVersion,
    ) -> Task<Message> {
        use crate::io::edit_lock::{EditLease, EditLeaseError};
        let lease = if self.tab_showing(&path).is_some() {
            Err(crate::tf!("{} is open. Choose another name.", path.display()).into_owned())
        } else {
            match EditLease::acquire(&path) {
                Ok(lease) => Ok(Some(lease)),
                Err(EditLeaseError::Locked(error)) => Err(error),
                Err(EditLeaseError::Unavailable(_)) => Ok(None),
            }
        };
        let lease = match lease {
            Ok(lease) => lease,
            Err(error) => {
                self.on_exported(path, Err(error));
                return Task::none();
            }
        };
        self.prepare_snapshot_save(i);
        let tab = &self.tabs[i];
        let mut copy = tab.document_for_save();
        match tab.current_path.as_deref().and_then(std::path::Path::parent) {
            None => crate::io::xref::make_relative(&mut copy, &tab.xref_relative_on_save, &path),
            Some(old) => {
                if let Some(new) = path.parent().filter(|new| *new != old) {
                    crate::io::xref::rebase_relative_paths_for_save_as(&mut copy, old, new);
                }
            }
        }
        let session = tab.ifccad_session.clone();
        let backup = self.prefs.backup_on_save;
        let target = path.clone();
        let write = move || {
            let _lease = lease;
            crate::io::save_owned_as_version_atomic(
                copy, &target, version, backup, None, None, true, false, None, session.as_ref(),
            )
        };
        Task::perform(native_save_worker(write), move |result| {
            let result = result.and_then(|written| written).map_err(|error| error.to_string());
            Message::Save(SaveMsg::Exported(path.clone(), result))
        })
    }

    pub(in crate::app) fn on_exported(&mut self, path: PathBuf, result: Result<(), String>) {
        match result {
            Ok(()) => self
                .command_line
                .push_output(crate::tf!("Exported: {}", path.display()).as_ref()),
            Err(error) => self
                .command_line
                .push_error(crate::tf!("Export failed: {error}").as_ref()),
        }
    }
}
