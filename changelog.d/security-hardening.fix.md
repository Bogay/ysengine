**Security hardening for fetch, `did:web`, paths, sandboxes and sessions.** Server `fetch`
requests now reject loopback and private addresses unless `app.yaml` names that local host
explicitly; `did:web` allows only `GET`, refuses IP literals and local domains, and fetches
through `gay-http` without redirects. Signed game packages verify that `.gay/index.yaml` agrees
with `.gay/signature.json`. Asset paths, `Files::place` and sandbox `allow` lists refuse path
traversal, dangling symlink escapes and comma-injected flags. Signing out of a session older
than a day no longer writes the session back, also when another request of it is still running.
