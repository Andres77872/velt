use super::{
    CommandOrigin, CommandView, CommandWebSearch, ContextMode, MAX_ARG_HINT_CHARS,
    MAX_COMMANDS_BYTES, MAX_CUSTOM_COMMANDS, MAX_DESCRIPTION_CHARS, MAX_PROMPT_BYTES,
    builtins::{BUILTINS, BuiltinCommandSpec, find_builtin},
    normalize_aliases, normalize_icon, normalize_slug,
    usage::{CommandUsage, CommandUsageStore},
};
use crate::{
    Error, Result,
    locale::Language,
    util::{atomic_write, read_bounded},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SaveCommandInput {
    #[serde(default)]
    pub id: Option<String>,
    pub slug: String,
    pub description: String,
    #[serde(default)]
    pub argument_hint: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub prompt: String,
    #[serde(default = "default_true")]
    pub requires_input: bool,
    #[serde(default)]
    pub web_search: CommandWebSearch,
    #[serde(default)]
    pub context_mode: ContextMode,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImportCommandsSummary {
    pub added: usize,
    pub updated_overrides: usize,
    pub skipped: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CommandsFile {
    version: u32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    builtin_overrides: BTreeMap<String, BuiltinOverride>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    custom: Vec<CustomCommand>,
}

impl Default for CommandsFile {
    fn default() -> Self {
        Self {
            version: 1,
            builtin_overrides: BTreeMap::new(),
            custom: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct BuiltinOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    argument_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    aliases: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requires_input: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    web_search: Option<CommandWebSearch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context_mode: Option<ContextMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
}

impl BuiltinOverride {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CustomCommand {
    id: String,
    slug: String,
    description: String,
    #[serde(default)]
    argument_hint: String,
    #[serde(default = "default_custom_icon")]
    icon: String,
    #[serde(default)]
    aliases: Vec<String>,
    prompt: String,
    #[serde(default = "default_true")]
    requires_input: bool,
    #[serde(default)]
    web_search: CommandWebSearch,
    #[serde(default)]
    context_mode: ContextMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile_id: Option<String>,
    #[serde(default = "default_true")]
    enabled: bool,
}

fn default_true() -> bool {
    true
}

fn default_custom_icon() -> String {
    "terminal".to_owned()
}

pub struct Commands {
    path: Option<PathBuf>,
    data: Mutex<CommandsFile>,
}

impl Commands {
    pub fn open(path: PathBuf) -> Result<Self> {
        let data = match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if !meta.is_file() || meta.len() > MAX_COMMANDS_BYTES as u64 {
                    return Err(Error::message("error.commands_size"));
                }
                let bytes = read_bounded(&path, MAX_COMMANDS_BYTES)?;
                let mut file: CommandsFile = serde_json::from_slice(&bytes)
                    .map_err(|_| Error::message("error.commands_invalid"))?;
                if file.version != 1 {
                    return Err(Error::message("error.commands_version"));
                }
                sanitize_loaded_file(&mut file)?;
                file
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => CommandsFile::default(),
            Err(_) => return Err(Error::message("error.commands_open")),
        };
        Ok(Self {
            path: Some(path),
            data: Mutex::new(data),
        })
    }

    pub fn in_memory() -> Self {
        Self {
            path: None,
            data: Mutex::new(CommandsFile::default()),
        }
    }

    pub fn list(&self, language: Language, usage: &CommandUsageStore) -> Vec<CommandView> {
        let data = self.data.lock().unwrap();
        let usage_map = usage.snapshot();
        Self::build_views(&data, language, &usage_map)
    }

    pub fn get(
        &self,
        id: &str,
        language: Language,
        usage: &CommandUsageStore,
    ) -> Option<CommandView> {
        self.list(language, usage)
            .into_iter()
            .find(|entry| entry.id == id)
    }

    pub fn save(&self, input: SaveCommandInput) -> Result<String> {
        let slug = normalize_slug(&input.slug)?;
        let description = validate_description(&input.description)?;
        let argument_hint = validate_arg_hint(&input.argument_hint)?;
        let prompt = validate_prompt(&input.prompt)?;
        let aliases = normalize_aliases(&slug, input.aliases)?;
        let profile_id = normalize_profile_id(input.profile_id);

        let mut data = self.data.lock().unwrap();
        let mut next = data.clone();
        let target_id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) if find_builtin(id).is_some() => {
                let spec = find_builtin(id).unwrap();
                ensure_slug_unique(&next, &slug, Some(id))?;
                let icon = normalize_icon(input.icon.as_deref(), spec.icon);
                let ov = BuiltinOverride {
                    slug: (slug != spec.slug).then_some(slug),
                    description: (!spec.matches_default_description(&description))
                        .then_some(description),
                    argument_hint: (!spec.matches_default_arg_hint(&argument_hint))
                        .then_some(argument_hint),
                    icon: (icon != spec.icon).then_some(icon),
                    aliases: (aliases != spec.default_aliases()).then_some(aliases),
                    prompt: (prompt != spec.prompt).then_some(prompt),
                    requires_input: (!input.requires_input).then_some(false),
                    web_search: (input.web_search != CommandWebSearch::Off)
                        .then_some(input.web_search),
                    context_mode: (input.context_mode != ContextMode::Isolated)
                        .then_some(input.context_mode),
                    profile_id: profile_id.map(Some),
                    enabled: (!input.enabled).then_some(false),
                };
                if ov.is_empty() {
                    next.builtin_overrides.remove(id);
                } else {
                    next.builtin_overrides.insert(id.to_owned(), ov);
                }
                id.to_owned()
            }
            Some(id) => {
                let Some(existing) = next.custom.iter_mut().find(|entry| entry.id == id) else {
                    return Err(Error::message("error.command_missing"));
                };
                let existing_icon = existing.icon.clone();
                let icon = normalize_icon(input.icon.as_deref(), &existing_icon);
                ensure_slug_unique(&next, &slug, Some(id))?;
                let entry = next.custom.iter_mut().find(|entry| entry.id == id).unwrap();
                entry.slug = slug;
                entry.description = description;
                entry.argument_hint = argument_hint;
                entry.icon = icon;
                entry.aliases = aliases;
                entry.prompt = prompt;
                entry.requires_input = input.requires_input;
                entry.web_search = input.web_search;
                entry.context_mode = input.context_mode;
                entry.profile_id = profile_id;
                entry.enabled = input.enabled;
                id.to_owned()
            }
            None => {
                if next.custom.len() >= MAX_CUSTOM_COMMANDS {
                    return Err(Error::message("error.commands_limit"));
                }
                ensure_slug_unique(&next, &slug, None)?;
                let id = Uuid::new_v4().to_string();
                let icon = normalize_icon(input.icon.as_deref(), "terminal");
                next.custom.push(CustomCommand {
                    id: id.clone(),
                    slug,
                    description,
                    argument_hint,
                    icon,
                    aliases,
                    prompt,
                    requires_input: input.requires_input,
                    web_search: input.web_search,
                    context_mode: input.context_mode,
                    profile_id,
                    enabled: input.enabled,
                });
                id
            }
        };

        self.commit(&mut data, next)?;
        Ok(target_id)
    }

    pub fn toggle(&self, id: &str, enabled: bool) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        let mut next = data.clone();
        if find_builtin(id).is_some() {
            let entry = next.builtin_overrides.entry(id.to_owned()).or_default();
            entry.enabled = if enabled { None } else { Some(false) };
            if entry.is_empty() {
                next.builtin_overrides.remove(id);
            }
        } else if let Some(custom) = next.custom.iter_mut().find(|item| item.id == id) {
            custom.enabled = enabled;
        } else {
            return Err(Error::message("error.command_missing"));
        }
        self.commit(&mut data, next)
    }

    pub fn reset(&self, id: &str) -> Result<()> {
        let Some(spec) = find_builtin(id) else {
            return Err(Error::message("error.command_reset_builtin_only"));
        };
        let mut data = self.data.lock().unwrap();
        let mut next = data.clone();
        // Ensure restoring the default slug won't collide with a custom command that took it.
        ensure_slug_unique(&next, spec.slug, Some(id))?;
        next.builtin_overrides.remove(id);
        self.commit(&mut data, next)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        if find_builtin(id).is_some() {
            return Err(Error::message("error.command_builtin_delete"));
        }
        let mut data = self.data.lock().unwrap();
        let mut next = data.clone();
        let before = next.custom.len();
        next.custom.retain(|item| item.id != id);
        if next.custom.len() == before {
            return Err(Error::message("error.command_missing"));
        }
        self.commit(&mut data, next)
    }

    pub fn export_to(&self, destination: &Path) -> Result<()> {
        let bytes = {
            let data = self.data.lock().unwrap();
            serde_json::to_vec_pretty(&*data)
                .map_err(|_| Error::message("error.commands_prepare"))?
        };
        if bytes.len() > MAX_COMMANDS_BYTES {
            return Err(Error::message("error.commands_size"));
        }
        atomic_write(destination, &bytes)
    }

    /// Non-destructive merge import from an exported `commands.json` file.
    pub fn import_from(&self, source: &Path) -> Result<ImportCommandsSummary> {
        let bytes = read_bounded(source, MAX_COMMANDS_BYTES)?;
        let mut incoming: CommandsFile =
            serde_json::from_slice(&bytes).map_err(|_| Error::message("error.commands_invalid"))?;
        if incoming.version != 1 {
            return Err(Error::message("error.commands_version"));
        }
        sanitize_loaded_file(&mut incoming)?;

        let mut data = self.data.lock().unwrap();
        let mut next = data.clone();
        let mut summary = ImportCommandsSummary {
            added: 0,
            updated_overrides: 0,
            skipped: 0,
        };

        for (id, ov) in incoming.builtin_overrides {
            let Some(spec) = find_builtin(&id) else {
                summary.skipped += 1;
                continue;
            };
            let candidate_slug = ov.slug.as_deref().unwrap_or(spec.slug);
            if ensure_slug_unique(&next, candidate_slug, Some(&id)).is_err() {
                summary.skipped += 1;
                continue;
            }
            if ov.is_empty() {
                next.builtin_overrides.remove(&id);
            } else {
                next.builtin_overrides.insert(id, ov);
                summary.updated_overrides += 1;
            }
        }

        for mut item in incoming.custom {
            if next.custom.len() >= MAX_CUSTOM_COMMANDS {
                summary.skipped += 1;
                continue;
            }
            if ensure_slug_unique(&next, &item.slug, None).is_err() {
                summary.skipped += 1;
                continue;
            }
            item.id = Uuid::new_v4().to_string();
            next.custom.push(item);
            summary.added += 1;
        }

        self.commit(&mut data, next)?;
        Ok(summary)
    }

    fn commit(&self, guard: &mut CommandsFile, next: CommandsFile) -> Result<()> {
        if let Some(path) = &self.path {
            let bytes = serde_json::to_vec_pretty(&next)
                .map_err(|_| Error::message("error.commands_prepare"))?;
            if bytes.len() > MAX_COMMANDS_BYTES {
                return Err(Error::message("error.commands_size"));
            }
            atomic_write(path, &bytes)?;
        }
        *guard = next;
        Ok(())
    }

    fn build_views(
        data: &CommandsFile,
        language: Language,
        usage_map: &BTreeMap<String, CommandUsage>,
    ) -> Vec<CommandView> {
        let mut out = Vec::with_capacity(BUILTINS.len() + data.custom.len());
        for spec in BUILTINS {
            let ov = data.builtin_overrides.get(spec.id);
            let usage = usage_map.get(spec.id);
            out.push(merge_builtin(spec, ov, language, usage));
        }
        for item in &data.custom {
            let usage = usage_map.get(&item.id);
            out.push(CommandView {
                id: item.id.clone(),
                origin: CommandOrigin::Custom,
                modified: false,
                slug: item.slug.clone(),
                description: item.description.clone(),
                argument_hint: item.argument_hint.clone(),
                icon: item.icon.clone(),
                aliases: item.aliases.clone(),
                prompt: item.prompt.clone(),
                requires_input: item.requires_input,
                web_search: item.web_search,
                context_mode: item.context_mode,
                profile_id: item.profile_id.clone(),
                enabled: item.enabled,
                use_count: usage.map_or(0, |u| u.use_count),
                last_used_ms: usage.map(|u| u.last_used_ms).filter(|&ms| ms > 0),
            });
        }
        out
    }
}

fn merge_builtin(
    spec: &BuiltinCommandSpec,
    ov: Option<&BuiltinOverride>,
    language: Language,
    usage: Option<&CommandUsage>,
) -> CommandView {
    let modified = ov.is_some_and(|item| !item.is_empty());
    let slug = ov
        .and_then(|item| item.slug.clone())
        .unwrap_or_else(|| spec.slug.to_owned());
    let description = ov
        .and_then(|item| item.description.clone())
        .unwrap_or_else(|| spec.default_description(language));
    let argument_hint = ov
        .and_then(|item| item.argument_hint.clone())
        .unwrap_or_else(|| spec.default_arg_hint(language));
    let icon = ov
        .and_then(|item| item.icon.clone())
        .unwrap_or_else(|| spec.icon.to_owned());
    let aliases = ov
        .and_then(|item| item.aliases.clone())
        .unwrap_or_else(|| spec.default_aliases());
    let prompt = ov
        .and_then(|item| item.prompt.clone())
        .unwrap_or_else(|| spec.prompt.to_owned());
    let requires_input = ov.and_then(|item| item.requires_input).unwrap_or(true);
    let web_search = ov
        .and_then(|item| item.web_search)
        .unwrap_or(CommandWebSearch::Off);
    let context_mode = ov
        .and_then(|item| item.context_mode)
        .unwrap_or(ContextMode::Isolated);
    let profile_id = ov.and_then(|item| item.profile_id.clone()).flatten();
    let enabled = ov.and_then(|item| item.enabled).unwrap_or(true);
    CommandView {
        id: spec.id.to_owned(),
        origin: CommandOrigin::Builtin,
        modified,
        slug,
        description,
        argument_hint,
        icon,
        aliases,
        prompt,
        requires_input,
        web_search,
        context_mode,
        profile_id,
        enabled,
        use_count: usage.map_or(0, |u| u.use_count),
        last_used_ms: usage.map(|u| u.last_used_ms).filter(|&ms| ms > 0),
    }
}

fn effective_slug<'a>(file: &'a CommandsFile, spec: &'static BuiltinCommandSpec) -> &'a str {
    file.builtin_overrides
        .get(spec.id)
        .and_then(|ov| ov.slug.as_deref())
        .unwrap_or(spec.slug)
}

fn ensure_slug_unique(file: &CommandsFile, slug: &str, exclude_id: Option<&str>) -> Result<()> {
    for spec in BUILTINS {
        if exclude_id == Some(spec.id) {
            continue;
        }
        if effective_slug(file, spec).eq_ignore_ascii_case(slug) {
            return Err(Error::message("error.command_exists").with("slug", slug));
        }
    }
    for custom in &file.custom {
        if exclude_id == Some(custom.id.as_str()) {
            continue;
        }
        if custom.slug.eq_ignore_ascii_case(slug) {
            return Err(Error::message("error.command_exists").with("slug", slug));
        }
    }
    Ok(())
}

fn validate_description(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_DESCRIPTION_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(Error::message("error.command_description"));
    }
    Ok(trimmed.to_owned())
}

fn validate_arg_hint(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > MAX_ARG_HINT_CHARS || trimmed.chars().any(char::is_control) {
        return Err(Error::message("error.command_hint"));
    }
    Ok(trimmed.to_owned())
}

fn validate_prompt(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_PROMPT_BYTES || trimmed.contains('\0') {
        return Err(Error::message("error.command_prompt"));
    }
    Ok(trimmed.to_owned())
}

fn normalize_profile_id(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn sanitize_loaded_file(file: &mut CommandsFile) -> Result<()> {
    if file.custom.len() > MAX_CUSTOM_COMMANDS {
        return Err(Error::message("error.commands_limit"));
    }
    for (id, ov) in &mut file.builtin_overrides {
        let Some(spec) = find_builtin(id) else {
            continue;
        };
        if let Some(slug) = ov.slug.take() {
            let norm = normalize_slug(&slug)?;
            if norm != spec.slug {
                ov.slug = Some(norm);
            }
        }
        if let Some(desc) = ov.description.take() {
            ov.description = Some(validate_description(&desc)?);
        }
        if let Some(hint) = ov.argument_hint.take() {
            ov.argument_hint = Some(validate_arg_hint(&hint)?);
        }
        if let Some(icon) = ov.icon.take() {
            ov.icon = Some(normalize_icon(Some(&icon), spec.icon));
        }
        let slug_for_aliases = ov.slug.as_deref().unwrap_or(spec.slug).to_owned();
        if let Some(aliases) = ov.aliases.take() {
            ov.aliases = Some(normalize_aliases(&slug_for_aliases, aliases)?);
        }
        if let Some(prompt) = ov.prompt.take() {
            ov.prompt = Some(validate_prompt(&prompt)?);
        }
        if let Some(profile_opt) = ov.profile_id.take() {
            ov.profile_id = normalize_profile_id(profile_opt).map(Some);
        }
    }
    file.builtin_overrides
        .retain(|id, ov| find_builtin(id).is_none() || !ov.is_empty());

    let mut seen_ids = std::collections::BTreeSet::new();
    for item in &mut file.custom {
        if item.id.trim().is_empty() || !seen_ids.insert(item.id.clone()) {
            item.id = Uuid::new_v4().to_string();
        }
        item.slug = normalize_slug(&item.slug)?;
        item.description = validate_description(&item.description)?;
        item.argument_hint = validate_arg_hint(&item.argument_hint)?;
        item.icon = normalize_icon(Some(&item.icon), "terminal");
        item.aliases = normalize_aliases(&item.slug, std::mem::take(&mut item.aliases))?;
        item.prompt = validate_prompt(&item.prompt)?;
        item.profile_id = normalize_profile_id(item.profile_id.take());
    }
    // Check slug collisions across loaded entries
    let mut seen_slugs = std::collections::BTreeSet::new();
    for spec in BUILTINS {
        let slug = effective_slug(file, spec).to_ascii_lowercase();
        if !seen_slugs.insert(slug) {
            return Err(Error::message("error.commands_invalid"));
        }
    }
    for item in &file.custom {
        if !seen_slugs.insert(item.slug.clone()) {
            return Err(Error::message("error.commands_invalid"));
        }
    }
    Ok(())
}
