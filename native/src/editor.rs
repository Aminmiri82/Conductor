mod panels;
mod params;
mod rows;

use conductor_lib::commands::models::*;
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Div, Entity, EventEmitter, Focusable,
    PathPromptOptions, Subscription, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    scroll::ScrollableElement,
    tooltip::Tooltip,
    v_flex, ActiveTheme, Disableable, IconName, Sizable,
};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub enum EditorEvent {
    Changed,
    TabLabel,
    Panel(&'static str),
    Send,
    Save,
    CopyCurl(bool),
    Variables,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Params,
    Headers,
    Auth,
    Body,
    Scripts,
}

const PANELS: &[(Panel, &str, &str)] = &[
    (Panel::Params, "Params", "params"),
    (Panel::Headers, "Headers", "headers"),
    (Panel::Auth, "Auth", "auth"),
    (Panel::Body, "Body", "body"),
    (Panel::Scripts, "Scripts", "scripts"),
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Table {
    Path,
    Query,
    Headers,
    Form,
    UrlEncoded,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Name,
    Url,
    Key(Table, usize),
    Value(Table, usize),
    Token,
    Username,
    Password,
    ApiKey,
    ApiValue,
    Raw,
    Graphql,
    GraphqlVariables,
    ContentType(Option<usize>),
    Before,
    After,
}

const LARGE_BODY_BYTES: usize = 128 * 1024;

struct Binding {
    input: Entity<InputState>,
    _subscription: Subscription,
}

pub struct Editor {
    request: RequestDetail,
    panel: Panel,
    fields: HashMap<Field, Binding>,
    sending: bool,
    preview: Option<ResolvedRequestPreview>,
    url_mode: String,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Editor {
    pub fn new(mut request: RequestDetail, window: &mut Window, cx: &mut Context<Self>) -> Self {
        params::load(&mut request);
        let mut editor = Self {
            request,
            panel: Panel::Params,
            fields: HashMap::new(),
            sending: false,
            preview: None,
            url_mode: "chip".into(),
        };
        editor.bind(Field::Name, "Request name", window, cx);
        editor.bind(Field::Url, "Enter a URL", window, cx);
        editor
    }

    pub fn restore_panel(&mut self, value: &str) {
        self.panel = PANELS
            .iter()
            .find(|(_, _, key)| *key == value)
            .map_or(Panel::Params, |(panel, _, _)| *panel);
    }

    pub fn name(&self) -> &str {
        &self.request.name
    }
    pub fn variable_keys(&self) -> Vec<String> {
        self.preview
            .as_ref()
            .map(|preview| {
                preview
                    .unresolved_variables
                    .iter()
                    .chain(preview.variable_values.keys())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn method(&self) -> &str {
        &self.request.method
    }
    pub fn url_input(&self) -> Entity<InputState> {
        self.fields[&Field::Url].input.clone()
    }

    pub fn focus_url(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.url_input()
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    pub fn set_url_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        if self.url_mode != mode {
            mode.clone_into(&mut self.url_mode);
            cx.notify();
        }
    }

    #[cfg(any(feature = "agent", feature = "perf-harness"))]
    pub fn focus_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<InputState>> {
        if self.request.body.as_ref()?.mode != BodyMode::Raw {
            return None;
        }
        self.panel = Panel::Body;
        let input = self.bind(Field::Raw, "Request body", window, cx);
        input.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        Some(input)
    }

    #[cfg(any(feature = "agent", feature = "perf-harness"))]
    pub fn set_url(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.url_input()
            .update(cx, |state, cx| state.set_value(url.clone(), window, cx));
        self.edit_url(url, cx);
    }

    pub fn clear_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview.take().is_some() {
            cx.notify();
        }
    }

    pub fn set_preview(&mut self, preview: ResolvedRequestPreview, cx: &mut Context<Self>) {
        self.preview = Some(preview);
        cx.notify();
    }

    pub fn set_sending(&mut self, sending: bool, cx: &mut Context<Self>) {
        self.sending = sending;
        cx.notify();
    }

    pub fn revision(&self) -> Option<&str> {
        self.request.repository_revision.as_deref()
    }

    pub fn replace_request(
        &mut self,
        mut detail: RequestDetail,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        params::load(&mut detail);
        self.request = detail;
        self.clear_preview(cx);
        self.fields.clear();
        self.bind(Field::Name, "Request name", window, cx);
        self.bind(Field::Url, "Enter a URL", window, cx);
        cx.notify();
    }

    pub fn set_revision(&mut self, revision: Option<String>) {
        self.request.repository_revision = revision;
    }

    /// Multiline bodies live in GPUI's rope after first opening the Body panel.
    /// Flatten them only when another part of the app needs a snapshot.
    pub fn detail(&self, cx: &App) -> RequestDetail {
        let mut detail = self.request.clone();
        if let Some(body) = detail.body.as_mut() {
            if let Some(field) = self.fields.get(&Field::Raw) {
                body.raw = field.input.read(cx).text().to_string();
            }
            if let Some(graphql) = body.graphql.as_mut() {
                if let Some(field) = self.fields.get(&Field::Graphql) {
                    graphql.query = field.input.read(cx).text().to_string();
                }
                if let Some(field) = self.fields.get(&Field::GraphqlVariables) {
                    graphql.variables = field.input.read(cx).text().to_string();
                }
            }
        }
        detail
    }

    fn edit_url(&mut self, url: String, cx: &mut Context<Self>) {
        let (path, query) = params::edit_url(&mut self.request, url);
        if path || query {
            self.fields.retain(|field, binding| {
                let (table, i) = match *field {
                    Field::Key(table, i) | Field::Value(table, i) => (table, i),
                    _ => return true,
                };
                let rows = match table {
                    Table::Path if path => &self.request.path_params,
                    Table::Query if query => &self.request.query,
                    _ => return true,
                };
                rows.get(i).is_some_and(|row| {
                    let text = if matches!(field, Field::Key(..)) {
                        &row.key
                    } else {
                        &row.value
                    };
                    binding.input.read(cx).text() == text.as_str()
                })
            });
            cx.notify();
        }
        cx.emit(EditorEvent::Changed);
    }

    fn changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        cx.emit(EditorEvent::Changed);
    }

    fn bind(
        &mut self,
        field: Field,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(binding) = self.fields.get(&field) {
            return binding.input.clone();
        }
        let value = self.initial_value(field);
        let multiline = matches!(
            field,
            Field::Raw | Field::Graphql | Field::GraphqlVariables | Field::Before | Field::After
        );
        let input = cx.new(|cx| {
            let state = InputState::new(window, cx)
                .masked(field == Field::Password)
                .multi_line(multiline)
                .placeholder(placeholder);
            // Width changes would otherwise rewrap an entire large document.
            let state = if multiline && value.len() >= LARGE_BODY_BYTES {
                state.soft_wrap(false)
            } else {
                state
            };
            state.default_value(value)
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, input, event, window, cx| match event {
                InputEvent::Change => {
                    if !matches!(field, Field::Raw | Field::Graphql | Field::GraphqlVariables) {
                        let value = input.read(cx).text().to_string();
                        if field == Field::Url {
                            this.edit_url(value, cx);
                            return;
                        }
                        if let Field::Key(Table::Path, i) = field {
                            if !params::rename_path(&mut this.request, i, value) {
                                return;
                            }
                            this.sync_url(Table::Path, window, cx);
                        } else {
                            this.update_field(field, value, window, cx);
                        }
                    }
                    cx.emit(EditorEvent::Changed);
                }
                InputEvent::Blur | InputEvent::Focus if field == Field::Url => cx.notify(),
                InputEvent::Blur => {
                    if let Field::Key(Table::Path, i) = field {
                        let key = &this.request.path_params[i].key;
                        if input.read(cx).text() != key.as_str() {
                            input.update(cx, |field, cx| field.set_value(key.clone(), window, cx));
                        }
                    }
                }
                _ => {}
            },
        );
        self.fields.insert(
            field,
            Binding {
                input: input.clone(),
                _subscription: subscription,
            },
        );
        input
    }

    fn initial_value(&mut self, field: Field) -> String {
        use Field::*;
        let auth = self.request.auth.as_ref();
        match field {
            Name => self.request.name.clone(),
            Url => self.request.url.clone(),
            Token => auth.and_then(|a| a.token.clone()).unwrap_or_default(),
            Username => auth.and_then(|a| a.username.clone()).unwrap_or_default(),
            Password => auth.and_then(|a| a.password.clone()).unwrap_or_default(),
            ApiKey => auth.and_then(|a| a.key.clone()).unwrap_or_default(),
            ApiValue => auth.and_then(|a| a.value.clone()).unwrap_or_default(),
            Key(Table::Form, i) => self.body().form_data[i].key.clone(),
            Value(Table::Form, i) => self.body().form_data[i].value.clone(),
            Key(table, i) => self.pairs(table)[i].key.clone(),
            Value(table, i) => self.pairs(table)[i].value.clone(),
            ContentType(None) => self
                .body()
                .file
                .as_ref()
                .and_then(|f| f.content_type.clone())
                .unwrap_or_default(),
            ContentType(Some(i)) => self.body().form_data[i]
                .content_type
                .clone()
                .unwrap_or_default(),
            Raw => std::mem::take(&mut self.body().raw),
            Graphql => std::mem::take(&mut self.body().graphql.get_or_insert_default().query),
            GraphqlVariables => {
                std::mem::take(&mut self.body().graphql.get_or_insert_default().variables)
            }
            Before => panels::script_text(self.request.pre_request_script.as_ref()),
            After => panels::script_text(self.request.test_script.as_ref()),
        }
    }

    fn update_field(
        &mut self,
        field: Field,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use Field::*;
        match field {
            Name => {
                self.request.name = value;
                cx.emit(EditorEvent::TabLabel);
            }
            Key(Table::Form, i) => self.body().form_data[i].key = value,
            Value(Table::Form, i) => self.body().form_data[i].value = value,
            Key(table, i) | Value(table, i) => {
                if matches!(field, Key(..)) {
                    self.pairs(table)[i].key = value;
                } else {
                    self.pairs(table)[i].value = value;
                }
                self.sync_url(table, window, cx);
            }
            Token | Username | Password | ApiKey | ApiValue => {
                if let Some(auth) = self.request.auth.as_mut() {
                    let target = match field {
                        Token => &mut auth.token,
                        Username => &mut auth.username,
                        Password => &mut auth.password,
                        ApiKey => &mut auth.key,
                        ApiValue => &mut auth.value,
                        _ => unreachable!(),
                    };
                    *target = Some(value);
                }
            }
            ContentType(slot) => {
                let content = (!value.is_empty()).then_some(value);
                if let Some(i) = slot {
                    self.body().form_data[i].content_type = content;
                } else {
                    self.body().file.get_or_insert_default().content_type = content;
                }
            }
            Before => panels::set_script(&mut self.request.pre_request_script, &value),
            After => panels::set_script(&mut self.request.test_script, &value),
            Url | Raw | Graphql | GraphqlVariables => unreachable!(),
        }
    }

    fn url_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let url = self.url_input();
        let mono = cx.theme().mono_font_family.clone();
        if self.url_mode == "flat"
            || url.focus_handle(cx).is_focused(window)
            || !self.request.url.contains("{{")
        {
            return Input::new(&url)
                .font_family(mono)
                .text_xs()
                .into_any_element();
        }
        let mut row = h_flex()
            .id("url-display")
            .w_full()
            .h_8()
            .px_2()
            .overflow_hidden()
            .bg(cx.theme().muted)
            .border_1()
            .border_color(cx.theme().border)
            .rounded_md()
            .font_family(mono)
            .text_xs()
            .whitespace_nowrap()
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| this.focus_url(window, cx)));
        for (i, (before, token)) in params::template_parts(&self.request.url).enumerate() {
            row = row.child(before.to_owned());
            if token.is_empty() {
                break;
            }
            let key = token[2..token.len() - 2].trim();
            let unresolved = self
                .preview
                .as_ref()
                .is_some_and(|p| p.unresolved_variables.iter().any(|name| name == key));
            let value = match self
                .preview
                .as_ref()
                .and_then(|p| p.variable_values.get(key))
            {
                Some(Some(value)) if value.is_empty() => "(empty)",
                Some(Some(value)) => value,
                Some(None) => "Secret",
                None if unresolved => "Undefined",
                None => "Value unavailable",
            };
            let tip = format!("{key} = {value}");
            let chip = matches!(self.url_mode.as_str(), "chip" | "chips");
            row = row.child(
                div()
                    .id(("variable", i))
                    .flex_none()
                    .rounded_sm()
                    .text_color(if unresolved {
                        cx.theme().warning
                    } else {
                        cx.theme().primary
                    })
                    .when(chip, |d| d.px_1().mx(px(1.)).bg(cx.theme().accent))
                    .when(self.url_mode == "hybrid", |d| {
                        d.hover(|d| d.bg(cx.theme().accent))
                    })
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(if chip {
                        key.to_owned()
                    } else {
                        format!("{{{{{key}}}}}")
                    }),
            );
        }
        row.into_any_element()
    }

    fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let weak = cx.weak_entity();
        let method = self.request.method.clone();
        let method_picker = Button::new("method")
            .label(method.clone())
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                for verb in [
                    "GET", "POST", "PUT", "PATCH", "DELETE", "QUERY", "HEAD", "OPTIONS",
                ] {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(verb).checked(verb == method).on_click(
                        move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.request.method = verb.into();
                                cx.emit(EditorEvent::TabLabel);
                                this.changed(cx);
                            });
                        },
                    ));
                }
                menu
            });
        let weak = cx.weak_entity();
        let copy = Button::new("send-more")
            .primary()
            .icon(IconName::ChevronDown)
            .tooltip("Copy as cURL")
            .dropdown_menu(move |mut menu, _, _| {
                for (label, secrets) in [
                    ("Copy as cURL with placeholders", false),
                    ("Copy as cURL including secrets", true),
                ] {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |_, cx| cx.emit(EditorEvent::CopyCurl(secrets)));
                    }));
                }
                menu
            });
        let endpoint = h_flex()
            .flex_1()
            .min_w_0()
            .flex_basis(px(440.))
            .gap_1()
            .child(method_picker)
            .child(div().flex_1().min_w_0().child(self.url_bar(window, cx)))
            .child(
                Button::new("save")
                    .ghost()
                    .label("Save")
                    .tooltip("Save request")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Save))),
            )
            .child(
                Button::new("send")
                    .primary()
                    .label(if self.sending { "Sending…" } else { "Send" })
                    .disabled(self.sending)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Send))),
            )
            .child(copy);
        // Keep the entire endpoint together on a second row in narrow panes.
        h_flex()
            .px_3()
            .py_2()
            .gap_1()
            .flex_none()
            .flex_wrap()
            .child(
                div()
                    .flex_basis(px(144.))
                    .flex_grow(0.25)
                    .min_w_0()
                    .max_w(px(280.))
                    .child(Input::new(&self.fields[&Field::Name].input).appearance(false)),
            )
            .child(endpoint)
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tabs = h_flex()
            .id("editor-tabs")
            .overflow_x_scroll()
            .gap_1()
            .px_3()
            .flex_none()
            .border_b_1()
            .border_color(cx.theme().border);
        for &(panel, label, key) in PANELS {
            let selected = self.panel == panel;
            tabs = tabs.child(
                div()
                    .id(label)
                    .flex_none()
                    .px_2()
                    .py_1p5()
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if selected {
                        cx.theme().primary
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(if selected {
                        cx.theme().foreground
                    } else {
                        cx.theme().muted_foreground
                    })
                    .hover(|d| d.text_color(cx.theme().foreground))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.panel != panel {
                            this.panel = panel;
                            cx.emit(EditorEvent::Panel(key));
                            cx.notify();
                        }
                    })),
            );
        }
        tabs = tabs.child(
            Button::new("variables")
                .ghost()
                .small()
                .label("Variables")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Variables))),
        );
        let mut view = v_flex()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .text_sm()
            .child(self.toolbar(window, cx));
        if let Some(preview) = self
            .preview
            .as_ref()
            .filter(|p| !p.unresolved_variables.is_empty())
        {
            let missing = preview.unresolved_variables.join(", ");
            view = view.child(
                h_flex()
                    .flex_none()
                    .px_4()
                    .gap_2()
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(format!("Unresolved variables: {missing}")),
                    )
                    .child(
                        Button::new("setup")
                            .small()
                            .ghost()
                            .label("Set up values")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Variables))),
                    ),
            );
        } else if self.request.repository_revision.is_some() {
            view = view.child(div().flex_none().px_4().text_xs().text_color(cx.theme().muted_foreground)
                .child("Request changes are public in this repository. Use variables for private values."));
        }
        let panel = match self.panel {
            Panel::Params => v_flex()
                .gap_3()
                .p_3()
                .child(self.table(Table::Path, window, cx))
                .child(self.table(Table::Query, window, cx))
                .overflow_y_scrollbar()
                .into_any_element(),
            Panel::Headers => div()
                .p_3()
                .child(self.table(Table::Headers, window, cx))
                .overflow_y_scrollbar()
                .into_any_element(),
            Panel::Auth => self.auth_panel(window, cx),
            Panel::Body => self.body_panel(window, cx),
            Panel::Scripts => self.script_panel(window, cx),
        };
        view.child(tabs)
            .child(div().flex_1().min_h_0().overflow_hidden().child(panel))
    }
}
