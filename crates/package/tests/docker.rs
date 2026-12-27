//! Installs and starts the packages on real Debian and Ubuntu systems, and the
//! Windows program with Wine.
//!
//! These tests need Docker, a connection, and real players for this processor
//! and `windows-x64`, so they only run when asked for:
//!
//! ```text
//! SILKA_STUDIO_RUNTIMES=$PWD/runtimes cargo test -p studio-package --test docker -- --ignored
//! ```

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{output, project, run, Folder};
use studio_model::pack::Pack;
use studio_package::{build_with, Options, Output, Runtimes, Target, WindowsSigning};

/// The system in the containers has the processor of this computer.
fn linux() -> Target {
    if cfg!(target_arch = "aarch64") {
        Target::LinuxArm64
    } else {
        Target::LinuxX64
    }
}

fn build(work: &Folder, name: &str, target: Target, options: &Options) -> Vec<PathBuf> {
    let players = std::env::var_os("SILKA_STUDIO_RUNTIMES").expect("SILKA_STUDIO_RUNTIMES");
    let folder = work.join("project");
    project(&folder, name);
    let built = build_with(
        &folder,
        target,
        target.outputs(),
        &Runtimes::in_folder(players),
        &work.join("out"),
        options,
        &|_| {},
    );
    built.unwrap().files
}

/// Runs a script in a new container, with the finished files in `/out`.
fn container(image: &str, platform: &str, out: &Path, script: &str) -> String {
    output(
        Command::new("docker")
            .args(["run", "--rm", "--memory", "1g", "--name"])
            .arg(format!("silka-studio-test-package-{}", std::process::id()))
            .args(["--platform", platform, "-v"])
            .arg(format!("{}:/out:ro", out.display()))
            .args(["-e", "DEBIAN_FRONTEND=noninteractive", image])
            .args(["sh", "-ec", script]),
    )
}

fn linux_platform() -> &'static str {
    if linux() == Target::LinuxArm64 {
        "linux/arm64"
    } else {
        "linux/amd64"
    }
}

#[test]
#[ignore = "needs Docker and real players"]
fn the_deb_installs_starts_and_goes_away() {
    let work = Folder::new("deb");
    let files = build(&work, "Kopi & Teh", linux(), &Options::default());
    let deb = files[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(deb.starts_with("kopi-teh_1.2.3_"));
    let script = format!(
        r#"
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends /out/{deb} >/dev/null 2>&1
        id=com.mycompany.shop
        test "$(dpkg-query -W -f '${{Status}}' $id)" = "install ok installed"
        test -z "$(dpkg --verify $id)"
        test "$(stat -c '%U %a' /usr/lib/$id/$id /usr/lib/$id/project.pack | tr '\n' ' ')" = "root 755 root 644 "
        test "$(readlink -f /usr/bin/$id)" = /usr/lib/$id/$id
        test "$(head -c 8 /usr/lib/$id/project.pack)" = SILKAPK1
        $id --self-test
        apt-get install -y -qq --no-install-recommends appstream desktop-file-utils >/dev/null 2>&1
        desktop-file-validate /usr/share/applications/$id.desktop
        # It would like a web page as well, which a project does not have.
        if appstreamcli validate --no-net /usr/share/metainfo/$id.metainfo.xml | grep '^E:'; then exit 1; fi
        grep -x 'Name=Kopi & Teh' /usr/share/applications/$id.desktop
        apt-get remove -y -qq $id >/dev/null 2>&1
        test ! -e /usr/lib/$id
        test ! -e /usr/bin/$id
        echo finished
        "#
    );
    for image in ["debian:12", "debian:trixie", "ubuntu:22.04", "ubuntu:26.04"] {
        let text = container(image, linux_platform(), &work.join("out"), &script);
        assert!(text.ends_with("finished\n"), "{image}: {text}");
    }
}

#[test]
#[ignore = "needs Docker and real players"]
fn the_archive_installs_for_one_user() {
    let work = Folder::new("tar");
    let files = build(&work, "It's 100% Shop", linux(), &Options::default());
    let archive = files[1].file_name().unwrap().to_string_lossy().into_owned();
    let script = format!(
        r#"
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends desktop-file-utils >/dev/null 2>&1
        useradd -m -d '/home/a $b 100%' user
        cd /tmp && tar -xzf "/out/{archive}" && chown -R user it-s-100-shop-1.2.3
        cat >/tmp/check.sh <<'EOF'
        set -eu
        cd /tmp/it-s-100-shop-1.2.3
        ./install.sh
        ./install.sh >/dev/null
        id=com.mycompany.shop
        share="$HOME/.local/share"
        cmp app/$id "$share/$id/$id"
        cmp app/project.pack "$share/$id/project.pack"
        test -x "$HOME/.local/bin/$id"
        test -f "$share/icons/hicolor/256x256/apps/$id.png"
        desktop-file-validate "$share/applications/$id.desktop"
        cat "$share/applications/$id.desktop"
        find "$HOME/.local" -name '*.new'
        if ./install.sh --wrong 2>/dev/null; then exit 1; fi
EOF
        su user -c 'sh /tmp/check.sh'
        "#
    );
    let text = container("debian:12", linux_platform(), &work.join("out"), &script);
    assert!(text.contains("It's 100% Shop is installed."), "{text}");
    // Debian without GTK: the script says what is missing.
    assert!(text.contains("  libgtk-3.so.0\n"), "{text}");
    assert!(!text.contains(".new"), "{text}");
    let exec = r#"Exec="/home/a \\$b 100%%/.local/share/com.mycompany.shop/com.mycompany.shop""#;
    assert!(text.contains(exec), "{text}");
}

#[test]
#[ignore = "needs Docker and real players"]
fn the_windows_program_starts_and_can_be_signed() {
    let work = Folder::new("exe");
    let files = build(&work, "Kopi & Teh", Target::WindowsX64, &Options::default());
    let bytes = fs::read(&files[1]).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    zip.extract(work.join("out")).unwrap();

    // The container signs with a certificate it makes for itself.
    let signed = work.join("signed");
    fs::create_dir(&signed).unwrap();
    let script = r#"
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends osslsigncode openssl >/dev/null 2>&1
        openssl req -x509 -newkey rsa:2048 -nodes -keyout k -out c -days 30 -subj /CN=Test \
            -addext extendedKeyUsage=codeSigning 2>/dev/null
        osslsigncode sign -certs c -key k -h sha256 -in /in.exe -out s.exe
        osslsigncode verify -CAfile c s.exe
        cat s.exe >/signed.exe
    "#;
    let sign = format!(
        ": >\"$2\" && exec docker run --rm --memory 1g \
         --name silka-studio-test-sign-$$ -v \"$1:/in.exe:ro\" -v \"$2:/signed.exe\" \
         -e DEBIAN_FRONTEND=noninteractive debian:trixie sh -ec '{script}'"
    );
    let options = Options {
        windows_signing: Some(WindowsSigning {
            program: "/bin/sh".into(),
            arguments: ["-c", &sign, "sh", "{in}", "{out}"]
                .map(String::from)
                .to_vec(),
        }),
        ..Options::default()
    };
    let players = std::env::var_os("SILKA_STUDIO_RUNTIMES").unwrap();
    let make = |output| {
        build_with(
            &work.join("project"),
            Target::WindowsX64,
            &[output],
            &Runtimes::in_folder(&players),
            &signed,
            &options,
            &|_| {},
        )
    };
    let built = make(Output::WindowsZip).unwrap();
    assert_eq!(built.notes, Vec::<String>::new());
    // The certificate lies behind the project, which is still found.
    let single = make(Output::WindowsExe).unwrap();
    let pack = Pack::open(&single.files[0]).unwrap();
    assert_eq!(pack.project().unwrap().name, "Kopi & Teh");
    fs::copy(&single.files[0], work.join("out/signed.exe")).unwrap();
    let bytes = fs::read(&built.files[0]).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    zip.extract(work.join("out/signed")).unwrap();

    let script = r#"
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends wine wine64 >/dev/null 2>&1
        export WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml="
        wineboot -i >/dev/null 2>&1
        wine "/out/Kopi & Teh-1.2.3-windows-x64.exe" --self-test
        wine "/out/Kopi & Teh/Kopi & Teh.exe" --self-test
        wine /out/signed.exe --self-test
        wine "/out/signed/Kopi & Teh/Kopi & Teh.exe" --self-test
        echo finished
    "#;
    let text = container("debian:trixie", "linux/amd64", &work.join("out"), script);
    assert!(text.ends_with("finished\n"), "{text}");
}

#[test]
#[ignore = "needs real players"]
fn other_programs_can_read_what_was_written() {
    use pelite::pe64::{Pe, PeFile};

    for target in [Target::WindowsX64, Target::WindowsArm64] {
        let work = Folder::new("read");
        let files = build(&work, "Shop", target, &Options::default());
        run(Command::new("unzip").arg("-tq").arg(&files[1]));
        run(Command::new("unzip")
            .arg("-q")
            .arg(&files[1])
            .arg("-d")
            .arg(work.join("zip")));
        // 7-Zip opens the program as an archive of its sections and resources.
        // It refuses every program with something at its end, so not the single
        // file.
        let program = work.join("zip/Shop/Shop.exe");
        let list = output(Command::new("7z").arg("l").arg(&program));
        for part in [".rsrc/GROUP_ICON/1", ".rsrc/ICON/1.ico", ".rsrc/MANIFEST/1"] {
            assert!(list.contains(part), "{target}: {list}");
        }
        for file in [&program, &files[0]] {
            let bytes = fs::read(file).unwrap();
            let resources = PeFile::from_bytes(&bytes).unwrap().resources().unwrap();
            assert!(resources.manifest().unwrap().contains("PerMonitorV2"));
            let version = resources.version_info().unwrap();
            let language = version.translation()[0];
            let name = version.value(language, "ProductName");
            assert_eq!(name.as_deref(), Some("Shop"), "{target}");
        }
        let pack = Pack::open(&files[0]).unwrap();
        assert_eq!(pack.project().unwrap().name, "Shop");
        assert_eq!(
            Pack::open(&work.join("zip/Shop/project.pack")).unwrap(),
            pack
        );
    }
}
