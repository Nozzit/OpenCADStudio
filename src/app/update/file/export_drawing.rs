//! `DWGOUT`: a DWG or DXF copy of the drawing for someone else. The drawing
//! keeps its file, its name, its recovery copy and its unsaved mark.
use super::*;
use crate::app::PendingExport;
use crate::io::export_references::PreparedExport;
use crate::io::own_folders::Carried;
use crate::ui::messages::SaveMsg;
use std::path::{Path, PathBuf};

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
        self.export_drawing(i, path, version, true)
    }

    /// Shows the window again with the name and the folder the user chose.
    fn ask_export_again(&mut self, path: &Path) -> Task<Message> {
        let (ext, _) = crate::io::parse_save_format(&self.save_dialog.save_dialog_format);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.save_dialog.save_dialog_filename = match path.extension() {
            Some(own) if own.eq_ignore_ascii_case(ext) => name.into_owned(),
            _ => format!("{name}.{ext}"),
        };
        self.save_dialog.typed_folder = path.parent().map(Path::to_path_buf);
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
        let mut path = std::path::absolute(name).unwrap_or_else(|_| name.into());
        if !crate::io::names_save_format(&path) {
            path.as_mut_os_string().push(".dwg");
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
        self.export_drawing(i, path, version, false)
    }

    /// Converts the drawing and the IFCCAD drawings it refers to. With `ask` a
    /// window asks what has to be known before they are written.
    pub(in crate::app) fn export_drawing(
        &mut self,
        i: usize,
        path: PathBuf,
        version: document::DxfVersion,
        ask: bool,
    ) -> Task<Message> {
        if self.refuse_export_over_open_drawing(&path) {
            return Task::none();
        }
        self.prepare_snapshot_save(i);
        let tab = &self.tabs[i];
        let mut copy = tab.document_for_save();
        let own_file = tab.current_path.clone();
        if own_file.is_none() {
            crate::io::xref::make_relative(&mut copy, &tab.xref_relative_on_save, &path);
        }
        let session = tab.ifccad_session.clone();
        let target = path.clone();
        let prepare = move || PreparedExport::new(copy, session.as_ref(), own_file.as_deref(), target, version);
        Task::perform(native_save_worker(prepare), move |prepared| {
            Message::Save(match prepared {
                Ok(export) => SaveMsg::ExportReady(Box::new(export), ask),
                Err(error) => SaveMsg::Exported(path.clone(), Err(error.to_string())),
            })
        })
    }

    fn refuse_export_over_open_drawing(&mut self, path: &Path) -> bool {
        let open = self.tab_showing(path).is_some();
        if open {
            let error = crate::tf!("{} is open. Choose another name.", path.display()).into_owned();
            self.on_exported(path.to_path_buf(), Err(error));
        }
        open
    }

    pub(in crate::app) fn on_export_ready(&mut self, export: PreparedExport, ask: bool) -> Task<Message> {
        let open = export
            .drawings
            .iter()
            .map(|drawing| drawing.path.clone())
            .find(|path| self.tab_showing(path).is_some());
        if open.is_some_and(|path| self.refuse_export_over_open_drawing(&path)) {
            return Task::none();
        }
        if let Some(reason) = &export.refusal {
            self.on_exported(export.path.clone(), Err(reason.clone()));
            return Task::none();
        }
        let left_out: Vec<String> = export
            .left_out
            .iter()
            .map(|(name, reason)| format!("{name}: {reason}"))
            .collect();
        if !ask && !left_out.is_empty() {
            self.on_exported(export.path, Err(left_out.join("; ")));
            return Task::none();
        }
        if !ask && export.path.exists() {
            let name = export.path.display();
            self.command_line.push_warning(crate::tf!("{name} is replaced.").as_ref());
        }
        let elsewhere = export
            .found_elsewhere
            .iter()
            .map(|(stored, used)| format!("{stored} → {}", used.display()))
            .collect();
        let unsaved = export
            .drawings
            .iter()
            .filter(|drawing| self.tab_showing(&drawing.source).is_some_and(|i| self.tabs[i].dirty))
            .map(|drawing| drawing.source.display().to_string())
            .collect();
        let losses = export
            .drawings
            .iter()
            .flat_map(|drawing| {
                let name = drawing.source.file_name().unwrap_or_default().to_string_lossy();
                drawing.losses.iter().map(move |loss| format!("{name}: {loss}"))
            })
            .collect();
        let folder = export.folder.display();
        let mut questions = vec![
            (
                crate::t!("These references cannot go along. The export names them as not found:").into_owned(),
                left_out,
            ),
            (
                crate::t!("These references were not found where the drawing names them. Another file with that name goes along:")
                    .into_owned(),
                elsewhere,
            ),
            (
                crate::t!("These drawings are open with unsaved changes. The export has what is on disk:")
                    .into_owned(),
                unsaved,
            ),
            (crate::t!("A DWG cannot keep the following, so it will be lost:").into_owned(), losses),
            (crate::tf!("These files in {folder} are replaced:").into_owned(), export.replaced()),
        ];
        questions.retain(|(_, lines)| !lines.is_empty());
        if questions.is_empty() {
            return self.write_export(export);
        }
        if ask {
            self.pending.pending_export = Some(PendingExport { export, questions });
            self.active_modal = Some(crate::app::ModalKind::ExportReferences);
            return Task::none();
        }
        for (heading, lines) in questions {
            self.command_line.push_warning(&format!("{heading} {}", lines.join("; ")));
        }
        self.write_export(export)
    }

    pub(in crate::app) fn on_export_confirmed(&mut self) -> Task<Message> {
        let pending = self.pending.pending_export.take();
        self.close_active_modal();
        let Some(PendingExport { export, .. }) = pending else {
            return Task::none();
        };
        for (name, reason) in &export.left_out {
            self.command_line.push_warning(&format!("{name}: {reason}"));
        }
        self.write_export(export)
    }

    fn write_export(&mut self, export: PreparedExport) -> Task<Message> {
        let backup = self.prefs.backup_on_save;
        let path = export.path.clone();
        Task::perform(native_save_worker(move || export.write(backup)), move |result| {
            let result = result.map_err(|error| error.to_string()).and_then(|written| written);
            Message::Save(SaveMsg::Exported(path.clone(), result))
        })
    }

    pub(in crate::app) fn on_exported(&mut self, path: PathBuf, result: Result<Vec<Carried>, String>) {
        match result {
            Ok(own_folders) => {
                self.command_line
                    .push_output(crate::tf!("Exported: {}", path.display()).as_ref());
                for carried in &own_folders {
                    self.say_which_own_folders_stayed(carried);
                }
            }
            Err(error) => self
                .command_line
                .push_error(crate::tf!("Export failed: {error}").as_ref()),
        }
    }
}
