use crate::{
    Error, Result,
    util::{atomic_write, read_bounded, sha256_hex},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_SKILL: usize = 24 * 1024;
const MAX_REFERENCE: usize = 12 * 1024;
const MAX_CONTEXT: usize = 32 * 1024;
const MAX_REFERENCES: usize = 12;

#[derive(Clone, Serialize)]
pub struct SkillSummary {
    pub name: String,
    pub description: String,
    pub revision: String,
    pub references: Vec<String>,
    pub enabled: bool,
}

#[derive(Serialize)]
pub struct SkillFile {
    #[serde(flatten)]
    pub summary: SkillSummary,
    pub markdown: String,
}

#[derive(Clone)]
pub struct SelectedSkill {
    pub name: String,
    pub revision: String,
    pub body: String,
    pub references: Vec<(String, String)>,
}

impl SelectedSkill {
    pub fn bytes(&self) -> usize {
        self.body.len()
            + self
                .references
                .iter()
                .map(|(_, text)| text.len())
                .sum::<usize>()
    }
}

pub struct Skills {
    root: PathBuf,
    access: Mutex<()>,
}

#[derive(Deserialize)]
struct Metadata {
    name: String,
    description: String,
}

impl Skills {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            access: Mutex::new(()),
        }
    }

    pub fn list(&self, disabled: &[String]) -> Vec<SkillSummary> {
        let _guard = self.access.lock().unwrap();
        let Ok(entries) = fs::read_dir(&self.root) else {
            return vec![];
        };
        let mut skills: Vec<_> = entries
            .filter_map(std::result::Result::ok)
            .take(128)
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let markdown = self.read_main(&name).ok()?;
                let (meta, _) = manifest(&markdown).ok()?;
                if meta.name != name {
                    return None;
                }
                let enabled = !disabled.contains(&name);
                Some(self.summary(meta, &markdown, enabled))
            })
            .collect();
        skills.sort_by(|a, b| a.name.cmp(&b.name));
        skills
    }

    pub fn read(&self, name: &str, enabled: bool) -> Result<SkillFile> {
        let _guard = self.access.lock().unwrap();
        let markdown = self.read_main(name)?;
        let (meta, _) = manifest(&markdown)?;
        if meta.name != name {
            return Err(Error::message("error.skill_folder_name"));
        }
        Ok(SkillFile {
            summary: self.summary(meta, &markdown, enabled),
            markdown,
        })
    }

    pub fn save(
        &self,
        markdown: &str,
        expected: Option<&str>,
        enabled: bool,
    ) -> Result<SkillSummary> {
        let (meta, _) = manifest(markdown)?;
        let _guard = self.access.lock().unwrap();
        let dir = self.root.join(&meta.name);
        let file = dir.join("SKILL.md");
        match expected {
            Some(expected) => {
                let current = self.read_main(&meta.name)?;
                if digest(current.as_bytes()) != expected {
                    return Err(Error::message("error.skill_changed"));
                }
                atomic_write(&file, markdown.as_bytes())?;
            }
            None => {
                fs::create_dir_all(&self.root)
                    .map_err(|_| Error::message("error.skill_library_create"))?;
                verify_directory(&self.root)?;
                if dir.try_exists().unwrap_or(true) {
                    return Err(Error::message("error.skill_exists"));
                }
                let staging = tempfile::tempdir_in(&self.root)
                    .map_err(|_| Error::message("error.skill_create"))?;
                atomic_write(&staging.path().join("SKILL.md"), markdown.as_bytes())?;
                fs::rename(staging.path(), dir)
                    .map_err(|_| Error::message("error.skill_publish"))?;
            }
        }
        Ok(self.summary(meta, markdown, enabled))
    }

    pub fn add_reference(&self, name: &str, path: &Path) -> Result<()> {
        let _guard = self.access.lock().unwrap();
        self.read_main(name)?;
        let filename = path
            .file_name()
            .and_then(|part| part.to_str())
            .unwrap_or("");
        verify_reference_name(filename)?;
        let text = read_text(path, MAX_REFERENCE)?;
        let refs = self.root.join(name).join("references");
        fs::create_dir_all(&refs).map_err(|_| Error::message("error.references_folder"))?;
        verify_directory(&refs)?;
        let reference = refs.join(filename);
        if reference.try_exists().unwrap_or(true) {
            return Err(Error::message("error.reference_exists"));
        }
        if self.references(name).len() >= MAX_REFERENCES {
            return Err(Error::message("error.references_count"));
        }
        atomic_write(&reference, text.as_bytes())
    }

    pub fn exists(&self, name: &str) -> bool {
        let _guard = self.access.lock().unwrap();
        self.read_main(name).is_ok()
    }

    pub fn delete(&self, name: &str) -> Result<()> {
        let _guard = self.access.lock().unwrap();
        verify_name(name)?;
        verify_directory(&self.root)?;
        let dir = self.root.join(name);
        verify_directory(&dir)?;
        if !fs::symlink_metadata(dir.join("SKILL.md")).is_ok_and(|meta| meta.is_file()) {
            return Err(Error::message("error.skill_folder"));
        }
        fs::remove_dir_all(&dir).map_err(|_| Error::message("error.skill_delete"))
    }

    pub fn remove_reference(&self, name: &str, filename: &str) -> Result<()> {
        let _guard = self.access.lock().unwrap();
        self.read_main(name)?;
        verify_reference_name(filename)?;
        let refs = self.root.join(name).join("references");
        verify_directory(&refs)?;
        let target = refs.join(filename);
        if !fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_file()) {
            return Err(Error::message("error.reference_remove"));
        }
        fs::remove_file(&target).map_err(|_| Error::message("error.reference_remove"))?;
        let _ = fs::remove_dir(&refs);
        Ok(())
    }

    pub fn select(&self, name: &str, references: &[String]) -> Result<SelectedSkill> {
        let _guard = self.access.lock().unwrap();
        let markdown = self.read_main(name)?;
        let (meta, body) = manifest(&markdown)?;
        if name != meta.name || references.len() > MAX_REFERENCES {
            return Err(Error::message("error.references_invalid"));
        }
        let mut selected = SelectedSkill {
            name: name.to_owned(),
            revision: String::new(),
            body: body.to_owned(),
            references: vec![],
        };
        let mut hash = Sha256::new();
        hash.update(markdown.as_bytes());
        if !references.is_empty() {
            let dir = self.root.join(name).join("references");
            verify_directory(&dir)?;
            for filename in references {
                verify_reference_name(filename)?;
                let text = read_text(&dir.join(filename), MAX_REFERENCE)?;
                hash.update(filename.as_bytes());
                hash.update(text.as_bytes());
                selected.references.push((filename.clone(), text));
                if selected.bytes() > MAX_CONTEXT {
                    return Err(Error::message("error.references_limit"));
                }
            }
        }
        selected.revision = format!("{:x}", hash.finalize());
        Ok(selected)
    }

    pub fn export(&self, name: &str, directory: &Path) -> Result<()> {
        let _guard = self.access.lock().unwrap();
        let markdown = self.read_main(name)?;
        let destination = directory.join(name);
        if destination.try_exists().unwrap_or(true) {
            return Err(Error::message("error.export_exists"));
        }
        let staging =
            tempfile::tempdir_in(directory).map_err(|_| Error::message("error.export_prepare"))?;
        atomic_write(&staging.path().join("SKILL.md"), markdown.as_bytes())?;
        for filename in self.references(name) {
            let source = self.root.join(name).join("references").join(&filename);
            let text = read_text(&source, MAX_REFERENCE)?;
            atomic_write(
                &staging.path().join("references").join(filename),
                text.as_bytes(),
            )?;
        }
        fs::rename(staging.path(), &destination)
            .map_err(|_| Error::message("error.export_finish"))
    }

    fn summary(&self, meta: Metadata, markdown: &str, enabled: bool) -> SkillSummary {
        SkillSummary {
            references: self.references(&meta.name),
            name: meta.name,
            description: meta.description,
            revision: digest(markdown.as_bytes()),
            enabled,
        }
    }

    fn read_main(&self, name: &str) -> Result<String> {
        verify_name(name)?;
        verify_directory(&self.root)?;
        let dir = self.root.join(name);
        verify_directory(&dir)?;
        read_text(&dir.join("SKILL.md"), MAX_SKILL)
    }

    fn references(&self, name: &str) -> Vec<String> {
        let directory = self.root.join(name).join("references");
        if verify_directory(&directory).is_err() {
            return vec![];
        }
        let Ok(entries) = fs::read_dir(directory) else {
            return vec![];
        };
        let mut names: Vec<_> = entries
            .filter_map(std::result::Result::ok)
            .take(64)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| verify_reference_name(name).is_ok())
            .take(MAX_REFERENCES)
            .collect();
        names.sort();
        names
    }
}

pub fn load_import(path: &Path) -> Result<String> {
    read_text(path, MAX_SKILL)
}

fn read_text(path: &Path, limit: usize) -> Result<String> {
    String::from_utf8(read_bounded(path, limit)?)
        .map_err(|_| Error::message("error.skill_encoding"))
}

fn manifest(markdown: &str) -> Result<(Metadata, &str)> {
    if markdown.len() > MAX_SKILL || markdown.contains('\0') {
        return Err(Error::message("error.skill_file_size"));
    }
    let invalid = || Error::message("error.skill_header");
    let markdown = markdown.trim_start_matches('\u{feff}');
    let mut lines = markdown.split_inclusive('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return Err(invalid());
    }
    let offset = markdown.find('\n').ok_or_else(invalid)? + 1;
    let mut position = offset;
    for line in lines {
        if line.trim_end() == "---" {
            let frontmatter = &markdown[offset..position];
            let body = &markdown[position + line.len()..];
            if frontmatter.len() > 8192 || body.trim().is_empty() {
                return Err(Error::message("error.skill_body"));
            }
            let options = serde_saphyr::options! {
                budget: serde_saphyr::budget! { max_aliases: 0, max_anchors: 0, max_depth: 8, max_nodes: 128 },
            };
            let meta: Metadata =
                serde_saphyr::from_str_with_options(frontmatter, options).map_err(|_| invalid())?;
            verify_name(&meta.name)?;
            if meta.description.trim().is_empty() || meta.description.chars().count() > 1024 {
                return Err(Error::message("error.skill_description"));
            }
            return Ok((meta, body.trim()));
        }
        position += line.len();
    }
    Err(invalid())
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

fn verify_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 64
        || is_windows_reserved_stem(name)
        || name.split('-').any(|part| {
            part.is_empty()
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return Err(Error::message("error.skill_name"));
    }
    Ok(())
}

fn verify_reference_name(name: &str) -> Result<()> {
    let stem = name.strip_suffix(".md").unwrap_or("");
    let base_stem = stem.split('.').next().unwrap_or("");
    if !name.ends_with(".md")
        || stem.is_empty()
        || name.starts_with('.')
        || name.len() > 96
        || name.contains(['/', '\\', '<', '>', ':', '"', '|', '?', '*'])
        || name.chars().any(char::is_control)
        || is_windows_reserved_stem(base_stem)
    {
        return Err(Error::message("error.reference_name"));
    }
    Ok(())
}

fn verify_directory(path: &Path) -> Result<()> {
    if !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(Error::message("error.skill_folder"));
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}
