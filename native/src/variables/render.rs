use super::*;
use gpui::prelude::FluentBuilder;
use gpui_component::{
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    v_flex, Selectable,
};

impl Variables {
    fn button(&self, label: &'static str, action: Action, cx: &Context<Self>) -> Button {
        Button::new(label)
            .small()
            .ghost()
            .label(label)
            .disabled(self.busy)
            .on_click(cx.listener(move |this, _, _, cx| this.execute(action.clone(), cx)))
    }

    fn import(&self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import environment".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(mut files))) => {
                    if let Some(path) = files.pop() {
                        this.execute(Action::Import(path), cx);
                    }
                }
                Ok(Err(e)) => {
                    this.error = Some(e.to_string());
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    fn add(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let i = self.rows.len();
        self.rows.push(Row {
            entry: VariableEntry {
                key: String::new(),
                value: String::new(),
                enabled: true,
                sensitive: false,
                origin: None,
                presentation: None,
                required_secret: None,
            },
            fields: None,
            masked: false,
        });
        self.scroll.scroll_to_item(i, ScrollStrategy::Bottom);
        self.fields(i, w, cx)
            .key
            .update(cx, |field, cx| field.focus(w, cx));
        cx.notify();
    }

    fn toggle_mask(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let row = &mut self.rows[i];
        let key = row.snapshot(cx).key;
        row.masked = !row.masked;
        if let Some(fields) = &row.fields {
            fields
                .value
                .update(cx, |field, cx| field.set_masked(row.masked, w, cx));
        }
        if !key.is_empty() {
            self.masks.insert(key, row.masked);
            let masks = self.masks.clone();
            let id = self.target.mask_key();
            let state = self.state.clone();
            let last = self.mask_write.take();
            self.mask_write = Some(tokio::spawn(async move {
                if let Some(last) = last {
                    let _ = last.await;
                }
                let result = tokio::task::spawn_blocking(move || {
                    set_workspace_state(id, FrontendJson(serde_json::json!(masks)), &state)
                })
                .await;
                matches!(result, Ok(Ok(())))
            }));
        }
        cx.notify();
    }

    fn render_row(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let fields = self.fields(i, w, cx);
        let key = fields.key.clone();
        let value = fields.value.clone();
        let row = &self.rows[i];
        let entry = &row.entry;
        let mut line = h_flex()
            .id(("variable", i))
            .w_full()
            .h(px(42.))
            .gap_2()
            .px_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Checkbox::new(("enabled", i))
                    .checked(entry.enabled)
                    .disabled(self.busy)
                    .on_click(cx.listener(move |this, enabled, _, cx| {
                        this.rows[i].entry.enabled = *enabled;
                        this.edited(cx);
                        cx.notify();
                    })),
            )
            .child(div().w_1_3().min_w_0().child(
                Input::new(&key).small().disabled(
                    self.busy || entry.presentation.as_ref().is_some_and(|p| p.fixed_key),
                ),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&value).small().disabled(self.busy)),
            )
            .child(
                Button::new(("mask", i))
                    .disabled(self.busy)
                    .xsmall()
                    .ghost()
                    .icon(if row.masked {
                        IconName::Eye
                    } else {
                        IconName::EyeOff
                    })
                    .tooltip(if row.masked {
                        "Show on this device"
                    } else {
                        "Hide on this device"
                    })
                    .on_click(cx.listener(move |this, _, w, cx| this.toggle_mask(i, w, cx))),
            );
        let missing = entry.origin == Some(VariableOrigin::MissingSecret) && entry.value.is_empty();
        if let Some(origin) = entry.origin {
            let label = match origin {
                VariableOrigin::Shared => "Public",
                VariableOrigin::Local => "Private",
                VariableOrigin::MissingSecret => "Required",
            };
            line = line.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            );
        }
        if !self.private()
            && !missing
            && matches!(
                entry.origin,
                Some(VariableOrigin::Local | VariableOrigin::MissingSecret)
            )
        {
            line = line.child(
                Button::new(("publish", i))
                    .xsmall()
                    .ghost()
                    .icon(IconName::Globe)
                    .tooltip("Make public")
                    .disabled(self.busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let row = this.rows[i].snapshot(cx);
                        this.execute(
                            Action::Preview {
                                key: row.key,
                                expected: row.value,
                            },
                            cx,
                        );
                    })),
            );
        }
        if entry.presentation.as_ref().is_some_and(|p| p.edit_shared) {
            line = line.child(
                self.button("Edit public", Action::PublicValue(entry.key.clone()), cx)
                    .xsmall(),
            );
            if entry.origin == Some(VariableOrigin::Shared) {
                line = line.child(
                    self.button(
                        "Private",
                        Action::Show(Form::Localize {
                            key: entry.key.clone(),
                            previous: entry.value.clone(),
                        }),
                        cx,
                    )
                    .xsmall(),
                );
            }
        }
        if let Some(collection) = &self.collection {
            if !entry.key.is_empty() && !entry.presentation.as_ref().is_some_and(|p| p.fixed_key) {
                let mut destinations = vec![
                    ("Move to global", VariableTarget::Global),
                    (
                        "Move to collection",
                        VariableTarget::Collection {
                            collection_id: collection.id.clone(),
                        },
                    ),
                ];
                if let Some(id) = &self.active {
                    destinations.push((
                        "Move to active environment",
                        VariableTarget::Environment {
                            environment_id: id.clone(),
                        },
                    ));
                }
                destinations.retain(|(_, target)| target.columns() != self.target.columns());
                let weak = cx.weak_entity();
                let field = key;
                line = line.child(
                    Button::new(("move-variable", i))
                        .xsmall()
                        .ghost()
                        .label("Move")
                        .dropdown_caret(true)
                        .disabled(self.busy || self.saving)
                        .dropdown_menu(move |mut menu, _, _| {
                            for (label, destination) in destinations.clone() {
                                let weak = weak.clone();
                                let field = field.clone();
                                menu = menu.item(PopupMenuItem::new(label).on_click(
                                    move |_, _, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            if let Some(row) = this.rows.get(i).filter(|r| {
                                                r.fields.as_ref().is_some_and(|f| f.key == field)
                                            }) {
                                                this.execute(
                                                    Action::Move(
                                                        destination.clone(),
                                                        Box::new(row.snapshot(cx)),
                                                        row.masked,
                                                    ),
                                                    cx,
                                                );
                                            }
                                        });
                                    },
                                ));
                            }
                            menu
                        }),
                );
            }
        }
        let removal = entry.presentation.as_ref().map(|p| &p.removal);
        if !missing && removal != Some(&VariableRemoval::None) {
            let reset = removal == Some(&VariableRemoval::UseShared);
            line = line.child(
                Button::new(("remove", i))
                    .xsmall()
                    .ghost()
                    .icon(if reset {
                        IconName::Undo2
                    } else {
                        IconName::Close
                    })
                    .tooltip(if reset {
                        "Restore public value"
                    } else {
                        "Remove variable"
                    })
                    .disabled(self.busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.rows.remove(i);
                        this.edited(cx);
                        if reset || this.linked() {
                            this.execute(Action::Load(this.target.clone()), cx);
                        }
                        cx.notify();
                    })),
            );
        }
        line.into_any_element()
    }

    fn scopes(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut nav = h_flex()
            .id("variable-scopes")
            .gap_1()
            .overflow_x_scroll()
            .flex_shrink_0()
            .pb_1()
            .child(
                self.button("Global", Action::Select(VariableTarget::Global), cx)
                    .selected(matches!(self.target, VariableTarget::Global)),
            );
        if let Some(collection) = &self.collection {
            nav = nav.child(
                self.button(
                    "Collection",
                    Action::Select(VariableTarget::Collection {
                        collection_id: collection.id.clone(),
                    }),
                    cx,
                )
                .selected(matches!(self.target, VariableTarget::Collection { .. }))
                .tooltip(collection.name.clone()),
            );
            for (i, env) in self.environments.iter().enumerate() {
                let id = env.id.clone();
                nav = nav.child(
                    Button::new(("variable-env", i))
                        .small()
                        .ghost()
                        .label(env.name.clone())
                        .disabled(self.busy)
                        .selected(self.environment().is_some_and(|e| e.id == id))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.execute(
                                Action::Select(VariableTarget::Environment {
                                    environment_id: id.clone(),
                                }),
                                cx,
                            )
                        })),
                );
            }
        }
        nav
    }

    fn tools(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut tools = h_flex().flex_wrap().gap_1().flex_shrink_0().child(
            Button::new("add-variable")
                .small()
                .primary()
                .icon(IconName::Plus)
                .label("Variable")
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
        );
        if self.linked() && !self.private() {
            tools = tools.child(self.button("Require secret", Action::Show(Form::Require), cx));
        }
        if let Some(collection) = &self.collection {
            tools = tools
                .child(self.button(
                    if collection.repository.is_some() {
                        "New public"
                    } else {
                        "New environment"
                    },
                    Action::Show(Form::Create { private: false }),
                    cx,
                ))
                .child(
                    Button::new("import-env")
                        .small()
                        .ghost()
                        .label("Import")
                        .tooltip("Import Postman environment or .env")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
                );
            if collection.repository.is_some() {
                tools = tools.child(self.button(
                    "New private",
                    Action::Show(Form::Create { private: true }),
                    cx,
                ));
            }
        }
        if let Some(env) = self.environment() {
            tools = tools.child(self.button("Rename", Action::Show(Form::Rename), cx));
            if self.linked() && !self.private() {
                tools = tools.child(self.button("Public copy", Action::Show(Form::CopyPublic), cx));
            } else {
                tools =
                    tools.child(self.button("Duplicate", Action::Duplicate(env.id.clone()), cx));
            }
            if self.private() {
                tools = tools.child(self.button(
                    "Make public",
                    Action::Show(Form::ShareEnvironment),
                    cx,
                ));
            } else if self.linked() {
                tools = tools
                    .child(self.button("Private copy", Action::Show(Form::CopyPrivate), cx))
                    .child(self.button("Make private", Action::Show(Form::MakePrivate), cx));
            }
            tools = tools.child(self.button("Delete", Action::Show(Form::Delete), cx));
        }
        tools
    }
}

impl Render for Variables {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = if self.saving {
            "Saving…"
        } else if self.busy {
            "Working…"
        } else if self.dirty {
            "Unsaved"
        } else if self.saved {
            "Saved"
        } else {
            ""
        };
        let mut header = h_flex()
            .gap_2()
            .flex_shrink_0()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Variables"))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(status),
            );
        if self.dirty && !self.saving {
            header = header.child(
                Button::new("save-variables")
                    .small()
                    .outline()
                    .label("Save")
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            );
        }
        if self.error.is_some() && self.dirty && !self.saving && !self.busy {
            header = header.child(
                Button::new("discard-variables")
                    .small()
                    .ghost()
                    .label("Discard…")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.debounce.take();
                        this.show_form(Some(Form::Discard), cx)
                    })),
            );
        }
        header = header.child(
            Button::new("close-variables")
                .small()
                .ghost()
                .icon(IconName::Close)
                .tooltip("Close variables")
                .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
        );
        let mut pane = v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap_3()
            .p_4()
            .text_sm()
            .text_color(cx.theme().foreground)
            .bg(cx.theme().background)
            .child(header);
        if let Some(error) = &self.error {
            pane = pane.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        if let Some(form) = self.form.clone() {
            return pane.child(self.render_form(form, w, cx)).into_any_element();
        }
        pane = pane.child(self.scopes(cx)).child(self.tools(cx));
        if !self.request_keys.is_empty() {
            let mut used = h_flex()
                .id("request-variables")
                .overflow_x_scroll()
                .flex_shrink_0()
                .gap_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("This request");
            for (i, key) in self.request_keys.iter().enumerate() {
                let key = key.clone();
                used = used.child(
                    Button::new(("request-key", i))
                        .ghost()
                        .xsmall()
                        .label(format!("{{{{{key}}}}}"))
                        .tooltip("Edit or define in the selected scope")
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(row) = this.rows.iter().position(|row| {
                                row.fields.as_ref().map_or_else(
                                    || row.entry.key == key,
                                    |f| f.key.read(cx).value().trim() == key,
                                )
                            }) {
                                this.scroll.scroll_to_item(row, ScrollStrategy::Center);
                                this.fields(row, w, cx)
                                    .value
                                    .update(cx, |field, cx| field.focus(w, cx));
                                cx.notify();
                            } else {
                                this.execute(Action::Show(Form::Define(key.clone())), cx);
                            }
                        })),
                );
            }
            pane = pane.child(used);
        }
        let hint = if self.private() {
            "This environment is stored in a local file excluded from Git."
        } else if self.linked() {
            "Edits stay in your local file. Use Edit public to change a repository default."
        } else if matches!(self.target, VariableTarget::Global) {
            "Available in every collection. Collection and environment values take precedence."
        } else {
            "Environment values override collection and global values."
        };
        pane = pane.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(hint),
        );
        if self.rows.is_empty() {
            if !self.busy {
                pane = pane.child(
                    div()
                        .py_6()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("No variables in this scope."),
                );
            }
        } else {
            pane = pane.child(
                uniform_list(
                    "variable-table",
                    self.rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, w, cx| {
                        range.map(|i| this.render_row(i, w, cx)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0()
                .w_full(),
            );
        }
        pane.into_any_element()
    }
}

impl Variables {
    fn render_form(
        &mut self,
        form: Form,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let name = self
            .environment()
            .map(|e| e.name.as_str())
            .unwrap_or_default()
            .to_owned();
        let (title,message,initial) = match &form {
            Form::Create {private} => {
                let message = if *private { "Saved in a local file excluded from Git." }
                    else if self.linked() { "The environment name will be public in this repository. Values stay local until shared." }
                    else { "Add an environment to this collection." };
                ("Create environment",message.to_owned(),Some(String::new()))
            }
            Form::Rename => (
                "Rename environment",
                format!("Choose a new name for {name}."),
                Some(name.clone()),
            ),
            Form::Discard => (
                "Discard unsaved changes",
                "Close variables and lose the edits that could not be saved?".into(),
                None,
            ),
            Form::Delete => (
                "Delete environment",
                format!("Delete “{name}” and its variables? This cannot be undone."),
                None,
            ),
            Form::CopyPrivate => (
                "Create private copy",
                "Copy the current values to a local environment excluded from Git.".into(),
                Some(format!("{name} copy")),
            ),
            Form::CopyPublic => (
                "Create public copy",
                "Copy the environment and its shared defaults into this repository. Private overrides remain local.".into(),
                Some(format!("{name} copy")),
            ),
            Form::MakePrivate => (
                "Make environment private",
                format!("Move “{name}” into a local file and remove the public file. This won’t erase Git history."),
                None,
            ),
            Form::ShareEnvironment => (
                "Make environment public",
                format!("Publish “{name}” and only the values you select below. Anyone with repository access can read them once committed."),
                None,
            ),
            Form::Define(key) => (
                "Define variable",
                format!("Set “{key}” in the selected scope. This may override a value from a broader scope."),
                Some(String::new()),
            ),
            Form::Require => (
                "Require secret",
                "Publish the key only. Each person must supply a private value.".into(),
                Some(String::new()),
            ),
            Form::Edit {key,previous} => (
                "Save public value",
                format!("Change the repository default for “{key}”. Anyone with access can read it once committed."),
                Some(previous.clone()),
            ),
            Form::Localize {key,..} => (
                "Make variable private",
                format!("Move “{key}” into a local file and remove the public value. This won’t erase Git history."),
                None,
            ),
            Form::Publish(preview) => {
                let mut message = format!(
                    "Share “{}” with everyone who has repository access and remove your local override.\n{}",
                    preview.key, preview.destination
                );
                if preview.previous.is_some() { message.push_str("\nReplaces the existing public default."); }
                if !preview.enabled { message.push_str("\nEnables the value for everyone."); }
                if preview.required { message.push_str("\nRemoves the required secret declaration."); }
                ("Make variable public",message,None)
            }
        };
        let mut content = v_flex()
            .id("variable-review")
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .gap_3()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().text_color(cx.theme().muted_foreground).child(message));
        if let Some(initial) = initial {
            let placeholder = match form {
                Form::Require => "Key",
                Form::Define(_) => "Value",
                Form::Edit { .. } => "Public value",
                _ => "Environment name",
            };
            let masked = matches!(&form, Form::Edit{key,..} | Form::Define(key) if self.masks.get(key)==Some(&true));
            let field = self.input.get_or_insert_with(|| {
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(placeholder)
                        .masked(masked)
                        .default_value(initial)
                });
                input.update(cx, |field, cx| field.focus(w, cx));
                input
            });
            content = content.child(
                Input::new(field)
                    .disabled(self.busy)
                    .when(masked, |input| input.mask_toggle()),
            );
        }
        let confirm = matches!(form, Form::ShareEnvironment | Form::Publish(_));
        if let Form::Publish(preview) = &form {
            let masked = self
                .masks
                .get(&preview.key)
                .copied()
                .unwrap_or(preview.sensitive || preview.required);
            let field = self.input.get_or_insert_with(|| {
                cx.new(|cx| {
                    InputState::new(w, cx)
                        .masked(masked)
                        .placeholder("(empty)")
                        .default_value(preview.value.clone())
                })
            });
            content = content.child(Input::new(field).mask_toggle().disabled(true));
        }
        if matches!(form, Form::ShareEnvironment) {
            for (i, entry) in self.baseline.iter().enumerate() {
                let key = entry.key.clone();
                let value = entry.value.clone();
                let checked = self.selected.contains_key(&key);
                let label = if checked {
                    format!("{key} = {value}")
                } else {
                    key.clone()
                };
                content = content.child(
                    Checkbox::new(("share-entry", i))
                        .label(label)
                        .checked(checked)
                        .disabled(self.busy || !entry.enabled)
                        .on_click(cx.listener(move |this, checked, _, cx| {
                            if *checked {
                                this.selected.insert(key.clone(), value.clone());
                            } else {
                                this.selected.remove(&key);
                            }
                            this.approved = false;
                            cx.notify();
                        })),
                );
            }
        }
        if confirm {
            content = content.child(
                Checkbox::new("confirm-publish")
                    .label("I confirm these values can be made public.")
                    .checked(self.approved)
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, approved, _, cx| {
                        this.approved = *approved;
                        cx.notify();
                    })),
            );
        }
        let delete = matches!(form, Form::Delete | Form::Discard);
        let submit = Button::new("submit-form")
            .small()
            .label(title)
            .disabled(self.busy || (confirm && !self.approved))
            .on_click(cx.listener(move |this, _, _, cx| {
                if matches!(form, Form::Discard) {
                    this.dirty = false;
                    this.show_form(None, cx);
                    return this.close(cx);
                }
                let text = match form {
                    Form::ShareEnvironment => name.clone(),
                    Form::Publish(_) => String::new(),
                    _ => this
                        .input
                        .as_ref()
                        .map(|input| input.read(cx).value().to_string())
                        .unwrap_or_default(),
                };
                if text.trim().is_empty()
                    && matches!(
                        form,
                        Form::Rename
                            | Form::Create { .. }
                            | Form::CopyPrivate
                            | Form::CopyPublic
                            | Form::Require
                    )
                {
                    this.error = Some("Enter a name.".into());
                    return cx.notify();
                }
                this.execute(
                    Action::Submit {
                        form: form.clone(),
                        text,
                        values: this.selected.clone(),
                    },
                    cx,
                );
            }));
        content.child(
            h_flex()
                .gap_2()
                .child(if delete {
                    submit.danger()
                } else {
                    submit.primary()
                })
                .child(
                    Button::new("cancel-form")
                        .small()
                        .ghost()
                        .label("Cancel")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.show_form(None, cx))),
                ),
        )
    }
}
