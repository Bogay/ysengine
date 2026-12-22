**The browser engine is smaller.** Its wasm module is built for size except for the code that
runs every tick, so it is 21.0 MiB instead of 26.4 MiB (7.5 MB gzipped instead of 8.5), under the
25 MiB a file Cloudflare serves. Games update as fast as before.
