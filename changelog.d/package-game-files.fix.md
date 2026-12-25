**A game package runs on every host.** In the browser, a game opened from a package (`host-open-pack`)
asked the site for the files a package doesn't have. On Cloudflare that request failed instead of
answering 404, and the package's `src/` files and plugins were left out, so the game didn't start.
