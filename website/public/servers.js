// /servers/: show the cards of the servers /servers.json names (the Website
// workflow writes it) and give their links the server's address. The cards
// come from website/main.ys (SERVERS); a server the file doesn't name stays hidden.
fetch('/servers.json').then((r) => (r.ok ? r.json() : {})).catch(() => ({})).then((servers) => {
  let shown = 0;
  for (const li of document.querySelectorAll('#servers [data-server]')) {
    const url = servers?.[li.dataset.server];
    if (typeof url !== 'string') continue;
    for (const a of li.querySelectorAll('a[data-href]')) {
      a.href = a.dataset.href.replaceAll('{url-query}', encodeURIComponent(url)).replaceAll('{url}', url);
    }
    li.hidden = false;
    shown++;
  }
  document.getElementById('none').hidden = shown > 0;
});
