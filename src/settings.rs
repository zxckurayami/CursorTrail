use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
const KEYS: [&str; 14] = [
    "trail_length",
    "trail_width",
    "gradient_colors",
    "fade_enabled",
    "alpha",
    "glow_enabled",
    "glow_color",
    "outline_enabled",
    "outline_color",
    "rgb_trail_enabled",
    "sakura_trail_enabled",
    "language",
    "pixel_trail_enabled",
    "dark_theme_enabled",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(deserialize_with = "length")]
    pub trail_length: usize,
    #[serde(deserialize_with = "width")]
    pub trail_width: f32,
    pub gradient_colors: Vec<String>,
    pub fade_enabled: bool,
    #[serde(deserialize_with = "alpha")]
    pub alpha: u8,
    pub glow_enabled: bool,
    pub glow_color: String,
    pub outline_enabled: bool,
    pub outline_color: String,
    pub rgb_trail_enabled: bool,
    pub sakura_trail_enabled: bool,
    pub pixel_trail_enabled: bool,
    pub language: String,
    pub dark_theme_enabled: bool,
    pub theme_mode: String,
    pub profiles: BTreeMap<String, Value>,
    pub selected_profile: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}
impl Default for Settings {
    fn default() -> Self {
        let mut s = Self {
            trail_length: 30,
            trail_width: 8.0,
            gradient_colors: vec!["#3399ff".into(), "#ffffff".into()],
            fade_enabled: true,
            alpha: 255,
            glow_enabled: false,
            glow_color: "#00ffff".into(),
            outline_enabled: false,
            outline_color: "#000000".into(),
            rgb_trail_enabled: false,
            sakura_trail_enabled: false,
            pixel_trail_enabled: false,
            language: "ru".into(),
            dark_theme_enabled: false,
            theme_mode: "manual".into(),
            profiles: BTreeMap::new(),
            selected_profile: Some("Стандартный".into()),
            extra: BTreeMap::new(),
        };
        s.profiles.insert("Стандартный".into(), s.profile_value());
        s
    }
}
impl Settings {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("Cannot read {}", path.display()))?;
        let mut s: Self = serde_json::from_slice(&bytes)
            .with_context(|| format!("Invalid settings: {}", path.display()))?;
        s.validate();
        Ok(s)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        if path.exists() {
            Self::load(path)
                .context("Refusing to overwrite corrupt settings; original file preserved")?;
        }
        let mut s = self.clone();
        s.validate();
        let mut bytes = serde_json::to_vec_pretty(&s)?;
        bytes.push(b'\n');
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let name = path
            .file_name()
            .context("Settings path has no filename")?
            .to_string_lossy();
        let temp = parent.join(format!(
            ".{name}.{}.{}.tmp",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| -> Result<()> {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&temp, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
    pub fn validate(&mut self) {
        self.trail_length = self.trail_length.clamp(1, 512);
        self.trail_width = if self.trail_width.is_finite() {
            self.trail_width.clamp(0.5, 128.0)
        } else {
            8.0
        };
        self.gradient_colors = self
            .gradient_colors
            .iter()
            .take(64)
            .filter_map(|c| normalize_hex(c))
            .collect();
        if self.gradient_colors.is_empty() {
            self.gradient_colors = vec!["#3399ff".into(), "#ffffff".into()];
        }
        self.glow_color = normalize_hex(&self.glow_color).unwrap_or_else(|| "#00ffff".into());
        self.outline_color = normalize_hex(&self.outline_color).unwrap_or_else(|| "#000000".into());
        self.language = match self.language.trim().to_ascii_lowercase().as_str() {
            "en" => "en",
            "zh" => "zh",
            "ja" => "ja",
            _ => "ru",
        }
        .into();
        self.theme_mode = match self.theme_mode.as_str() {
            "system" => "system",
            "light" => "light",
            "dark" => "dark",
            _ => "manual",
        }
        .into();
        if self
            .selected_profile
            .as_ref()
            .is_some_and(|n| !self.profiles.contains_key(n))
        {
            self.selected_profile = None;
        }
    }
    pub fn save_profile(&mut self, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name.chars().any(char::is_control) || name.chars().count() > 128 {
            bail!("Profile name must contain 1–128 characters without control characters")
        }
        self.validate();
        self.profiles.insert(name.into(), self.profile_value());
        let modes = self
            .extra
            .entry("profile_theme_modes".into())
            .or_insert_with(|| json!({}));
        if let Some(modes) = modes.as_object_mut() {
            modes.insert(name.into(), json!(self.theme_mode));
        }
        self.selected_profile = Some(name.into());
        Ok(())
    }
    pub fn load_profile(&mut self, name: &str) -> Result<()> {
        let value = self
            .profiles
            .get(name)
            .with_context(|| format!("Profile does not exist: {name}"))?;
        let object = match value {
            Value::Array(values) => {
                if values.len() < 12 {
                    bail!("Incomplete legacy profile: {name}")
                }
                Value::Object(
                    KEYS.iter()
                        .enumerate()
                        .filter_map(|(i, k)| values.get(i).map(|v| ((*k).into(), v.clone())))
                        .collect(),
                )
            }
            Value::Object(_) => value.clone(),
            _ => bail!("Invalid profile: {name}"),
        };
        let mut decoded: Self =
            serde_json::from_value(object).with_context(|| format!("Invalid profile: {name}"))?;
        decoded.profiles = self.profiles.clone();
        decoded.extra = self.extra.clone();
        if let Some(mode) = self
            .extra
            .get("profile_theme_modes")
            .and_then(|m| m.get(name))
            .and_then(Value::as_str)
        {
            decoded.theme_mode = mode.into();
        }
        decoded.selected_profile = Some(name.into());
        decoded.validate();
        *self = decoded;
        Ok(())
    }
    pub fn delete_profile(&mut self, name: &str) -> Result<()> {
        if self.profiles.remove(name).is_none() {
            bail!("Profile does not exist: {name}")
        }
        if self.selected_profile.as_deref() == Some(name) {
            self.selected_profile = None;
        }
        if let Some(modes) = self
            .extra
            .get_mut("profile_theme_modes")
            .and_then(Value::as_object_mut)
        {
            modes.remove(name);
        }
        Ok(())
    }
    fn profile_value(&self) -> Value {
        json!([
            self.trail_length,
            self.trail_width,
            self.gradient_colors,
            self.fade_enabled,
            self.alpha,
            self.glow_enabled,
            self.glow_color,
            self.outline_enabled,
            self.outline_color,
            self.rgb_trail_enabled,
            self.sakura_trail_enabled,
            self.language,
            self.pixel_trail_enabled,
            self.dark_theme_enabled
        ])
    }
}
fn normalize_hex(value: &str) -> Option<String> {
    let h = value.trim().strip_prefix('#')?;
    if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match h.len() {
        3 => {
            Some(format!("#{}", h.chars().flat_map(|c| [c, c]).collect::<String>()).to_lowercase())
        }
        6 => Some(format!("#{h}").to_lowercase()),
        _ => None,
    }
}
fn length<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<usize, D::Error> {
    Ok(f64::deserialize(d)?.clamp(1.0, 512.0).round() as usize)
}
fn width<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f32, D::Error> {
    Ok(f64::deserialize(d)?.clamp(0.5, 128.0) as f32)
}
fn alpha<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<u8, D::Error> {
    Ok(f64::deserialize(d)?.clamp(0.0, 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temp() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "cursortrail-test-{}-{}.json",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ))
    }
    #[test]
    fn legacy_profiles_and_four_languages_roundtrip() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("settings.json");
        let original = Settings::load(&source).unwrap();
        let mut s = original.clone();
        let n = s.selected_profile.clone().unwrap();
        s.load_profile(&n).unwrap();
        assert_eq!(s.trail_width, original.trail_width);
        assert_eq!(s.gradient_colors, original.gradient_colors);
        for lang in ["ru", "en", "zh", "ja"] {
            s.language = lang.into();
            s.save_profile(lang).unwrap();
            s.language = "en".into();
            s.load_profile(lang).unwrap();
            assert_eq!(s.language, lang);
            assert_eq!(s.profiles[lang].as_array().unwrap().len(), 14);
        }
    }
    #[test]
    fn atomic_save_replaces_and_preserves_unknown_fields() {
        let path = temp();
        let mut s = Settings::default();
        s.extra.insert("future".into(), json!({"enabled":true}));
        s.save(&path).unwrap();
        s.trail_width = 16.0;
        s.save(&path).unwrap();
        assert_eq!(s, Settings::load(&path).unwrap());
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn corrupt_file_survives_save() {
        let path = temp();
        fs::write(&path, b"{bad").unwrap();
        assert!(Settings::default().save(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{bad");
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn invalid_profile_does_not_partially_apply() {
        let mut s = Settings::default();
        s.profiles.insert(
            "broken".into(),
            json!([
                5,
                8,
                [],
                true,
                255,
                false,
                "#fff",
                false,
                "#000",
                false,
                false,
                {}
            ]),
        );
        let old = s.clone();
        assert!(s.load_profile("broken").is_err());
        assert_eq!(s, old);
    }
    #[test]
    fn bounds_and_unicode_colors_are_safe() {
        let mut s:Settings=serde_json::from_value(json!({"trail_length":-30,"trail_width":1e200,"alpha":900,"gradient_colors":["#фффффф","#AbC"],"language":"ja"})).unwrap();
        s.validate();
        assert_eq!(s.trail_length, 1);
        assert_eq!(s.trail_width, 128.0);
        assert_eq!(s.alpha, 255);
        assert_eq!(s.gradient_colors, ["#aabbcc"]);
        assert_eq!(s.language, "ja");
        s.trail_width = f32::NAN;
        s.validate();
        assert_eq!(s.trail_width, 8.0);
    }
    #[test]
    fn deletion_clears_selected_profile() {
        let mut s = Settings::default();
        s.save_profile("custom").unwrap();
        s.delete_profile("custom").unwrap();
        assert!(s.selected_profile.is_none());
        assert!(s.save_profile(" ").is_err());
    }
}
