# explore: every state of a small piece of logic

`explore` is a [native plugin](plugins.md#native-plugins) for a game's tests. When a piece of
logic is a state and the moves allowed from it (the flags of an adventure, a puzzle room, a
card game's turn), it visits every state the moves lead to and says whether a rule holds in all
of them. Where one doesn't, it gives the shortest way there. It can also say whether the game
can still be won from everywhere, which is how a test finds the move that leaves a player stuck.

```yaml
# tests/doors.ys: a key in room 1, and a door after room 3 that locks behind you.
defn steps(s):
  walk =: fn([d] vector(if((d > 0) "right" "left") assoc(s "at" (s.at + d))))
  =>: concat(
    when((s.at < 5) vector(walk(1)))
    when(((s.at > 0) && (s.at != 4)) vector(walk(-1)))
    when(((s.at == 1) && not(s.key)) vector(vector("take" assoc(s "key" true)))))

r =: explore/states(hash-map("at" 0 "key" false) steps hash-map("goal" fn([s] ((s.at == 5) && s.key))))

=>: check(
  expect("every state was seen" r.complete true)
  expect("nobody gets stuck" r.stuck-at nil))
# FAIL nobody gets stuck: got {"path" ["right" "right" "right" "right"] "state" {"at" 4 "key" false}}
```

## Using it

Name it in the game's `config()`, as any [plugin](plugins.md):

```yaml
defn config()::
  requires: [explore]
```

Then call `explore/states(start next opts)` from a [test file](testing.md). `start` is the first
state, any YS value. `next(state)` gives the moves from a state as a list of `[label state]`
pairs: the label is what the answer's paths are made of, so make it a name a person can follow.

## Writing the moves

The moves are YS, so they can be the game's own functions. Halcyard keeps its story as data
(`examples` repository, `halcyard/src/15-story.ys`), and its test gives `explore` the same
`holds?` the game plays with:

```yaml
defn story-next(flags):
  map(\(vector(_.id merge(flags _.set))) filter(\(holds?(flags _.when)) isle("moves")))

r =: explore/states(start-flags() story-next hash-map("goal" story-over? "max-states" 500000))
```

A game without such a model can walk its real `update` instead, one move for each key, with
`test-step` (see [testing.md](testing.md)):

```yaml
defn presses(s): map(\(vector(_ test-step(s hash-map("pressed" vector(_))))) ["left" "right" "up" "down"])

r =: explore/states(test-init(1) presses hash-map("goal" \(_.won) "key" \(dissoc(_ "moves"))))
```

This works where the state is small and whole numbers: a turn-based puzzle, a menu, a deck. A
state with a clock, a position in pixels or a physics world has too many states to visit, and
`update` must depend on nothing but the state and the input.

## Reading the answer

`explore` gives one map.

| Key | Meaning |
| --- | --- |
| `"ended"` | Why it stopped: `"all"` (every state was seen), `"broken"` (a state broke `always`), `"goal"` (the first goal, with `"stop" "goal"`) or `"limit"` (`max-states` was reached). |
| `"complete"` | True when `"ended"` is `"all"`. Only then is "nothing was found" a proof. |
| `"states"` | How many states it saw. |
| `"edges"` | How many moves it tried. |
| `"depth"` | Every state within this many moves of the start was seen. After `"limit"` a rule that held is known to hold that far. |
| `"broken"` | `{"path" "state"}` of the nearest state that breaks `always`, or nil. `path` is the labels of the moves from the start. |
| `"goal"` | `{"path" "state"}` of the nearest goal state, or nil: `count(r.goal.path)` is the fewest moves. |
| `"goals"` | How many goal states it saw; nil without a `goal`. |
| `"stuck"` | How many states no goal can be reached from. Nil unless `"complete"`, since a state whose way to the goal was not walked yet would look stuck. |
| `"stuck-at"` | `{"path" "state"}` of the nearest stuck state, or nil. |

States are found in the order `next` gives the moves, nearest first, so the same model gives
the same answer and the same paths on every run.

## Functions

| Function | What it does |
| --- | --- |
| `explore/states(start next opts=nil)` | Visits every state the moves of `next` lead to from `start`, breadth first, and returns the map above. |

| Key | Default | Meaning |
| --- | --- | --- |
| `"goal"` | none | A function of a state, true at a state the game is won in. With it the answer has `"goal"`, `"goals"`, `"stuck"` and `"stuck-at"`. |
| `"always"` | none | A function of a state, true where the rule holds. The search stops at the first state where it is false. |
| `"allow"` | none | A function of a state. A state where it is false is never entered, as if no move led there: "can it be won without this?". It must allow the start. |
| `"key"` | the state | A function of a state giving what makes two states the same. Use it to leave out what the next moves don't depend on, such as a move counter. |
| `"max-states"` | 100000 | The most states to keep. Reaching it ends the search with `"ended" "limit"`. |
| `"stop"` | none | `"goal"` stops at the first goal state, for "how many moves does it take?". No stuck states are counted then. |

## Cost

The bookkeeping is in Rust; the time goes to `next` and the rule functions, which are the
game's YS. Halcyard's story has 22 flags and 103 moves, 55,324 states and 197,304 moves tried:
the search takes about 5 s on one core of a cloud machine, and about 8 s with a `goal` to ask about
in each state. The same search written in YS took 39 s.

A state is kept as the YS value it is, so memory follows the size of a state. A test file
stops after 60 s like any other ([testing.md](testing.md)), which is the limit on time.

## Limits

- It answers two kinds of question: a rule that holds in every state (`always`), and a goal
  that stays in reach from every state (`stuck`). "The player wins in the end", a bound on the
  number of moves, or how likely an ending is are not among them.
- A move with a random outcome is one move for each outcome. "Not stuck" then means that a
  lucky player can still win.
- A `key` that leaves out something the moves depend on makes the answer wrong without a
  warning. Leave things out only when you are sure.
- It checks the model, not that a player can walk to the thing a move belongs to.
- States that differ only by a symmetry are all visited; fold them together with `key`.

## Tests

`crates/gay-ys-host/tests/explore.rs` runs it on small models: every state seen, the shortest
way to a broken rule, stuck states, the limit, `stop`, `allow` and `key`.
