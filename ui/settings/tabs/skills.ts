import { ipc } from "../../ipc/commands";
import { confirmAction, escape, icon, required } from "../../lib/dom";
import { t } from "../../lib/i18n";
import { composeSkillMarkdown, parseSkillMarkdown } from "../../lib/skill_frontmatter";
import { appState } from "../../state/store";
import type { SettingsContext } from "../context";

type SkillEditorMode = "structured" | "raw";

export class SkillsTab {
  private skillFile: { markdown: string; name: string; revision: string | null } | null = null;
  private skillOriginalMarkdown = "";
  private skillMode: SkillEditorMode = "structured";
  private skillExtraLines: string[] = [];
  private skillRawFallbackNotice = false;
  private skillFilter = "";

  constructor(private ctx: SettingsContext) {}

  isEditingSkill(): boolean {
    return this.skillFile !== null;
  }

  hasEdits(): boolean {
    return this.skillFile !== null && this.currentSkillMarkdown() !== this.skillOriginalMarkdown;
  }

  resetEditor(clearFilter = false) {
    this.skillFile = null;
    this.skillRawFallbackNotice = false;
    if (clearFilter) this.skillFilter = "";
  }

  private currentSkillMarkdown(): string {
    if (!this.skillFile) return "";
    if (this.skillMode === "raw") {
      return this.ctx.content.querySelector<HTMLTextAreaElement>('[name="markdown"]')?.value ?? this.skillFile.markdown;
    }
    const name = this.ctx.content.querySelector<HTMLInputElement>('[name="skill_name"]')?.value ?? this.skillFile.name;
    const description = this.ctx.content.querySelector<HTMLInputElement>('[name="skill_description"]')?.value ?? "";
    const body = this.ctx.content.querySelector<HTMLTextAreaElement>('[name="skill_body"]')?.value ?? "";
    return composeSkillMarkdown({
      name,
      description,
      extraLines: this.skillExtraLines,
      body,
    });
  }

  private openSkillEditor(entry: { markdown: string; name: string; revision: string | null }) {
    this.skillFile = { ...entry };
    this.skillOriginalMarkdown = entry.markdown;
    const parsed = parseSkillMarkdown(entry.markdown);
    if (parsed) {
      this.skillMode = "structured";
      this.skillExtraLines = parsed.extraLines;
      this.skillRawFallbackNotice = false;
      this.skillOriginalMarkdown = composeSkillMarkdown(parsed);
      this.skillFile.markdown = this.skillOriginalMarkdown;
    } else {
      this.skillMode = "raw";
      this.skillExtraLines = [];
      this.skillRawFallbackNotice = true;
    }
    this.ctx.setStatus();
    this.ctx.render();
    const focusTarget = this.skillMode === "raw"
      ? '[name="markdown"]'
      : entry.revision ? '[name="skill_description"]' : '[name="skill_name"]';
    required(focusTarget, this.ctx.content).focus();
  }

  async leaveSkillEditor() {
    if (!await this.ctx.confirmLeave() || !this.skillFile) return;
    const previousName = this.skillFile?.name ?? "";
    this.skillFile = null;
    this.skillRawFallbackNotice = false;
    this.ctx.setStatus();
    this.ctx.render();
    const backFocus = previousName
      ? this.ctx.content.querySelector<HTMLElement>(`[data-settings="edit-skill"][data-id="${CSS.escape(previousName)}"]`)
      : null;
    (backFocus ?? required('[data-settings="new-skill"]', this.ctx.content)).focus();
  }

  private renderSkillReferencesMarkup(references: string[]): string {
    if (!references.length) return `<p class="muted">${escape(t("skill.no_references"))}</p>`;
    return `<ul class="skill-ref-list">${references.map((filename) => `
      <li class="skill-ref-chip">
        <span>${escape(filename)}</span>
        <button type="button" class="mini danger" data-settings="remove-reference" data-id="${escape(filename)}" aria-label="${escape(t("skill.reference_remove", { name: filename }))}" title="${escape(t("skill.reference_remove", { name: filename }))}">${icon("x")}</button>
      </li>`).join("")}</ul>`;
  }

  private renderSkillLibraryItems() {
    const container = this.ctx.content.querySelector("#skill-library-list");
    if (!container) return;
    const query = this.skillFilter.trim().toLowerCase();
    const list = query
      ? appState.skills.filter((skill) => `${skill.name} ${skill.description}`.toLowerCase().includes(query))
      : appState.skills;
    const entries = list.map((skill) => {
      const refSuffix = skill.references.length
        ? ` · ${t(skill.references.length === 1 ? "app.ref_count_one" : "app.ref_count_many", { count: skill.references.length })}`
        : "";
      return `<section class="skill-entry${skill.enabled ? "" : " is-off"}">
        <div class="row spread"><strong>${escape(skill.name)}</strong><span class="muted">${escape(t(skill.enabled ? "skill.enabled" : "skill.disabled"))}${escape(refSuffix)}</span></div>
        <p>${escape(skill.description)}</p>
        <div class="row wrap">
          ${skill.enabled ? `<button type="button" class="quiet" data-settings="use-skill" data-id="${escape(skill.name)}">${escape(t("skill.use"))}</button>` : ""}
          <button type="button" class="quiet" data-settings="edit-skill" data-id="${escape(skill.name)}" aria-label="${escape(t("skill.edit"))} ${escape(skill.name)}">${escape(t("skill.edit"))}</button>
          <button type="button" class="quiet" data-settings="duplicate-skill" data-id="${escape(skill.name)}">${escape(t("skill.duplicate"))}</button>
          <button type="button" class="quiet" data-settings="toggle-skill" data-id="${escape(skill.name)}">${escape(t(skill.enabled ? "skill.disable" : "skill.enable"))}</button>
          <button type="button" class="quiet" data-settings="export-skill" data-id="${escape(skill.name)}">${escape(t("skill.export"))}</button>
          <button type="button" class="quiet danger" data-settings="delete-skill" data-id="${escape(skill.name)}">${icon("trash-2")}${escape(t("skill.delete"))}</button>
        </div>
      </section>`;
    }).join("");
    container.innerHTML = entries || `<p class="muted">${escape(t(query ? "catalog.empty" : "skill.empty"))}</p>`;
  }

  render() {
    if (this.skillFile) {
      const entry = this.skillFile;
      const loaded = appState.skills.find((skill) => skill.name === entry.name);
      const parsed = this.skillMode === "structured" ? parseSkillMarkdown(entry.markdown) : null;
      const mode: SkillEditorMode = parsed ? "structured" : "raw";
      this.skillMode = mode;
      const isExisting = Boolean(entry.revision);
      const fieldsMarkup = mode === "structured" && parsed ? `
        <label>${escape(t("skill.name_label"))}
          <input name="skill_name" required maxlength="64" pattern="[a-z0-9]+(-[a-z0-9]+)*" value="${escape(parsed.name)}" ${isExisting ? "readonly" : ""} spellcheck="false" autocomplete="off">
          <span class="muted">${escape(t(isExisting ? "skill.name_readonly_hint" : "skill.name_hint"))}</span>
        </label>
        <label>
          <span class="row spread"><span>${escape(t("skill.description_label"))}</span><span id="skill-desc-count" class="muted">${parsed.description.length} / 1,024</span></span>
          <input name="skill_description" required maxlength="1024" value="${escape(parsed.description)}" placeholder="${escape(t("skill.description_hint"))}">
        </label>
        <label>${escape(t("skill.body_label"))}
          <textarea name="skill_body" class="markdown-editor" rows="10" spellcheck="true" required>${escape(parsed.body)}</textarea>
        </label>` : `
        ${this.skillRawFallbackNotice ? `<p class="muted">${escape(t("skill.raw_fallback"))}</p>` : ""}
        <label>SKILL.md <textarea name="markdown" class="markdown-editor" rows="12" spellcheck="false" required>${escape(entry.markdown)}</textarea></label>`;
      this.ctx.content.innerHTML = `
      <form data-form="skill" class="stack">
        <div class="row spread wrap">
          <h2>${isExisting ? escape(t("skill.edit_named", { name: entry.name })) : escape(t("skill.new"))}</h2>
          <div class="row wrap">
            <div class="mode-toggle" role="group" aria-label="${escape(t("skill.editor_mode"))}">
              <button type="button" class="quiet" data-settings="skill-mode" data-id="structured" aria-pressed="${mode === "structured"}">${escape(t("skill.mode_structured"))}</button>
              <button type="button" class="quiet" data-settings="skill-mode" data-id="raw" aria-pressed="${mode === "raw"}">${escape(t("skill.mode_raw"))}</button>
            </div>
            <button type="button" class="quiet" data-settings="skills-back">${escape(t("skill.back"))}</button>
          </div>
        </div>
        <p class="muted">${escape(t("settings.save_section"))}</p>
        ${fieldsMarkup}
        <p class="muted">${escape(t("skill.instructions"))}</p>
        ${loaded ? `<section class="stack compact skill-references">
          <div class="row spread wrap">
            <h3>${escape(t("skill.references_heading"))}</h3>
            <button type="button" class="quiet" data-settings="add-reference">${icon("plus")} ${escape(t("native.reference_title"))}</button>
          </div>
          <div data-skill-references>${this.renderSkillReferencesMarkup(loaded.references)}</div>
        </section>` : ""}
        <div class="form-actions"><button type="submit" class="primary">${escape(t("skill.save"))}</button></div>
      </form>`;
      return;
    }
    this.ctx.content.innerHTML = `
      <div class="stack">
        <div class="row spread wrap">
          <h2>${escape(t("skill.library"))}</h2>
          <div class="row wrap">
            <button type="button" class="quiet" data-settings="import-skill">${escape(t("skill.import"))}</button>
            <button type="button" class="primary" data-settings="new-skill">${icon("plus")} ${escape(t("skill.new"))}</button>
          </div>
        </div>
        ${appState.skills.length ? `<input id="settings-skill-filter" type="search" value="${escape(this.skillFilter)}" placeholder="${escape(t("app.find_skill"))}" aria-label="${escape(t("app.filter_skills"))}">` : ""}
        <div id="skill-library-list" class="stack"></div>
      </div>`;
    this.renderSkillLibraryItems();
  }

  onInput(input: HTMLInputElement | HTMLTextAreaElement) {
    if (input.id === "settings-skill-filter") {
      this.skillFilter = input.value;
      this.renderSkillLibraryItems();
    }
    if (input.name === "skill_description") {
      const counter = this.ctx.content.querySelector("#skill-desc-count");
      if (counter) counter.textContent = `${input.value.length} / 1,024`;
    }
  }

  async onButton(action: string, id: string, button: HTMLButtonElement): Promise<boolean> {
    if (action === "new-skill") {
      if (!await this.ctx.confirmLeave()) return true;
      this.openSkillEditor({ markdown: t("skill.starter"), revision: null, name: "" });
      return true;
    }
    if (action === "skills-back") {
      await this.leaveSkillEditor();
      return true;
    }
    if (action === "skill-mode" && this.skillFile) {
      const targetMode = id as SkillEditorMode;
      if (targetMode === this.skillMode) return true;
      const current = this.currentSkillMarkdown();
      if (targetMode === "structured") {
        const parsed = parseSkillMarkdown(current);
        if (!parsed) {
          this.ctx.setStatus(t("error.skill_header"), true);
          return true;
        }
        this.skillExtraLines = parsed.extraLines;
        this.skillRawFallbackNotice = false;
      }
      this.skillFile.markdown = current;
      this.skillMode = targetMode;
      this.ctx.setStatus();
      this.ctx.render();
      required(`[data-settings="skill-mode"][data-id="${targetMode}"]`, this.ctx.content).focus();
      return true;
    }
    if (action === "edit-skill" || action === "duplicate-skill") {
      await this.ctx.runScoped("skill-open", button, async (isCurrent) => {
        const file = await ipc.readSkill(id);
        if (!isCurrent()) return;
        const entry = action === "edit-skill" ? file : {
          name: "",
          revision: null,
          markdown: file.markdown.replace(/^name:[^\r\n]*/m, `name: ${id.slice(0, 56).replace(/-+$/, "")}-copy`),
        };
        this.openSkillEditor(entry);
      });
      return true;
    }
    if (action === "import-skill") {
      await this.ctx.runScoped("skill-import", button, async (isCurrent) => {
        const markdown = await ipc.importSkill();
        if (markdown && isCurrent()) {
          this.openSkillEditor({ name: "", markdown, revision: null });
        }
      });
      return true;
    }
    if (action === "toggle-skill") {
      await this.ctx.runScoped(`skill-toggle:${id}`, button, async (isCurrent) => {
        const skill = appState.skills.find((entry) => entry.name === id);
        if (!skill) return;
        this.ctx.replaceSkills(await ipc.toggleSkill(id, !skill.enabled));
        if (!isCurrent()) return;
        this.renderSkillLibraryItems();
        this.ctx.content.querySelector<HTMLElement>(`[data-settings="toggle-skill"][data-id="${CSS.escape(id)}"]`)?.focus();
      });
      return true;
    }
    if (action === "delete-skill") {
      await this.ctx.runScoped(`skill-delete:${id}`, button, async (isCurrent) => {
        if (!await confirmAction(
          t("skill.delete_title", { name: id }), t("skill.delete_detail"), t("skill.delete"), true,
        )) return;
        this.ctx.replaceSkills(await ipc.deleteSkill(id));
        if (!isCurrent()) return;
        this.ctx.render();
        const nextFocus = this.ctx.content.querySelector<HTMLElement>('[data-settings="edit-skill"]')
          ?? required('[data-settings="new-skill"]', this.ctx.content);
        nextFocus.focus();
        this.ctx.setStatus(t("skill.deleted", { name: id }));
      });
      return true;
    }
    if (action === "export-skill") {
      await this.ctx.runScoped(`skill-export:${id}`, button, async () => {
        await ipc.exportSkill(id);
      });
      return true;
    }
    if (action === "add-reference" && this.skillFile?.name) {
      await this.ctx.runScoped("skill-ref-add", button, async (isCurrent) => {
        const name = this.skillFile!.name;
        this.ctx.replaceSkills(await ipc.skillReference(name));
        if (!isCurrent()) return;
        const references = appState.skills.find((skill) => skill.name === name)?.references ?? [];
        required("[data-skill-references]", this.ctx.content).innerHTML = this.renderSkillReferencesMarkup(references);
      });
      return true;
    }
    if (action === "remove-reference" && this.skillFile?.name && id) {
      await this.ctx.runScoped(`skill-ref-remove:${id}`, button, async (isCurrent) => {
        const name = this.skillFile!.name;
        if (!await confirmAction(
          t("skill.reference_remove_title"),
          t("skill.reference_remove_detail", { name: id }),
          t("skill.delete"),
          true,
        )) return;
        this.ctx.replaceSkills(await ipc.removeSkillReference(name, id));
        if (!isCurrent()) return;
        const references = appState.skills.find((skill) => skill.name === name)?.references ?? [];
        required("[data-skill-references]", this.ctx.content).innerHTML = this.renderSkillReferencesMarkup(references);
        this.ctx.content.querySelector<HTMLElement>('[data-settings="add-reference"]')?.focus();
        this.ctx.setStatus(t("skill.reference_removed", { name: id }));
      });
      return true;
    }
    if (action === "use-skill") {
      const skill = appState.skills.find((entry) => entry.name === id && entry.enabled);
      if (skill) this.ctx.closeForSkill(skill);
      return true;
    }
    return false;
  }

  async onSubmit(isCurrent: () => boolean) {
    const markdown = this.currentSkillMarkdown();
    this.ctx.replaceSkills(await ipc.saveSkill(markdown, this.skillFile?.revision ?? null));
    if (!isCurrent()) return;
    const name = parseSkillMarkdown(markdown)?.name ?? this.skillFile?.name;
    this.skillFile = null;
    this.skillRawFallbackNotice = false;
    this.skillFilter = "";
    this.ctx.render();
    const edit = name ? this.ctx.content.querySelector<HTMLElement>(`[data-settings="edit-skill"][data-id="${CSS.escape(name)}"]`) : null;
    (edit ?? required('[data-settings="new-skill"]', this.ctx.content)).focus();
    this.ctx.setStatus(t("skill.saved"));
  }
}
