**A gay-server plugin can work on stored files.** `plugin-file('thumb-shrink' from to args)` gives a
function of the app's WebAssembly plugin the bytes of stored files and keeps the file it gives back,
without the bytes passing through `main.ys`. It runs beside the requests, in a module of its own that
stops at the request's deadline, and on Cloudflare it works on R2
([docs/server.md](docs/server.md#working-on-stored-files)). In Rust, a file is `gay_guest_abi::Val::Bytes`.
