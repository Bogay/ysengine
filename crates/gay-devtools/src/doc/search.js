// Search over window.SEARCH_INDEX: [name, kind, package, module, url, summary].
(function () {
  const root = document.body.dataset.root || "";
  const input = document.getElementById("search");
  const main = document.getElementById("main");
  const results = document.getElementById("results");
  const index = window.SEARCH_INDEX || [];
  const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  function score(row, q) {
    const n = row[0].toLowerCase();
    if (n === q) return 0;
    if (n.startsWith(q)) return 1;
    if (n.split("-").some((p) => p.startsWith(q))) return 2;
    if (n.includes(q)) return 3;
    if ((row[5] || "").toLowerCase().includes(q)) return 5;
    return -1;
  }
  function run() {
    const q = input.value.trim().toLowerCase();
    const url = new URL(location.href);
    if (q) url.searchParams.set("search", q); else url.searchParams.delete("search");
    history.replaceState(null, "", url);
    if (!q) { results.hidden = true; main.hidden = false; return; }
    const hits = [];
    for (const row of index) {
      const s = score(row, q);
      if (s >= 0) hits.push([s, row]);
    }
    hits.sort((a, b) => a[0] - b[0] || a[1][0].length - b[1][0].length || a[1][0].localeCompare(b[1][0]));
    const rows = hits.slice(0, 200).map(([, r]) => {
      const where = r[3] ? r[2] + "::" + r[3] : r[2];
      return '<tr><td><a class="' + r[1] + '" href="' + root + r[4] + '">' + esc(r[0]) +
        '</a> <span class="where">' + esc(where) + "</span></td><td>" + esc(r[5] || "") + "</td></tr>";
    });
    results.innerHTML = "<h1>Results for " + esc(q) + "</h1>" +
      (rows.length ? '<table class="items">' + rows.join("") + "</table>" : "<p>No results.</p>");
    results.hidden = false; main.hidden = true;
  }
  input.addEventListener("input", run);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { input.value = ""; run(); input.blur(); }
    if (e.key === "Enter") { const a = results.querySelector("a"); if (a) location.href = a.href; }
  });
  document.addEventListener("keydown", (e) => {
    if ((e.key === "/" || e.key === "s") && document.activeElement !== input) { e.preventDefault(); input.focus(); }
  });
  const q = new URL(location.href).searchParams.get("search");
  if (q) { input.value = q; run(); }
})();
