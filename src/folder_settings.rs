use std::collections::HashSet;

use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu as _, PopupMenuItem},
        spinner::Spinner,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    Phoenixgram,
    folder_model::{FolderDefinition, FolderMutation, FolderRule, FolderSuggestion},
    session::{Authorization, ChatList, PageState, Request},
};

struct FolderDraft {
    original: Option<FolderDefinition>,
    folder: FolderDefinition,
    suggested: Option<FolderDefinition>,
    picking: Option<bool>,
}

pub(crate) struct FolderSettings {
    definitions: Option<Vec<FolderDefinition>>,
    suggestions: Result<Vec<FolderSuggestion>, ()>,
    loading_suggestions: bool,
    draft: Option<FolderDraft>,
    name: Entity<InputState>,
    query: Entity<InputState>,
    pending: bool,
    error: Option<String>,
}

impl FolderSettings {
    pub(crate) fn new(
        window: &mut Window,
        cx: &mut Context<Phoenixgram>,
    ) -> (Self, [Subscription; 2]) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let name_events = cx.subscribe_in(&name, window, |app, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                app.save_folder(window, cx);
            }
        });
        let query_events = cx.subscribe_in(&query, window, |_, _, event, window, _| {
            if matches!(event, InputEvent::Change) {
                window.refresh();
            }
        });
        (
            Self {
                definitions: None,
                suggestions: Err(()),
                loading_suggestions: false,
                draft: None,
                name,
                query,
                pending: false,
                error: None,
            },
            [name_events, query_events],
        )
    }

    pub(crate) fn update_definitions(&mut self, definitions: Vec<FolderDefinition>) {
        self.definitions = Some(definitions);
    }

    pub(crate) fn update_suggestions(&mut self, suggestions: Result<Vec<FolderSuggestion>, ()>) {
        self.suggestions = suggestions;
        self.loading_suggestions = false;
    }

    pub(crate) fn finish(&mut self, result: Result<(), String>) {
        self.pending = false;
        self.error = result.err();
        if self.error.is_none() {
            self.draft = None;
        }
    }

    pub(crate) fn disconnect(&mut self) {
        self.definitions = None;
        self.suggestions = Err(());
        self.loading_suggestions = false;
        self.draft = None;
        self.pending = false;
        self.error = None;
    }
}

impl Phoenixgram {
    pub(crate) fn prepare_folder_settings(&mut self, window: &mut Window) {
        if self.folder_settings.suggestions.is_err() {
            self.load_folder_suggestions(window);
        }
    }

    pub(crate) fn back_in_folder_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(draft) = &mut self.folder_settings.draft else {
            return false;
        };
        if draft.picking.take().is_some() {
            self.folder_settings.name.focus_handle(cx).focus(window, cx);
        } else if !self.folder_settings.pending {
            self.folder_settings.draft = None;
            self.folder_settings.error = None;
            self.settings_focus.focus(window, cx);
        }
        true
    }

    pub(crate) fn render_folder_settings(
        &self,
        owner: &WeakEntity<Self>,
        cx: &App,
    ) -> (&'static str, &'static str, AnyElement) {
        let Some(draft) = &self.folder_settings.draft else {
            return (
                "folders",
                "Folders",
                self.folder_list(owner, cx).into_any_element(),
            );
        };
        if let Some(include) = draft.picking {
            let (id, title) = if include {
                ("folder-include", "Include Chats")
            } else {
                ("folder-exclude", "Exclude Chats")
            };
            (
                id,
                title,
                self.folder_picker(draft, include, owner, cx)
                    .into_any_element(),
            )
        } else {
            let title = if draft.original.is_some() {
                "Edit Folder"
            } else {
                "New Folder"
            };
            (
                "folder-editor",
                title,
                self.folder_editor(draft, owner, cx).into_any_element(),
            )
        }
    }

    fn load_folder_suggestions(&mut self, window: &mut Window) {
        if !self.folder_settings.loading_suggestions {
            self.folder_settings.loading_suggestions = true;
            self.send(Request::LoadFolderSuggestions);
            window.refresh();
        }
    }

    fn begin_folder_edit(
        &mut self,
        id: Option<i32>,
        suggested: Option<FolderDefinition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = &mut self.folder_settings;
        let Some(folders) = settings.definitions.as_ref().filter(|_| !settings.pending) else {
            return;
        };
        let original = id
            .and_then(|id| folders.iter().find(|folder| folder.id == id))
            .cloned();
        if original.as_ref().is_some_and(|folder| folder.shared)
            || (id.is_some() && original.is_none())
        {
            return;
        }
        let folder = original.clone().unwrap_or_else(|| {
            let mut folder = suggested.clone().unwrap_or_default();
            folder.id = (2..)
                .find(|id| !folders.iter().any(|folder| folder.id == *id))
                .unwrap_or_default();
            folder
        });
        settings.name.update(cx, |input, cx| {
            input.set_value(folder.title.clone(), window, cx);
            input.focus(window, cx);
        });
        settings.draft = Some(FolderDraft {
            original,
            folder,
            suggested,
            picking: None,
        });
        settings.error = None;
        window.refresh();
    }

    fn save_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder_settings.pending {
            return;
        }
        let settings = &mut self.folder_settings;
        let Some(draft) = settings
            .draft
            .as_mut()
            .filter(|draft| draft.picking.is_none())
        else {
            return;
        };
        draft.folder.title = settings.name.read(cx).value().trim().to_owned();
        if let Some(error) = draft.folder.validation_error() {
            settings.error = Some(error.into());
            window.refresh();
            return;
        }
        let mutation = FolderMutation::Save {
            original: draft.original.clone(),
            folder: draft.folder.clone(),
            suggested: draft.suggested.clone(),
        };
        self.send_folder_mutation(mutation, window);
    }

    fn send_folder_mutation(&mut self, mutation: FolderMutation, window: &mut Window) {
        if self.authorization != Authorization::Ready || self.folder_settings.pending {
            return;
        }
        self.folder_settings.pending = true;
        self.folder_settings.error = None;
        self.send(Request::EditFolder(Box::new(mutation)));
        window.refresh();
    }

    fn folder_feedback(&self, cx: &App) -> impl IntoElement {
        div()
            .when(self.folder_settings.pending, |row| {
                row.child(Spinner::new())
            })
            .when_some(self.folder_settings.error.clone(), |row, error| {
                row.child(div().text_sm().text_color(cx.theme().danger).child(error))
            })
    }

    fn folder_list(&self, owner: &WeakEntity<Self>, cx: &App) -> impl IntoElement {
        let Some(definitions) = self.folder_settings.definitions.as_ref() else {
            return div().child(Spinner::new());
        };
        let create = owner.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(definitions.iter().enumerate().map(|(index, folder)| {
                let id = folder.id;
                let edit = owner.clone();
                let actions = owner.clone();
                let pending = self.folder_settings.pending;
                let neighbors = [
                    (
                        true,
                        index
                            .checked_sub(1)
                            .and_then(|i| definitions.get(i))
                            .map(|folder| folder.id),
                    ),
                    (false, definitions.get(index + 1).map(|folder| folder.id)),
                ];
                let definition = folder.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new(("edit-folder", id as u64))
                            .ghost()
                            .flex_1()
                            .min_w_0()
                            .justify_start()
                            .disabled(pending || folder.shared)
                            .child(div().truncate().child(folder.title.clone()))
                            .on_click(move |_, window, cx| {
                                let _ = edit.update(cx, |app, cx| {
                                    app.begin_folder_edit(Some(id), None, window, cx)
                                });
                            }),
                    )
                    .when(folder.shared, |row| {
                        row.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("Shared"),
                        )
                    })
                    .child(
                        Button::new(("folder-actions", id as u64))
                            .small()
                            .ghost()
                            .label("Actions")
                            .accessibility_label(format!("Actions for {}", folder.title))
                            .disabled(pending || (folder.shared && definitions.len() < 2))
                            .dropdown_menu(move |mut menu, _, _| {
                                for (earlier, neighbor) in neighbors {
                                    let Some(neighbor) = neighbor else { continue };
                                    let owner = actions.clone();
                                    menu =
                                        menu.item(
                                            PopupMenuItem::new(if earlier {
                                                "Move up"
                                            } else {
                                                "Move down"
                                            })
                                            .on_click(move |_, window, cx| {
                                                let _ = owner.update(cx, |app, _| {
                                                    app.send_folder_mutation(
                                                        FolderMutation::Move {
                                                            id,
                                                            neighbor,
                                                            earlier,
                                                        },
                                                        window,
                                                    );
                                                });
                                            }),
                                        );
                                }
                                if !definition.shared {
                                    let owner = actions.clone();
                                    let definition = definition.clone();
                                    menu =
                                        menu.item(PopupMenuItem::new("Delete Folder…").on_click(
                                            move |_, window, cx| {
                                                let owner = owner.clone();
                                                let definition = definition.clone();
                                                window.defer(cx, move |window, cx| {
                                                    confirm_delete(definition, owner, window, cx)
                                                });
                                            },
                                        ));
                                }
                                menu
                            }),
                    )
            }))
            .child(
                Button::new("create-folder")
                    .ghost()
                    .label("Create new folder")
                    .disabled(self.folder_settings.pending)
                    .on_click(move |_, window, cx| {
                        let _ = create
                            .update(cx, |app, cx| app.begin_folder_edit(None, None, window, cx));
                    }),
            )
            .child(self.recommended_folders(definitions, owner, cx))
            .child(self.folder_feedback(cx))
    }

    fn recommended_folders(
        &self,
        definitions: &[FolderDefinition],
        owner: &WeakEntity<Self>,
        cx: &App,
    ) -> impl IntoElement {
        let mut section = div().flex().flex_col().gap_2();
        if self.folder_settings.loading_suggestions {
            return section.child(Spinner::new());
        }
        let Ok(suggestions) = &self.folder_settings.suggestions else {
            let owner = owner.clone();
            return section.child(
                Button::new("retry-folder-suggestions")
                    .ghost()
                    .small()
                    .label("Retry loading recommended folders")
                    .on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |app, _| app.load_folder_suggestions(window));
                    }),
            );
        };
        let suggestions: Vec<_> = suggestions
            .iter()
            .filter(|suggestion| {
                let mut candidate = suggestion.folder.clone();
                !definitions.iter().any(|existing| {
                    candidate.id = existing.id;
                    candidate.same_settings(existing)
                })
            })
            .collect();
        if !suggestions.is_empty() {
            section = section
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Recommended folders"),
                )
                .children(suggestions.into_iter().map(|suggestion| {
                    let candidate = suggestion.folder.clone();
                    let owner = owner.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().truncate().child(candidate.title.clone()))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(suggestion.description.clone()),
                                ),
                        )
                        .child(
                            Button::new(format!(
                                "recommend-folder-{}-{}",
                                candidate.id, candidate.title
                            ))
                            .small()
                            .ghost()
                            .label("Add")
                            .accessibility_label(format!("Add {}", candidate.title))
                            .disabled(self.folder_settings.pending)
                            .on_click(move |_, window, cx| {
                                let _ = owner.update(cx, |app, cx| {
                                    app.begin_folder_edit(None, Some(candidate.clone()), window, cx)
                                });
                            }),
                        )
                }));
        }
        section
    }

    fn folder_editor(
        &self,
        draft: &FolderDraft,
        owner: &WeakEntity<Self>,
        cx: &App,
    ) -> impl IntoElement {
        let cancel = owner.clone();
        let save = owner.clone();
        let pending = self.folder_settings.pending;
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child("Folder name")
                    .child(Input::new(&self.folder_settings.name).disabled(pending)),
            )
            .children([true, false].map(|include| {
                let (title, label, rules, count) = if include {
                    (
                        "Included chats",
                        "Add Chats",
                        FolderRule::INCLUDE.as_slice(),
                        draft.folder.included.len(),
                    )
                } else {
                    (
                        "Excluded chats",
                        "Remove Chats",
                        FolderRule::EXCLUDE.as_slice(),
                        draft.folder.excluded.len(),
                    )
                };
                let picker = owner.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(rules.iter().map(|&rule| {
                                let owner = owner.clone();
                                Checkbox::new(("folder-rule", rule as usize))
                                    .label(rule.label())
                                    .checked(draft.folder.has(rule))
                                    .disabled(pending)
                                    .on_click(move |checked, window, cx| {
                                        let _ = owner.update(cx, |app, _| {
                                            if let Some(draft) = app.folder_settings.draft.as_mut()
                                            {
                                                draft.folder.set(rule, *checked);
                                            }
                                        });
                                        window.refresh();
                                    })
                            })),
                    )
                    .child(
                        Button::new(if include {
                            "pick-folder-included"
                        } else {
                            "pick-folder-excluded"
                        })
                        .ghost()
                        .label(format!("{label} ({count})"))
                        .disabled(pending)
                        .on_click(move |_, window, cx| {
                            let _ = picker.update(cx, |app, cx| {
                                if let Some(draft) = app.folder_settings.draft.as_mut() {
                                    draft.picking = Some(include);
                                }
                                app.folder_settings.query.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                    input.focus(window, cx);
                                });
                            });
                            window.refresh();
                        }),
                    )
            }))
            .child(self.folder_feedback(cx))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-folder-edit")
                            .ghost()
                            .label("Cancel")
                            .disabled(pending)
                            .on_click(move |_, window, cx| {
                                let _ = cancel.update(cx, |app, cx| {
                                    app.back_in_folder_settings(window, cx);
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new("save-folder-edit")
                            .primary()
                            .disabled(pending)
                            .label(if draft.original.is_some() {
                                "Save"
                            } else {
                                "Create"
                            })
                            .on_click(move |_, window, cx| {
                                let _ = save.update(cx, |app, cx| app.save_folder(window, cx));
                            }),
                    ),
            )
    }

    fn folder_picker(
        &self,
        draft: &FolderDraft,
        include: bool,
        owner: &WeakEntity<Self>,
        cx: &App,
    ) -> impl IntoElement {
        let selected = if include {
            &draft.folder.included
        } else {
            &draft.folder.excluded
        };
        let query = self
            .folder_settings
            .query
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let mut seen = HashSet::new();
        let rows: Vec<_> = selected
            .iter()
            .copied()
            .chain(
                self.chats
                    .forward_recipient_ids(ChatList::Main)
                    .into_iter()
                    .map(|id| {
                        if self.chats.row(id).is_some_and(|row| row.is_self) {
                            if draft.folder.included.contains(&id)
                                || draft.folder.excluded.contains(&id)
                            {
                                id
                            } else {
                                0
                            }
                        } else {
                            id
                        }
                    }),
            )
            .filter(|&id| seen.insert(id))
            .filter_map(|id| {
                let chat = self.chats.row(id);
                let label = if id == 0 {
                    "Saved Messages".into()
                } else {
                    chat.map(|row| row.title.clone())
                        .unwrap_or_else(|| format!("Chat {id}"))
                };
                (label.to_lowercase().contains(&query)
                    || chat.is_some_and(|row| {
                        row.usernames.iter().any(|name| {
                            name.to_lowercase()
                                .starts_with(query.trim_start_matches('@'))
                        })
                    }))
                .then(|| (id, label, selected.contains(&id)))
            })
            .collect();
        let count = rows.len();
        let row_owner = owner.clone();
        let list = uniform_list(
            ("folder-picker", usize::from(include)),
            count,
            move |range, _, _| {
                rows[range]
                    .iter()
                    .map(|(id, title, checked)| {
                        let owner = row_owner.clone();
                        let id = *id;
                        div().h(px(42.)).flex().items_center().child(
                            Checkbox::new(("folder-peer", id as u64))
                                .checked(*checked)
                                .label(title.clone())
                                .on_click(move |checked, window, cx| {
                                    let _ = owner.update(cx, |app, _| {
                                        if let Some(draft) = app.folder_settings.draft.as_mut() {
                                            draft.folder.set_peer(id, include, *checked);
                                        }
                                    });
                                    window.refresh();
                                }),
                        )
                    })
                    .collect()
            },
        )
        .h(px(42. * count.min(7) as f32));
        let back = owner.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Input::new(&self.folder_settings.query).cleanable(true))
            .when(count > 0, |row| row.child(list))
            .when(count == 0, |row| {
                row.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("No matching chats"),
                )
            })
            .children(
                [
                    (ChatList::Main, "Load more chats"),
                    (ChatList::Archive, "Load archived chats"),
                ]
                .into_iter()
                .filter_map(|(list, label)| {
                    let state = self.chats.list_state_for(list);
                    let owner = owner.clone();
                    (state != PageState::Complete).then(|| {
                        Button::new(label)
                            .small()
                            .ghost()
                            .label(label)
                            .disabled(state == PageState::Loading)
                            .on_click(move |_, window, cx| {
                                let _ = owner.update(cx, |app, _| {
                                    if let Some(request) = app.chats.start_list_page_for(list) {
                                        app.send(request);
                                    }
                                });
                                window.refresh();
                            })
                    })
                }),
            )
            .child(
                Button::new("folder-picker-done")
                    .ghost()
                    .label("Done")
                    .on_click(move |_, window, cx| {
                        let _ = back.update(cx, |app, cx| {
                            app.back_in_folder_settings(window, cx);
                            cx.notify();
                        });
                    }),
            )
    }
}

fn confirm_delete(
    folder: FolderDefinition,
    owner: WeakEntity<Phoenixgram>,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let owner = owner.clone();
        let folder = folder.clone();
        alert
            .confirm()
            .title(format!("Delete “{}”?", folder.title))
            .child("This removes the folder from your account. Your chats stay in Telegram.")
            .ok_text("Delete")
            .ok_variant(ButtonVariant::Danger)
            .cancel_text("Cancel")
            .on_ok(move |_, window, cx| {
                let _ = owner.update(cx, |app, _| {
                    app.send_folder_mutation(FolderMutation::Delete(folder.clone()), window)
                });
                true
            })
    });
}
