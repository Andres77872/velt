import { escape, icon, required } from "../lib/dom";
import { messageText, t } from "../lib/i18n";
import { syncAnswerBlocks } from "../lib/markdown";
import {
  appState, CONNECTION_ERROR_KEYS, currentProfile, ROUTE_ERROR_KEYS, SKILL_ERROR_KEYS, TOOLS_ERROR_KEYS,
} from "../state/store";
import type { Event, Turn } from "../types";
import type { AppContext } from "./context";

function recoveryButtonMarkup(turn: Turn): string {
  const key = turn.status?.key;
  if (!key) return "";
  if (CONNECTION_ERROR_KEYS.has(key)) {
    return `<button type="button" class="quiet" data-action="recover-connection">${escape(t("app.edit_connection"))}</button>`;
  }
  if (TOOLS_ERROR_KEYS.has(key)) {
    return `<button type="button" class="quiet" data-action="recover-tools">${escape(t("app.open_tools"))}</button>`;
  }
  if (SKILL_ERROR_KEYS.has(key)) {
    return `<button type="button" class="quiet" data-action="recover-skills">${escape(t("app.open_skills"))}</button>`;
  }
  if (ROUTE_ERROR_KEYS.has(key)) {
    return `<button type="button" class="quiet" data-action="new">${escape(t("app.new_chat"))}</button>`;
  }
  return "";
}

function createTurnShell(turn: Turn): HTMLElement {
  const article = document.createElement("article");
  article.className = "turn";
  article.id = `turn-${turn.id}`;
  article.setAttribute("aria-labelledby", `question-${turn.id}`);
  article.innerHTML = `
    <div class="user-message">
      <div class="question-text" id="question-${escape(turn.id)}">${escape(turn.question)}</div>
      ${turn.attachments.length || turn.skill ? `<div class="sent-context">${turn.attachments.map((name) =>
        `<span>${icon("paperclip")}${escape(name)}</span>`).join("")}${turn.skill ?
          `<span${turn.skill_revision ? ` title="${escape(turn.skill_revision)}"` : ""}>${icon("book-open")}${escape(turn.skill)}</span>` : ""}</div>` : ""}
    </div>
    <div class="reply" role="group" aria-label="${escape(t("app.answer"))}">
      <div class="answer"></div>
      <div class="turn-feedback-slot"></div>
      <div class="sources-slot"></div>
      <div class="reply-actions"></div>
    </div>`;
  return article;
}

export function createFeed(ctx: AppContext) {
  let frame = 0;
  let lastStreamRender = 0;
  let streamTimer = 0;

  function scrollDistance() {
    return ctx.dom.feed.scrollHeight - ctx.dom.feed.scrollTop - ctx.dom.feed.clientHeight;
  }

  function isFollowing() {
    return scrollDistance() < 44;
  }

  function updateLatestButton() {
    const latest = required("#latest");
    if (!appState.session.turns.length) {
      latest.hidden = true;
      return;
    }
    const distance = scrollDistance();
    if (distance > 64) latest.hidden = false;
    else if (distance < 32) latest.hidden = true;
  }

  function revealLatest() {
    ctx.dom.feed.scrollTop = ctx.dom.feed.scrollHeight;
    required("#latest").hidden = true;
  }

  function syncReadAloudButtons() {
    const { voice } = appState;
    for (const row of ctx.dom.feed.querySelectorAll<HTMLElement>(".turn")) {
      const turnId = row.id.replace(/^turn-/, "");
      const listenBtn = row.querySelector<HTMLButtonElement>('[data-action="listen"]');
      const pauseBtn = row.querySelector<HTMLButtonElement>('[data-action="listen-pause"]');
      if (!listenBtn) continue;
      const isActive = voice.mode === "read_aloud" && voice.turn_id === turnId;
      if (!isActive) {
        listenBtn.setAttribute("aria-pressed", "false");
        listenBtn.removeAttribute("aria-busy");
        listenBtn.innerHTML = `${icon("volume-2")}<span>${escape(t("voice.listen"))}</span>`;
        if (pauseBtn) pauseBtn.hidden = true;
      } else if (voice.phase === "loading") {
        listenBtn.setAttribute("aria-pressed", "true");
        listenBtn.setAttribute("aria-busy", "true");
        listenBtn.innerHTML = `${icon("loader-circle")}<span>${escape(t("voice.loading"))}</span>`;
        if (pauseBtn) pauseBtn.hidden = true;
      } else {
        listenBtn.setAttribute("aria-pressed", "true");
        listenBtn.removeAttribute("aria-busy");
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

  function patchTurn(article: HTMLElement, turn: Turn, last: boolean, relabel: boolean) {
    const prevState = article.dataset.state;
    if (!relabel && prevState === "complete" && turn.state === "complete") {
      const recovery = article.querySelector<HTMLElement>(".recovery-actions");
      if (recovery) recovery.hidden = !last;
      return;
    }
    article.dataset.state = turn.state;
    required(".reply", article).setAttribute("aria-label", t("app.answer"));

    const answer = required(".answer", article);
    syncAnswerBlocks(answer, turn, turn.state === "running", relabel);

    const feedbackSlot = required(".turn-feedback-slot", article);
    const failed = turn.state === "failed";
    const recoverable = failed || turn.state === "stopped";
    const feedbackMarkup = turn.status ? `<div class="turn-feedback${failed ? " failure" : ""}">
      <div class="turn-status"${turn.state === "running" && turn.status.key === "turn.waiting" && turn.answer ? " hidden" : ""}>
        ${failed ? icon("circle-alert") : turn.state === "running" ? '<span class="pulse" aria-hidden="true"></span>' : ""}
        <span>${escape(messageText(turn.status))}</span>
      </div>
      ${recoverable ? `<div class="recovery-actions"${last ? "" : " hidden"}>
        <button type="button" class="secondary" data-action="retry">${icon("rotate-ccw")}${escape(t("app.retry"))}</button>
        ${turn.search_service ? `<button type="button" class="quiet" data-action="retry-no-search">${escape(t("app.answer_without_search"))}</button>` : ""}
        ${recoveryButtonMarkup(turn)}
      </div>` : ""}
    </div>` : "";
    if (feedbackSlot.dataset.markup !== feedbackMarkup) {
      feedbackSlot.innerHTML = feedbackMarkup;
      feedbackSlot.dataset.markup = feedbackMarkup;
    }

    const sourcesSlot = required(".sources-slot", article);
    const sourcesKey = `${turn.search_service ?? ""}|${turn.citations.map((s) => `${s.id}:${s.title}:${s.url}`).join(";")}|${relabel ? Date.now() : ""}`;
    if (sourcesSlot.dataset.key !== sourcesKey) {
      const wasOpen = Boolean(sourcesSlot.querySelector("details.sources[open]"));
      sourcesSlot.innerHTML = turn.citations.length ? `<details class="sources"${wasOpen ? " open" : ""}><summary>
        ${escape(turn.search_service ? t("app.sources_from", { provider: turn.search_service }) : t("app.sources"))} (${turn.citations.length})
        </summary><ul class="source-list">
        ${turn.citations.map((source) =>
          `<li><a href="${escape(source.url)}" data-action="citation" data-turn="${escape(turn.id)}" data-id="${escape(source.id)}">
            <span>${escape(source.id)}</span> ${escape(source.title)}${icon("external-link")}</a></li>`).join("")}</ul></details>` : "";
      sourcesSlot.dataset.key = sourcesKey;
    }

    const actionsSlot = required(".reply-actions", article);
    const showCopy = Boolean(turn.answer && turn.state !== "running");
    const existingCopy = actionsSlot.querySelector<HTMLButtonElement>('[data-action="copy"]');
    if (showCopy && (!existingCopy || relabel)) {
      actionsSlot.innerHTML = `<button type="button" class="quiet" data-action="copy" data-id="${escape(turn.id)}">${icon("copy")}<span>${escape(t("app.copy"))}</span></button>
        <button type="button" class="quiet" data-action="listen" data-id="${escape(turn.id)}" aria-pressed="false">${icon("volume-2")}<span>${escape(t("voice.listen"))}</span></button>
        <button type="button" class="quiet listen-pause" data-action="listen-pause" data-id="${escape(turn.id)}" aria-label="${escape(t("voice.pause"))}" hidden>${icon("pause")}</button>`;
      syncReadAloudButtons();
    } else if (!showCopy && existingCopy) {
      actionsSlot.replaceChildren();
    }
  }

  function renderFeed(follow = isFollowing(), relabel = false) {
    const top = ctx.dom.feed.scrollTop;
    const empty = appState.session.turns.length === 0;
    const ready = Boolean(currentProfile());
    ctx.dom.panelRoot.classList.toggle("ready", empty && (ready || !appState.bootstrapped));
    required("#setup").hidden = !appState.bootstrapped || !empty || ready;
    ctx.dom.feedWrap.hidden = empty;
    if (empty) {
      ctx.dom.feed.replaceChildren();
      required("#latest").hidden = true;
      return;
    }
    const ids = new Set(appState.session.turns.map((turn) => `turn-${turn.id}`));
    for (const row of [...ctx.dom.feed.children]) if (!ids.has(row.id)) row.remove();
    for (const turn of appState.session.turns) {
      let row = document.getElementById(`turn-${turn.id}`);
      const last = turn === appState.session.turns.at(-1);
      if (!row) {
        row = createTurnShell(turn);
        ctx.dom.feed.append(row);
      }
      patchTurn(row, turn, last, relabel);
    }
    if (follow) revealLatest();
    else {
      ctx.dom.feed.scrollTop = top;
      updateLatestButton();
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
    if (answer) syncAnswerBlocks(answer, turn, true);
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

  function bind() {
    ctx.dom.feed.addEventListener("scroll", updateLatestButton);
  }

  return {
    isFollowing,
    revealLatest,
    syncReadAloudButtons,
    renderFeed,
    onAssistantEvent,
    bind,
  };
}
