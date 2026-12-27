//! The languages of the application: which there are, and the translations.
//!
//! The canvas can show the page in any of them. Then a text that is typed on
//! the page, or in its field at the right, is the translation.

use silka::core::signals::{Runtime, Signal};
use silka::core::view::{pad, tagged};
use silka::prelude::*;
use silka::widgets::menu::{item, separator, MenuEntry};
use studio_model::document::{Node, Value};
use studio_model::editor::Edit;
use studio_model::language::{
    has_words, is_technical, language_title, texts, translation_defect, Language, Languages,
    LANGUAGES,
};

use crate::kit::*;
use crate::studio::Studio;

pub struct LanguagesState {
    /// The code of the language the canvas shows; empty for the one the
    /// project is written in.
    pub shown: Signal<String>,
    /// The one whose translations are in the dialog.
    open: Signal<String>,
    only_missing: Signal<bool>,
    /// How many texts the dialog shows; every one of them has a field.
    most: Signal<usize>,
}

const TITLE: &str = "Languages and translations";
const WIDTH: f32 = 620.0;
const PART: usize = 60;
/// Entries of the menus that are not a language.
const REMOVE: &str = "remove";
const TRANSLATE: &str = "translate";

impl LanguagesState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            shown: rt.signal(String::new()),
            open: rt.signal(String::new()),
            only_missing: rt.signal(false),
            most: rt.signal(PART),
        }
    }
}

impl Studio {
    pub fn ask_languages(&self) {
        self.languages.most.set(PART);
        self.open_panel(TITLE, WIDTH, form);
    }

    /// The language the canvas shows, when it is not the main one.
    pub(crate) fn shown_language(&self) -> Option<String> {
        let code = self.languages.shown.get();
        self.read(|p| p.languages.other(&code).is_some())
            .filter(|there| *there)
            .map(|_| code)
    }

    fn change_languages(
        &self,
        field: &str,
        change: impl FnOnce(&mut Languages),
    ) -> Result<(), String> {
        let Some(mut languages) = self.peek(|p| p.languages.clone()) else {
            return Ok(());
        };
        change(&mut languages);
        self.edit_typing(
            field,
            "Change the languages",
            vec![Edit::SetLanguages { languages }],
        )
    }

    /// Keeps the translation of a text; an empty one takes it away.
    pub(crate) fn translate(
        &self,
        field: &str,
        code: &str,
        text: &str,
        translated: &str,
    ) -> Result<(), String> {
        if let Some(wrong) = translation_defect(text, translated) {
            return Err(wrong);
        }
        self.change_languages(field, |languages| {
            let found = languages.others.iter_mut().find(|l| l.code == code);
            let Some(language) = found else { return };
            if translated.trim().is_empty() {
                language.texts.remove(text);
            } else {
                language.texts.insert(text.into(), translated.into());
            }
        })
    }

    /// Chooses the language of the canvas in a menu above the page. Nothing
    /// for a project with one language.
    pub(crate) fn language_menu(&self) -> Vec<MenuEntry> {
        let shown = self.shown_language();
        let codes: Vec<String> = self
            .peek(|p| {
                let codes = p.languages.codes().into_iter();
                codes.map(str::to_string).collect()
            })
            .unwrap_or_default();
        let mut entries: Vec<MenuEntry> = codes
            .iter()
            .enumerate()
            .map(|(at, code)| {
                let is = match &shown {
                    Some(shown) => shown == code,
                    None => at == 0,
                };
                item(code.as_str(), language_title(code)).radio(is).into()
            })
            .collect();
        entries.push(separator());
        entries.push(item(TRANSLATE, "Translate…").into());
        entries
    }

    pub(crate) fn pick_language(&self, id: &str) {
        self.finish_typing();
        if id == TRANSLATE {
            if let Some(code) = self.shown_language() {
                self.languages.open.set(code);
            }
            self.ask_languages();
        } else {
            self.languages.shown.set_if_changed(id.to_string());
        }
    }
}

/// The field for the translation of a text, below the text itself, while the
/// canvas shows another language.
pub(crate) fn translation_of(studio: &Studio, node: &Node, key: &str) -> Option<View> {
    let code = studio.shown_language()?;
    let text = match node.prop(key) {
        Value::Text(text) if has_words(&text) && !is_technical(&node.kind, key) => text,
        _ => return None,
    };
    Some(field(studio, &code, &text))
}

fn field(studio: &Studio, code: &str, text: &str) -> View {
    let saved = studio
        .read(|p| {
            let language = p.languages.other(code)?;
            language.texts.get(text).cloned()
        })
        .flatten()
        .unwrap_or_default();
    let title = language_title(code);
    let key = format!("translation:{code}:{text}");
    let (s, code, text, own) = (
        studio.clone(),
        code.to_string(),
        text.to_string(),
        key.clone(),
    );
    bound_input(
        studio,
        &key,
        &format!("{title} for {text}"),
        saved,
        &format!("In {title}"),
        move |typed| s.translate(&own, &code, &text, typed),
    )
}

fn form(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let Some(languages) = studio.read(|p| p.languages.clone()) else {
        return gap(0.0, 0.0);
    };
    let main = languages.main.clone();
    let offered = {
        let languages = languages.clone();
        move || -> Vec<MenuEntry> {
            LANGUAGES
                .iter()
                .filter(|(code, _)| !languages.has(code))
                .map(|(code, title)| item(*code, *title).into())
                .collect()
        }
    };
    let (a, b) = (studio.clone(), studio.clone());
    let written = popup_button(
        &studio,
        "Language the project is written in",
        body(language_title(&main)),
        language_title(&main),
        offered.clone(),
        move |id| drop(a.change_languages("main language", |l| l.main = id.into())),
    );
    let menu_owner = studio.clone();
    let add = push("Add a language", true)
        .on_down()
        .on_press(move |press| {
            let studio = b.clone();
            menu_owner.popup_under(press.rect, offered(), move |id: &str| {
                let done = studio.change_languages("add language", |l| {
                    l.others.push(Language::new(id));
                });
                if done.is_ok() {
                    studio.languages.open.set(id.into());
                }
            });
        });
    let mut parts = vec![
        named("Written in", tagged("dialog", wide(200.0, written))),
        small("This language also decides how numbers and dates are written.").into(),
    ];
    if languages.others.is_empty() {
        parts.push(
            small(
                "Add a language to translate the texts of the application. It starts in the \
                 language of the computer, and the action “Change the language” lets people \
                 choose another one.",
            )
            .into(),
        );
        parts.push(align_start(add));
        return column(parts).spacing(8.0).cross(CrossAlign::Stretch).into();
    }

    let open = studio.languages.open.get();
    let language = languages.other(&open).unwrap_or(&languages.others[0]);
    let code = language.code.clone();
    let title = language_title(&code).to_string();
    let codes: Vec<(String, String)> = languages
        .others
        .iter()
        .map(|l| (l.code.clone(), language_title(&l.code).to_string()))
        .collect();
    let (choose, remove) = (studio.clone(), studio.clone());
    let chosen = code.clone();
    let translated = popup_button(
        &studio,
        "Language of the translations",
        body(title.as_str()),
        &title,
        {
            let title = title.clone();
            move || {
                let mut entries: Vec<MenuEntry> = codes
                    .iter()
                    .map(|(code, title)| {
                        item(code.as_str(), title.as_str())
                            .radio(*code == chosen)
                            .into()
                    })
                    .collect();
                entries.push(separator());
                entries.push(item(REMOVE, format!("Remove {title}")).into());
                entries
            }
        },
        {
            let code = code.clone();
            move |id| {
                if id == REMOVE {
                    drop(remove.change_languages("remove language", |l| {
                        l.others.retain(|other| other.code != code);
                    }));
                } else {
                    choose.languages.open.set(id.into());
                }
            }
        },
    );
    parts.push(named(
        "Translated into",
        row([wide(200.0, translated), add.into()])
            .spacing(6.0)
            .cross(CrossAlign::Center),
    ));

    let all = studio.read(texts).unwrap_or_default();
    let missing = all
        .iter()
        .filter(|said| language.translation(&said.text).is_none())
        .count();
    let only = studio.languages.only_missing;
    let count = match (missing, all.len()) {
        (_, 0) => "The application has no texts yet.".to_string(),
        (0, 1) => "The text is translated.".into(),
        (0, all) => format!("All {all} texts are translated."),
        (missing, all) => format!("{missing} of {all} texts still to translate"),
    };
    let own = studio.clone();
    parts.push(line(
        FIELD,
        6.0,
        [
            cut(faint(count)),
            faint("Only what is missing").into(),
            small_switch("Only what is missing", only.get(), move |on| {
                own.finish_typing();
                own.draft.set(None);
                only.set(on);
            }),
        ],
    ));

    // A text that was just translated keeps its place while it is typed.
    let typed = studio.draft.with(|draft| {
        let field = draft.as_ref().map(|draft| draft.field.clone());
        field.and_then(|field| {
            field
                .strip_prefix(&format!("translation:{code}:"))
                .map(str::to_string)
        })
    });
    let listed: Vec<String> = all
        .into_iter()
        .map(|said| said.text)
        .filter(|text| {
            !only.get() || language.translation(text).is_none() || typed.as_ref() == Some(text)
        })
        .collect();
    let most = studio.languages.most;
    let more = listed.len().saturating_sub(most.get());
    let t = active_theme();
    let rows = listed.into_iter().take(most.get()).map(|text| {
        let field = field(&studio, &code, &text);
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        row([
            View::from(expanded(pad(
                edges(4.0, 8.0, 0.0, 2.0),
                silka::widgets::text(words)
                    .size(12.0)
                    .text_color(ColorToken::Label)
                    .max_lines(3),
            ))),
            expanded(field).into(),
        ])
        .key(text)
        .cross(CrossAlign::Start)
        .padding(edges(3.0, 6.0, 3.0, 6.0))
        .into()
    });
    let mut rows: Vec<View> = rows.collect();
    if more > 0 {
        rows.push(align_start(
            push(&format!("Show {} more", more.min(PART)), true)
                .on_press(move |_| most.set(most.peek() + PART)),
        ));
    }
    if rows.is_empty() {
        rows.push(nothing("Nothing to translate here", ""));
    }
    parts.push(
        stack([sized(
            WIDTH - 40.0,
            300.0,
            scroll_view(stretched(rows)).focusable(false),
        )])
        .border(1.0, line_color(&t))
        .clip()
        .into(),
    );
    column(parts).spacing(8.0).cross(CrossAlign::Stretch).into()
}
