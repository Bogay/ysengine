**Plugins' names take a slash.** A built-in plugin's functions are `hex/distance`, not
`hex-distance`: the plugin's prefix, a slash and the name. A few prefixes stay short: `ag/step` of
`anim-graph`, `dlg/step` of `yarn`, `rate/limit` of `rate-limit`, `wd/click` of `webdriver`,
`window/box` of `windows` and `wu/step` of `world-update`. `hex(q r)` is `hex/at(q r)`, `template?`
is `template/is?`, and the names of `session` and `auth` that had no prefix take one:
`session/csrf`, `session/cookie`, `session/set-cookie`, `session/safe-next`, `session/need-account`,
`auth/need-token` and `auth/need-player`. Their internal functions are now private. **Breaking:**
change the first dash after the prefix to a slash in every call, and write a value in a string as
`"$(hex/dirs)"`, since `"$hex/dirs"` reads `hex` alone ([docs/plugins.md](docs/plugins.md#names)).
