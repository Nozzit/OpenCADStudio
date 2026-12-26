//! A DWG or DXF copy of a drawing. It cannot refer to an IFCCAD drawing, so each
//! of those is written as DWG too, in a folder beside the copy.
use super::xref_model::{normalize_lexical, to_pathtype_result, Pathtype};
use super::own_folders::{self, Carried};
use super::{edit_lock, xref};
use document::{Document, DxfVersion, Handle};
use ocs_save::IfccadSession;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Everything read and converted, nothing written.
#[derive(Clone, Debug)]
pub struct PreparedExport {
    pub path: PathBuf,
    pub folder: PathBuf,
    pub drawings: Vec<ExportedReference>,
    /// Why this export must not be written.
    pub refusal: Option<String>,
    /// The references that cannot go along, each with the reason. The export
    /// names them as references that are not found.
    pub left_out: Vec<(String, String)>,
    /// The references not found where the drawing names them, each with the
    /// file of that name that is used instead.
    pub found_elsewhere: Vec<(String, PathBuf)>,
    /// The folder of the drawing, when it has a file.
    own_folder: Option<PathBuf>,
    document: Document,
    session: Option<IfccadSession>,
    version: DxfVersion,
    given: HashMap<PathBuf, PathBuf>,
    /// The DWG and DXF files that the drawings already refer to.
    referenced: HashSet<String>,
}

#[derive(Clone, Debug)]
pub struct ExportedReference {
    pub source: PathBuf,
    pub path: PathBuf,
    pub losses: Vec<String>,
    document: Document,
    session: Option<IfccadSession>,
}

impl PreparedExport {
    /// `own_file` is the file of the drawing. The references of one without a
    /// file start from the folder of the copy.
    pub fn new(
        mut document: Document,
        session: Option<&IfccadSession>,
        own_file: Option<&Path>,
        path: PathBuf,
        version: DxfVersion,
    ) -> Self {
        let base = own_file.unwrap_or(&path).parent().unwrap_or(Path::new("")).to_path_buf();
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let mut export = Self {
            folder: path.with_file_name(format!("{stem}-xref")),
            session: session_for_export(session, &document),
            path: path.clone(),
            drawings: Vec::new(),
            refusal: None,
            left_out: Vec::new(),
            found_elsewhere: Vec::new(),
            own_folder: own_file.map(|_| base.clone()),
            document: Document::default(),
            version,
            given: HashMap::new(),
            referenced: HashSet::new(),
        };
        if let Some(session) = &export.session {
            let extension = path.extension().unwrap_or_default().to_string_lossy();
            export.refusal = session.check_destination(&document, &extension).err();
        }
        export.redirect(&mut document, &base, &path);
        export.document = document;
        let mut next = 0;
        while next < export.drawings.len() {
            let drawing = &mut export.drawings[next];
            drawing.losses.extend(super::cad_losses(&drawing.document, "dwg", version));
            let mut document = std::mem::take(&mut drawing.document);
            let (source, path) = (drawing.source.clone(), drawing.path.clone());
            export.redirect(&mut document, source.parent().unwrap_or(Path::new("")), &path);
            export.drawings[next].document = document;
            next += 1;
        }
        let own_file = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if [&path, &own_file].iter().any(|file| export.referenced.contains(&place(file))) {
            let name = path.display();
            export.refusal = Some(crate::tf!("The drawing refers to {name}. Choose another name.").into_owned());
        }
        export
    }

    /// The names in the folder that this export replaces.
    pub fn replaced(&self) -> Vec<String> {
        self.drawings
            .iter()
            .filter(|drawing| drawing.path.exists())
            .filter_map(|drawing| Some(drawing.path.file_name()?.to_string_lossy().into_owned()))
            .collect()
    }

    /// The drawing itself comes last: a write that fails never leaves a new one
    /// that refers to files that are not there. Returns what happened to the
    /// folders that belong to the drawings.
    pub fn write(self, backup: bool) -> Result<Vec<Carried>, String> {
        let named = |path: &Path, error: String| format!("{}: {error}", path.display());
        if !self.drawings.is_empty() {
            std::fs::create_dir_all(&self.folder)
                .map_err(|error| named(&self.folder, error.to_string()))?;
        }
        let mut leases = Vec::with_capacity(self.drawings.len() + 1);
        for path in self.drawings.iter().map(|drawing| &drawing.path).chain([&self.path]) {
            match edit_lock::EditLease::acquire(path) {
                Ok(lease) => leases.push(lease),
                Err(edit_lock::EditLeaseError::Locked(error)) => return Err(named(path, error)),
                Err(edit_lock::EditLeaseError::Unavailable(_)) => {}
            }
        }
        let references = self
            .drawings
            .into_iter()
            .map(|drawing| {
                let folder = drawing.source.parent().map(Path::to_path_buf);
                (drawing.document, folder, drawing.path, drawing.session)
            });
        let own = (self.document, self.own_folder, self.path, self.session);
        let mut own_folders = Vec::new();
        for (mut document, folder, path, session) in references.chain([own]) {
            let carried = own_folders::carry(&mut document, folder.as_deref(), &path);
            let saved = super::save_owned_as_version_atomic(
                document,
                &path,
                self.version,
                backup,
                None,
                None,
                true,
                false,
                None,
                session.as_ref(),
            );
            if let Err(error) = saved {
                carried.take_back();
                return Err(named(&path, error.to_string()));
            }
            own_folders.push(carried);
        }
        Ok(own_folders)
    }

    fn redirect(&mut self, document: &mut Document, base: &Path, target: &Path) {
        let references: Vec<(Handle, String, String)> = document
            .block_records
            .iter()
            .filter(|record| record.flags.is_xref || record.flags.is_xref_overlay)
            .filter(|record| {
                let converted = is_ifccad(&record.xref_path);
                if !converted {
                    self.referenced.insert(place(&named_place(&record.xref_path, base)));
                    let used = xref::resolve_path(&record.xref_path, base);
                    let used = used.map(|file| std::fs::canonicalize(&file).unwrap_or(file));
                    self.referenced.extend(used.map(|file| place(&file)));
                }
                converted
            })
            .map(|record| (record.handle, record.name.clone(), record.xref_path.clone()))
            .collect();
        let redirected: Vec<(Handle, PathBuf)> = references
            .into_iter()
            .map(|(handle, name, stored)| (handle, self.path_for(&name, &stored, base)))
            .collect();
        if let Some(folder) = target.parent().filter(|folder| *folder != base) {
            xref::rebase_relative_paths_for_save_as(document, base, folder);
        }
        for (handle, path) in redirected {
            let full = path.to_string_lossy();
            let stored = to_pathtype_result(&full, target, Pathtype::Relative).unwrap_or(full.into_owned());
            if let Some(record) = document.block_records.iter_mut().find(|record| record.handle == handle) {
                record.xref_path = stored;
            }
        }
    }

    fn path_for(&mut self, name: &str, stored: &str, base: &Path) -> PathBuf {
        let Some(source) = xref::resolve_path(stored, base) else {
            self.leave_out(&format!("{name} ({stored})"), crate::t!("Not found").into_owned());
            return self.free_path(Path::new(&stored.replace('\\', "/")), true);
        };
        if place(&named_place(stored, base)) != place(&source) {
            let elsewhere = (stored.to_string(), source.clone());
            if !self.found_elsewhere.contains(&elsewhere) {
                self.found_elsewhere.push(elsewhere);
            }
        }
        let source = std::fs::canonicalize(&source).unwrap_or(source);
        if let Some(path) = self.given.get(&source) {
            return path.clone();
        }
        let read = read(&source);
        let path = self.free_path(&source, read.is_err());
        self.given.insert(source.clone(), path.clone());
        match read {
            Ok((document, session, losses)) => self.drawings.push(ExportedReference {
                source,
                path: path.clone(),
                losses,
                document,
                session,
            }),
            Err(reason) => self.leave_out(&source.display().to_string(), reason),
        }
        path
    }

    /// A name in the folder that this export has not given yet. A reference
    /// that is left out must not find a file of an earlier export.
    fn free_path(&self, source: &Path, must_not_exist: bool) -> PathBuf {
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let names = std::iter::once(format!("{stem}.dwg")).chain((2..).map(|n| format!("{stem}_{n}.dwg")));
        let taken = |path: &Path| {
            let wanted = place(path);
            self.given.values().any(|given| place(given) == wanted)
                || self.referenced.contains(&wanted)
                || (must_not_exist && path.exists())
        };
        names
            .map(|name| self.folder.join(name))
            .find(|path| !taken(path))
            .expect("there is always a next number")
    }

    fn leave_out(&mut self, name: &str, reason: String) {
        if !self.left_out.iter().any(|(known, _)| known == name) {
            self.left_out.push((name.to_string(), reason));
        }
    }
}

/// The session to export `document` with: its IFCCAD references become DWG.
pub fn session_for_export(
    session: Option<&IfccadSession>,
    document: &Document,
) -> Option<IfccadSession> {
    let mut session = session.cloned()?;
    session.set_converted_references(
        document
            .block_records
            .iter()
            .filter(|record| is_ifccad(&record.xref_path))
            .map(|record| record.handle),
    );
    Some(session)
}

/// Where a stored reference says its file is.
fn named_place(stored: &str, base: &Path) -> PathBuf {
    base.join(stored.replace('\\', "/"))
}

/// The same for two spellings of one place, also on a disk that ignores case.
fn place(path: &Path) -> String {
    normalize_lexical(&path.to_string_lossy()).to_lowercase()
}

fn is_ifccad(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, extension)| ocs_save::is_ifccad_extension(extension))
}

fn read(source: &Path) -> Result<(Document, Option<IfccadSession>, Vec<String>), String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    super::open_source(source)
        .and_then(|mut file| file.read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    let (outcome, session) = ocs_save::read_ifccad_for_edit(&bytes)?;
    let losses = outcome
        .stats
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == ocs_save::CONVERSION_LOSS)
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    let outcome = super::finalize_loaded_outcome(source, outcome)?;
    let session = session_for_export(session.as_ref(), &outcome.document);
    if let Some(session) = &session {
        session.check_destination(&outcome.document, "dwg")?;
    }
    Ok((outcome.document, session, losses))
}
