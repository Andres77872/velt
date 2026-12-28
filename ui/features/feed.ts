import { copyContent, escape, icon, required, safeIcon } from "../lib/dom";
import { formatDecimal, messageText, t } from "../lib/i18n";
import { syncAnswerBlocks } from "../lib/markdown";
import { announce } from "../shell/status";
import {
  appState, COMMAND_ERROR_KEYS, CONNECTION_ERROR_KEYS, currentProfile, ROUTE_ERROR_KEYS, SKILL_ERROR_KEYS,
  TOOLS_ERROR_KEYS,
} from "../state/store";
import { needsKey } from "../types";
import type { Citation, Event, Step, Turn } from "../types";
import type { AppContext } from "./context";

/** The feed follows new text only while the reader is this close to the live edge. */
const FOLLOW_DISTANCE = 64;
/** The pinned question sits this far below the top of the feed. */
const PIN_OFFSET = 12;

const STEP_ICONS: Record<string, Parameters<typeof icon>[0]> = {
  search_web: "globe",
  search_external: "globe",
  read_sources: "file-text",
  retry_empty: "rotate-ccw",
};
const RECEIPT_KEYS = new Set(["search_web", "search_external", "read_sources"]);
/** After this long without a word from the model, the wait says so instead of looking stuck. */
const LONG_WAIT_MS = 10_000;

/** What a running step says. The label it arrives with is its receipt, written in the past tense. */
function liveStepText(step: Step): string {
  switch (step.key) {
    case "connecting":
      return t("turn.connecting");
    case "waiting":
      return t("turn.waiting");
    case "search_web":
      return t("turn.search_web");
    case "search_external":
      return messageText({ key: "turn.search_external", args: step.label.args });
    case "retry_empty":
      return t("turn.retry_empty");
    case "writing":
      return t("steps.writing");
    // Sources have already been read when their step opens.
    default:
      return messageText(step.label);
  }
}

function runningStep(steps: Step[]): Step | undefined {
  return [...steps].reverse().find((step) => step.ended_ms == null);
}

function isLongWait(step: Step | undefined): boolean {
  return Boolean(step && (step.key === "waiting" || step.key === "retry_empty")
    && Date.now() - step.started_ms >= LONG_WAIT_MS);
}

function recoveryActions(turn: Turn, missingKey: boolean): string {
  const key = turn.status?.key;
  if (!key) return "";
  const retry = `<button type="button" class="secondary" data-action="retry">${icon("rotate-ccw")}${escape(t("app.retry"))}</button>`;
  const withoutSearch = turn.search_service
    ? `<button type="button" class="quiet" data-action="retry-no-search">${escape(t("app.answer_without_search"))}</button>` : "";
  const edit = (style: "secondary" | "quiet") =>
    `<button type="button" class="${style}" data-action="recover-connection" data-id="${escape(turn.profile_id)}">${escape(t("app.edit_connection"))}</button>`;
  if (key === "error.key_required") {
    return missingKey
      ? `<button type="button" class="primary" data-action="add-key" data-id="${escape(turn.profile_id)}">${icon("key-round")}${escape(t("app.add_key"))}</button>`
      : retry;
  }
  if (key === "error.http_auth") {
    return edit("secondary") + `<button type="button" class="quiet" data-action="retry">${escape(t("app.retry"))}</button>`;
  }
  if (key === "error.search_key") {
    return `<button type="button" class="secondary" data-action="recover-search" data-id="${escape(turn.profile_id)}">${escape(t("app.open_tools"))}</button>${withoutSearch}${retry}`;
  }
  const defaults = retry + withoutSearch;
  if (CONNECTION_ERROR_KEYS.has(key)) {
    return defaults + edit("quiet");
  }
  if (TOOLS_ERROR_KEYS.has(key)) {
    return defaults + `<button type="button" class="quiet" data-action="recover-tools">${escape(t("app.open_tools"))}</button>`;
  }
  if (SKILL_ERROR_KEYS.has(key)) {
    return defaults + `<button type="button" class="quiet" data-action="recover-skills">${escape(t("app.open_skills"))}</button>`;
  }
  if (COMMAND_ERROR_KEYS.has(key)) {
    return defaults + `<button type="button" class="quiet" data-action="recover-commands">${escape(t("app.open_commands"))}</button>`;
  }
  if (ROUTE_ERROR_KEYS.has(key)) {
    return defaults + `<button type="button" class="quiet" data-action="new">${escape(t("app.new_chat"))}</button>`;
  }
  return defaults;
}

function formatSeconds(ms: number) {
  return formatDecimal(Math.max(0, ms) / 1000);
}

function formatDuration(ms: number) {
  const total = Math.max(1, Math.round(ms / 1000));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

function sourceHost(url: string) {
  try {
    const parsed = new URL(url);
    return { host: parsed.hostname.replace(/^www\./, ""), path: parsed.pathname === "/" ? "" : parsed.pathname };
  } catch {
    return { host: url, path: "" };
  }
}

function favMarkup(url: string) {
  const letter = sourceHost(url).host.charAt(0) || "·";
  return `<span class="fav" aria-hidden="true">${escape(letter)}</span>`;
}

function sentContextMarkup(turn: Turn) {
  const items: string[] = [];
  if (turn.alternative) items.push(`<span>${icon("refresh-cw")}${escape(t("chat.alternative"))}</span>`);
  if (turn.voice_mode) {
    const label = turn.spoken_ms ? t("voice.spoken", { duration: formatDuration(turn.spoken_ms) }) : t("voice.spoken_plain");
    items.push(`<span>${icon("mic")}${escape(label)}</span>`);
  }
  for (const name of turn.attachments) items.push(`<span>${icon("paperclip")}${escape(name)}</span>`);
  if (turn.command) {
    const details = [
      turn.command.isolated ? t("cmd.chip_one_shot") : null,
      turn.command.profile_name ?? null,
    ].filter(Boolean).join(" · ");
    items.push(`<span class="sent-command"${details ? ` title="${escape(details)}"` : ""}>${icon(safeIcon(turn.command.icon))}<span class="cmd-mono">#${escape(turn.command.slug)}</span></span>`);
  }
  if (turn.skill) {
    items.push(`<span${turn.skill_revision ? ` title="${escape(turn.skill_revision)}"` : ""}>${icon("book-open")}${escape(turn.skill)}</span>`);
  }
  return items.length ? `<div class="sent-context">${items.join("")}</div>` : "";
}

function createTurnShell(turn: Turn): HTMLElement {
  const article = document.createElement("article");
  article.className = "turn";
  article.id = `turn-${turn.id}`;
  article.setAttribute("aria-labelledby", `question-${turn.id}`);
  article.innerHTML = `
    <div class="user-message">
      <h2 class="question-text" id="question-${escape(turn.id)}"><span>${escape(turn.question)}</span></h2>
      <button type="button" class="quiet question-toggle" data-feed="question" aria-expanded="false" aria-controls="question-${escape(turn.id)}" hidden></button>
      ${sentContextMarkup(turn)}
    </div>
    <div class="reply" role="group" aria-label="${escape(t("app.answer"))}">
      <div class="steps-slot"></div>
      <div class="answer" role="region" aria-label="${escape(t("app.answer"))}" tabindex="-1"></div>
      <div class="turn-feedback-slot"></div>
      <div class="speaking-slot"></div>
      <div class="answer-bar"><div class="sources-slot"></div><div class="reply-actions"></div></div>
      <div class="src-panel-slot"></div>
      <div class="followups-slot"></div>
    </div>`;
  return article;
}

function totalMs(steps: Step[]) {
  if (!steps.length) return 0;
  const end = steps.reduce((latest, step) => Math.max(latest, step.ended_ms ?? Date.now()), 0);
  return end - steps[0].started_ms;
}

function stepsSummary(turn: Turn, steps: Step[]) {
  if (turn.state === "running") {
    const active = runningStep(steps);
    const count = t(steps.length === 1 ? "steps.running_one" : "steps.running_many", {
      count: steps.length, seconds: formatSeconds(totalMs(steps)),
    });
    const label = isLongWait(active) ? t("turn.long_wait") : active ? liveStepText(active) : messageText(steps.at(-1)!.label);
    return `<span class="steps-title shimmer">${escape(label)}</span><span class="steps-sum">${escape(count)}</span>${icon("chevron-down").replace("<svg", '<svg class="steps-caret"')}`;
  }
  const receipt = steps.filter((step) => RECEIPT_KEYS.has(step.key)).map((step) => messageText(step.label)).join(" · ");
  return `<span class="steps-title">${escape(t("steps.worked_for", { seconds: formatSeconds(totalMs(steps)) }))}</span><span class="steps-sum">${escape(receipt)}</span>${icon("chevron-down").replace("<svg", '<svg class="steps-caret"')}`;
}

function stepListMarkup(turn: Turn, steps: Step[]) {
  return steps.map((step) => {
    const busy = turn.state === "running" && step.ended_ms == null;
    const glyph = busy ? icon("loader-circle").replace("<svg", '<svg class="spin"') : icon(STEP_ICONS[step.key] ?? "check");
    const meta = step.detail ? `“${step.detail}”` : step.ended_ms != null && step.key === "writing"
      ? `${formatSeconds(step.ended_ms - step.started_ms)} s` : "";
    const label = busy ? liveStepText(step) : messageText(step.label);
    return `<li${busy ? ' class="is-busy"' : ""}>${glyph}<span${busy ? ' class="shimmer"' : ""}>${escape(label)}</span>${meta ? `<span class="step-meta">${escape(meta)}</span>` : ""}</li>`;
  }).join("");
}

export function createFeed(ctx: AppContext) {
  let frame = 0;
  let lastStreamRender = 0;
  let streamTimer = 0;
  let stepsTimer = 0;
  /** Start of the wait already announced as long, so the tick says it once. */
  let announcedWait = 0;
  let pinned: HTMLElement | null = null;
  let pausedTurn: string | undefined;
  let cardTimer = 0;
  let cardFor: HTMLAnchorElement | null = null;
  let reading: { answer: HTMLElement; start: number; end: number; scrollTop: number } | undefined;

  function clearReading() {
    reading = undefined;
    ctx.dom.panelRoot.classList.remove("reading");
  }

  function syncReading() {
    const last = appState.session.turns.at(-1);
    const available = last?.state === "complete" && Boolean(last.answer.trim());
    const ready = required("#answer-ready");
    const message = available ? t("app.reply_ready") : "";
    if (ready.textContent !== message) ready.textContent = message;
    const button = required<HTMLButtonElement>("#read-answer");
    button.hidden = !available;
    if (reading && (!available || reading.answer.closest(".turn")?.id !== `turn-${last?.id}`)) clearReading();
    const action = t(reading ? "app.return_draft" : "app.read_answer");
    button.title = `${action} · F6`;
    button.setAttribute("aria-label", action);
    required("span", button).textContent = action;
  }

  function leaveReading(): boolean {
    if (!reading) return false;
    const { start, end, scrollTop } = reading;
    clearReading();
    syncReading();
    const field = ctx.dom.question;
    ctx.sizeQuestion();
    field.focus({ preventScroll: true });
    field.setSelectionRange(start, end);
    field.scrollTop = scrollTop;
    return true;
  }

  function toggleReading() {
    if (leaveReading()) return;
    const last = appState.session.turns.at(-1);
    if (last?.state !== "complete" || !last.answer.trim() || appState.voice.mode === "call" || appState.dictationSession) return;
    const answer = document.getElementById(`turn-${last.id}`)?.querySelector<HTMLElement>(".answer");
    if (!answer) return;
    ctx.showPopup(null);
    const field = ctx.dom.question;
    reading = { answer, start: field.selectionStart, end: field.selectionEnd, scrollTop: field.scrollTop };
    ctx.dom.panelRoot.classList.add("reading");
    syncReading();
    answer.focus({ preventScroll: true });
    answer.scrollIntoView({ block: "start" });
  }

  function scrollDistance() {
    return ctx.dom.feed.scrollHeight - ctx.dom.feed.scrollTop - ctx.dom.feed.clientHeight;
  }

  function isFollowing() {
    return !reading && (!pausedTurn || pausedTurn !== appState.session.turns.at(-1)?.id)
      && scrollDistance() < FOLLOW_DISTANCE;
  }

  function updateLatestButton() {
    const latest = required("#latest");
    if (!appState.session.turns.length) {
      latest.hidden = true;
      return;
    }
    const running = Boolean(appState.session.active_id);
    const distance = scrollDistance();
    if (running || distance > FOLLOW_DISTANCE) latest.hidden = false;
    else if (distance < 32) latest.hidden = true;
    const pause = running && isFollowing();
    const label = t(!running ? "app.latest" : pause ? "chat.pause_follow" : "chat.follow_latest");
    if (latest.title !== label || latest.dataset.pause !== String(pause)) {
      latest.dataset.pause = String(pause);
      latest.title = label;
      latest.setAttribute("aria-label", label);
      required(".latest-label", latest).textContent = label;
      required("svg", latest).outerHTML = icon(pause ? "pause" : "arrow-down");
    }
    required(".latest-dot", latest).hidden = !running || pause;
  }

  function revealLatest() {
    ctx.dom.feed.scrollTop = ctx.dom.feed.scrollHeight;
    updateLatestButton();
  }

  function toggleFollow() {
    if (appState.session.active_id && isFollowing()) {
      pausedTurn = appState.session.active_id;
      updateLatestButton();
      return;
    }
    pausedTurn = undefined;
    ctx.dom.feed.focus({ preventScroll: true });
    revealLatest();
  }

  function syncQuestion(row: HTMLElement) {
    const question = required(".question-text", row);
    const button = required<HTMLButtonElement>(".question-toggle", row);
    const style = getComputedStyle(question);
    const threshold = 6 * parseFloat(style.lineHeight);
    button.hidden = required("span", question).scrollHeight <= Math.ceil(threshold);
    const expanded = button.getAttribute("aria-expanded") === "true";
    question.classList.toggle("collapsed", !button.hidden && !expanded);
    button.textContent = t(expanded ? "chat.collapse_question" : "chat.show_question");
  }

  function reflowQuestions() {
    ctx.dom.feed.querySelectorAll<HTMLElement>(".turn").forEach(syncQuestion);
  }

  /** Reserve the room below a new question so its answer grows into empty space and the feed holds still. */
  function reserveRoom() {
    if (!pinned?.isConnected) return;
    const feed = ctx.dom.feed;
    const margin = parseFloat(getComputedStyle(pinned).marginBottom) || 0;
    const room = feed.clientHeight - (parseFloat(getComputedStyle(feed).paddingBottom) || 0) - PIN_OFFSET - margin;
    pinned.style.minHeight = `${Math.max(0, Math.floor(room))}px`;
  }

  function pin(row: HTMLElement) {
    if (pinned && pinned !== row) pinned.style.minHeight = "";
    pinned = row;
    reserveRoom();
  }

  // Zoom can rewrap a draft after the window resize event. The dock observer then has
  // the final height, even when the same control is still focused and won't fire focusin.
  function keepFeedFocusVisible() {
    const focused = document.activeElement;
    if (focused instanceof HTMLElement && focused !== ctx.dom.feed && ctx.dom.feed.contains(focused)) {
      focused.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
    updateLatestButton();
  }

  /** The dock's height changed (banners, chips): keep the pinned question's room and the live edge. */
  function onDockResize() {
    const follow = isFollowing();
    reserveRoom();
    if (follow && appState.session.turns.length) revealLatest();
    keepFeedFocusVisible();
  }

  function syncReadAloudButtons() {
    const { voice } = appState;
    for (const row of ctx.dom.feed.querySelectorAll<HTMLElement>(".turn")) {
      const turnId = row.id.replace(/^turn-/, "");
      const speaking = voice.mode === "call" && voice.turn_id === turnId && voice.phase === "speaking";
      const speakingSlot = row.querySelector<HTMLElement>(".speaking-slot");
      if (speakingSlot && (speakingSlot.childElementCount > 0) !== speaking) {
        speakingSlot.innerHTML = speaking
          ? `<div class="speaking" role="status"><span class="speaking-bars" aria-hidden="true"><i></i><i></i><i></i><i></i></span><span>${escape(t("voice.speaking_interrupt"))}</span></div>`
          : "";
      }
      const listenBtn = row.querySelector<HTMLButtonElement>('[data-action="listen"]');
      const pauseBtn = row.querySelector<HTMLButtonElement>('[data-action="listen-pause"]');
      if (!listenBtn) continue;
      const isActive = voice.mode === "read_aloud" && voice.turn_id === turnId;
      if (!isActive) {
        listenBtn.setAttribute("aria-pressed", "false");
        listenBtn.removeAttribute("aria-busy");
        listenBtn.title = t("voice.listen");
        listenBtn.innerHTML = `${icon("volume-2")}<span>${escape(t("voice.listen"))}</span>`;
        if (pauseBtn) pauseBtn.hidden = true;
      } else if (voice.phase === "loading") {
        listenBtn.setAttribute("aria-pressed", "true");
        listenBtn.setAttribute("aria-busy", "true");
        listenBtn.title = t("voice.loading");
        listenBtn.innerHTML = `${icon("loader-circle")}<span>${escape(t("voice.loading"))}</span>`;
        if (pauseBtn) pauseBtn.hidden = true;
      } else {
        listenBtn.setAttribute("aria-pressed", "true");
        listenBtn.removeAttribute("aria-busy");
        listenBtn.title = t("voice.stop_speaking");
        listenBtn.innerHTML = `${icon("square")}<span>${escape(t("voice.stop_speaking"))}</span>`;
        if (pauseBtn) {
          const paused = voice.phase === "paused";
          pauseBtn.hidden = false;
          pauseBtn.setAttribute("aria-label", t(paused ? "voice.resume" : "voice.pause"));
          pauseBtn.title = t(paused ? "voice.resume" : "voice.pause");
          pauseBtn.innerHTML = icon(paused ? "play" : "pause");
        }
      }
    }
  }

  /** Steps keep one `details` node per turn; the reader's own toggle wins over the automatic open/close. */
  function patchSteps(article: HTMLElement, turn: Turn, relabel: boolean) {
    const slot = required(".steps-slot", article);
    const steps = turn.steps ?? [];
    if (!steps.length || turn.state === "failed" || turn.state === "stopped") {
      slot.replaceChildren();
      return;
    }
    let details = slot.querySelector<HTMLDetailsElement>("details.steps");
    if (!details) {
      details = document.createElement("details");
      details.className = "steps";
      details.innerHTML = '<summary></summary><ol class="step-list"></ol>';
      required("summary", details).addEventListener("click", () => { details!.dataset.touched = "true"; });
      slot.append(details);
    }
    const summary = required("summary", details);
    const summaryMarkup = stepsSummary(turn, steps);
    if (relabel || summary.dataset.markup !== summaryMarkup) {
      summary.innerHTML = summaryMarkup;
      summary.dataset.markup = summaryMarkup;
    }
    const list = required(".step-list", details);
    const listMarkup = stepListMarkup(turn, steps);
    if (relabel || list.dataset.markup !== listMarkup) {
      list.innerHTML = listMarkup;
      list.dataset.markup = listMarkup;
    }
    // When reading from the start, auto-expanding and folding these steps would
    // move the first lines. The summary still reports the live step.
    if (details.dataset.touched !== "true") {
      details.open = turn.state === "running" && !appState.settings.hold_answer_start;
    }
  }

  function patchSources(article: HTMLElement, turn: Turn, relabel: boolean) {
    const pillSlot = required(".sources-slot", article);
    const panelSlot = required(".src-panel-slot", article);
    const complete = turn.state !== "running";
    const sourcesKey = `${complete}|${turn.search_service ?? ""}|${turn.citations.map((s) => `${s.id}:${s.title}:${s.url}:${s.snippet ?? ""}`).join(";")}|${relabel ? Date.now() : ""}`;
    if (pillSlot.dataset.key === sourcesKey) return;
    const wasOpen = pillSlot.querySelector(".src-pill")?.getAttribute("aria-expanded") === "true";
    pillSlot.dataset.key = sourcesKey;
    if (!complete || !turn.citations.length) {
      pillSlot.replaceChildren();
      panelSlot.replaceChildren();
      return;
    }
    const count = turn.citations.length;
    const label = t(count === 1 ? "app.sources_count_one" : "app.sources_count_many", { count });
    const title = turn.search_service ? t("app.sources_from", { provider: turn.search_service }) : t("app.sources");
    const panelId = `src-panel-${turn.id}`;
    pillSlot.innerHTML = `<button type="button" class="src-pill" data-feed="sources" aria-expanded="${wasOpen}" aria-controls="${escape(panelId)}" title="${escape(title)}">
      <span class="favs" aria-hidden="true">${turn.citations.slice(0, 3).map((source) => favMarkup(source.url)).join("")}</span>
      <span>${escape(label)}</span>${icon("chevron-down").replace("<svg", '<svg class="src-pill-caret"')}</button>`;
    panelSlot.innerHTML = `<ol class="src-panel" id="${escape(panelId)}" aria-label="${escape(title)}"${wasOpen ? "" : " hidden"}>${turn.citations.map((source, index) => {
      const { host, path } = sourceHost(source.url);
      return `<li><a href="${escape(source.url)}" data-action="citation" data-turn="${escape(turn.id)}" data-id="${escape(source.id)}">
        ${favMarkup(source.url)}<span class="src-panel-body"><span class="src-panel-top"><span class="src-n">${index + 1}</span><strong>${escape(source.title)}</strong></span>
        <span class="src-panel-host">${escape(host + path)}</span>${source.snippet ? `<span class="src-panel-snippet">${escape(source.snippet)}</span>` : ""}</span>${icon("arrow-up-right").replace("<svg", '<svg class="src-out"')}</a></li>`;
    }).join("")}</ol>`;
  }

  function patchFollowUps(article: HTMLElement, turn: Turn, last: boolean, relabel: boolean) {
    const slot = required(".followups-slot", article);
    const items = last && turn.state === "complete" && appState.voice.mode !== "call" ? (turn.follow_ups ?? []) : [];
    const markup = items.length ? `<div class="followups" role="group" aria-label="${escape(t("app.related"))}"><p class="followups-h">${escape(t("app.related"))}</p>${items.map((item) =>
      `<button type="button" class="followup" data-feed="followup">${icon("corner-down-right")}<span>${escape(item)}</span></button>`).join("")}</div>` : "";
    if (relabel || slot.dataset.markup !== markup) {
      slot.innerHTML = markup;
      slot.dataset.markup = markup;
    }
  }

  function patchTurn(article: HTMLElement, turn: Turn, last: boolean, relabel: boolean) {
    const prevState = article.dataset.state;
    // Keep the same accessible object across F6. Changing its role at focus time can
    // detach it from WebKitGTK's accessibility tree before Orca reads the event.
    const answer = required(".answer", article);
    const name = t(last && turn.state === "complete" ? "app.answer_region" : "app.answer");
    if (answer.getAttribute("aria-label") !== name) answer.setAttribute("aria-label", name);
    if (!relabel && prevState === "complete" && turn.state === "complete" && article.dataset.followUps === String(turn.follow_ups?.length ?? 0)) {
      const recovery = article.querySelector<HTMLElement>(".recovery-actions");
      if (recovery) recovery.hidden = !last;
      const regenerate = article.querySelector<HTMLElement>('[data-action="regenerate"]');
      if (regenerate) regenerate.hidden = !last;
      patchFollowUps(article, turn, last, false);
      return;
    }
    article.dataset.state = turn.state;
    article.dataset.followUps = String(turn.follow_ups?.length ?? 0);
    required(".reply", article).setAttribute("aria-label", t("app.answer"));
    if (relabel) {
      const context = article.querySelector(".sent-context");
      const fresh = sentContextMarkup(turn);
      if (context) context.outerHTML = fresh;
    }

    patchSteps(article, turn, relabel);
    syncAnswerBlocks(answer, turn, turn.state === "running", relabel);

    const feedbackSlot = required(".turn-feedback-slot", article);
    const keyProfile = last && turn.status?.key === "error.key_required"
      ? appState.settings.profiles.find((entry) => entry.id === turn.profile_id) : undefined;
    const missingKey = Boolean(keyProfile && needsKey(keyProfile));
    const failed = turn.state === "failed" && (!keyProfile || missingKey);
    const statusText = keyProfile
      ? t(missingKey ? "app.missing_key" : "app.retry_after_key", { name: keyProfile.name })
      : turn.status && messageText(turn.status);
    const recoverable = last && (turn.state === "failed" || turn.state === "stopped");
    const hasLiveSteps = turn.state === "running" && Boolean(turn.steps?.length);
    const feedbackMarkup = turn.status && !hasLiveSteps ? `<div class="turn-feedback${failed ? " failure" : ""}">
      <div class="turn-status"${turn.state === "running" && turn.status.key === "turn.waiting" && turn.answer ? " hidden" : ""}>
        ${failed ? icon("circle-alert") : turn.state === "running" ? '<span class="pulse" aria-hidden="true"></span>' : ""}
        <span>${escape(statusText)}</span>
      </div>
      ${recoverable ? `<div class="recovery-actions">${recoveryActions(turn, missingKey)}</div>` : ""}
    </div>` : "";
    if (feedbackSlot.dataset.markup !== feedbackMarkup) {
      feedbackSlot.innerHTML = feedbackMarkup;
      feedbackSlot.dataset.markup = feedbackMarkup;
    }

    patchSources(article, turn, relabel);

    const actionsSlot = required(".reply-actions", article);
    const showCopy = Boolean(turn.answer && turn.state !== "running");
    const existingCopy = actionsSlot.querySelector<HTMLButtonElement>('[data-action="copy"]');
    if (showCopy && (!existingCopy || relabel)) {
      actionsSlot.innerHTML = `<button type="button" class="quiet" data-action="copy" data-id="${escape(turn.id)}" aria-label="${escape(t("app.copy"))}" title="${escape(t("app.copy"))}">${copyContent()}</button>
        <button type="button" class="quiet" data-action="listen" data-id="${escape(turn.id)}" aria-label="${escape(t("voice.listen"))}" aria-pressed="false" title="${escape(t("voice.listen"))}">${icon("volume-2")}<span>${escape(t("voice.listen"))}</span></button>
        <button type="button" class="quiet listen-pause" data-action="listen-pause" data-id="${escape(turn.id)}" aria-label="${escape(t("voice.pause"))}" hidden>${icon("pause")}</button>
        <button type="button" class="quiet turn-action" data-action="edit-question" data-id="${escape(turn.id)}" aria-label="${escape(t("chat.edit"))}" title="${escape(t("chat.edit"))}">${icon("pencil")}<span>${escape(t("chat.edit_short"))}</span></button>
        ${last && turn.state === "complete" && !turn.voice_mode ? `<button type="button" class="quiet turn-action" data-action="regenerate" data-id="${escape(turn.id)}" aria-label="${escape(t("chat.regenerate"))}" title="${escape(t("chat.regenerate"))}">${icon("refresh-cw")}<span>${escape(t("chat.regenerate"))}</span></button>` : ""}
        <button type="button" class="quiet turn-action" data-action="export-exchange" data-id="${escape(turn.id)}" aria-label="${escape(t("chat.export"))}" title="${escape(t("chat.export"))}">${icon("download")}<span>${escape(t("chat.export_short"))}</span></button>`;
      syncReadAloudButtons();
    } else if (!showCopy && existingCopy) {
      actionsSlot.replaceChildren();
    }
    patchFollowUps(article, turn, last, relabel);
  }

  function panelState(empty: boolean, ready: boolean) {
    if (!empty) return "chat";
    if (appState.launcher && ready) return "launcher";
    return ready || !appState.bootstrapped ? "ready" : "setup";
  }

  function renderFeed(follow = isFollowing(), relabel = false) {
    syncReading();
    const top = ctx.dom.feed.scrollTop;
    const empty = appState.session.turns.length === 0;
    const ready = Boolean(currentProfile());
    const state = panelState(empty, ready);
    ctx.dom.panelRoot.dataset.state = state;
    ctx.dom.panelRoot.classList.toggle("ready", state === "ready");
    required("#setup").hidden = state !== "setup";
    if (ctx.dom.feedWrap.hidden !== empty) {
      ctx.dom.feedWrap.hidden = empty;
      for (const button of [required("#read-answer"), required("#latest")]) {
        if (empty) button.removeAttribute("aria-controls");
        else button.setAttribute("aria-controls", ctx.dom.feed.id);
      }
    }
    if (empty) {
      ctx.dom.feed.replaceChildren();
      required("#latest").hidden = true;
      hideCard();
      pinned = null;
      pausedTurn = undefined;
      syncStepsTimer();
      return;
    }
    const ids = new Set(appState.session.turns.map((turn) => `turn-${turn.id}`));
    for (const row of [...ctx.dom.feed.children]) if (!ids.has(row.id)) row.remove();
    let created: HTMLElement | null = null;
    for (const turn of appState.session.turns) {
      let row = document.getElementById(`turn-${turn.id}`);
      const last = turn === appState.session.turns.at(-1);
      if (!row) {
        row = createTurnShell(turn);
        ctx.dom.feed.append(row);
        if (last) created = row;
      }
      if (!row.dataset.state || relabel) syncQuestion(row);
      patchTurn(row, turn, last, relabel);
    }
    if (created && appState.session.turns.at(-1)?.state === "running") {
      pin(created);
      pausedTurn = appState.settings.hold_answer_start ? appState.session.active_id ?? undefined : undefined;
      follow = true;
    }
    if (follow) revealLatest();
    else {
      ctx.dom.feed.scrollTop = top;
      updateLatestButton();
    }
    syncStepsTimer();
  }

  /** While a turn with steps runs, tick its "N steps · T s" summary once a second. */
  function syncStepsTimer() {
    const running = appState.session.turns.at(-1);
    const live = running?.state === "running" && Boolean(running.steps?.length);
    if (live && !stepsTimer) {
      stepsTimer = window.setInterval(() => {
        const turn = appState.session.turns.at(-1);
        const row = turn && document.getElementById(`turn-${turn.id}`);
        if (!turn || !row || turn.state !== "running") {
          window.clearInterval(stepsTimer);
          stepsTimer = 0;
          return;
        }
        patchSteps(row, turn, false);
        const step = runningStep(turn.steps ?? []);
        if (step && isLongWait(step) && step.started_ms !== announcedWait) {
          announcedWait = step.started_ms;
          announce(t("turn.long_wait"));
        }
      }, 1000);
    } else if (!live && stepsTimer) {
      window.clearInterval(stepsTimer);
      stepsTimer = 0;
    }
  }

  function flushStream() {
    frame = 0;
    lastStreamRender = performance.now();
    const follow = isFollowing();
    const turn = appState.session.turns.at(-1);
    if (turn?.state !== "running") return;
    const row = document.getElementById(`turn-${turn.id}`);
    const answer = row?.querySelector<HTMLElement>(".answer");
    if (answer) syncAnswerBlocks(answer, turn, true, false, true);
    const status = row?.querySelector<HTMLElement>(".turn-status");
    if (status && turn.status?.key === "turn.waiting" && turn.answer) status.hidden = true;
    if (follow) revealLatest();
    else updateLatestButton();
  }

  function scheduleFeed() {
    if (frame || streamTimer) return;
    const elapsed = performance.now() - lastStreamRender;
    if (elapsed >= 60) {
      frame = requestAnimationFrame(flushStream);
    } else {
      streamTimer = window.setTimeout(() => {
        streamTimer = 0;
        frame = requestAnimationFrame(flushStream);
      }, 60 - elapsed);
    }
  }

  function onAssistantEvent(event: Event) {
    if (event.kind === "snapshot") {
      window.clearTimeout(streamTimer);
      streamTimer = 0;
      ctx.setSession(event.snapshot);
      return;
    }
    if (event.sequence <= appState.session.sequence || appState.session.active_id !== event.id) return;
    const turn = appState.session.turns.at(-1);
    if (!turn) return;
    appState.session.sequence = event.sequence;
    turn.answer += event.text;
    scheduleFeed();
  }

  // ---- Citation preview: one shared tooltip, a sibling of the feed, never inside the link.
  function findCitation(link: HTMLAnchorElement): Citation | undefined {
    const turn = appState.session.turns.find((entry) => entry.id === link.dataset.turn);
    return turn?.citations.find((source) => source.id === link.dataset.id);
  }

  function hideCard() {
    window.clearTimeout(cardTimer);
    const card = required("#cite-card");
    card.hidden = true;
    if (cardFor) {
      cardFor.classList.remove("is-active");
      cardFor.removeAttribute("aria-describedby");
    }
    cardFor = null;
  }

  function hideCardSoon() {
    window.clearTimeout(cardTimer);
    cardTimer = window.setTimeout(hideCard, 160);
  }

  function showCard(link: HTMLAnchorElement) {
    window.clearTimeout(cardTimer);
    if (cardFor === link) return;
    const source = findCitation(link);
    if (!source) return;
    hideCard();
    const card = required("#cite-card");
    const { host } = sourceHost(source.url);
    card.innerHTML = `<span class="cite-card-head">${favMarkup(source.url)}<span>${escape(host)}</span></span>
      <strong>${escape(source.title)}</strong>${source.snippet ? `<span class="cite-card-snippet">${escape(source.snippet)}</span>` : ""}`;
    card.hidden = false;
    const wrap = ctx.dom.feedWrap.getBoundingClientRect();
    const rect = link.getBoundingClientRect();
    const width = card.offsetWidth;
    const height = card.offsetHeight;
    const left = Math.max(12, Math.min(rect.left - wrap.left - 40, wrap.width - width - 12));
    const dockTop = ctx.dom.feedWrap.clientHeight - (parseFloat(getComputedStyle(ctx.dom.panelRoot).getPropertyValue("--dock-h")) || 0);
    const below = rect.bottom - wrap.top + 8;
    const top = below + height > dockTop && rect.top - wrap.top - height - 8 > 0 ? rect.top - wrap.top - height - 8 : below;
    card.style.left = `${Math.round(left)}px`;
    card.style.top = `${Math.round(top)}px`;
    link.classList.add("is-active");
    link.setAttribute("aria-describedby", "cite-card");
    cardFor = link;
  }

  function citationFrom(target: EventTarget | null) {
    return target instanceof Element ? target.closest<HTMLAnchorElement>("a.citation") : null;
  }

  function bind() {
    const pause = () => {
      if (!appState.session.active_id) return;
      pausedTurn = appState.session.active_id;
      updateLatestButton();
    };
    ctx.dom.feed.addEventListener("wheel", (event) => {
      if (!event.ctrlKey && event.deltaY < 0) pause();
    }, { passive: true });
    ctx.dom.feed.addEventListener("keydown", (event) => {
      if (["ArrowUp", "PageUp", "Home"].includes(event.key)) pause();
    });
    new ResizeObserver(reflowQuestions).observe(ctx.dom.feed);
    ctx.dom.feed.addEventListener("scroll", () => {
      updateLatestButton();
      if (cardFor) hideCard();
    });
    window.addEventListener("resize", () => {
      reserveRoom();
      hideCard();
      keepFeedFocusVisible();
    });
    ctx.dom.feed.addEventListener("click", (event) => {
      const target = (event.target as HTMLElement).closest<HTMLElement>("[data-feed]");
      if (!target) return;
      if (target.dataset.feed === "question") {
        target.setAttribute("aria-expanded", String(target.getAttribute("aria-expanded") !== "true"));
        syncQuestion(target.closest<HTMLElement>(".turn")!);
        target.scrollIntoView({ block: "nearest" });
        pause();
      }
      if (target.dataset.feed === "sources") {
        const open = target.getAttribute("aria-expanded") !== "true";
        target.setAttribute("aria-expanded", String(open));
        const panel = document.getElementById(target.getAttribute("aria-controls") ?? "");
        if (panel) panel.hidden = !open;
      }
      if (target.dataset.feed === "followup") {
        leaveReading();
        const text = target.textContent?.trim() ?? "";
        const field = ctx.dom.question;
        field.value = field.value.trim() ? `${field.value.replace(/\s+$/, "")}\n${text}` : text;
        field.focus();
        field.setSelectionRange(field.value.length, field.value.length);
        ctx.sizeQuestion();
        ctx.updateSend();
        ctx.updateNewChatButton();
        ctx.saveDraftSoon();
      }
    });
    const card = required("#cite-card");
    ctx.dom.feed.addEventListener("pointerover", (event) => {
      const link = citationFrom(event.target);
      if (link) showCard(link);
    });
    ctx.dom.feed.addEventListener("pointerout", (event) => {
      if (citationFrom(event.target) && !citationFrom(event.relatedTarget)) hideCardSoon();
    });
    ctx.dom.feed.addEventListener("focusin", (event) => {
      const link = citationFrom(event.target);
      if (link) showCard(link);
      else if (cardFor) hideCard();
    });
    ctx.dom.feed.addEventListener("focusout", (event) => {
      if (citationFrom(event.target) && !citationFrom(event.relatedTarget)) hideCardSoon();
    });
    card.addEventListener("pointerenter", () => window.clearTimeout(cardTimer));
    card.addEventListener("pointerleave", hideCardSoon);
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && cardFor) {
        event.preventDefault();
        event.stopPropagation();
        hideCard();
      }
    }, true);
  }

  return {
    isFollowing,
    toggleFollow,
    reflowQuestions,
    toggleReading,
    leaveReading,
    syncReadAloudButtons,
    renderFeed,
    onAssistantEvent,
    onDockResize,
    bind,
  };
}
