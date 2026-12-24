// The home page (content/views/home.yaml): the hero's clip turns into the
// game, and the live demo opens the sketch, each only when it is clicked.

const $ = (id) => document.getElementById(id);

// The clip stays still for those who ask for less motion.
const video = $('hero-video');
if (video && matchMedia('(prefers-reduced-motion: reduce)').matches) {
  video.removeAttribute('autoplay');
  video.pause();
}
// A click on the clip pauses it, and another plays it again.
video?.addEventListener('click', () => (video.paused ? video.play() : video.pause()));

// On a phone a game in the page is too small to play, and the sketch has no
// room for the game beside its code: the buttons open full pages there.
const narrow = () => matchMedia('(max-width: 700px)').matches;

function frame(src, title) {
  const f = document.createElement('iframe');
  f.src = src;
  f.title = title;
  f.allow = 'fullscreen; gamepad; autoplay';
  return f;
}

$('hero-play')?.addEventListener('click', (e) => {
  const { src, title, page } = e.currentTarget.dataset;
  if (narrow()) {
    location.href = page;
    return;
  }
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
  if (narrow()) {
    button.disabled = false; // for who comes back with the browser's Back
    location.href = src;
    return;
  }
  const live = $('live');
  live.replaceChildren(frame(src, 'The sketch editor, with the game beside its code'));
  live.classList.add('running');
  live.firstChild.focus();
});
