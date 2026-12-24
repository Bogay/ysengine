// The home page (content/views/home.yaml): the hero's clip turns into the
// game, and the live demo opens the sketch, each only when it is clicked.

const $ = (id) => document.getElementById(id);

// The clip stays still for those who ask for less motion.
const video = $('hero-video');
if (video && matchMedia('(prefers-reduced-motion: reduce)').matches) {
  video.removeAttribute('autoplay');
  video.pause();
}

function frame(src, title) {
  const f = document.createElement('iframe');
  f.src = src;
  f.title = title;
  f.allow = 'fullscreen; gamepad; autoplay';
  return f;
}

$('hero-play')?.addEventListener('click', (e) => {
  const { src, title } = e.currentTarget.dataset;
  const screen = $('hero-screen');
  screen.replaceChildren(frame(src, title));
  screen.classList.add('live');
  screen.firstChild.focus();
});

// The same packing as the sketch's Share (web/sketch.js): deflate-raw, base64url.
async function pack(code) {
  const stream = new Blob([new TextEncoder().encode(code)]).stream().pipeThrough(new CompressionStream('deflate-raw'));
  const bytes = new Uint8Array(await new Response(stream).arrayBuffer());
  let s = '';
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

$('live-run')?.addEventListener('click', async (e) => {
  const button = e.currentTarget;
  button.disabled = true;
  // A build without the REPL has only a note at /repl/: send the reader there.
  const sketch = '/repl/sketch.html';
  const ok = await fetch(sketch, { method: 'HEAD' }).then((r) => r.ok, () => false);
  if (!ok) {
    location.href = '/repl/';
    return;
  }
  let src = sketch;
  if (typeof CompressionStream === 'function') src += `#code=${await pack($('live-code').textContent)}`;
  const live = $('live');
  live.replaceChildren(frame(src, 'The sketch editor, with the game beside its code'));
  live.classList.add('running');
  live.firstChild.focus();
});
