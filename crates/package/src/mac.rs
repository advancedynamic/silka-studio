//! macOS: the `.app`, its signature, and the `.dmg`.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use crate::app::App;
use crate::error::{at, BuildError};
use crate::files::{self, WorkFolder};
use crate::names::xml;
use crate::{tool, Cancel};

/// The oldest macOS the players run on, as in `scripts/build-runtimes.sh`.
const OLDEST_MACOS: &str = "11.0";

/// Signing with a certificate from Apple. Without it applications get a
/// signature that only says that nothing was changed ("ad hoc").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacSigning {
    /// The name of a certificate in the keychain, for example
    /// `Developer ID Application: My Company (AB12CD34EF)`. See [`mac_identities`].
    pub identity: String,
    /// The name under which `xcrun notarytool store-credentials` keeps the
    /// account in the keychain. With it, Apple checks the application, and Macs
    /// open it without a warning.
    pub notary_profile: Option<String>,
}

/// The programs of macOS that are used. Tests put others in their place.
pub(crate) struct Tools {
    pub codesign: PathBuf,
    pub xcrun: PathBuf,
    pub ditto: PathBuf,
    pub hdiutil: PathBuf,
}

impl Default for Tools {
    fn default() -> Self {
        // Full paths, so nothing that happens to be called `ditto` is started.
        Self {
            codesign: "/usr/bin/codesign".into(),
            xcrun: "/usr/bin/xcrun".into(),
            ditto: "/usr/bin/ditto".into(),
            hdiutil: "/usr/bin/hdiutil".into(),
        }
    }
}

/// The "Developer ID Application" certificates in the keychain of the user, to
/// choose from. Empty on other systems. Asks for no password.
pub fn mac_identities() -> Vec<String> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let arguments = ["find-identity", "-v", "-p", "codesigning"];
    tool::run(
        Path::new("/usr/bin/security"),
        &arguments,
        &Cancel::default(),
    )
    .map(|answer| identities(&answer.text))
    .unwrap_or_default()
}

/// Lines look like `  1) <hash> "Developer ID Application: Name (TEAM)"`.
fn identities(text: &str) -> Vec<String> {
    let mut found: Vec<String> = text
        .lines()
        .filter_map(|line| Some(line.split_once('"')?.1.rsplit_once('"')?.0.to_string()))
        .filter(|name| name.starts_with("Developer ID Application:"))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The files of the `.app`, by path in it; `true` marks the program.
fn contents(app: &App) -> Vec<(String, Vec<u8>, bool)> {
    let file = |path: &str, bytes: Vec<u8>| (format!("Contents/{path}"), bytes, false);
    let mut program = file(&format!("MacOS/{}", app.plain_name), app.player.clone());
    program.2 = true;
    vec![
        file("Info.plist", info_plist(app).into_bytes()),
        file("PkgInfo", b"APPL????".to_vec()),
        program,
        file("Resources/AppIcon.icns", app.icon.icns()),
        file("Resources/project.pack", app.pack.clone()),
    ]
}

fn info_plist(app: &App) -> String {
    let mut pairs = vec![
        ("CFBundleDevelopmentRegion", "en"),
        ("CFBundleDisplayName", &app.name),
        ("CFBundleExecutable", &app.plain_name),
        ("CFBundleIconFile", "AppIcon"),
        ("CFBundleIdentifier", &app.id),
        ("CFBundleInfoDictionaryVersion", "6.0"),
        ("CFBundleName", &app.name),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", &app.version),
        ("CFBundleVersion", &app.version),
        ("LSMinimumSystemVersion", OLDEST_MACOS),
        ("NSPrincipalClass", "NSApplication"),
    ];
    if let Some(publisher) = &app.publisher {
        pairs.push(("NSHumanReadableCopyright", publisher));
    }
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
"#,
    );
    for (key, text) in pairs {
        out += &format!("\t<key>{key}</key>\n\t<string>{}</string>\n", xml(text));
    }
    for key in [
        "NSHighResolutionCapable",
        "NSSupportsAutomaticGraphicsSwitching",
    ] {
        out += &format!("\t<key>{key}</key>\n\t<true/>\n");
    }
    out + "</dict>\n</plist>\n"
}

/// Writes the `.app` into a folder and gives its path. Not signed yet.
pub fn write_app(app: &App, folder: &Path) -> Result<PathBuf, BuildError> {
    let root = folder.join(format!("{}.app", app.file_name));
    for (path, bytes, executable) in contents(app) {
        let path = root.join(path);
        files::write(&path, &bytes)?;
        if executable {
            files::make_executable(&path)?;
        }
    }
    Ok(root)
}

/// The `.app` in a `.zip`, for systems where a folder would lose the
/// permission to start the program on its way to the Mac.
pub fn app_in_zip(app: &App) -> Result<Vec<u8>, BuildError> {
    let contents = contents(app);
    let list: Vec<_> = contents
        .iter()
        .map(|(path, bytes, executable)| {
            let path = format!("{}.app/{path}", app.file_name);
            (path, bytes.as_slice(), *executable)
        })
        .collect();
    crate::windows::zip_files(&list)
}

/// Signs an `.app` and checks the result.
pub(crate) fn sign_app(
    path: &Path,
    signing: Option<&MacSigning>,
    tools: &Tools,
    cancel: &Cancel,
) -> Result<(), BuildError> {
    let path = path.to_string_lossy();
    match signing {
        // The hardened runtime and a time from Apple's server are what Apple
        // asks for before it checks an application.
        Some(signing) => tool::succeed(
            &tools.codesign,
            &[
                "--force",
                "--options",
                "runtime",
                "--timestamp",
                "--sign",
                &signing.identity,
                &path,
            ],
            cancel,
            SIGNING_FAILED,
        )?,
        None => tool::succeed(
            &tools.codesign,
            &["--force", "--timestamp=none", "--sign", "-", &path],
            cancel,
            "The application could not be signed on this Mac. Start the Mac again and build once \
             more.",
        )?,
    };
    tool::succeed(
        &tools.codesign,
        &["--verify", "--deep", "--strict", &path],
        cancel,
        "The signature of the application is not valid. Build once more.",
    )?;
    Ok(())
}

const SIGNING_FAILED: &str = "Signing with your Apple certificate failed. Check in the program \
                              Keychain Access that the certificate is there and has not expired, \
                              allow its use when the Mac asks, and stay online.";

/// Sends an `.app` or `.dmg` to Apple, waits for the answer and attaches it, so
/// that it is also there without a connection.
pub(crate) fn notarize(
    path: &Path,
    profile: &str,
    tools: &Tools,
    cancel: &Cancel,
) -> Result<(), BuildError> {
    let work = WorkFolder::new()?;
    let text = path.to_string_lossy().into_owned();
    let send = if path.is_dir() {
        // Apple takes files only, no folders.
        let zip = work.path().join("application.zip");
        let zip = zip.to_string_lossy().into_owned();
        tool::succeed(
            &tools.ditto,
            &["-c", "-k", "--keepParent", &text, &zip],
            cancel,
            "The application could not be prepared for the check by Apple. Build once more.",
        )?;
        zip
    } else {
        text.clone()
    };
    let answer = tool::run(
        &tools.xcrun,
        &[
            "notarytool",
            "submit",
            &send,
            "--keychain-profile",
            profile,
            "--wait",
            "--timeout",
            "45m",
            "--output-format",
            "json",
        ],
        cancel,
    )?;
    let json: serde_json::Value = serde_json::from_str(&answer.text).unwrap_or_default();
    if !answer.status.success() || json["status"] != "Accepted" {
        let mut details = answer.everything();
        let message = if let Some(id) = json["id"].as_str() {
            // Only this log says what Apple did not like.
            let log = ["notarytool", "log", id, "--keychain-profile", profile];
            if let Ok(log) = tool::run(&tools.xcrun, &log, cancel) {
                details = format!("{details}\n{}", log.everything());
            }
            "Apple did not accept the application. The details say why.".to_string()
        } else {
            format!(
                "The application could not be sent to Apple. Check that you are online and that \
                 the account “{profile}” is still in the keychain."
            )
        };
        return Err(BuildError::Tool { message, details });
    }
    tool::succeed(
        &tools.xcrun,
        &["stapler", "staple", &text],
        cancel,
        "Apple accepted the application, but its answer could not be attached. Stay online and \
         build once more.",
    )?;
    Ok(())
}

/// A disk image with the `.app` and a link to the folder Applications.
///
/// `create` opens the new image as a volume for a moment and closes it itself.
/// When a volume with the same name is open, the system adds a number to the
/// name of the new one; nothing here ever closes a volume. (`makehybrid` would
/// open none, but it marks every file in a way that breaks the signature.)
pub(crate) fn write_dmg(
    app_folder: &Path,
    volume: &str,
    work: &Path,
    tools: &Tools,
    cancel: &Cancel,
) -> Result<PathBuf, BuildError> {
    let content = work.join("content");
    files::create_folder(&content)?;
    let copy = content.join(app_folder.file_name().unwrap_or_default());
    files::copy_folder(app_folder, &copy).map_err(at(&copy))?;
    let link = content.join("Applications");
    #[cfg(unix)]
    std::os::unix::fs::symlink("/Applications", &link).map_err(at(&link))?;
    #[cfg(not(unix))]
    let _ = link;

    let image = work.join("image.dmg");
    let texts = [&content, &image].map(|path| path.to_string_lossy().into_owned());
    let [content, image_text] = &texts;
    let failed = "The disk image could not be made. Check that the disk has some room left and \
                  build once more.";
    let create = [
        "create",
        "-quiet",
        "-srcfolder",
        content,
        "-volname",
        volume,
        "-fs",
        "HFS+",
        "-format",
        "UDZO",
        "-imagekey",
        "zlib-level=9",
        "-ov",
        image_text,
    ];
    let mut attempt = 1;
    loop {
        cancel.check()?;
        // Not stopped half-way, which would leave the volume open. It takes
        // seconds.
        let done = tool::succeed(&tools.hdiutil, &create, &Cancel::default(), failed);
        match done {
            Ok(_) => break,
            // A virus scanner that looks into the new volume keeps it busy.
            Err(BuildError::Tool { .. }) if attempt < 4 => {
                thread::sleep(Duration::from_secs(attempt));
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
    tool::succeed(&tools.hdiutil, &["verify", image_text], cancel, failed)?;
    Ok(image)
}

pub(crate) fn sign_dmg(
    path: &Path,
    identity: &str,
    tools: &Tools,
    cancel: &Cancel,
) -> Result<(), BuildError> {
    let path = path.to_string_lossy();
    let arguments = ["--force", "--timestamp", "--sign", identity, &path];
    tool::succeed(&tools.codesign, &arguments, cancel, SIGNING_FAILED)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::fs;

    #[test]
    fn only_certificates_for_sharing_are_offered() {
        let text = r#"  1) AAAA "Apple Development: Me (X1)"
  2) BBBB "Developer ID Application: B "Quoted" Ltd (AB12CD34EF)"
  3) CCCC "Developer ID Application: A (AB12CD34EF)"
  4) DDDD "Developer ID Application: A (AB12CD34EF)"
     4 valid identities found"#;
        assert_eq!(
            identities(text),
            [
                "Developer ID Application: A (AB12CD34EF)",
                "Developer ID Application: B \"Quoted\" Ltd (AB12CD34EF)"
            ]
        );
    }

    /// Stand-ins for the programs of the system that write down how they are
    /// called. Nothing is signed or sent.
    #[cfg(unix)]
    fn recorder(work: &Path, notary: &str) -> Tools {
        let script = work.join("tool");
        let text = format!(
            "#!/bin/sh\n(printf '%s' \"${{0##*/}}\"; printf ' [%s]' \"$@\"; echo) >> '{}'\n\
             case \"$2\" in submit) printf '%s' '{notary}';; log) echo 'the log';; esac\n",
            work.join("calls").display()
        );
        files::write(&script, text.as_bytes()).unwrap();
        files::make_executable(&script).unwrap();
        let tool = |name: &str| {
            let path = work.join(name);
            std::os::unix::fs::symlink(&script, &path).unwrap();
            path
        };
        Tools {
            codesign: tool("codesign"),
            xcrun: tool("xcrun"),
            ditto: tool("ditto"),
            hdiutil: tool("hdiutil"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_certificate_is_used_with_what_apple_asks_for() {
        let work = WorkFolder::new().unwrap();
        let tools = recorder(work.path(), r#"{"id":"7","status":"Accepted"}"#);
        let cancel = Cancel::default();
        let app = work.path().join("A.app");
        files::create_folder(&app).unwrap();
        let signing = MacSigning {
            identity: "Developer ID Application: A (T)".into(),
            notary_profile: Some("mine".into()),
        };
        sign_app(&app, Some(&signing), &tools, &cancel).unwrap();
        notarize(&app, "mine", &tools, &cancel).unwrap();
        let calls = fs::read_to_string(work.path().join("calls")).unwrap();
        let calls: Vec<_> = calls.lines().collect();
        let app = app.display();
        assert_eq!(
            calls[0],
            format!(
                "codesign [--force] [--options] [runtime] [--timestamp] [--sign] \
                 [Developer ID Application: A (T)] [{app}]"
            )
        );
        assert_eq!(
            calls[1],
            format!("codesign [--verify] [--deep] [--strict] [{app}]")
        );
        assert!(calls[2].starts_with(&format!("ditto [-c] [-k] [--keepParent] [{app}] [")));
        assert!(calls[3].starts_with("xcrun [notarytool] [submit] ["));
        assert!(calls[3].contains("application.zip] [--keychain-profile] [mine] [--wait]"));
        assert_eq!(calls[4], format!("xcrun [stapler] [staple] [{app}]"));
        assert_eq!(calls.len(), 5);
    }

    #[cfg(unix)]
    #[test]
    fn a_refusal_by_apple_is_told_with_its_log() {
        for (answer, words, log) in [
            (r#"{"id":"7","status":"Invalid"}"#, "did not accept", true),
            ("", "could not be sent", false),
        ] {
            let work = WorkFolder::new().unwrap();
            let tools = recorder(work.path(), answer);
            let image = work.path().join("a.dmg");
            files::write(&image, b"").unwrap();
            let error = notarize(&image, "mine", &tools, &Cancel::default()).unwrap_err();
            assert!(error.to_string().contains(words), "{error}");
            assert_eq!(error.details().unwrap().contains("the log"), log);
            let calls = fs::read_to_string(work.path().join("calls")).unwrap();
            assert!(!calls.contains("stapler"));
        }
    }
}
