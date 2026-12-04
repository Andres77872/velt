/**
 * CSP-safe HiDPI <canvas> 2D audio visualizer fed by 12-byte binary frames
 * from Tauri v2 `Channel<ArrayBuffer>`:
 *   byte 0: source (0 = silence, 1 = mic, 2 = tts)
 *   byte 1: vad_active (0 | 1)
 *   byte 2: rms (0..255)
 *   byte 3: peak (0..255)
 *   bytes 4..12: 8 sub-band energy bars (0..255)
 */

export type VisualizerStyle = "bars" | "meter";

export class AudioVisualizer {
  private levels = new Float32Array(16);
  private target = new Float32Array(16);
  private rms = 0;
  private vad = false;
  private raf = 0;
  private lastReducedDraw = 0;
  private running = false;

  constructor(
    private canvas: HTMLCanvasElement,
    private variant: VisualizerStyle = "bars",
  ) {}

  start() {
    if (this.running) return;
    this.running = true;
    this.schedule();
  }

  stop() {
    this.running = false;
    if (this.raf) {
      cancelAnimationFrame(this.raf);
      this.raf = 0;
    }
    this.levels.fill(0);
    this.target.fill(0);
    this.rms = 0;
    this.vad = false;
    this.draw();
  }

  pushFrame(payload: ArrayBuffer | Uint8Array | number[]) {
    const bytes = payload instanceof Uint8Array
      ? payload
      : payload instanceof ArrayBuffer
        ? new Uint8Array(payload)
        : new Uint8Array(payload);
    if (bytes.length < 12) return;
    this.vad = bytes[1] !== 0;
    this.rms = bytes[2] / 255;
    // Mirror 8 bands into 16 symmetric center-out bars for balanced voice visual
    for (let i = 0; i < 8; i += 1) {
      const v = bytes[4 + i] / 255;
      this.target[7 - i] = v;
      this.target[8 + i] = v;
    }
  }

  private schedule() {
    if (!this.running) return;
    this.raf = requestAnimationFrame((now) => {
      this.raf = 0;
      if (!this.running || !this.canvas.isConnected) return;
      const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      if (!reduced || now - this.lastReducedDraw >= 220) {
        this.lastReducedDraw = now;
        for (let i = 0; i < this.levels.length; i += 1) {
          const next = this.target[i];
          const cur = this.levels[i];
          this.levels[i] = next > cur ? cur + (next - cur) * 0.45 : cur * 0.82;
        }
        this.draw();
      }
      this.schedule();
    });
  }

  private draw() {
    const rect = this.canvas.getBoundingClientRect();
    if (rect.width < 4 || rect.height < 4) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const width = Math.round(rect.width * dpr);
    const height = Math.round(rect.height * dpr);
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
    }
    const ctx = this.canvas.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, width, height);

    const style = getComputedStyle(this.canvas);
    const activeColor = style.color || "#a6c4ff";
    const trackColor = style.borderColor || "#364358";

    if (this.variant === "meter") {
      const pad = 2 * dpr;
      const innerW = Math.max(0, width - pad * 2);
      const innerH = Math.max(2 * dpr, height - pad * 2);
      const radius = innerH / 2;
      ctx.fillStyle = trackColor;
      roundRect(ctx, pad, pad, innerW, innerH, radius);
      ctx.fill();

      const fillW = Math.max(this.rms > 0.02 ? innerH : 0, innerW * Math.min(1, this.rms));
      if (fillW > 0) {
        ctx.fillStyle = activeColor;
        roundRect(ctx, pad, pad, fillW, innerH, radius);
        ctx.fill();
      }
      return;
    }

    // Symmetric bars
    const count = this.levels.length;
    const gap = Math.max(2 * dpr, width * 0.02);
    const barW = Math.max(2 * dpr, (width - gap * (count - 1)) / count);
    const midY = height / 2;
    const minH = Math.max(3 * dpr, height * 0.14);
    const maxH = height - 2 * dpr;

    for (let i = 0; i < count; i += 1) {
      const energy = this.levels[i];
      const h = Math.max(minH, minH + (maxH - minH) * energy);
      const x = i * (barW + gap);
      const y = midY - h / 2;
      ctx.globalAlpha = energy > 0.08 || this.vad ? 1 : 0.42;
      ctx.fillStyle = activeColor;
      roundRect(ctx, x, y, barW, h, barW / 2);
      ctx.fill();
    }
    ctx.globalAlpha = 1;
  }
}

function roundRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const rad = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + rad, y);
  ctx.arcTo(x + w, y, x + w, y + h, rad);
  ctx.arcTo(x + w, y + h, x, y + h, rad);
  ctx.arcTo(x, y + h, x, y, rad);
  ctx.arcTo(x, y, x + w, y, rad);
  ctx.closePath();
}
