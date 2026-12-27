//! The texts of a page for records, in the language of the application.

use serde_json::{Map, Value as Json};

macro_rules! words {
    ($($key:ident: $english:literal, $indonesian:literal;)*) => {
        /// `{}` stands for the word for one record, or for many of them.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub(crate) struct Words {
            $(pub $key: String,)*
        }

        impl Default for Words {
            fn default() -> Self {
                Self { $($key: $english.into(),)* }
            }
        }

        impl Words {
            fn indonesian() -> Self {
                Self { $($key: $indonesian.into(),)* }
            }

            /// Takes the texts a model translated itself.
            pub fn take(&mut self, texts: &Map<String, Json>) {
                $(if let Some(text) = texts.get(stringify!($key)).and_then(Json::as_str) {
                    // Without its place the word would be lost.
                    if $english.contains("{}") == text.contains("{}") && !text.is_empty() {
                        self.$key = text.into();
                    }
                })*
            }

            /// Every key with its English text, to be translated.
            pub const KEYS: &'static [(&'static str, &'static str)] =
                &[$((stringify!($key), $english),)*];
        }
    };
}

words! {
    new: "New {}", "Tambah {}";
    edit: "Edit {}", "Ubah {}";
    change: "Edit", "Ubah";
    find: "Search", "Cari";
    search: "Search {}", "Cari {}";
    none: "No {} found", "Tidak ada {}";
    ask: "Delete {}?", "Hapus {}?";
    ask_this: "Delete this {}?", "Hapus {} ini?";
    forever: "This cannot be undone.", "Data yang dihapus tidak dapat dikembalikan.";
    delete: "Delete", "Hapus";
    keep: "Keep", "Jangan";
    cancel: "Cancel", "Batal";
    save: "Save", "Simpan";
    was_saved: "The {} was saved.", "Data {} telah disimpan.";
    was_deleted: "The {} was deleted.", "Data {} telah dihapus.";
    again: "Load again", "Muat ulang";
    all: "All", "Semua";
    yes: "Yes", "Ya";
    no: "No", "Tidak";
}

impl Words {
    /// Known languages by their code or name; others are translated by the
    /// model.
    pub fn of(language: &str) -> Option<Self> {
        let language = language.trim().to_lowercase();
        match language.split(['-', '_']).next().unwrap_or_default() {
            "en" | "english" => Some(Self::default()),
            "id" | "in" | "indonesian" | "indonesia" | "bahasa" => Some(Self::indonesian()),
            _ => None,
        }
    }

    pub fn is_english(&self) -> bool {
        self.save == "Save"
    }

    pub fn saved(&self, one: &str) -> String {
        self.was_saved.replace("{}", one)
    }
}
