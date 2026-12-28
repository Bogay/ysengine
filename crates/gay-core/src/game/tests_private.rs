//! A plugin's `defn-` names are its own (gay_ys::private), in a loaded game
//! and over hot reloads.

use super::tests::*;
use super::*;

/// Two plugins with a private `step` each, and a game with a `step` of its
/// own; plugin a's second file uses the first one's.
fn game_dir(test: &str) -> PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-private-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (file, text) in [
        ("plugins/a/10-a.ys", "!ys-0\ndefn a/x(n): step(n)\ndefn- step(n): n + 1\n"),
        ("plugins/a/20-a.ys", "!ys-0\ndefn a/y(n): step(n) * 10\n"),
        ("plugins/b/10-b.ys", "!ys-0\ndefn- step(n): n + 100\ndefn b/x(n): step(n)\n"),
        ("src/10-own.ys", "!ys-0\ndefn- half(n): n / 2\n"),
        (
            "main.ys",
            "!ys-0\ndefn config():: {requires: [a, b]}\ndefn step(): 5\ndefn init(env):: {n: 0}\n\
             defn update(s in): assoc(s \"n\" vector(a/x(1) a/y(1) b/x(1) step() half(8)))\ndefn view(s): vector()\n",
        ),
    ] {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

fn after_a_tick(game: &mut Game) -> Value {
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.error, None);
    game.state()["n"].clone()
}

#[test]
fn each_plugin_calls_its_own_private_function() {
    let dir = game_dir("own");
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert_eq!(game.error, None);
    assert_eq!(after_a_tick(&mut game), json!([2, 20, 101, 5, 4]));

    // Reloading one plugin's file changes its private function alone.
    write_and_bump_mtime(&dir.join("plugins/b/10-b.ys"), "!ys-0\ndefn- step(n): n + 200\ndefn b/x(n): step(n)\n", 2);
    assert!(game.poll_reload());
    assert_eq!(after_a_tick(&mut game), json!([2, 20, 201, 5, 4]));

    // A new private name: the file still shares its others with the plugin.
    write_and_bump_mtime(&dir.join("plugins/a/10-a.ys"), "!ys-0\ndefn a/x(n): stride(n)\ndefn- stride(n): n + 3\ndefn- step(n): n + 2\n", 4);
    assert!(game.poll_reload());
    assert_eq!(after_a_tick(&mut game), json!([4, 30, 201, 5, 4]));

    // A whole reload that fails (a new file with a typo) keeps what is
    // private: the plugin's next good file still finds the others' names.
    std::fs::write(dir.join("src/20-new.ys"), "!ys-0\ndefn oops(: 1\n").unwrap();
    assert!(game.poll_reload());
    assert!(game.error.is_some());
    write_and_bump_mtime(&dir.join("src/20-new.ys"), "!ys-0\nfine =: 1\n", 6);
    write_and_bump_mtime(&dir.join("plugins/a/20-a.ys"), "!ys-0\ndefn a/y(n): step(n) * 100\n", 6);
    assert!(game.poll_reload());
    assert_eq!(after_a_tick(&mut game), json!([4, 300, 201, 5, 4]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_game_that_calls_a_plugins_private_function_is_told_whose_it_is() {
    let dir = game_dir("call");
    std::fs::write(dir.join("main.ys"), "!ys-0\ndefn config():: {requires: [a]}\ndefn init(env):: {n: 0}\ndefn update(s in): assoc(s \"n\" step(1))\ndefn view(s): vector()\n").unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert_eq!(game.error, None);
    game.update(&json!({"dt": 0.0}));
    let e = game.error.clone().unwrap_or_default();
    assert!(e.contains("unknown symbol: step (step is private to plugin a, which defines it with defn-)") && e.contains("main.ys:4"), "{e}");

    // Making it public compiles the whole game again, state kept.
    write_and_bump_mtime(&dir.join("plugins/a/10-a.ys"), "!ys-0\ndefn a/x(n): step(n)\ndefn step(n): n + 1\n", 2);
    assert!(game.poll_reload());
    assert_eq!(after_a_tick(&mut game), json!(2));
    let _ = std::fs::remove_dir_all(&dir);
}
