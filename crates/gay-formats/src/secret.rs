//! One secret a game keeps (the `secret` effect, crates/gay-http/src/secrets.rs):
//! its value, and the hosts it may be sent to. The desktop's secrets file and
//! the page's storage keep it as this module writes it: the value alone when
//! no hosts were named, else `{"value" v "hosts" [h ..]}`.

use serde_json::{json, Value};

/// A secret, and where it may go.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret {
    pub value: String,
    /// The hosts a request may take it to, written as in `http: hosts`.
    /// None named: every host the game may send to.
    pub hosts: Vec<String>,
}

/// Never the value: a store may end up in a log or a failed test.
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secret({} bytes, hosts {:?})", self.value.len(), self.hosts)
    }
}

impl From<&str> for Secret {
    fn from(value: &str) -> Secret {
        Secret { value: value.into(), hosts: Vec::new() }
    }
}

impl Secret {
    pub fn json(&self) -> Value {
        match self.hosts.is_empty() {
            true => json!(self.value),
            false => json!({"value": self.value, "hosts": self.hosts}),
        }
    }

    /// The secret in `v`, or None when it isn't one. Hosts that don't read
    /// make it none at all, never a secret that may go anywhere.
    pub fn read(v: &Value) -> Option<Secret> {
        if let Some(s) = v.as_str() {
            return Some(s.into());
        }
        let hosts: Vec<String> = v.get("hosts")?.as_array()?.iter().map(|h| h.as_str().filter(|h| !h.is_empty()).map(String::from)).collect::<Option<_>>()?;
        let value = v.get("value")?.as_str()?.to_string();
        (!hosts.is_empty()).then_some(Secret { value, hosts })
    }
}

/// Every secret in a map of them, as a store keeps it; what isn't one is left out.
pub fn read_all(m: &serde_json::Map<String, Value>) -> std::collections::BTreeMap<String, Secret> {
    m.iter().filter_map(|(k, v)| Some((k.clone(), Secret::read(v)?))).collect()
}

/// The map a store keeps ([`read_all`] reads it back).
pub fn all_json(all: &std::collections::BTreeMap<String, Secret>) -> Value {
    Value::Object(all.iter().map(|(k, s)| (k.clone(), s.json())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_reads_back_as_it_was_kept() {
        let bound = Secret { value: "v".into(), hosts: vec!["a.dev".into()] };
        for s in [Secret::from("v"), bound] {
            assert_eq!(Secret::read(&s.json()).unwrap(), s);
        }
    }

    #[test]
    fn broken_hosts_never_make_a_secret_that_goes_anywhere() {
        for v in [json!({"value": "v"}), json!({"value": "v", "hosts": []}), json!({"value": "v", "hosts": [7]}), json!({"value": "v", "hosts": [""]}), json!({"value": "v", "hosts": "a"}), json!({"hosts": ["a"]}), json!(7)] {
            assert_eq!(Secret::read(&v), None, "{v}");
        }
    }

    #[test]
    fn a_secret_prints_without_its_value() {
        assert!(!format!("{:?}", Secret::from("ghp_x")).contains("ghp"));
    }
}
