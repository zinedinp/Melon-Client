//! How a pack lays out its options (`screen=`, `screen.<NAME>=`,
//! `sliders=`, `profile.<NAME>=` in shaders.properties) and names them
//! (`shaders/lang/<locale>.lang`).

use rustc_hash::{FxHashMap, FxHashSet};

use crate::options::{Kind, Options, Values};
use crate::properties::Properties;

/// One place on a screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Option(String),
    /// `[NAME]`: a button to screen `NAME`.
    Screen(String),
    /// `<profile>`: the profile picker.
    Profile,
    /// `<empty>`: a gap.
    Empty,
    /// `*`: every option no screen shows.
    Rest,
}

/// One screen of options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    pub entries: Vec<Entry>,
    /// `screen[.NAME].columns`, 2 when unset.
    pub columns: u32,
}

/// One setting a profile makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Setting {
    /// `OPT:value`, or `OPT` / `!OPT` for a toggle (`true` / `false`).
    Set(String, String),
    /// `profile.OTHER`: the other profile's settings first.
    Profile(String),
    /// `!program.[worldN/]name`: a program off.
    ProgramOff(String),
}

/// A pack's menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Menu {
    /// `screen=`; `None` without one (every option on one screen).
    pub main: Option<Screen>,
    pub screens: FxHashMap<String, Screen>,
    /// The options shown as sliders.
    pub sliders: FxHashSet<String>,
    /// The profiles, in their file order.
    pub profiles: Vec<(String, Vec<Setting>)>,
}

impl Menu {
    #[must_use]
    pub fn read(props: &Properties) -> Self {
        let screen = |entries: &str, columns: Option<&str>| Screen {
            entries: entries.split_whitespace().map(entry).collect(),
            columns: columns.and_then(|c| c.parse().ok()).unwrap_or(2),
        };
        let main = props
            .get("screen")
            .map(|entries| screen(entries, props.get("screen.columns")));
        let screens = props
            .with_prefix("screen.")
            .filter(|(name, _)| !name.contains('.') && *name != "columns")
            .map(|(name, entries)| {
                let columns = props.get(&format!("screen.{name}.columns"));
                (name.to_owned(), screen(entries, columns))
            })
            .collect();
        let sliders = props
            .get("sliders")
            .map_or_default(|list| list.split_whitespace().map(str::to_owned).collect());
        let profiles = props
            .with_prefix("profile.")
            .filter(|(name, _)| !name.contains('.'))
            .map(|(name, list)| {
                (
                    name.to_owned(),
                    list.split_whitespace().map(setting).collect(),
                )
            })
            .collect();
        Self {
            main,
            screens,
            sliders,
            profiles,
        }
    }

    /// The values profile `name` sets (others it names first), and the
    /// programs it turns off.
    #[must_use]
    pub fn profile(&self, name: &str, options: &Options) -> (Values, Vec<String>) {
        let mut values = Values::default();
        let mut off = Vec::new();
        self.apply_profile(name, options, &mut values, &mut off, &mut Vec::new());
        (values, off)
    }

    fn apply_profile(
        &self,
        name: &str,
        options: &Options,
        values: &mut Values,
        off: &mut Vec<String>,
        seen: &mut Vec<String>,
    ) {
        if seen.iter().any(|s| s == name) {
            return;
        }
        seen.push(name.to_owned());
        let Some((_, settings)) = self.profiles.iter().find(|(n, _)| n == name) else {
            return;
        };
        for s in settings {
            match s {
                Setting::Profile(other) => self.apply_profile(other, options, values, off, seen),
                Setting::Set(option, value) if options.get(option).is_some() => {
                    values.insert(option.clone(), value.clone());
                }
                Setting::Set(..) => {}
                Setting::ProgramOff(program) => off.push(program.clone()),
            }
        }
    }

    /// The profile `values` match, if one does.
    #[must_use]
    pub fn current_profile(&self, options: &Options, values: &Values) -> Option<&str> {
        self.profiles
            .iter()
            .map(|(name, _)| name.as_str())
            .find(|name| {
                let (wanted, _) = self.profile(name, options);
                wanted
                    .iter()
                    .all(|(option, value)| options.value(option, values) == Some(value.as_str()))
            })
    }

    /// The options no screen shows, in declaration order (what `*` lists).
    #[must_use]
    pub fn unplaced<'a>(&self, options: &'a Options) -> Vec<&'a str> {
        let placed: FxHashSet<&str> = self
            .main
            .iter()
            .chain(self.screens.values())
            .flat_map(|s| &s.entries)
            .filter_map(|e| match e {
                Entry::Option(name) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        options
            .iter()
            .map(|o| o.name.as_str())
            .filter(|name| !placed.contains(name))
            .collect()
    }
}

fn entry(word: &str) -> Entry {
    match word {
        "<profile>" => Entry::Profile,
        "<empty>" => Entry::Empty,
        "*" => Entry::Rest,
        _ => match word.strip_prefix('[').and_then(|w| w.strip_suffix(']')) {
            Some(screen) => Entry::Screen(screen.to_owned()),
            None => Entry::Option(word.to_owned()),
        },
    }
}

fn setting(word: &str) -> Setting {
    if let Some(program) = word.strip_prefix("!program.") {
        return Setting::ProgramOff(program.to_owned());
    }
    if let Some(profile) = word.strip_prefix("profile.") {
        return Setting::Profile(profile.to_owned());
    }
    if let Some(off) = word.strip_prefix('!') {
        return Setting::Set(off.to_owned(), "false".into());
    }
    match word.split_once(':').or_else(|| word.split_once('=')) {
        Some((option, value)) => Setting::Set(option.to_owned(), value.to_owned()),
        None => Setting::Set(word.to_owned(), "true".into()),
    }
}

/// A pack's names for its options in one language: `option.NAME`,
/// `option.NAME.comment`, `value.NAME.VALUE`, `prefix.NAME`,
/// `suffix.NAME`, `screen.NAME`, `screen.NAME.comment`, `profile.NAME`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lang(FxHashMap<String, String>);

impl Lang {
    /// Reads a `.lang` file (`key=value` lines, `#` comments).
    pub fn parse(text: &str) -> Self {
        Self(
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
                .collect(),
        )
    }

    /// `other`'s names where this one has none (a locale over `en_US`).
    #[must_use]
    pub fn over(mut self, other: &Self) -> Self {
        for (k, v) in &other.0 {
            self.0.entry(k.clone()).or_insert_with(|| v.clone());
        }
        self
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// An option's shown name: the language's, else the name itself.
    #[must_use]
    pub fn option(&self, name: &str) -> String {
        self.get(&format!("option.{name}"))
            .unwrap_or(name)
            .to_owned()
    }

    /// A value's shown text, with the prefix and suffix around it.
    pub fn value(&self, name: &str, value: &str, options: &Options) -> String {
        let toggle = options.get(name).is_some_and(|o| o.kind == Kind::Toggle);
        let shown = self.get(&format!("value.{name}.{value}")).map_or_else(
            || match (toggle, value) {
                (true, "true") => "ON".to_owned(),
                (true, "false") => "OFF".to_owned(),
                _ => value.to_owned(),
            },
            str::to_owned,
        );
        let prefix = self.get(&format!("prefix.{name}")).unwrap_or_default();
        let suffix = self.get(&format!("suffix.{name}")).unwrap_or_default();
        format!("{prefix}{shown}{suffix}")
    }

    /// A screen's shown name.
    #[must_use]
    pub fn screen(&self, name: &str) -> String {
        self.get(&format!("screen.{name}"))
            .unwrap_or(name)
            .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::preprocess::Defines;

    #[test]
    fn screens_sliders_and_profiles() {
        let props = Properties::parse(
            "shaders/shaders.properties",
            "screen=<profile> <empty> [LIGHT] Clouds\nscreen.LIGHT=Shadows *\nscreen.LIGHT.columns=1\nsliders=Clouds\nprofile.LOW=!Shadows Clouds:0 !program.composite1\nprofile.HIGH=profile.LOW Shadows Clouds:3\n",
            &Defines::default(),
        )
        .unwrap();
        let menu = Menu::read(&props);
        let main = menu.main.as_ref().unwrap();
        assert_eq!(
            main.entries,
            [
                Entry::Profile,
                Entry::Empty,
                Entry::Screen("LIGHT".into()),
                Entry::Option("Clouds".into())
            ]
        );
        assert_eq!(menu.screens["LIGHT"].columns, 1);
        assert!(menu.sliders.contains("Clouds"));

        let options = Options::scan(&[(
            "shaders/a.glsl".to_owned(),
            "#define Shadows\n#define Clouds 1 //[0 1 2 3]\n#define Other 1 //[1 2]\n#ifdef Shadows\n#endif\n".to_owned(),
        )]);
        let (high, off) = menu.profile("HIGH", &options);
        assert_eq!(high.get("Shadows").map(String::as_str), Some("true"));
        assert_eq!(high.get("Clouds").map(String::as_str), Some("3"));
        assert_eq!(off, ["composite1"]);
        assert_eq!(menu.current_profile(&options, &high), Some("HIGH"));
        assert_eq!(menu.unplaced(&options), ["Other"]);
    }

    #[test]
    fn languages_name_options_and_values() {
        let options = Options::scan(&[(
            "shaders/a.glsl".to_owned(),
            "#define Clouds 1 //[0 1]\n#define Fog\n#ifdef Fog\n#endif\n".to_owned(),
        )]);
        let de = Lang::parse("option.Clouds=Wolken\n");
        let en = Lang::parse("option.Clouds=Clouds\nvalue.Clouds.0=Off\nsuffix.Clouds=%\n");
        let lang = de.over(&en);
        assert_eq!(lang.option("Clouds"), "Wolken");
        assert_eq!(lang.value("Clouds", "0", &options), "Off%");
        assert_eq!(lang.value("Fog", "true", &options), "ON");
        assert_eq!(lang.option("Fog"), "Fog");
    }
}
