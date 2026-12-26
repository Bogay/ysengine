# cartshell

A console for [cartridges](../../../docs/cartridges.md): it fetches a shelf from a
server, lists its cartridges, and plays the one you pick. The cartridge loads
while the game runs (`http` with `"as" "pack"`), and the
[cart plugin](../../../docs/plugins/cart.md) spawns its scene.

A shelf is any web server with `shelf.json` and the `.gay` files:

```bash
gay edit examples/games/maze --cmd '[{cmd: cart-pack, scene: level, title: Maze}]'   # examples/games/maze/carts/level.gay
mkdir -p /tmp/shelf && cp examples/games/maze/carts/level.gay /tmp/shelf/
echo '{"format": "gay-shelf/1", "games": [{"kind": "assets", "name": "level", "title": "Maze", "url": "level.gay"}]}' > /tmp/shelf/shelf.json
python3 -m http.server 8765 -d /tmp/shelf &
gay run examples/games/cartshell
```

`shelf.json` is a [gay-shelf/1](../../../docs/shelf-format.md) shelf,
`{"format": "gay-shelf/1", "games": [{"kind", "name", "url", "title", "author", "hash"}]}`;
the shell lists only its cartridges (`kind: assets`), not whole games.
`name` is the pack name (`pack://<name>/`), `url` is the cartridge's address
(relative to the shelf), and `hash` (optional, what `gay pkg show` prints)
pins it. Point the shell at another server with
`gay run examples/games/cartshell --server carts=https://carts.example.org` (its host
must be one `config()` lets through, so add it to `http: servers` too).

`examples/server/cart-shelf` is a shelf server to upload cartridges to,
with private shelves (`--server carts=https://host/s/<code>`) for a
cartridge meant for one player ([docs/cartridges.md](../../../docs/cartridges.md#a-shelf-server)).

The shell draws a cartridge's scene; it runs no physics, so bodies stay where
the scene file puts them. Arrow keys move the camera when the scene's own
camera follows nothing.
