//! A database server: how to reach it, its tables, and queries with a name.

use std::collections::BTreeMap;
use std::path::Path;

use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::menu::item;
use silka::widgets::ToastTone;
use studio_model::document::{Project, Record, Value};
use studio_model::formula::parse;
use studio_model::store::import_asset;
use studio_model::{
    changes_data, import, is_private_host, sql_parts, ColumnInfo, DataSource, DatabaseEngine,
    DatabaseQuery, DatabaseSource, DatabaseUser, Edit, Encryption, QueryParameter, SourceKind,
    SqlPart, TableInfo,
};
use studio_runtime::database::{Access, Problem, ProblemKind, Stopped};

use super::editor::{choose_file, kept, part};
use super::grid::table_of;
use super::secrets::{secret_fields, Wanted, USER};
use super::server::Server;
use super::sheet::fields_of;
use super::Tab;
use crate::area::area;
use crate::files::Pick;
use crate::kit::*;
use crate::studio::Studio;

/// Rows of a table that are looked at before it is chosen.
const LOOK: usize = 20;

/// What the server said, for the dialog that is open.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Found {
    /// What is being asked now.
    pub busy: Option<&'static str>,
    /// How the last question ended.
    pub said: Option<Result<String, Trouble>>,
    pub databases: Vec<String>,
    pub schemas: Vec<String>,
    /// The one whose tables are shown.
    pub schema: String,
    pub tables: Option<Vec<TableInfo>>,
    pub search: String,
    pub open: Option<OpenTable>,
    pub answer: Option<Answer>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Trouble {
    pub message: String,
    /// The words of the server.
    pub details: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpenTable {
    pub table: TableInfo,
    pub columns: Vec<ColumnInfo>,
    pub rows: Vec<Record>,
}

/// The rows of a query.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Answer {
    pub query: String,
    pub rows: Vec<Record>,
}

fn records(rows: Vec<Value>) -> Vec<Record> {
    rows.into_iter()
        .filter_map(|row| match row {
            Value::Record(record) => Some(record),
            _ => None,
        })
        .collect()
}

fn wanted(base: &DatabaseSource) -> Vec<Wanted> {
    let address = base.address();
    let mut all = vec![Wanted::secret(&address, &base.password)];
    if base.user == DatabaseUser::AskEachPerson {
        all.insert(0, Wanted::user(&address));
    }
    all
}

/// What can be wrong before anything is sent.
fn trouble(message: String) -> Trouble {
    Trouble {
        message,
        details: String::new(),
    }
}

impl From<Problem> for Trouble {
    fn from(problem: Problem) -> Self {
        let mut message = problem.message;
        if problem.kind == ProblemKind::NoEncryption {
            message.push_str(
                " For a server in your own network you can choose “Off” under Encryption.",
            );
        }
        Self {
            message,
            details: problem.details,
        }
    }
}

/// What a new database is called until it has a table.
pub(crate) const NEW: &str = "database";

impl Studio {
    /// Asks the server something. Only called when a button is pressed.
    fn ask_server<T: Send + 'static>(
        &self,
        base: &DatabaseSource,
        words: &'static str,
        ask: impl FnOnce(&dyn Server, Stopped) -> Result<T, Problem> + Send + 'static,
        done: impl FnOnce(&mut Found, T) + 'static,
    ) {
        self.finish_typing();
        let state = self.data.found;
        state.update(|found| {
            found.busy = Some(words);
            found.said = None;
        });
        let (purse, wanted, base) = (self.purse(), wanted(base), base.clone());
        let folder = self.folder.peek().unwrap_or_default();
        let connect = self.data.connect.borrow().clone();
        self.away(
            move |stopped| -> Result<T, Trouble> {
                let secrets = purse.read(&wanted).map_err(trouble)?;
                let of = |one: Option<&Wanted>| {
                    one.and_then(|one| secrets.get(&one.key))
                        .cloned()
                        .unwrap_or_default()
                };
                let password = of(wanted.last());
                let user = of(wanted.iter().find(|one| one.name == USER));
                let access = Access::of(&base, &folder, &user, &password)?;
                let answer = ask(connect(access).as_ref(), stopped)?;
                // It works, so it is worth keeping.
                purse.keep(&wanted).map_err(trouble)?;
                Ok(answer)
            },
            move |_, answer| {
                state.update(|found| {
                    found.busy = None;
                    match answer {
                        Ok(answer) => done(found, answer),
                        Err(why) => found.said = Some(Err(why)),
                    }
                });
            },
        );
    }

    fn change_base(
        &self,
        name: &str,
        field: Option<&str>,
        change: impl FnOnce(&mut DatabaseSource),
    ) -> Result<(), String> {
        self.change_source(name, field, |source| {
            if let SourceKind::Database(base) = &mut source.kind {
                change(base);
            }
        })
    }

    /// The tables of one schema; an empty one is the usual one.
    fn load_tables(&self, base: &DatabaseSource, schema: String) {
        let own = schema.clone();
        self.ask_server(
            base,
            "Looking for tables…",
            move |server, stopped| {
                let schemas = server.schemas(stopped)?;
                Ok((schemas, server.tables(&own, stopped)?))
            },
            move |found, (schemas, tables)| {
                found.open = None;
                // The usual one comes first.
                found.schema = match schemas.first() {
                    Some(first) if schema.is_empty() => first.clone(),
                    _ => schema,
                };
                found.schemas = schemas;
                found.tables = Some(tables);
            },
        );
    }

    fn open_table(&self, base: &DatabaseSource, table: TableInfo) {
        let own = table.clone();
        self.ask_server(
            base,
            "Looking at the table…",
            move |server, stopped| {
                let columns = server.columns(&own.schema, &own.name, stopped)?;
                let rows = server.first_rows(&own.schema, &own.name, LOOK, stopped)?;
                Ok((columns, rows))
            },
            move |found, (columns, rows)| {
                found.open = Some(OpenTable {
                    table,
                    columns,
                    rows: records(rows),
                });
            },
        );
    }

    /// Takes the open table: into this source, or into a new one next to it.
    fn take_table(&self, name: &str, base: &DatabaseSource, open: &OpenTable, is_new: bool) {
        let mut taken = import::from_table(base, &open.table, &open.columns);
        if is_new {
            if let SourceKind::Database(base) = &mut taken.kind {
                // The queries belong to the source they were written for.
                base.queries.clear();
            }
            taken.name = self.free_data_name(&taken.name);
            let words = format!("“{}” is added to the data", taken.name);
            self.add_source(taken);
            self.say(ToastTone::Success, words);
            return;
        }
        let done = self.change_source(name, None, |source| {
            source.kind = taken.kind;
            source.fields = taken.fields;
            source.key_field = taken.key_field;
            source.sample_rows = taken.sample_rows;
        });
        if done.is_ok() {
            // Data that still has the name it began with is called after its
            // table: formulas then say `customers` and not `database`.
            let is_first = base.table.is_empty() && name.starts_with(NEW);
            let to = self.free_data_name(&taken.name);
            if is_first {
                let from = name.to_string();
                let edit = Edit::RenameSource {
                    from,
                    to: to.clone(),
                };
                if self.edit(edit).is_some() {
                    self.data.editing.set(Some(to));
                }
            }
            self.data.tab.set(Tab::Fields);
            self.say(
                ToastTone::Success,
                format!("“{}” is chosen", open.table.name),
            );
        }
        self.tell(done);
    }
}

/// What the server said last.
fn said(found: &Found) -> Option<View> {
    if let Some(busy) = found.busy {
        return Some(small(busy).into());
    }
    Some(match found.said.as_ref()? {
        Ok(good) => small(good).text_color(ColorToken::Success).into(),
        Err(why) => {
            let mut parts = vec![View::from(problem_text(&why.message))];
            if !why.details.is_empty() {
                parts.push(small(format!("The server says: {}", why.details)).into());
            }
            stretched(parts)
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Safety {
    Trusted,
    Certificate,
    Off,
}

/// How to reach the server.
pub(crate) fn connection(studio: &Studio, source: &DataSource, base: &DatabaseSource) -> View {
    let name = source.name.clone();
    let found = studio.data.found.get();
    let text = |what: &'static str,
                label: &str,
                saved: String,
                hint: &str,
                set: fn(&mut DatabaseSource, &str) -> Result<(), String>| {
        let (s, own) = (studio.clone(), name.clone());
        let field = format!("database {what}");
        bound_input(studio, &field.clone(), label, saved, hint, move |text| {
            let mut result = Ok(());
            s.change_base(&own, Some(&field), |base| result = set(base, text.trim()))?;
            result
        })
    };
    let engine = {
        let (s, own) = (studio.clone(), name.clone());
        let kinds: Vec<(DatabaseEngine, &str)> = DatabaseEngine::ALL
            .into_iter()
            .map(|e| (e, e.title()))
            .collect();
        choices("Kind of database", &kinds, base.engine, move |engine| {
            let done = s.change_base(&own, None, |base| base.engine = engine);
            s.tell(done);
        })
    };
    let database = {
        let field = text(
            "name",
            "Name of the database",
            base.database.clone(),
            "shop",
            |base, text| {
                base.database = text.into();
                Ok(())
            },
        );
        let (s, own, list) = (studio.clone(), name.clone(), found.databases.clone());
        let (ask, to) = (studio.clone(), base.clone());
        let browse: View = if list.is_empty() {
            push("Show the databases", found.busy.is_none())
                .on_press(move |_| {
                    let mut to = to.clone();
                    // To look around, no database is needed yet.
                    to.database.clear();
                    let own = to.clone();
                    ask.ask_server(
                        &own,
                        "Looking for databases…",
                        |server, stopped| server.databases(stopped),
                        |found, databases| {
                            if databases.is_empty() {
                                found.said = Some(Err(trouble(
                                    "This user does not see any database.".into(),
                                )));
                            }
                            found.databases = databases;
                        },
                    );
                })
                .into()
        } else {
            kept(
                160.0,
                popup_button(
                    studio,
                    "Databases of the server",
                    body("Choose one"),
                    "",
                    move || list.iter().map(|d| item(d, d).into()).collect(),
                    move |database: &str| {
                        let done = s.change_base(&own, None, |base| {
                            base.database = database.into();
                        });
                        s.tell(done);
                    },
                ),
            )
        };
        row([kept(260.0, field), browse])
            .spacing(6.0)
            .cross(CrossAlign::Start)
    };
    let server = vec![
        named("Kind", kept(400.0, engine)),
        named(
            "Server",
            kept(
                320.0,
                text(
                    "host",
                    "Server",
                    base.host.clone(),
                    "db.example.com",
                    |base, text| {
                        base.host = text.into();
                        if text.contains("://") || text.contains('/') {
                            return Err(
                                "Only the name of the computer, without anything before or after \
                                 it."
                                .into(),
                            );
                        }
                        Ok(())
                    },
                ),
            ),
        ),
        named(
            "Port",
            kept(
                100.0,
                text(
                    "port",
                    "Port",
                    base.port.map(|p| p.to_string()).unwrap_or_default(),
                    &base.engine.usual_port().to_string(),
                    |base, text| {
                        if text.is_empty() {
                            base.port = None;
                            return Ok(());
                        }
                        let port = text.parse::<u16>().ok().filter(|p| *p > 0);
                        base.port = Some(port.ok_or("A port is a number up to 65535.")?);
                        Ok(())
                    },
                ),
            ),
        ),
        named("Database", database),
    ];

    let each = base.user == DatabaseUser::AskEachPerson;
    let mut user = {
        let (s, own) = (studio.clone(), name.clone());
        vec![named(
            "Who signs in",
            kept(
                400.0,
                choices(
                    "Who signs in",
                    &[
                        (false, "One user for everybody"),
                        (true, "Each person their own"),
                    ],
                    each,
                    move |each| {
                        let done = s.change_base(&own, None, |base| {
                            base.user = if each {
                                DatabaseUser::AskEachPerson
                            } else {
                                DatabaseUser::Fixed(String::new())
                            };
                        });
                        s.tell(done);
                    },
                ),
            ),
        )]
    };
    if let DatabaseUser::Fixed(fixed) = &base.user {
        user.push(named(
            "User name",
            kept(
                320.0,
                text(
                    "user",
                    "User of the database",
                    fixed.clone(),
                    "shop_app",
                    |base, text| {
                        base.user = DatabaseUser::Fixed(text.into());
                        Ok(())
                    },
                ),
            ),
        ));
    }
    user.push(named(
        "Password name",
        kept(
            320.0,
            text(
                "password",
                "What the password is called",
                base.password.clone(),
                "shop password",
                |base, text| {
                    if text.is_empty() {
                        return Err("It needs a name to be asked for.".into());
                    }
                    base.password = text.into();
                    Ok(())
                },
            ),
        ),
    ));
    user.extend(secret_fields(studio, wanted(base)));

    let mut safety = vec![named("Encryption", encryption(studio, &name, base))];
    if let Encryption::ServerCertificate(file) = &base.encryption {
        safety.push(named("Certificate", certificate(studio, &name, file)));
    }
    if base.encryption == Encryption::Off && !is_private_host(&base.host) {
        safety.push(
            problem_text(
                "This server is not in your own network. Without encryption everybody on the way \
                 can read the password and the data, so the application will not connect.",
            )
            .into(),
        );
    }
    {
        let (s, own) = (studio.clone(), name.clone());
        safety.push(named(
            "Only read",
            row([
                small_switch("Only read", base.read_only, move |on| {
                    let done = s.change_base(&own, None, |base| base.read_only = on);
                    s.tell(done);
                }),
                pad(
                    edges(4.0, 0.0, 0.0, 0.0),
                    small("The application never changes anything in this database."),
                )
                .into(),
            ])
            .spacing(8.0),
        ));
    }

    stretched([
        part("Server", "", server),
        part(
            "User",
            "The password is never in the project. For trying it is kept in the keychain of this \
             computer; people who use the application are asked for it.",
            user,
        ),
        part("Protection", "", safety),
    ])
}

/// Tries the connection and says what came of it.
pub(crate) fn trial(studio: &Studio, base: &DatabaseSource) -> View {
    let found = studio.data.found.get();
    let test = {
        let (s, to) = (studio.clone(), base.clone());
        push("Test connection", found.busy.is_none()).on_press(move |_| {
            s.ask_server(
                &to,
                "Connecting…",
                |server, stopped| server.test(stopped),
                |found, version| found.said = Some(Ok(format!("It works: {version}"))),
            );
        })
    };
    let next = studio.data.tab;
    let mut tested = vec![row([
        View::from(test),
        push("Choose a table", true)
            .on_press(move |_| next.set(Tab::Tables))
            .into(),
    ])
    .spacing(6.0)
    .into()];
    tested.extend(said(&found));
    stretched(tested)
}

fn encryption(studio: &Studio, name: &str, base: &DatabaseSource) -> View {
    let now = match base.encryption {
        Encryption::Verified => Safety::Trusted,
        Encryption::ServerCertificate(_) => Safety::Certificate,
        Encryption::Off => Safety::Off,
    };
    let (s, own) = (studio.clone(), name.to_string());
    kept(
        400.0,
        choices(
            "Encryption",
            &[
                (Safety::Trusted, "On"),
                (Safety::Certificate, "On, own certificate"),
                (Safety::Off, "Off"),
            ],
            now,
            move |to| {
                if to == now {
                    return;
                }
                let done = s.change_base(&own, None, |base| {
                    base.encryption = match to {
                        Safety::Trusted => Encryption::Verified,
                        Safety::Certificate => Encryption::ServerCertificate(String::new()),
                        Safety::Off => Encryption::Off,
                    };
                });
                s.tell(done);
            },
        ),
    )
}

/// The certificate is copied into the project, from where it was typed.
fn certificate(studio: &Studio, name: &str, file: &str) -> View {
    let state = studio.data.place;
    let place = state.get();
    let (s, own) = (studio.clone(), name.to_string());
    let has_place = !place.trim().is_empty();
    let take = push("Take it into the project", has_place).on_press(move |_| {
        let Some(folder) = s.folder.peek() else {
            return;
        };
        let place = state.peek();
        let place = place.trim().trim_matches(['"', '\'']);
        match import_asset(&folder, Path::new(place)) {
            Ok(asset) => {
                let done = s.change_base(&own, None, |base| {
                    base.encryption = Encryption::ServerCertificate(asset);
                });
                state.set(String::new());
                s.tell(done);
            }
            Err(why) => s.tell(Err(why.to_string())),
        }
    });
    let known = if file.is_empty() {
        "None yet. Ask the administrator for the certificate of the authority, a PEM file."
    } else {
        file
    };
    column([
        View::from(pad(edges(4.0, 0.0, 0.0, 0.0), small(known))),
        row([
            kept(
                320.0,
                input(place, "Where the certificate file is")
                    .key("certificate")
                    .placeholder("/Users/ana/server-ca.pem")
                    .on_change(move |text| state.set(text.to_string())),
            ),
            choose_file(
                studio,
                Pick::File("Certificates", &["pem", "crt", "cer"]),
                move |file| state.set(file.into()),
            ),
            take.into(),
        ])
        .spacing(6.0)
        .into(),
    ])
    .spacing(4.0)
    .into()
}

/// The tables of the server, to look into and to choose.
pub(crate) fn tables(studio: &Studio, source: &DataSource, base: &DatabaseSource) -> View {
    let state = studio.data.found;
    let found = state.get();
    let now = if base.table.is_empty() {
        "No table is chosen yet.".to_string()
    } else {
        format!("Now it shows the table “{}”.", base.table)
    };
    let look = {
        let (s, to) = (studio.clone(), base.clone());
        let words = if found.tables.is_some() {
            "Look again"
        } else {
            "Show the tables"
        };
        let schema = if found.tables.is_some() {
            found.schema.clone()
        } else {
            base.schema.clone()
        };
        push(words, found.busy.is_none()).on_press(move |_| s.load_tables(&to, schema.clone()))
    };
    let mut tools: Vec<View> = vec![look.into()];
    if found.schemas.len() > 1 {
        let (s, to, all) = (studio.clone(), base.clone(), found.schemas.clone());
        tools.push(kept(
            160.0,
            popup_button(
                studio,
                "Part of the database",
                body(&found.schema),
                &found.schema,
                move || all.iter().map(|one| item(one, one).into()).collect(),
                move |schema: &str| s.load_tables(&to, schema.into()),
            ),
        ));
    }
    tools.push(faint(now).into());
    let mut parts = vec![pad(
        edges(0.0, 0.0, 8.0, 0.0),
        row(tools).spacing(8.0).cross(CrossAlign::Center),
    )
    .into()];
    parts.extend(said(&found));
    let Some(all) = &found.tables else {
        if found.busy.is_none() && found.said.is_none() {
            parts.push(nothing(
                "The tables are not loaded yet",
                "Press “Show the tables”. The Studio connects to the server only then.",
            ));
        }
        return stretched(parts);
    };
    let search = found.search.to_lowercase();
    let fits = |table: &&TableInfo| table.name.to_lowercase().contains(&search);
    let shown: Vec<&TableInfo> = all.iter().filter(fits).take(300).collect();
    let mut list: Vec<View> = vec![pad(
        edges(0.0, 0.0, 6.0, 0.0),
        input(found.search.clone(), "Search the tables")
            .key("tables search")
            .placeholder("Search")
            .on_change(move |text| {
                let text = text.to_string();
                state.update(|found| found.search = text);
            }),
    )
    .into()];
    if shown.is_empty() {
        list.push(small("No table with this name.").into());
    }
    let t = active_theme();
    for table in shown {
        let is_open = found.open.as_ref().is_some_and(|o| o.table == *table);
        let fill = if is_open {
            chosen_color(&t)
        } else {
            invisible()
        };
        let full = if table.schema.is_empty() {
            table.name.clone()
        } else {
            format!("{}.{}", table.schema, table.name)
        };
        let mut words = vec![cut(body(&full).size(12.0))];
        if table.is_view {
            words.push(small("view").into());
        }
        let (s, to, own) = (studio.clone(), base.clone(), table.clone());
        list.push(
            area(
                format!("Table {full}"),
                high(
                    ROW,
                    row(words)
                        .spacing(6.0)
                        .cross(CrossAlign::Center)
                        .padding(edges(0.0, 8.0, 0.0, 8.0)),
                ),
            )
            .selected(is_open)
            .radius(4.0)
            .colors(fill, t.color.surface_hover, t.color.surface_hover)
            .on_press(move |_| s.open_table(&to, own.clone()))
            .into(),
        );
    }
    let detail = match &found.open {
        Some(open) => table_detail(studio, source, base, open),
        None => nothing(
            "Choose a table",
            "Its columns and first rows are shown here before you take it.",
        ),
    };
    parts.push(
        row([kept(240.0, stretched(list)), expanded(detail).into()])
            .spacing(16.0)
            .cross(CrossAlign::Start)
            .into(),
    );
    stretched(parts)
}

fn table_detail(
    studio: &Studio,
    source: &DataSource,
    base: &DatabaseSource,
    open: &OpenTable,
) -> View {
    let taken = import::from_table(base, &open.table, &open.columns);
    let button = |words: &str, is_new: bool| {
        let (s, name, base, open) = (
            studio.clone(),
            source.name.clone(),
            base.clone(),
            open.clone(),
        );
        View::from(push(words, true).on_press(move |_| s.take_table(&name, &base, &open, is_new)))
    };
    let mut parts = vec![
        View::from(strong(&open.table.name)),
        row([
            Some(button("Use this table", false)),
            // Before the first table this would leave data without one behind.
            (!base.table.is_empty()).then(|| button("Add it as more data", true)),
        ]
        .into_iter()
        .flatten())
        .spacing(6.0)
        .into(),
    ];
    if taken.key_field.is_empty() {
        parts.push(
            small("This table has no key, so its rows can be shown and added, not changed.").into(),
        );
    }
    parts.push(strong("Columns").into());
    for column in &open.columns {
        let mut more = vec![column.kind.title().to_string(), column.type_name.clone()];
        if column.is_key {
            more.push("key".into());
        }
        if column.automatic {
            more.push("filled in by the server".into());
        } else if column.required {
            more.push("required".into());
        }
        if let Some(to) = &column.refers_to {
            more.push(format!("points to {}", to.table));
        }
        parts.push(
            row([
                kept(150.0, cut(body(&column.name).size(12.0))),
                expanded(small(more.join(" · "))).into(),
            ])
            .spacing(8.0)
            .into(),
        );
    }
    parts.push(strong("First rows").into());
    if open.rows.is_empty() {
        parts.push(small("The table is empty.").into());
    } else {
        // In the order of the table, not of the alphabet.
        let mut fields = fields_of(&open.rows);
        fields.sort_by_key(|field| open.columns.iter().position(|c| c.name == field.name));
        parts.push(table_of(&open.rows, &fields, "First rows of the table"));
    }
    column(parts).spacing(5.0).cross(CrossAlign::Stretch).into()
}

fn rows_view(rows: &[Record], label: &str) -> View {
    table_of(rows, &fields_of(rows), label)
}

/// The names of the parameters in a query, each once.
fn parameters(engine: DatabaseEngine, sql: &str) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = Vec::new();
    for part in sql_parts(engine, sql)? {
        if let SqlPart::Parameter(name) = part {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    Ok(names)
}

/// Makes the parameters fit the text: new ones take what the action passes in
/// under the same name.
fn fit(query: &mut DatabaseQuery, engine: DatabaseEngine) -> Result<(), String> {
    let names = parameters(engine, &query.sql)?;
    let old = std::mem::take(&mut query.parameters);
    query.parameters = names
        .into_iter()
        .map(|name| {
            let known = old.iter().find(|p| p.name == name).cloned();
            known.unwrap_or_else(|| {
                let path = studio_model::formula::field_path("input", &name);
                QueryParameter::new(&name, Value::formula(path))
            })
        })
        .collect();
    Ok(())
}

pub(crate) fn queries(studio: &Studio, source: &DataSource, base: &DatabaseSource) -> View {
    let name = source.name.clone();
    let count = base.queries.len();
    let index = studio.data.request.get().min(count.saturating_sub(1));
    let found = studio.data.found.get();
    let now = base.queries.get(index);
    let choose = {
        let names: Vec<String> = base.queries.iter().map(|q| q.name.clone()).collect();
        let s = studio.clone();
        popup_button(
            studio,
            "Query",
            now.map_or_else(
                || faint("No query yet").size(13.0),
                |query| body(&query.name),
            ),
            now.map_or("", |query| query.name.as_str()),
            move || {
                let names = names.iter().enumerate();
                names
                    .map(|(i, name)| item(i.to_string(), name).into())
                    .collect()
            },
            move |id: &str| {
                s.finish_typing();
                s.data.request.set(id.parse().unwrap_or_default());
                s.data.inputs.set(BTreeMap::new());
                s.data.found.update(|f| {
                    f.answer = None;
                    f.said = None;
                });
            },
        )
    };
    let add = {
        let (s, own) = (studio.clone(), name.clone());
        push("Add a query", true).on_press(move |_| {
            let mut at = 0;
            let done = s.change_base(&own, None, |base| {
                let name = std::iter::once("Query".to_string())
                    .chain((2..).map(|n| format!("Query {n}")))
                    .find(|name| base.query(name).is_none())
                    .unwrap_or_default();
                base.queries.push(DatabaseQuery::new(name, ""));
                at = base.queries.len() - 1;
            });
            s.tell(done);
            s.data.request.set(at);
        })
    };
    let remove = {
        let (s, own) = (studio.clone(), name.clone());
        push("Remove", count > 0).on_press(move |_| {
            let done = s.change_base(&own, None, |base| {
                base.queries.remove(index);
            });
            s.tell(done);
        })
    };
    let bar = pad(
        edges(0.0, 0.0, 10.0, 0.0),
        row([kept(300.0, choose), add.into(), remove.into()])
            .spacing(6.0)
            .cross(CrossAlign::Center),
    );
    let Some(query) = now else {
        return stretched([
            bar.into(),
            nothing(
                "No query yet",
                "A query asks the database for something a table alone does not have, such as a \
                 total for each month. It is written in SQL.",
            ),
        ]);
    };
    let change = |what: &str| {
        let (s, own) = (studio.clone(), name.clone());
        let field = format!("query:{index}:{what}");
        move |set: &mut dyn FnMut(&mut DatabaseQuery)| {
            s.change_base(&own, Some(&field), |base| set(&mut base.queries[index]))
        }
    };
    let title = {
        let (s, own, apply) = (studio.clone(), name.clone(), change("name"));
        bound_input(
            studio,
            &format!("query:{index}:name"),
            "Name of the query",
            query.name.clone(),
            "",
            move |text| {
                let text = text.trim();
                if text.is_empty() {
                    return Err("The query needs a name.".into());
                }
                let taken = s.peek(|p: &Project| {
                    let SourceKind::Database(base) = &p.source(&own)?.kind else {
                        return None;
                    };
                    let mut others = base.queries.iter().enumerate();
                    Some(others.any(|(i, q)| i != index && q.name == text))
                });
                if taken.flatten() == Some(true) {
                    return Err("Another query has this name.".into());
                }
                apply(&mut |query| query.name = text.into())
            },
        )
    };
    let sql_field = format!("query:{index}:sql");
    let (shown, error) = studio.draft_of(&sql_field, query.sql.clone());
    let sql = {
        let (s, apply, engine) = (studio.clone(), change("sql"), base.engine);
        let field = sql_field.clone();
        text_area(shown)
            .key(sql_field)
            .label("SQL")
            .placeholder("SELECT city, count(*) AS total FROM customers WHERE city = :city")
            .rows(5)
            .on_change(move |text| {
                s.typed(&field, text, || {
                    let mut result = Ok(());
                    apply(&mut |query| {
                        query.sql = text.into();
                        result = fit(query, engine);
                    })?;
                    result
                });
            })
    };
    let changes = {
        let (s, own) = (studio.clone(), name.clone());
        small_switch("Changes data", query.changes_data, move |on| {
            let done = s.change_base(&own, None, |base| base.queries[index].changes_data = on);
            s.tell(done);
        })
    };
    let mut rows = vec![
        named("Name", kept(320.0, title)),
        with_error(sql.into(), error),
        named("Changes data", changes),
    ];
    let writes = changes_data(base.engine, &query.sql);
    if writes && !query.changes_data {
        rows.push(
            problem_text(
                "This query changes data. Turn on “Changes data”, or write one that only reads.",
            )
            .into(),
        );
    } else if query.changes_data && base.read_only {
        rows.push(problem_text("This data is set to only read, so the query is refused.").into());
    }
    let mut parts = vec![part(
        "Query",
        "One question in SQL. Write :name for a value that is filled in later.",
        rows,
    )];
    if !query.parameters.is_empty() {
        let lines = query.parameters.iter().enumerate().map(|(i, parameter)| {
            let apply = change(&format!("value {i}"));
            named(
                &format!(":{}", parameter.name),
                bound_input(
                    studio,
                    &format!("query:{index}:value {i}"),
                    &format!("Value of {}", parameter.name),
                    parameter.value.to_typed(),
                    "Text or a formula such as =input.city",
                    move |text| {
                        if let Some(formula) = text.trim().strip_prefix('=') {
                            parse(formula).map_err(|error| error.message)?;
                        }
                        apply(&mut |query| {
                            query.parameters[i].value = Value::from_typed(text);
                        })
                    },
                ),
            )
        });
        parts.push(part(
            "Values",
            "Where each value comes from. input is what the action passes in.",
            lines.collect(),
        ));
    }
    parts.push(preview(studio, base, query, &found));
    stretched(parts)
}

/// Runs a query that only reads, with values typed here.
fn preview(studio: &Studio, base: &DatabaseSource, query: &DatabaseQuery, found: &Found) -> View {
    let state = studio.data.inputs;
    let typed = state.get();
    let mut rows: Vec<View> = query
        .parameters
        .iter()
        .map(|parameter| {
            let key = parameter.name.clone();
            named(
                &key.clone(),
                kept(
                    320.0,
                    input(
                        typed.get(&key).cloned().unwrap_or_default(),
                        &format!("Try with {key}"),
                    )
                    .key(format!("try {key}"))
                    .on_change(move |text| {
                        let text = text.to_string();
                        state.update(|typed| {
                            typed.insert(key.clone(), text);
                        });
                    }),
                ),
            )
        })
        .collect();
    let reads = !query.changes_data && !changes_data(base.engine, &query.sql);
    let ready = reads && found.busy.is_none() && !query.sql.trim().is_empty();
    let (s, to, own) = (studio.clone(), base.clone(), query.clone());
    rows.push(
        row([View::from(push("Show the rows", ready).on_press(
            move |_| {
                let typed = state.peek();
                let values: Vec<(String, Value)> = own
                    .parameters
                    .iter()
                    .map(|p| {
                        let text = typed.get(&p.name).map(String::as_str).unwrap_or_default();
                        let value = match super::needs::number(text) {
                            // A number that was typed is meant as one.
                            Some(number) if text.trim() == number.to_string() => {
                                Value::Number(number)
                            }
                            _ if text.is_empty() => Value::Empty,
                            _ => Value::text(text),
                        };
                        (p.name.clone(), value)
                    })
                    .collect();
                let (sql, name) = (own.sql.clone(), own.name.clone());
                s.ask_server(
                    &to,
                    "Asking the database…",
                    move |server, stopped| server.query(&sql, &values, false, stopped),
                    move |found, page| {
                        found.answer = Some(Answer {
                            query: name,
                            rows: records(page.rows),
                        });
                    },
                );
            },
        ))])
        .into(),
    );
    rows.extend(said(found));
    if let Some(answer) = found.answer.as_ref().filter(|a| a.query == query.name) {
        if answer.rows.is_empty() {
            rows.push(small("The answer has no rows.").into());
        } else {
            rows.push(rows_view(&answer.rows, "Rows of the query"));
        }
    }
    let help = if reads {
        "Asks the real database, with these values."
    } else {
        "A query that changes data is not run here. Try it in the application, with test data."
    };
    part("Preview", help, rows)
}

/// A new source for a database. It is filled in afterwards.
pub(crate) fn new_source(name: String) -> DataSource {
    let mut base = DatabaseSource::new(DatabaseEngine::Postgres, "", "", "");
    base.password = format!("{name} password");
    let mut source = DataSource::new(name, SourceKind::Database(base));
    source.key_field = String::new();
    source
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_follow_the_text_of_a_query() {
        let engine = DatabaseEngine::Postgres;
        let mut query = DatabaseQuery::new("q", "SELECT :city, :city, ':no', :total");
        query.parameters.push(QueryParameter::new("city", "Rome"));
        fit(&mut query, engine).unwrap();
        let names: Vec<_> = query.parameters.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["city", "total"]);
        assert_eq!(query.parameters[0].value, Value::text("Rome"));
        assert_eq!(query.parameters[1].value, Value::formula("input.total"));
        query.sql = "SELECT 1; SELECT 2".into();
        assert!(fit(&mut query, engine).is_err());
    }
}
