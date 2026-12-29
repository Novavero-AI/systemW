//! What a switch changes, worked out before anything does.
use crate::unit::Manifest;
use crate::Result;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub add: Vec<String>,
    pub change: Vec<String>,
    pub remove: Vec<String>,
    pub keep: Vec<String>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.add.is_empty() && self.change.is_empty() && self.remove.is_empty()
    }
}

/// `registered` is each service of ours by name, with the hash of its unit.
/// `add` and `change` are in the order they start, dependencies first.
pub fn plan(registered: &BTreeMap<String, String>, wanted: &Manifest) -> Result<Plan> {
    let mut plan = Plan::default();
    for name in start_order(wanted)? {
        let list = match registered.get(&name) {
            None => &mut plan.add,
            Some(hash) if *hash != wanted.services[&name].hash => &mut plan.change,
            Some(_) => &mut plan.keep,
        };
        list.push(name);
    }
    plan.remove = registered.keys().filter(|n| !wanted.services.contains_key(*n)).cloned().collect();
    Ok(plan)
}

/// Every service, each after those that start before it.
pub fn start_order(manifest: &Manifest) -> Result<Vec<String>> {
    fn visit(m: &Manifest, name: &str, path: &mut Vec<String>, done: &mut BTreeSet<String>, out: &mut Vec<String>) -> Result<()> {
        if done.contains(name) {
            return Ok(());
        }
        if path.iter().any(|p| p == name) {
            return Err(format!("services wait for each other: {} -> {name}", path.join(" -> ")));
        }
        path.push(name.to_owned());
        if let Some(entry) = m.services.get(name) {
            for needed in entry.unit.before_it().filter(|n| m.services.contains_key(*n)) {
                visit(m, needed, path, done, out)?;
            }
        }
        path.pop();
        done.insert(name.to_owned());
        out.push(name.to_owned());
        Ok(())
    }
    let (mut done, mut out) = (BTreeSet::new(), Vec::new());
    for name in manifest.services.keys() {
        visit(manifest, name, &mut Vec::new(), &mut done, &mut out)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unit::{Entry, Kind, Unit};

    fn manifest(services: &[(&str, &str, &[&str])]) -> Manifest {
        let services = services.iter().map(|(name, hash, requires)| {
            let unit = Unit::example(name, requires);
            (name.to_string(), Entry { hash: hash.repeat(16), unit })
        });
        Manifest { format: 1, services: services.collect(), ..Default::default() }
    }

    #[test]
    fn sorts_services_into_what_happens_to_them() {
        let have = [("same", "a"), ("changed", "b"), ("gone", "c")]
            .map(|(n, h)| (n.to_string(), h.repeat(16))).into();
        let got = plan(&have, &manifest(&[("same", "a", &[]), ("changed", "d", &[]), ("new", "e", &[])])).unwrap();
        assert_eq!((got.add, got.change, got.remove, got.keep),
            (vec!["new".into()], vec!["changed".into()], vec!["gone".into()], vec!["same".into()]));
    }

    #[test]
    fn dependencies_start_first() {
        let m = manifest(&[("a", "a", &["z", "windows:Dnscache"]), ("z", "b", &["m"]), ("m", "c", &[])]);
        m.check().unwrap();
        assert_eq!(start_order(&m).unwrap(), ["m", "z", "a"]);
    }

    #[test]
    fn soft_dependencies_order_too_and_may_be_missing() {
        let mut m = manifest(&[("a", "a", &[]), ("z", "b", &[])]);
        m.services.get_mut("a").unwrap().unit.after = vec!["z".into(), "absent".into()];
        m.check().unwrap();
        assert_eq!(start_order(&m).unwrap(), ["z", "a"]);
    }

    #[test]
    fn windows_does_not_start_what_requires_a_softly_ordered_service() {
        let mut m = manifest(&[("web", "a", &[]), ("cache", "b", &[]), ("bound", "c", &["cache"]), ("top", "d", &["bound"])]);
        m.services.get_mut("cache").unwrap().unit.after = vec!["web".into()];
        let by_windows: Vec<_> = m.services.keys().filter(|n| m.starts_at_boot(n)).collect();
        assert_eq!(by_windows, ["web"]);
    }

    #[test]
    fn refuses_to_require_what_ends() {
        let mut m = manifest(&[("a", "a", &["job"]), ("job", "b", &[])]);
        m.services.get_mut("job").unwrap().unit.kind = Kind::Oneshot;
        assert!(m.check().unwrap_err().contains("remainAfterExit"));
        m.services.get_mut("job").unwrap().unit.remain_after_exit = true;
        m.check().unwrap();
    }

    #[test]
    fn refuses_cycles_and_unknown_names() {
        assert!(manifest(&[("a", "a", &["b"]), ("b", "b", &["a"])]).check().unwrap_err().contains("a -> b -> a"));
        assert!(manifest(&[("a", "a", &["nope"])]).check().unwrap_err().contains("nope"));
    }
}
