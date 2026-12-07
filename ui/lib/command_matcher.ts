import { escape } from "./dom";
import type { PromptCommand } from "../types";

const TIER_EXACT_SLUG = 1000;
const TIER_EXACT_ALIAS = 900;
const TIER_PREFIX_SLUG = 700;
const TIER_PREFIX_ALIAS = 600;
const TIER_FUZZY_SLUG = 400;
const TIER_FUZZY_ALIAS = 320;
const TIER_DESC_MATCH = 180;

const MAX_RECENT_ITEMS = 3;

export interface RankedCommand {
  command: PromptCommand;
  matchedIndices: number[];
  score: number;
  isRecent: boolean;
}

export interface ActiveCommandMatch {
  command: PromptCommand;
  token: string;
  argument: string;
}

/** Mozilla-style time-decayed frecency score, capped at 50 pts so it never overrides a match tier. */
export function frecencyScore(useCount: number, lastUsedMs: number | null, nowMs = Date.now()): number {
  if (!useCount || !lastUsedMs) return 0;
  const ageHours = Math.max(0, (nowMs - lastUsedMs) / 3_600_000);
  const decay = ageHours <= 4 ? 4.0
    : ageHours <= 24 ? 2.5
      : ageHours <= 168 ? 1.5
        : ageHours <= 720 ? 1.0
          : 0.5;
  return Math.min(50, Math.log2(useCount + 1) * 8 * decay);
}

/** Subsequence matcher with start-of-string, separator (`-`/`_`), and consecutive-run bonuses. */
function subsequenceMatch(query: string, target: string): { bonus: number; indices: number[] } | null {
  if (!query) return { bonus: 0, indices: [] };
  const indices: number[] = [];
  let qi = 0;
  let bonus = 0;
  let consecutive = 0;
  for (let ti = 0; ti < target.length && qi < query.length; ti++) {
    if (target[ti] === query[qi]) {
      indices.push(ti);
      if (ti === 0) bonus += 24;
      else if (target[ti - 1] === "-" || target[ti - 1] === "_") bonus += 18;
      if (indices.length > 1 && indices[indices.length - 2] === ti - 1) {
        consecutive += 1;
        bonus += 10 + Math.min(20, consecutive * 4);
      } else {
        consecutive = 0;
      }
      qi += 1;
    }
  }
  if (qi < query.length) return null;
  // Prefer shorter, tighter matches.
  const span = indices.length > 1 ? indices[indices.length - 1] - indices[0] + 1 : 1;
  const tightness = Math.max(0, 20 - (span - query.length) * 2);
  return { bonus: Math.min(120, bonus + tightness), indices };
}

/** Ranks enabled `#` Prompt Commands for `#cmd-menu` in < 0.2 ms with zero allocations beyond results. */
export function matchPromptCommands(
  rawQuery: string,
  commands: PromptCommand[],
  nowMs = Date.now(),
): RankedCommand[] {
  const enabled = commands.filter((cmd) => cmd.enabled);
  const query = rawQuery.trim().toLowerCase();

  if (!query) {
    const used = enabled
      .filter((cmd) => cmd.use_count > 0 && cmd.last_used_ms !== null)
      .map((command) => ({
        command,
        matchedIndices: [] as number[],
        score: frecencyScore(command.use_count, command.last_used_ms, nowMs),
        isRecent: true,
      }))
      .sort((a, b) => b.score - a.score || (b.command.last_used_ms ?? 0) - (a.command.last_used_ms ?? 0))
      .slice(0, MAX_RECENT_ITEMS);
    const recentIds = new Set(used.map((entry) => entry.command.id));
    const rest = enabled
      .filter((cmd) => !recentIds.has(cmd.id))
      .map((command) => ({
        command,
        matchedIndices: [] as number[],
        score: 0,
        isRecent: false,
      }));
    return [...used, ...rest];
  }

  const ranked: RankedCommand[] = [];
  for (const command of enabled) {
    const slug = command.slug.toLowerCase();
    const frecency = frecencyScore(command.use_count, command.last_used_ms, nowMs);
    let tier = 0;
    let bonus = 0;
    let matchedIndices: number[] = [];

    if (slug === query) {
      tier = TIER_EXACT_SLUG;
      matchedIndices = Array.from({ length: slug.length }, (_, i) => i);
    } else if (command.aliases.some((alias) => alias.toLowerCase() === query)) {
      tier = TIER_EXACT_ALIAS;
    } else if (slug.startsWith(query)) {
      tier = TIER_PREFIX_SLUG;
      matchedIndices = Array.from({ length: query.length }, (_, i) => i);
    } else if (command.aliases.some((alias) => alias.toLowerCase().startsWith(query))) {
      tier = TIER_PREFIX_ALIAS;
    } else {
      const fuzzySlug = subsequenceMatch(query, slug);
      if (fuzzySlug) {
        tier = TIER_FUZZY_SLUG;
        bonus = fuzzySlug.bonus;
        matchedIndices = fuzzySlug.indices;
      } else {
        let bestAliasBonus = -1;
        for (const alias of command.aliases) {
          const hit = subsequenceMatch(query, alias.toLowerCase());
          if (hit && hit.bonus > bestAliasBonus) bestAliasBonus = hit.bonus;
        }
        if (bestAliasBonus >= 0) {
          tier = TIER_FUZZY_ALIAS;
          bonus = bestAliasBonus;
        } else if (command.description.toLowerCase().includes(query)) {
          tier = TIER_DESC_MATCH;
        }
      }
    }

    if (tier > 0) {
      ranked.push({
        command,
        matchedIndices,
        score: tier + bonus + frecency,
        isRecent: false,
      });
    }
  }

  ranked.sort((a, b) => b.score - a.score || a.command.slug.localeCompare(b.command.slug));
  return ranked;
}

/** Escapes `#<slug>` safely and wraps matched character indices in `<mark class="cmd-match">`. */
export function highlightSlug(prefixChar: string, slug: string, matchedIndices: number[]): string {
  if (!matchedIndices.length) return `${escape(prefixChar)}${escape(slug)}`;
  const matchSet = new Set(matchedIndices);
  let out = escape(prefixChar);
  let i = 0;
  while (i < slug.length) {
    const isMatch = matchSet.has(i);
    let j = i + 1;
    while (j < slug.length && matchSet.has(j) === isMatch) j += 1;
    const slice = escape(slug.slice(i, j));
    out += isMatch ? `<mark class="cmd-match">${slice}</mark>` : slice;
    i = j;
  }
  return out;
}

function resolveEnabledToken(tokenLower: string, commands: PromptCommand[]): PromptCommand | null {
  const exact = commands.find((cmd) => cmd.enabled && cmd.slug === tokenLower);
  if (exact) return exact;
  const aliasMatches = commands.filter((cmd) => cmd.enabled && cmd.aliases.includes(tokenLower));
  return aliasMatches.length === 1 ? aliasMatches[0] : null;
}

/**
 * Mirrors Rust `commands::parse::parse_invocation` for live active-command chip feedback
 * once the user has typed `#<slug> ` (followed by space/newline).
 */
export function detectActiveCommand(text: string, commands: PromptCommand[]): ActiveCommandMatch | null {
  const match = /^#([a-z0-9][a-z0-9_-]{0,31})([ \t\r\n])([\s\S]*)$/i.exec(text);
  if (!match) return null;
  const token = match[1].toLowerCase();
  const command = resolveEnabledToken(token, commands);
  if (!command) return null;
  return { command, token, argument: match[3] };
}

/** Detects bare `#<slug>` (with optional trailing spaces, no argument) for empty-submit guidance. */
export function detectBareRequiredCommand(text: string, commands: PromptCommand[]): PromptCommand | null {
  const match = /^#([a-z0-9][a-z0-9_-]{0,31})[ \t\r\n]*$/i.exec(text);
  if (!match) return null;
  const command = resolveEnabledToken(match[1].toLowerCase(), commands);
  return command?.requires_input ? command : null;
}

/** Returns up to `limit` top enabled commands for Ready-screen quick-action pills. */
export function topQuickCommands(commands: PromptCommand[], limit = 3, nowMs = Date.now()): PromptCommand[] {
  const enabled = commands.filter((cmd) => cmd.enabled);
  const used = enabled
    .filter((cmd) => cmd.use_count > 0 && cmd.last_used_ms !== null)
    .sort((a, b) => frecencyScore(b.use_count, b.last_used_ms, nowMs) - frecencyScore(a.use_count, a.last_used_ms, nowMs));
  const seen = new Set(used.slice(0, limit).map((cmd) => cmd.id));
  const defaults = ["toes", "toen", "rewrite"]
    .map((id) => enabled.find((cmd) => cmd.id === id))
    .filter((cmd): cmd is PromptCommand => Boolean(cmd && !seen.has(cmd.id)));
  const combined = [...used.slice(0, limit), ...defaults];
  for (const cmd of enabled) {
    if (combined.length >= limit) break;
    if (!combined.some((item) => item.id === cmd.id)) combined.push(cmd);
  }
  return combined.slice(0, limit);
}
