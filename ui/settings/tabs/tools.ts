import { ipc } from "../../ipc/commands";
import { confirmAction, escape, required } from "../../lib/dom";
import { t } from "../../lib/i18n";
import { appState } from "../../state/store";
import { searchProviders, searchRoute } from "../../types";
import type { SearchProvider } from "../../types";
import { hasEdits, keyNames, searchOptions } from "../context";
import type { SettingsContext } from "../context";

export class ToolsTab {
  /** Connection whose search waits for a key: saving one turns its search on. */
  private searchSetup: string | null = null;

  constructor(private ctx: SettingsContext) {}

  render(id: string) {
    this.searchSetup = null;
    const active = appState.settings.profiles.find((profile) => profile.id === id) ?? appState.settings.profiles[0];
    const credentialProvider = active?.tools.search_provider ?? "brave";
    this.ctx.content.innerHTML = `
      <div class="stack">
        <h2>${escape(t("tools.title"))}</h2>
        <div id="tools-profile-section" class="stack"></div>
        <section class="stack search-credentials">
          <h2>${escape(t("tools.search_credentials"))}</h2>
          <label>${escape(t("tools.credential_provider"))}
            <select id="search-key-provider">${searchOptions(credentialProvider)}</select>
          </label>
          <div id="search-key-fields"></div>
        </section>
      </div>`;
    this.renderToolsProfile(active?.id ?? "");
    this.renderSearchKey(credentialProvider);
  }

  startSearchSetup(id: string) {
    const provider = appState.settings.profiles.find((profile) => profile.id === id)?.tools.search_provider ?? "brave";
    this.searchSetup = id;
    this.renderToolsProfile(id);
    required<HTMLSelectElement>("#search-key-provider", this.ctx.content).value = provider;
    this.renderSearchKey(provider);
    this.ctx.setStatus(t("tools.key_needed", { provider: searchProviders[provider] }));
    required('[data-form="search-key"] [name="key"]', this.ctx.content).focus();
  }

  private renderToolsProfile(id: string) {
    const container = this.ctx.content.querySelector("#tools-profile-section");
    if (!container) return;
    const active = appState.settings.profiles.find((profile) => profile.id === id) ?? appState.settings.profiles[0];
    const selected = active?.tools.search_provider ?? null;
    container.innerHTML = active ? `
      <label>${escape(t("tools.connection"))} <select id="tools-profile">${appState.settings.profiles.map((profile) =>
        `<option value="${escape(profile.id)}" ${profile.id === active.id ? "selected" : ""}>${escape(profile.name)} · ${escape(profile.model)}</option>`).join("")}</select></label>
      <form data-form="tools" class="stack">
        <p class="muted">${escape(t("settings.save_section"))}</p>
        <div class="tool-row"><div><strong>${escape(t("tools.web_search"))}</strong>
          <p class="muted">${escape(t("tools.agent_search"))}</p></div>
          <label class="check"><input type="checkbox" role="switch" name="web_search" ${active.tools.web_search ? "checked" : ""}> ${escape(t("tools.allow_search"))}</label></div>
        <label>${escape(t("tools.search_provider"))}
          <select name="search_provider" aria-describedby="search-route-detail">
            <option value="">${escape(t("tools.route_automatic"))}</option>
            ${searchOptions(selected)}
          </select>
        </label>
        <p id="search-route-detail" class="muted" role="status"></p>
        <div class="form-actions"><button type="submit" class="primary">${escape(t("tools.save"))}</button></div>
      </form>` : `<p class="muted">${escape(t("tools.no_connection"))}</p>`;
    this.updateSearchRouteDetails();
  }

  private updateSearchRouteDetails() {
    const choice = this.ctx.content.querySelector<HTMLSelectElement>('[name="search_provider"]');
    if (!choice) return null;
    const profileId = required<HTMLSelectElement>("#tools-profile", this.ctx.content).value;
    const profile = appState.settings.profiles.find((candidate) => candidate.id === profileId);
    if (!profile) return null;
    const tools = {
      ...profile.tools,
      search_provider: (choice.value || null) as SearchProvider | null,
      web_search: required<HTMLInputElement>('[name="web_search"]', this.ctx.content).checked,
    };
    const route = searchRoute({ ...profile, tools }, false, appState.settings.search_key_states);
    const messages = {
      off: "tools.route_off",
      functions: "tools.route_require_functions",
      key: "tools.route_missing",
      hosted: "tools.route_hosted",
      ready: "tools.route_configured",
    } as const;
    required("#search-route-detail", this.ctx.content).textContent = t(messages[route.state], { provider: route.name });
    return route;
  }

  private renderSearchKey(provider: SearchProvider) {
    const fields = this.ctx.content.querySelector("#search-key-fields");
    if (!fields) return;
    const state = appState.settings.search_key_states[provider];
    fields.innerHTML = `
      <form data-form="search-key" data-provider="${provider}" class="stack">
        <label>${escape(t("tools.search_key", { provider: searchProviders[provider] }))}
          <input type="password" name="key" aria-required="true" autocomplete="new-password" spellcheck="false" aria-describedby="search-key-state" placeholder="${escape(t(state === "missing" ? "connection.key_missing" : "connection.key_replace"))}">
        </label>
        <p class="muted" id="search-key-state">${escape(t("settings.key_state", { state: t(state === "missing" ? "connection.key_missing_short" : keyNames[state]) }))}</p>
        <label class="check"><input type="checkbox" name="session_only" ${state === "session" ? "checked" : ""}> ${escape(t("tools.session_only"))}</label>
        <div class="form-actions">
          <button type="submit" class="primary">${escape(t("tools.save_key"))}</button>
          ${state !== "missing" ? `<button class="quiet danger" type="button" data-settings="clear-search-key" data-id="${provider}">${escape(t("tools.remove_key"))}</button>` : ""}
        </div>
      </form>`;
  }

  async onChange(input: EventTarget | null): Promise<boolean> {
    if (input instanceof HTMLInputElement && input.name === "web_search") {
      this.updateSearchRouteDetails();
      return true;
    }
    if (!(input instanceof HTMLSelectElement)) return false;
    if (input.id === "tools-profile") {
      const next = input.value;
      const toolsForm = this.ctx.content.querySelector<HTMLFormElement>('[data-form="tools"]');
      if (toolsForm && hasEdits(toolsForm)) {
        input.value = [...input.options].find((option) => option.defaultSelected)?.value ?? "";
        if (!await this.ctx.confirmLeave(toolsForm)) return true;
      }
      this.renderToolsProfile(next);
      required("#tools-profile", this.ctx.content).focus();
      return true;
    }
    if (input.id === "search-key-provider") {
      const next = input.value as SearchProvider;
      const form = required<HTMLFormElement>('[data-form="search-key"]', this.ctx.content);
      if (hasEdits(form)) {
        input.value = form.dataset.provider!;
        if (!await this.ctx.confirmLeave(form)) return true;
        input.value = next;
      }
      this.renderSearchKey(next);
      return true;
    }
    if (input.name === "search_provider") {
      const route = this.updateSearchRouteDetails();
      const searchKeyForm = this.ctx.content.querySelector<HTMLFormElement>('[data-form="search-key"]');
      if (searchKeyForm && !hasEdits(searchKeyForm)) {
        const explicit = input.value as SearchProvider | "";
        const target = explicit || (route && (route.state === "key" || route.state === "ready") ? "brave" : null);
        if (target) {
          required<HTMLSelectElement>("#search-key-provider", this.ctx.content).value = target;
          this.renderSearchKey(target);
        }
      }
      return true;
    }
    return false;
  }

  async onButton(action: string, id: string, button: HTMLButtonElement): Promise<boolean> {
    if (action !== "clear-search-key") return false;
    await this.ctx.runScoped("search-key", button, async (isCurrent) => {
      const provider = id as SearchProvider;
      const name = searchProviders[provider];
      if (!await confirmAction(
        t("tools.remove_key_title", { provider: name }), t("tools.remove_key_detail"), t("tools.remove_key"), true,
      )) return;
      this.ctx.replaceSettings(await ipc.saveSearchKey(provider, null, false));
      if (!isCurrent()) return;
      this.renderSearchKey(provider);
      required('[data-form="search-key"] [name="key"]', this.ctx.content).focus();
      this.updateSearchRouteDetails();
      this.ctx.setStatus(t("tools.remove_key_done", { provider: name }));
    });
    return true;
  }

  async onSubmitTools(form: HTMLFormElement, data: FormData, isCurrent: () => boolean) {
    const id = required<HTMLSelectElement>("#tools-profile", this.ctx.content).value;
    const profile = appState.settings.profiles.find((item) => item.id === id);
    if (!profile) return;
    const provider = String(data.get("search_provider") ?? "") as SearchProvider | "";
    this.ctx.replaceSettings(await ipc.saveProfile({
      profile: {
        ...profile,
        tools: {
          web_search: data.has("web_search"),
          search_provider: provider || null,
        },
      },
      key: null,
      sessionOnly: false,
      clearKey: false,
    }));
    if (!isCurrent() || !form.isConnected) return;
    for (const input of form.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')) {
      input.defaultChecked = data.has(input.name);
    }
    for (const option of required<HTMLSelectElement>('[name="search_provider"]', form).options) {
      option.defaultSelected = option.value === provider;
    }
    this.updateSearchRouteDetails();
    this.ctx.setStatus(t("tools.saved"));
  }

  async onSubmitSearchKey(form: HTMLFormElement, data: FormData, isCurrent: () => boolean) {
    const provider = form.dataset.provider as SearchProvider;
    const name = searchProviders[provider];
    const key = String(data.get("key") ?? "").trim();
    if (!key) throw new Error(t("tools.key_needed", { provider: name }));
    this.ctx.replaceSettings(await ipc.saveSearchKey(provider, key, data.has("session_only")));
    const waiting = appState.settings.profiles.find((profile) => profile.id === this.searchSetup);
    if (waiting && !waiting.tools.web_search && provider === (waiting.tools.search_provider ?? "brave")) {
      this.ctx.replaceSettings(await ipc.saveProfile({
        profile: { ...waiting, tools: { ...waiting.tools, web_search: true } },
        key: null,
        sessionOnly: false,
        clearKey: false,
      }));
      const allowed = this.ctx.content.querySelector<HTMLInputElement>('[data-form="tools"] [name="web_search"]');
      if (allowed) allowed.checked = allowed.defaultChecked = true;
    }
    if (!isCurrent()) return;
    const restoreFocus = form.contains(document.activeElement);
    this.renderSearchKey(provider);
    if (restoreFocus) required('[data-form="search-key"] [type="submit"]', this.ctx.content).focus();
    this.updateSearchRouteDetails();
    this.ctx.setStatus(t("tools.key_saved", { provider: name }));
  }
}
