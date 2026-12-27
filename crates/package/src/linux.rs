//! Linux: a `.deb`, and a `.tar.gz` with a small install program.

use std::io::{self, Write};
use std::path::Path;

use flate2::{Compression, GzBuilder};
use md5::{Digest, Md5};

use crate::app::App;
use crate::error::BuildError;
use crate::files::FILE_TIME;
use crate::names::{linux_id, xml};
use crate::Target;

/// What the player needs on Debian and Ubuntu: the libraries it is linked to,
/// without which it does not start, and those it opens while it runs. GTK has
/// another name since Debian 13 and Ubuntu 24.04. The glibc is the newest that
/// `scripts/build-runtimes.sh` allows.
const DEPENDS: &str = "libc6 (>= 2.31), libgcc-s1, libgtk-3-0t64 | libgtk-3-0, libxdo3, \
    ca-certificates, libegl1, libgl1-mesa-dri | mesa-vulkan-drivers | vulkan-icd, \
    libwayland-client0, libwayland-egl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, \
    libxkbcommon0, libxkbcommon-x11-0";
/// It also works without these: a faster way to draw, and the tray icon.
const RECOMMENDS: &str = "libvulkan1, mesa-vulkan-drivers | vulkan-icd, \
    libayatana-appindicator3-1 | libappindicator3-1";

enum Content {
    File(Vec<u8>),
    Program(Vec<u8>),
    Link(String),
}

type Tree = Vec<(String, Content)>;

fn text(content: String) -> Content {
    Content::File(content.into_bytes())
}

/// A package for Debian, Ubuntu and systems made from them.
pub fn deb(app: &App, target: Target) -> Result<Vec<u8>, BuildError> {
    let id = linux_id(&app.id);
    let mut tree = vec![
        (
            // Beside it is the project, where the player looks for it. A link
            // is followed first, so it also works through /usr/bin.
            format!("usr/lib/{id}/{id}"),
            Content::Program(app.player.clone()),
        ),
        (
            format!("usr/lib/{id}/project.pack"),
            Content::File(app.pack.clone()),
        ),
        (
            format!("usr/bin/{id}"),
            Content::Link(format!("../lib/{id}/{id}")),
        ),
        (
            format!("usr/share/applications/{id}.desktop"),
            text(desktop_file(app, &id)),
        ),
        (
            format!("usr/share/metainfo/{id}.metainfo.xml"),
            text(metainfo(app, &id)),
        ),
        (
            format!("usr/share/doc/{id}/copyright"),
            text(copyright(app)),
        ),
    ];
    tree.extend(icons(app, &id, "usr/share/icons"));
    // Always the same order, so the bytes are the same as well.
    tree.sort_by(|a, b| a.0.cmp(&b.0));

    let mut sums = String::new();
    let mut size = 0;
    for (path, content) in &tree {
        if let Content::File(bytes) | Content::Program(bytes) = content {
            let sum: String = Md5::digest(bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            sums += &format!("{sum}  {path}\n");
            size += bytes.len().div_ceil(1024);
        }
    }
    let control = vec![
        ("control".to_string(), text(control(app, target, &id, size))),
        ("md5sums".to_string(), text(sums)),
    ];
    Ok(ar(&[
        ("debian-binary", b"2.0\n"),
        ("control.tar.gz", &tar_gz(control)?),
        ("data.tar.gz", &tar_gz(tree)?),
    ]))
}

/// The name of the `.deb`, as Debian writes it.
pub fn deb_name(app: &App, target: Target) -> String {
    format!(
        "{}_{}_{}.deb",
        app.plain_name,
        app.version,
        architecture(target)
    )
}

fn architecture(target: Target) -> &'static str {
    if target == Target::LinuxArm64 {
        "arm64"
    } else {
        "amd64"
    }
}

fn control(app: &App, target: Target, id: &str, kilobytes: usize) -> String {
    // The field needs an address. The project has none, and this one can
    // belong to nobody. What stands before it may not end the name early.
    let maintainer: String = app
        .publisher
        .as_ref()
        .unwrap_or(&app.name)
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ',' | '"' | '(' | ')'))
        .collect();
    format!(
        "Package: {id}\n\
         Version: {}\n\
         Architecture: {}\n\
         Maintainer: {} <noreply@localhost>\n\
         Installed-Size: {kilobytes}\n\
         Depends: {DEPENDS}\n\
         Recommends: {RECOMMENDS}\n\
         Section: misc\n\
         Priority: optional\n\
         Description: {}\n \
         Made with Silka Studio.\n",
        app.version,
        architecture(target),
        maintainer.trim(),
        app.name,
    )
}

fn icons(app: &App, id: &str, folder: &str) -> Tree {
    app.icon
        .linux()
        .into_iter()
        .map(|(side, png)| {
            (
                format!("{folder}/hicolor/{side}x{side}/apps/{id}.png"),
                Content::File(png),
            )
        })
        .collect()
}

/// The entry in the menu. A window is matched to it by the name of the program,
/// which is the id as well.
fn desktop_file(app: &App, id: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={}\n\
         Exec={id}\n\
         Icon={id}\n\
         Terminal=false\n\
         Categories=Utility;\n\
         StartupWMClass={id}\n",
        app.name.replace('\\', "\\\\"),
    )
}

/// The description for software centres.
fn metainfo(app: &App, id: &str) -> String {
    let name = xml(&app.name);
    let publisher = xml(app.publisher.as_ref().unwrap_or(&app.name));
    // The domain the id belongs to: `com.mycompany` for `com.mycompany.shop`.
    let developer = id.rsplit_once('.').map_or(id, |(domain, _)| domain);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>{id}</id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>LicenseRef-proprietary</project_license>
  <name>{name}</name>
  <summary>An application made with Silka Studio</summary>
  <developer id="{developer}">
    <name>{publisher}</name>
  </developer>
  <description>
    <p>{name} is an application made with Silka Studio.</p>
  </description>
  <launchable type="desktop-id">{id}.desktop</launchable>
  <categories>
    <category>Utility</category>
  </categories>
  <icon type="stock">{id}</icon>
  <provides>
    <binary>{id}</binary>
  </provides>
  <content_rating type="oars-1.1"/>
</component>
"#
    )
}

fn copyright(app: &App) -> String {
    let owner = app
        .publisher
        .clone()
        .unwrap_or_else(|| format!("the makers of {}", app.name));
    format!(
        "{}\nCopyright {owner}. Ask them about its licence.\n\n\
         It was made with Silka Studio. The program that runs it, silka-player, is\n\
         available under the MIT licence or the Apache licence 2.0, at your choice:\n\
         {}\n",
        app.name,
        env!("CARGO_PKG_REPOSITORY"),
    )
}

/// A folder in a `.tar.gz`. It can be started where it is unpacked, or be
/// installed with the script in it.
pub fn tar_gz_package(app: &App) -> Result<Vec<u8>, BuildError> {
    let id = linux_id(&app.id);
    let folder = format!("{}-{}", app.plain_name, app.version);
    let mut tree = vec![
        (format!("app/{id}"), Content::Program(app.player.clone())),
        (
            "app/project.pack".to_string(),
            Content::File(app.pack.clone()),
        ),
        (
            "install.sh".to_string(),
            Content::Program(install_script(app, &id).into_bytes()),
        ),
        ("README.txt".to_string(), text(readme(app, &id))),
        (
            format!("share/applications/{id}.desktop"),
            text(desktop_file(app, &id)),
        ),
    ];
    tree.extend(icons(app, &id, "share/icons"));
    for (path, _) in &mut tree {
        *path = format!("{folder}/{path}");
    }
    tree.sort_by(|a, b| a.0.cmp(&b.0));
    tar_gz(tree)
}

fn readme(app: &App, id: &str) -> String {
    let name = &app.name;
    let version = &app.version;
    format!(
        "{name} {version}

To install it for yourself, open this folder in a terminal and type:

    ./install.sh

{name} is then in your menu. No password is needed. To update it, do the same
with the new version. You can also start it without installing: app/{id}

It needs GTK 3 and libxdo, which some systems do not have yet:

    Debian, Ubuntu   sudo apt install libgtk-3-0 libxdo3
    Fedora           sudo dnf install gtk3 libxdo
    Arch             sudo pacman -S gtk3 xdotool
    openSUSE         sudo zypper install gtk3 libxdo3

To remove it, delete these in your home folder:

    .local/share/{id}
    .local/share/applications/{id}.desktop
    .local/bin/{id}
    the files called {id}.png in .local/share/icons/hicolor
"
    )
}

/// Installs for one user, into the folders the desktop looks in.
fn install_script(app: &App, id: &str) -> String {
    let sizes: Vec<_> = app
        .icon
        .linux()
        .iter()
        .map(|(side, _)| side.to_string())
        .collect();
    // Inside single quotes only the quote itself is special.
    let name = app.name.replace('\'', r"'\''");
    include_str!("install.sh")
        // Git may have given it the line ends of Windows.
        .replace('\r', "")
        .replace("@ID@", id)
        .replace("@SIZES@", &sizes.join(" "))
        // Last, because a name could contain one of the marks.
        .replace("@NAME@", &name)
}

/// Packs files with the folders they are in. Everything belongs to root and has
/// the same time, so the same files give the same bytes.
fn tar_gz(tree: Tree) -> Result<Vec<u8>, BuildError> {
    let gz = GzBuilder::new().write(Vec::new(), Compression::best());
    let mut tar = tar::Builder::new(gz);
    let mut write = || -> io::Result<()> {
        let mut folders: Vec<String> = Vec::new();
        for (path, content) in &tree {
            for (end, _) in path.match_indices('/') {
                let folder = format!("{}/", &path[..end]);
                if !folders.contains(&folder) {
                    let mut header = header(tar::EntryType::Directory, 0o755, 0);
                    tar.append_data(&mut header, &folder, io::empty())?;
                    folders.push(folder);
                }
            }
            match content {
                Content::File(bytes) => {
                    let mut header = header(tar::EntryType::Regular, 0o644, bytes.len());
                    tar.append_data(&mut header, path, bytes.as_slice())?;
                }
                Content::Program(bytes) => {
                    let mut header = header(tar::EntryType::Regular, 0o755, bytes.len());
                    tar.append_data(&mut header, path, bytes.as_slice())?;
                }
                Content::Link(to) => {
                    let mut header = header(tar::EntryType::Symlink, 0o777, 0);
                    tar.append_link(&mut header, path, to)?;
                }
            }
        }
        Ok(())
    };
    let failed = |error| BuildError::File {
        path: Path::new("project.tar.gz").to_path_buf(),
        error,
    };
    write().map_err(failed)?;
    tar.into_inner().and_then(|gz| gz.finish()).map_err(failed)
}

fn header(kind: tar::EntryType, mode: u32, size: usize) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(kind);
    header.set_mode(mode);
    header.set_size(size as u64);
    header.set_mtime(FILE_TIME);
    header.set_uid(0);
    header.set_gid(0);
    // Cannot fail: the names are short.
    let _ = header.set_username("root");
    let _ = header.set_groupname("root");
    header
}

/// The old Unix archive that a `.deb` is.
fn ar(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = b"!<arch>\n".to_vec();
    for (name, bytes) in members {
        // Writing to a vector cannot fail.
        let _ = writeln!(
            out,
            "{name:<16}{FILE_TIME:<12}{:<6}{:<6}{:<8}{:<10}`",
            0,
            0,
            "100644",
            bytes.len()
        );
        out.extend_from_slice(bytes);
        if bytes.len() % 2 == 1 {
            out.push(b'\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::app;
    use std::collections::BTreeMap;
    use std::io::Read;

    fn unpack(bytes: &[u8]) -> BTreeMap<String, (u32, Vec<u8>)> {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
        let mut found = BTreeMap::new();
        for entry in tar.entries().unwrap() {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().to_string_lossy().into_owned();
            let mode = entry.header().mode().unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            assert!(found.insert(path, (mode, bytes)).is_none());
        }
        found
    }

    #[test]
    fn ar_has_fixed_columns_and_even_positions() {
        let out = ar(&[("a", b"xyz"), ("b", b"12")]);
        assert_eq!(out.len(), 8 + 60 + 4 + 60 + 2);
        assert_eq!(&out[8 + 58..8 + 60], b"`\n");
        assert_eq!(&out[8 + 60..8 + 64], b"xyz\n");
        assert_eq!(&out[72..74], b"b ");
    }

    #[test]
    fn a_name_cannot_add_lines_to_the_package() {
        let mut app = app(Target::LinuxX64);
        app.name = crate::names::one_line("Shop\nDepends: evil\n\nX: <a>, b");
        let control = control(&app, Target::LinuxX64, "com.a.b", 5);
        let depends = control.lines().filter(|line| line.starts_with("Depends:"));
        assert_eq!(depends.count(), 1);
        assert!(control.contains("Maintainer: Shop Depends: evil X: a b <noreply@localhost>\n"));
        assert!(!control.contains("\n\n"));
        assert_eq!(desktop_file(&app, "com.a.b").lines().count(), 8);
    }

    #[test]
    fn the_archive_has_folders_first_and_the_right_permissions() {
        let app = app(Target::LinuxX64);
        let files = unpack(&tar_gz_package(&app).unwrap());
        let mode = |path: &str| files[&format!("my-shop-1.2.3/{path}")].0;
        assert_eq!(mode("app/com.mycompany.shop"), 0o755);
        assert_eq!(mode("install.sh"), 0o755);
        assert_eq!(mode("app/project.pack"), 0o644);
        assert_eq!(files["my-shop-1.2.3/app/project.pack"].1, app.pack);
        assert_eq!(files["my-shop-1.2.3/"].0, 0o755);
        let script = String::from_utf8(files["my-shop-1.2.3/install.sh"].1.clone()).unwrap();
        assert!(!script.contains("@ID@") && !script.contains("@NAME@") && !script.contains('\r'));
    }

    #[cfg(unix)]
    #[test]
    fn a_name_is_not_run_by_the_install_script() {
        let work = crate::files::WorkFolder::new().unwrap();
        let mark = work.path().join("mark");
        let touch = format!("touch {}", mark.display());
        for name in [
            format!("a'; {touch}; '"),
            format!("$({touch})"),
            format!("`{touch}`"),
            format!("@ID@'\"\\'; {touch} #"),
        ] {
            let mut app = app(Target::LinuxX64);
            app.name = crate::names::one_line(&name);
            let own = work.path().join("unpacked");
            let bytes = tar_gz_package(&app).unwrap();
            tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice()))
                .unpack(&own)
                .unwrap();
            let folder = own.join(format!("{}-{}", app.plain_name, app.version));
            let done = std::process::Command::new("/bin/sh")
                .arg(folder.join("install.sh"))
                .env("HOME", work.path().join("home"))
                .env("XDG_DATA_HOME", work.path().join("home/data"))
                .env("PATH", "/usr/bin:/bin")
                .output()
                .unwrap();
            assert!(done.status.success(), "{done:?}");
            assert!(!mark.exists(), "{name}");
            let said = String::from_utf8_lossy(&done.stdout).into_owned();
            assert!(said.contains(&app.name), "{said}");
        }
    }
}
