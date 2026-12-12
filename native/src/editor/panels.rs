use super::*;
use serde_json::{json, Value};

const AUTH: &[(Option<AuthType>, &str)] = &[
    (None, "Inherit from parent"),
    (Some(AuthType::NoAuth), "No auth"),
    (Some(AuthType::Bearer), "Bearer token"),
    (Some(AuthType::Basic), "Basic auth"),
    (Some(AuthType::ApiKey), "API key"),
];
const MODES: &[(BodyMode, &str)] = &[
    (BodyMode::None, "No body"),
    (BodyMode::Raw, "Raw"),
    (BodyMode::FormData, "Form data"),
    (BodyMode::UrlEncoded, "URL encoded"),
    (BodyMode::Graphql, "GraphQL"),
    (BodyMode::File, "Binary file"),
];

fn picker<T: Copy + Eq + 'static>(
    id: &'static str,
    current: T,
    options: &'static [(T, &'static str)],
    cx: &Context<Editor>,
    apply: fn(&mut Editor, T),
) -> impl IntoElement {
    let label = options
        .iter()
        .find(|(value, _)| *value == current)
        .map_or("Unsupported", |(_, label)| *label);
    let weak = cx.weak_entity();
    Button::new(id)
        .small()
        .label(label)
        .dropdown_caret(true)
        .dropdown_menu(move |mut menu, _, _| {
            for &(value, label) in options {
                let weak = weak.clone();
                menu = menu.item(
                    PopupMenuItem::new(label)
                        .checked(value == current)
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                apply(this, value);
                                this.changed(cx);
                            });
                        }),
                );
            }
            menu
        })
}

fn labeled(label: &'static str, input: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .flex_none()
        .gap_3()
        .child(
            div()
                .w_24()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(input))
}

impl Editor {
    pub(super) fn body(&mut self) -> &mut RequestBody {
        self.request.body.get_or_insert_with(|| RequestBody {
            mode: BodyMode::None,
            raw: String::new(),
            raw_language: Some("json".into()),
            form_data: vec![],
            urlencoded: vec![],
            graphql: None,
            file: None,
        })
    }

    fn set_auth(&mut self, auth_type: Option<AuthType>) {
        let Some(auth_type) = auth_type else {
            self.request.auth = None;
            self.fields.retain(|field, _| {
                !matches!(
                    field,
                    Field::Token
                        | Field::Username
                        | Field::Password
                        | Field::ApiKey
                        | Field::ApiValue
                )
            });
            return;
        };
        let auth = self.request.auth.get_or_insert(AuthConfig {
            auth_type,
            token: None,
            username: None,
            password: None,
            key: None,
            value: None,
            add_to: None,
        });
        auth.auth_type = auth_type;
        if auth_type == AuthType::ApiKey {
            auth.key.get_or_insert_with(|| "Authorization".into());
            auth.add_to.get_or_insert(ApiKeyLocation::Header);
        }
    }

    pub(super) fn auth_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.request.auth.as_ref().map(|auth| auth.auth_type);
        let mut panel = v_flex().max_w(px(672.)).gap_3().p_4().child(labeled(
            "Type",
            picker("auth", selected, AUTH, cx, Self::set_auth),
            cx,
        ));
        let fields: &[_] = match selected {
            None => {
                let parent = self
                    .preview
                    .as_ref()
                    .and_then(|p| p.inherited_auth.as_ref());
                let message = if let Some(auth) = parent {
                    let label = AUTH
                        .iter()
                        .find(|(kind, _)| *kind == Some(auth.auth_type))
                        .map_or("unsupported auth", |(_, name)| *name);
                    format!("Inherited {label}")
                } else {
                    "No parent auth is configured.".into()
                };
                panel = panel.child(labeled(
                    "",
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(message),
                    cx,
                ));
                &[]
            }
            Some(AuthType::NoAuth) => &[],
            Some(AuthType::Unsupported) => {
                panel = panel.child(div().text_xs().child(
                    "This imported auth type is unsupported. No authorization will be sent.",
                ));
                &[]
            }
            Some(AuthType::Bearer) => &[(Field::Token, "Token", "{{accessToken}}")],
            Some(AuthType::Basic) => &[
                (Field::Username, "Username", "Username"),
                (Field::Password, "Password", "Password"),
            ],
            Some(AuthType::ApiKey) => {
                let location = self
                    .request
                    .auth
                    .as_ref()
                    .and_then(|auth| auth.add_to)
                    .unwrap_or(ApiKeyLocation::Header);
                let picker = picker(
                    "location",
                    location,
                    &[
                        (ApiKeyLocation::Header, "Header"),
                        (ApiKeyLocation::Query, "Query param"),
                    ],
                    cx,
                    |this, location| {
                        if let Some(auth) = this.request.auth.as_mut() {
                            auth.add_to = Some(location)
                        }
                    },
                );
                panel = panel.child(labeled("Add to", picker, cx));
                &[
                    (Field::ApiKey, "Key", "Authorization"),
                    (Field::ApiValue, "Value", "Bearer {{token}}"),
                ]
            }
        };
        for &(field, label, hint) in fields {
            let input = self.bind(field, hint, window, cx);
            panel = panel.child(labeled(
                label,
                Input::new(&input)
                    .text_xs()
                    .when(field == Field::Password, |i| i.mask_toggle()),
                cx,
            ));
        }
        panel.overflow_y_scrollbar().into_any_element()
    }

    fn document(
        &mut self,
        field: Field,
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = self.bind(field, title, window, cx);
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .gap_1()
            .when(field != Field::Raw, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(title),
                )
            })
            .child(
                div().min_h_0().flex_1().child(
                    Input::new(&input)
                        .h_full()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_xs(),
                ),
            )
    }

    pub(super) fn body_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mode = self
            .request
            .body
            .as_ref()
            .map_or(BodyMode::None, |b| b.mode);
        let mut controls = h_flex().gap_2().flex_none().px_3().pt_2().child(picker(
            "body-mode",
            mode,
            MODES,
            cx,
            |this, mode| this.body().mode = mode,
        ));
        let content = match mode {
            BodyMode::None | BodyMode::Unsupported => div()
                .p_4()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(if mode == BodyMode::None {
                    "This request does not send a body."
                } else {
                    "Unsupported imported body type. No body will be sent."
                })
                .into_any_element(),
            BodyMode::Raw => {
                let language = match self.body().raw_language.as_deref() {
                    Some("json") => "json",
                    Some("xml") => "xml",
                    _ => "text",
                };
                controls = controls.child(picker(
                    "format",
                    language,
                    &[("json", "JSON"), ("text", "Text"), ("xml", "XML")],
                    cx,
                    |this, language| this.body().raw_language = Some(language.into()),
                ));
                self.document(Field::Raw, "Request body", window, cx)
                    .p_2()
                    .into_any_element()
            }
            BodyMode::Graphql => h_flex()
                .size_full()
                .gap_2()
                .p_3()
                .child(self.document(Field::Graphql, "GraphQL query", window, cx))
                .child(self.document(Field::GraphqlVariables, "Variables (JSON)", window, cx))
                .into_any_element(),
            BodyMode::FormData | BodyMode::UrlEncoded => {
                let table = if mode == BodyMode::FormData {
                    Table::Form
                } else {
                    Table::UrlEncoded
                };
                div()
                    .p_3()
                    .child(self.table(table, window, cx))
                    .overflow_y_scrollbar()
                    .into_any_element()
            }
            BodyMode::File => h_flex()
                .p_3()
                .child(self.file_picker(None, window, cx))
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .min_h_0()
            .child(controls)
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    pub(super) fn script_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        v_flex().p_3().gap_2().size_full()
            .child(div().text_xs().text_color(cx.theme().muted_foreground)
                .child("Pre-request scripts are stored only. Tests support Postman variable setters, including jsonData paths."))
            .child(h_flex().min_h_0().flex_1().gap_3()
                .child(self.document(Field::Before,"Pre-request",window,cx))
                .child(self.document(Field::After,"Tests",window,cx))).into_any_element()
    }
}

pub(super) fn script_text(script: Option<&Value>) -> String {
    match script.and_then(|s| s.get("exec")) {
        Some(Value::Array(lines)) => lines
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

pub(super) fn set_script(script: &mut Option<Value>, value: &str) {
    let mut object = script
        .take()
        .and_then(|s| match s {
            Value::Object(o) => Some(o),
            _ => None,
        })
        .unwrap_or_default();
    if value.is_empty() && object.keys().all(|k| k == "exec" || k == "type") {
        return;
    }
    object.entry("type").or_insert(json!("text/javascript"));
    object.insert(
        "exec".into(),
        value.split('\n').map(|s| Value::String(s.into())).collect(),
    );
    *script = Some(Value::Object(object));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editing_scripts_keeps_postman_metadata_and_line_boundaries() {
        let mut script = Some(json!({"id":"xyz","exec":["first","second"]}));
        assert_eq!(script_text(script.as_ref()), "first\nsecond");
        set_script(&mut script, "one\n\ntwo\n");
        assert_eq!(script_text(script.as_ref()), "one\n\ntwo\n");
        assert_eq!(script.unwrap()["id"], "xyz");
    }
}
