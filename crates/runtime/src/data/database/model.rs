//! What this folder needs from the project. An exported application has a file
//! of its own in this place, and a copy of all the others.

use std::path::Path;

use studio_model::store::read_asset;
use studio_model::{DatabaseSource, DatabaseUser, Encryption};

pub use studio_model::formula::{is_date, truthy};
pub use studio_model::sql::{
    changes_data, is_private_ip, sql_parts, ColumnInfo, ColumnRef, DatabaseEngine, SqlPart,
    TableInfo,
};
pub use studio_model::{Record, Value, VariableKind};

/// A value the way it is shown.
pub fn text_of(value: &Value) -> String {
    value.to_text()
}

impl super::Access {
    /// Reads the settings of a source. `folder` is that of the project, for the
    /// certificate. `user` is used when each person has their own.
    pub fn of(
        source: &DatabaseSource,
        folder: &Path,
        user: &str,
        password: &str,
    ) -> Result<Self, super::Problem> {
        let user = match &source.user {
            DatabaseUser::Fixed(user) => user,
            DatabaseUser::AskEachPerson => user,
        };
        let trust = match &source.encryption {
            Encryption::Verified => super::Trust::System,
            Encryption::Off => super::Trust::Unprotected,
            Encryption::ServerCertificate(file) => {
                let bytes = read_asset(folder, file).map_err(|_| {
                    super::Problem::new(
                        super::ProblemKind::Settings,
                        "The certificate file is not in the project. Choose it again.",
                    )
                })?;
                super::Trust::Certificate(bytes)
            }
        };
        let host = source.host.trim().trim_start_matches('[');
        let access = Self {
            engine: source.engine,
            host: host.trim_end_matches(']').to_string(),
            port: source.port_or_usual(),
            database: source.database.trim().to_string(),
            user: user.trim().to_string(),
            password: password.to_string(),
            trust,
        };
        access.check()?;
        Ok(access)
    }
}
