# Schema

`schema` is a [native plugin](plugins.md#native-plugins): it checks a value against a schema
written as plain YS or YAML data, and gives the problems back as data instead of throwing. Use it
for anything the game or app reads but didn't write: data files a player brings, a save from an
older version, `fs` and `http` answers, request bodies, values from other players.

```yaml
PLAYER =::
  type: map
  keys:
    name: {type: string, min: 1, max: 32}
    color: {type: string, enum: [red, green, blue], optional: true, default: red}
    hp: int
    tags: {type: list, items: string, max: 8, optional: true}

defn config()::
  requires: [schema]

# The player with its defaults put in, or nil when the data doesn't fit.
defn load-player(data):
  when empty?(schema-check(PLAYER data)):
    schema-fill(PLAYER data)          # color is red when it was left out
```

| Function | Gives |
| --- | --- |
| `schema-check(schema value)` | The ways `value` doesn't fit, `[{"path" ["tags" 2] "message" "wants a string, not 3"} ...]`; `[]` when it fits. At most 50. |
| `schema-fill(schema value)` | `value` with the `default` of each missing (or nil) map key put in, all the way down. |

A schema that is itself wrong (an unknown key, `max` that isn't a number) throws, and the error
says where: `schema-check: the schema: keys.name: max wants a number, not "x"`.

## The format

A schema is a type's name, or a map with `type` and what else the value must be:

| Key | For | Meaning |
| --- | --- | --- |
| `type` | all | `any`, `nil`, `bool`, `number`, `int` (a whole number), `string`, `list` or `map`. A schema that is only a name (`hp: int`) means `{type: int}`. |
| `any-of` | all | In place of `type`: a list of schemas; the value fits one of them (`{any-of: [nil, string]}`). |
| `enum` | all | The values allowed (numbers compare by value, so `1` and `1.0` are the same). Not beside `keys`, `values` or `items`. |
| `min`, `max` | number, int, string, list, map | Bounds on the number, the string's length in characters, or the list's or map's size. A map's `max` leaves room for its required keys and those with a default, so a value that fits still fits once filled. |
| `items` | list | Every item's schema. |
| `keys` | map | The named keys and their schemas. Each one is required unless its schema says `optional: true` (then missing or nil is fine). |
| `values` | map | The schema of every key not named in `keys`. |
| `extra` | map | `false`: no keys besides those in `keys` (by default other keys are fine). |
| `optional`, `default` | a map's key | Missing is fine; `schema-fill` puts `default` there. A default must fit its own schema. |
| `doc` | all | A note for people; not checked. |

A path in a problem is the map keys and list indexes from the top of the value, as a list. Schemas
and values may nest 64 deep.

Write a schema's lists with commas (`enum: [red, green, blue]`): in YAML, `[red green blue]` is
one string.

gay-server apps have the same two functions (every app gets the engine's native plugins), and the
checker in Rust is the one gay-server uses for its own checks.
