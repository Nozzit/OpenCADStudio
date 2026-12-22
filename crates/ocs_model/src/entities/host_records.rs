//! Which extended data the program reads itself.
//!
//! A record of any other application is only carried along for the plugin or
//! program that wrote it: it cannot change what is drawn, so writing one is
//! no reason to rebuild the drawing. Anything not clearly foreign counts as
//! read. A name the program starts to read belongs here; the test
//! `every_record_the_program_reads_is_listed` finds a missing one.

use document::entities::EntityType;
use document::Document;

/// Starts of the names used by AutoCAD and its verticals, and by this program.
const OWN_PREFIXES: [&str; 5] = ["AC", "ADESK", "AEC", "OCS", "OPENAEC_IFC_"];

const OWN_NAMES: [&str; 8] = [
    "BDM_DB",
    "HATCHBACKGROUNDCOLOR",
    "ISSLICE",
    "PE_URL",
    "REVCLOUDPROPS",
    "SPMDOCUNIQUE",
    "TEXTMASK",
    "THICKNESSDEPTH",
];

/// Whether the program itself reads the extended data of `application`.
pub fn read_by_program(application: &str) -> bool {
    let name = application.to_ascii_uppercase();
    name.is_empty()
        // A line's string name is stored under any `...Name` application.
        || name.ends_with("NAME")
        || OWN_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || OWN_NAMES.contains(&name.as_str())
}

/// Whether `a` and `b` are the same but for extended data that `read` says
/// nothing in the program looks at.
pub fn differ_only_in_foreign_records(
    document: &Document,
    a: &EntityType,
    b: &EntityType,
    read: &dyn Fn(&str) -> bool,
) -> bool {
    let without_foreign = |entity: &EntityType| {
        let mut entity = entity.clone();
        let data = &mut entity.common_mut().extended_data;
        let kept: Vec<_> = data
            .records()
            .iter()
            .filter(|record| read(&record.application_name))
            .cloned()
            .collect();
        let raw: Vec<_> = std::mem::take(&mut data.raw_dwg_eed)
            .into_iter()
            .filter(|(application, _)| {
                document
                    .app_ids
                    .iter()
                    .find(|entry| entry.handle.value() == *application)
                    .is_none_or(|entry| read(&entry.name))
            })
            .collect();
        data.clear();
        for record in kept {
            data.add_record(record);
        }
        data.raw_dwg_eed = raw;
        entity
    };
    a.common().extended_data != b.common().extended_data
        && without_foreign(a) == without_foreign(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).expect("a source folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }

    /// The program part of a file: what comes before its unit tests.
    fn program_text(path: &Path) -> String {
        let text = std::fs::read_to_string(path).expect("a source file").replace("\r\n", "\n");
        let end = text.find("\n#[cfg(test)]\nmod ").unwrap_or(text.len());
        text[..end].to_string()
    }

    /// What stands where a record name does: `"NAME"`, or `path::CONSTANT`.
    fn names_after<'a>(text: &'a str, marker: &'a str) -> impl Iterator<Item = &'a str> {
        text.match_indices(marker).filter_map(move |(at, _)| {
            let rest = text[at + marker.len()..].trim_start().trim_start_matches(['&', '*']);
            let end = if let Some(literal) = rest.strip_prefix('"') {
                literal.find('"')? + 2
            } else {
                rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))?
            };
            Some(&rest[..end])
        })
    }

    #[test]
    fn every_record_the_program_reads_is_listed() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        for folder in ["src", "crates"] {
            sources(&root.join(folder), &mut files);
        }
        let texts: Vec<String> = files
            .iter()
            .filter(|path| {
                let path = path.strip_prefix(&root).unwrap_or(path).to_string_lossy();
                !path.contains("test") && !path.contains("ocs_plugin_api")
            })
            .map(|path| program_text(path))
            .collect();

        let mut constants = std::collections::HashMap::<&str, Vec<&str>>::new();
        for line in texts.iter().flat_map(|text| text.lines()) {
            let Some((_, declared)) = line.split_once("const ") else { continue };
            let Some((name, value)) = declared.split_once(':') else { continue };
            if let Some(value) = value.split('"').nth(1) {
                constants.entry(name.trim()).or_default().push(value);
            }
        }
        let mut read = std::collections::BTreeSet::new();
        for text in &texts {
            for marker in [
                ".get_record(",
                "application_name ==",
                "application_name !=",
                "application_name.eq_ignore_ascii_case(",
            ] {
                for name in names_after(text, marker) {
                    if let Some(literal) = name.strip_prefix('"') {
                        read.insert(literal.trim_end_matches('"'));
                    } else if let Some(name) = name.rsplit("::").next() {
                        read.extend(constants.get(name).into_iter().flatten());
                    }
                }
            }
        }
        assert!(read.len() > 25, "the search no longer finds the names: {read:?}");
        let missing: Vec<_> = read.iter().filter(|name| !read_by_program(name)).collect();
        assert!(missing.is_empty(), "read by the program, but not listed: {missing:?}");
    }

    #[test]
    fn a_plugin_record_is_foreign() {
        for name in ["OPENINFRA", "OPENINFRA_ID", "OPENINFRA_THING", "DEMO_SURVEY"] {
            assert!(!read_by_program(name), "{name}");
        }
    }
}
