import { isTauri } from "@tauri-apps/api/core";
import { ipc } from "../ipc/commands";
import { detectActiveCommand, detectBareRequiredCommand, topQuickCommands } from "../lib/command_matcher";
import {
  dictationModeIcon, dictationModeLabel, displayShortcut, escape, formatBytes, icon, isMac,
  keycaps, primaryShortcut, required, safeIcon,
} from "../lib/dom";
import { formatCount, localizeMarkup, messageText, setLanguage, t } from "../lib/i18n";
import { announce, resetAnnouncement, setStatus, task } from "../shell/status";
import { applyAppearance } from "../shell/theme";
import { renderUpdateChrome } from "../shell/updates";
import { appState, clipboardOffer, currentProfile, dictationHintText, isInlinePttActive } from "../state/store";
import { needsKey, searchRoute } from "../types";
import type { Profile, PromptCommand, Session, Settings, Skill } from "../types";
import type { AppContext } from "./context";
import { commandLabel } from "./guide";

/**
 * Send takes Stop's place when an answer ends. It stays off this long, so a click meant for Stop that
 * lands late sends nothing. Enter is not affected.
 */
const LATE_STOP_CLICK_MS = 800;
/** With this many characters left or fewer, the field says how many. */
const QUESTION_ROOM_SHOWN = 1_000;

export function createComposer(ctx: AppContext) {
  let draftTimer = 0;
  let lateStopTimer = 0;
  let attachmentMarkup = "";
  let suggestionMarkup = "";
  let lastActiveCommandKey = "";

  function renderPinButtons() {
    const pinned = Boolean(appState.settings.always_on_top);
    const label = t(pinned ? "app.unpin" : "app.pin");
    for (const selector of ["#pin-panel-button", "#launcher-pin-button"]) {
      const button = required<HTMLButtonElement>(selector);
      button.setAttribute("aria-pressed", String(pinned));
      button.setAttribute("aria-label", t("app.pin"));
      button.title = label;
    }
  }

  async function toggleAlwaysOnTop() {
    const updated = await ipc.setAlwaysOnTop(!appState.settings.always_on_top);
    setSettings(updated);
  }

  function updateDynamicHints() {
    required("#new-chat-button").title = t("app.new_chat_hint", { shortcut: primaryShortcut("N") });
    required("#expand-panel-button").title = t("app.open_full_app_hint", { shortcut: primaryShortcut("J") });
    required("#stop").title = t("app.stop_hint", { shortcut: primaryShortcut(".") });
    renderPinButtons();
    const dictateBtn = required("#dictate-button");
    const hint = dictationHintText();
    dictateBtn.title = hint;
    dictateBtn.setAttribute("aria-label", hint);
    dictateBtn.dataset.dictationMode = appState.settings.audio.dictation_mode;
    renderUpdateChrome();
  }

  function renderShortcut() {
    const callKey = appState.shortcut.call.effective;
    required("#voice-call-button").title = t("voice.call_hint", {
      shortcut: callKey ? displayShortcut(callKey) : primaryShortcut(`${t("key.shift")}+L`),
    });
    // The footer shows the message shortcut only when registration failed.
    const display = required("#shortcut");
    display.textContent = appState.shortcut.effective ? displayShortcut(appState.shortcut.effective) : t("app.open_launcher");
    display.classList.toggle("shortcut-bound", Boolean(appState.shortcut.effective));
    display.title = messageText(appState.shortcut.detail);
    display.hidden = Boolean(appState.shortcut.effective);
  }

  function searchProfile(command?: PromptCommand) {
    return appState.settings.profiles.find((p) => p.id === command?.profile_id) ?? currentProfile();
  }

  function renderSearchToggle(hasImage: boolean, command?: PromptCommand) {
    const profile = searchProfile(command);
    const toggle = required<HTMLButtonElement>("#search-toggle");
    toggle.hidden = !profile;
    if (!profile) return;
    const route = searchRouteWhenOn(profile, hasImage);
    const blocked = command?.web_search === "off";
    const on = !blocked && profile.tools.web_search;
    const usable = route.state === "hosted" || route.state === "ready";
    const setup = !blocked && !usable;
    if (setup || blocked) toggle.removeAttribute("aria-pressed");
    else toggle.setAttribute("aria-pressed", String(on));
    toggle.toggleAttribute("data-setup", setup);
    toggle.disabled = blocked || Boolean(appState.session.active_id) || appState.pending;
    const long = t(blocked ? "search.short_off" : setup ? "search.setup" : on ? "search.on" : "search.off");
    const short = t(blocked ? "search.short_off" : setup ? "search.short_setup" : on ? "search.short_on" : "search.short_off");
    required(".search-label", toggle).textContent = long;
    required(".search-short", toggle).textContent = short;
    const hint = blocked ? t("search.command_off") : route.state === "key"
      ? t("tools.key_needed", { provider: route.name })
      : route.state === "functions"
        ? t("search.model_setup")
        : on ? t("search.toggle_on", { provider: route.name }) : t("search.toggle_off");
    toggle.title = profile.id === currentProfile()?.id ? hint
      : `${t("search.for_command", { name: profile.name })} ${hint}`;
    required("#search-detail").textContent = toggle.title;
  }

  /** How the next question would search if search were on, whether or not it is. */
  function searchRouteWhenOn(profile: Profile, hasImage: boolean) {
    const on = { ...profile, tools: { ...profile.tools, web_search: true } };
    // An image that the connection doesn't take is a problem of its own, with its own message.
    return searchRoute(on, hasImage && profile.capabilities.vision, appState.settings.search_key_states);
  }

  /**
   * Toggles the current connection's web search for the next question (the Tools setting). Without a
   * way to search, on or off changes nothing: it opens the settings that hold what is missing.
   */
  async function toggleSearch() {
    const command = detectActiveCommand(ctx.dom.question.value, appState.commands)?.command;
    const profile = searchProfile(command);
    if (!profile || command?.web_search === "off" || appState.session.active_id) return;
    const hasImage = appState.session.attachments.some((file) => file.kind === "image");
    const route = searchRouteWhenOn(profile, hasImage);
    if (route.state === "key" || route.state === "functions") {
      ctx.showSettings(route.state === "key" ? "tools" : "connections", profile.id, "search");
      return;
    }
    const updated = await ipc.saveProfile({
      profile: { ...profile, tools: { ...profile.tools, web_search: !profile.tools.web_search } },
      key: null,
      sessionOnly: false,
      clearKey: false,
    });
    setSettings(updated);
  }

  function renderSuggestions() {
    const quickWrap = required("#suggest-commands");
    const quick = topQuickCommands(appState.commands, 2);
    const markup = quick.map((cmd) =>
      `<button type="button" class="suggestion suggestion-cmd" data-action="use-command" data-id="${escape(cmd.id)}" title="#${escape(cmd.slug)} · ${escape(cmd.description)}">${icon(safeIcon(cmd.icon))}<span>${escape(commandLabel(cmd))}</span></button>`).join("");
    if (markup !== suggestionMarkup) {
      quickWrap.innerHTML = markup;
      suggestionMarkup = markup;
    }
  }

  function updateNewChatButton() {
    const hasContent = Boolean(
      appState.session.turns.length
      || ctx.dom.question.value.trim()
      || appState.session.attachments.length
      || appState.chosenSkill,
    );
    const busy = appState.pending || appState.importingPaste || Boolean(appState.dictationSession);
    required<HTMLButtonElement>("#new-chat-button").disabled = busy || !hasContent;
    const previous = required<HTMLButtonElement>("#previous-chat");
    previous.hidden = !appState.session.previous_chat;
    previous.disabled = busy || Boolean(appState.session.active_id);
  }

  /** The last slot holds Send or Stop and nothing else; starting a call has its own button. */
  function updateSend() {
    const { session, voice } = appState;
    const active = Boolean(session.active_id);
    const hasDraftOrFiles = Boolean(ctx.dom.question.value.trim() || session.attachments.length);
    const busy = appState.pending || appState.importingPaste || isInlinePttActive();
    const sendButton = required<HTMLButtonElement>("#send");
    const callButton = required<HTMLButtonElement>("#voice-call-button");
    sendButton.hidden = active || !currentProfile();
    sendButton.disabled = busy || !hasDraftOrFiles || lateStopTimer !== 0;
    callButton.hidden = active || !currentProfile();
    callButton.disabled = busy || voice.mode !== "idle";
    renderQuestionRoom();
  }

  /** A screen reader hears the room left when it first shows and when it runs out, not on every key. */
  function renderQuestionRoom() {
    const { value, maxLength } = ctx.dom.question;
    const room = required("#question-room");
    const left = Math.max(0, maxLength - value.length);
    const text = left <= QUESTION_ROOM_SHOWN
      ? t(left === 1 ? "app.question_room_one" : "app.question_room_many", { count: formatCount(left) })
      : "";
    if (text === room.textContent) return;
    if (text && (room.hidden || !left)) announce(text);
    room.textContent = text;
    room.hidden = !text;
  }

  function holdSendAfterStop() {
    window.clearTimeout(lateStopTimer);
    lateStopTimer = window.setTimeout(() => {
      lateStopTimer = 0;
      updateSend();
    }, LATE_STOP_CLICK_MS);
  }

  function renderComposer() {
    const { session, settings, voice, pending, importingPaste, chosenSkill, referenceNames, dictationSession } = appState;
    const active = Boolean(session.active_id);
    const profile = currentProfile();
    const hasFishKey = settings.fish_audio_key_state !== "missing";
    const sendButton = required<HTMLButtonElement>("#send");
    const dictateButton = required<HTMLButtonElement>("#dictate-button");
    const sendLabel = required("#send-label");

    dictateButton.hidden = active;
    dictateButton.disabled = pending || importingPaste || voice.mode === "call" || voice.phase === "transcribing";
    dictateButton.dataset.dictationMode = settings.audio.dictation_mode;
    required("#stop").hidden = !active;
    sendLabel.textContent = t("app.send_short");
    sendButton.setAttribute("aria-label", t("app.send"));
    required<HTMLSelectElement>("#setup-language").value = settings.language;
    required<HTMLButtonElement>("#attach-button").disabled = pending || importingPaste;
    required<HTMLButtonElement>("#skill-button").disabled = pending;
    updatePlaceholder();
    updateSend();
    updateNewChatButton();

    const modeWrap = required("#dictation-mode-wrap");
    modeWrap.hidden = !hasFishKey;
    if (hasFishKey) {
      const mode = settings.audio.dictation_mode;
      const modeBtn = required<HTMLButtonElement>("#dictation-mode-button");
      modeBtn.disabled = voice.mode !== "idle" || Boolean(dictationSession);
      required("#dictation-mode-icon").innerHTML = icon(dictationModeIcon(mode));
      required("#dictation-mode-label").textContent = dictationModeLabel(mode);
      modeBtn.setAttribute("aria-label", `${dictationModeLabel(mode)} · ${t("voice.dictation_mode_switch")}`);
      modeBtn.title = dictationHintText();
    }

    const files = required("#attachments");
    const dockFiles = required("#voice-dock-attachments");
    const hasImage = session.attachments.some((file) => file.kind === "image");
    const chips = session.attachments.map((file) => file.preview ? `
      <div class="attachment${file.scaled_to ? " reduced" : ""}">
        <button class="attachment-preview" type="button" data-action="preview-attachment" data-id="${escape(file.id)}" aria-label="${escape(t("app.preview_attachment", { name: file.name }))}${file.scaled_to ? ` · ${escape(t("app.reduced_chip", { size: file.scaled_to.join(" × ") }))}` : ""}">
          <img src="${escape(file.preview)}" alt=""><span>${escape(file.name)}</span>
          ${file.scaled_to ? `<small>${escape(t("app.reduced_chip", { size: file.scaled_to.join(" × ") }))}</small>` : ""}
        </button>
        <button class="mini" type="button" data-action="remove-attachment" data-id="${escape(file.id)}" aria-label="${escape(t("app.attachment_remove", { name: file.name }))}">${icon("x")}</button>
      </div>` : `
      <div class="attachment">
        ${icon("file-text")}
        <span title="${escape(`${file.name} · ${formatBytes(file.bytes)}`)}">${escape(file.name)}</span>
        <button class="mini" type="button" data-action="remove-attachment" data-id="${escape(file.id)}" aria-label="${escape(t("app.attachment_remove", { name: file.name }))}">${icon("x")}</button>
      </div>`).join("");
    const offer = clipboardOffer() && !active && voice.mode !== "call";
    const activeCmd = !active && voice.mode !== "call"
      ? detectActiveCommand(ctx.dom.question.value, appState.commands)
      : null;
    lastActiveCommandKey = activeCmd ? `${activeCmd.command.id}:${activeCmd.command.slug}` : "";
    const cmdChip = activeCmd ? (() => {
      const cmd = activeCmd.command;
      const overrideProfile = cmd.profile_id
        ? settings.profiles.find((p) => p.id === cmd.profile_id && p.id !== profile?.id)
        : undefined;
      const badges = [
        cmd.context_mode === "isolated" ? t("cmd.chip_one_shot") : null,
        cmd.web_search === "off" ? t("cmd.chip_no_search") : null,
        overrideProfile?.name ?? null,
      ].filter(Boolean).join(" · ");
      const title = badges ? `${cmd.description} · ${badges}` : cmd.description;
      return `<div class="attachment command-chip" title="${escape(title)}">${icon(safeIcon(cmd.icon))}
        <span class="cmd-mono">#${escape(cmd.slug)}</span><span class="command-chip-meta">${escape(badges || cmd.description)}</span>
        <button class="mini" type="button" data-action="clear-command" aria-label="${escape(t("app.command_remove"))}">${icon("x")}</button></div>`;
    })() : "";
    const count = session.attachments.length;
    const group = count > 1 || (count === 1 && Boolean(cmdChip || chosenSkill));
    const groupedFiles = group ? `<details class="attachment-group">
      <summary>${escape(t(count === 1 ? "app.attachment_one" : "app.attachment_count", { count }))}</summary>
      <div>${chips}</div></details>` : chips;
    const markup = cmdChip + groupedFiles + (chosenSkill ? `<div class="attachment skill-chip">${icon("book-open")}
      <span>${escape(chosenSkill.name)}${referenceNames.length ? ` · ${t(referenceNames.length === 1 ? "app.ref_count_one" : "app.ref_count_many", { count: referenceNames.length })}` : ""}</span>
      <button class="mini" type="button" data-action="clear-skill" aria-label="${escape(t("chat.skill_remove", { name: chosenSkill.name }))}">${icon("x")}</button></div>` : "")
      + (offer ? `<button type="button" class="attachment clipboard-offer" data-action="paste-image">${icon("clipboard-paste")}<span>${escape(t("app.clipboard_offer"))}</span>${keycaps([isMac() ? "Cmd" : "Ctrl", "V"])}</button>` : "");
    if (markup !== attachmentMarkup) {
      for (const strip of [files, dockFiles]) {
        const expanded = strip.querySelector(".attachment-group[open]");
        strip.innerHTML = markup;
        if (expanded) strip.querySelector(".attachment-group")?.setAttribute("open", "");
        else if (cmdChip) strip.scrollTop = 0;
      }
      attachmentMarkup = markup;
    }
    const hasAttachments = Boolean(session.attachments.length || chosenSkill || activeCmd);
    files.hidden = !hasAttachments && !offer;
    dockFiles.hidden = !hasAttachments && !offer;

    renderSearchToggle(hasImage, activeCmd?.command);
    renderSuggestions();
    const picker = required("#profile-picker");
    picker.hidden = !settings.profiles.length;
    picker.classList.toggle("missing-key", Boolean(profile && needsKey(profile)));

    const modelSelect = required<HTMLSelectElement>("#profile");
    const items = settings.profiles;
    const label = (item: Profile) => {
      const duplicate = items.some((other) => other.id !== item.id && other.name === item.name);
      const text = duplicate ? `${item.model} · ${item.name}` : `${item.name} · ${item.model}`;
      return needsKey(item) ? `${text} · ${t("connection.key_missing_short")}` : text;
    };
    if (modelSelect.options.length !== items.length || [...modelSelect.options].some((option, index) =>
      option.value !== items[index].id || option.text !== label(items[index]))) {
      modelSelect.replaceChildren(...items.map((item) => new Option(label(item), item.id)));
    }
    modelSelect.value = profile?.id ?? "";
    modelSelect.disabled = active || pending || importingPaste;
    modelSelect.title = profile ? label(profile) : "";
    modelSelect.setAttribute("aria-label", [t("app.model_connection"), modelSelect.title].filter(Boolean).join(" · "));
    required("#context-notice").hidden = !session.context_trimmed;
    renderPinButtons();
    renderShortcut();
    ctx.renderVoiceChrome();
  }

  function updatePlaceholder() {
    const short = window.innerWidth <= 440 || window.innerHeight <= 320;
    const text = t(!currentProfile() ? "app.setup_draft" : appState.session.turns.length ? "app.follow_up_hint"
      : appState.launcher ? "app.launcher_placeholder" : short ? "app.ask_short" : "app.ask");
    if (ctx.dom.question.placeholder !== text) ctx.dom.question.placeholder = text;
  }

  function sizeQuestion() {
    updatePlaceholder();
    ctx.dom.question.style.height = "auto";
    ctx.dom.question.style.height = `${ctx.dom.question.scrollHeight}px`;
  }

  function clearDraftTimer() {
    window.clearTimeout(draftTimer);
  }

  function saveDraftSoon() {
    window.clearTimeout(draftTimer);
    draftTimer = window.setTimeout(() => {
      void ipc.draft(ctx.dom.question.value).catch(() => {});
    }, 120);
  }

  function setSkills(values: Skill[]) {
    appState.skills = values;
    if (appState.chosenSkill) {
      const updated = appState.skills.find((entry) => entry.name === appState.chosenSkill?.name && entry.enabled);
      if (!updated) {
        appState.chosenSkill = undefined;
        appState.referenceNames = [];
      } else {
        appState.chosenSkill = updated;
        appState.referenceNames = appState.referenceNames.filter((name) => updated.references.includes(name));
      }
    }
    renderComposer();
    if (appState.popup === "skills") ctx.renderSkillOptions();
  }

  function setCommands(values: PromptCommand[]) {
    appState.commands = values;
    renderComposer();
  }

  function setSettings(value: Settings) {
    const changedLanguage = appState.settings.language !== value.language;
    const resized = appState.settings.text_size !== value.text_size;
    appState.settings = value;
    document.documentElement.dataset.textSize = value.text_size;
    applyAppearance(value.appearance);
    if (changedLanguage) {
      setLanguage(appState.settings.language);
      localizeMarkup(ctx.dom.root);
      setStatus();
      resetAnnouncement();
      if (isTauri()) {
        void ipc.listCommands().then(setCommands).catch(() => {});
      }
    }
    updateDynamicHints();
    if (resized) {
      sizeQuestion();
      ctx.reflowQuestions();
    }
    renderComposer();
    if (appState.popup === "dictation-mode") ctx.renderDictationModeOptions();
    const last = appState.session.turns.at(-1);
    if (changedLanguage || !last || last.state === "failed") ctx.renderFeed(ctx.isFollowing(), changedLanguage);
  }

  function setSession(next: Session, restoreDraft = false) {
    if (next.sequence < appState.session.sequence) return;
    if (!restoreDraft) {
      const reduced = next.attachments.find((item) => item.scaled_to
        && !appState.session.attachments.some((known) => known.id === item.id));
      if (reduced?.scaled_to) setStatus(t("app.reduced", { size: reduced.scaled_to.join(" × ") }));
    }
    const previous = appState.session.turns.at(-1);
    if (appState.session.active_id && !next.active_id) holdSendAfterStop();
    appState.session = next;
    if (restoreDraft) {
      ctx.dom.question.value = appState.session.draft;
      sizeQuestion();
    }
    const last = appState.session.turns.at(-1);
    if (last?.state !== "complete") {
      announce(last?.status ? messageText(last.status) : "");
    } else if (!restoreDraft && (previous?.id !== last.id || previous.state !== "complete")) {
      resetAnnouncement();
      if (last.answer.trim() && document.hasFocus() && !last.voice_mode) {
        void ipc.announceAnswerReady().catch(() => false).then((handled) => {
          if (!handled && appState.session.turns.at(-1)?.id === last.id) announce(t("app.reply_ready_hint"));
        });
      }
    }
    if (appState.launcher && appState.session.turns.length) void ctx.exitLauncher();
    ctx.renderFeed();
    renderComposer();
    // A missing credential can end a turn before any text arrives. In a short
    // viewport the folded question can otherwise hide the only recovery action.
    if (!restoreDraft && last?.status?.key === "error.key_required"
        && (previous?.id !== last.id || previous.state !== last.state)
        && !ctx.dom.feed.contains(document.activeElement)) {
      ctx.dom.feed.querySelector('[data-action="add-key"]')?.scrollIntoView({ block: "nearest" });
    }
    if (restoreDraft) sizeQuestion();
  }

  async function submit() {
    if (appState.pending || appState.importingPaste || appState.session.active_id) return;
    if (!ctx.dom.question.value.trim() && !appState.session.attachments.length) {
      ctx.dom.question.focus();
      return;
    }
    const bareCommand = appState.session.attachments.some((file) => file.pasted)
      ? null
      : detectBareRequiredCommand(ctx.dom.question.value, appState.commands);
    if (bareCommand) {
      const prefix = `#${bareCommand.slug} `;
      if (!ctx.dom.question.value.endsWith(" ")) {
        ctx.dom.question.value = prefix;
        sizeQuestion();
        saveDraftSoon();
        renderComposer();
      }
      ctx.showPopup(null);
      setStatus(t("cmd.input_required_hint", { command: `#${bareCommand.slug}` }));
      ctx.dom.question.focus();
      ctx.dom.question.setSelectionRange(ctx.dom.question.value.length, ctx.dom.question.value.length);
      return;
    }
    const profile = currentProfile();
    if (!profile) {
      ctx.showSettings("connections");
      return;
    }
    // The launcher grows into the panel in one native resize before the question is sent.
    await ctx.exitLauncher();
    const sentQuestion = ctx.dom.question.value;
    const sentCommand = detectActiveCommand(sentQuestion, appState.commands);
    const sentSkill = appState.chosenSkill;
    appState.pending = true;
    renderComposer();
    ctx.showPopup(null);
    clearDraftTimer();
    await task(async () => {
      const snapshot = await ipc.ask({
        profile_id: profile.id,
        question: sentQuestion,
        skill: appState.chosenSkill?.name ?? null,
        references: appState.referenceNames,
      });
      if (ctx.dom.question.value === sentQuestion) ctx.dom.question.value = "";
      else saveDraftSoon();
      if (appState.chosenSkill === sentSkill && !sentCommand) {
        appState.chosenSkill = undefined;
        appState.referenceNames = [];
      }
      sizeQuestion();
      setSession(snapshot);
      if (sentCommand && isTauri()) {
        void ipc.listCommands().then(setCommands).catch(() => {});
      }
    });
    appState.pending = false;
    renderComposer();
    if (document.activeElement === document.body || document.activeElement === required("#send")) {
      ctx.dom.question.focus();
    }
  }

  /** From the error about an image: turns on image input for the connection that refused it, and sends. */
  async function enableVision() {
    const command = detectActiveCommand(ctx.dom.question.value, appState.commands)?.command;
    const profile = appState.settings.profiles.find((entry) => entry.id === command?.profile_id) ?? currentProfile();
    if (!profile) return;
    setStatus();
    setSettings(await ipc.saveProfile({
      profile: { ...profile, capabilities: { ...profile.capabilities, vision: true } },
      key: null,
      sessionOnly: false,
      clearKey: false,
    }));
    // With nothing left to send, the refused question was a retry of the last one.
    if (ctx.dom.question.value.trim() || appState.session.attachments.length) await submit();
    else setSession(await ipc.retry(false));
  }

  function bind() {
    const language = required<HTMLSelectElement>("#setup-language");
    language.addEventListener("change", () => {
      const next = language.value === "es" ? "es" : "en";
      void task(async () => {
        setSettings(await ipc.setLanguage(next));
      }).finally(() => { language.value = appState.settings.language; });
    });
    ctx.dom.composer.addEventListener("submit", (event) => {
      event.preventDefault();
      void submit();
    });
    ctx.dom.question.addEventListener("input", () => {
      sizeQuestion();
      updateSend();
      updateNewChatButton();
      saveDraftSoon();
      const nextCmd = detectActiveCommand(ctx.dom.question.value, appState.commands);
      const nextKey = nextCmd ? `${nextCmd.command.id}:${nextCmd.command.slug}` : "";
      if (nextKey !== lastActiveCommandKey) renderComposer();
    });
  }

  return {
    updateDynamicHints,
    renderShortcut,
    updateNewChatButton,
    updateSend,
    renderComposer,
    sizeQuestion,
    clearDraftTimer,
    saveDraftSoon,
    setSkills,
    setCommands,
    setSettings,
    setSession,
    submit,
    enableVision,
    toggleSearch,
    toggleAlwaysOnTop,
    bind,
  };
}
