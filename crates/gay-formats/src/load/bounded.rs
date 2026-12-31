//! YAML from a stranger's file, with a bound on what reading it takes. serde_yaml_ng holds every
//! event of a text before it gives the first value, and its time grows with the depth squared. A
//! YAML text can also stand for much more data than it holds: an alias repeats its anchor's value,
//! and a `%TAG` line shortens long tags.

use super::{load, LoadError, Yaml};
use serde::de::{DeserializeSeed, Deserializer, EnumAccess, Error, MapAccess, SeqAccess, VariantAccess, Visitor};
use serde_json::Value;
use std::fmt;

/// Values in one text: at about 230 bytes each while they are read, 58 MB.
const MAX_VALUES: usize = 250_000;
/// How deep they may nest. serde_yaml_ng gives up here too, but only once it has read the text.
const MAX_DEPTH: usize = 128;

/// `text` as [`Yaml`] reads it, or an error when it has more than `MAX_VALUES`, nests deeper than
/// `MAX_DEPTH`, or its data would be larger than a text of this length can write without aliases.
/// Aliases that stay within that are fine.
pub fn bounded_yaml(text: &str) -> Result<Value, LoadError> {
    // The parser fills in every tag's prefix before any count could stop it.
    let line_ends = ['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'];
    if text.strip_prefix('\u{FEFF}').unwrap_or(text).split(line_ends).any(|l| l.starts_with("%TAG")) {
        return Err(LoadError("a %TAG line is not taken here".into()));
    }
    match gay_ys_front::yaml::Parser::new(text).within(MAX_VALUES, MAX_DEPTH) {
        Ok(true) => {}
        Ok(false) => return Err(LoadError(format!("more than {MAX_VALUES} values, or deeper than {MAX_DEPTH}"))),
        Err(e) => return Err(LoadError(e.to_string())),
    }
    // Two bytes (`a,` in a flow map) make at most a key, its text and a null.
    let mut left = text.len().saturating_mul(4).saturating_add(64);
    Count(&mut left).deserialize(serde_yaml_ng::Deserializer::from_str(text)).map_err(|e| LoadError(e.to_string()))?;
    load::<Yaml>(text).map(|y| y.0)
}

/// Walks a value and builds nothing. Each value takes one from what is left, and a text its bytes too.
struct Count<'a>(&'a mut usize);

impl Count<'_> {
    fn take<E: Error>(self, bytes: usize) -> Result<(), E> {
        *self.0 = self.0.checked_sub(bytes.saturating_add(1)).ok_or_else(|| E::custom("its aliases repeat too much data"))?;
        Ok(())
    }
}

impl<'de> DeserializeSeed<'de> for Count<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Count<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any YAML value")
    }
    fn visit_bool<E: Error>(self, _: bool) -> Result<(), E> {
        self.take(0)
    }
    fn visit_i64<E: Error>(self, _: i64) -> Result<(), E> {
        self.take(0)
    }
    fn visit_u64<E: Error>(self, _: u64) -> Result<(), E> {
        self.take(0)
    }
    fn visit_f64<E: Error>(self, _: f64) -> Result<(), E> {
        self.take(0)
    }
    fn visit_str<E: Error>(self, s: &str) -> Result<(), E> {
        self.take(s.len())
    }
    fn visit_unit<E: Error>(self) -> Result<(), E> {
        self.take(0)
    }
    fn visit_none<E: Error>(self) -> Result<(), E> {
        self.take(0)
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
        Count(&mut *self.0).take(0)?;
        while a.next_element_seed(Count(&mut *self.0))?.is_some() {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
        Count(&mut *self.0).take(0)?;
        while a.next_key_seed(Count(&mut *self.0))?.is_some() {
            a.next_value_seed(Count(&mut *self.0))?;
        }
        Ok(())
    }
    /// A value with a tag of its own (`!wall 3`).
    fn visit_enum<A: EnumAccess<'de>>(self, a: A) -> Result<(), A::Error> {
        let ((), value) = a.variant_seed(Count(&mut *self.0))?;
        value.newtype_variant_seed(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_what_yaml_reads() {
        for text in [
            "",
            "a: 1",
            "{a,b,c,d,e,f,g,h,i,j,k,l,m,n,o,p,q,r,s,t,u,v,w,x,y,z,0,1,2,3,4,5,6,7,8,9}",
            "[!a ,!a ,!a ]",
            "- true\n- -3\n- 1.5\n- ~\n- !wall {at: [1, 2]}\n- 'é\u{2028}'\n- \"\\P\\P\\P\"\n",
            "1: wall\nnull: x\ntrue: [18446744073709551615]\n",
            "base: &b {hp: 3, name: bat}\none: *b\ntwo: *b\n",
        ] {
            assert_eq!(bounded_yaml(text).unwrap(), load::<Yaml>(text).unwrap().0, "{text}");
        }
        assert!(bounded_yaml("a: 1\na: 2").is_err());
        assert!(bounded_yaml("a: 1\n---\nb: 2\n").is_err());
        assert!(bounded_yaml("[").is_err());
    }

    #[test]
    fn aliases_that_repeat_too_much_are_refused() {
        let word = "w".repeat(100);
        let text = |n: usize| format!("a: &a {word}\nb: [{}]\n", "*a, ".repeat(n));
        assert!(bounded_yaml(&text(3)).is_ok());
        assert!(load::<Yaml>(&text(30)).is_ok());
        assert!(bounded_yaml(&text(30)).unwrap_err().0.contains("aliases"));
    }

    #[test]
    fn dense_and_deep_texts_are_refused_before_they_are_read() {
        assert!(bounded_yaml(&format!("[{}]", "1,".repeat(MAX_VALUES - 1))).is_ok());
        assert!(bounded_yaml(&format!("[{}]", "1,".repeat(MAX_VALUES))).unwrap_err().0.contains("values"));
        // Far past it, the parser stops while it still looks for the end of the list.
        for dense in ["1,", "[],", "a: 1,"] {
            let n = MAX_VALUES * 4;
            assert!(bounded_yaml(&format!("[{}]", dense.repeat(n))).unwrap_err().0.contains("too many values"), "{dense}");
        }
        for (most, values) in [("[],", 1), ("a: ,", 3)] {
            let n = MAX_VALUES / values - 1;
            assert!(bounded_yaml(&format!("[{}]", most.repeat(n))).is_ok(), "{most}");
        }
        let nested = |n: usize| ["[".repeat(n), "]".repeat(n)].concat();
        assert!(bounded_yaml(&nested(MAX_DEPTH - 1)).is_ok());
        for deep in [nested(MAX_DEPTH + 1), "{a: ".repeat(MAX_DEPTH + 1), "- ".repeat(MAX_DEPTH + 1)] {
            assert!(bounded_yaml(&deep).unwrap_err().0.contains("deeper"), "{:.20}", deep);
        }
    }

    #[test]
    fn tag_lines_are_refused() {
        assert!(bounded_yaml("%TAG !e! !example-\n---\n!e!a 1\n").unwrap_err().0.contains("%TAG"));
        assert!(bounded_yaml("%YAML 1.1\n---\na: 1\n").is_ok());
        assert!(bounded_yaml("a: 100%TAG\n").is_ok());
    }
}
