use super::*;
use crate::args::map;
use crate::values::float_text;
use gay_ys::value::{Value, pr_str};

fn s(x: &str) -> Value {
    Value::str(x)
}

fn csv(text: &str) -> Value {
    table_csv(&[s(text)]).ok().unwrap()
}

fn get<'a>(m: &'a Value, k: &str) -> &'a Value {
    let Value::Map(m) = m else {
        panic!("not a map: {}", pr_str(m))
    };
    m.get(&s(k)).unwrap_or_else(|| panic!("no {k}"))
}

fn idx(v: &Value) -> Vec<i64> {
    let Value::Vec(v) = v else { panic!() };
    v.iter()
        .map(|x| if let Value::Int(i) = x { *i } else { panic!() })
        .collect()
}

const CITIES: &str = "city,pop,coast,founded\nAster,1200,true,1820-05-01\nbrill,800,false,1901-01-01\nCove,,true,1700-12-31\n\"Dun, The\",2500.5,false,\n";

#[test]
fn types_are_worked_out() {
    let t = csv(CITIES);
    assert_eq!(
        pr_str(get(&t, "types")),
        "[\"text\" \"number\" \"bool\" \"date\"]"
    );
    assert_eq!(get(&t, "rows"), &Value::Int(4));
    let row = table_row(&[t.clone(), Value::Int(3)]).ok().unwrap();
    assert_eq!(get(&row, "city"), &s("Dun, The"));
    assert_eq!(get(&row, "pop"), &Value::Float(2500.5));
    assert_eq!(get(&row, "founded"), &Value::Nil);
    let row = table_row(&[t, Value::Int(0)]).ok().unwrap();
    assert_eq!(get(&row, "pop"), &Value::Int(1200));
}

#[test]
fn separators_and_headers() {
    let t = csv("a;b\n1;x\n2;y\n");
    assert_eq!(pr_str(get(&t, "columns")), "[\"a\" \"b\"]");
    let t = table_csv(&[s("1\t2\n3\t4\n"), map(vec![("header", Value::Bool(false))])])
        .ok()
        .unwrap();
    assert_eq!(pr_str(get(&t, "columns")), "[\"column 1\" \"column 2\"]");
    assert_eq!(get(&t, "rows"), &Value::Int(2));
    let t = csv("x,x,\n1,2,3,4\n");
    assert_eq!(
        pr_str(get(&t, "columns")),
        "[\"x\" \"x 2\" \"column 3\" \"column 4\"]"
    );
    assert!(table_csv(&[s("a"), map(vec![("bogus", Value::Int(1))])]).is_err());
}

#[test]
fn numbers_parse_strictly() {
    for bad in [
        "inf", "NaN", "1_000", "0x10", "1.2.3", "e5", "-", "1e", "1,5",
    ] {
        assert!(parse_number(bad).is_none(), "{bad}");
    }
    assert_eq!(parse_number("+7"), Some(Value::Int(7)));
    assert_eq!(parse_number("1e3"), Some(Value::Float(1000.0)));
    assert_eq!(parse_number(" -2.5 "), Some(Value::Float(-2.5)));
    assert_eq!(
        parse_number("99999999999999999999"),
        Some(Value::Float(1e20))
    );
}

#[test]
fn query_filters_sorts_and_searches() {
    let t = csv(CITIES);
    let q = |q: Value| idx(&table_query(&[t.clone(), q]).ok().unwrap());
    let w = |c: &str, op: &str, v: Value| Value::vec(vec![s(c), s(op), v]);
    assert_eq!(
        q(map(vec![(
            "where",
            Value::vec(vec![w("pop", ">", Value::Int(1000))])
        )])),
        vec![0, 3]
    );
    assert_eq!(
        q(map(vec![(
            "where",
            Value::vec(vec![w("pop", ">", s("1000"))])
        )])),
        vec![0, 3]
    );
    assert_eq!(
        q(map(vec![(
            "where",
            Value::vec(vec![w("city", "=", s("BRILL"))])
        )])),
        vec![1]
    );
    assert_eq!(
        q(map(vec![(
            "where",
            Value::vec(vec![Value::vec(vec![s("pop"), s("empty")])])
        )])),
        vec![2]
    );
    assert_eq!(
        q(map(vec![(
            "where",
            Value::vec(vec![w("coast", "=", s("true"))])
        )])),
        vec![0, 2]
    );
    assert_eq!(
        q(map(vec![(
            "where",
            Value::vec(vec![w(
                "city",
                "in",
                Value::vec(vec![s("cove"), s("aster")])
            )])
        )])),
        vec![0, 2]
    );
    assert_eq!(q(map(vec![("search", s("dun"))])), vec![3]);
    assert_eq!(
        q(map(vec![("sort", Value::vec(vec![s("pop"), s("desc")]))])),
        vec![3, 0, 1, 2]
    );
    assert_eq!(q(map(vec![("sort", s("city"))])), vec![0, 1, 2, 3]);
    assert_eq!(
        q(map(vec![("sort", s("founded")), ("limit", Value::Int(2))])),
        vec![2, 0]
    );
    assert!(
        table_query(&[
            t.clone(),
            map(vec![(
                "where",
                Value::vec(vec![w("nope", "=", Value::Int(1))])
            )])
        ])
        .is_err()
    );
    assert!(
        table_query(&[
            t,
            map(vec![(
                "where",
                Value::vec(vec![w("pop", "~", Value::Int(1))])
            )])
        ])
        .is_err()
    );
}

#[test]
fn stats_group_hist() {
    let t = csv("k,v\na,1\nb,2\na,3\nc,\na,10\n");
    let st = table_stats(&[t.clone(), s("v")]).ok().unwrap();
    assert_eq!(get(&st, "count"), &Value::Int(4));
    assert_eq!(get(&st, "missing"), &Value::Int(1));
    assert_eq!(get(&st, "median"), &Value::Float(2.5));
    assert_eq!(get(&st, "sum"), &Value::Int(16));
    let st = table_stats(&[t.clone(), s("k")]).ok().unwrap();
    assert_eq!(pr_str(get(&st, "top")), "[[\"a\" 3] [\"b\" 1] [\"c\" 1]]");
    let g = table_group(&[
        t.clone(),
        Value::Nil,
        s("k"),
        map(vec![("value", s("v")), ("agg", s("sum"))]),
    ])
    .ok()
    .unwrap();
    assert_eq!(pr_str(get(&g, "keys")), "[\"a\" \"b\" \"c\"]");
    assert_eq!(pr_str(get(&g, "values")), "[14 2 nil]");
    let g = table_group(&[
        t.clone(),
        Value::Nil,
        s("k"),
        map(vec![("limit", Value::Int(1))]),
    ])
    .ok()
    .unwrap();
    assert_eq!(pr_str(get(&g, "keys")), "[\"a\"]");
    assert_eq!(
        pr_str(get(&g, "other")),
        "{\"groups\" 2, \"count\" 2, \"value\" 2}"
    );
    let h = table_hist(&[
        t.clone(),
        s("v"),
        Value::Nil,
        map(vec![("bins", Value::Int(3))]),
    ])
    .ok()
    .unwrap();
    assert_eq!(pr_str(get(&h, "counts")), "[3 0 1]");
    assert_eq!(pr_str(get(&h, "edges")), "[1 4 7 10]");
    assert!(table_hist(&[t, s("k"), Value::Nil]).is_err());
}

#[test]
fn group_by_month_prefix() {
    let t = csv("d,v\n2025-01-03,1\n2025-02-01,2\n2025-01-20,3\n");
    let g = table_group(&[
        t,
        Value::Nil,
        s("d"),
        map(vec![
            ("prefix", Value::Int(7)),
            ("value", s("v")),
            ("agg", s("mean")),
        ]),
    ])
    .ok()
    .unwrap();
    assert_eq!(pr_str(get(&g, "keys")), "[\"2025-01\" \"2025-02\"]");
    assert_eq!(pr_str(get(&g, "values")), "[2.0 2.0]");
}

#[test]
fn records_rows_and_columns() {
    let recs = Value::vec(vec![
        map(vec![("name", s("a")), ("n", Value::Int(1))]),
        map(vec![
            ("name", s("b")),
            ("n", Value::Float(2.5)),
            ("extra", Value::vec(vec![Value::Int(1)])),
        ]),
    ]);
    let t = table_of(&[recs]).ok().unwrap();
    assert_eq!(pr_str(get(&t, "columns")), "[\"name\" \"n\" \"extra\"]");
    assert_eq!(pr_str(get(&t, "types")), "[\"text\" \"number\" \"text\"]");
    assert_eq!(get(&t, "rows"), &Value::Int(2));
    let rows = Value::vec(vec![
        Value::vec(vec![s("a"), s("b")]),
        Value::vec(vec![Value::Int(1), s("x")]),
        Value::vec(vec![Value::Int(2)]),
    ]);
    let t = table_of(&[rows]).ok().unwrap();
    assert_eq!(pr_str(get(&t, "data")), "[[1 2] [\"x\" nil]]");
    let mixed = Value::vec(vec![
        map(vec![("v", Value::Int(1))]),
        map(vec![("v", s("two"))]),
    ]);
    let t = table_of(&[mixed]).ok().unwrap();
    assert_eq!(pr_str(get(&t, "data")), "[[\"1\" \"two\"]]");
}

#[test]
fn page_xy_and_csv_out() {
    let t = csv(CITIES);
    let p = table_page(&[
        t.clone(),
        Value::vec(vec![Value::Int(3), Value::Int(2)]),
        Value::Int(0),
        Value::Int(5),
        Value::vec(vec![s("city"), s("pop")]),
    ])
    .ok()
    .unwrap();
    assert_eq!(pr_str(&p), "[[\"Dun, The\" \"2500.5\"] [\"Cove\" \"\"]]");
    let xy = table_xy(&[
        t.clone(),
        Value::Nil,
        s("pop"),
        s("pop"),
        map(vec![("sort", Value::Bool(true))]),
    ])
    .ok()
    .unwrap();
    assert_eq!(pr_str(get(&xy, "rows")), "[1 0 3]");
    let out = table_csv_out(&[t.clone(), Value::vec(vec![Value::Int(3)])])
        .ok()
        .unwrap();
    assert_eq!(
        out,
        s("city,pop,coast,founded\n\"Dun, The\",2500.5,false,\n")
    );
    let back = csv(&display(
        &table_csv_out(&[t.clone(), Value::Nil]).ok().unwrap(),
    ));
    assert_eq!(pr_str(get(&back, "data")), pr_str(get(&t, "data")));
}

#[test]
fn csv_out_numbers_read_back_the_same() {
    // 1e300 in full is longer than a number may be, and came back as text.
    let t = csv("n\n1\n1.0\n-0.0\n0.1\n1e15\n1e300\n5e-324\n-1.7976931348623157e308\n");
    let out = table_csv_out(&[t.clone(), Value::Nil]).ok().unwrap();
    assert_eq!(
        out,
        s("n\n1\n1.0\n-0.0\n0.1\n1000000000000000.0\n1e300\n5e-324\n-1.7976931348623157e308\n")
    );
    assert_eq!(pr_str(get(&csv(&display(&out)), "data")), pr_str(get(&t, "data")));
}

#[test]
fn stats_of_a_number_column_edited_to_text() {
    // A game set a cell of a number column to text: no panic, no NaN.
    let t = csv("n\n1\n2\n");
    let Value::Map(m) = &t else { unreachable!() };
    let mut m = (**m).clone();
    m.insert(
        s("data"),
        Value::vec(vec![Value::vec(vec![s("x"), s("y")])]),
    );
    let st = table_stats(&[Value::map(m), s("n")]).ok().unwrap();
    assert_eq!(get(&st, "count"), &Value::Int(2));
    let Value::Map(st) = &st else { unreachable!() };
    assert!(st.get(&s("mean")).is_none());
}

#[test]
fn display_rounds() {
    assert_eq!(float_text(2.0), "2");
    assert_eq!(float_text(0.1 + 0.2), "0.3");
    assert_eq!(float_text(-0.00001), "-1e-5");
    assert_eq!(float_text(1.23456), "1.2346");
    assert!(
        is_date("2025-12-03")
            && is_date("2025-12-03T10:00")
            && !is_date("2025-13-01")
            && !is_date("2025-1-01")
    );
}
