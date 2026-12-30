//! Velt's # menu prioritizes exact tokens, prefixes and subsequences, then
//! descriptions. Command usage breaks close ties and fills three recent slots.
use std::time::{SystemTime, UNIX_EPOCH};
use velt_core::commands::CommandView;

fn usage(command: &CommandView, now: u64) -> f64 {
    let Some(last) = command.last_used_ms.filter(|last| *last > 0) else {
        return 0.;
    };
    let hours = now.saturating_sub(last) as f64 / 3_600_000.;
    let weight = if hours <= 4. {
        4.
    } else if hours <= 24. {
        2.5
    } else if hours <= 168. {
        1.5
    } else if hours <= 720. {
        1.
    } else {
        0.5
    };
    ((f64::from(command.use_count) + 1.).log2() * 8. * weight).min(50.)
}

fn subsequence(query: &str, target: &str) -> Option<usize> {
    let mut cursor = 0;
    let mut bonus = 0;
    let mut first = 0;
    let mut run = 0;
    for (index, ch) in query.bytes().enumerate() {
        let skip = target.as_bytes()[cursor..].iter().position(|&c| c == ch)?;
        let pos = cursor + skip;
        if index == 0 {
            first = pos;
        }
        if pos == 0 {
            bonus += 24;
        } else if matches!(target.as_bytes()[pos - 1], b'-' | b'_') {
            bonus += 18;
        }
        if index > 0 && skip == 0 {
            run += 1;
            bonus += 10 + (4 * run).min(20);
        } else {
            run = 0;
        }
        cursor = pos + 1;
    }
    Some((bonus + 20usize.saturating_sub((cursor - first - query.len()) * 2)).min(120))
}

fn rank(query: &str, command: &CommandView) -> Option<usize> {
    let slug = &command.slug;
    let aliases = &command.aliases;
    if slug == query {
        return Some(1000);
    }
    if aliases.iter().any(|s| s == query) {
        return Some(900);
    }
    if slug.starts_with(query) {
        return Some(700);
    }
    if aliases.iter().any(|s| s.starts_with(query)) {
        return Some(600);
    }
    if let Some(bonus) = subsequence(query, slug) {
        return Some(400 + bonus);
    }
    if let Some(bonus) = aliases.iter().filter_map(|s| subsequence(query, s)).max() {
        return Some(320 + bonus);
    }
    command
        .description
        .to_lowercase()
        .contains(query)
        .then_some(180)
}

pub(super) fn matches<'a>(commands: &'a [CommandView], query: &str) -> Vec<&'a CommandView> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let enabled = commands.iter().filter(|cmd| cmd.enabled);
    if query.is_empty() {
        let mut recent: Vec<_> = enabled
            .clone()
            .filter(|cmd| cmd.use_count > 0 && cmd.last_used_ms.is_some())
            .collect();
        recent.sort_by(|a, b| {
            usage(b, now)
                .total_cmp(&usage(a, now))
                .then_with(|| b.last_used_ms.cmp(&a.last_used_ms))
        });
        recent.truncate(3);
        return recent
            .iter()
            .copied()
            .chain(enabled.filter(|c| !recent.iter().any(|r| r.id == c.id)))
            .collect();
    }
    let mut ranked: Vec<_> = enabled
        .filter_map(|c| Some((c, rank(query, c)? as f64 + usage(c, now))))
        .collect();
    ranked.sort_by(|(a, x), (b, y)| y.total_cmp(x).then_with(|| a.slug.cmp(&b.slug)));
    ranked.into_iter().map(|(item, _)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use velt_core::{
        commands::{CommandUsageStore, Commands},
        locale::Language,
    };

    // The built-in #explain has the alias eli5. Typing #xpl in the Wayland
    // composer must still find it. The menu also consults the real usage store.
    #[test]
    fn command_menu_matches_partial_names_aliases_and_recent_usage() {
        let root = tempfile::tempdir().unwrap();
        let usage = CommandUsageStore::open(root.path().join("command_usage.json"));
        let library = Commands::in_memory();
        let commands = library.list(Language::English, &usage);
        assert_eq!(matches(&commands, "xpl")[0].slug, "explain");
        let selected = matches(&commands, "eli5")[0];
        assert_eq!(selected.slug, "explain");
        usage.record_use(&selected.id);
        let commands = library.list(Language::English, &usage);
        assert_eq!(matches(&commands, "")[0].slug, "explain");
        library.toggle(&selected.id, false).unwrap();
        let commands = library.list(Language::English, &usage);
        assert!(matches(&commands, "eli5").is_empty());
    }
}
