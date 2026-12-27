//! Windows: the program with icon, version and manifest, alone or in a `.zip`.

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use studio_model::pack::{self, Pack};
use zip::write::SimpleFileOptions;

use crate::app::App;
use crate::error::{at, BuildError};
use crate::files::{self, WorkFolder};
use crate::names::xml;
use crate::pe::{self, Resources};
use crate::{tool, Cancel};

/// How to sign programs for Windows. The Studio starts a program that is
/// already set up with the certificate, and never sees a key or a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsSigning {
    /// `signtool.exe`, `osslsigncode` or another program.
    pub program: PathBuf,
    /// `{in}` is replaced by the program to sign. With `{out}` the signed
    /// program is expected there, without it in the same file.
    pub arguments: Vec<String>,
}

impl WindowsSigning {
    /// Microsoft's `signtool`, with a certificate out of the certificate store
    /// of Windows (also a token or smart card). `subject` is a part of the name
    /// on the certificate and `timestamp` the address of a time server.
    pub fn signtool(program: impl Into<PathBuf>, subject: &str, timestamp: &str) -> Self {
        let arguments = [
            "sign", "/fd", "SHA256", "/n", subject, "/tr", timestamp, "/td", "SHA256", "{in}",
        ];
        Self {
            program: program.into(),
            arguments: arguments.map(String::from).to_vec(),
        }
    }

    /// `osslsigncode`, for a Mac or Linux. The key can be a `pkcs11:` address
    /// of a token.
    pub fn osslsigncode(
        program: impl Into<PathBuf>,
        certificate: &str,
        key: &str,
        timestamp: &str,
    ) -> Self {
        let arguments = [
            "sign",
            "-certs",
            certificate,
            "-key",
            key,
            "-h",
            "sha256",
            "-ts",
            timestamp,
            "-in",
            "{in}",
            "-out",
            "{out}",
        ];
        Self {
            program: program.into(),
            arguments: arguments.map(String::from).to_vec(),
        }
    }

    fn sign(&self, program: &[u8], name: &str, cancel: &Cancel) -> Result<Vec<u8>, BuildError> {
        let failed = |message: &str, details: String| BuildError::Tool {
            message: message.into(),
            details,
        };
        // Everybody on the computer can read the arguments of a program.
        let password = |argument: &String| {
            let argument = argument.to_ascii_lowercase();
            ["/p", "-p", "-pass", "--pass"].contains(&argument.as_str())
                || argument.starts_with("-pass=")
                || argument.starts_with("/p:")
        };
        if self.arguments.iter().any(password) {
            return Err(failed(
                "The settings for signing have a password in them. Put the certificate into the \
                 certificate store of the system and take the password out.",
                String::new(),
            ));
        }
        if !self
            .arguments
            .iter()
            .any(|argument| argument.contains("{in}"))
        {
            return Err(failed(
                "The settings for signing do not say which file to sign. Write {in} where the \
                 name of the file belongs.",
                String::new(),
            ));
        }
        let work = WorkFolder::new()?;
        let input = work.path().join(name);
        let output = work.path().join("signed.exe");
        files::write(&input, program)?;
        let arguments: Vec<String> = self
            .arguments
            .iter()
            .map(|argument| {
                argument
                    .replace("{in}", &input.to_string_lossy())
                    .replace("{out}", &output.to_string_lossy())
            })
            .collect();
        let message =
            "Signing for Windows failed. Check that the certificate is still valid, that \
                       its token is plugged in, and that you are online.";
        let answer = tool::succeed(&self.program, &arguments, cancel, message)?;
        let separate = self.arguments.iter().any(|a| a.contains("{out}"));
        let result = if separate { output } else { input };
        let signed = std::fs::read(&result).map_err(at(&result))?;
        if !pe::is_signed(&signed) {
            return Err(failed(message, answer.everything()));
        }
        Ok(signed)
    }
}

/// The player as the program of this application, not signed yet.
pub fn program(app: &App) -> Result<Vec<u8>, BuildError> {
    let mut resources = Resources::new();
    // The `.ico` format without its header: a group that refers to pictures.
    let mut group: Vec<u8> = Vec::new();
    let pictures = app.icon.windows();
    for value in [0_u16, 1, pictures.len() as u16] {
        group.extend(value.to_le_bytes());
    }
    for (id, (side, picture)) in (1_u16..).zip(pictures) {
        let side = u8::try_from(side).unwrap_or(0); // 0 means 256
        group.extend([side, side, 0, 0]);
        group.extend(1_u16.to_le_bytes());
        group.extend(32_u16.to_le_bytes());
        group.extend((picture.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
        resources.insert(pe::place(pe::ICON, id.into()), picture);
    }
    resources.insert(pe::place(pe::GROUP_ICON, 1), group);
    resources.insert(pe::place(pe::VERSION, 1), version_info(app));
    resources.insert(pe::place(pe::MANIFEST, 1), manifest(app).into_bytes());
    pe::with_resources(&app.player, resources).map_err(|reason| BuildError::Runtime {
        message: "The ready-made program for Windows cannot be used. Update or reinstall Silka \
                  Studio."
            .into(),
        details: reason.into(),
    })
}

/// One `.exe` with the project at its end.
pub fn single_file(
    app: &App,
    program: &[u8],
    signing: Option<&WindowsSigning>,
    cancel: &Cancel,
) -> Result<Vec<u8>, BuildError> {
    let appendix = pack::appendix(&app.pack);
    let mut exe = program.to_vec();
    // A signature starts at a multiple of 8. With the end of the pack there as
    // well, no filling comes between the two.
    let end = (exe.len() + appendix.len()).next_multiple_of(8);
    exe.resize(end - appendix.len(), 0);
    exe.extend(appendix);
    // Cannot fail: the headers were read a moment ago.
    let _ = pe::set_checksum(&mut exe);
    let Some(signing) = signing else {
        return Ok(exe);
    };
    let exe = signing.sign(&exe, &app.windows_file(), cancel)?;
    // The signature goes behind the project. A player that does not look before
    // it would start without an application, so better no file than that one.
    let work = WorkFolder::new()?;
    let path = work.path().join("signed.exe");
    files::write(&path, &exe)?;
    match Pack::open(&path) {
        Ok(_) => Ok(exe),
        Err(error) => Err(BuildError::Tool {
            message: "The program for signing changed the file in a way that hides your project \
                      in it. Choose “Folder in a .zip” to get a signed application."
                .into(),
            details: error.to_string(),
        }),
    }
}

/// A `.zip` with a folder: the program and beside it the project.
pub fn zip(
    app: &App,
    program: &[u8],
    signing: Option<&WindowsSigning>,
    cancel: &Cancel,
) -> Result<Vec<u8>, BuildError> {
    let signed;
    let program = match signing {
        Some(signing) => {
            signed = signing.sign(program, &app.windows_file(), cancel)?;
            &signed
        }
        None => program,
    };
    let folder = &app.file_name;
    zip_files(&[
        (format!("{folder}/{}", app.windows_file()), program, true),
        (format!("{folder}/project.pack"), &app.pack, false),
    ])
}

/// A `.zip` with these files; `true` marks a program that can be started.
pub fn zip_files(list: &[(String, &[u8], bool)]) -> Result<Vec<u8>, BuildError> {
    let failed = |error: zip::result::ZipError| BuildError::File {
        path: Path::new("project.zip").to_path_buf(),
        error: error.into(),
    };
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let time = zip::DateTime::from_date_and_time(2024, 1, 1, 0, 0, 0).unwrap_or_default();
    for (path, bytes, executable) in list {
        // A pack is compressed already.
        let method = if path.ends_with(".pack") {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        let options = SimpleFileOptions::default()
            .compression_method(method)
            .last_modified_time(time)
            // Without this a `.zip` made on Windows loses the permissions, and a
            // Mac does not start the application in it.
            .system(zip::System::Unix)
            .unix_permissions(if *executable { 0o755 } else { 0o644 });
        zip.start_file(path.as_str(), options).map_err(failed)?;
        zip.write_all(bytes).map_err(|error| failed(error.into()))?;
    }
    Ok(zip.finish().map_err(failed)?.into_inner())
}

/// Tells Windows how to run the program: with the modern controls (version 6),
/// sharp on every screen, with paths longer than 260 characters, and without
/// asking for an administrator.
fn manifest(app: &App) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="{id}" version="{version}.0" processorArchitecture="*"/>
  <description>{name}</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>
"#,
        id = xml(&app.id),
        version = app.version,
        name = xml(&app.name),
    )
}

/// The `VS_VERSIONINFO` that Explorer shows under Properties, Details.
fn version_info(app: &App) -> Vec<u8> {
    let mut numbers = app.version.split('.').map(|n| n.parse().unwrap_or(0_u16));
    let mut next = || u32::from(numbers.next().unwrap_or(0));
    let (major, minor, patch) = (next(), next(), next());
    let mut fixed = Vec::new();
    for value in [
        0xFEEF_04BD, // signature
        0x0001_0000, // version of this structure
        major << 16 | minor,
        patch << 16,
        major << 16 | minor,
        patch << 16,
        0x3F, // which flags are valid
        0,
        0x0004_0004, // Windows NT
        1,           // an application
        0,
        0,
        0,
    ] {
        fixed.extend(u32::to_le_bytes(value));
    }

    let version = format!("{}.0", app.version);
    let file = app.windows_file();
    let mut texts = vec![
        ("FileDescription", app.name.as_str()),
        ("FileVersion", &version),
        ("InternalName", &app.id),
        ("OriginalFilename", &file),
        ("ProductName", &app.name),
        ("ProductVersion", &version),
    ];
    if let Some(publisher) = &app.publisher {
        texts.push(("CompanyName", publisher));
        texts.push(("LegalCopyright", publisher));
    }
    let texts: Vec<_> = texts
        .into_iter()
        .map(|(key, text)| {
            let text = wide(text);
            // The length of a text is counted in characters, not in bytes.
            block(key, 1, text.len() / 2, &text, &[])
        })
        .collect();
    // 0409 is English and 04B0 (1200) is Unicode.
    let table = block("040904B0", 1, 0, &[], &texts);
    let texts = block("StringFileInfo", 1, 0, &[], &[table]);
    let translation = block("Translation", 0, 4, &[0x09, 0x04, 0xB0, 0x04], &[]);
    let languages = block("VarFileInfo", 1, 0, &[], &[translation]);
    block(
        "VS_VERSION_INFO",
        0,
        fixed.len(),
        &fixed,
        &[texts, languages],
    )
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// One block of version information; blocks are nested and all look the same.
fn block(key: &str, kind: u16, length: usize, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0; 2];
    out.extend((length as u16).to_le_bytes());
    out.extend(kind.to_le_bytes());
    out.extend(wide(key));
    for part in std::iter::once(value).chain(children.iter().map(Vec::as_slice)) {
        if !part.is_empty() {
            out.resize(out.len().next_multiple_of(4), 0);
            out.extend(part);
        }
    }
    let total = out.len() as u16;
    out[..2].copy_from_slice(&total.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::app;
    use crate::Target;
    use pelite::pe64::{Pe, PeFile};

    #[test]
    fn explorer_finds_icon_version_and_manifest() {
        for target in [Target::WindowsX64, Target::WindowsArm64] {
            let mut app = app(target);
            app.name = "Kopi & Teh <1>".into();
            app.publisher = Some("Toko Ä".into());
            let exe = program(&app).unwrap();
            let file = PeFile::from_bytes(&exe).unwrap();
            let resources = file.resources().unwrap();

            let version = resources.version_info().unwrap();
            let fixed = version.fixed().unwrap();
            assert_eq!(fixed.dwFileVersion.Major, 1);
            assert_eq!(fixed.dwFileVersion.Minor, 2);
            assert_eq!(fixed.dwFileVersion.Patch, 3);
            let language = version.translation()[0];
            for (key, text) in [
                ("ProductName", "Kopi & Teh <1>"),
                ("CompanyName", "Toko Ä"),
                ("FileVersion", "1.2.3.0"),
                ("OriginalFilename", "My Shop.exe"),
            ] {
                assert_eq!(version.value(language, key).as_deref(), Some(text), "{key}");
            }

            let manifest = resources.manifest().unwrap();
            for part in [
                "Kopi &amp; Teh &lt;1&gt;",
                "Microsoft.Windows.Common-Controls\" version=\"6.0.0.0",
                "PerMonitorV2",
                "longPathAware",
                "asInvoker",
            ] {
                assert!(manifest.contains(part), "{part}");
            }

            let (_, group) = resources.icons().next().unwrap().unwrap();
            let mut ico = Vec::new();
            group.write(&mut ico).unwrap();
            assert_eq!(&ico[..6], [0, 0, 1, 0, 7, 0]);
            assert_eq!(group.entries().len(), 7);
            for entry in group.entries() {
                let data = group.image(entry.nId).unwrap();
                assert_eq!(data.len(), entry.bytes_in_resource() as usize);
            }
        }
    }

    #[test]
    fn the_player_finds_the_project_at_the_end() {
        let app = app(Target::WindowsX64);
        let exe = single_file(&app, &program(&app).unwrap(), None, &Cancel::default()).unwrap();
        assert_eq!(exe.len() % 8, 0);
        let work = WorkFolder::new().unwrap();
        let path = work.path().join("a.exe");
        files::write(&path, &exe).unwrap();
        assert_eq!(Pack::open(&path).unwrap().to_bytes().unwrap(), app.pack);
    }

    #[test]
    fn a_password_in_the_settings_is_refused() {
        let app = app(Target::WindowsX64);
        let mut signing = WindowsSigning::signtool("signtool", "Me", "http://time");
        signing
            .arguments
            .splice(1..1, ["/p".into(), "secret".into()]);
        let error = zip(&app, &app.player, Some(&signing), &Cancel::default()).unwrap_err();
        assert!(error.to_string().contains("password"));
        assert!(!format!("{error:?}").contains("secret"));
    }

    #[cfg(unix)]
    #[test]
    fn one_signed_file_still_has_the_project() {
        let app = app(Target::WindowsX64);
        let plain = program(&app).unwrap();
        let cancel = Cancel::default();
        // What a signing program does: the signature goes to the end, and the
        // header says where it is.
        let mut signed = single_file(&app, &plain, None, &cancel).unwrap();
        let signature = [7_u8; 1000];
        let start = u32::from_le_bytes(signed[0x3C..0x40].try_into().unwrap()) as usize;
        let entry = start + 24 + 112 + 4 * 8;
        let end = signed.len() as u32;
        signed[entry..entry + 4].copy_from_slice(&end.to_le_bytes());
        signed[entry + 4..entry + 8].copy_from_slice(&(signature.len() as u32).to_le_bytes());
        signed.extend(signature);
        let work = WorkFolder::new().unwrap();
        let ready = work.path().join("ready.exe");
        files::write(&ready, &signed).unwrap();
        let signing = |script: &str| WindowsSigning {
            program: "/bin/sh".into(),
            arguments: ["-c", script, &ready.to_string_lossy(), "{in}", "{out}"]
                .map(String::from)
                .to_vec(),
        };
        let copy = signing("cp \"$0\" \"$2\"");
        let exe = single_file(&app, &plain, Some(&copy), &cancel).unwrap();
        assert!(pe::is_signed(&exe));
        let path = work.path().join("a.exe");
        files::write(&path, &exe).unwrap();
        assert_eq!(Pack::open(&path).unwrap().to_bytes().unwrap(), app.pack);
        // Something between the project and the signature is no good.
        signed.splice(end as usize..end as usize, [0; 8]);
        signed[entry..entry + 4].copy_from_slice(&(end + 8).to_le_bytes());
        files::write(&ready, &signed).unwrap();
        let error = single_file(&app, &plain, Some(&copy), &cancel).unwrap_err();
        assert!(error.to_string().contains("Folder in a .zip"));
    }

    #[cfg(unix)]
    #[test]
    fn signing_gets_the_file_and_must_leave_a_signature() {
        let app = app(Target::WindowsX64);
        let sh = |script: &str| WindowsSigning {
            program: "/bin/sh".into(),
            arguments: ["-c", script, "sh", "{in}", "{out}"]
                .map(String::from)
                .to_vec(),
        };
        let cancel = Cancel::default();
        let run = |signing| zip(&app, &app.player, Some(&signing), &cancel);
        let error = run(sh("cp \"$1\" \"$2\"")).unwrap_err();
        assert!(error.to_string().contains("Signing for Windows failed"));
        let error = run(sh("echo no token >&2; exit 1")).unwrap_err();
        assert!(error.details().unwrap().contains("no token"));
    }
}
