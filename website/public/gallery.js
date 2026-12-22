// The example galleries (/examples/, /apps/ and each game's page), drawn by the
// site from tools/gallery.ys's gallery.json. This adds what needs the browser:
// /servers.json names the servers this site runs (the relay's wss:// URL, and the
// game servers by the names in config `servers:`). A game whose gallery.yaml says
// `online: relay` starts with ?relay=<the relay>, and each of its `servers:` the
// site runs goes in as ?server.NAME=URL (the engine's override). An address that
// starts with / is on this site (the shelf, /shelf), and goes in whole.
const nodes = document.querySelectorAll('[data-online], [data-servers]');
const query = (servers, el) => {
  const q = [];
  if (el.dataset.online === 'relay' && typeof servers.relay === 'string') q.push(`relay=${encodeURIComponent(servers.relay)}`);
  for (const n of (el.dataset.servers || '').split(' ').filter(Boolean)) {
    if (typeof servers[n] !== 'string') continue;
    const url = servers[n].startsWith('/') ? location.origin + servers[n] : servers[n];
    q.push(`server.${encodeURIComponent(n)}=${encodeURIComponent(url)}`);
  }
  return q;
};
// A game with an online mode waits for the list (data-src) before it starts.
if ([...nodes].some((el) => el.dataset.online || el.dataset.servers)) {
  fetch('/servers.json').then((r) => (r.ok ? r.json() : {})).catch(() => ({})).then((s) => {
    const servers = s && typeof s === 'object' ? s : {};
    for (const el of nodes) {
      const q = query(servers, el);
      if (el.tagName === 'IFRAME' && el.dataset.src) el.src = q.length ? `${el.dataset.src}?${q.join('&')}` : el.dataset.src;
      if (!q.length) continue;
      if (el.tagName === 'A') el.href = `${el.getAttribute('href')}?${q.join('&')}`;
      else {
        el.hidden = false;
        el.innerHTML = el.dataset.online === 'relay' && servers.relay
          ? '<b>Online:</b> play with others from its lobby on this site\'s relay.'
          : el.dataset.servers === 'shelf'
            ? '<b>Shelf:</b> it lists the games on this site\'s shelf, and asks before it runs one.'
            : '<b>Online:</b> its server runs on this site, shared with everyone who plays here.';
      }
    }
  });
}
// The game's page: keys go to the game once it loads; Fullscreen fills the screen with it.
const game = document.getElementById('game');
if (game) {
  game.addEventListener('load', () => game.focus());
  document.getElementById('full')?.addEventListener('click', () => game.requestFullscreen?.());
}
