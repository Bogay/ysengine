# qr: QR codes from text and pictures

`qr` is a [native plugin](plugins.md#native-plugins): functions written in Rust and built
into the engine that turn a text into the squares of a QR code, and find the codes in a
picture and give their texts back. A game wants it to put a link, an invitation or a small
save into a picture that a phone's camera can read, or that a friend can open in the game
after a chat has made the picture smaller. The code is in [`crates/gay-qr/`](../crates/gay-qr/),
on [qrcodegen](https://crates.io/crates/qrcodegen) and [quircs](https://crates.io/crates/quircs).

```yaml
defn config()::
  requires: [qr]
  width: 200
  height: 200
  background: '#f3e8d0'

CODE =: qr-encode("https://example.org")

defn init(env):: {}
defn update(s in): s
defn view(s):
  for [[y row] map-indexed(vector CODE.rows) [x c] map-indexed(vector row) :when (str(c) == "#")]:
    hash-map("rect" vector((50 + (4 * x)) (50 + (4 * y)) 4 4) "color" "#962822")
```

## Using it

Add `requires: [qr]` to the game's `config()`. It works on the desktop and in the browser.

## Drawing a code

`qr-encode` gives rows of `#` (dark) and `.` (light), and the game draws them as it likes.
A camera still reads a code when:

- the dark squares are clearly darker than the light ones (a deep red on cream is fine, pale
  yellow on white is not);
- a light border at least four squares wide runs round it, with nothing drawn in it;
- the squares lie on a straight grid, and little of the code is covered: `level` says how much may be.

Make the code once, when its text changes, and keep it in the state: `view` runs every frame.

## How much fits

A code has 21 squares on a side (version 1) to 177 (version 40). Digits take the least room, then the 45
characters `0-9 A-Z $%*+-./:` and space, then any other text (UTF-8). A text of capitals alone gets a
smaller code than the same text with one small letter in it.

| Squares | Version | Capitals and digits at `"low"` | at `"medium"` | Other text at `"low"` (bytes) | at `"medium"` |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 25 | 2 | 47 | 38 | 32 | 26 |
| 57 | 10 | 395 | 311 | 271 | 213 |
| 97 | 20 | 1249 | 970 | 858 | 666 |
| 117 | 25 | 1853 | 1451 | 1273 | 997 |
| 177 | 40 | 4296 | 3391 | 2953 | 2331 |

A phone reads up to about version 10 with ease; larger ones need a steady hand and a large picture.

## Reading a picture

`qr-read` takes a picture's bytes as an [`fs` read](prelude/fs.md#binary-files) gives them:

```yaml
defn update(s in):
  got =: fs-answer(in "picture")
  s =: if(got assoc(s "texts" qr-read(got.bytes)) s)
  =>: if((in.tick == 0) fx(s fs-read-bytes("picture" "user://card.png")) s)
```

The picture and the text in it may come from anyone, so check the text like any other input
before the game uses it. A picture that a site has saved anew as a JPEG reads well when each square is
four pixels or more, and mostly at three. A photo of a screen reads when the code is sharp and
nearly straight.

## Functions

| Function | What it does |
| --- | --- |
| `qr-encode(text level?)` | Gives the code of a text, `{"size" 25 "version" 2 "rows" ["#######..." ...]}`, or nil when the text is too long for one. `level` is how much of the code may be damaged: `"low"` (7%), `"medium"` (15%, the default), `"quartile"` (25%) or `"high"` (30%). A code with room to spare gets a better level by itself. |
| `qr-read(bytes)` | Gives the texts of the codes in a PNG or JPEG, a vector with each text once. `bytes` is base64 text or a vector of bytes. It gives `[]` when there is no code it can read, and nil when the bytes are no such picture or it has more than 33 million pixels. |

## Cost

A 1280 by 720 JPEG with a version 25 code takes about 20 ms to read (desktop, release build, one
core of a cloud container), a 12-megapixel photo about 200 ms. Where no code is read at once, the
picture is looked at again: a small one at three times its size, 400 ms in all, and at four times if
something in it looks like a code, up to 1.3 seconds; a photo at half its size, 300 ms in all. That
is long for one update, so read a picture when the player opens it, not while the game runs. The
browser is slower. `qr-encode` takes a millisecond or two for the largest codes.

## Limits

- It reads PNG and JPEG pictures.
- It reads codes whose content is text (UTF-8), so not one that holds raw bytes.
- It makes one code for one text: no Micro QR codes, and none in several parts.

## Tests

`crates/gay-qr/tests/qr.rs` draws codes into pictures, saves them as JPEGs of falling quality and reads
them back. The `qr` fuzz target gives it pictures and codes with errors in them.
