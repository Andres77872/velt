import { icon, isMac, keycaps, required } from "../lib/dom";
import { localizeMarkup } from "../lib/i18n";

export interface AppShellDom {
  root: HTMLDivElement;
  panelRoot: HTMLElement;
  composer: HTMLFormElement;
  question: HTMLTextAreaElement;
  feedWrap: HTMLDivElement;
  feed: HTMLElement;
  settingsDialog: HTMLDialogElement;
}

export function mountAppShell(): AppShellDom {
  const root = required<HTMLDivElement>("#app");
  const primary = isMac() ? "Cmd" : "Ctrl";
  const sections = [["connections", "plug"], ["commands", "terminal"], ["skills", "book-open"],
    ["tools", "globe"], ["voice", "mic"], ["general", "settings-2"]] as const;
  root.innerHTML = `
<main class="panel initializing" data-state="ready" aria-label="Velt">
  <header class="bar" data-tauri-drag-region>
    <h1 class="wordmark" aria-label="Velt" data-tauri-drag-region><span class="brand" aria-hidden="true">${icon("terminal")}</span><span data-tauri-drag-region>Velt</span></h1>
    <div id="voice-pill" class="voice-pill" hidden><span class="voice-dot" aria-hidden="true"></span><span id="voice-pill-text"></span></div>
    <div class="feed-nav" data-tauri-drag-region>
      <span id="answer-ready"></span>
      <button type="button" id="read-answer" class="secondary read-answer" data-action="read-answer" aria-keyshortcuts="F6" hidden>${icon("book-open")}<span></span><kbd aria-hidden="true">F6</kbd></button>
      <button type="button" id="latest" class="secondary latest" data-action="latest" data-label="app.latest" data-title="app.latest" hidden><span class="latest-dot" aria-hidden="true" hidden></span>${icon("arrow-down")}<span class="latest-label" data-text="app.latest"></span></button>
    </div>
    <div class="window-actions">
      <button type="button" class="quiet" id="voice-view-btn" aria-keyshortcuts="${isMac() ? "Meta" : "Control"}+J" aria-controls="feed-wrap" aria-expanded="false" hidden></button>
      <button type="button" class="secondary previous-chat" id="previous-chat" data-action="previous-chat" data-label="chat.previous" data-title="chat.previous" hidden>${icon("rotate-ccw")}<span data-text="chat.previous"></span></button>
      <button type="button" class="icon-button" id="new-chat-button" data-action="new" data-label="app.new_chat">${icon("plus")}</button>
      <button type="button" class="icon-button pin-button" id="pin-panel-button" data-action="toggle-pin" aria-pressed="false" data-label="app.pin" data-title="app.pin">${icon("pin")}</button>
      <button type="button" class="icon-button" id="settings-button" data-action="settings" data-label="app.settings">${icon("settings-2")}</button>
      <span class="divider"></span>
      <button type="button" class="icon-button" data-action="hide" data-label="app.hide" data-title="app.hide_hint">${icon("x")}</button>
    </div>
  </header>
  <h1 class="sr-only launcher-title">Velt</h1>
  <section class="ready-intro" id="ready-intro" aria-labelledby="ready-title" data-tauri-drag-region>
    <h2 id="ready-title" data-text="app.ready_title"></h2>
  </section>
  <section class="setup" id="setup" aria-labelledby="setup-title" hidden>
    <span class="setup-mark" aria-hidden="true">${icon("plug")}</span>
    <h2 id="setup-title" data-text="app.connect"></h2>
    <p data-text="app.connect_detail"></p>
    <div class="setup-actions">
      <button type="button" class="primary" data-action="settings">${icon("plus")}<span data-text="connection.new"></span></button>
      <select id="setup-language" data-label="general.language">
        <option value="es" lang="es">Español</option>
        <option value="en" lang="en">English</option>
      </select>
    </div>
    <ul class="setup-list">
      <li>${icon("key-round")}<span data-text="app.setup_keys_note"></span></li>
      <li>${icon("globe")}<span data-text="app.setup_providers_note"></span></li>
    </ul>
  </section>
  <div class="feed-wrap" id="feed-wrap" role="group" hidden>
    <section class="feed" id="feed" data-label="app.conversation" tabindex="0"></section>
    <div id="cite-card" class="cite-card" role="tooltip" hidden></div>
  </div>
  <p class="call-empty" data-text="voice.call_empty"></p>
  <p id="answer-updates" class="sr-only" role="status" aria-atomic="true"></p>
  <div class="composer-wrap">
    <div id="update-banner" role="status" aria-atomic="true" class="update-banner" hidden>
      <span id="update-banner-icon" class="update-banner-icon" aria-hidden="true">${icon("download")}</span>
      <span id="update-banner-text" class="update-banner-text"></span>
      <div class="update-banner-actions">
        <button type="button" class="quiet" id="update-banner-cta" data-action="update-view"></button>
        <button type="button" class="mini" data-action="dismiss-update" data-label="update.dismiss_banner">${icon("x")}</button>
      </div>
    </div>
    <div id="context-notice" class="context-notice" role="status" data-text="app.context_trimmed" hidden></div>
    <p id="panel-status" role="status" aria-atomic="true" class="panel-status"></p>
    <div id="panel-alert" role="alert" aria-atomic="true" class="panel-alert" hidden>
      <span id="panel-alert-text"></span>
      <div class="panel-alert-actions">
        <button type="button" class="quiet" id="panel-alert-action" hidden></button>
        <button type="button" class="mini" data-action="dismiss-alert" data-label="app.dismiss_error">${icon("x")}</button>
      </div>
    </div>
    <section id="voice-dock" class="voice-dock" data-label="voice.call_title" hidden>
      <div id="voice-dock-attachments" class="attachments" hidden></div>
      <div class="call-main">
        <div class="call-identity" data-tauri-drag-region>
          <div class="call-signal" aria-hidden="true"><canvas id="voice-call-canvas" class="voice-canvas"></canvas></div>
          <div class="call-info">
            <strong id="voice-dock-state"></strong>
            <span id="voice-dock-hint"></span>
            <span id="voice-caption" dir="auto" hidden></span>
          </div>
        </div>
        <div class="voice-dock-controls">
          <button type="button" class="call-control" id="voice-mute-btn" data-action="voice-mute"></button>
          <button type="button" class="call-control" id="voice-interrupt-btn" data-action="voice-interrupt" data-title="voice.interrupt" disabled>
            <span class="call-icon">${icon("square")}</span><span data-text="voice.interrupt"></span>
          </button>
          <button type="button" class="call-control voice-end-btn" id="voice-end-btn" data-action="voice-end" data-title="voice.call_end">
            <span class="call-icon">${icon("phone-off")}</span><span data-text="voice.call_hang_up"></span>
          </button>
        </div>
      </div>
      <div class="call-options">
        <div class="mode-toggle voice-mode-toggle" role="group" data-label="voice.behavior_section">
          <button type="button" id="voice-mode-auto" data-action="voice-input-mode" data-id="hands_free" aria-pressed="true" data-text="voice.call_automatic"></button>
          <button type="button" id="voice-mode-ptt" data-action="voice-input-mode" data-id="push_to_talk" aria-pressed="false" data-text="voice.ptt"></button>
        </div>
        <button type="button" class="secondary voice-ptt-hold-btn" id="voice-ptt-hold-btn" data-title="voice.call_ptt_hold" hidden>${icon("hand")}<span id="voice-ptt-hold-label"></span></button>
        <span class="call-tip" data-text="voice.call_short_tip"></span>
        <button type="button" class="icon-button" data-action="attach-file" data-label="app.attach" data-title="app.attach">${icon("paperclip")}</button>
      </div>
    </section>
    <div class="composer-slot" id="composer-slot">
    <form id="composer" class="composer">
      <div id="attachments" class="attachments" hidden></div>
      <textarea id="question" data-label="app.question" aria-describedby="compose-hint question-room" rows="1" maxlength="16000" spellcheck="true"></textarea>
      <p id="question-room" class="question-room" hidden></p>
      <span class="sr-only" id="compose-hint" data-text="app.send_hint"></span>
      <div id="dictation-bar" class="dictation-bar" hidden>
        <div class="dictation-left">
          <span class="voice-dot recording" id="dictation-dot" aria-hidden="true"></span>
          <span id="dictation-spinner" class="dictation-spinner" hidden>${icon("loader-circle")}</span>
          <span id="dictation-timer" class="dictation-timer">0:00</span>
        </div>
        <canvas id="dictation-canvas" class="voice-canvas dictation-canvas" aria-hidden="true"></canvas>
        <span id="dictation-hint" class="dictation-hint muted" hidden></span>
        <div class="dictation-actions">
          <button type="button" class="quiet" id="dictation-cancel" data-action="dictate-cancel" data-label="voice.dictate_cancel"><span data-text="app.cancel"></span></button>
          <button type="button" class="primary" id="dictation-done" data-action="dictate-stop" data-label="voice.dictate_stop">${icon("check")}<span data-text="voice.dictate_stop"></span></button>
        </div>
      </div>
      <div class="composer-actions" id="composer-actions">
        <div class="tools" id="composer-tools">
          <button type="button" class="chip-button" data-action="attach-menu" id="attach-button" data-label="app.attach" data-title="app.attach" aria-haspopup="menu" aria-controls="attach-menu" aria-expanded="false">${icon("paperclip")}<span data-text="app.attach"></span></button>
          <button type="button" class="chip-button" data-action="skills-menu" id="skill-button" data-label="tab.skills" data-title="tab.skills" aria-controls="skills-menu" aria-expanded="false">${icon("book-open")}<span data-text="tab.skills"></span></button>
          <button type="button" class="chip-button search-toggle" id="search-toggle" data-action="toggle-search" aria-describedby="search-detail" hidden>${icon("globe")}<span class="search-label"></span><span class="search-short"></span></button>
          <span id="search-detail" hidden></span>
        </div>
        <div class="ptt-inline" id="ptt-inline" hidden>
          <span class="voice-dot recording" id="ptt-dot" aria-hidden="true"></span>
          <span id="ptt-timer" class="dictation-timer">0:00</span>
          <canvas id="ptt-canvas" class="voice-canvas dictation-canvas" aria-hidden="true"></canvas>
          <span id="ptt-hint" class="dictation-hint muted"></span>
        </div>
        <div class="send-group">
          <div class="profile-picker" id="profile-picker" hidden><select data-label="app.model_connection" id="profile"></select>${icon("chevron-down")}</div>
          <button type="button" class="icon-button mic-button" id="dictate-button" data-action="dictate-start" data-label="voice.dictate">${icon("mic")}</button>
          <button type="button" class="icon-button call-button" id="voice-call-button" data-action="voice-start" data-label="voice.call_start" data-title="voice.call_start" hidden>${icon("phone")}</button>
          <button class="send" type="submit" id="send" data-label="app.send" data-title="app.send_hint"><span id="send-label" data-text="app.send_short"></span>${icon("arrow-up")}</button>
          <button class="send stop" type="button" data-action="stop" id="stop" data-label="app.stop" hidden><span data-text="app.stop_short"></span>${icon("square")}</button>
        </div>
      </div>
    </form>
    <div id="attach-menu" class="popover" role="menu" data-label="app.attach" hidden>
      <button type="button" role="menuitem" data-action="attach-file">${icon("paperclip")}<span data-text="app.choose_file"></span><span class="menu-hint">${keycaps([primary, "O"])}</span></button>
      <button type="button" role="menuitem" data-action="paste-image">${icon("image")}<span data-text="app.paste_image"></span></button>
      <button type="button" role="menuitem" data-action="paste-text">${icon("clipboard")}<span data-text="app.paste_text"></span></button>
    </div>
    <div class="popover skill-popover" id="skills-menu" role="dialog" data-label="tab.skills" hidden>
      <input id="filter-skills" type="search" data-placeholder="app.find_skill" data-label="app.filter_skills">
      <div id="skill-options"></div>
    </div>
    <div id="cmd-menu" class="popover cmd-menu" role="group" hidden>
      <div class="cmd-foot" aria-hidden="true"></div>
      <span id="cmd-help" class="sr-only"></span>
    </div>
    </div>
    <div class="suggestions" id="suggestions">
      <span id="suggest-commands" class="suggest-commands"></span>
      <button type="button" class="suggestion" data-action="more-actions">${icon("plus")}<span data-text="cmd.more_actions"></span></button>
    </div>
    <footer class="foot" data-tauri-drag-region>
      <div class="session-info"><span data-text="app.temporary"></span>
        <div class="popover-anchor" id="dictation-mode-wrap" hidden>
          <button type="button" class="foot-mode-button" id="dictation-mode-button" data-action="dictation-mode-menu" data-label="voice.dictation_mode_switch" aria-controls="dictation-mode-menu" aria-expanded="false">
            <span id="dictation-mode-icon" aria-hidden="true"></span>
            <span id="dictation-mode-label"></span>
            ${icon("chevron-down")}
          </button>
          <div id="dictation-mode-menu" class="popover dictation-mode-popover" role="menu" data-label="voice.dictation_mode" hidden></div>
        </div>
      </div>
      <div class="foot-right">
        <span id="mode-keys" hidden></span>
        <span class="foot-keys panel-keys">${keycaps(["↵"])}<span data-text="key.send"></span>${keycaps(["⇧", "↵"])}<span data-text="key.new_line"></span></span>
        <span class="foot-keys launcher-keys">${keycaps(["↵"])}<span data-text="key.ask"></span>${keycaps(["#"])}<span data-text="key.commands"></span>${keycaps(["@"])}<span data-text="key.context"></span>${keycaps(["/"])}<span data-text="key.skills"></span>${keycaps(["Esc"])}<span data-text="key.hide"></span></span>
        <span class="launcher-actions">
          <button type="button" class="foot-mode-button launcher-pin" id="launcher-pin-button" data-action="toggle-pin" aria-pressed="false" data-label="app.pin" data-title="app.pin">${icon("pin")}</button>
          <button type="button" class="foot-mode-button launcher-expand" id="expand-panel-button" data-action="expand-panel" data-label="app.open_full_app">${icon("maximize-2")}<span data-text="app.open_full_app_short"></span></button>
        </span>
        <span id="shortcut" hidden></span>
      </div>
    </footer>
  </div>
  <div id="drop-overlay" class="drop-overlay" aria-hidden="true" hidden>
    <div class="drop-card">${icon("paperclip")}<span data-text="app.drop_files"></span></div>
  </div>
</main>
<dialog id="settings" aria-labelledby="settings-title">
  <div class="settings-shell">
    <div class="settings-head">
      <h1 id="settings-title" data-text="app.settings"></h1>
      <button type="button" class="quiet help-button" data-action="shortcuts" data-title="help.title" aria-keyshortcuts="F1">${icon("keyboard")}<span data-text="help.title"></span><kbd>F1</kbd></button>
      <button type="button" class="icon-button" data-settings="close" data-label="app.close_settings" data-title="app.close_settings">${icon("x")}</button>
    </div>
    <div class="tabs" role="tablist" data-label="app.settings_sections">
      ${sections.map(([tab, glyph]) =>
        `<button type="button" role="tab" id="tab-${tab}" data-settings="tab" data-tab="${tab}" aria-controls="settings-content">${icon(glyph)}<span data-text="tab.${tab}"></span></button>`).join("")}
    </div>
    <div class="section-picker" hidden>
      <select id="section-picker" data-label="app.settings_sections" aria-controls="settings-content">
        ${sections.map(([tab]) => `<option value="${tab}" data-text="tab.${tab}"></option>`).join("")}
      </select>
    </div>
    <div id="settings-content" class="settings-content" role="tabpanel"></div>
    <p id="settings-status" class="settings-status" role="status" aria-atomic="true"></p>
  </div>
</dialog>`;
  localizeMarkup(root);

  return {
    root,
    panelRoot: required<HTMLElement>(".panel"),
    composer: required<HTMLFormElement>("#composer"),
    question: required<HTMLTextAreaElement>("#question"),
    feedWrap: required<HTMLDivElement>("#feed-wrap"),
    feed: required<HTMLElement>("#feed"),
    settingsDialog: required<HTMLDialogElement>("#settings"),
  };
}
