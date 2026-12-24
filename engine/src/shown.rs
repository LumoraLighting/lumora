//! Values of all attributes of a rig, by number instead of by name.
//!
//! Every attribute of every unit has a place, in order of unit and attribute.
//! That way a frame needs no names, and they are written out only for clients.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::profile::Values;

#[derive(Debug, Clone)]
struct Unit {
    id: String,
    first: usize,
    /// In order. Units of the same type share them.
    attributes: Arc<Vec<String>>,
}

#[derive(Debug, Clone, Default)]
pub struct Names {
    units: Vec<Unit>,
    len: usize,
}

impl Names {
    /// `units` in order, each with its attributes in order.
    pub fn new(units: impl Iterator<Item = (String, Arc<Vec<String>>)>) -> Names {
        let mut names = Names::default();
        for (id, attributes) in units {
            let first = names.len;
            names.len += attributes.len();
            names.units.push(Unit {
                id,
                first,
                attributes,
            });
        }
        names
    }

    /// The number of places.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn unit(&self, id: &str) -> Option<&Unit> {
        let i = self
            .units
            .binary_search_by(|u| u.id.as_str().cmp(id))
            .ok()?;
        Some(&self.units[i])
    }

    pub fn find(&self, unit: &str, attribute: &str) -> Option<usize> {
        let unit = self.unit(unit)?;
        let found = unit.attributes.binary_search_by(|a| (**a).cmp(attribute));
        Some(unit.first + found.ok()?)
    }

    fn unit_at(&self, place: usize) -> Option<&Unit> {
        let after = self.units.partition_point(|u| u.first <= place);
        self.units.get(after.checked_sub(1)?)
    }

    /// The places of the unit that has this one.
    pub fn around(&self, place: usize) -> Range<usize> {
        self.unit_at(place)
            .map_or(place..place, |u| u.first..u.first + u.attributes.len())
    }

    /// The places of a unit, in order of attribute.
    pub fn of_unit(&self, id: &str) -> Option<Range<usize>> {
        let u = self.unit(id)?;
        Some(u.first..u.first + u.attributes.len())
    }

    /// Unit and attribute.
    pub fn at(&self, place: usize) -> Option<(&str, &str)> {
        let unit = self.unit_at(place)?;
        let attribute = unit.attributes.get(place - unit.first)?;
        Some((&unit.id, attribute))
    }
}

/// What some attributes are at. The others are at the default of their type.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    names: Arc<Names>,
    values: Arc<Vec<Option<u16>>>,
}

impl Shown {
    pub fn new(names: Arc<Names>, values: Vec<Option<u16>>) -> Shown {
        let values = Arc::new(values);
        Shown { names, values }
    }

    /// By place.
    pub fn values(&self) -> &[Option<u16>] {
        &self.values
    }

    pub fn get(&self, unit: &str, attribute: &str) -> Option<u16> {
        *self.values.get(self.names.find(unit, attribute)?)?
    }

    /// Only those of units that have any.
    fn units(&self) -> impl Iterator<Item = (&str, impl Iterator<Item = (&str, u16)> + Clone)> {
        self.names.units.iter().filter_map(|u| {
            let values = self.values.get(u.first..u.first + u.attributes.len())?;
            let named = u.attributes.iter().zip(values);
            let mut named = named
                .filter_map(|(a, v)| Some((a.as_str(), (*v)?)))
                .peekable();
            named.peek().is_some().then_some((u.id.as_str(), named))
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = ((&str, &str), u16)> {
        self.units()
            .flat_map(|(unit, values)| values.map(move |(a, v)| ((unit, a), v)))
    }

    pub fn to_values(&self) -> Values {
        let mut out = Values::new();
        for ((unit, attribute), v) in self.iter() {
            add(&mut out, unit, attribute, v);
        }
        out
    }

    /// What has another value than in `old` or none there, and what has none any
    /// more.
    pub fn since(&self, old: &Shown) -> (Values, Vec<(String, String)>) {
        let mut set = Values::new();
        let mut gone = Vec::new();
        let mut see =
            |(unit, attribute): (&str, &str), old: Option<u16>, new: Option<u16>| match new {
                Some(v) if old != new => add(&mut set, unit, attribute, v),
                None if old.is_some() => gone.push((unit.to_string(), attribute.to_string())),
                _ => {}
            };
        if Arc::ptr_eq(&self.names, &old.names) {
            let both = old.values.iter().zip(&*self.values).enumerate();
            for (place, (old, new)) in both.filter(|(_, (old, new))| old != new) {
                if let Some(key) = self.names.at(place) {
                    see(key, *old, *new);
                }
            }
        } else {
            for (key, v) in self.iter() {
                see(key, old.get(key.0, key.1), Some(v));
            }
            for (key, v) in old.iter() {
                see(key, Some(v), self.get(key.0, key.1));
            }
        }
        (set, gone)
    }
}

fn add(to: &mut Values, unit: &str, attribute: &str, v: u16) {
    if !to.contains_key(unit) {
        to.insert(unit.to_string(), BTreeMap::new());
    }
    if let Some(unit) = to.get_mut(unit) {
        unit.insert(attribute.to_string(), v.into());
    }
}

impl PartialEq for Shown {
    fn eq(&self, other: &Shown) -> bool {
        self.iter().eq(other.iter())
    }
}

/// Written like [`Values`].
impl Serialize for Shown {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        struct Unit<I>(I);
        impl<'a, I: Iterator<Item = (&'a str, u16)> + Clone> Serialize for Unit<I> {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_map(self.0.clone())
            }
        }
        let mut map = s.serialize_map(None)?;
        for (unit, values) in self.units() {
            map.serialize_entry(unit, &Unit(values))?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Shown {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Shown, D::Error> {
        let all = BTreeMap::<String, BTreeMap<String, u16>>::deserialize(d)?;
        let mut values = Vec::new();
        let units = all.into_iter().map(|(id, its)| {
            values.extend(its.values().map(|&v| Some(v)));
            (id, Arc::new(its.into_keys().collect()))
        });
        let names = Arc::new(Names::new(units));
        Ok(Shown::new(names, values))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_and_read_and_compared() {
        let text = r#"{"a":{"dimmer":1,"zoom":2},"b":{"dimmer":3}}"#;
        let one: Shown = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&one).unwrap(), text);
        assert_eq!(one.get("a", "zoom"), Some(2));
        assert_eq!(one.get("c", "zoom"), None);
        let names = one.names.clone();
        let two = Shown::new(names, vec![Some(1), None, Some(4)]);
        let again: Shown = serde_json::from_str(&serde_json::to_string(&two).unwrap()).unwrap();
        assert_eq!(two, again);
        for new in [&two, &again] {
            let (set, gone) = new.since(&one);
            assert_eq!(
                set,
                Values::from([("b".into(), [("dimmer".into(), 4)].into())])
            );
            assert_eq!(gone, [("a".to_string(), "zoom".to_string())]);
        }
        assert_eq!(one.names.around(1), 0..2);
        assert_eq!(one.names.at(2), Some(("b", "dimmer")));
        assert_eq!(one.names.at(3), None);
    }
}
