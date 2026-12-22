import { ipc } from "../../ipc/commands";
import { confirmAction, errorKey, errorText, escape, icon, required } from "../../lib/dom";
import { t } from "../../lib/i18n";
import { appState } from "../../state/store";
import { searchRoute, supportsHostedSearch } from "../../types";
import type { Auth, Capabilities, CatalogModel, Dialect, Profile, Provider, Settings } from "../../types";
import { discardEdits, keyNames, providerName, providers } from "../context";
import type { SettingsContext } from "../context";

const catalogFields = new Set(["provider", "auth", "base_url", "key_header", "workspace_id", "key", "clear_key"]);
const MAX_VISIBLE_MODELS = 50;
/** Errors that the key causes, or the access to where it is stored. */
const keyErrors = new Set([
  "error.http_auth", "error.key_required", "error.api_key", "error.key_characters", "error.vault_locked",
  "error.credential_access",
]);
/** Answers of a server that has no model list, as opposed to one that failed to send it. */
const noCatalogErrors = new Set(["error.http_not_found", "error.http_rejected", "error.response_json"]);

export class ConnectionsTab {
  private editing: string | null = null;
  private models: CatalogModel[] = [];
  private catalogRequest = 0;
  /** Opened from the search button: saving turns search on if the model now has a way to do it. */
  private searchSetup = false;

  constructor(private ctx: SettingsContext) {}

  setEditing(profileId: string | null) {
    this.editing = profileId;
  }

  onDialogClose() {
    this.catalogRequest += 1;
  }

  startSearchSetup() {
    this.searchSetup = true;
    const options = required<HTMLDetailsElement>("details.capabilities", this.ctx.content);
    options.open = true;
    this.ctx.setStatus(t("search.model_setup_here"));
    const hosted = required<HTMLInputElement>('[name="hosted_search"]', options);
    (hosted.disabled ? required<HTMLInputElement>('[name="functions"]', options) : hosted).focus();
  }

  render() {
    this.models = [];
    this.searchSetup = false;
    const active = appState.settings.profiles.find((profile) => profile.id === this.editing);
    const options = appState.settings.profiles.map((profile) => {
      const isSelectedInChat = profile.id === appState.settings.selected_profile;
      const missingKey = profile.auth !== "none" && profile.key_state === "missing";
      const sessionKey = profile.auth !== "none" && profile.key_state === "session";
      const meta = missingKey
        ? `${escape(providerName(profile.provider))} · <span class="warn-text">${escape(t("connection.key_missing_short"))}</span>`
        : sessionKey
          ? `${escape(providerName(profile.provider))} · ${escape(t("connection.key_session_short"))}`
          : escape(providerName(profile.provider));
      return `<button type="button" class="connection-choice" data-settings="edit-profile" data-id="${escape(profile.id)}" aria-pressed="${profile.id === active?.id}">
        <span class="connection-choice-head"><span>${escape(profile.name)}</span>${isSelectedInChat ? `<span class="badge">${escape(t("connection.active_badge"))}</span>` : ""}</span>
        <small>${meta}</small>
      </button>`;
    }).join("");
    const provider = active?.provider ?? "open_ai";
    const auth = active?.auth ?? "bearer";
    const checked = (value?: boolean) => (value ? " checked" : "");
    this.ctx.content.innerHTML = `
    <div class="connection-layout">
      <div class="connection-list" role="group" aria-label="${escape(t("connection.list"))}">
        ${options}
        <button type="button" class="quiet add-connection" data-settings="new-profile" aria-pressed="${!active}">${icon("plus")} ${escape(t("connection.new"))}</button>
      </div>
      <form data-form="profile" class="connection-form">
        <div class="connection-fields stack">
        <h2>${active ? escape(active.name) : escape(t("connection.new"))}</h2>
        <div class="field-pair">
          <label>${escape(t("connection.provider"))} <select name="provider">${providers.map((type) =>
            `<option value="${type}" ${type === provider ? "selected" : ""}>${escape(providerName(type))}</option>`).join("")}</select></label>
          <label>${escape(t("connection.name"))} <input name="name" placeholder="${escape(providerName(provider))}" value="${escape(active?.name)}" maxlength="96"></label>
        </div>
        <label data-compatible>${escape(t("connection.base_url"))} <input name="base_url" type="url" value="${escape(active?.base_url)}" placeholder="https://gateway.example.com/v1"></label>
        <div class="field-pair" data-compatible>
          <label>${escape(t("connection.api_format"))} <select name="dialect"><option value="chat_completions">Chat Completions</option><option value="responses" ${active?.dialect === "responses" ? "selected" : ""}>Responses</option></select></label>
          <label>${escape(t("connection.auth"))} <select name="auth">
            <option value="bearer">${escape(t("connection.bearer"))}</option>
            <option value="header" ${auth === "header" ? "selected" : ""}>${escape(t("connection.custom_header"))}</option>
            <option value="none" ${auth === "none" ? "selected" : ""}>${escape(t("connection.auth_none"))}</option>
          </select></label>
        </div>
        <label data-header>${escape(t("connection.header"))} <input name="key_header" value="${escape(active?.key_header)}" placeholder="api-key"></label>
        <label class="check" data-compatible><input type="checkbox" name="stream"${checked(active?.stream ?? true)}> ${escape(t("connection.stream"))}</label>
        <label data-anthropic>${escape(t("connection.workspace"))} <input name="workspace_id" value="${escape(active?.workspace_id)}" placeholder="${escape(t("connection.workspace_hint"))}"></label>
        <div class="stack compact" data-credential>
          <label>${escape(t("connection.key"))} <input name="key" type="password" autocomplete="new-password" spellcheck="false" aria-describedby="key-error" placeholder="${escape(t(keyNames[active?.key_state ?? "missing"]))}"></label>
          <p id="key-error" class="field-error error" role="alert" hidden></p>
          <label class="check"><input name="session_only" type="checkbox"${checked(active?.key_state === "session")}> ${escape(t("connection.key_session_option"))}</label>
          ${active && active.key_state !== "missing" ? `<label class="check"><input name="clear_key" type="checkbox"> ${escape(t("connection.key_remove"))}</label>` : ""}
        </div>
        <div class="stack compact">
          <div class="model-field">
            <label>${escape(t("connection.model"))} <input name="model" required maxlength="256" value="${escape(active?.model)}" placeholder="${escape(t("connection.model_hint"))}" spellcheck="false" autocomplete="off"></label>
            <button type="button" class="secondary" data-settings="load-models" aria-controls="model-catalog" aria-expanded="false">${escape(t("catalog.load"))}</button>
          </div>
          <p id="model-status" class="muted" role="status" aria-atomic="true"></p>
          <div id="model-catalog" class="stack compact" hidden>
            <label>${escape(t("catalog.filter"))} <input id="model-filter" type="search" placeholder="${escape(t("catalog.filter_hint"))}" autocomplete="off"></label>
            <div id="model-results" class="model-results" role="group" aria-label="${escape(t("catalog.results"))}"></div>
          </div>
        </div>
        <details class="capabilities">
          <summary>${escape(t("connection.options"))}</summary>
          <p class="muted">${escape(t("connection.options_hint"))}</p>
          <label class="check"><input type="checkbox" name="vision"${checked(active?.capabilities.vision)}> ${escape(t("connection.vision"))}</label>
          <label class="check"><input type="checkbox" name="functions"${checked(active?.capabilities.functions)}> ${escape(t("connection.functions"))}</label>
          <label class="check" data-native><input type="checkbox" name="hosted_search"${checked(active?.capabilities.hosted_search)}> ${escape(t("connection.hosted_search"))}</label>
          <label class="check" data-native><input type="checkbox" name="vision_search"${checked(active?.capabilities.vision_search)}> ${escape(t("connection.vision_search"))}</label>
          <label class="check"><input type="checkbox" name="vision_functions"${checked(active?.capabilities.vision_functions)}> ${escape(t("connection.vision_functions"))}</label>
        </details>
        </div>
        <div class="form-actions connection-actions">
          <button type="submit" class="primary">${escape(t("connection.save"))}</button>
          <button type="button" class="quiet" data-settings="test-profile">${escape(t("connection.test"))}</button>
          ${active ? `<button type="button" class="quiet danger" data-settings="remove-profile">${escape(t("connection.remove"))}</button>` : ""}
        </div>
      </form>
    </div>`;
    this.connectionFields();
  }

  private connectionFields() {
    const form = this.ctx.content.querySelector<HTMLFormElement>('[data-form="profile"]');
    if (!form) return;
    const provider = required<HTMLSelectElement>('[name="provider"]', form).value as Provider;
    const auth = required<HTMLSelectElement>('[name="auth"]', form).value;
    const compatible = provider === "compatible";
    const show = (flag: string, visible: boolean) => {
      for (const element of form.querySelectorAll<HTMLElement>(`[data-${flag}]`)) {
        element.hidden = !visible;
        element.querySelectorAll<HTMLInputElement | HTMLSelectElement>("input, select").forEach((input) => input.disabled = !visible);
      }
    };
    show("compatible", compatible);
    show("header", compatible && auth === "header");
    show("anthropic", provider === "anthropic");
    show("native", supportsHostedSearch(provider));
    show("credential", !compatible || auth !== "none");
    required<HTMLInputElement>('[name="name"]', form).placeholder = providerName(provider);
  }

  private connectionDraft(data: FormData) {
    const field = (name: string) => String(data.get(name) ?? "");
    const previous = appState.settings.profiles.find((profile) => profile.id === this.editing);
    const provider = field("provider") as Provider;
    const dialects: Record<Provider, Dialect> = {
      open_ai: "responses",
      anthropic: "messages",
      open_router: "chat_completions",
      compatible: field("dialect") as Dialect,
    };
    const profile: Profile = {
      id: previous?.id ?? "",
      provider,
      name: field("name").trim() || providerName(provider),
      model: field("model"),
      base_url: field("base_url"),
      dialect: dialects[provider],
      auth: provider === "compatible" ? field("auth") as Auth : "bearer",
      key_header: field("key_header"),
      workspace_id: field("workspace_id"),
      stream: provider !== "compatible" || data.has("stream"),
      capabilities: {
        vision: data.has("vision"),
        functions: data.has("functions"),
        hosted_search: data.has("hosted_search"),
        vision_search: data.has("vision_search"),
        vision_functions: data.has("vision_functions"),
      },
      tools: previous?.tools ?? { web_search: true },
      key_state: previous?.key_state ?? "missing",
    };
    if (!previous || this.searchSetup) {
      // Search starts on only where it can work: the chat would show it as broken otherwise.
      const tools = { ...profile.tools, web_search: true };
      const { state } = searchRoute({ ...profile, tools }, false, appState.settings.search_key_states);
      profile.tools = { ...tools, web_search: state === "hosted" || state === "ready" };
    }
    return {
      profile,
      key: field("key").trim() || null,
      sessionOnly: data.has("session_only"),
      clearKey: data.has("clear_key"),
    };
  }

  private resetModels() {
    this.catalogRequest += 1;
    this.models = [];
    const button = this.ctx.content.querySelector<HTMLButtonElement>('[data-settings="load-models"]');
    if (!button) return;
    button.removeAttribute("aria-disabled");
    button.removeAttribute("aria-busy");
    button.setAttribute("aria-expanded", "false");
    required("#model-catalog", this.ctx.content).hidden = true;
    this.setModelStatus();
  }

  private setModelStatus(text = "", isError = false) {
    const status = required("#model-status", this.ctx.content);
    status.textContent = text;
    status.classList.toggle("error", isError);
  }

  /** Shows a problem with the key next to its field. Returns false for any other error. */
  private showKeyError(form: HTMLFormElement, error: unknown): boolean {
    const field = required<HTMLInputElement>('[name="key"]', form);
    const key = errorKey(error);
    if (field.disabled || !keyErrors.has(key)) return false;
    const detail = required("#key-error", form);
    detail.textContent = key === "error.key_required" ? t("connection.key_missing") : errorText(error);
    detail.hidden = false;
    field.setAttribute("aria-invalid", "true");
    field.focus();
    return true;
  }

  private clearKeyError(form: HTMLFormElement) {
    const detail = required("#key-error", form);
    detail.textContent = "";
    detail.hidden = true;
    required('[name="key"]', form).removeAttribute("aria-invalid");
  }

  /** The cause of a list that didn't come. Typing the ID is the way out only without a list to load. */
  private showCatalogError(form: HTMLFormElement, error: unknown) {
    if (this.showKeyError(form, error)) {
      // A restricted key can be refused the list (403) and still answer questions.
      const status = String((error as { args?: { status?: unknown } }).args?.status ?? "");
      this.setModelStatus(status === "403" ? t("catalog.manual") : "");
    } else if (!error || noCatalogErrors.has(errorKey(error))) {
      this.setModelStatus(t("catalog.manual"));
    } else {
      this.setModelStatus(errorText(error), true);
    }
  }

  /** Ticks what the provider states about the model. Where it states nothing, the ticks stay as they are. */
  private applySupport(form: HTMLFormElement, model: CatalogModel) {
    const box = (name: keyof Capabilities) => required<HTMLInputElement>(`[name="${name}"]`, form);
    const { vision, functions, hosted_search: hosted } = model;
    if (vision === undefined && functions === undefined && hosted === undefined) {
      required<HTMLDetailsElement>("details.capabilities", form).open = true;
      this.setModelStatus(t("catalog.support_unknown"));
      return;
    }
    if (vision !== undefined) box("vision").checked = vision;
    if (functions !== undefined) box("functions").checked = functions;
    if (hosted !== undefined) box("hosted_search").checked = hosted;
    box("vision_functions").checked = box("vision").checked && box("functions").checked;
    box("vision_search").checked = box("vision").checked && box("hosted_search").checked;
    const on = [
      box("vision").checked ? t("connection.vision") : "",
      box("functions").checked ? t("connection.functions") : "",
      box("hosted_search").checked && !box("hosted_search").disabled ? t("connection.hosted_search") : "",
    ].filter(Boolean);
    this.setModelStatus(on.length ? t("catalog.support_on", { list: on.join(" · ") }) : t("catalog.support_text"));
  }

  private async loadModels(button: HTMLButtonElement) {
    const form = button.form;
    if (!form || button.getAttribute("aria-disabled") === "true") return;
    this.ctx.setStatus();
    this.resetModels();
    const request = this.catalogRequest;
    const { profile, key, clearKey } = this.connectionDraft(new FormData(form));
    this.clearKeyError(form);
    this.setModelStatus(t("catalog.loading"));
    button.setAttribute("aria-disabled", "true");
    button.setAttribute("aria-busy", "true");

    let models: CatalogModel[] = [];
    let failure: unknown;
    try {
      models = await ipc.listModels(profile, key, clearKey);
    } catch (error) {
      failure = error;
    }
    if (request !== this.catalogRequest || !form.isConnected || !this.ctx.dialog.open) return;
    button.removeAttribute("aria-disabled");
    button.removeAttribute("aria-busy");
    if (!models.length) {
      this.showCatalogError(form, failure);
      return;
    }
    this.models = models;
    const filter = required<HTMLInputElement>("#model-filter", form);
    filter.value = "";
    this.renderModelMatches("");
    const catalog = required("#model-catalog", form);
    catalog.hidden = false;
    button.setAttribute("aria-expanded", "true");
    if (document.activeElement === button) {
      filter.focus({ preventScroll: true });
      catalog.scrollIntoView({ block: "nearest" });
    }
  }

  private renderModelMatches(query: string) {
    const trimmed = query.trim();
    const words = trimmed ? trimmed.toLowerCase().split(/\s+/) : [];
    const filtered = words.length
      ? this.models.filter((model) => {
          const nameAndId = `${model.name} ${model.id}`.toLowerCase();
          return words.every((word) => nameAndId.includes(word));
        })
      : this.models;
    const visible = filtered.slice(0, MAX_VISIBLE_MODELS);
    const currentModel = this.ctx.content.querySelector<HTMLInputElement>('[name="model"]')?.value.trim() ?? "";
    if (filtered.length > MAX_VISIBLE_MODELS) {
      this.setModelStatus(t("catalog.showing_subset", { shown: visible.length, total: filtered.length }));
    } else if (trimmed) {
      this.setModelStatus(t(filtered.length === 1 ? "catalog.matches_one" : "catalog.matches_many", { count: filtered.length }));
    } else {
      this.setModelStatus(t(this.models.length === 1 ? "catalog.count_one" : "catalog.count_many", { count: this.models.length }));
    }
    const subsetNote = filtered.length > MAX_VISIBLE_MODELS
      ? `<p class="muted catalog-note">${escape(t("catalog.showing_subset", { shown: visible.length, total: filtered.length }))}</p>`
      : "";
    required("#model-results", this.ctx.content).innerHTML = (visible.map(({ id, name }) =>
      `<button type="button" class="connection-choice" data-settings="choose-model" data-id="${escape(id)}" aria-pressed="${id === currentModel}">
        <span>${escape(name)}</span>${id === name ? "" : `<small>${escape(id)}</small>`}
      </button>`).join("") + subsetNote) || `<p class="muted">${escape(t("catalog.empty"))}</p>`;
  }

  onChange(target: EventTarget | null) {
    if (target instanceof HTMLSelectElement && (target.name === "provider" || target.name === "auth")) {
      this.connectionFields();
    }
  }

  onInput(input: HTMLInputElement | HTMLTextAreaElement) {
    if (input.form?.dataset.form === "profile" && catalogFields.has(input.name)) {
      this.resetModels();
      this.clearKeyError(input.form);
    }
    if (input.id === "model-filter") this.renderModelMatches(input.value);
  }

  onKeydown(event: KeyboardEvent, target: HTMLElement): boolean {
    const catalog = this.ctx.content.querySelector("#model-catalog:not([hidden])");
    if (event.key === "Escape" && catalog && (catalog.contains(target) || target.matches('[data-settings="load-models"]'))) {
      event.preventDefault();
      this.resetModels();
      required('[data-settings="load-models"]', this.ctx.content).focus();
      return true;
    }
    if (!catalog?.contains(target)) return false;
    const filter = required("#model-filter", catalog);
    const options = [...catalog.querySelectorAll<HTMLButtonElement>("#model-results button")];
    if (event.key === "Enter" && target === filter) {
      event.preventDefault();
      if (options.length === 1) options[0].click();
      else options[0]?.focus();
      return true;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const index = options.findIndex((item) => item === target);
      const offset = event.key === "ArrowDown" ? 1 : -1;
      (options[index < 0 && offset < 0 ? options.length - 1 : index + offset] ?? filter).focus();
      return true;
    }
    return false;
  }

  async onButton(action: string, id: string, button: HTMLButtonElement): Promise<boolean> {
    if (action === "edit-profile" || action === "new-profile") {
      if ((id || null) === this.editing) {
        required('[name="provider"]', this.ctx.content).focus();
        return true;
      }
      if (this.ctx.hasCurrentEdits() && !await discardEdits()) return true;
      this.editing = id || null;
      this.ctx.setStatus();
      this.ctx.render();
      required('[name="provider"]', this.ctx.content).focus();
      return true;
    }
    if (action === "load-models") {
      await this.loadModels(button);
      return true;
    }
    if (action === "choose-model") {
      const model = required<HTMLInputElement>('[name="model"]', this.ctx.content);
      const chosen = this.models.find((item) => item.id === id);
      model.value = id;
      this.resetModels();
      if (chosen && model.form) this.applySupport(model.form, chosen);
      model.focus();
      return true;
    }
    if (action === "test-profile") {
      const form = button.form;
      if (!form || !form.reportValidity()) return true;
      const { profile, key, clearKey } = this.connectionDraft(new FormData(form));
      const originalText = button.textContent ?? t("connection.test");
      await this.ctx.runScoped("profile-test", button, async (isCurrent) => {
        button.textContent = t("connection.testing");
        this.ctx.setStatus(t("connection.testing"));
        this.clearKeyError(form);
        try {
          await ipc.testConnectionDraft(profile, key, clearKey);
        } catch (error) {
          if (!isCurrent() || !this.showKeyError(form, error)) throw error;
          this.ctx.setStatus();
          return;
        }
        if (isCurrent()) this.ctx.setStatus(t("connection.test_done"));
      }, true);
      if (button.isConnected) button.textContent = originalText;
      return true;
    }
    if (action === "remove-profile" && this.editing) {
      await this.ctx.runScoped("profile-remove", button, async (isCurrent) => {
        if (!this.editing || !await confirmAction(
          t("connection.remove_title"), t("connection.remove_detail"), t("connection.remove"), true,
        )) return;
        const value = await ipc.removeProfile(this.editing);
        this.editing = value.selected_profile || null;
        this.ctx.replaceSettings(value);
        if (!isCurrent()) return;
        this.ctx.render();
        required('[name="provider"]', this.ctx.content).focus();
        this.ctx.setStatus(t("connection.remove_done"));
      });
      return true;
    }
    return false;
  }

  async onSubmit(form: HTMLFormElement, data: FormData, isCurrent: () => boolean) {
    const draft = this.connectionDraft(data);
    const prevProfiles = appState.settings.profiles;
    this.clearKeyError(form);
    let settings: Settings;
    try {
      settings = await ipc.saveProfile(draft);
    } catch (error) {
      if (!isCurrent() || !this.showKeyError(form, error)) throw error;
      return;
    }
    this.editing = draft.profile.id
      || settings.profiles.find((item) => !prevProfiles.some((known) => known.id === item.id))?.id
      || null;
    this.ctx.replaceSettings(settings);
    if (!isCurrent()) return;
    this.ctx.render();
    required('[data-form="profile"] [type="submit"]', this.ctx.content).focus();
    this.ctx.setStatus(t("connection.save_done"));
  }
}
