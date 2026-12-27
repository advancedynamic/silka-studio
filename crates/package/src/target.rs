//! The systems and the kinds of file an application can be built for.

use std::fmt;
use std::str::FromStr;

/// A system and its processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Target {
    MacArm64,
    MacX64,
    WindowsX64,
    WindowsArm64,
    LinuxX64,
    LinuxArm64,
}

impl Target {
    pub const ALL: [Self; 6] = [
        Self::MacArm64,
        Self::MacX64,
        Self::WindowsX64,
        Self::WindowsArm64,
        Self::LinuxX64,
        Self::LinuxArm64,
    ];

    /// The name in folders and file names, for example `mac-arm64`.
    pub fn key(self) -> &'static str {
        match self {
            Self::MacArm64 => "mac-arm64",
            Self::MacX64 => "mac-x64",
            Self::WindowsX64 => "windows-x64",
            Self::WindowsArm64 => "windows-arm64",
            Self::LinuxX64 => "linux-x64",
            Self::LinuxArm64 => "linux-arm64",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|target| target.key() == key)
    }

    /// For the user.
    pub fn title(self) -> &'static str {
        match self {
            Self::MacArm64 => "Mac with an Apple chip",
            Self::MacX64 => "Mac with an Intel processor",
            Self::WindowsX64 => "Windows",
            Self::WindowsArm64 => "Windows on ARM",
            Self::LinuxX64 => "Linux",
            Self::LinuxArm64 => "Linux on ARM",
        }
    }

    /// The system this program was built for, to preselect it.
    pub fn current() -> Option<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => Some(Self::MacArm64),
            ("macos", "x86_64") => Some(Self::MacX64),
            ("windows", "x86_64") => Some(Self::WindowsX64),
            ("windows", "aarch64") => Some(Self::WindowsArm64),
            ("linux", "x86_64") => Some(Self::LinuxX64),
            ("linux", "aarch64") => Some(Self::LinuxArm64),
            _ => None,
        }
    }

    /// What can be made for this system, the most useful first.
    pub fn outputs(self) -> &'static [Output] {
        match self {
            Self::MacArm64 | Self::MacX64 => &[Output::MacDmg, Output::MacApp],
            Self::WindowsX64 | Self::WindowsArm64 => &[Output::WindowsExe, Output::WindowsZip],
            Self::LinuxX64 | Self::LinuxArm64 => &[Output::LinuxDeb, Output::LinuxTarGz],
        }
    }

    /// The file name of the player for this system.
    pub(crate) fn player(self) -> &'static str {
        match self {
            Self::WindowsX64 | Self::WindowsArm64 => "silka-player.exe",
            _ => "silka-player",
        }
    }

    /// The file name of the player in a release, where all files share a folder.
    pub(crate) fn release_file(self) -> String {
        let ending = match self {
            Self::WindowsX64 | Self::WindowsArm64 => ".exe",
            _ => "",
        };
        format!("silka-player-{}{ending}", self.key())
    }

    /// Whether these are the first bytes of a program for this system. It keeps
    /// a mixed-up runtime out of an application somebody else has to start.
    pub(crate) fn fits(self, program: &[u8]) -> bool {
        let u16_at = |at: usize| {
            let bytes = program.get(at..at.checked_add(2)?)?;
            Some(u16::from_le_bytes(bytes.try_into().ok()?))
        };
        let u32_at = |at: usize| {
            let bytes = program.get(at..at.checked_add(4)?)?;
            Some(u32::from_le_bytes(bytes.try_into().ok()?))
        };
        let mach_o = |cpu: u32| u32_at(0) == Some(0xFEED_FACF) && u32_at(4) == Some(cpu);
        let elf = |machine: u16| {
            // 64 bits, little endian.
            program.starts_with(b"\x7FELF\x02\x01") && u16_at(18) == Some(machine)
        };
        let pe = |machine: u16| {
            let header = u32_at(0x3C).unwrap_or(u32::MAX) as usize;
            program.starts_with(b"MZ")
                && u32_at(header) == Some(0x0000_4550)
                && u16_at(header.saturating_add(4)) == Some(machine)
        };
        match self {
            Self::MacArm64 => mach_o(0x0100_000C),
            Self::MacX64 => mach_o(0x0100_0007),
            Self::WindowsX64 => pe(0x8664),
            Self::WindowsArm64 => pe(0xAA64),
            Self::LinuxX64 => elf(62),
            Self::LinuxArm64 => elf(183),
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

impl FromStr for Target {
    type Err = String;

    fn from_str(key: &str) -> Result<Self, String> {
        Self::from_key(key).ok_or_else(|| {
            let known: Vec<_> = Self::ALL.iter().map(|target| target.key()).collect();
            format!("“{key}” is not a system. Use one of: {}.", known.join(", "))
        })
    }
}

/// A kind of file to make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Output {
    MacApp,
    MacDmg,
    WindowsExe,
    WindowsZip,
    LinuxDeb,
    LinuxTarGz,
}

impl Output {
    pub const ALL: [Self; 6] = [
        Self::MacApp,
        Self::MacDmg,
        Self::WindowsExe,
        Self::WindowsZip,
        Self::LinuxDeb,
        Self::LinuxTarGz,
    ];

    /// The usual ending, also the name on the command line.
    pub fn key(self) -> &'static str {
        match self {
            Self::MacApp => "app",
            Self::MacDmg => "dmg",
            Self::WindowsExe => "exe",
            Self::WindowsZip => "zip",
            Self::LinuxDeb => "deb",
            Self::LinuxTarGz => "tar.gz",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|output| output.key() == key)
    }

    /// For the user.
    pub fn title(self) -> &'static str {
        match self {
            Self::MacApp => "Application (.app)",
            Self::MacDmg => "Disk image (.dmg)",
            Self::WindowsExe => "One program file (.exe)",
            Self::WindowsZip => "Folder in a .zip",
            Self::LinuxDeb => "Package for Debian and Ubuntu (.deb)",
            Self::LinuxTarGz => "Archive for any Linux (.tar.gz)",
        }
    }

    /// When to choose it.
    pub fn help(self) -> &'static str {
        match self {
            Self::MacApp => "To try it on this computer.",
            Self::MacDmg => {
                "To send to others: they open it and drag the application to Applications."
            }
            Self::WindowsExe => "To send to others: one file that starts with a double click.",
            Self::WindowsZip => "Others unpack the folder first and start the program in it.",
            Self::LinuxDeb => "Others install it with a double click.",
            Self::LinuxTarGz => "For other kinds of Linux. It has a small install program.",
        }
    }

    /// Whether the computer the Studio runs on can make it. If not, `Err` says
    /// what to choose instead.
    pub fn available_here(self, target: Target) -> Result<(), String> {
        crate::Host::current().allows(target, self)
    }
}

impl fmt::Display for Output {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_output_belongs_to_a_target_and_keys_are_unique() {
        for output in Output::ALL {
            assert!(Target::ALL.iter().any(|t| t.outputs().contains(&output)));
            assert_eq!(Output::from_key(output.key()), Some(output));
        }
        for target in Target::ALL {
            assert_eq!(target.key().parse(), Ok(target));
        }
        assert!("beos".parse::<Target>().unwrap_err().contains("linux-x64"));
    }

    #[test]
    fn only_the_right_program_fits() {
        for target in Target::ALL {
            let program = crate::testing::fake_player(target);
            for other in Target::ALL {
                assert_eq!(other.fits(&program), other == target, "{target} as {other}");
            }
            assert!(!target.fits(b""));
            assert!(!target.fits(b"MZ"));
            assert!(!target.fits(&[0xFF; 64]));
        }
        // A header position that points past the end.
        let mut broken = b"MZ".to_vec();
        broken.resize(0x3C, 0);
        broken.extend([0xFF; 4]);
        assert!(!Target::WindowsX64.fits(&broken));
    }
}
