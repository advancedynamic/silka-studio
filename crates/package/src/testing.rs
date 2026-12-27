//! Stand-ins for the players, which are not in the repository.

use studio_model::pack::Pack;
use studio_model::{store, templates};

use crate::app::App;
use crate::Target;

/// The smallest file that is, for its headers, a program for this system.
pub fn fake_player(target: Target) -> Vec<u8> {
    let mut out = vec![0; 1024];
    let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    match target {
        Target::MacArm64 | Target::MacX64 => {
            let cpu: u32 = if target == Target::MacArm64 {
                0x0100_000C
            } else {
                0x0100_0007
            };
            put(0, &0xFEED_FACF_u32.to_le_bytes());
            put(4, &cpu.to_le_bytes());
        }
        Target::LinuxX64 | Target::LinuxArm64 => {
            let machine: u16 = if target == Target::LinuxX64 { 62 } else { 183 };
            put(0, b"\x7FELF\x02\x01\x01");
            put(18, &machine.to_le_bytes());
        }
        Target::WindowsX64 | Target::WindowsArm64 => {
            let machine: u16 = if target == Target::WindowsX64 {
                0x8664
            } else {
                0xAA64
            };
            put(0, b"MZ");
            put(0x3C, &0x80_u32.to_le_bytes());
            put(0x80, b"PE\0\0");
            put(0x84, &machine.to_le_bytes());
            put(0x86, &1_u16.to_le_bytes()); // one section
            put(0x94, &240_u16.to_le_bytes()); // size of the optional header
            put(0x96, &0x22_u16.to_le_bytes()); // a program with large addresses
            let optional = 0x98;
            put(optional, &0x020B_u16.to_le_bytes());
            for (at, value) in [
                (4, 512_u32),      // size of the code
                (16, 0x1000),      // where it starts
                (20, 0x1000),      // where the code is
                (24, 0x4000_0000), // address in memory
                (32, 0x1000),      // section alignment
                (36, 512),         // file alignment
                (40, 6),           // oldest system
                (48, 6),           // oldest subsystem
                (56, 0x2000),      // size of the image
                (60, 512),         // size of the headers
                (68, 2),           // with windows, no console
                (108, 16),         // directories
            ] {
                put(optional + at, &value.to_le_bytes());
            }
            let section = optional + 240;
            put(section, b".text\0\0\0");
            for (at, value) in [
                (8, 512_u32),
                (12, 0x1000),
                (16, 512),
                (20, 512),
                (36, 0x6000_0020),
            ] {
                put(section + at, &value.to_le_bytes());
            }
            put(512, &[0xC3]); // return
        }
    }
    out
}

pub fn app(target: Target) -> App {
    let mut project = templates::form("My Shop");
    project.id = "com.mycompany.Shop".into();
    project.version = "1.2.3".into();
    let pack = Pack::new(store::to_files(&project).unwrap()).unwrap();
    App::new(&project, &pack, fake_player(target), None).unwrap()
}
