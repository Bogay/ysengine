//! The table plugin (crates/gay-table) called from YS, as a game calls it:
//! a CSV read, queried, summarised and written back, all in one program.
#![cfg(feature = "table")]

use gay_ys_host::Instance;

#[test]
fn a_game_reads_queries_and_writes_csv() {
    let mut i = Instance::new();
    let src = r#"!ys-0
csv =: "town,temp,day\nAsh,12.5,2025-01-01\nBay,9,2025-01-02\nAsh,14,2025-02-01\nCrag,,2025-02-03\n"
t =: table-csv(csv)
idx =: table-query(t {"where" [["temp" ">=" 10]] "sort" ["temp" "desc"]})
g =: table-group(t nil "day" {"prefix" 7 "value" "temp" "agg" "max"})
=>: vector(idx table-page(t idx 0 10 ["town" "temp"]) get(table-stats(t "temp") "mean")
           get(g "keys") get(g "values") table-csv-out(t idx ["town"]))
"#;
    let out = i.eval(src).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        out.to_string(),
        r#"[[2,0],[["Ash","14"],["Ash","12.5"]],11.833333333333334,["2025-01","2025-02"],[12.5,14],"town\nAsh\nAsh\n"]"#
    );
}

#[test]
fn errors_name_the_function_and_the_problem() {
    let mut i = Instance::new();
    let e = i
        .eval("!ys-0\n=>: table-query(table-csv(\"a\\n1\\n\") {\"where\" [[\"b\" \"=\" 1]]})\n")
        .unwrap_err()
        .to_string();
    assert!(e.contains("table-query: no column \"b\""), "{e}");
    let e = i
        .eval("!ys-0\n=>: table-csv(\"a\\n1\\n\" {\"seperator\" \";\"})\n")
        .unwrap_err()
        .to_string();
    assert!(e.contains("unknown option"), "{e}");
}
