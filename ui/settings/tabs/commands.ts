import { ipc } from "../../ipc/commands";
import { confirmAction, escape, icon, required } from "../../lib/dom";
import { t } from "../../lib/i18n";
import { appState } from "../../state/store";
import type { PromptCommand, SaveCommandInput } from "../../types";
import type { SettingsContext } from "../context";

interface CommandDraft {
  id: string | null;
  origin: "builtin" | "custom";
  modified: boolean;
  slug: string;
  description: string;
  argument_hint: string;
  icon: string;
  aliases: string[];
  prompt: string;
  requires_input: boolean;
  web_search: "off" | "inherit";
  context_mode: "isolated" | "thread";
  profile_id: string | null;
  enabled: boolean;
}

function draftFromCommand(cmd: PromptCommand): CommandDraft {
  return {
    id: cmd.id,
    origin: cmd.origin,
    modified: cmd.modified,
    slug: cmd.slug,
    description: cmd.description,
    argument_hint: cmd.argument_hint,
    icon: cmd.icon,
    aliases: [...cmd.aliases],
    prompt: cmd.prompt,
    requires_input: cmd.requires_input,
    web_search: cmd.web_search,
    context_mode: cmd.context_mode,
    profile_id: cmd.profile_id,
    enabled: cmd.enabled,
  };
}

function emptyDraft(): CommandDraft {
  return {
    id: null,
    origin: "custom",
    modified: false,
    slug: "",
    description: "",
    argument_hint: t("cmd.hint.text"),
    icon: "terminal",
    aliases: [],
    prompt: "",
    requires_input: true,
    web_search: "off",
    context_mode: "isolated",
    profile_id: null,
    enabled: true,
  };
}

function parseAliasInput(raw: string): string[] {
  return raw
    .split(/[,\s]+/)
    .map((item) => item.trim().replace(/^#+/, "").toLowerCase())
    .filter(Boolean);
}

export class CommandsTab {
  private editing: CommandDraft | null = null;
  private filter = "";

  constructor(private ctx: SettingsContext) {}

  isEditingCommand(): boolean {
    return this.editing !== null;
  }

  resetEditor(clearFilter = false) {
    this.editing = null;
    if (clearFilter) this.filter = "";
  }

  private openEditor(draft: CommandDraft) {
    this.editing = { ...draft, aliases: [...draft.aliases] };
    this.ctx.setStatus();
    this.ctx.render();
    const target = draft.id ? '[name="cmd_prompt"]' : '[name="cmd_slug"]';
    required(target, this.ctx.content).focus();
  }

  async leaveEditor() {
    if (!await this.ctx.confirmLeave() || !this.editing) return;
    const previousId = this.editing?.id ?? "";
    this.editing = null;
    this.ctx.setStatus();
    this.ctx.render();
    const backFocus = previousId
      ? this.ctx.content.querySelector<HTMLElement>(`[data-settings="edit-command"][data-id="${CSS.escape(previousId)}"]`)
      : null;
    (backFocus ?? required('[data-settings="new-command"]', this.ctx.content)).focus();
  }

  private renderCommandCard(cmd: PromptCommand): string {
    const overrideProfile = cmd.profile_id
      ? appState.settings.profiles.find((p) => p.id === cmd.profile_id)
      : undefined;
    const metaParts = [
      cmd.aliases.length ? t("cmd.aliases_prefix", { aliases: cmd.aliases.join(", ") }) : null,
      t(cmd.context_mode === "isolated" ? "cmd.meta_one_shot" : "cmd.meta_thread"),
      t(cmd.web_search === "off" ? "cmd.meta_no_search" : "cmd.meta_search_inherit"),
      overrideProfile ? overrideProfile.name : null,
    ].filter(Boolean).join(" · ");

    const badges = cmd.origin === "builtin"
      ? `<span class="badge">${escape(t("cmd.badge_builtin"))}</span>${cmd.modified ? `<span class="badge warn">${escape(t("cmd.badge_modified"))}</span>` : ""}`
      : `<span class="badge ok">${escape(t("cmd.badge_custom"))}</span>`;

    const name = `#${escape(cmd.slug)}`;
    return `<section class="skill-entry command-entry${cmd.enabled ? "" : " is-off"}" aria-label="${name}">
      <div class="command-info">
        <strong class="cmd-mono">${name}</strong>
        ${cmd.enabled ? "" : `<span class="badge warn">${escape(t("cmd.disabled"))}</span>`}
        <p>${escape(cmd.description)}</p>
      </div>
      <div class="command-primary row">
        ${cmd.enabled ? `<button type="button" class="quiet" data-settings="use-command" data-id="${escape(cmd.id)}" aria-label="${escape(t("cmd.use"))} ${name}">${escape(t("cmd.use"))}</button>` : ""}
        <button type="button" class="quiet" data-settings="edit-command" data-id="${escape(cmd.id)}" aria-label="${escape(t("cmd.edit"))} ${name}">${escape(t("cmd.edit"))}</button>
      </div>
      <details class="command-more">
        <summary>${escape(t("cmd.more_actions"))}<span class="sr-only"> ${name}</span></summary>
        <div class="row wrap">${badges}<small class="muted">${escape(metaParts)}</small></div>
        <div class="row wrap">
        <button type="button" class="quiet" data-settings="duplicate-command" data-id="${escape(cmd.id)}">${escape(t("cmd.duplicate"))}</button>
        <button type="button" class="quiet" data-settings="toggle-command" data-id="${escape(cmd.id)}">${escape(t(cmd.enabled ? "cmd.disable" : "cmd.enable"))}</button>
        ${cmd.origin === "builtin" && cmd.modified ? `<button type="button" class="quiet" data-settings="reset-command" data-id="${escape(cmd.id)}">${icon("rotate-ccw")}${escape(t("cmd.reset"))}</button>` : ""}
        ${cmd.origin === "custom" ? `<button type="button" class="quiet danger" data-settings="delete-command" data-id="${escape(cmd.id)}">${icon("trash-2")}${escape(t("cmd.delete"))}</button>` : ""}
        </div>
      </details>
    </section>`;
  }

  private renderLibraryItems() {
    const container = this.ctx.content.querySelector("#command-library-list");
    if (!container) return;
    const query = this.filter.trim().toLowerCase().replace(/^#+/, "");
    const matches = (cmd: PromptCommand) => !query
      || cmd.slug.toLowerCase().includes(query)
      || cmd.description.toLowerCase().includes(query)
      || cmd.aliases.some((alias) => alias.toLowerCase().includes(query));

    const builtins = appState.commands.filter((cmd) => cmd.origin === "builtin" && matches(cmd));
    const customs = appState.commands.filter((cmd) => cmd.origin === "custom" && matches(cmd));

    const sections: string[] = [];
    if (builtins.length) {
      sections.push(`<section class="stack compact">
        <h3 class="command-section-title">${escape(t("cmd.section_builtin"))} (${builtins.length})</h3>
        ${builtins.map((cmd) => this.renderCommandCard(cmd)).join("")}
      </section>`);
    }
    if (customs.length || !query) {
      sections.push(`<section class="stack compact">
        <h3 class="command-section-title">${escape(t("cmd.section_custom"))} (${customs.length})</h3>
        ${customs.length ? customs.map((cmd) => this.renderCommandCard(cmd)).join("") : `<p class="muted">${escape(t("cmd.empty_custom"))}</p>`}
      </section>`);
    }
    container.innerHTML = sections.join("") || `<p class="muted">${escape(t("catalog.empty"))}</p>`;
  }

  render() {
    if (this.editing) {
      const draft = this.editing;
      const isExisting = Boolean(draft.id);
      const hasCustomExecOptions = !draft.requires_input
        || draft.web_search === "inherit"
        || draft.context_mode === "thread"
        || Boolean(draft.profile_id);
      const validProfileId = draft.profile_id
        && appState.settings.profiles.some((p) => p.id === draft.profile_id)
        ? draft.profile_id
        : "";
      const profileOptions = [
        `<option value=""${validProfileId === "" ? " selected" : ""}>${escape(t("cmd.profile_active"))}</option>`,
        ...appState.settings.profiles.map((profile) =>
          `<option value="${escape(profile.id)}"${validProfileId === profile.id ? " selected" : ""}>${escape(profile.name)} · ${escape(profile.model)}</option>`),
      ].join("");

      const badges = draft.origin === "builtin"
        ? `<span class="badge">${escape(t("cmd.badge_builtin"))}</span>${draft.modified ? `<span class="badge warn">${escape(t("cmd.badge_modified"))}</span>` : ""}`
        : "";

      this.ctx.content.innerHTML = `
      <form data-form="command" class="stack">
        <div class="row spread wrap">
          <div class="row wrap">
            <h2>${isExisting ? escape(t("cmd.edit_named", { slug: draft.slug })) : escape(t("cmd.new"))}</h2>
            ${badges}
          </div>
          <div class="row wrap">
            ${draft.origin === "builtin" && draft.modified && draft.id ? `<button type="button" class="quiet" data-settings="reset-command" data-id="${escape(draft.id)}">${icon("rotate-ccw")}${escape(t("cmd.reset"))}</button>` : ""}
            <button type="button" class="quiet" data-settings="commands-back">${escape(t("cmd.back"))}</button>
          </div>
        </div>
        <p class="muted">${escape(t("settings.save_section"))}</p>
        <div class="field-pair command-name">
          <div><label>${escape(t("cmd.slug_label"))}
            <span class="slug-input-wrap"><span class="slug-prefix" aria-hidden="true">#</span><input name="cmd_slug" required maxlength="32" pattern="[a-zA-Z0-9][a-zA-Z0-9_\\-]*" value="${escape(draft.slug)}" aria-describedby="cmd-slug-help" spellcheck="false" autocomplete="off"></span>
          </label></div>
          <div><label>${escape(t("cmd.aliases_label"))}
            <input name="cmd_aliases" value="${escape(draft.aliases.join(", "))}" placeholder="${escape(t("cmd.aliases_placeholder"))}" spellcheck="false" autocomplete="off">
          </label></div>
        </div>
        <p class="muted" id="cmd-slug-help">${escape(t("cmd.slug_hint"))}</p>
        <label>
          <span class="row spread"><span>${escape(t("cmd.description_label"))}</span><span id="cmd-desc-count" class="muted">${draft.description.length} / 240</span></span>
          <input name="cmd_description" required maxlength="240" value="${escape(draft.description)}" placeholder="${escape(t("cmd.description_placeholder"))}">
        </label>
        <label>${escape(t("cmd.arg_hint_label"))}
          <input name="cmd_arg_hint" maxlength="48" value="${escape(draft.argument_hint)}" placeholder="${escape(t("cmd.arg_hint_placeholder"))}" spellcheck="false" autocomplete="off">
        </label>
        <label>
          <span class="row spread"><span>${escape(t("cmd.prompt_label"))}</span><span id="cmd-prompt-count" class="muted">${draft.prompt.length} / 8,192</span></span>
          <textarea name="cmd_prompt" class="markdown-editor" rows="8" maxlength="8192" spellcheck="true" required placeholder="${escape(t("cmd.prompt_placeholder"))}">${escape(draft.prompt)}</textarea>
          <span class="muted">${escape(t("cmd.prompt_helper"))}</span>
        </label>
        <details class="capabilities"${hasCustomExecOptions ? " open" : ""}>
          <summary>${escape(t("cmd.options_heading"))}</summary>
          <div class="stack compact command-options-body">
            <div class="switch-row">
              <label class="check"><input type="checkbox" role="switch" name="cmd_requires_input"${draft.requires_input ? " checked" : ""}> ${escape(t("cmd.requires_input"))}</label>
              <p class="muted">${escape(t("cmd.requires_input_detail"))}</p>
            </div>
            <div class="switch-row">
              <label class="check"><input type="checkbox" role="switch" name="cmd_allow_search"${draft.web_search === "inherit" ? " checked" : ""}> ${escape(t("cmd.allow_search"))}</label>
              <p class="muted">${escape(t("cmd.allow_search_detail"))}</p>
            </div>
            <div class="switch-row">
              <label class="check"><input type="checkbox" role="switch" name="cmd_include_history"${draft.context_mode === "thread" ? " checked" : ""}> ${escape(t("cmd.include_history"))}</label>
              <p class="muted">${escape(t("cmd.include_history_detail"))}</p>
            </div>
            <label>${escape(t("cmd.profile_override"))}
              <select name="cmd_profile_id">${profileOptions}</select>
            </label>
          </div>
        </details>
        <div class="form-actions"><button type="submit" class="primary">${escape(t("cmd.save"))}</button></div>
      </form>`;
      return;
    }

    this.ctx.content.innerHTML = `
      <div class="stack">
        <div class="row spread wrap">
          <h2>${escape(t("cmd.settings_title"))}</h2>
          <div class="row wrap">
            <button type="button" class="quiet" data-settings="import-commands">${escape(t("cmd.import"))}</button>
            <button type="button" class="quiet" data-settings="export-commands">${escape(t("cmd.export"))}</button>
            <button type="button" class="primary" data-settings="new-command">${icon("plus")} ${escape(t("cmd.new"))}</button>
          </div>
        </div>
        <p class="muted">${escape(t("cmd.settings_subtitle"))}</p>
        <input id="settings-command-filter" type="search" value="${escape(this.filter)}" placeholder="${escape(t("cmd.filter_placeholder"))}" aria-label="${escape(t("cmd.filter_label"))}">
        <div id="command-library-list" class="stack"></div>
      </div>`;
    this.renderLibraryItems();
  }

  onInput(input: HTMLInputElement | HTMLTextAreaElement) {
    if (input.id === "settings-command-filter") {
      this.filter = input.value;
      this.renderLibraryItems();
    }
    if (input.name === "cmd_description") {
      const counter = this.ctx.content.querySelector("#cmd-desc-count");
      if (counter) counter.textContent = `${input.value.length} / 240`;
    }
    if (input.name === "cmd_prompt") {
      const counter = this.ctx.content.querySelector("#cmd-prompt-count");
      if (counter) counter.textContent = `${input.value.length} / 8,192`;
    }
  }

  async onButton(action: string, id: string, button: HTMLButtonElement): Promise<boolean> {
    if (action === "new-command") {
      if (!await this.ctx.confirmLeave()) return true;
      this.openEditor(emptyDraft());
      return true;
    }
    if (action === "commands-back") {
      await this.leaveEditor();
      return true;
    }
    if (action === "edit-command" || action === "duplicate-command") {
      const target = appState.commands.find((entry) => entry.id === id);
      if (!target) return true;
      if (action === "edit-command") {
        this.openEditor(draftFromCommand(target));
      } else {
        const copySlug = `${target.slug.slice(0, 26).replace(/[-_]+$/, "")}-copy`;
        this.openEditor({
          ...draftFromCommand(target),
          id: null,
          origin: "custom",
          modified: false,
          slug: copySlug,
          aliases: [],
          enabled: true,
        });
      }
      return true;
    }
    if (action === "toggle-command") {
      await this.ctx.runScoped(`cmd-toggle:${id}`, button, async (isCurrent) => {
        const target = appState.commands.find((entry) => entry.id === id);
        if (!target) return;
        this.ctx.replaceCommands(await ipc.toggleCommand(id, !target.enabled));
        if (!isCurrent()) return;
        this.renderLibraryItems();
        const toggle = this.ctx.content.querySelector<HTMLElement>(`[data-settings="toggle-command"][data-id="${CSS.escape(id)}"]`);
        const details = toggle?.closest("details");
        if (details) details.open = true;
        toggle?.focus();
      });
      return true;
    }
    if (action === "reset-command") {
      const target = appState.commands.find((entry) => entry.id === id);
      if (!target) return true;
      await this.ctx.runScoped(`cmd-reset:${id}`, button, async (isCurrent) => {
        if (!await confirmAction(
          t("cmd.reset_title", { slug: target.slug }),
          t("cmd.reset_detail"),
          t("cmd.reset"),
          true,
        )) return;
        this.ctx.replaceCommands(await ipc.resetCommand(id));
        if (!isCurrent()) return;
        const restored = appState.commands.find((entry) => entry.id === id);
        this.editing = null;
        this.ctx.render();
        const nextFocus = this.ctx.content.querySelector<HTMLElement>(`[data-settings="edit-command"][data-id="${CSS.escape(id)}"]`)
          ?? required('[data-settings="new-command"]', this.ctx.content);
        nextFocus.focus();
        this.ctx.setStatus(t("cmd.reset_done", { slug: restored?.slug ?? target.slug }));
      });
      return true;
    }
    if (action === "delete-command") {
      const target = appState.commands.find((entry) => entry.id === id);
      if (!target) return true;
      await this.ctx.runScoped(`cmd-delete:${id}`, button, async (isCurrent) => {
        if (!await confirmAction(
          t("cmd.delete_title", { slug: target.slug }),
          t("cmd.delete_detail"),
          t("cmd.delete"),
          true,
        )) return;
        this.ctx.replaceCommands(await ipc.deleteCommand(id));
        if (!isCurrent()) return;
        this.ctx.render();
        const nextFocus = this.ctx.content.querySelector<HTMLElement>('[data-settings="edit-command"]')
          ?? required('[data-settings="new-command"]', this.ctx.content);
        nextFocus.focus();
        this.ctx.setStatus(t("cmd.deleted", { slug: target.slug }));
      });
      return true;
    }
    if (action === "use-command") {
      const target = appState.commands.find((entry) => entry.id === id && entry.enabled);
      if (target) this.ctx.closeForCommand(target);
      return true;
    }
    if (action === "export-commands") {
      await this.ctx.runScoped("cmd-export", button, async (isCurrent) => {
        const exported = await ipc.exportCommands();
        if (exported && isCurrent()) this.ctx.setStatus(t("cmd.exported"));
      });
      return true;
    }
    if (action === "import-commands") {
      await this.ctx.runScoped("cmd-import", button, async (isCurrent) => {
        const result = await ipc.importCommands();
        if (!result || !isCurrent()) return;
        this.ctx.replaceCommands(result.commands);
        this.renderLibraryItems();
        this.ctx.setStatus(t("cmd.imported", {
          added: result.summary.added,
          overrides: result.summary.updated_overrides,
          skipped: result.summary.skipped,
        }));
      });
      return true;
    }
    return false;
  }

  async onSubmit(data: FormData, isCurrent: () => boolean) {
    if (!this.editing) return;
    const rawProfileId = String(data.get("cmd_profile_id") ?? "").trim();
    const input: SaveCommandInput = {
      id: this.editing.id,
      slug: String(data.get("cmd_slug") ?? ""),
      description: String(data.get("cmd_description") ?? ""),
      argument_hint: String(data.get("cmd_arg_hint") ?? ""),
      icon: this.editing.icon,
      aliases: parseAliasInput(String(data.get("cmd_aliases") ?? "")),
      prompt: String(data.get("cmd_prompt") ?? ""),
      requires_input: data.has("cmd_requires_input"),
      web_search: data.has("cmd_allow_search") ? "inherit" : "off",
      context_mode: data.has("cmd_include_history") ? "thread" : "isolated",
      profile_id: rawProfileId || null,
      enabled: this.editing.enabled,
    };
    const updated = await ipc.saveCommand(input);
    if (!isCurrent()) return;
    this.ctx.replaceCommands(updated);
    const saved = updated.find((cmd) => cmd.slug === input.slug.trim().toLowerCase());
    this.editing = null;
    this.filter = "";
    this.ctx.render();
    const edit = saved && this.ctx.content.querySelector<HTMLElement>(`[data-settings="edit-command"][data-id="${CSS.escape(saved.id)}"]`);
    (edit ?? required('[data-settings="new-command"]', this.ctx.content)).focus();
    this.ctx.setStatus(t("cmd.saved"));
  }
}
