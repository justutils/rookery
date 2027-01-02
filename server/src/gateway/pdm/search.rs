//! The search of PDM: terms with an optional category, as its documentation describes them.

use serde_json::Value;

/// What a search looks at: a remote, or one of its resources as PDM shows it.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    pub remote: &'a str,
    /// `None` is the remote itself. Its `type` is the one before `pve-` is added.
    pub resource: Option<&'a Value>,
}

#[derive(Debug, PartialEq, Eq)]
struct Term {
    required: bool,
    /// In small letters.
    category: Option<String>,
    value: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Search {
    terms: Vec<Term>,
}

impl Search {
    pub fn read(text: &str) -> Search {
        Search {
            terms: text.split_whitespace().map(Term::read).collect(),
        }
    }

    /// Takes away the terms of a category that limits the whole search.
    pub fn take(&mut self, category: &str) -> Vec<String> {
        let of_it = |term: &mut Term| term.category.as_deref() == Some(category);
        let taken = self.terms.extract_if(.., of_it);
        taken.map(|term| term.value).collect()
    }

    /// Every term with a plus, and at least one of the others.
    pub fn matches(&self, entry: &Entry) -> bool {
        self.check(|term| term.matches(entry))
    }

    /// Whether something in this remote could match, when nothing is known of what it has.
    pub fn can_match(&self, remote: &str) -> bool {
        let whole = Entry {
            remote,
            resource: None,
        };
        self.check(|term| match term.category.as_deref() {
            Some("remote" | "remote-type") => term.matches(&whole),
            _ => true,
        })
    }

    fn check(&self, matches: impl Fn(&Term) -> bool) -> bool {
        let (required, others): (Vec<_>, Vec<_>) = self.terms.iter().partition(|one| one.required);
        required.into_iter().all(&matches) && (others.is_empty() || others.into_iter().any(matches))
    }
}

impl Term {
    fn read(text: &str) -> Term {
        let (required, text) = match text.strip_prefix('+') {
            Some(rest) if !rest.is_empty() => (true, rest),
            _ => (false, text),
        };
        let parts = text.split_once(':');
        let parts = parts.filter(|(category, value)| !category.is_empty() && !value.is_empty());
        let (category, value) = match parts {
            Some((category, value)) => (Some(category.to_lowercase()), value),
            None => (None, text),
        };
        Term {
            required,
            category,
            value: value.to_owned(),
        }
    }

    fn matches(&self, entry: &Entry) -> bool {
        let wanted = self.value.to_lowercase();
        let part = |text: &str| text.to_lowercase().contains(&wanted);
        let start = |text: &str| text.to_lowercase().starts_with(&wanted);
        let field = |name: &str| {
            let value = entry.resource.and_then(|one| one[name].as_str());
            value.unwrap_or_default()
        };
        let kind = entry.resource.map_or("remote", |_| field("type"));
        // The ID that PDM shows begins with the remote, and the one to look for does not.
        let id = entry.resource.map_or(entry.remote, |_| {
            field("id").rsplit('/').next().unwrap_or_default()
        });
        let name = match (entry.resource, field("name")) {
            (Some(_), "") | (None, _) => id,
            (_, name) => name,
        };
        let Some(category) = &self.category else {
            return part(name) || part(id);
        };
        match category.as_str() {
            "type" => start(kind),
            "name" => part(name),
            "id" => part(id),
            "status" => start(field("status")),
            "remote" => part(entry.remote),
            "remote-type" => wanted == "pve",
            "node" => part(field("node")),
            "tag" => {
                let tags = entry.resource.and_then(|one| one["tags"].as_array());
                let mut tags = tags.into_iter().flatten().filter_map(Value::as_str);
                tags.any(part)
            }
            "pool" => part(field("pool")),
            "template" => {
                let template = entry.resource.and_then(|one| one["template"].as_bool());
                template.is_some_and(|yes| wanted == if yes { "1" } else { "0" })
            }
            "lock" => start(field("lock")),
            "ha" => start(field("ha-state")),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn guest() -> Value {
        json!({ "id": "remote/node-a/guest/101", "type": "qemu", "name": "Web-1", "node": "node-a",
                "status": "running", "tags": ["prod", "front"], "pool": "main", "template": false,
                "lock": "backup" })
    }

    fn finds(text: &str, resource: &Value) -> bool {
        let entry = Entry {
            remote: "site-a",
            resource: Some(resource),
        };
        Search::read(text).matches(&entry)
    }

    #[test]
    fn plus_is_every_term() {
        let (on, mut off, mut other) = (guest(), guest(), guest());
        off["status"] = json!("stopped");
        other["tags"] = json!([]);
        for (text, wanted) in [
            ("+tag:prod +status:running", [true, false, false]),
            ("tag:prod status:running", [true, true, true]),
            (
                "+tag:prod status:running status:paused",
                [true, false, false],
            ),
            ("tag:nothing", [false, false, false]),
            ("", [true, true, true]),
        ] {
            assert_eq!(
                [&on, &off, &other].map(|one| finds(text, one)),
                wanted,
                "{text}"
            );
        }
    }

    #[test]
    fn odd_terms_are_plain() {
        let plain = |required, value: &str| Term {
            required,
            category: None,
            value: value.to_owned(),
        };
        for (text, wanted) in [
            ("+", plain(false, "+")),
            (":x", plain(false, ":x")),
            ("cat:", plain(false, "cat:")),
            ("+cat:", plain(true, "cat:")),
            (":", plain(false, ":")),
        ] {
            assert_eq!(Search::read(text).terms, [wanted]);
        }
    }

    #[test]
    fn each_category_has_its_way() {
        let guest = guest();
        for (found, missed) in [
            ("WEB", "web-2"),
            ("10", "102"),
            ("NAME:eb-1", "name:101"),
            ("id:01", "id:web"),
            ("type:QEM", "type:emu"),
            ("status:Run", "status:unning"),
            ("remote:ite", "remote:node"),
            ("remote-type:pve", "remote-type:pv"),
            ("node:ode-a", "node:site"),
            ("tag:ron", "tag:back"),
            ("pool:ai", "pool:other"),
            ("template:0", "template:1"),
            ("lock:back", "lock:up"),
            ("name:web", "ha:started"),
            ("name:web", "network-type:zone"),
            ("name:web", "property:s3"),
            ("name:web", "color:red"),
        ] {
            assert!(finds(found, &guest), "{found}");
            assert!(!finds(missed, &guest), "{missed}");
        }
        let storage = json!({ "id": "remote/node-a/storage/node-a/local", "type": "storage",
                              "node": "node-a", "status": "available" });
        assert!(finds("local", &storage) && finds("name:local", &storage));
        assert!(!finds("template:0", &storage) && !finds("site-a", &storage));
    }

    #[test]
    fn remote_is_an_entry_too() {
        let remote = Entry {
            remote: "site-a",
            resource: None,
        };
        for (text, wanted) in [
            ("SITE", true),
            ("type:remote", true),
            ("id:site-a", true),
            ("status:running", false),
            ("type:qemu", false),
        ] {
            assert_eq!(Search::read(text).matches(&remote), wanted, "{text}");
        }
    }

    #[test]
    fn unknown_resources_could_match() {
        let can = |text: &str| Search::read(text).can_match("site-a");
        assert!(can("web") && can("+tag:prod +remote:site") && can("remote:other tag:x"));
        assert!(!can("remote:other") && !can("+remote:other +tag:x") && !can("remote-type:pbs"));
    }

    #[test]
    fn limits_are_taken_apart() {
        let mut search = Search::read("+folder:home web Folder:Attic folder:");
        assert_eq!(search.take("folder"), ["home", "Attic"]);
        assert_eq!(search, Search::read("web folder:"));
    }
}
