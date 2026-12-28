//! Attribute palettes are separate named objects, not kinds of presets.
//! The existing engine link ID carries their identity; resolution stays in the desk.

use std::collections::BTreeMap;

use lumora_engine::{cells, cues, effects};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::objects::{Object, Objects, Register};
use crate::show::{Layers, Preset, PresetType};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Intensity,
    Position,
    Color,
    Beam,
}

impl Family {
    pub const ALL: [Self; 4] = [Self::Intensity, Self::Position, Self::Color, Self::Beam];
    pub fn parse(word: &str) -> Result<Self, String> {
        match word.to_ascii_lowercase().as_str() {
            "intensity" | "dimmer" => Ok(Self::Intensity),
            "position" => Ok(Self::Position),
            "color" | "colour" => Ok(Self::Color),
            "beam" => Ok(Self::Beam),
            _ => Err(format!("unknown palette family {word}")),
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Intensity => "intensity",
            Self::Position => "position",
            Self::Color => "color",
            Self::Beam => "beam",
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Self::Intensity => "palette-intensity",
            Self::Position => "palette-position",
            Self::Color => "palette-color",
            Self::Beam => "palette-beam",
        }
    }

    pub fn matches(self, attribute: &str) -> bool {
        let plain = effects::split(attribute).map_or(attribute, |(a, _)| a);
        let plain = cells::plain(plain).0;
        match cues::group_of(&plain) {
            "dimmer" => self == Self::Intensity,
            "position" => self == Self::Position,
            "colour" => self == Self::Color,
            _ => self == Self::Beam,
        }
    }

    pub fn allows(self, attribute: &str) -> bool {
        effects::split(attribute).is_none() && self.matches(attribute)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApplyMode {
    #[default]
    Reference,
    Absolute,
}

impl ApplyMode {
    pub fn parse(word: &str) -> Result<Self, String> {
        match word.to_ascii_lowercase().as_str() {
            "reference" => Ok(Self::Reference),
            "absolute" => Ok(Self::Absolute),
            _ => Err("apply mode is Reference or Absolute".into()),
        }
    }
}

mod recorded {
    use crate::show::PresetType;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(t: &PresetType, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match t {
            PresetType::Selective => "selective",
            PresetType::Global => "global",
            PresetType::ColourFamily => "family",
            PresetType::Universal => "universal",
        })
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PresetType, D::Error> {
        use serde::de::Error;
        match String::deserialize(d)?.as_str() {
            "selective" => Ok(PresetType::Selective),
            "global" => Ok(PresetType::Global),
            "family" => Ok(PresetType::ColourFamily),
            "universal" => Ok(PresetType::Universal),
            _ => Err(D::Error::custom("invalid palette recording type")),
        }
    }
}

fn default_type() -> PresetType {
    PresetType::Selective
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Palette {
    pub values: Preset,
    #[serde(default)]
    pub layers: Layers,
    #[serde(default = "default_type", with = "recorded")]
    pub recorded_as: PresetType,
    #[serde(default)]
    pub mode: ApplyMode,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            values: Preset::new(),
            layers: Layers::default(),
            recorded_as: default_type(),
            mode: ApplyMode::Reference,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pools(BTreeMap<Family, Objects<Palette>>);

impl Pools {
    pub fn pool(&self, family: Family) -> Option<&Objects<Palette>> {
        self.0.get(&family)
    }

    pub fn pool_mut(&mut self, family: Family) -> &mut Objects<Palette> {
        self.0
            .entry(family)
            .or_insert_with(|| Objects::new(family.kind()))
    }

    pub fn get(&self, id: &str) -> Option<&Object<Palette>> {
        self.0.values().find_map(|pool| pool.get(id))
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Object<Palette>> {
        self.0.values_mut().find_map(|pool| pool.get_mut(id))
    }

    pub fn iter(&self) -> impl Iterator<Item = (Family, &String, &Object<Palette>)> {
        self.0
            .iter()
            .flat_map(|(&family, pool)| pool.iter().map(move |(id, obj)| (family, id, obj)))
    }

    pub fn is_empty(&self) -> bool {
        // Preserve the register counter even after deleting the last palette.
        // Old saved bindings must never begin to address a new object.
        self.0
            .values()
            .all(|pool| pool.is_empty() && pool.register().is_none())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePool {
    #[serde(default)]
    register: Register,
    holds: BTreeMap<String, Palette>,
}

impl Serialize for Pools {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let data: BTreeMap<Family, FilePool> = self
            .0
            .iter()
            .map(|(&f, pool)| {
                (
                    f,
                    FilePool {
                        register: pool.register().unwrap_or_default(),
                        holds: pool
                            .iter()
                            .map(|(id, p)| (id.clone(), p.holds.clone()))
                            .collect(),
                    },
                )
            })
            .collect();
        data.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Pools {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let data = BTreeMap::<Family, FilePool>::deserialize(deserializer)?;
        let mut pools = Self::default();
        for (f, p) in data {
            for (id, value) in &p.holds {
                let names = value
                    .values
                    .keys()
                    .chain(value.layers.universal.keys())
                    .chain(value.layers.types.values().flat_map(|x| x.keys()))
                    .chain(value.layers.families.values().flat_map(|x| x.keys()));
                if !id.starts_with(f.kind()) || names.into_iter().any(|a| !f.allows(a)) {
                    return Err(D::Error::custom(format!(
                        "invalid {} palette {id}",
                        f.word()
                    )));
                }
            }
            let pool = Objects::load(f.kind(), p.holds, p.register).map_err(D::Error::custom)?;
            pools.0.insert(f, pool);
        }
        Ok(pools)
    }
}

/// Preset -> fixture -> attribute -> palette id. Cached values remain in the
/// ordinary preset layers. Only selective overrides are linked at this stage.
pub type Links = BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>;

pub fn link(links: &mut Links, preset: &str, key: &(String, String), palette: Option<String>) {
    if let Some(p) = palette {
        links
            .entry(preset.into())
            .or_default()
            .entry(key.0.clone())
            .or_default()
            .insert(key.1.clone(), p);
    } else if let Some(units) = links.get_mut(preset) {
        if let Some(attributes) = units.get_mut(&key.0) {
            attributes.remove(&key.1);
        }
        units.retain(|_, attrs| !attrs.is_empty());
        if units.is_empty() {
            links.remove(preset);
        }
    }
}
