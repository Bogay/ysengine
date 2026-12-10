//! The regexes the resolver uses, from `yamlscript.re`, `ys.v0.re` and
//! `yamlscript.resolver`.
//!
//! libys runs them on Go's regexp, where `\s`, `\w` and `\d` are ASCII and
//! `$` only matches at the very end, so the classes are spelled out here.
//! `matches` is Clojure's `re-matches`: the whole string must match.

use std::sync::LazyLock;

use regex::Regex;

pub const SYMW: &str = r"[a-zA-Z][a-zA-Z0-9]*(?:-[a-zA-Z0-9]+)*";

pub fn ysym() -> String {
    format!(r"(?:{SYMW}[+?!]?|_)")
}

fn fsym() -> String {
    let nspc = format!(r"(?:{SYMW}(?:::{SYMW})+)");
    format!(r"(?:(?:{nspc}|{SYMW})/{})", ysym())
}

pub fn whole(pattern: &str) -> Regex {
    Regex::new(&format!("^(?:{pattern})$")).unwrap()
}

pub fn find(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

macro_rules! regexes {
    ($($(#[$m:meta])* $name:ident = $init:expr;)*) => {
        $($(#[$m])* pub static $name: LazyLock<Regex> = LazyLock::new(|| $init);)*
    };
}

regexes! {
    /// YAML 1.2 core schema scalars (as YS spells them).
    INT = whole(r"0o[0-7]+|0x[0-9a-fA-F]+|[-+]?[0-9]+");
    FLOAT = whole(r"[-+]?(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?");
    BOOL = whole(r"true|True|TRUE|false|False|FALSE");
    NULL = whole(r"~|null|Null|NULL|");
    INF_NAN = whole(r"[-+]?(?:\.inf|\.Inf|\.INF)|\.nan|\.NaN|\.NAN");
    /// `:keyword`
    KEYWORD = whole(&format!(r":{SYMW}"));
    /// A function-call tag: `!foo`, `!:foo:bar`, `!ns/foo*`.
    CALL_TAG = whole(&format!(r"(?::?(?:{}|{})\*?)+:?", fsym(), ysym()));
    /// An assignment key: `foo =`, `[a b] =`, `x +=`.
    DEFK = whole(&format!(
        r"((?:\[.*\]|\{{.*\}}|{SYMW}|_).*?) +((?:\|\|\|?|[-+*/.]|\*\*)?)="
    ));
    /// `defn foo(args)`
    DFNK = whole(&format!(r"(defn-?) +({}|{})(?:\((.*)\))?", fsym(), ysym()));
    /// `fn(args)`, `fn name(args)`
    AFNK = whole(&format!(r"(fn)( +{})?(?:\((.*)\))?", ysym()));
    /// A leading `+` or `:` that only escapes a YAML indicator.
    PLUS_ESC = find(r#"^\+ *[`!@#%&*\-{\[|:'",?>]"#);
    COLON_ESC = find(r#"^:[`!@#%&*{\[|'"?>]"#);

    ENDS_SPACE_PERCENT = find(r" +%$");
    COND_FP = whole(r"cond[fp] .+");
    CASE = whole(r"case .+");
    ENDS_SPACE_BAR = find(r" +\|$");
    MERGE_KEY = whole(r"<<[\t\n\f\r ]*:?");
    COND_SUFFIX = find(r":\?\??$");
    COND_SUFFIX_SPACE = find(r"[\t\n\f\r ]*:\?\??$");
    BAD_KEY_SUFFIX = find(r":[!@#$%^&*_=+-/.,;~<>]$");
    ENDS_COLON = find(r":$");
    ENDS_COLON_COLON = find(r"::$");
    COLON_SPACE = find(r"[\t\n\f\r ]*:$");
    COLON_COLON_SPACE = find(r"[\t\n\f\r ]*::$");
    STARTS_WORD = find(r"^[0-9A-Za-z_]");
    /// A `:key` with a non-word character: a code key in data mode.
    COLON_CODE_KEY = whole(r":.*[^-0-9A-Za-z_].*");
    YAML_TAG = find(r"^tag:yaml.org,2002:");
    /// Possessive quantifiers, which the printer drops for Glojure.
    POSSESSIVE = find(r"([?*+])\+");
    POSSESSIVE_BRACE = find(r"(\{[0-9]+(?:,[0-9]*)?\})\+");
}

/// Clojure's `str/blank?`.
pub fn blank(s: &str) -> bool {
    s.chars().all(char::is_whitespace)
}
