import { appState } from "../state/store";

/**
 * Whether hiding the panel now would lose something or take it out of sight: a question, an
 * attachment or a skill not sent yet, an open menu or dialog, an answer on its way, dictation, a call
 * or an answer being read aloud. Losing focus hides the panel only when none of this is true.
 * Hiding it on purpose (`Esc`, the close button, the global shortcut) does not ask.
 */
export function hasWorkInView(question: string): boolean {
  const { session, voice } = appState;
  return Boolean(
    question.trim()
    || session.attachments.length
    || appState.chosenSkill
    || appState.popup
    || session.active_id
    || appState.pending
    || appState.importingPaste
    || appState.startingVoiceCall
    || appState.dictationSession
    || voice.mode !== "idle"
    || document.querySelector("dialog[open]"),
  );
}

/**
 * Short grace window (< Rust's 160 ms BLUR_HIDE_DELAY) between mouseup/dragend and native focus
 * returning so an in-flight blur-hide from during a drag never fires, while a brand-new focus loss
 * right after the drag still hides normally.
 */
const DRAG_BLUR_GRACE_MS = 140;

/** Minimum age before an idle pointer-move event (buttons === 0) can clear an active drag flag. */
const POINTER_IDLE_CLEAR_MIN_MS = 150;

const CLICKABLE_TAGS = new Set([
  "A",
  "BUTTON",
  "INPUT",
  "SELECT",
  "TEXTAREA",
  "LABEL",
  "SUMMARY",
]);

const INTERACTIVE_ROLES = new Set([
  "button",
  "link",
  "menuitem",
  "tab",
  "checkbox",
  "radio",
  "switch",
  "option",
]);

function isClickableElement(el: HTMLElement): boolean {
  const contentEditable = el.getAttribute("contenteditable");
  const tabIndex = el.getAttribute("tabindex");
  const role = el.getAttribute("role");
  return CLICKABLE_TAGS.has(el.tagName)
    || (contentEditable !== null && contentEditable !== "false")
    || (tabIndex !== null && tabIndex !== "-1")
    || (role !== null && INTERACTIVE_ROLES.has(role));
}

/** Mirrors Tauri's built-in `data-tauri-drag-region` hit test so we know when a mousedown starts a window drag. */
export function isTauriDragRegion(composedPath: EventTarget[]): boolean {
  for (const node of composedPath) {
    if (!(node instanceof HTMLElement)) continue;
    const attr = node.getAttribute("data-tauri-drag-region");
    if (isClickableElement(node) && attr === null) return false;
    if (attr === null) continue;
    if (attr === "false") return false;
    if (attr === "deep") return true;
    if (attr === "" || attr === "true") return node === composedPath[0];
  }
  return false;
}

/**
 * Tracks transient interactions that temporarily blur the window (native `<select>` popups on
 * WebKitGTK, `data-tauri-drag-region` window moves, OS file drag-and-drop, and internal DOM drags)
 * so auto-hide on focus loss does not dismiss Velt mid-interaction.
 */
export function createBlurGuard() {
  let selectPopupOpen = false;
  let windowDragActive = false;
  let windowDragStartedAt = 0;
  let internalDragActive = false;
  let internalDragStartedAt = 0;
  let fileDropHoverActive = false;
  let dropAttachDepth = 0;
  let lastDragEndedAt = 0;

  function endWindowDrag() {
    if (!windowDragActive) return;
    windowDragActive = false;
    lastDragEndedAt = performance.now();
  }

  function endInternalDrag() {
    if (!internalDragActive) return;
    internalDragActive = false;
    lastDragEndedAt = performance.now();
  }

  function onWindowFocused() {
    selectPopupOpen = false;
    windowDragActive = false;
    internalDragActive = false;
    if (dropAttachDepth === 0) {
      lastDragEndedAt = 0;
    }
  }

  function bind() {
    // Capture phase runs before Tauri's bubble-phase `drag.js` intercepts mousedown and calls start_dragging.
    // Note: do NOT clear `windowDragActive` on `pointercancel`, because WebKitGTK fires `pointercancel`
    // immediately when GTK's `begin_move_drag` hands the pointer grab to the compositor.
    document.addEventListener("mousedown", (event) => {
      if (event.button === 0 && event.detail === 1 && isTauriDragRegion(event.composedPath())) {
        windowDragActive = true;
        windowDragStartedAt = performance.now();
      }
    }, true);

    document.addEventListener("pointerdown", (event) => {
      selectPopupOpen = event.target instanceof HTMLSelectElement;
    }, true);

    document.addEventListener("keydown", (event) => {
      if (
        event.target instanceof HTMLSelectElement
        && (event.key === " " || event.key === "Enter" || event.key === "ArrowDown" || event.key === "ArrowUp")
      ) {
        selectPopupOpen = true;
      } else if (event.key === "Escape") {
        selectPopupOpen = false;
        endWindowDrag();
        endInternalDrag();
      }
    }, true);

    document.addEventListener("change", (event) => {
      if (event.target instanceof HTMLSelectElement) selectPopupOpen = false;
    }, true);

    document.addEventListener("focusout", (event) => {
      if (event.target instanceof HTMLSelectElement) selectPopupOpen = false;
    }, true);

    document.addEventListener("dragstart", () => {
      internalDragActive = true;
      internalDragStartedAt = performance.now();
    }, true);

    const onDomDragOver = () => {
      lastDragEndedAt = performance.now();
    };
    document.addEventListener("dragenter", onDomDragOver, true);
    document.addEventListener("dragover", onDomDragOver, true);
    document.addEventListener("dragend", endInternalDrag, true);
    document.addEventListener("drop", () => {
      internalDragActive = false;
      lastDragEndedAt = performance.now();
    }, true);

    window.addEventListener("mouseup", endWindowDrag, true);
    window.addEventListener("pointerup", endWindowDrag, true);

    const onPointerIdle = (event: MouseEvent) => {
      if (event.buttons !== 0) return;
      const now = performance.now();
      if (windowDragActive && now - windowDragStartedAt >= POINTER_IDLE_CLEAR_MIN_MS) {
        endWindowDrag();
      }
      if (internalDragActive && now - internalDragStartedAt >= POINTER_IDLE_CLEAR_MIN_MS) {
        endInternalDrag();
      }
    };
    window.addEventListener("mousemove", onPointerIdle, true);
    window.addEventListener("pointermove", onPointerIdle, true);

    window.addEventListener("focus", onWindowFocused);
  }

  function setFileDropHover(active: boolean) {
    if (fileDropHoverActive && !active) {
      lastDragEndedAt = performance.now();
    }
    fileDropHoverActive = active;
  }

  function beginDropAttach() {
    fileDropHoverActive = false;
    dropAttachDepth += 1;
    lastDragEndedAt = performance.now();
  }

  function endDropAttach() {
    dropAttachDepth = Math.max(0, dropAttachDepth - 1);
    lastDragEndedAt = performance.now();
  }

  function reset(clearGrace: boolean) {
    selectPopupOpen = false;
    windowDragActive = false;
    internalDragActive = false;
    fileDropHoverActive = false;
    if (clearGrace) {
      dropAttachDepth = 0;
      lastDragEndedAt = 0;
    }
  }

  function isInteractionActive(now = performance.now()): boolean {
    if (
      selectPopupOpen
      || windowDragActive
      || internalDragActive
      || fileDropHoverActive
      || dropAttachDepth > 0
    ) {
      return true;
    }
    return lastDragEndedAt > 0 && now - lastDragEndedAt < DRAG_BLUR_GRACE_MS;
  }

  return {
    bind,
    onWindowFocused,
    setFileDropHover,
    beginDropAttach,
    endDropAttach,
    reset,
    isInteractionActive,
  };
}
