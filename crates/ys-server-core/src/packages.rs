//! The built-in packages (`packages/<name>/`) a gay-server app can load with
//! app.yaml `requires: [name]`: those that need nothing from the engine, only
//! the server prelude. A native plugin's name (`markdown`) works there too:
//! every isolate has the native plugins already, so it loads nothing and
//! only says the app uses it. Each one's `.ys` files are built in, as the engine
//! builds them into games (build/prelude.rs), so a one-file build and the
//! Workers module have them too.

/// A built-in package: its name, the packages its plugin.yaml `requires`,
/// and its top-level `.ys` files.
pub struct Package {
    pub name: &'static str,
    pub requires: &'static [&'static str],
    pub files: &'static [(&'static str, &'static str)],
}

pub const PACKAGES: &[Package] = &[
    Package {
        name: "template",
        requires: &[],
        files: &[("05-template.ys", include_str!("../../../packages/template/05-template.ys"))],
    },
    Package {
        name: "html",
        requires: &["template"],
        files: &[("10-html.ys", include_str!("../../../packages/html/10-html.ys"))],
    },
];

/// The packages `names` ask for and the ones they require, each once:
/// their files in load order (by file name, as a game loads them).
pub fn files_for(names: &[String]) -> Result<Vec<(&'static str, &'static str)>, String> {
    let mut seen: Vec<&Package> = Vec::new();
    let mut todo: Vec<String> = names.to_vec();
    while let Some(n) = todo.pop() {
        if seen.iter().any(|p| p.name == n) {
            continue;
        }
        let Some(p) = PACKAGES.iter().find(|p| p.name == n) else {
            if ysc_host::plugins::names().contains(&n.as_str()) {
                continue;
            }
            let known: Vec<&str> = PACKAGES.iter().map(|p| p.name).chain(ysc_host::plugins::names()).collect();
            return Err(format!("app.yaml: requires names {n:?}, which gay-server doesn't have (it has: {})", known.join(", ")));
        };
        todo.extend(p.requires.iter().map(|r| r.to_string()));
        seen.push(p);
    }
    let mut files: Vec<(&str, &str)> = seen.iter().flat_map(|p| p.files.iter().copied()).collect();
    files.sort_by_key(|f| f.0);
    Ok(files)
}

/// A package file as YS code. Like plugin files, they have no `!ys-0` line;
/// putting it in place of the first line (a `#` comment in every package)
/// keeps error line numbers the file's own.
pub fn as_ys(src: &str) -> String {
    match src.split_once('\n') {
        _ if src.starts_with("!ys") => src.to_string(),
        Some((first, rest)) if first.starts_with('#') => format!("!ys-0\n{rest}"),
        _ => format!("!ys-0\n{src}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_and_unknown_names() {
        assert!(files_for(&[]).unwrap().is_empty());
        let f = files_for(&["template".into(), "template".into()]).unwrap();
        assert_eq!(f.iter().map(|f| f.0).collect::<Vec<_>>(), ["05-template.ys"]);
        // html brings template, which loads first.
        let f = files_for(&["html".into()]).unwrap();
        assert_eq!(f.iter().map(|f| f.0).collect::<Vec<_>>(), ["05-template.ys", "10-html.ys"]);
        let e = files_for(&["hex".into()]).unwrap_err();
        assert!(e.contains("\"hex\"") && e.contains("template") && e.contains("markdown"), "{e}");
        // A native plugin is in every isolate already: no files.
        let f = files_for(&["markdown".into(), "html".into()]).unwrap();
        assert_eq!(f.iter().map(|f| f.0).collect::<Vec<_>>(), ["05-template.ys", "10-html.ys"]);
    }

    /// The table agrees with each package's plugin.yaml `requires`.
    #[test]
    fn requires_match_plugin_yaml() {
        for p in PACKAGES {
            let path = format!("{}/../../packages/{}/plugin.yaml", env!("CARGO_MANIFEST_DIR"), p.name);
            let text = std::fs::read_to_string(&path).unwrap();
            let v: serde_json::Value = serde_yaml_ng::from_str(&text).unwrap();
            let want: Vec<&str> = v.get("requires").and_then(|r| r.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
            assert_eq!(p.requires, want.as_slice(), "{}", p.name);
        }
    }
}
