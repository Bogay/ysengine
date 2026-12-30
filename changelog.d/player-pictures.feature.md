**Pictures from the player.** `fs-open-picture(id side)` asks for a PNG or JPEG and gives the game a clean copy:
upright, no larger than asked, and without the place a photo notes
([docs/prelude/fs.md](docs/prelude/fs.md#a-picture-from-the-player)). `image-make(name bytes)` draws a picture
from its bytes by a name, like an image of `assets/` ([docs/drawing.md](docs/drawing.md#pictures-from-bytes)). A
picture fetched over http that is over 4096 pixels a side is now refused before it is decoded.
