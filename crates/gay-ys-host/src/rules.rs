//! The lint's rules: their ids, groups and default levels, the game's
//! `lint.yaml` that changes them, and `# lint: allow(...)` comments.
//!
//! A rule has a kebab-case id (`unknown-name`) and a group (`correctness`).
//! Its level is, first match wins: a command-line override of the rule,
//! then of its group (`gay lint -D perf`); the game's `lint.yaml`
//! for the file's path (`paths`), then for all files (`rules`, then
//! `groups`); the rule's own default. `off` drops it; `info`, `warning` and
//! `error` are the severity it is reported with. Only errors fail
//! `gay lint`.
//!
//! ```yaml
//! # lint.yaml, in the game folder
//! groups: {perf: error, pedantic: off}
//! rules:
//!   unused-local: off
//!   long-line: {level: warning, max: 120}
//! paths:
//!   "tests/*.ys": {rules: {unused-local: off}}
//! ```
//!
//! The file reaches [`Config::from_json`] already parsed (crates/gay-formats/src/load.rs reads
//! it); a request carries it as `config`, and `{"error" why}` when it didn't
//! parse. What it gets wrong comes back as `lint-config` problems on
//! `lint.yaml`, and the rest still applies.
//!
//! In the code, `# lint: allow(rule-or-group, ...)` at the end of a line
//! allows those on that line; on a line of its own, on the next line and the
//! lines indented under it (a whole `defn`, say). See [`Allows`].

use serde_json::{Value as Json, json};
use std::collections::HashMap;

/// A rule's level: off, or the severity it is reported with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Off,
    Info,
    Warning,
    Error,
}

impl Level {
    pub fn parse(s: &str) -> Option<Level> {
        Some(match s {
            "off" | "allow" => Level::Off,
            "info" => Level::Info,
            "warning" | "warn" => Level::Warning,
            "error" | "deny" => Level::Error,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Level::Off => "off",
            Level::Info => "info",
            Level::Warning => "warning",
            Level::Error => "error",
        }
    }
}

/// A group of rules and the level its rules start at.
pub struct Group {
    pub id: &'static str,
    pub level: Level,
    pub what: &'static str,
}

pub const GROUPS: &[Group] = &[
    Group { id: "correctness", level: Level::Error, what: "code that is wrong or fails when it runs" },
    Group { id: "suspicious", level: Level::Warning, what: "code that is most likely a mistake" },
    Group { id: "style", level: Level::Warning, what: "a simpler or more usual way to write the same thing" },
    Group { id: "complexity", level: Level::Warning, what: "code that does something simple in a roundabout way" },
    Group { id: "perf", level: Level::Warning, what: "code that is slow, mostly in the browser" },
    Group { id: "engine", level: Level::Warning, what: "misuse of the engine's effects, config and prelude" },
    Group { id: "layout", level: Level::Warning, what: "whitespace and line length (gay lint only; gay fmt fixes most)" },
    Group { id: "pedantic", level: Level::Off, what: "stricter rules, off unless turned on" },
];

/// A rule.
pub struct Rule {
    pub id: &'static str,
    pub group: &'static str,
    /// The problem kind its problems have (the Code tool's grouping).
    pub kind: &'static str,
    /// Its level when nothing changes it (its group's, unless set here).
    pub level: Option<Level>,
    pub summary: &'static str,
    /// Why it matters and what to write instead (`--explain`).
    pub explain: &'static str,
}

pub const RULES: &[Rule] = &[
    Rule {
        id: "syntax",
        group: "correctness",
        kind: "syntax",
        level: None,
        summary: "the file doesn't compile, or a built-in macro refuses a form",
        explain: "The YS front end (the same one that loads the game) could not read the file, or a macro such as `for` was given a form it can't take. A syntax error hides the file's other problems until it is fixed.",
    },
    Rule {
        id: "infix-run-in-args",
        group: "correctness",
        kind: "syntax",
        level: None,
        summary: "an operator right after a parenthesised group in a call's arguments",
        explain: "`vector((a * b) + (c / 2) d)` passes `+` itself as an argument (four elements here): YS reads infix only when a whole argument is `x op y`. Wrap the whole expression in parentheses: `vector(((a * b) + (c / 2)) d)`.",
    },
    Rule {
        id: "mixed-operators",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "two different infix operators with no parentheses (`a + b * c`)",
        explain: "YS infix has no precedence, so it does not mix operators: `x =: 1 + 2 * 3` silently becomes the vector `[1 + 2 * 3]`, and `vector(a + b * c)` passes five values. A run of the same operator (`a + b + c`) is fine. Add parentheses: `1 + (2 * 3)`.",
    },
    Rule {
        id: "operator-in-body",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "an operator standing alone among a fn's or a let's body forms (`fn([c] a && b)`)",
        explain: "`fn([c] a && b)` is a fn whose body is the three forms `a`, `&&` and `b`: it returns `b`. YS reads infix only when a whole argument is `x op y`. Wrap it: `fn([c] (a && b))`.",
    },
    Rule {
        id: "nested-fn-literal",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "a `\\(...)` inside another `\\(...)`",
        explain: "Both name their arguments `_1`, `_2`..., so the inner one's `_` is not its own. Write the inner one as `fn([x] ...)` or give it a name with `defn`.",
    },
    Rule {
        id: "fn-literal-many-forms",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "a `\\(...)` that holds two forms, so the first one's value is called",
        explain: "`\\(if(a b c) d)` compiles to `((if a b c) d)`: the value of the `if` is called with `d`, which fails when it runs (\"can't call nil\"). Use `fn([x] ...)` with a block body, or keep `\\(...)` to one form.",
    },
    Rule {
        id: "call-of-value",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "a second pair of parentheses around a value, which calls it: `((x - 10))`",
        explain: "Parentheses around an infix expression group it, `(x - 10)`; another pair around that, or one around a call or an `if(...)`, calls the value: `((x - 10))` works out the number and then calls it, which fails when that line runs. Take the outer pair away. Flagged where the value is surely no function: arithmetic, a comparison, a text, a number, a collection called without an argument, or an `if`, `when`, `let` or `do` that can give one.",
    },
    Rule {
        id: "percent-in-fn-literal",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "`%` used as the argument of a `\\(...)`",
        explain: "In YS `%` is the remainder operator, not the argument as in Clojure's `#(...)`: `\\(+ % 2)` compiles to `rem(+ 2)`. Write `_` (or `_1`, `_2`): `\\(_ + 2)`.",
    },
    Rule {
        id: "namespace-slash",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "a dotted namespace in a call, such as `clojure.string/join(...)`",
        explain: "YS reads `a.b/c(...)` as the chained call `b/c(a ...)`, so `clojure.string/join(\", \" xs)` calls `string/join` with `clojure` first (the lint used to report it as an unknown name `clojure`). Write `clojure::string/join(...)`, or the alias where one exists.",
    },
    Rule {
        id: "unbounded-iterate",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "a call that reads all of `iterate(...)`, which never ends",
        explain: "`iterate(f x)` is endless: `count`, `vec`, `reduce`, `last` and the like on it never return. Take what you need first: `take(n iterate(f x))`, `iterate(f x).take(n)` or `take-while(...)`.",
    },
    Rule {
        id: "math-interop",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "`Math/sin` and other `Math/` host calls, which ysc doesn't run",
        explain: "`Math/sin(x)`, `Math/floor(x)` and even `Math/PI` are Java host interop. ysc, the engine's runtime on the desktop and in the browser, stops the game with \"host interop (Math/sin) is not supported\". Write `clojure::math/sin`, `clojure::math/PI` and so on, or the core function for `Math/max` and `Math/min`. `defshader` bodies are WGSL and are not checked.",
    },
    Rule {
        id: "unknown-source-op",
        group: "correctness",
        kind: "engine",
        level: None,
        summary: "a `source` effect asking a native plugin for an operation its source doesn't have",
        explain: "`source-call(\"sysstat\" \"smaple\" \"cpu\")` answers `{ok: false, error: ...}` when it runs, a few ticks later. The lint knows the operations of the native plugins in this build (their `source_ops`, which `plugin-info(name)` lists under `sources`), and whether each is a call or a stream: a stream is opened with `source-open`, a call asked with `source-call`. Sources it doesn't know (another engine's, a program's) are not checked.",
    },
    Rule {
        id: "core-update",
        group: "correctness",
        kind: "arity",
        level: None,
        summary: "a call of clojure.core's `update` in a game whose own `update` replaces it",
        explain: "A game's `defn update(st env)` replaces clojure.core's `update` for all code, so `update(m :k inc)` calls the game's tick with the wrong arguments. Use `update-in(m [:k] inc)`, or `assoc`.",
    },
    Rule {
        id: "unknown-name",
        group: "correctness",
        kind: "unknown",
        level: None,
        summary: "a name that nothing defines",
        explain: "No local, game definition, prelude definition or clojure.core name has this name, so the line fails when it runs (`unknown symbol`). Usually a typo, or a namespace written with `.` instead of `::`: `clojure::string/join`, not `clojure.string/join`.",
    },
    Rule {
        id: "unknown-shader-fn",
        group: "correctness",
        kind: "unknown",
        level: None,
        summary: "a call in a `defshader` body that is not a WGSL built-in or a `defshader-fn`",
        explain: "A `defshader` body is compiled to WGSL, so it can call the WGSL built-ins (`sin`, `mix`, `smoothstep`, ...), the forms defshader knows (`if`, `reduce`, `sample`, ...), `Math/` names and `defshader-fn` helpers, not the game's or the prelude's YS functions. `det-sin(x)` there fails when the shader loads (\"unknown function det-sin\") and its draws fall back to the built-in shader. Write `sin(x)`, or define the helper with `defshader-fn`.",
    },
    Rule {
        id: "shader-branch-read",
        group: "correctness",
        kind: "trap",
        level: None,
        summary: "an image read or `fwidth` in a branch of a shader that depends on the pixel",
        explain: "The `if` or `cond` at the end of a `reduce` fn runs only the branch taken. Where its test differs from pixel to pixel, WGSL doesn't allow `image`, `image-repeat`, `sample`, `fwidth`, `dpdx` or `dpdy` in it, nor a `defshader-fn` that uses them: they compare the pixel with its neighbours, which may have taken another branch. The desktop and WebGL2 don't check it, but a browser with WebGPU may refuse the shader and draw nothing. Read the image before the `reduce` and use the value in the branch. `image-pixel` compares nothing, so it can be read anywhere.",
    },
    Rule {
        id: "wrong-arity",
        group: "correctness",
        kind: "arity",
        level: None,
        summary: "a call with a number of arguments the function doesn't take",
        explain: "The game or the prelude defines the function with other arities, so the call fails when it runs. The message gives the function's signature.",
    },
    Rule {
        id: "unused-local",
        group: "suspicious",
        kind: "unused",
        level: None,
        summary: "a local (x =: ...) that nothing reads",
        explain: "The value is worked out and thrown away: a leftover, or a typo in the name where it is used. Name it `_x` (or `_`) when it is there on purpose.",
    },
    Rule {
        id: "extra-parens",
        group: "suspicious",
        kind: "trap",
        level: None,
        summary: "a second pair of parentheses around a call, which calls its value: `(f(x))`",
        explain: "`(f(x))` calls `f(x)` and then calls what it gives, with no arguments. When `f(x)` gives a map, a number or nil, that fails when the line runs. Take the outer pair away. Where the value is a function to call, as in `(get(actions name))`, put `# lint: allow(extra-parens)` at the end of the line, or name it first: `go =: get(actions name)` and `go()`.",
    },
    Rule {
        id: "one-arg-call-as-fn",
        group: "suspicious",
        kind: "trap",
        level: None,
        summary: "`conj(x)` and the like passed as a function: `update-in(s [\"log\"] conj(a))`",
        explain: "YS has no automatic partial application. `update-in(s [\"log\"] conj(a))` calls `conj(a)` first, which is just `a`, and passes that as the function, so the log silently becomes nil. Pass the function and its argument separately, `update-in(s [\"log\"] conj a)`, or write `\\(conj(_ a))`. Checked for `conj`, `merge`, `into`, `concat`, `max`, `min`, `dissoc`, `disj`, `comp` and `partial` as the function of `map`, `filter`, `reduce`, `swap!`, `update-in` and the like.",
    },
    Rule {
        id: "float-index",
        group: "suspicious",
        kind: "trap",
        level: None,
        summary: "an index or key made from a mouse position, which is a float: `get(rows quot(in.mouse.y 44))`",
        explain: "Mouse positions are floats, so `quot((y - top) 44)` is `2.0`, not `2`. `get(rows 2.0)` and `nth` find nothing and `2 == 2.0` is false, as in Clojure. Make it whole first: `int(floor((y - top) / 44))`. The lint follows `in.mouse` into `quot`, `/`, `floor` and `ceil`, also through a local (`y =: in.mouse.y`), into `get`, `nth`, `contains?` and a `get-in` path.",
    },
    Rule {
        id: "float-zero",
        group: "suspicious",
        kind: "trap",
        level: None,
        summary: "a mouse or pad number compared with `== 0` or `!= 0`: `in.mouse.dx != 0` is always true in a window",
        explain: "In a window the mouse's `x`, `y`, `dx`, `dy`, `wheel` and `wheel-x` and a pad's axes are floats, and `0.0 == 0` is false, as in Clojure. So `in.mouse.dx != 0` is true for a mouse that lies still, though a test with whole numbers passes. Write `zero?(in.mouse.dx)` or `not(zero?(in.mouse.dx))`, which take both. The lint follows the number through arithmetic and a local (`dx =: in.mouse.dx`).",
    },
    Rule {
        id: "shadow-core",
        group: "suspicious",
        kind: "shadow",
        level: None,
        summary: "a definition that replaces a clojure.core name, for all code",
        explain: "Defining `list` (say) replaces clojure.core's `list` for the prelude too, which breaks code far away. Rename it; when it is meant, put `# shadow-ok` in the comment above it.",
    },
    Rule {
        id: "shadow-prelude",
        group: "suspicious",
        kind: "shadow",
        level: None,
        summary: "a game definition that replaces a prelude one",
        explain: "The prelude's own code calls the game's version from then on. Rename it, or put `# shadow-ok` in the comment above it when the override is meant.",
    },
    Rule {
        id: "test-shadow",
        group: "suspicious",
        kind: "shadow",
        level: None,
        summary: "a name in tests/*.ys that replaces one of the game's or the prelude's, or a clojure.core one the file calls",
        explain: "A test file runs in the game's own namespace (docs/testing.md). Its `clamp =: 3` replaces the prelude's `clamp` for the game's code too, and the test fails somewhere in the game, or passes for the wrong reason. Its `ge =: 3` replaces clojure.core's `ge` in the rest of the test file, where every `>=` calls it. Rename it, or put `# shadow-ok` in the comment above it when the test replaces a function on purpose. `gay test` names these under a file that fails. Only where the host can see the game's folder (`gay lint`, the LSP and the desktop editor).",
    },
    Rule {
        id: "duplicate-def",
        group: "suspicious",
        kind: "duplicate",
        level: None,
        summary: "two of the game's files define the same name",
        explain: "The file that loads later wins (src/*.ys by name, then main.ys), so one of the two definitions is dead.",
    },
    Rule {
        id: "duplicate-ui-id",
        group: "suspicious",
        kind: "duplicate",
        level: None,
        summary: "two ui widgets with the same literal id in one frame",
        explain: "The ui keeps focus, events and values by id (docs/prelude/ui.md), so two widgets with one id share them: a click on either reports a click on both, and they fight over the focus. Give each its own id; `str(\"row/\" i)` for widgets made in a loop. A widget with a literal id in the fn a `reduce` calls is flagged too, since every item draws one. Each function is checked on its own, and the branches of an `if`, `cond` or `case` don't count against each other.",
    },
    Rule {
        id: "nth-on-seq",
        group: "perf",
        kind: "perf",
        level: None,
        summary: "`nth` on a lazy sequence (`nth(map(f xs) i)`)",
        explain: "`nth` on `map(...)`, `filter(...)` and other lazy sequences walks from the start each time. Make a vector once (`mapv`, `filterv`, `vec`) and index that.",
    },
    Rule {
        id: "last-on-vector",
        group: "perf",
        kind: "perf",
        level: None,
        summary: "`last` on a vector (`last(mapv(f xs))`)",
        explain: "`last` walks every item, even of a vector. `peek` gives a vector's last item in one step.",
    },
    Rule {
        id: "concat-in-reduce",
        group: "perf",
        kind: "perf",
        level: None,
        summary: "`concat` onto the accumulator inside `reduce`",
        explain: "`reduce(fn([acc x] concat(acc ...)) [] xs)` nests one lazy `concat` per item: slow, and deep enough to overflow the stack on long inputs. Use `into(acc ...)` or `conj`, or `mapcat` instead of the reduce.",
    },
    Rule {
        id: "json-in-update",
        group: "perf",
        kind: "perf",
        level: None,
        summary: "`json/load` or `json/dump` in `update`, every tick",
        explain: "Reading or writing JSON in `update` costs its time every tick. Do it once, at load or when the data changes, and keep the result in the state.",
    },
    Rule {
        id: "unknown-config-key",
        group: "engine",
        kind: "engine",
        level: None,
        summary: "a key in a literal `config()` map that the engine doesn't read, or that moved into a group",
        explain: "`defn config()::` with `widht: 640` is ignored when the game runs (the engine warns then). The lint finds it before, with the nearest key it knows. A key from before the groups (`zoom:`, now `window: {zoom: ..}`) is an error, because the game doesn't start with it. Only a `config()` that returns a literal map is checked, and only where the host knows the keys (`gay lint`, the LSP and the desktop editor).",
    },
    Rule {
        id: "app-id-domain",
        group: "engine",
        kind: "engine",
        level: None,
        summary: "config `app-id` doesn't start with the game's `id` domain backwards",
        explain: "Both are in config's `package`. Without `app-id`, a game's `id: bogay.dev/farm` gives `dev.bogay.farm`. One written out may change the name part (when the made one won't do), but starting with another domain usually means a fork changed `id` and kept the old `app-id`, so the system takes both games for one: their notifications mix and macOS bundles clash. Change or drop `app-id`; when it is meant (a game that changed hands but keeps its system name), allow it on that line. Only for a `config()` that returns a literal map.",
    },
    Rule {
        id: "unused-plugin",
        group: "engine",
        kind: "engine",
        level: None,
        summary: "a folder in plugins/ that config `requires:` doesn't name, so it never loads",
        explain: "A game loads only the plugins its config `requires:` names in main.ys, and what those require in their plugin.yaml (docs/plugins.md, \"Turning plugins on\"). Add the folder's name to `requires: [...]`, or remove the folder. Only where the host can see the game's folder (`gay lint`, the LSP and the desktop editor).",
    },
    Rule {
        id: "scene-script",
        group: "correctness",
        kind: "correctness",
        level: None,
        summary: "a scene entity's `script:` that no defscript in the game defines",
        explain: "An entity with `script: door` runs the hooks of `defscript door:` (docs/prelude/script.md). With no such defscript the entity does nothing, quietly. Define it, fix the name, or drop the key. The scenes and prefabs are read from the game's folder, so only `gay lint`, the LSP and the desktop editor check them; the editor's Check scripts finds the same.",
    },
    Rule {
        id: "scene-prop",
        group: "suspicious",
        kind: "suspicious",
        level: None,
        summary: "a scene entity's prop that doesn't fit its script's `props::` schema",
        explain: "A defscript's `props::` gives each prop a type (number, int, bool, string, entity) or `options`. A value of another type, an option not listed, or an entity prop naming an id the scene doesn't have reaches the script as it is, which then misbehaves. Props from the entity's prefab count too.",
    },
    Rule {
        id: "scene-listens",
        group: "suspicious",
        kind: "suspicious",
        level: None,
        summary: "a scene entity's `listens` that can't work: no such sender, no `on-` hook, or an event the sender doesn't emit",
        explain: "`listens: {opened: [door1]}` sends door1's opened events to the entity's `on-opened` hook (or the hook `as:` names). A sender id not in the scene is silently skipped at run time, a missing hook drops the event, and a sender whose script lists `emits::` without that event never sends it. `all`, `..` and `*` aren't checked. The script's own `listens::` count too.",
    },
    Rule {
        id: "plugin-prefix",
        group: "engine",
        kind: "engine",
        level: None,
        summary: "a public name in one of the game's plugins that doesn't start with the plugin's prefix",
        explain: "Every plugin shares one namespace with the game, the prelude and the other plugins, so a plugin's public names start with its prefix: `trail/push` or `trail-push` in plugins/trail (docs/plugins.md, \"Names\"). The prefix is the plugin's name, or what `prefix:` in its plugin.yaml says (a name or a list). `defn-` names are private and exempt. `gay pkg publish` refuses a plugin with such names. Only for the game's own plugins/ folders.",
    },
    Rule {
        id: "plugin-seed",
        group: "engine",
        kind: "engine",
        level: None,
        summary: "a plugin that rolls with the game's own seed (`roll-int(s ..)`), which changes every later roll of the game",
        explain: "`roll` and the `roll-*` helpers move `state.seed` on, so a plugin that rolls on the state the game passes it changes the game's later rolls: one spark more, and the loot is another. The same seed then plays differently after an update of the plugin, and old recordings no longer match. `roll-on(s \"trail\" roll-int 1 6)` rolls on a stream of the plugin's own and leaves `state.seed` alone (docs/prelude/rng.md, \"Streams\"). A map of the plugin's own with its own `\"seed\"` is fine too, and so is a function given to `roll-on` in the same file. A plugin that is meant to use the game's seed (a level maker such as `procgen`) turns the rule off: `# lint: allow(plugin-seed)`, or `paths:` in the game's lint.yaml.",
    },
    Rule {
        id: "webhook-address",
        group: "engine",
        kind: "engine",
        level: None,
        summary: "a Discord webhook's address written in the code",
        explain: "Whoever has a webhook's address can post to its channel, and a game's files, bundles and repository are read by others. Name the server in config (`http: {servers: {share/reports: null}}`), start the game with `--server share/reports=https://discord.com/api/webhooks/...` and read it from `env.servers` (docs/plugins/share.md). An address that was committed or shipped is known: delete that webhook in Discord and make a new one.",
    },
    Rule {
        id: "secret-compare",
        group: "engine",
        kind: "engine",
        level: Some(Level::Error),
        summary: "a gay-server app's secret compared with `==` or read as text",
        explain: "`req.secrets.NAME` is a handle, not the secret (docs/server.md, \"Secrets: keys the app never reads\"). `==` on it compares the handle's text, so it is false for the real key, and `includes?`, `count` or `subs` read the handle. Compare with `ask(same-secret(req.secrets.NAME given))`, which also takes the same time whatever the two hold. Only a secret read where it is used is seen (`req.secrets.NAME`, `get(req.secrets \"NAME\")`), not one kept in a name first.",
    },
    Rule {
        id: "secret-in-env",
        group: "engine",
        kind: "engine",
        level: None,
        summary: "a name in a gay-server app's `env:` that reads like a secret",
        explain: "A name under app.yaml `env:` is a setting: its value is in `req.env`, where a bug or a log line can show it. A key, token or password goes under `secrets:`, where the app holds only a handle (docs/server.md, \"Secrets: keys the app never reads\"). The rule goes by the name: one with SECRET, TOKEN or PASSWORD in it, or that ends in KEY. Turn it off in lint.yaml when such a name is a public setting.",
    },
    Rule {
        id: "unknown-effect",
        group: "engine",
        kind: "engine",
        level: None,
        summary: "a map handed to `fx` with no key the engine reads as an effect",
        explain: "`fx(s {\"soudn\" \"hit\"})` does nothing when the game runs (the console says \"unknown effect\"). The lint names the nearest effect key (`sound`). Only maps written out in the `fx` call are checked; effects made by functions such as `play-sound` are not. The effect keys are docs/game-api.md's table under `update`.",
    },
    Rule {
        id: "bool-if",
        group: "style",
        kind: "style",
        level: None,
        summary: "`if(c true false)` for `boolean(c)`, `if(c false true)` for `not(c)`",
        explain: "Write `boolean(c)` or `not(c)`. `gay lint --fix` (or the editor's code action) rewrites it when the call is on one line.",
    },
    Rule {
        id: "when-for-if-nil",
        group: "style",
        kind: "style",
        level: Some(Level::Off),
        summary: "`if(c x nil)` for `when(c x)`",
        explain: "`when` says there is no else. `gay lint --fix` (or the editor's code action) rewrites it when the call is on one line.",
    },
    Rule {
        id: "vec-of-map",
        group: "style",
        kind: "style",
        level: None,
        summary: "`vec(map(...))` for `mapv(...)`, `vec(filter(...))` for `filterv(...)`",
        explain: "`mapv` and `filterv` make the vector in one step, without a lazy sequence between. `gay lint --fix` (or the editor's code action) rewrites it when the call is on one line.",
    },
    Rule {
        id: "get-in",
        group: "style",
        kind: "style",
        level: None,
        summary: "`get(get(m a) b)` for `get-in(m [a b])`",
        explain: "`get-in` reads a path in one call, and takes a default for the whole path. `gay lint --fix` (or the editor's code action) rewrites it when the call is on one line.",
    },
    Rule {
        id: "seq-for-not-empty",
        group: "style",
        kind: "style",
        level: None,
        summary: "`not(empty?(x))` for `seq(x)`",
        explain: "As a test, `seq(x)` is the usual way to say \"has items\". It gives the sequence or nil rather than true or false, so there is no automatic fix.",
    },
    Rule {
        id: "empty-for-count-zero",
        group: "style",
        kind: "style",
        level: None,
        summary: "`count(x) == 0` for `empty?(x)`",
        explain: "`empty?` stops at the first item, where `count` walks a lazy sequence to its end.",
    },
    Rule {
        id: "defn-of-asks",
        group: "style",
        kind: "style",
        level: None,
        summary: "a `defn` whose whole body is one `asks:` block, for `defasks`",
        explain: "`defasks load(path):` is `defn load(path):` with its whole body in an `asks:` block (docs/server.md, \"Asks blocks\"): its first line says that it waits, and the body moves two spaces to the left. `defasks-` does the same for `defn-`. Only in servers and scripts, which have `asks:`.",
    },
    Rule {
        id: "single-do",
        group: "complexity",
        kind: "complexity",
        level: None,
        summary: "a `do` around one form",
        explain: "`do` runs several forms for their effects; around one it does nothing. `gay lint --fix` (or the editor's code action) rewrites it when the call is on one line.",
    },
    Rule {
        id: "redundant-str",
        group: "complexity",
        kind: "complexity",
        level: None,
        summary: "`str(\"text\")` for the string itself",
        explain: "`str` of one string literal is that string. `gay lint --fix` (or the editor's code action) rewrites it when the call is on one line.",
    },
    Rule {
        id: "reduce-conj",
        group: "complexity",
        kind: "complexity",
        level: None,
        summary: "`reduce(conj acc xs)` for `into(acc xs)`",
        explain: "`into` does the same, faster (it builds the collection in place). `gay lint --fix` (or the editor's code action) rewrites it when the call is on one line.",
    },
    Rule {
        id: "nested-when",
        group: "complexity",
        kind: "complexity",
        level: None,
        summary: "a `when` whose whole body is another `when`",
        explain: "`when(a when(b x))` is `when(a && b: x)`, one test with one body.",
    },
    Rule {
        id: "trailing-whitespace",
        group: "layout",
        kind: "layout",
        level: None,
        summary: "spaces or tabs at the end of a line",
        explain: "Invisible, and noise in diffs. `gay fmt` removes them (not inside `|` and `>` text blocks, where they are text).",
    },
    Rule {
        id: "crlf",
        group: "layout",
        kind: "layout",
        level: None,
        summary: "CRLF (\\r\\n) line ends",
        explain: "Use LF line ends, as the rest of the engine's files do. `gay fmt` turns them into LF.",
    },
    Rule {
        id: "final-newline",
        group: "layout",
        kind: "layout",
        level: None,
        summary: "no newline at the end of the file",
        explain: "Tools that join or append files expect one. `gay fmt` adds it.",
    },
    Rule {
        id: "trailing-blank-lines",
        group: "layout",
        kind: "layout",
        level: None,
        summary: "blank lines at the end of the file",
        explain: "`gay fmt` removes them.",
    },
    Rule {
        id: "long-line",
        group: "layout",
        kind: "layout",
        level: None,
        summary: "a line longer than the limit (only with one)",
        explain: "Only checked with a limit: `gay lint --max-line N`, or `long-line: {max: N}` in lint.yaml.",
    },
    Rule {
        id: "lint-config",
        group: "correctness",
        kind: "config",
        level: Some(Level::Warning),
        summary: "lint.yaml names a rule, group or level that doesn't exist",
        explain: "The rest of lint.yaml still applies. `gay lint --rules` lists the rules and groups.",
    },
];

pub fn rule(id: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.id == id)
}

pub fn group(id: &str) -> Option<&'static Group> {
    GROUPS.iter().find(|g| g.id == id)
}

/// A rule's level before any configuration.
pub fn default_level(r: &Rule) -> Level {
    r.level.unwrap_or_else(|| group(r.group).map_or(Level::Warning, |g| g.level))
}

/// The rules and groups as data (the `rules` code request).
pub fn rules_json() -> Json {
    let groups: Vec<Json> = GROUPS.iter().map(|g| json!({"id": g.id, "level": g.level.name(), "what": g.what})).collect();
    let mut rules: Vec<Json> = RULES
        .iter()
        .map(|r| json!({"id": r.id, "group": r.group, "kind": r.kind, "level": default_level(r).name(), "summary": r.summary, "explain": r.explain}))
        .collect();
    // The native plugins' rules (`yarn/bad-script`).
    for (id, r) in crate::plugins::rules() {
        let level = group(r.group).map_or(Level::Warning, |g| g.level);
        rules.push(json!({"id": id, "group": r.group, "kind": "plugin", "level": level.name(), "summary": r.summary, "explain": r.explain}));
    }
    json!({"groups": groups, "rules": rules})
}

/// Levels set by name (a rule's or a group's).
#[derive(Clone, Debug, Default)]
struct Levels {
    rules: HashMap<String, Level>,
    groups: HashMap<String, Level>,
}

impl Levels {
    fn get(&self, id: &str, group: &str) -> Option<Level> {
        self.rules.get(id).or_else(|| self.groups.get(group)).copied()
    }
}

/// The game's lint.yaml, and command-line overrides, read.
#[derive(Clone, Debug, Default)]
pub struct Config {
    overrides: Levels,
    all: Levels,
    /// A rule's options (`long-line: {max: 120}`).
    options: HashMap<String, Json>,
    /// Path patterns and what they set, in the file's order.
    paths: Vec<(String, Levels)>,
    /// What lint.yaml gets wrong.
    pub problems: Vec<String>,
    /// lint.yaml's `custom` rules (custom.rs), the game's then its packages'.
    pub custom: Vec<crate::custom::Custom>,
    /// `lint-as`: a game's or package's macro checked as the built-in form
    /// it works like (`my-defsystem: defn`).
    pub lint_as: HashMap<String, String>,
}

/// The forms `lint-as` can name.
pub const LINT_AS_FORMS: &[&str] = &["defn", "defn-", "def", "fn", "let", "when", "do", "loop", "for", "doseq"];

/// Read a `lint-as` map into into, saying what is wrong in probs.
fn read_lint_as(v: &Json, into: &mut HashMap<String, String>, probs: &mut Vec<String>, keep: bool) {
    let Some(m) = v.as_object() else {
        probs.push("lint-as should be a map of macro names to built-in forms (my-defsystem: defn)".to_string());
        return;
    };
    for (name, to) in m {
        // A package's lint.yaml can't make `defn` or `let` read as another form.
        if LINT_AS_FORMS.contains(&name.as_str()) {
            probs.push(format!("lint-as.{name}: {name} is a built-in form, not a macro"));
            continue;
        }
        match to.as_str() {
            Some(t) if LINT_AS_FORMS.contains(&t) => {
                if !(keep && into.contains_key(name)) {
                    into.insert(name.clone(), t.to_string());
                }
            }
            _ => probs.push(format!("lint-as.{name}: {to} is not one of {}", LINT_AS_FORMS.join(", "))),
        }
    }
}

impl Config {
    /// Read lint.yaml's map (`{"error" why}` when it didn't parse) and the
    /// overrides ({rule-or-group: level}).
    pub fn from_json(file: Option<&Json>, overrides: Option<&Json>) -> Config {
        let mut c = Config::default();
        if let Some(o) = overrides.and_then(Json::as_object) {
            for (name, l) in o {
                let mut probs = Vec::new();
                set(&mut c.overrides, name, l, &mut probs, &mut c.options);
                c.problems.extend(probs.into_iter().map(|p| format!("command line: {p}")));
            }
        }
        let Some(file) = file else { return c };
        if let Some(e) = file.get("error").and_then(Json::as_str) {
            c.problems.push(format!("lint.yaml doesn't parse, so it is ignored: {e}"));
            return c;
        }
        if file.is_null() {
            return c;
        }
        let Some(m) = file.as_object() else {
            c.problems.push("lint.yaml should be a map (groups, rules, paths, custom, lint-as)".to_string());
            return c;
        };
        let mut options = HashMap::new();
        let mut probs = Vec::new();
        for (k, v) in m {
            match k.as_str() {
                "groups" | "rules" => match v.as_object() {
                    Some(o) => {
                        for (name, l) in o {
                            if k == "groups" && rule(name).is_some() {
                                probs.push(format!("{name} is a rule: put it under rules"));
                            } else if k == "rules" && group(name).is_some() {
                                probs.push(format!("{name} is a group: put it under groups"));
                            }
                            set(&mut c.all, name, l, &mut probs, &mut options);
                        }
                    }
                    None => probs.push(format!("{k} should be a map of names to levels")),
                },
                "paths" => match v.as_object() {
                    Some(o) => {
                        for (pat, sub) in o {
                            let mut lv = Levels::default();
                            for (sk, sv) in sub.as_object().into_iter().flatten() {
                                if sk != "rules" && sk != "groups" {
                                    probs.push(format!("paths.{pat}: unknown key {sk} (rules, groups)"));
                                    continue;
                                }
                                for (name, l) in sv.as_object().into_iter().flatten() {
                                    let mut opts = HashMap::new();
                                    set(&mut lv, name, l, &mut probs, &mut opts);
                                    if !opts.is_empty() {
                                        probs.push(format!("paths.{pat}: {name}'s options only apply under the top-level rules, so they are ignored here"));
                                    }
                                }
                            }
                            c.paths.push((pat.clone(), lv));
                        }
                    }
                    None => probs.push("paths should be a map of path patterns".to_string()),
                },
                "custom" => c.custom = crate::custom::parse(v, &mut probs),
                "lint-as" => read_lint_as(v, &mut c.lint_as, &mut probs, false),
                other => probs.push(format!("unknown key {other} (groups, rules, paths, custom, lint-as)")),
            }
        }
        c.options = options.into_iter().chain(std::mem::take(&mut c.options)).collect();
        c.problems.extend(probs);
        c
    }

    /// A rule's level in the file at path.
    pub fn level(&self, path: &str, id: &str) -> Level {
        let (group, default) = match (rule(id), self.custom(id)) {
            (Some(r), _) => (r.group, default_level(r)),
            (None, Some(c)) => (c.group.as_str(), c.level.unwrap_or_else(|| group(&c.group).map_or(Level::Warning, |g| g.level))),
            _ => return Level::Warning,
        };
        if let Some(l) = self.overrides.get(id, group) {
            return l;
        }
        for (pat, lv) in self.paths.iter().rev() {
            if glob(pat, path)
                && let Some(l) = lv.get(id, group)
            {
                return l;
            }
        }
        self.all.get(id, group).unwrap_or(default)
    }

    /// Add a plugin's lint.yaml (name's, already parsed): its `custom`
    /// rules (named `name/...`) and its `lint-as` (the game's own wins).
    /// Its levels are the game's to set, so other keys are said and left.
    pub fn add_package(&mut self, name: &str, file: &Json) {
        let mut probs = Vec::new();
        if let Some(e) = file.get("error").and_then(Json::as_str) {
            probs.push(format!("lint.yaml doesn't parse, so it is ignored: {e}"));
        } else if let Some(m) = file.as_object() {
            for (k, v) in m {
                match k.as_str() {
                    "custom" => {
                        for r in crate::custom::parse_for(v, &mut probs, Some(name)) {
                            if self.custom.iter().any(|c| c.id == r.id) {
                                probs.push(format!("custom rule {}: the game defines it too, and the game's is used", r.id));
                            } else {
                                self.custom.push(r);
                            }
                        }
                    }
                    "lint-as" => read_lint_as(v, &mut self.lint_as, &mut probs, true),
                    other => probs.push(format!("{other}: a plugin's lint.yaml has only custom and lint-as (levels are the game's)")),
                }
            }
        }
        self.problems.extend(probs.into_iter().map(|p| format!("plugin {name}: {p}")));
    }

    /// Add the native plugins' rules (gay-plugin `NativeRule`), as custom
    /// rules `plugin/id`. A game's own rule of the same id wins.
    pub fn add_plugins(&mut self) {
        for p in crate::plugins::all() {
            for r in p.rules() {
                match crate::custom::native(p.name(), r) {
                    Ok(c) if self.custom.iter().any(|g| g.id == c.id) => {}
                    Ok(c) => self.custom.push(c),
                    Err(e) => self.problems.push(format!("plugin rule {e}, so it is off")),
                }
            }
        }
    }

    /// The custom rule called id.
    pub fn custom(&self, id: &str) -> Option<&crate::custom::Custom> {
        self.custom.iter().find(|c| c.id == id)
    }

    /// A rule's option (`max` for long-line).
    pub fn option(&self, id: &str, key: &str) -> Option<&Json> {
        self.options.get(id)?.get(key)
    }
}

/// Set name (a rule or a group) to the level l says: a level's name, or
/// a map with `level` and the rule's options.
fn set(lv: &mut Levels, name: &str, l: &Json, probs: &mut Vec<String>, options: &mut HashMap<String, Json>) {
    let level = match l {
        Json::String(s) => Level::parse(s),
        Json::Bool(false) => Some(Level::Off),
        Json::Object(o) => {
            if rule(name).is_some() {
                let opts: serde_json::Map<String, Json> = o.iter().filter(|(k, _)| *k != "level").map(|(k, v)| (k.clone(), v.clone())).collect();
                if !opts.is_empty() {
                    options.insert(name.to_string(), Json::Object(opts));
                }
            }
            match o.get("level") {
                Some(Json::String(s)) => Level::parse(s),
                None => rule(name).map(default_level),
                _ => None,
            }
        }
        _ => None,
    };
    let Some(level) = level else {
        probs.push(format!("{name}: {l} is not a level (off, info, warning, error)"));
        return;
    };
    if rule(name).is_some() {
        lv.rules.insert(name.to_string(), level);
    } else if group(name).is_some() {
        lv.groups.insert(name.to_string(), level);
    } else if name.contains('/') {
        // A custom rule (game/rule, package/rule): kept for when it exists.
        lv.rules.insert(name.to_string(), level);
    } else {
        probs.push(format!("no rule or group is called {name}"));
    }
}

/// Whether path matches pattern, where `*` matches any run of characters
/// (`/` too) and `?` one.
pub fn glob(pattern: &str, path: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = path.chars().collect();
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < s.len() {
        if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            i += 1;
            mark = j;
        } else if let Some(st) = star {
            i = st + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

/// The `# lint: allow(...)` comments of a file: which names (rules or
/// groups) each line allows.
pub struct Allows {
    lines: Vec<Vec<String>>,
}

impl Allows {
    pub fn new(text: &str) -> Allows {
        let src: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
        let mut lines: Vec<Vec<String>> = vec![Vec::new(); src.len()];
        let indent = |l: &str| l.len() - l.trim_start_matches(' ').len();
        for (i, l) in src.iter().enumerate() {
            let Some(names) = allow_names(l) else { continue };
            if !l.trim_start().starts_with('#') {
                lines[i].extend(names);
                continue;
            }
            // On its own line: the next code line and the lines under it.
            let Some(first) = (i + 1..src.len()).find(|&k| !src[k].trim().is_empty() && !src[k].trim_start().starts_with('#')) else { continue };
            let base = indent(src[first]);
            let mut end = first;
            for (k, s) in src.iter().enumerate().skip(first + 1) {
                if s.trim().is_empty() || s.trim_start().starts_with('#') || indent(s) > base {
                    end = k;
                } else {
                    break;
                }
            }
            for line in &mut lines[first..=end] {
                line.extend(names.iter().cloned());
            }
        }
        Allows { lines }
    }

    /// Whether the rule is allowed on line (1-based).
    pub fn allows(&self, line: u32, r: &Rule) -> bool {
        self.allows_id(line, r.id, r.group)
    }

    /// Whether the rule id in group is allowed on line (a custom rule's).
    pub fn allows_id(&self, line: u32, id: &str, group: &str) -> bool {
        self.lines
            .get((line as usize).wrapping_sub(1))
            .is_some_and(|ns| ns.iter().any(|n| n == id || n == group))
    }
}

/// The names in a line's `# lint: allow(a, b)` comment.
fn allow_names(line: &str) -> Option<Vec<String>> {
    let at = line.find("# lint: allow(")?;
    let rest = &line[at + "# lint: allow(".len()..];
    let close = rest.find(')')?;
    Some(rest[..close].split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect())
}

/// What of a `lint` answer is said when a game loads, one line each (`warning: main.ys:12:
/// cell-center replaces the prelude's cell-center [shadow-prelude]`): the `correctness` rules
/// and the `shadow` ones. `gay run`, `test` and `shot` print them, and the browser's play page.
pub fn load_lines(answer: &Json) -> Vec<String> {
    let problems = answer["problems"].as_array().into_iter().flatten();
    problems
        .filter(|p| p["kind"] == "shadow" || p["group"] == "correctness")
        .map(|p| {
            let s = |k: &str| p[k].as_str().unwrap_or("");
            format!("{}: {}:{}: {} [{}]", s("severity"), s("file"), p["line"], s("msg"), s("rule"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_as_names_macros_and_the_game_s_wins() {
        let mut c = Config::from_json(Some(&json!({"lint-as": {"defsystem": "defn", "let": "do", "mine": "class"}})), None);
        assert_eq!(c.lint_as.get("defsystem").map(String::as_str), Some("defn"));
        assert!(!c.lint_as.contains_key("let") && !c.lint_as.contains_key("mine"), "{:?}", c.lint_as);
        assert!(c.problems.iter().any(|p| p.contains("let is a built-in form")), "{:?}", c.problems);
        c.problems.clear();
        c.add_package("ecs", &json!({"lint-as": {"defsystem": "fn", "defn": "fn", "query": "for"}}));
        assert_eq!(c.lint_as.get("defsystem").map(String::as_str), Some("defn"), "the game's own");
        assert_eq!(c.lint_as.get("query").map(String::as_str), Some("for"));
        assert!(!c.lint_as.contains_key("defn"));
        assert!(c.problems.iter().any(|p| p.starts_with("plugin ecs: lint-as.defn")), "{:?}", c.problems);
    }

    #[test]
    fn every_rule_is_in_a_group_and_unique() {
        for r in RULES {
            assert!(group(r.group).is_some(), "{}", r.id);
            assert_eq!(RULES.iter().filter(|x| x.id == r.id).count(), 1, "{}", r.id);
            assert!(group(r.id).is_none(), "{} is a group name too", r.id);
        }
        assert_eq!(default_level(rule("unknown-name").unwrap()), Level::Error);
        assert_eq!(default_level(rule("unused-local").unwrap()), Level::Warning);
        assert_eq!(default_level(rule("lint-config").unwrap()), Level::Warning);
    }

    #[test]
    fn levels_from_the_file_paths_and_overrides() {
        let file = json!({
            "groups": {"suspicious": "error", "layout": "off"},
            "rules": {"unused-local": "info", "long-line": {"level": "warning", "max": 100}},
            "paths": {"tests/*.ys": {"rules": {"unused-local": "off"}}},
        });
        let c = Config::from_json(Some(&file), None);
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!(c.level("main.ys", "unused-local"), Level::Info, "a rule beats its group");
        assert_eq!(c.level("tests/a.ys", "unused-local"), Level::Off, "a path beats the rest");
        assert_eq!(c.level("main.ys", "shadow-core"), Level::Error, "the group's level");
        assert_eq!(c.level("main.ys", "trailing-whitespace"), Level::Off);
        assert_eq!(c.level("main.ys", "long-line"), Level::Warning);
        assert_eq!(c.option("long-line", "max"), Some(&json!(100)));
        assert_eq!(c.level("main.ys", "unknown-name"), Level::Error, "untouched: the default");
        let o = Config::from_json(Some(&file), Some(&json!({"suspicious": "warning", "unused-local": "error"})));
        assert_eq!(o.level("tests/a.ys", "unused-local"), Level::Error, "the command line beats the file");
        assert_eq!(o.level("main.ys", "shadow-core"), Level::Warning);
    }

    #[test]
    fn mistakes_in_the_file_are_reported_and_the_rest_applies() {
        let file = json!({"rules": {"no-such": "off", "unused-local": "loud", "my-game/x": "error"}, "groups": {"perf": "off"}, "extra": 1});
        let c = Config::from_json(Some(&file), None);
        assert_eq!(c.problems.len(), 3, "{:?}", c.problems);
        assert!(c.problems.iter().any(|p| p.contains("no rule or group is called no-such")));
        assert!(c.problems.iter().any(|p| p.contains("not a level")));
        assert!(c.problems.iter().any(|p| p.contains("unknown key extra")));
        assert_eq!(c.level("main.ys", "unused-local"), Level::Warning);
        let bad = Config::from_json(Some(&json!({"error": "bad indentation"})), None);
        assert!(bad.problems[0].contains("doesn't parse"));
        assert!(Config::from_json(Some(&json!(null)), None).problems.is_empty(), "an empty file");
        let opts = Config::from_json(Some(&json!({"paths": {"a.ys": {"rules": {"long-line": {"max": 80}}}}})), None);
        assert!(opts.problems.iter().any(|p| p.contains("options only apply")), "{:?}", opts.problems);
        assert_eq!(opts.option("long-line", "max"), None);
    }

    #[test]
    fn globs() {
        assert!(glob("tests/*.ys", "tests/a.ys"));
        assert!(glob("*.ys", "src/a.ys"));
        assert!(glob("src/?.ys", "src/a.ys"));
        assert!(!glob("tests/*.ys", "main.ys"));
        assert!(glob("main.ys", "main.ys"));
    }

    #[test]
    fn allow_comments() {
        let text = "x =: 1  # lint: allow(unused-local)\n# lint: allow(suspicious, layout)\ndefn f():\n  y =: 2\n\n  =>: 3\ndefn g(): 4\n";
        let a = Allows::new(text);
        let un = rule("unused-local").unwrap();
        let tw = rule("trailing-whitespace").unwrap();
        assert!(a.allows(1, un));
        assert!(!a.allows(1, tw));
        assert!(a.allows(4, un), "under the comment's defn, by group");
        assert!(a.allows(6, tw));
        assert!(!a.allows(7, un), "the next defn is not");
        assert!(!a.allows(99, un));
    }
}
