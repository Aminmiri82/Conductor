use super::*;

impl Editor {
    pub(super) fn pairs(&mut self, table: Table) -> &mut Vec<KeyValue> {
        match table {
            Table::Path => &mut self.request.path_params,
            Table::Query => &mut self.request.query,
            Table::Headers => &mut self.request.headers,
            Table::UrlEncoded => &mut self.body().urlencoded,
            Table::Form => unreachable!("multipart fields also store files"),
        }
    }

    pub(super) fn reset_rows(&mut self, table: Table) {
        self.fields.retain(|field, _| match field {
            Field::Key(t, _) | Field::Value(t, _) => *t != table,
            Field::ContentType(Some(_)) => table != Table::Form,
            _ => true,
        });
    }

    pub(super) fn sync_url(&mut self, table: Table, window: &mut Window, cx: &mut Context<Self>) {
        if table == Table::Query {
            params::write_query(&mut self.request);
        } else if table != Table::Path {
            return;
        }
        let url = self.url_input();
        if url.read(cx).text() == self.request.url.as_str() {
            return;
        }
        url.update(cx, |state, cx| {
            state.set_value(self.request.url.clone(), window, cx)
        });
        cx.notify();
    }

    fn remove_row(&mut self, table: Table, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if table == Table::Form {
            self.body().form_data.remove(i);
        } else {
            let removed = self.pairs(table).remove(i);
            if table == Table::Path {
                self.request.url = params::change_path(&self.request.url, &removed.key, None);
            }
            self.sync_url(table, window, cx);
        }
        self.reset_rows(table);
        self.changed(cx);
    }

    fn add_row(&mut self, table: Table, window: &mut Window, cx: &mut Context<Self>) {
        let i = if table == Table::Form {
            let rows = &mut self.body().form_data;
            rows.push(BodyField {
                key: String::new(),
                value: String::new(),
                enabled: true,
                field_type: BodyFieldType::Text,
                file_path: None,
                content_type: None,
            });
            rows.len() - 1
        } else {
            let rows = self.pairs(table);
            rows.push(KeyValue {
                key: String::new(),
                value: String::new(),
                enabled: true,
            });
            rows.len() - 1
        };
        let key = self.bind(Field::Key(table, i), "Key", window, cx);
        key.update(cx, |state, cx| state.focus(window, cx));
        self.changed(cx);
    }

    fn choose_file(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose file".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.pop() else { return };
            let _ = this.update(cx, |this, cx| {
                let body = this.body();
                let path = Some(path.to_string_lossy().into_owned());
                match index {
                    Some(i) => {
                        let Some(field) = body.form_data.get_mut(i) else {
                            return;
                        };
                        field.file_path = path;
                    }
                    None => body.file.get_or_insert_default().path = path,
                }
                this.changed(cx);
            });
        })
        .detach();
    }

    pub(super) fn file_picker(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let body = self.body();
        let path = match index {
            Some(i) => body.form_data[i].file_path.as_deref(),
            None => body.file.as_ref().and_then(|f| f.path.as_deref()),
        };
        let filename = path
            .and_then(|path| std::path::Path::new(path).file_name()?.to_str())
            .unwrap_or("Choose file");
        let mut row = h_flex().flex_1().min_w_0().gap_1().child(
            div()
                .id("choose")
                .flex_1()
                .min_w_0()
                .px_1()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|d| d.bg(cx.theme().accent))
                .child(div().text_xs().truncate().child(filename.to_string()))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_file(index, cx))),
        );
        if path.is_some() {
            row = row.child(
                Button::new("clear")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .tooltip("Clear file")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let body = this.body();
                        match index {
                            Some(i) => body.form_data[i].file_path = None,
                            None => body.file.get_or_insert_default().path = None,
                        }
                        this.changed(cx);
                    })),
            );
        }
        let content = self.bind(Field::ContentType(index), "Content-Type", window, cx);
        row.child(div().flex_1().min_w_0().child(Input::new(&content).small()))
    }

    fn render_row(
        &mut self,
        table: Table,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (enabled, file) = if table == Table::Form {
            let field = &self.body().form_data[i];
            (field.enabled, field.field_type == BodyFieldType::File)
        } else {
            (self.pairs(table)[i].enabled, false)
        };
        let key = self.bind(Field::Key(table, i), "Key", window, cx);
        let mut row = h_flex()
            .id(("row", i))
            .w_full()
            .flex_none()
            .gap_1()
            .px_2()
            .py_0p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Checkbox::new("enabled")
                    .checked(enabled)
                    .tooltip("Enable row")
                    .on_click(cx.listener(move |this, enabled: &bool, window, cx| {
                        if table == Table::Form {
                            this.body().form_data[i].enabled = *enabled;
                        } else {
                            this.pairs(table)[i].enabled = *enabled;
                            this.sync_url(table, window, cx);
                        }
                        this.changed(cx);
                    })),
            )
            .child(
                div()
                    .w(gpui::relative(0.33))
                    .min_w_0()
                    .child(Input::new(&key).small().appearance(false)),
            );
        if table == Table::Form {
            row = row.child(
                Button::new("field-type")
                    .small()
                    .ghost()
                    .label(if file { "File" } else { "Text" })
                    .tooltip(if file {
                        "Switch to text"
                    } else {
                        "Switch to file"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let field = &mut this.body().form_data[i];
                        field.field_type = if file {
                            BodyFieldType::Text
                        } else {
                            BodyFieldType::File
                        };
                        field.file_path = None;
                        field.content_type = None;
                        field.value.clear();
                        this.fields.remove(&Field::Value(table, i));
                        this.fields.remove(&Field::ContentType(Some(i)));
                        this.changed(cx);
                    })),
            );
        }
        if file {
            row = row.child(self.file_picker(Some(i), window, cx));
        } else {
            let value = self.bind(Field::Value(table, i), "Value", window, cx);
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&value).small().appearance(false)),
            );
        }
        row.child(
            Button::new("remove")
                .xsmall()
                .ghost()
                .icon(IconName::Close)
                .tooltip("Remove row")
                .on_click(
                    cx.listener(move |this, _, window, cx| this.remove_row(table, i, window, cx)),
                ),
        )
    }

    pub(super) fn table(
        &mut self,
        table: Table,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (title, empty) = match table {
            Table::Path => (
                "Path parameters",
                "Add :name to the URL path to define a parameter.",
            ),
            Table::Query => (
                "Query parameters",
                "Add ?name=value to the URL or add a row.",
            ),
            Table::Headers => ("Headers", "No headers added."),
            Table::UrlEncoded => ("URL-encoded fields", "No fields added."),
            Table::Form => ("Form data", "No fields added."),
        };
        let count = if table == Table::Form {
            self.body().form_data.len()
        } else {
            self.pairs(table).len()
        };
        let mut section = v_flex().id(title).flex_none().gap_1().text_xs().child(
            h_flex()
                .h_6()
                .justify_between()
                .child(title)
                .when(table != Table::Path, |d| {
                    d.child(
                        Button::new("add")
                            .ghost()
                            .small()
                            .icon(IconName::Plus)
                            .label("Add row")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.add_row(table, window, cx)
                            })),
                    )
                }),
        );
        if count == 0 {
            section = section.child(
                div()
                    .py_2()
                    .text_color(cx.theme().muted_foreground)
                    .child(empty),
            );
        } else {
            let mut list = v_flex()
                .flex_none()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    h_flex()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .bg(cx.theme().muted)
                        .text_color(cx.theme().muted_foreground)
                        .child(div().w_4())
                        .child(div().pl_2().w(gpui::relative(0.33)).child("Key"))
                        .when(table == Table::Form, |d| {
                            d.child(div().w_12().child("Type"))
                        })
                        .child(div().pl_2().child("Value")),
                );
            for i in 0..count {
                list = list.child(self.render_row(table, i, window, cx));
            }
            section = section.child(list);
        }
        section
    }
}
