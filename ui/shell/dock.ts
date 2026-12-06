/**
 * The dock (banners, composer, footer) floats over the feed in a conversation and its height changes with
 * banners, chips and the dictation bar. Write the measured height to --dock-h on the panel so the feed's
 * bottom padding and scroll-padding keep the last line and any focused element clear of it (WCAG 2.4.11).
 */
export function observeDock(panel: HTMLElement, dock: HTMLElement, onHeight: (height: number) => void) {
  let last = -1;
  const write = () => {
    const height = Math.ceil(dock.getBoundingClientRect().height);
    if (height === last) return;
    last = height;
    panel.style.setProperty("--dock-h", `${height}px`);
    onHeight(height);
  };
  new ResizeObserver(write).observe(dock);
  write();
}
