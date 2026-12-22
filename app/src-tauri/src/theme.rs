//! Theme engine: built-in presets plus user theme packs (`.theme` files, JSON;
//! TOML accepted on import). Themes are pure data validated here, then
//! applied by the UI as CSS custom properties, so switching is instant and
//! needs no restart. User theme files are watched for hot reload.
//!
//! Security: theme files are shareable, so every value is checked before it
//! reaches CSS. Tokens may only contain characters that cannot terminate a
//! declaration, custom CSS cannot break out of its <style> element or import
//! anything, and background images must be embedded data URLs. The app's CSP
//! additionally blocks any remote load.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use ugl_core::{Error, Result};

pub const DEFAULT_THEME: &str = "dark";

const BUILTIN: &[&str] = &[
    include_str!("../themes/dark.theme"),
    include_str!("../themes/oled.theme"),
    include_str!("../themes/light.theme"),
    include_str!("../themes/glass.theme"),
];

/// Color tokens a theme may set (mirrors the CSS variables in styles.css).
pub const COLOR_TOKENS: &[&str] =
    &["bg", "bg-elev", "bg-elev-2", "bg-hover", "border", "text", "text-muted", "accent", "accent-text", "danger"];

const CARD_ASPECTS: &[&str] = &["2/3", "3/4", "1/1", "16/9"];
const MAX_CSS: usize = 64 * 1024;
const MAX_BACKGROUND: usize = 6 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Theme {
    #[serde(default = "format_v1")]
    pub format: u32,
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub base: Base,
    #[serde(default)]
    pub colors: BTreeMap<String, String>,
    #[serde(default)]
    pub typography: Typography,
    #[serde(default)]
    pub shape: Shape,
    #[serde(default)]
    pub background: Background,
    #[serde(default)]
    pub window: WindowOpts,
    #[serde(default)]
    pub css: Option<String>,
}

fn format_v1() -> u32 {
    1
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Base {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Typography {
    pub font: Option<String>,
    pub size: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Shape {
    pub radius: Option<f32>,
    pub card_aspect: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Background {
    /// `data:image/(png|jpeg|webp);base64,...`
    pub image: Option<String>,
    /// Blur radius in px (0–60).
    #[serde(default)]
    pub blur: f32,
    /// Image opacity (0–1).
    #[serde(default = "default_opacity")]
    pub opacity: f32,
}

fn default_opacity() -> f32 {
    0.25
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowEffect {
    #[default]
    None,
    Mica,
    Acrylic,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WindowOpts {
    #[serde(default)]
    pub effect: WindowEffect,
}

#[derive(Debug, Clone, Serialize)]
pub struct ThemeSummary {
    pub id: String,
    pub name: String,
    pub author: Option<String>,
    pub builtin: bool,
    pub base: Base,
    /// [bg, elevated, accent, text] for preview swatches.
    pub swatch: [String; 4],
}

impl Theme {
    fn summary(&self, builtin: bool) -> ThemeSummary {
        let c = |k: &str| self.colors.get(k).cloned().unwrap_or_default();
        ThemeSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            author: self.author.clone(),
            builtin,
            base: self.base,
            swatch: [c("bg"), c("bg-elev-2"), c("accent"), c("text")],
        }
    }

    /// Reject anything unsafe or out of range; drop unknown color tokens.
    pub fn validate(mut self) -> Result<Self> {
        let bad = |what: &str, why: &str| Error::parse(format!("theme {what}"), why);
        if self.format != 1 {
            return Err(bad("format", "unsupported version (expected 1)"));
        }
        self.name = self.name.trim().to_string();
        if self.name.is_empty() || self.name.chars().count() > 60 {
            return Err(bad("name", "must be 1–60 characters"));
        }
        if let Some(a) = &self.author
            && a.chars().count() > 60
        {
            return Err(bad("author", "must be at most 60 characters"));
        }
        self.colors.retain(|k, _| COLOR_TOKENS.contains(&k.as_str()));
        for (token, value) in &self.colors {
            if !safe_css_value(value, 64) {
                return Err(bad(&format!("color {token}"), "is not a valid CSS color"));
            }
        }
        if let Some(font) = &self.typography.font
            && !safe_css_value(font, 200)
        {
            return Err(bad("font", "contains characters that are not allowed"));
        }
        if let Some(size) = self.typography.size
            && !(10.0..=24.0).contains(&size)
        {
            return Err(bad("font size", "must be between 10 and 24"));
        }
        if let Some(r) = self.shape.radius
            && !(0.0..=32.0).contains(&r)
        {
            return Err(bad("radius", "must be between 0 and 32"));
        }
        if let Some(a) = &self.shape.card_aspect
            && !CARD_ASPECTS.contains(&a.as_str())
        {
            return Err(bad("card aspect", "must be one of 2/3, 3/4, 1/1, 16/9"));
        }
        self.background.blur = self.background.blur.clamp(0.0, 60.0);
        self.background.opacity = self.background.opacity.clamp(0.0, 1.0);
        if let Some(img) = &self.background.image {
            let ok_prefix = ["data:image/png;base64,", "data:image/jpeg;base64,", "data:image/webp;base64,"]
                .iter()
                .any(|p| img.starts_with(p));
            let ok_body = img
                .split_once(',')
                .is_some_and(|(_, b)| b.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'=')));
            if !ok_prefix || !ok_body || img.len() > MAX_BACKGROUND {
                return Err(bad("background", "must be an embedded PNG/JPEG/WebP under 6 MB"));
            }
        }
        if let Some(css) = &self.css {
            let lower = css.to_ascii_lowercase();
            if css.len() > MAX_CSS {
                return Err(bad("custom CSS", "must be under 64 KB"));
            }
            if lower.contains("</")
                || lower.contains("@import")
                || lower.contains("url(http")
                || lower.contains("url('http")
                || lower.contains("url(\"http")
                || lower.contains("expression(")
            {
                return Err(bad("custom CSS", "may not import or load external resources"));
            }
        }
        Ok(self)
    }
}

/// Values go inside `--token: <value>;`. Disallow anything that could end the
/// declaration or the rule, escape, or open a comment.
fn safe_css_value(v: &str, max: usize) -> bool {
    !v.trim().is_empty()
        && v.len() <= max
        && !v.contains("/*")
        && v.chars().all(|c| c.is_ascii_alphanumeric() || " #(),.%-+/_'\"".contains(c))
        && !v.to_ascii_lowercase().contains("url(")
}

fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() { "theme".into() } else { s.chars().take(40).collect() }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 48 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub struct ThemeStore {
    dir: PathBuf,
    builtin: Vec<Theme>,
}

impl ThemeStore {
    pub fn new(dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        let builtin = BUILTIN
            .iter()
            .map(|src| serde_json::from_str::<Theme>(src).map_err(Error::from).and_then(Theme::validate))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self { dir, builtin })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn user_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.theme"))
    }

    pub fn is_builtin(&self, id: &str) -> bool {
        self.builtin.iter().any(|t| t.id == id)
    }

    pub fn list(&self) -> Vec<ThemeSummary> {
        let mut out: Vec<ThemeSummary> = self.builtin.iter().map(|t| t.summary(true)).collect();
        let mut user: Vec<ThemeSummary> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "theme"))
            .filter_map(|e| match read_theme_file(&e.path()) {
                Ok(t) => Some(t.summary(false)),
                Err(err) => {
                    tracing::warn!(file = %e.path().display(), "skipping invalid theme: {err}");
                    None
                }
            })
            .collect();
        user.sort_by_key(|t| t.name.to_lowercase());
        out.extend(user);
        out
    }

    pub fn get(&self, id: &str) -> Result<Theme> {
        if let Some(t) = self.builtin.iter().find(|t| t.id == id) {
            return Ok(t.clone());
        }
        if !valid_id(id) {
            return Err(Error::NotFound(format!("theme {id}")));
        }
        read_theme_file(&self.user_path(id))
    }

    /// Save a user theme. Built-ins are read-only: saving one under its id
    /// creates a copy with a new id instead.
    pub fn save(&self, mut theme: Theme) -> Result<Theme> {
        if theme.id.is_empty() || self.is_builtin(&theme.id) || !valid_id(&theme.id) {
            theme.id = self.unique_id(&theme.name);
        }
        let theme = theme.validate()?;
        let json = serde_json::to_string_pretty(&theme)?;
        let path = self.user_path(&theme.id);
        let tmp = path.with_extension("theme.tmp");
        std::fs::write(&tmp, json).map_err(|e| Error::io(&tmp, e))?;
        std::fs::rename(&tmp, &path).map_err(|e| Error::io(&path, e))?;
        Ok(theme)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        if self.is_builtin(id) {
            return Err(Error::Unsupported("built-in themes cannot be deleted".into()));
        }
        if !valid_id(id) {
            return Err(Error::NotFound(format!("theme {id}")));
        }
        let path = self.user_path(id);
        std::fs::remove_file(&path).map_err(|e| Error::io(&path, e))
    }

    /// Import a `.theme` (JSON) or `.toml` file. Always gets a fresh id so it
    /// never overwrites an existing theme.
    pub fn import(&self, path: &Path) -> Result<Theme> {
        let mut theme = read_theme_file(path)?;
        theme.id = self.unique_id(&theme.name);
        self.save(theme)
    }

    pub fn export(&self, id: &str, dest: &Path) -> Result<()> {
        let theme = self.get(id)?;
        let json = serde_json::to_string_pretty(&theme)?;
        std::fs::write(dest, json).map_err(|e| Error::io(dest, e))
    }

    fn unique_id(&self, name: &str) -> String {
        let base = slug(name);
        let mut id = base.clone();
        let mut n = 2;
        while self.is_builtin(&id) || self.user_path(&id).exists() {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }
}

pub fn read_theme_file(path: &Path) -> Result<Theme> {
    let meta = std::fs::metadata(path).map_err(|e| Error::io(path, e))?;
    if meta.len() > (MAX_BACKGROUND + MAX_CSS + 64 * 1024) as u64 {
        return Err(Error::parse("theme", "file is too large"));
    }
    let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    let is_toml = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("toml"));
    let mut theme: Theme = if is_toml {
        toml::from_str(&text).map_err(|e| Error::parse("theme TOML", e))?
    } else {
        serde_json::from_str(&text).map_err(|e| Error::parse("theme JSON", e))?
    };
    if theme.id.is_empty()
        && let Some(stem) = path.file_stem()
    {
        theme.id = stem.to_string_lossy().into_owned();
    }
    theme.validate()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (ThemeStore, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("ugl-themes-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        (ThemeStore::new(dir.clone()).unwrap(), dir)
    }

    #[test]
    fn builtins_are_valid_and_read_only() {
        let (s, dir) = store();
        assert_eq!(s.list().len(), 4);
        let mut dark = s.get("dark").unwrap();
        dark.name = "My Dark".into();
        let saved = s.save(dark).unwrap();
        assert_eq!(saved.id, "my-dark", "built-in saved as a copy");
        assert!(s.delete("dark").is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rejects_css_injection() {
        let (s, dir) = store();
        let mut t = s.get("dark").unwrap();
        t.colors.insert("accent".into(), "red; } body { display: none".into());
        assert!(t.clone().validate().is_err());
        let mut t = s.get("dark").unwrap();
        t.css = Some("</style><script>alert(1)</script>".into());
        assert!(t.validate().is_err());
        let mut t = s.get("dark").unwrap();
        t.css = Some("@import url(https://evil.example/x.css);".into());
        assert!(t.validate().is_err());
        let mut t = s.get("dark").unwrap();
        t.background.image = Some("https://evil.example/bg.png".into());
        assert!(t.validate().is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn imports_toml_with_fresh_id() {
        let (s, dir) = store();
        let src = dir.join("pack.toml");
        std::fs::write(
            &src,
            "name = \"Sunset\"\nid = \"dark\"\n[colors]\nbg = \"#1a0f14\"\naccent = \"hsl(20 90% 60%)\"\nunknown = \"x\"\n",
        )
        .unwrap();
        let t = s.import(&src).unwrap();
        assert_eq!(t.id, "sunset");
        assert!(!t.colors.contains_key("unknown"));
        assert_eq!(s.import(&src).unwrap().id, "sunset-2", "never overwrites");
        std::fs::remove_dir_all(dir).ok();
    }
}
