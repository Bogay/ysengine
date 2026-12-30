//! The built-in plugins (`plugins/<name>/`) a gay-server app can load with
//! app.yaml `requires: [name]`: those that need nothing from the engine, only
//! the server prelude. A native plugin's name (`markdown`) works there too:
//! every isolate has the native plugins already, so it loads nothing and
//! only says the app uses it. Each one's `.ys` files are built in, as the engine
//! builds them into games (build/prelude.rs), so a one-file build and the
//! Workers module have them too. A package may ship SQL migrations
//! (`plugins/<name>/migrations/*.sql`) for its own tables: they run before
//! the app's, once each, named `<name>/<file>`.

/// A built-in plugin: its name, the packages its plugin.yaml `requires`,
/// and its `.ys` files.
pub struct Package {
    pub name: &'static str,
    pub requires: &'static [&'static str],
    pub files: &'static [(&'static str, &'static str)],
    /// Its `migrations/*.sql`, in name order: (file, SQL).
    pub migrations: &'static [(&'static str, &'static str)],
}

pub const PACKAGES: &[Package] = &[
    Package {
        name: "template",
        requires: &[],
        files: &[("05-template.ys", include_str!("../../../plugins/template/05-template.ys"))],
        migrations: &[],
    },
    Package {
        name: "html",
        requires: &["template"],
        files: &[("10-html.ys", include_str!("../../../plugins/html/10-html.ys"))],
        migrations: &[],
    },
    Package {
        name: "rate-limit",
        requires: &[],
        files: &[("10-rate-limit.ys", include_str!("../../../plugins/rate-limit/10-rate-limit.ys"))],
        migrations: &[],
    },
    Package {
        name: "admin",
        requires: &["rate-limit", "html"],
        files: &[
            ("30-admin.ys", include_str!("../../../plugins/admin/30-admin.ys")),
            ("35-admin-ways.ys", include_str!("../../../plugins/admin/35-admin-ways.ys")),
            ("40-admin-page.ys", include_str!("../../../plugins/admin/40-admin-page.ys")),
        ],
        migrations: &[
            ("001-admin.sql", include_str!("../../../plugins/admin/migrations/001-admin.sql")),
            ("002-passkeys.sql", include_str!("../../../plugins/admin/migrations/002-passkeys.sql")),
        ],
    },
    Package {
        name: "session",
        requires: &[],
        files: &[("10-session.ys", include_str!("../../../plugins/session/10-session.ys"))],
        migrations: &[],
    },
    Package {
        name: "auth",
        requires: &["session", "rate-limit"],
        files: &[
            ("20-auth.ys", include_str!("../../../plugins/auth/20-auth.ys")),
            ("30-auth-players.ys", include_str!("../../../plugins/auth/30-auth-players.ys")),
        ],
        migrations: &[
            ("001-accounts.sql", include_str!("../../../plugins/auth/migrations/001-accounts.sql")),
            ("002-players.sql", include_str!("../../../plugins/auth/migrations/002-players.sql")),
        ],
    },
    Package {
        name: "email",
        requires: &[],
        files: &[("10-email.ys", include_str!("../../../plugins/email/10-email.ys"))],
        migrations: &[],
    },
    Package {
        name: "email-link",
        requires: &["auth", "email"],
        files: &[("30-email-link.ys", include_str!("../../../plugins/email-link/30-email-link.ys"))],
        migrations: &[],
    },
    Package {
        name: "webdriver",
        requires: &[],
        // For `gay script` alone: it spawns the driver, which a server app can't.
        files: &[("10-webdriver.ys", include_str!("../../../plugins/webdriver/10-webdriver.ys"))],
        migrations: &[],
    },
    Package {
        name: "quick-match",
        requires: &[],
        // In a folder of its own: the top-level file is the game's half.
        files: &[("30-quick-match.ys", include_str!("../../../plugins/quick-match/server/30-quick-match.ys"))],
        migrations: &[("001-quick-match.sql", include_str!("../../../plugins/quick-match/migrations/001-quick-match.sql"))],
    },
    Package {
        name: "share",
        // It uses rate-limit, which app.yaml names too: plugin.yaml's
        // `requires` would load that into games.
        requires: &[],
        // As quick-match: the top-level files are the game's half.
        files: &[
            ("30-share.ys", include_str!("../../../plugins/share/server/30-share.ys")),
            ("40-share-screens.ys", include_str!("../../../plugins/share/server/40-share-screens.ys")),
        ],
        migrations: &[
            ("001-share.sql", include_str!("../../../plugins/share/migrations/001-share.sql")),
            ("002-share-screens.sql", include_str!("../../../plugins/share/migrations/002-share-screens.sql")),
        ],
    },
    Package {
        name: "cloud-save",
        // It uses rate-limit and auth, which app.yaml names too, as with share.
        requires: &[],
        files: &[
            ("30-cloud-save-server.ys", include_str!("../../../plugins/cloud-save/server/30-cloud-save-server.ys")),
            ("40-cloud-save-screens.ys", include_str!("../../../plugins/cloud-save/server/40-cloud-save-screens.ys")),
        ],
        migrations: &[("001-cloud-saves.sql", include_str!("../../../plugins/cloud-save/migrations/001-cloud-saves.sql"))],
    },
    Package {
        name: "creation-links",
        // It uses rate-limit and html, which app.yaml names too, as with share.
        requires: &[],
        files: &[
            ("30-creation-links.ys", include_str!("../../../plugins/creation-links/server/30-creation-links.ys")),
            ("40-creation-links-page.ys", include_str!("../../../plugins/creation-links/server/40-creation-links-page.ys")),
            ("50-creation-links-screens.ys", include_str!("../../../plugins/creation-links/server/50-creation-links-screens.ys")),
            ("60-creation-links-accounts.ys", include_str!("../../../plugins/creation-links/server/60-creation-links-accounts.ys")),
        ],
        migrations: &[
            ("001-creation-links.sql", include_str!("../../../plugins/creation-links/migrations/001-creation-links.sql")),
            ("002-creation-links-screens.sql", include_str!("../../../plugins/creation-links/migrations/002-creation-links-screens.sql")),
            ("003-creation-links-accounts.sql", include_str!("../../../plugins/creation-links/migrations/003-creation-links-accounts.sql")),
        ],
    },
    Package {
        name: "registry",
        requires: &["auth"],
        files: &[("30-registry.ys", include_str!("../../../plugins/registry/30-registry.ys"))],
        migrations: &[
            ("001-registry.sql", include_str!("../../../plugins/registry/migrations/001-registry.sql")),
            ("002-owners.sql", include_str!("../../../plugins/registry/migrations/002-owners.sql")),
        ],
    },
    Package {
        name: "shelf",
        requires: &["auth"],
        files: &[
            ("30-shelf.ys", include_str!("../../../plugins/shelf/30-shelf.ys")),
            ("40-shelf-screens.ys", include_str!("../../../plugins/shelf/40-shelf-screens.ys")),
        ],
        migrations: &[
            ("001-shelf.sql", include_str!("../../../plugins/shelf/migrations/001-shelf.sql")),
            ("002-shelf-games.sql", include_str!("../../../plugins/shelf/migrations/002-shelf-games.sql")),
            ("003-shelf-releases.sql", include_str!("../../../plugins/shelf/migrations/003-shelf-releases.sql")),
            ("004-shelf-authors.sql", include_str!("../../../plugins/shelf/migrations/004-shelf-authors.sql")),
        ],
    },
];

/// The packages `names` ask for and the ones they require, each once:
/// their files in load order, as a game loads them (docs/plugins.md, "Load
/// order"): each plugin after the ones it requires, its files by file name.
/// Each is (package, file, text).
pub fn files_for(names: &[String]) -> Result<Vec<(&'static str, &'static str, &'static str)>, String> {
    let seen = resolve(PACKAGES, names)?;
    let deps: Vec<(String, Vec<String>)> = seen.iter().map(|p| (p.name.to_string(), p.requires.iter().map(|r| r.to_string()).collect())).collect();
    let order = crate::plugin_manifest::plugin_order(&deps.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(), &deps)?;
    let mut files = Vec::new();
    for name in &order {
        let Some(p) = seen.iter().find(|p| p.name == name) else { continue };
        let mut f: Vec<(&str, &str)> = p.files.to_vec();
        f.sort_by_key(|f| f.0);
        files.extend(f.into_iter().map(|(file, text)| (p.name, file, text)));
    }
    Ok(files)
}

/// The packages of `table` that `names` ask for and the ones they require, each once.
fn resolve<'a>(table: &'a [Package], names: &[String]) -> Result<Vec<&'a Package>, String> {
    let mut seen: Vec<&Package> = Vec::new();
    let mut todo: Vec<String> = names.to_vec();
    while let Some(n) = todo.pop() {
        if seen.iter().any(|p| p.name == n) {
            continue;
        }
        let Some(p) = table.iter().find(|p| p.name == n) else {
            if gay_ys_host::plugins::names().contains(&n.as_str()) {
                continue;
            }
            let known: Vec<&str> = table.iter().map(|p| p.name).chain(gay_ys_host::plugins::names()).collect();
            return Err(format!("requires names {n:?}, which gay-server doesn't have (it has: {})", known.join(", ")));
        };
        todo.extend(p.requires.iter().map(|r| r.to_string()));
        seen.push(p);
    }
    Ok(seen)
}

/// The migrations of the packages `names` ask for (and the ones they
/// require), as (`<package>/<file>`, SQL): by package name, then file name.
pub fn migrations_for(names: &[String]) -> Result<Vec<(String, String)>, String> {
    migrations_in(PACKAGES, names)
}

/// [`migrations_for`] from another table (for tests).
pub fn migrations_in(table: &[Package], names: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut seen = resolve(table, names)?;
    seen.sort_by_key(|p| p.name);
    Ok(seen.iter().flat_map(|p| p.migrations.iter().map(move |(f, sql)| (format!("{}/{f}", p.name), sql.to_string()))).collect())
}

/// Load `files` ([`files_for`]) into `inst`: each package's `defn-` names
/// are its own.
pub(crate) fn load(inst: &mut gay_ys_host::Instance, files: &[(&str, &str, &str)]) -> Result<(), String> {
    // Every file of a package sees its private names, those of a later file too.
    for of in files.chunk_by(|a, b| a.0 == b.0) {
        inst.note_private(of[0].0, &of.iter().map(|f| f.2).collect::<Vec<_>>());
    }
    for (package, file, src) in files {
        inst.eval_plugin_file(package, file, &as_ys(src), gay_ys_host::EVAL_LIMIT_MS).map_err(|e| format!("plugin file {file}: {e}"))?;
    }
    Ok(())
}

/// Stops an app whose plugins, the packages in `files` and its own `kind:
/// wasm` ones, define the same public name, as a game stops
/// (docs/plugins.md, "Names").
pub(crate) fn clash(files: &[(&str, &str, &str)], own: &[crate::plugins::Plugin]) -> Result<(), String> {
    let public: Vec<(&str, String, String)> = files
        .iter()
        .flat_map(|(p, f, src)| gay_ys_host::code::public_names(src).into_iter().map(move |(_, _, n)| (*p, format!("plugins/{p}/{f}"), n)))
        .chain(own.iter().flat_map(|p| p.spec.functions.iter().map(|f| (p.name.as_str(), format!("plugins/{}/plugin.yaml", p.name), f.name.clone()))))
        .collect();
    gay_ys_host::code::plugin_clash(public.iter().map(|(p, f, n)| (*p, f.as_str(), n.as_str()))).map_or(Ok(()), Err)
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

    /// admin's first file calls private functions of its second one.
    #[test]
    fn a_file_calls_a_private_function_of_a_later_one() {
        let mut inst = gay_ys_host::Instance::new();
        let files = [
            ("a", "10-a.ys", "defn a-one(): two() + 1\n"),
            ("a", "20-a.ys", "defn- two(): 2\n"),
            ("b", "10-b.ys", "defn b-one(): two()\ndefn- two(): 20\n"),
        ];
        load(&mut inst, &files).unwrap();
        assert_eq!(inst.call("a-one", &[]).unwrap(), serde_json::json!(3));
        assert_eq!(inst.call("b-one", &[]).unwrap(), serde_json::json!(20));
    }

    /// `defasks-` is private as `defn-` is (with a stand-in for the server prelude's `asks`).
    #[test]
    fn a_defasks_function_can_be_private() {
        let mut inst = gay_ys_host::Instance::new();
        let files = [
            ("a", "10-a.ys", "defn asks(x): x\ndefn a-one(): two() + 1\n"),
            ("a", "20-a.ys", "defasks- two(): 2\n"),
            ("b", "10-b.ys", "defn b-one(): two()\ndefasks- two(): 20\n"),
        ];
        load(&mut inst, &files).unwrap();
        assert_eq!(inst.call("a-one", &[]).unwrap(), serde_json::json!(3));
        assert_eq!(inst.call("b-one", &[]).unwrap(), serde_json::json!(20));
    }

    #[test]
    fn no_two_packages_share_a_public_name() {
        let all: Vec<_> = PACKAGES.iter().flat_map(|p| p.files.iter().map(move |(f, src)| (p.name, *f, *src))).collect();
        assert_eq!(clash(&all, &[]), Ok(()));
        let two = [("a", "10-a.ys", "defn go(): 1\ndefn- step(): 1\n"), ("b", "10-b.ys", "defn- step(): 2\ngo =: 2\n")];
        let e = clash(&two, &[]).unwrap_err();
        assert!(e.starts_with("plugins/b/10-b.ys and plugins/a/10-a.ys both define go: plugins a and b"), "{e}");
    }

    #[test]
    fn requires_and_unknown_names() {
        assert!(files_for(&[]).unwrap().is_empty());
        let f = files_for(&["template".into(), "template".into()]).unwrap();
        assert_eq!(f.iter().map(|f| f.1).collect::<Vec<_>>(), ["05-template.ys"]);
        // html brings template, which loads first.
        let f = files_for(&["html".into()]).unwrap();
        assert_eq!(f.iter().map(|f| f.1).collect::<Vec<_>>(), ["05-template.ys", "10-html.ys"]);
        let e = files_for(&["hex".into()]).unwrap_err();
        assert!(e.contains("\"hex\"") && e.contains("template") && e.contains("markdown"), "{e}");
        // A native plugin is in every isolate already: no files.
        let f = files_for(&["markdown".into(), "html".into()]).unwrap();
        assert_eq!(f.iter().map(|f| f.1).collect::<Vec<_>>(), ["05-template.ys", "10-html.ys"]);
    }

    /// The plugins' public names share one namespace: an app that asks for two
    /// plugins with the same one doesn't start.
    #[test]
    fn no_name_is_in_two_packages() {
        let mut seen = std::collections::HashMap::new();
        for p in PACKAGES {
            for (_, text) in p.files {
                for line in text.lines() {
                    let name = match ["defn ", "defasks ", "defkernel "].iter().find_map(|p| line.strip_prefix(p)) {
                        Some(rest) => rest.split(['(', ':']).next(),
                        None if !line.starts_with("def") && line.starts_with(|c: char| c.is_ascii_alphabetic()) => line.split_once(" =:").map(|(n, _)| n),
                        None => None,
                    };
                    let Some(name) = name else { continue };
                    let other = seen.insert(name, p.name).unwrap_or(p.name);
                    assert_eq!(other, p.name, "{name} is in two plugins");
                }
            }
        }
        assert!(seen.len() > 200, "{}", seen.len());
    }

    /// The table agrees with each package's plugin.yaml `requires`.
    #[test]
    fn requires_match_plugin_yaml() {
        for p in PACKAGES {
            let path = format!("{}/../../plugins/{}/plugin.yaml", env!("CARGO_MANIFEST_DIR"), p.name);
            let text = std::fs::read_to_string(&path).unwrap();
            let v: serde_json::Value = serde_yaml_ng::from_str(&text).unwrap();
            let want: Vec<&str> = v.get("requires").and_then(|r| r.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
            assert_eq!(p.requires, want.as_slice(), "{}", p.name);
        }
    }
}
