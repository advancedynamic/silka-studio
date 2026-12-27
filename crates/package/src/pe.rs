//! Resources for a finished Windows program: icon, version and manifest.
//!
//! The program is not linked again. A new section with the resources goes after
//! the last one and the headers point to it, which works on any system.

use std::collections::BTreeMap;

pub const ICON: u32 = 3;
pub const GROUP_ICON: u32 = 14;
pub const VERSION: u32 = 16;
pub const MANIFEST: u32 = 24;
/// English (United States), which Windows falls back to.
pub const ENGLISH: u32 = 0x0409;

/// Names of resources sort before numbers, as Windows wants it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Name(Vec<u16>),
    Id(u32),
}

/// Kind, name and language of a resource.
pub type Place = (Key, Key, Key);
pub type Resources = BTreeMap<Place, Vec<u8>>;

pub fn place(kind: u32, id: u32) -> Place {
    (Key::Id(kind), Key::Id(id), Key::Id(ENGLISH))
}

/// Where the parts of the headers are.
struct Headers {
    /// Start of the file header, after the signature `PE\0\0`.
    file: usize,
    optional: usize,
    directories: usize,
    sections: Vec<Section>,
    /// Where the header of the next section would go.
    next_section: usize,
}

struct Section {
    address: u32,
    size: u32,
    file_at: u32,
    file_size: u32,
}

type Defect = &'static str;

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, Defect> {
    at.checked_add(2)
        .and_then(|end| bytes.get(at..end))
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or("it is cut off")
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, Defect> {
    at.checked_add(4)
        .and_then(|end| bytes.get(at..end))
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or("it is cut off")
}

fn set_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

const RESOURCE_DIRECTORY: usize = 2;
const CERTIFICATE_DIRECTORY: usize = 4;

fn headers(exe: &[u8]) -> Result<Headers, Defect> {
    if !exe.starts_with(b"MZ") {
        return Err("it is not a Windows program");
    }
    let start = u32_at(exe, 0x3C)? as usize;
    if u32_at(exe, start)? != 0x0000_4550 {
        return Err("it is not a Windows program");
    }
    let file = start + 4;
    let count = usize::from(u16_at(exe, file + 2)?);
    let optional = file + 20;
    if u16_at(exe, optional)? != 0x020B {
        return Err("it is not a 64-bit program");
    }
    let sections_at = optional + usize::from(u16_at(exe, file + 16)?);
    let directories = optional + 112;
    if (u32_at(exe, optional + 108)? as usize) <= CERTIFICATE_DIRECTORY
        || sections_at < directories + 8 * (CERTIFICATE_DIRECTORY + 1)
    {
        return Err("its header is too short");
    }
    let sections = (0..count)
        .map(|i| {
            let at = sections_at + 40 * i;
            Ok(Section {
                size: u32_at(exe, at + 8)?,
                address: u32_at(exe, at + 12)?,
                file_size: u32_at(exe, at + 16)?,
                file_at: u32_at(exe, at + 20)?,
            })
        })
        .collect::<Result<Vec<_>, Defect>>()?;
    Ok(Headers {
        file,
        optional,
        directories,
        next_section: sections_at + 40 * count,
        sections,
    })
}

/// Whether the program has a digital signature.
pub fn is_signed(exe: &[u8]) -> bool {
    headers(exe)
        .and_then(|h| u32_at(exe, h.directories + 8 * CERTIFICATE_DIRECTORY + 4))
        .is_ok_and(|size| size != 0)
}

/// The program with these resources. Of a kind that is given, all resources the
/// program had are replaced; its other kinds stay.
pub fn with_resources(exe: &[u8], new: Resources) -> Result<Vec<u8>, Defect> {
    let h = headers(exe)?;
    if is_signed(exe) {
        return Err("it is already signed, and a change would break the signature");
    }
    let section_step = u32_at(exe, h.optional + 32)?;
    let file_step = u32_at(exe, h.optional + 36)?;
    if !section_step.is_power_of_two() || !file_step.is_power_of_two() {
        return Err("its header is damaged");
    }
    let first_data = h
        .sections
        .iter()
        .filter(|s| s.file_size > 0)
        .map(|s| s.file_at)
        .min()
        .unwrap_or(0)
        .min(u32_at(exe, h.optional + 60)?) as usize;
    let header_end = h.next_section + 40;
    if header_end > first_data || exe.get(h.next_section..header_end) != Some(&[0; 40][..]) {
        return Err("its header has no room for another section");
    }

    let mut all = read_resources(exe, &h)?;
    all.retain(|(kind, _, _), _| !new.keys().any(|(replaced, _, _)| replaced == kind));
    all.extend(new);

    let end = h
        .sections
        .iter()
        .map(|s| u64::from(s.address) + u64::from(s.size.max(s.file_size)))
        .max()
        .unwrap_or(0);
    let too_large = "it is too large";
    let address =
        u32::try_from(end.next_multiple_of(section_step.into())).map_err(|_| too_large)?;
    let data = write_resources(&all, address);
    let size = u32::try_from(data.len()).map_err(|_| too_large)?;
    let file_at = u32::try_from((exe.len() as u64).next_multiple_of(file_step.into()))
        .map_err(|_| too_large)?;
    let file_size = size
        .checked_next_multiple_of(file_step)
        .filter(|size| file_at.checked_add(*size).is_some())
        .ok_or(too_large)?;
    let image_end = address
        .checked_add(size)
        .and_then(|end| end.checked_next_multiple_of(section_step))
        .ok_or(too_large)?;

    let mut out = exe.to_vec();
    out.resize(file_at as usize, 0);
    out.extend(data);
    out.resize((file_at + file_size) as usize, 0);

    let at = h.next_section;
    out[at..at + 8].copy_from_slice(b".rsrc\0\0\0");
    for (offset, value) in [
        (8, size),
        (12, address),
        (16, file_size),
        (20, file_at),
        (36, 0x4000_0040), // initialised data, readable
    ] {
        set_u32(&mut out, at + offset, value);
    }
    let count = h.sections.len() as u16 + 1;
    out[h.file + 2..h.file + 4].copy_from_slice(&count.to_le_bytes());
    let initialised = u32_at(exe, h.optional + 8)?;
    set_u32(
        &mut out,
        h.optional + 8,
        initialised.wrapping_add(file_size),
    );
    set_u32(&mut out, h.optional + 56, image_end);
    let directory = h.directories + 8 * RESOURCE_DIRECTORY;
    set_u32(&mut out, directory, address);
    set_u32(&mut out, directory + 4, size);
    set_checksum(&mut out)?;
    Ok(out)
}

/// Writes the checksum of the whole file into the header. Windows itself only
/// looks at it for drivers, but some virus scanners distrust a wrong one.
pub fn set_checksum(exe: &mut [u8]) -> Result<(), Defect> {
    let at = headers(exe)?.optional + 64;
    set_u32(exe, at, 0);
    let mut sum = 0_u64;
    for pair in exe.chunks(2) {
        sum += u64::from(u16::from_le_bytes([pair[0], *pair.get(1).unwrap_or(&0)]));
    }
    while sum > 0xFFFF {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    set_u32(exe, at, (sum as u32).wrapping_add(exe.len() as u32));
    Ok(())
}

/// The resources the program already has.
fn read_resources(exe: &[u8], h: &Headers) -> Result<Resources, Defect> {
    let directory = h.directories + 8 * RESOURCE_DIRECTORY;
    let (address, size) = (u32_at(exe, directory)?, u32_at(exe, directory + 4)?);
    let mut found = Resources::new();
    if address == 0 || size == 0 {
        return Ok(found);
    }
    let section = h
        .sections
        .iter()
        .find(|s| (s.address..s.address.saturating_add(s.file_size)).contains(&address))
        .ok_or("its resources are damaged")?;
    let start = section.file_at as usize;
    let bytes = exe
        .get(start..start + section.file_size as usize)
        .ok_or("it is cut off")?;
    // Positions in the tables count from the start of the resources, which is
    // usually, but not always, the start of the section.
    let base = (address - section.address) as usize;
    let table = |at: u32| -> Result<Vec<(Key, u32)>, Defect> {
        let at = base + at as usize;
        let count = usize::from(u16_at(bytes, at + 12)?) + usize::from(u16_at(bytes, at + 14)?);
        (0..count)
            .map(|i| {
                let entry = at + 16 + 8 * i;
                let (key, target) = (u32_at(bytes, entry)?, u32_at(bytes, entry + 4)?);
                let key = if key & SUBTABLE == 0 {
                    Key::Id(key)
                } else {
                    let at = base + (key & !SUBTABLE) as usize;
                    let length = usize::from(u16_at(bytes, at)?);
                    let text = (0..length).map(|i| u16_at(bytes, at + 2 + 2 * i));
                    Key::Name(text.collect::<Result<_, _>>()?)
                };
                Ok((key, target))
            })
            .collect()
    };
    let deeper = |target: u32| {
        (target & SUBTABLE != 0)
            .then_some(target & !SUBTABLE)
            .ok_or("its resources are damaged")
    };
    for (kind, names) in table(0)? {
        for (name, languages) in table(deeper(names)?)? {
            for (language, entry) in table(deeper(languages)?)? {
                let at = base + entry as usize;
                let length = u32_at(bytes, at + 4)? as usize;
                let from = u32_at(bytes, at)?
                    .checked_sub(section.address)
                    .ok_or("its resources are damaged")? as usize;
                let data = bytes.get(from..from.saturating_add(length));
                let data = data.ok_or("its resources are damaged")?.to_vec();
                found.insert((kind.clone(), name.clone(), language), data);
            }
        }
    }
    Ok(found)
}

/// Marks a position that leads to another table, or a key that is a name.
const SUBTABLE: u32 = 0x8000_0000;

/// The section: three levels of tables (kind, name, language), then the entries
/// of the data, the names, and the data.
fn write_resources(resources: &Resources, address: u32) -> Vec<u8> {
    type Names<'a> = BTreeMap<&'a Key, BTreeMap<&'a Key, &'a Vec<u8>>>;
    let mut kinds: BTreeMap<&Key, Names> = BTreeMap::new();
    for ((kind, name, language), data) in resources {
        let names = kinds.entry(kind).or_default();
        names.entry(name).or_default().insert(language, data);
    }

    let table_size = |entries: usize| 16 + 8 * entries;
    let name_tables: usize = kinds.values().map(|names| table_size(names.len())).sum();
    let language_tables: usize = kinds
        .values()
        .flat_map(BTreeMap::values)
        .map(|languages| table_size(languages.len()))
        .sum();
    let mut next_names = table_size(kinds.len());
    let mut next_languages = next_names + name_tables;
    let mut next_entry = next_languages + language_tables;
    let texts_at = next_entry + 16 * resources.len();

    let mut texts = Vec::new();
    let mut key = |key: &Key| match key {
        Key::Id(id) => *id,
        Key::Name(name) => {
            let at = texts_at + texts.len();
            texts.extend_from_slice(&(name.len() as u16).to_le_bytes());
            texts.extend(name.iter().flat_map(|c| c.to_le_bytes()));
            at as u32 | SUBTABLE
        }
    };
    let head = |out: &mut Vec<u8>, keys: &mut dyn Iterator<Item = &&Key>| {
        let (names, ids): (Vec<&Key>, _) =
            keys.copied().partition(|key| matches!(key, Key::Name(_)));
        out.extend_from_slice(&[0; 12]); // no flags, no time, no version
        out.extend_from_slice(&(names.len() as u16).to_le_bytes());
        out.extend_from_slice(&(ids.len() as u16).to_le_bytes());
    };
    let push = |out: &mut Vec<u8>, key: u32, target: u32| {
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&target.to_le_bytes());
    };

    let mut out = Vec::new();
    head(&mut out, &mut kinds.keys());
    for (kind, names) in &kinds {
        push(&mut out, key(kind), next_names as u32 | SUBTABLE);
        next_names += table_size(names.len());
    }
    for names in kinds.values() {
        head(&mut out, &mut names.keys());
        for (name, languages) in names {
            push(&mut out, key(name), next_languages as u32 | SUBTABLE);
            next_languages += table_size(languages.len());
        }
    }
    for languages in kinds.values().flat_map(BTreeMap::values) {
        head(&mut out, &mut languages.keys());
        for language in languages.keys() {
            push(&mut out, key(language), next_entry as u32);
            next_entry += 16;
        }
    }

    let mut data_at = (texts_at + texts.len()).next_multiple_of(8);
    let data: Vec<&Vec<u8>> = kinds
        .values()
        .flat_map(BTreeMap::values)
        .flat_map(|languages| languages.values().copied())
        .collect();
    for data in &data {
        // Unlike the tables this is an address in the running program.
        push(&mut out, address + data_at as u32, data.len() as u32);
        out.extend_from_slice(&[0; 8]);
        data_at = (data_at + data.len()).next_multiple_of(8);
    }
    out.extend(texts);
    for data in data {
        out.resize(out.len().next_multiple_of(8), 0);
        out.extend_from_slice(data);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::fake_player;
    use crate::Target;
    use pelite::pe64::{Pe, PeFile};

    fn some() -> Resources {
        Resources::from([
            (place(MANIFEST, 1), b"<assembly/>".to_vec()),
            (place(10, 7), vec![7; 1001]),
            (
                (
                    Key::Name("PICTURE".encode_utf16().collect()),
                    Key::Name("ONE".encode_utf16().collect()),
                    Key::Id(0),
                ),
                b"named".to_vec(),
            ),
        ])
    }

    #[test]
    fn another_reader_finds_every_resource() {
        for target in [Target::WindowsX64, Target::WindowsArm64] {
            let exe = with_resources(&fake_player(target), some()).unwrap();
            let file = PeFile::from_bytes(&exe).unwrap();
            let resources = file.resources().unwrap();
            assert_eq!(resources.manifest().unwrap(), "<assembly/>");
            assert_eq!(
                resources
                    .find_resource(&["PICTURE".into(), "ONE".into()])
                    .unwrap(),
                b"named"
            );
            assert_eq!(
                resources
                    .find_resource(&[10_u16.into(), 7_u16.into()])
                    .unwrap(),
                &[7; 1001][..]
            );
            let header = file.optional_header();
            assert_eq!(header.SizeOfImage % header.SectionAlignment, 0);
            assert_eq!(exe.len() % header.FileAlignment as usize, 0);
            assert_eq!(header.CheckSum, checksum_of(&exe));
        }
    }

    /// The checksum written the long way, with a carry after every step.
    fn checksum_of(exe: &[u8]) -> u32 {
        let at = headers(exe).unwrap().optional + 64;
        let mut sum = 0_u32;
        for i in (0..exe.len()).step_by(2) {
            let skip = i == at || i == at + 2;
            let word = if skip {
                0
            } else {
                u32::from(u16_at(exe, i).unwrap())
            };
            sum += word;
            sum = (sum & 0xFFFF) + (sum >> 16);
        }
        sum + exe.len() as u32
    }

    #[test]
    fn replaces_only_the_kinds_that_are_given() {
        let first = with_resources(&fake_player(Target::WindowsX64), some()).unwrap();
        assert_eq!(
            read_resources(&first, &headers(&first).unwrap()),
            Ok(some())
        );
        let new = Resources::from([(place(MANIFEST, 2), b"<new/>".to_vec())]);
        let second = with_resources(&first, new.clone()).unwrap();
        let mut expected = some();
        expected.remove(&place(MANIFEST, 1));
        expected.extend(new);
        assert_eq!(
            read_resources(&second, &headers(&second).unwrap()),
            Ok(expected)
        );
    }

    #[test]
    fn damaged_programs_are_refused_without_a_panic() {
        let good = with_resources(&fake_player(Target::WindowsX64), some()).unwrap();
        for length in 0..good.len().min(2000) {
            let _ = with_resources(&good[..length], some());
        }
        // Any single byte of the headers and the resources can be wrong.
        for at in (0..1024).chain(good.len() - 2048..good.len()) {
            for value in [0, 1, 0x7F, 0xFF] {
                let mut bad = good.clone();
                bad[at] = value;
                let _ = with_resources(&bad, some());
            }
        }
        assert!(with_resources(b"\x7FELF", some()).is_err());
    }

    #[test]
    fn a_signed_program_is_refused() {
        let mut exe = fake_player(Target::WindowsX64);
        assert!(!is_signed(&exe));
        let at = headers(&exe).unwrap().directories + 8 * CERTIFICATE_DIRECTORY + 4;
        set_u32(&mut exe, at, 8);
        assert!(is_signed(&exe));
        assert!(with_resources(&exe, some()).unwrap_err().contains("signed"));
    }
}
