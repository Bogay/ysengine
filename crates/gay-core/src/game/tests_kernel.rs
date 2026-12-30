//! `defkernel` in a game: what can't be a kernel stops the load, and hot reload keeps kernels
//! up to date.

use super::tests::write_and_bump_mtime;
use super::*;

const MAIN: &str = "!ys-0\ndefn init(env):: {n: 1.5}\ndefn update(s in): merge(s {\"n\" grow(s.n)})\ndefn view(s): vector()\n";

fn game(name: &str, grow: &str) -> (PathBuf, Game) {
    let dir = gay_test_tmp::dir().join(format!("gay-kernel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("main.ys"), MAIN).unwrap();
    std::fs::write(dir.join("src/10-by.ys"), "!ys-0\ndefn by(): 2.0\n").unwrap();
    std::fs::write(dir.join("src/20-grow.ys"), format!("!ys-0\n{grow}\n")).unwrap();
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    (dir, game)
}

#[test]
fn a_function_that_cannot_be_a_kernel_stops_the_load() {
    let (dir, game) = game("bad", "defkernel grow(n):\n  n * count(str(n))");
    let e = game.error.clone().unwrap_or_default();
    assert!(e.contains("grow can't be a kernel: it can't use str"), "{e}");
    assert!(e.starts_with("src/20-grow.ys:"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_hot_reload_changes_the_kernels_that_use_the_code() {
    let (dir, mut game) = game("reload", "defkernel grow(n): n * by()");
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["n"], 3.0);
    write_and_bump_mtime(&dir.join("src/10-by.ys"), "!ys-0\ndefn by(): 10.0\n", 2);
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["n"], 30.0);
    // A mistake in a function the kernel calls is the kernel's, and fixing it goes on.
    write_and_bump_mtime(&dir.join("src/10-by.ys"), "!ys-0\ndefn by(): count(str(1.5))\n", 4);
    assert!(game.poll_reload());
    let e = game.error.clone().unwrap_or_default();
    assert!(e.contains("grow can't be a kernel"), "{e}");
    write_and_bump_mtime(&dir.join("src/10-by.ys"), "!ys-0\ndefn by(): 0.5\n", 6);
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["n"], 15.0);
    let _ = std::fs::remove_dir_all(&dir);
}
