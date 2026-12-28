// What the page does for a game's effects. Which effect is which, and what is
// wrong with one, the engine says (crates/gay-shell/src/effects.rs); it names the
// function here that carries it out (web/engine/src/shell.rs `page`), and
// web/effects.test.mjs holds the two lists together. Each gets the CoreGame
// and the effect. A hosted game (`headless`) reaches only some of them.
import { hostMeshEffect } from './host-meshes.js';

/** @type {Record<string, (g: any, fx: any) => void>} */
export const PAGE_EFFECTS = {
  // Catching up plays no one-shots from the past (voices still follow); a
  // muted hosted game plays nothing. A sound's `at` counts from the nominal
  // time of the tick that made it.
  audio(g, fx) {
    const rate = g.config['tick-rate'];
    g.audio.effect(fx, g.quiet, !!g.muted, rate ? g.tick / rate : undefined);
  },
  log(g, fx) {
    const t = text(fx.log);
    g.log(t);
    g.onLogEffect?.(t);   // web/remote.js
  },
  cmdReply(g, fx) {
    if (!g.cmdSent) return;
    g.cmdSent = false;
    g.cmds.shift()?.resolve(fx['cmd-reply']);
  },
  schedule(g, fx) { g.schedule(fx); },
  mesh(g, fx) {
    if (g.headless) hostMeshEffect(g, fx);
    else g.renderer?.meshEffect(JSON.stringify(fx));
  },
  source(g, fx) { g.sourceEffect(fx); },
  video(g, fx) { g.videoEffect(fx); },
  notify(g, fx) { g.notifyEffect(fx); },
  // A hosted game's messages wait for its host (host.js reads `toHost`).
  toHost(g, fx) {
    if (g.headless) (g.toHost ??= []).push(fx['to-host']);
    else g.onToHost?.(fx['to-host']);
  },
  game(g, fx) { g.gameFx.push(fx); },
  packForget(g, fx) { g.keptGames.forget(fx['pack-forget']); },
  imageDrop(g, fx) { g.renderer?.dropImage(fx['image-drop']); },
  fontFallback(g, fx) { g.setFontFallback(fx['font-fallback']); },
  title(g, fx) { document.title = fx.title; },
  windows(g, fx) { g.desk?.effect(fx); },
  windowDrag(g, fx) { g.desk?.dragUnderMouse(g.lastMouse, fx['window-drag']); },
  fullscreen(g, fx) { g.setFullscreen(fx.fullscreen); },
  copy(g, fx) { navigator.clipboard?.writeText(text(fx.copy)).catch((e) => g.log(`copy: ${e.message}`)); },
  open(g, fx) { g.openEffect(fx.open); },
  cursor(g, fx) { g.setCursor(fx); },
  // Like sounds, no rumbles from the past while catching up.
  rumble(g, fx) { if (!g.quiet) g.rumble(fx); },
  lobby(g, fx) { g.lobbyEffect(fx); },
  askClose(g, fx) { g.askClose(fx['ask-close'] === true); },
  ime(g, fx) { g.setIme(fx.ime); },
  contentScale(g, fx) { g.setContentScale(fx['content-scale']); },
  quit(g) {
    if (g.far) { g.far.end(); return; }
    g.running = false;
    g.videos?.pause();
    g.log('quit');
  },
};

/** Text as it is, anything else as JSON. */
const text = (v) => (typeof v === 'string' ? v : JSON.stringify(v));
