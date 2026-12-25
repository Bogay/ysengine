// The meshes a hosted game makes (`mesh-make`, `mesh-free`): the game has no
// renderer of its own, so the renderer that draws it makes them, under the
// game's scoped names (web/host.js `scopePrefix`), and frees them when the
// game closes. As crates/gay/src/host/shown.rs does on the desktop.

/** Per hosted game: its scope, the scoped names of the meshes it made, and the
 *  ones its last update freed. Those stay until the next update, because a
 *  viewport's `between` still draws the view before.
 *  @type {WeakMap<object, { scope: string, made: Set<string>, leaving: Set<string> }>} */
const hosted = new WeakMap();

/** Say that `game` is hosted under `scope`.
 *  @param {object} game @param {string} scope */
export function hostMeshScope(game, scope) {
  hosted.set(game, { scope, made: new Set(), leaving: new Set() });
}

/** Give a hosted game's `mesh-make` or `mesh-free` to its host's renderer;
 *  any other effect is left alone.
 *  @param {any} game a headless Game with `hostRenderer` @param {any} fx */
export function hostMeshEffect(game, fx) {
  if (!('mesh-make' in fx || 'mesh-free' in fx)) return;
  const h = hosted.get(game);
  const key = 'mesh-make' in fx ? 'mesh-make' : 'mesh-free';
  if (!h || !game.hostRenderer || typeof fx[key] !== 'string') return;
  const name = h.scope + fx[key];
  if (key === 'mesh-free') { h.leaving.add(name); return; }
  h.made.add(name);
  h.leaving.delete(name);
  game.hostRenderer.meshEffect(JSON.stringify({ ...fx, [key]: name }));
}

/** Free what the update before freed, as hosted `game` starts another.
 *  @param {any} game */
export function letHostMeshesGo(game) {
  const h = hosted.get(game);
  if (!h) return;
  for (const name of h.leaving) {
    h.made.delete(name);
    game.hostRenderer?.meshEffect(JSON.stringify({ 'mesh-free': name }));
  }
  h.leaving.clear();
}

/** Free the meshes hosted `game` made, as it closes.
 *  @param {any} game */
export function freeHostMeshes(game) {
  const h = hosted.get(game);
  if (!h) return;
  for (const name of h.made) game.hostRenderer?.meshEffect(JSON.stringify({ 'mesh-free': name }));
  // An update still under way as it closes makes none after this.
  hosted.delete(game);
}
