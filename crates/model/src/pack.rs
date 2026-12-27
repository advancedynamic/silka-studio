//! A pack: a whole project in one file, the way it is shipped.
//!
//! ```text
//! SILKAPK1                    8 bytes
//! length of the manifest      4 bytes, little endian
//! SHA-256 of the manifest    32 bytes
//! manifest                    JSON: path, size, packed size and hash of every file
//! the files                   deflate, in the order of the manifest
//! ```
//!
//! Appended to an executable it is followed by its length (8 bytes, little
//! endian) and the magic again, so it is found from the end of the file.
//!
//! The hashes find damage. They do not prove who made a pack; that is the job
//! of the signature of the application.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::document::Project;
use crate::paths::path_defect;
use crate::store::{self, StoreError};

/// The first bytes of a pack.
pub const MAGIC: &[u8; 8] = b"SILKAPK1";
/// The largest file in a pack, unpacked.
pub const MAX_FILE: u64 = 256 << 20;
/// The largest pack, unpacked.
pub const MAX_TOTAL: u64 = 1 << 30;
/// The most files in a pack.
pub const MAX_FILES: usize = 10_000;
const MAX_MANIFEST: u64 = 8 << 20;
const HEAD: u64 = 8 + 4 + 32;
const FOOTER: u64 = 8 + 8;

/// Why a pack cannot be used.
#[derive(Debug)]
pub enum PackError {
    /// There is no pack here.
    NotAPack,
    /// The pack is cut off, changed or was not made by the Studio.
    Damaged(String),
    /// More or larger files than a pack may have.
    TooLarge(String),
    Store(StoreError),
    Io(io::Error),
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAPack => f.write_str("There is no packed application here."),
            Self::Damaged(reason) => write!(f, "The packed application is damaged: {reason}."),
            Self::TooLarge(reason) => write!(f, "The application is too large: {reason}."),
            Self::Store(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PackError {}

impl From<io::Error> for PackError {
    fn from(error: io::Error) -> Self {
        // A pack that ends too early is damage, not a problem of the disk.
        if error.kind() == io::ErrorKind::UnexpectedEof {
            damaged("it is cut off")
        } else {
            Self::Io(error)
        }
    }
}

impl From<StoreError> for PackError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

fn damaged(reason: impl Into<String>) -> PackError {
    PackError::Damaged(reason.into())
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    files: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    path: String,
    size: u64,
    packed: u64,
    sha256: String,
}

/// The files of a pack, checked and unpacked in memory.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pack {
    files: BTreeMap<String, Vec<u8>>,
}

impl Pack {
    /// Takes files by path. Paths that are not safe on every system, or that
    /// differ only in upper and lower case, are refused.
    pub fn new(files: BTreeMap<String, Vec<u8>>) -> Result<Self, PackError> {
        let sizes = files
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.len() as u64));
        check_files(sizes)?;
        Ok(Self { files })
    }

    /// The project in a folder with everything in its `assets`.
    pub fn from_folder(folder: &Path) -> Result<Self, PackError> {
        let project = store::load(folder)?;
        let mut files = store::to_files(&project)?;
        for asset in store::list_assets(folder)? {
            let bytes = store::read_asset(folder, &asset)?;
            files.insert(asset, bytes);
        }
        Self::new(files)
    }

    /// The same without the example rows, which only the canvas shows. They can
    /// be real records, and a finished application can be taken apart.
    pub fn without_examples(mut self) -> Result<Self, PackError> {
        let mut project = self.project()?;
        for source in &mut project.sources {
            source.sample_rows.clear();
        }
        self.files.extend(store::to_files(&project)?);
        Ok(self)
    }

    pub fn files(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.files
    }

    /// One file, for example a picture by its asset path.
    pub fn file(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    pub fn project(&self) -> Result<Project, StoreError> {
        store::from_files(&self.files)
    }

    /// Writes all files into a folder. It should be new or empty: files with
    /// the same names are replaced.
    pub fn unpack(&self, folder: &Path) -> Result<(), PackError> {
        for (path, bytes) in &self.files {
            // Checked when the pack was made or read; a plain join is safe.
            let target = folder.join(path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            store::write_atomic(&target, bytes)?;
        }
        Ok(())
    }

    /// The bytes of the pack. The same files always give the same bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, PackError> {
        let mut entries = Vec::new();
        let mut body = Vec::new();
        for (path, bytes) in &self.files {
            let packed = miniz_oxide::deflate::compress_to_vec(bytes, 6);
            entries.push(Entry {
                path: path.clone(),
                size: bytes.len() as u64,
                packed: packed.len() as u64,
                sha256: hex(&Sha256::digest(bytes)),
            });
            body.extend_from_slice(&packed);
        }
        let manifest = serde_json::to_vec(&Manifest { files: entries })
            .map_err(|error| damaged(error.to_string()))?;
        if manifest.len() as u64 > MAX_MANIFEST {
            return Err(PackError::TooLarge("the list of files is too long".into()));
        }
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
        out.extend_from_slice(&Sha256::digest(&manifest));
        out.extend_from_slice(&manifest);
        out.extend_from_slice(&body);
        Ok(out)
    }

    /// Reads a pack that is exactly these bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PackError> {
        Self::read(&mut io::Cursor::new(bytes), bytes.len() as u64)
    }

    /// Opens a `.pack` file, or an executable with a pack at its end. In a
    /// Windows program a signature may follow the pack.
    pub fn open(path: &Path) -> Result<Self, PackError> {
        let mut file = io::BufReader::new(fs::File::open(path)?);
        let length = file.seek(SeekFrom::End(0))?;
        let mut ends = vec![length];
        ends.extend(signature_at(&mut file, length)?);
        for end in ends {
            if let Some(start) = appended_at(&mut file, end)? {
                file.seek(SeekFrom::Start(start))?;
                return Self::read(&mut file, end - FOOTER - start);
            }
        }
        file.seek(SeekFrom::Start(0))?;
        Self::read(&mut file, length)
    }

    /// Reads a pack of `length` bytes. Sizes in the pack are only believed as
    /// far as there are bytes: nothing is reserved ahead because of them.
    fn read(from: &mut dyn Read, length: u64) -> Result<Self, PackError> {
        let mut magic = [0; 8];
        if length < 8 {
            return Err(PackError::NotAPack);
        }
        from.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(PackError::NotAPack);
        }
        let mut left = length
            .checked_sub(HEAD)
            .ok_or_else(|| damaged("it is cut off"))?;
        let mut size = [0; 4];
        from.read_exact(&mut size)?;
        let mut hash = [0; 32];
        from.read_exact(&mut hash)?;
        let size = u64::from(u32::from_le_bytes(size));
        if size > MAX_MANIFEST {
            return Err(damaged("its list of files is too long"));
        }
        let manifest = take(from, size, &mut left)?;
        if Sha256::digest(&manifest).as_slice() != hash {
            return Err(damaged("its list of files was changed"));
        }
        let manifest: Manifest = serde_json::from_slice(&manifest)
            .map_err(|_| damaged("its list of files cannot be read"))?;
        check_files(
            manifest
                .files
                .iter()
                .map(|entry| (entry.path.as_str(), entry.size)),
        )?;

        let mut files = BTreeMap::new();
        for entry in manifest.files {
            let packed = take(from, entry.packed, &mut left)?;
            // The limit is the size that `check_files` has allowed, so a small
            // file cannot blow up into a huge one.
            let bytes =
                miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, entry.size as usize)
                    .map_err(|_| damaged(format!("“{}” cannot be unpacked", entry.path)))?;
            if bytes.len() as u64 != entry.size || hex(&Sha256::digest(&bytes)) != entry.sha256 {
                return Err(damaged(format!("“{}” was changed", entry.path)));
            }
            files.insert(entry.path, bytes);
        }
        if left != 0 {
            return Err(damaged("there is something after its end"));
        }
        Ok(Self { files })
    }
}

/// Reads exactly `size` bytes out of the `left` ones.
fn take(from: &mut dyn Read, size: u64, left: &mut u64) -> Result<Vec<u8>, PackError> {
    *left = left
        .checked_sub(size)
        .ok_or_else(|| damaged("it is cut off"))?;
    let mut bytes = Vec::new();
    from.take(size).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(damaged("it is cut off"));
    }
    Ok(bytes)
}

fn check_files<'a>(files: impl Iterator<Item = (&'a str, u64)>) -> Result<(), PackError> {
    let mut seen = HashSet::new();
    let mut folders = HashSet::new();
    let mut total = 0_u64;
    for (path, size) in files {
        if let Some(reason) = path_defect(path) {
            return Err(damaged(format!("“{path}” is not a safe path: {reason}")));
        }
        // macOS and Windows would write both into the same file.
        let lower = path.to_lowercase();
        for (at, _) in lower.match_indices('/') {
            folders.insert(lower[..at].to_string());
        }
        if !seen.insert(lower) {
            return Err(damaged(format!("“{path}” is in it twice")));
        }
        if seen.len() > MAX_FILES {
            return Err(PackError::TooLarge(format!(
                "it has more than {MAX_FILES} files"
            )));
        }
        if size > MAX_FILE {
            return Err(PackError::TooLarge(format!(
                "“{path}” is larger than {} MB",
                MAX_FILE >> 20
            )));
        }
        total += size;
        if total > MAX_TOTAL {
            return Err(PackError::TooLarge(format!(
                "together the files are larger than {} MB",
                MAX_TOTAL >> 20
            )));
        }
    }
    if let Some(both) = seen.intersection(&folders).next() {
        return Err(damaged(format!("“{both}” is a file and a folder")));
    }
    Ok(())
}

/// What to put after the bytes of an executable so [`Pack::open`] finds the
/// pack in it.
pub fn appendix(pack: &[u8]) -> Vec<u8> {
    let mut out = pack.to_vec();
    out.extend_from_slice(&(pack.len() as u64).to_le_bytes());
    out.extend_from_slice(MAGIC);
    out
}

/// Where the signature of a Windows program starts. It is behind everything
/// else in the file, so the pack ends right there. `None` for every other file
/// and for a program without a signature.
fn signature_at(file: &mut (impl Read + Seek), length: u64) -> io::Result<Option<u64>> {
    let mut bytes = |at: u64, count: usize| -> io::Result<Option<Vec<u8>>> {
        if at.checked_add(count as u64).is_none_or(|end| end > length) {
            return Ok(None);
        }
        let mut bytes = vec![0; count];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut bytes)?;
        Ok(Some(bytes))
    };
    let number = |bytes: &[u8]| {
        bytes
            .iter()
            .rev()
            .fold(0_u64, |all, byte| all << 8 | u64::from(*byte))
    };
    let Some(start) = bytes(0, 64)?.filter(|head| head.starts_with(b"MZ")) else {
        return Ok(None);
    };
    let start = number(&start[0x3C..0x40]);
    // The mark, 20 bytes about the file, and then what is of interest here.
    let optional = start + 24;
    let Some(head) = bytes(start, 26)?.filter(|head| head.starts_with(b"PE\0\0")) else {
        return Ok(None);
    };
    let directories = match number(&head[24..26]) {
        0x010B => optional + 96,
        0x020B => optional + 112,
        _ => return Ok(None),
    };
    const SIGNATURE: u64 = 4;
    let Some(entry) = bytes(directories - 4, 4)?
        .filter(|count| number(count) > SIGNATURE)
        .and(bytes(directories + 8 * SIGNATURE, 8)?)
    else {
        return Ok(None);
    };
    let (at, size) = (number(&entry[..4]), number(&entry[4..]));
    Ok((size != 0 && at <= length).then_some(at))
}

/// Where a pack that ends at `length` starts, if there is one.
fn appended_at(file: &mut (impl Read + Seek), length: u64) -> Result<Option<u64>, PackError> {
    if length < FOOTER {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(length - FOOTER))?;
    let mut size = [0; 8];
    file.read_exact(&mut size)?;
    let mut magic = [0; 8];
    file.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Ok(None);
    }
    (length - FOOTER)
        .checked_sub(u64::from_le_bytes(size))
        .map(Some)
        .ok_or_else(|| damaged("it is cut off"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Dice, TempFolder};

    fn files(list: &[(&str, &[u8])]) -> BTreeMap<String, Vec<u8>> {
        list.iter()
            .map(|(path, bytes)| (path.to_string(), bytes.to_vec()))
            .collect()
    }

    fn sample() -> Pack {
        Pack::new(files(&[
            ("project.json", b"{}"),
            ("assets/a.png", &[7; 5000]),
            ("assets/empty", b""),
        ]))
        .unwrap()
    }

    /// A pack with any manifest, with a correct hash over it.
    fn forged(entries: &str, body: &[u8]) -> Vec<u8> {
        let manifest = format!(r#"{{"files":[{entries}]}}"#);
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
        out.extend_from_slice(&Sha256::digest(manifest.as_bytes()));
        out.extend_from_slice(manifest.as_bytes());
        out.extend_from_slice(body);
        out
    }

    fn entry(path: &str, size: u64, packed: usize, content: &[u8]) -> String {
        serde_json::to_string(&Entry {
            path: path.into(),
            size,
            packed: packed as u64,
            sha256: hex(&Sha256::digest(content)),
        })
        .unwrap()
    }

    #[test]
    fn round_trip_is_exact_and_repeatable() {
        let pack = sample();
        let bytes = pack.to_bytes().unwrap();
        assert_eq!(bytes, pack.to_bytes().unwrap());
        assert_eq!(Pack::from_bytes(&bytes).unwrap(), pack);
        assert!(bytes.len() < 1000, "it is compressed");
        let none = Pack::default();
        assert_eq!(Pack::from_bytes(&none.to_bytes().unwrap()).unwrap(), none);
    }

    #[test]
    fn found_alone_and_at_the_end_of_an_executable() {
        let folder = TempFolder::new("pack");
        let pack = sample();
        let bytes = pack.to_bytes().unwrap();
        let alone = folder.path().join("project.pack");
        fs::write(&alone, &bytes).unwrap();
        assert_eq!(Pack::open(&alone).unwrap(), pack);

        let mut program = vec![0x4D; 10_000];
        let plain = folder.path().join("plain.exe");
        fs::write(&plain, &program).unwrap();
        assert!(matches!(Pack::open(&plain), Err(PackError::NotAPack)));
        program.extend(appendix(&bytes));
        let joined = folder.path().join("app.exe");
        fs::write(&joined, &program).unwrap();
        assert_eq!(Pack::open(&joined).unwrap(), pack);

        // A length that points before the start of the file.
        let at = program.len() - FOOTER as usize;
        program[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        fs::write(&joined, &program).unwrap();
        assert!(matches!(Pack::open(&joined), Err(PackError::Damaged(_))));
        assert!(matches!(
            Pack::open(&folder.path().join("none")),
            Err(PackError::Io(_))
        ));
        let empty = folder.path().join("empty");
        fs::write(&empty, b"").unwrap();
        assert!(matches!(Pack::open(&empty), Err(PackError::NotAPack)));
    }

    #[test]
    fn every_cut_is_found() {
        let bytes = sample().to_bytes().unwrap();
        for length in 0..bytes.len() {
            assert!(
                Pack::from_bytes(&bytes[..length]).is_err(),
                "cut at {length}"
            );
        }
        let mut longer = bytes;
        longer.push(0);
        assert!(Pack::from_bytes(&longer).is_err());
    }

    #[test]
    fn every_changed_byte_is_found() {
        let pack = sample();
        let bytes = pack.to_bytes().unwrap();
        let mut dice = Dice(11);
        for at in 0..bytes.len() {
            let mut changed = bytes.clone();
            changed[at] ^= 1 << dice.roll(8);
            // Deflate may have more than one way to write the same content;
            // what counts is that no wrong content comes out.
            if let Ok(read) = Pack::from_bytes(&changed) {
                assert_eq!(read, pack, "byte {at}");
            }
        }
    }

    #[test]
    fn paths_that_escape_are_refused() {
        let packed = miniz_oxide::deflate::compress_to_vec(b"x", 6);
        for path in [
            "../x",
            "/x",
            "a/../../x",
            "a\\..\\x",
            "C:/x",
            "nul",
            "",
            "a//b",
        ] {
            let bytes = forged(&entry(path, 1, packed.len(), b"x"), &packed);
            assert!(
                matches!(Pack::from_bytes(&bytes), Err(PackError::Damaged(_))),
                "{path}"
            );
            assert!(Pack::new(files(&[(path, b"x")])).is_err(), "{path}");
        }
        // The same file twice, also when only the case differs, and a file
        // that another one needs as a folder.
        for (a, b) in [("a", "a"), ("a/B", "A/b"), ("a", "a/b"), ("A/b", "a")] {
            let two = [packed.clone(), packed.clone()].concat();
            let entries = [a, b].map(|path| entry(path, 1, packed.len(), b"x"));
            assert!(Pack::from_bytes(&forged(&entries.join(","), &two)).is_err());
        }
        let good = forged(&entry("a/x", 1, packed.len(), b"x"), &packed);
        assert!(Pack::from_bytes(&good).is_ok(), "the forgery itself works");
    }

    #[test]
    fn bombs_are_refused() {
        let zeros = vec![0; 50 << 20];
        let packed = miniz_oxide::deflate::compress_to_vec(&zeros, 6);
        assert!(packed.len() < 100_000);
        // Claims to be small but unpacks to 50 MB.
        let bytes = forged(&entry("a", 10, packed.len(), &zeros), &packed);
        assert!(matches!(
            Pack::from_bytes(&bytes),
            Err(PackError::Damaged(_))
        ));
        for size in [MAX_FILE + 1, u64::MAX] {
            let bytes = forged(&entry("a", size, packed.len(), &zeros), &packed);
            assert!(matches!(
                Pack::from_bytes(&bytes),
                Err(PackError::TooLarge(_))
            ));
        }
        let many: Vec<String> = (0..5)
            .map(|n| entry(&format!("f{n}"), MAX_FILE, 0, b""))
            .collect();
        assert!(matches!(
            Pack::from_bytes(&forged(&many.join(","), b"")),
            Err(PackError::TooLarge(_))
        ));
        let many: Vec<String> = (0..=MAX_FILES)
            .map(|n| entry(&format!("f{n}"), 0, 0, b""))
            .collect();
        assert!(matches!(
            Pack::from_bytes(&forged(&many.join(","), b"")),
            Err(PackError::TooLarge(_))
        ));
        // Claims more packed bytes than there are.
        let bytes = forged(&entry("a", 1, usize::MAX, b"x"), b"x");
        assert!(matches!(
            Pack::from_bytes(&bytes),
            Err(PackError::Damaged(_))
        ));
        // Claims a manifest of 4 GB.
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&[0xFF; 60]);
        assert!(Pack::from_bytes(&bytes).is_err());
    }

    #[test]
    fn a_project_folder_survives_the_trip() {
        let folder = TempFolder::new("trip");
        let source = folder.path().join("source");
        let project = crate::templates::admin("Admin");
        store::save(&project, &source).unwrap();
        fs::create_dir_all(source.join("assets")).unwrap();
        fs::write(source.join("assets/icon.png"), [1, 2, 3]).unwrap();
        fs::write(source.join("notes.txt"), "private").unwrap();

        let pack = Pack::from_folder(&source).unwrap();
        let pack = Pack::from_bytes(&pack.to_bytes().unwrap()).unwrap();
        assert_eq!(pack.project().unwrap(), project);
        assert_eq!(pack.file("assets/icon.png"), Some(&[1, 2, 3][..]));
        assert_eq!(pack.file("notes.txt"), None, "only the project is packed");

        let target = folder.path().join("target");
        pack.unpack(&target).unwrap();
        assert_eq!(store::load(&target).unwrap(), project);
        assert_eq!(
            store::read_asset(&target, "assets/icon.png").unwrap(),
            [1, 2, 3]
        );
    }
}
