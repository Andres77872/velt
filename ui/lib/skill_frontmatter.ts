export interface ParsedSkill {
  name: string;
  description: string;
  extraLines: string[];
  body: string;
}

function unquoteYamlScalar(raw: string): string | null {
  const value = raw.trim();
  if (!value) return "";
  if (value === "|" || value === ">" || value.startsWith("|-") || value.startsWith(">-") || value.startsWith("|+") || value.startsWith(">+")) {
    return null;
  }
  if (value.startsWith('"') && value.endsWith('"') && value.length >= 2) {
    try {
      const parsed: unknown = JSON.parse(value);
      return typeof parsed === "string" ? parsed : null;
    } catch {
      return null;
    }
  }
  if (value.startsWith("'") && value.endsWith("'") && value.length >= 2) {
    return value.slice(1, -1).replace(/''/g, "'");
  }
  return value;
}

function formatYamlScalar(value: string): string {
  const trimmed = value.replace(/\r\n?/g, "\n");
  const needsQuotes = trimmed !== trimmed.trim()
    || /[\n\t:#[\]{},&*!|>'"%@`?]/.test(trimmed)
    || /^(?:true|false|null|~|yes|no|on|off|-?\d+(?:\.\d+)?)$/i.test(trimmed)
    || trimmed.startsWith("-");
  return needsQuotes ? JSON.stringify(trimmed) : trimmed;
}

export function parseSkillMarkdown(markdown: string): ParsedSkill | null {
  const normalized = markdown.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
  if (!normalized.startsWith("---\n")) return null;
  const lines = normalized.split("\n");
  let closing = -1;
  for (let i = 1; i < lines.length; i += 1) {
    if (lines[i].trimEnd() === "---") {
      closing = i;
      break;
    }
  }
  if (closing < 0) return null;
  const frontmatter = lines.slice(1, closing);
  let name: string | null = null;
  let description: string | null = null;
  const extraLines: string[] = [];
  for (const line of frontmatter) {
    if (!line.trim()) continue;
    if (/^\s/.test(line)) return null;
    const match = line.match(/^([A-Za-z0-9_-]+):(.*)$/);
    if (!match) return null;
    const [, key, rest] = match;
    if (key === "name") {
      if (name !== null) return null;
      const parsed = unquoteYamlScalar(rest);
      if (parsed === null) return null;
      name = parsed;
    } else if (key === "description") {
      if (description !== null) return null;
      const parsed = unquoteYamlScalar(rest);
      if (parsed === null) return null;
      description = parsed;
    } else {
      extraLines.push(line);
    }
  }
  if (name === null || description === null) return null;
  const body = lines.slice(closing + 1).join("\n").replace(/^\n+/, "");
  return { name, description, extraLines, body };
}

export function composeSkillMarkdown(parsed: ParsedSkill): string {
  const header = [
    "---",
    `name: ${formatYamlScalar(parsed.name.trim())}`,
    `description: ${formatYamlScalar(parsed.description.trim())}`,
    ...parsed.extraLines,
    "---",
  ];
  const body = parsed.body.replace(/\r\n?/g, "\n").replace(/^\n+/, "");
  return `${header.join("\n")}\n\n${body.endsWith("\n") || !body ? body : `${body}\n`}`;
}
