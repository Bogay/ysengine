**Plugins' names take a slash.** A built-in plugin's functions are `hex/distance`, not
`hex-distance`: the plugin's prefix, a slash and the name. So far `cart`, `chunk`, `credits`,
`gesture`, `hex`, `procgen`, `slice`, `structure` and `windows` (`window/box`) have moved, and
`hex(q r)` is `hex/at(q r)`. Their internal functions are now private. **Breaking:** change the
first dash after the prefix to a slash in every call, and write a value in a string as
`"$(hex/dirs)"`, since `"$hex/dirs"` reads `hex` alone ([docs/plugins.md](docs/plugins.md#names)).
