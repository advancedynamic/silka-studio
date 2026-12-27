//! What every kind of file is made from.

use studio_model::pack::Pack;
use studio_model::{style, Project};

use crate::error::BuildError;
use crate::icon::Icon;
use crate::names;

pub struct App {
    /// For example `com.mycompany.shop`.
    pub id: String,
    /// The name as people read it, on one line.
    pub name: String,
    /// Three numbers.
    pub version: String,
    pub publisher: Option<String>,
    /// The name as a file name on every system.
    pub file_name: String,
    /// The name in small letters and dashes.
    pub plain_name: String,
    pub icon: Icon,
    pub pack: Vec<u8>,
    /// The ready-made program for the system.
    pub player: Vec<u8>,
}

impl App {
    /// `project` is the one in the pack, already checked.
    pub fn new(
        project: &Project,
        pack: &Pack,
        player: Vec<u8>,
        publisher: Option<&str>,
    ) -> Result<Self, BuildError> {
        let icon = match &project.icon {
            Some(path) => {
                let bytes = pack.file(path).ok_or_else(|| {
                    BuildError::Icon(
                        "The picture for the icon is gone. Choose the icon again.".into(),
                    )
                })?;
                Icon::read(bytes)?
            }
            None => {
                let theme = &project.theme;
                let accent = theme.accent.as_deref().unwrap_or("accent");
                // The last two digits are the opacity.
                let color = style::resolve_color(accent, theme.preset, false);
                Icon::standard(color.map_or(0x00_7A_FF, |color| color >> 8))
            }
        };
        let file_name = names::file_name(&project.name);
        let name = match names::one_line(&project.name) {
            name if name.is_empty() => file_name.clone(),
            name => name,
        };
        Ok(Self {
            id: project.id.clone(),
            version: project.version.clone(),
            publisher: publisher
                .map(names::one_line)
                .filter(|publisher| !publisher.is_empty()),
            plain_name: names::plain_name(&project.name, &project.id),
            file_name,
            name,
            icon,
            pack: pack.to_bytes()?,
            player,
        })
    }

    pub fn windows_file(&self) -> String {
        format!("{}.exe", self.file_name)
    }

    /// For example `My Shop-1.2.0-windows-x64.zip`.
    pub fn release_name(&self, name: &str, target: crate::Target, ending: &str) -> String {
        format!("{name}-{}-{}.{ending}", self.version, target.key())
    }
}
