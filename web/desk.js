// The browser's windows (#scope multi-window, PR 4): the `window` and
// `window-close` effects, and the `windows` / `monitors` / `window-moves` /
// `window-closed` input, as the desktop has them (crates/gay-desktop/src/desk.rs).
//
// A window shows one of the view's canvases, copied back from the GPU each
// frame (Renderer.canvasPixels) onto a 2D canvas of its own. It is either a
// popup (window.open, which browsers allow only just after a click or key) or,
// when popups are blocked or `?windows=desk` asks for it, a frame on the page
// itself: the "desk", where the page's viewport is the desktop. A page uses one
// of the two: the first window it opens decides.

export const MAIN = 'main';
export const MAX_WINDOWS = 16;

/** A `window` effect's value, checked as crates/gay-desktop/src/desk.rs `parse_window` does:
 *  `{id, canvas, xy, size, title, transparent, decorations, always-on-top,
 *  click-through, focus}`, or `{error}`. */
export function parseWindow(v) {
  if (v === null || typeof v !== 'object' || Array.isArray(v)) return { error: `window needs an id, not ${JSON.stringify(v)}` };
  if (typeof v.id !== 'string' || v.id === '') return { error: `window needs an id, not ${JSON.stringify(v)}` };
  const pair = (k) => {
    const p = v[k];
    if (p === undefined || p === null) return null;
    if (Array.isArray(p) && p.length === 2 && p.every((n) => typeof n === 'number' && Number.isFinite(n))) return [p[0], p[1]];
    throw new Error(`window ${k} needs [x y], not ${JSON.stringify(p)}`);
  };
  const flag = (k) => (typeof v[k] === 'boolean' ? v[k] : undefined);
  let xy, size;
  try {
    xy = pair('xy');
    size = pair('size');
  } catch (e) {
    return { error: e.message };
  }
  if (size && (size[0] < 1 || size[1] < 1)) return { error: `window size needs at least 1 x 1, not ${JSON.stringify(v.size)}` };
  return {
    id: v.id,
    canvas: typeof v.canvas === 'string' ? v.canvas : undefined,
    xy, size,
    title: typeof v.title === 'string' ? v.title : undefined,
    transparent: flag('transparent'),
    decorations: flag('decorations'),
    alwaysOnTop: flag('always-on-top'),
    clickThrough: flag('click-through'),
    focus: v.focus === true,
  };
}

/** Which kind of windows a page opens: `?windows=desk` or `?windows=popup`,
 *  otherwise popups when the browser lets the page open them. */
export function deskMode(search = globalThis.location?.search ?? '') {
  const m = new URLSearchParams(search).get('windows');
  return m === 'desk' || m === 'popup' ? m : 'auto';
}

const round = (n) => Math.round(n);
// A desk frame's title bar, in CSS pixels.
const BAR = 22;
// A new window with no size: as crates/gay-desktop/src/desk.rs opens one (its canvas's size, else this).
const SIZE = [320, 240];

/** The game's windows on a page. `game` is the engine.js Game: the desk reads
 *  its main canvas and renderer, and hands it mouse and key events. */
export class Desk {
  constructor(game, { mode = deskMode(), doc = globalThis.document, win = globalThis.window } = {}) {
    Object.assign(this, { game, doc, win });
    this.mode = mode;            // 'auto' until the first window opens, then 'popup' or 'desk'
    this.used = false;           // the game reads windows (config window-moves, or it opened one)
    this.windows = new Map();    // id -> window (see open())
    this.closed = [];            // ids the player closed, for the next update
    this.changed = false;        // something to wake a turn-based game for
    this.mouseIn = null;         // the window under the mouse: MAIN or an extra's id
    this.drag = null;            // a window-drag in progress: {w, dx, dy}
    this.top = 1000;             // the z-index of the frame raised last
    this.warned = new Set();
  }

  /** Keep a frame inside the page's viewport where it fits, as window
   *  managers keep windows on the screen. */
  clamp(w) {
    const bar = w.decorations ? BAR : 0;
    const vw = this.win.innerWidth ?? 0, vh = this.win.innerHeight ?? 0;
    const [x, y] = w.xy;
    w.xy = [Math.min(Math.max(x, 0), Math.max(0, vw - w.size[0])), Math.min(Math.max(y, bar), Math.max(bar, vh - w.size[1]))];
  }

  log(m) {
    if (this.warned.has(m)) return;
    this.warned.add(m);
    this.game.log(m);
  }

  /** A frame's `window` and `window-close` effects. */
  effect(fx) {
    if ('window-close' in fx) {
      this.used = true;
      const id = fx['window-close'];
      if (id === MAIN) this.game.log('window-close: the main window closes with a quit effect');
      else if (typeof id !== 'string') this.game.log(`window-close needs a window id, not ${JSON.stringify(id)}`);
      else if (this.windows.has(id)) { this.shut(this.windows.get(id)); this.changed = true; }
      return;
    }
    if (!('window' in fx)) return;
    this.used = true;
    const ask = parseWindow(fx.window);
    if (ask.error) { this.game.log(ask.error); return; }
    this.changed = true;
    if (ask.id === MAIN) {
      if (ask.canvas !== undefined) this.game.log('window: the main window shows the view, not a canvas');
      if (ask.xy || ask.size) this.log('window: the page places its own canvas; a browser game\'s main window stays where it is');
      if (ask.title !== undefined) this.doc.title = ask.title;
      return;
    }
    const w = this.windows.get(ask.id);
    if (w) { this.change(w, ask); return; }
    if (this.windows.size >= MAX_WINDOWS) { this.game.log(`window ${ask.id}: a game may open ${MAX_WINDOWS} windows at most`); return; }
    if (ask.canvas === undefined) { this.game.log(`window ${ask.id}: a new window needs the canvas it shows`); return; }
    this.open(ask);
  }

  open(ask) {
    const w = {
      id: ask.id, canvas: ask.canvas, title: ask.title ?? this.doc.title,
      transparent: !!ask.transparent, decorations: ask.decorations ?? true,
      alwaysOnTop: !!ask.alwaysOnTop, clickThrough: !!ask.clickThrough,
      size: ask.size ?? this.canvasSize(ask.canvas) ?? SIZE,
      xy: ask.xy, pending: false, popup: null, frame: null, view: null,
    };
    if (this.mode !== 'desk' && this.openPopup(w)) this.mode = 'popup';
    else {
      if (this.mode === 'popup') { this.game.log(`window ${ask.id}: the browser blocked the popup (popups open just after a click or key)`); return; }
      this.mode = 'desk';
      this.openFrame(w);
    }
    this.windows.set(w.id, w);
    if (ask.focus) this.focus(w);
  }

  /** The canvas's size in the view's last frame, or undefined. */
  canvasSize(name) {
    const c = (this.game.view ?? []).find?.((d) => d && typeof d === 'object' && d.canvas === name && Array.isArray(d.size));
    return c ? [c.size[0], c.size[1]] : undefined;
  }

  // Popups -----------------------------------------------------------------

  openPopup(w) {
    const n = this.windows.size + 1;
    const [x, y] = w.xy ?? [this.win.screenX + 40 * n, this.win.screenY + 40 * n];
    const feats = `popup,width=${round(w.size[0])},height=${round(w.size[1])},left=${round(x)},top=${round(y)}`;
    let p = null;
    try { p = this.win.open('', `gay-window-${w.id}-${Date.now()}`, feats); } catch { p = null; }
    if (!p) return false;
    w.popup = p;
    const d = p.document;
    d.title = w.title;
    d.body.style.cssText = `margin:0;overflow:hidden;background:${w.transparent ? 'transparent' : '#000'}`;
    const view = d.createElement('canvas');
    view.style.cssText = `display:block;width:100vw;height:100vh;image-rendering:auto;background:${w.transparent ? 'transparent' : '#000'}`;
    view.tabIndex = 0;
    d.body.appendChild(view);
    w.view = view;
    this.listen(w, view, p);
    // Where the inside starts, relative to screenX/screenY: known once it shows.
    w.inset = null;
    return true;
  }

  popupInset(w) {
    const p = w.popup;
    const dx = Math.max(0, (p.outerWidth - p.innerWidth) / 2);
    const dy = Math.max(0, p.outerHeight - p.innerHeight - dx);
    return [dx, dy];
  }

  // Desk frames ------------------------------------------------------------

  openFrame(w) {
    const d = this.doc;
    const frame = d.createElement('div');
    frame.className = 'gay-window';
    frame.dataset.window = w.id;
    const bar = d.createElement('div');
    bar.className = 'gay-window-bar';
    bar.style.cssText = `height:${BAR}px;display:flex;align-items:center;gap:6px;padding:0 4px 0 8px;` +
      'background:#2b2d33;color:#ddd;font:12px system-ui,sans-serif;cursor:move;user-select:none';
    const name = d.createElement('span');
    name.style.cssText = 'flex:1;overflow:hidden;white-space:nowrap;text-overflow:ellipsis';
    const close = d.createElement('button');
    close.textContent = '×';
    close.title = 'Close';
    close.style.cssText = 'border:0;background:none;color:inherit;font:16px/1 system-ui;cursor:pointer;padding:0 4px';
    bar.append(name, close);
    const view = d.createElement('canvas');
    view.tabIndex = 0;
    // The page's own canvas rules (a black background, a largest size)
    // are for its game canvas, not these.
    view.style.cssText = 'display:block;outline:none;max-width:none;max-height:none;border:0;image-rendering:auto';
    frame.append(bar, view);
    Object.assign(w, { frame, bar, name, view });
    // Placed beside the main canvas, a little down and right per window.
    if (!w.xy) {
      const r = this.game.canvas.getBoundingClientRect();
      const n = this.windows.size + 1;
      w.xy = [r.left + 24 * n, r.top + 24 * n + BAR];
    }
    this.clamp(w);
    this.style(w);
    d.body.appendChild(frame);
    // Dragging the title bar moves the frame; the button closes it.
    bar.addEventListener('mousedown', (e) => {
      if (e.target === close || e.button !== 0) return;
      this.raise(w);
      this.startDrag(w, e);
      e.preventDefault();
    });
    close.addEventListener('click', () => this.playerClosed(w));
    view.addEventListener('mousedown', () => this.raise(w));
    this.listen(w, view, this.win);
  }

  /** A frame's place, size and looks from `w`. */
  style(w) {
    const bar = w.decorations ? BAR : 0;
    const [x, y] = w.xy;
    const [sw, sh] = w.size;
    w.frame.style.cssText = `position:fixed;left:${x}px;top:${y - bar}px;width:${sw}px;height:${sh + bar}px;` +
      `z-index:${w.alwaysOnTop ? 2e9 : (w.z ??= ++this.top)};` +
      `box-shadow:${w.decorations ? '0 4px 16px #0008' : 'none'};` +
      `background:${w.transparent ? 'transparent' : '#000'};pointer-events:${w.clickThrough ? 'none' : 'auto'}`;
    w.bar.style.display = w.decorations ? 'flex' : 'none';
    w.name.textContent = w.title;
    w.view.style.width = `${sw}px`;
    w.view.style.height = `${sh}px`;
    w.view.style.background = w.transparent ? 'transparent' : '#000';
  }

  raise(w) {
    if (!w.frame || w.alwaysOnTop) return;
    w.z = ++this.top;
    w.frame.style.zIndex = w.z;
  }

  startDrag(w, e) {
    const [x, y] = w.xy;
    this.drag = { w, dx: e.clientX - x, dy: e.clientY - y };
    const move = (ev) => {
      if (!this.drag) return;
      w.xy = [ev.clientX - this.drag.dx, ev.clientY - this.drag.dy];
      this.clamp(w);
      this.style(w);
      this.changed = true;
    };
    const up = () => {
      this.drag = null;
      this.doc.removeEventListener('mousemove', move, true);
      this.doc.removeEventListener('mouseup', up, true);
    };
    this.doc.addEventListener('mousemove', move, true);
    this.doc.addEventListener('mouseup', up, true);
  }

  // Both kinds -------------------------------------------------------------

  /** Mouse and key events from a window's canvas to the game. */
  listen(w, view, scope) {
    const g = this.game;
    const over = (e, down) => {
      if (this.mouseIn !== w.id) g.input?.mouseLeft();   // from another window, whose pixels are others
      this.mouseIn = w.id;
      g.mouseMove(e, down, this.target(w));
    };
    view.addEventListener('mousemove', (e) => over(e));
    view.addEventListener('mousedown', (e) => { view.focus(); over(e, true); e.preventDefault(); });
    view.addEventListener('mouseup', (e) => over(e, false));
    view.addEventListener('mouseleave', () => { if (this.mouseIn === w.id) this.mouseIn = null; g.input?.mouseLeft(); });
    view.addEventListener('wheel', (e) => { if (g.wheel(e)) e.preventDefault(); }, { passive: false });
    view.addEventListener('contextmenu', (e) => e.preventDefault());
    view.addEventListener('focus', () => { this.changed = true; });
    view.addEventListener('blur', () => { this.changed = true; g.releaseAll(); });
    // A frame's keys: its canvas has the focus. A popup's: its whole page.
    const keysAt = scope === this.win ? view : scope;
    keysAt.addEventListener('keydown', (e) => { if (!e.isComposing && g.keyDown(e)) e.preventDefault(); });
    keysAt.addEventListener('keyup', (e) => { if (!e.isComposing && g.keyUp(e)) e.preventDefault(); });
    if (scope !== this.win) {
      scope.addEventListener('mouseup', (e) => { if (e.target !== view) g.mouseMove(e, false, this.target(w)); });
      scope.addEventListener('blur', () => { this.changed = true; g.releaseAll(); });
      scope.addEventListener('focus', () => { this.changed = true; });
      scope.addEventListener('resize', () => { this.changed = true; });
    }
  }

  /** Where mouse events over a window land: its canvas's pixels. */
  target(w) {
    return { id: w.id, el: w.view, width: w.px?.[0] ?? w.size[0], height: w.px?.[1] ?? w.size[1] };
  }

  focus(w) {
    if (w.popup) w.popup.focus();
    else { this.raise(w); w.view.focus(); }
  }

  /** Change an open window: canvas, place, size, title, looks. */
  change(w, ask) {
    if (ask.canvas !== undefined) w.canvas = ask.canvas;
    if (ask.transparent !== undefined && ask.transparent !== w.transparent) this.game.log(`window ${w.id}: transparent is set when a window opens`);
    if (ask.title !== undefined) w.title = ask.title;
    for (const k of ['decorations', 'alwaysOnTop', 'clickThrough']) if (ask[k] !== undefined) w[k] = ask[k];
    if (w.popup) {
      const p = w.popup;
      if (ask.title !== undefined) p.document.title = ask.title;
      const [dx, dy] = this.popupInset(w);
      if (ask.xy) p.moveTo(round(ask.xy[0] - dx), round(ask.xy[1] - dy));
      if (ask.size) p.resizeTo(round(ask.size[0] + p.outerWidth - p.innerWidth), round(ask.size[1] + p.outerHeight - p.innerHeight));
      if (ask.decorations !== undefined || ask.alwaysOnTop || ask.clickThrough) this.log('window: popups keep the browser\'s frame and stacking');
    } else {
      if (ask.xy) w.xy = ask.xy;
      if (ask.size) w.size = ask.size;
      this.clamp(w);
      this.style(w);
    }
    if (ask.focus) this.focus(w);
  }

  shut(w) {
    this.windows.delete(w.id);
    if (this.mouseIn === w.id) this.mouseIn = null;
    if (this.drag?.w === w) this.drag = null;
    if (w.popup && !w.popup.closed) w.popup.close();
    w.frame?.remove();
  }

  /** The player closed a window: it goes, and the next update hears. */
  playerClosed(w) {
    this.shut(w);
    this.closed.push(w.id);
    this.changed = true;
  }

  /** The `window-drag` effect: the window under the mouse (or the one named)
   *  follows it until the button comes up (a frame; a popup can't be dragged
   *  by the page). `e` is the last mouse event. */
  dragUnderMouse(e, name) {
    const w = this.windows.get(typeof name === 'string' ? name : this.mouseIn);
    if (!w?.frame || !e?.buttons) return;
    this.raise(w);
    this.startDrag(w, e);
  }

  /** Each frame after drawing: copy each window's canvas onto it, and notice
   *  popups the player closed. */
  present(renderer) {
    for (const w of [...this.windows.values()]) {
      if (w.popup?.closed) { this.playerClosed(w); continue; }
      if (w.busy || !renderer?.canvasPixels) continue;
      w.busy = true;
      renderer.canvasPixels(w.canvas).then((px) => {
        w.busy = false;
        if (!this.windows.has(w.id)) return;
        const v = w.view;
        if (v.width !== px.width || v.height !== px.height) { v.width = px.width; v.height = px.height; }
        w.px = [px.width, px.height];
        const ctx = v.getContext('2d');
        const Img = (w.popup ?? this.win).ImageData ?? ImageData;
        ctx.putImageData(new Img(px.data, px.width, px.height), 0, 0);
        w.missing = false;
      }, (e) => {
        w.busy = false;
        if (!w.missing) this.game.log(`window ${w.id}: ${e?.message ?? e}`);
        w.missing = true;
      });
    }
  }

  /** The main canvas's place on the desktop: the page's viewport on the desk,
   *  the screen with popups. */
  mainBox() {
    const r = this.game.canvas.getBoundingClientRect();
    const size = [r.width, r.height];
    if (this.mode !== 'popup') return { xy: [r.left, r.top], size };
    const win = this.win;
    const dx = Math.max(0, (win.outerWidth - win.innerWidth) / 2);
    const dy = Math.max(0, win.outerHeight - win.innerHeight - dx);
    return { xy: [win.screenX + dx + r.left, win.screenY + dy + r.top], size };
  }

  about(w) {
    if (w.popup) {
      const p = w.popup, [dx, dy] = this.popupInset(w);
      return { xy: [round(p.screenX + dx), round(p.screenY + dy)], size: [round(p.innerWidth), round(p.innerHeight)], focused: p.document.hasFocus() };
    }
    return { xy: w.xy.map(round), size: w.size.map(round), focused: this.doc.activeElement === w.view };
  }

  /** The update's window keys (as crates/gay-desktop/src/desk.rs `input`), or null while the
   *  game uses none. Clears the closed list. */
  input() {
    if (!this.used) return null;
    const m = this.mainBox();
    const windows = {
      [MAIN]: { xy: m.xy.map(round), size: m.size.map(round), focused: this.doc.activeElement === this.game.canvas && this.doc.hasFocus() },
    };
    for (const w of this.windows.values()) windows[w.id] = { ...this.about(w), canvas: w.canvas };
    const s = this.win.screen ?? {};
    const scale = this.win.devicePixelRatio ?? 1;
    const box = this.mode === 'popup'
      ? [s.availLeft ?? 0, s.availTop ?? 0, s.width ?? 0, s.height ?? 0]
      : [0, 0, this.win.innerWidth ?? 0, this.win.innerHeight ?? 0];
    const monitors = [{ xy: box.slice(0, 2).map(round), size: box.slice(2).map(round), scale, primary: true }];
    const out = { windows, monitors, 'window-moves': true };
    if (this.closed.length) { out['window-closed'] = this.closed; this.closed = []; }
    this.changed = false;
    return out;
  }

  /** The page is going: close the popups with it. */
  closeAll() {
    for (const w of [...this.windows.values()]) this.shut(w);
  }
}
