**Breaking: maps keep the file's key order everywhere.** A map read from `data/`, a scene, a save,
an `fs` read or an HTTP answer has its keys in the order the file or answer has them. Before, the
order depended on the build: the Linux releases since 0.6.0 had the file's order, while macOS,
Windows, the browser and a `gay` built on its own sorted the keys. Only a game that goes through
such a map (`keys`, `first`, `map`, a sum of decimals) can notice; write the file in the order you
want, or sort the keys (`sort(keys(m))`). `fs-read-ordered` is only needed for number-like keys in
the browser now.
