//! Review only names and destinations. Values stay in the repository writer,
//! which checks the revision and the same credential approvals on publish.
use super::{navigation::Panel, *};
use gpui_component::{button::*, checkbox::Checkbox, h_flex, v_flex, Selectable, Sizable};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq)]
enum Visibility {
    Private,
    Required,
    Public,
}

fn set_visibility(scope: &mut RepositoryPublishScope, key: &str, choice: Visibility) {
    if scope.private_environment || !scope.enabled_keys.contains(key) {
        return;
    }
    scope.secret_keys.remove(key);
    scope.shared_keys.remove(key);
    match choice {
        Visibility::Private => {}
        Visibility::Required => {
            scope.secret_keys.insert(key.to_owned());
        }
        Visibility::Public => {
            scope.shared_keys.insert(key.to_owned());
        }
    }
    scope.confirmed_credentials = false;
}

fn set_environment_public(scope: &mut RepositoryPublishScope, public: bool) {
    scope.private_environment = !public;
    scope.shared_keys.clear();
    scope.secret_keys.clear();
    scope.confirmed_credentials = false;
}

fn approved(scope: &RepositoryPublishScope) -> bool {
    scope.confirmed_credentials || scope.credential_keys.is_disjoint(&scope.shared_keys)
}

#[derive(Default)]
struct Summary {
    paths: Vec<String>,
    public: usize,
    private: usize,
    required: usize,
}

impl Summary {
    fn include(&mut self, scope: &RepositoryPublishScope) {
        let private = scope
            .enabled_keys
            .iter()
            .chain(&scope.disabled_keys)
            .chain(&scope.secret_keys)
            .filter(|key| !scope.shared_keys.contains(*key))
            .collect::<BTreeSet<_>>()
            .len();
        self.private += private;
        self.public += scope.shared_keys.len();
        self.required += scope.secret_keys.len();
        if !scope.private_environment {
            self.paths.push(scope.path.clone());
        }
        if scope.private_environment || private > 0 {
            self.paths.push(format!(
                "{}.local.json",
                scope.path.trim_end_matches(".json")
            ));
        }
    }
}

impl Workspace {
    pub(super) fn can_publish(&self) -> bool {
        match &self.panel {
            Panel::Publish(_, _, scopes) => scopes.iter().all(approved),
            _ => true,
        }
    }

    fn edit_scope(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut RepositoryPublishScope),
    ) {
        if let Panel::Publish(_, _, scopes) = &mut self.panel {
            if let Some(scope) = scopes.get_mut(index) {
                edit(scope);
                cx.notify();
            }
        }
    }

    fn review_scope(
        &self,
        index: usize,
        scope: &RepositoryPublishScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let mut header = h_flex().gap_1().child(
            div()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .child(if scope.environment_id.is_some() {
                    scope.name.clone()
                } else {
                    "Collection".into()
                }),
        );
        if scope.environment_id.is_some() {
            header = header.child(
                Checkbox::new("share-env")
                    .label("Public environment")
                    .checked(!scope.private_environment)
                    .on_click(cx.listener(move |this, public, _, cx| {
                        this.edit_scope(index, cx, |scope| set_environment_public(scope, *public));
                    })),
            );
        }

        let mut panel = v_flex()
            .id(("scope", index))
            .gap_2()
            .py_2()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(header);
        if scope.private_environment {
            return panel
                .child(
                    div()
                        .text_color(muted)
                        .child("The name and all values stay private."),
                )
                .into_any_element();
        }
        if scope.enabled_keys.is_empty()
            && scope.disabled_keys.is_empty()
            && scope.secret_keys.is_empty()
        {
            panel = panel.child(div().text_color(muted).child("No variables"));
        }
        for (row, key) in scope.enabled_keys.iter().enumerate() {
            let visibility = if scope.shared_keys.contains(key) {
                Visibility::Public
            } else if scope.secret_keys.contains(key) {
                Visibility::Required
            } else {
                Visibility::Private
            };
            let mut line = h_flex()
                .id(("variable", row))
                .gap_1()
                .child(div().flex_1().min_w_0().child(key.clone()));
            for (choice, label) in [
                (Visibility::Private, "Private"),
                (Visibility::Required, "Required"),
                (Visibility::Public, "Public"),
            ] {
                let key = key.clone();
                line = line.child(
                    Button::new(label)
                        .xsmall()
                        .ghost()
                        .label(label)
                        .selected(visibility == choice)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_scope(index, cx, |scope| set_visibility(scope, &key, choice));
                        })),
                );
            }
            panel = panel.child(line);
        }
        for key in scope.secret_keys.difference(&scope.enabled_keys) {
            panel = panel.child(format!("{key} · Private · Required"));
        }
        for key in &scope.disabled_keys {
            panel = panel.child(
                div()
                    .text_color(muted)
                    .child(format!("{key} · Private · Disabled")),
            );
        }
        let credentials: Vec<_> = scope
            .credential_keys
            .intersection(&scope.shared_keys)
            .map(String::as_str)
            .collect();
        if !credentials.is_empty() {
            panel = panel.child(
                v_flex()
                    .border_1()
                    .rounded_md()
                    .border_color(cx.theme().danger)
                    .p_2()
                    .gap_1()
                    .child(format!(
                        "Public credentials in {}\n{}",
                        scope.path,
                        credentials.join(", ")
                    ))
                    .child(
                        Checkbox::new("allow-credentials")
                            .checked(scope.confirmed_credentials)
                            .label("I confirm these values can be public, even if masked.")
                            .on_click(cx.listener(move |this, checked, _, cx| {
                                this.edit_scope(index, cx, |scope| {
                                    scope.confirmed_credentials = *checked
                                });
                            })),
                    ),
            );
        }
        panel.into_any_element()
    }

    pub(super) fn publish_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Panel::Publish(root, copy, scopes) = &self.panel else {
            return div().into_any_element();
        };
        let muted = cx.theme().muted_foreground;
        let mut mode = h_flex().gap_1();
        for (value, label) in [(false, "Link this collection"), (true, "Link a copy")] {
            mode = mode.child(
                Button::new(label)
                    .small()
                    .ghost()
                    .label(label)
                    .selected(*copy == value)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Panel::Publish(_, copy, _) = &mut this.panel {
                            *copy = value;
                            cx.notify();
                        }
                    })),
            );
        }
        let mut body=v_flex().gap_2().text_xs().flex_shrink_0().w_full()
            .child(div().text_color(muted).child(format!("{root}/.conductor")))
            .child(mode)
            .child(if *copy {"Your original collection stays unchanged."} else {"Future edits to this collection will update repository files."})
            .child("Requests are public. Review URLs, bodies, scripts and custom headers for secrets before committing.")
            .child(div().text_color(muted).child("Public values are readable by anyone with repository access. Private values stay in ignored files. Required publishes the key with a blank placeholder. Recognized credentials are private by default."));
        let mut summary = Summary::default();
        for (index, scope) in scopes.iter().enumerate() {
            summary.include(scope);
            if scope.environment_id.is_some()
                || !scope.enabled_keys.is_empty()
                || !scope.disabled_keys.is_empty()
                || !scope.secret_keys.is_empty()
            {
                body = body.child(self.review_scope(index, scope, cx));
            }
        }
        body.child(format!(
            "{} variable files · {} public · {} private · {} required",
            summary.paths.len(),
            summary.public,
            summary.private,
            summary.required
        ))
        .child(div().text_color(muted).child(summary.paths.join("\n")))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        approved, set_environment_public, set_visibility, BTreeSet, RepositoryPublishScope,
        Summary, Visibility,
    };

    fn environment() -> RepositoryPublishScope {
        RepositoryPublishScope {
            environment_id: Some("environment".into()),
            name: "Local".into(),
            shared_keys: BTreeSet::new(),
            secret_keys: BTreeSet::new(),
            path: "variables/environments/local.json".into(),
            private_environment: true,
            enabled_keys: ["token".into(), "api".into()].into(),
            disabled_keys: ["disabled".into()].into(),
            credential_keys: ["token".into()].into(),
            confirmed_credentials: false,
            revision: "1".into(),
        }
    }

    #[test]
    fn changing_what_will_be_public_invalidates_credential_consent() {
        let mut scope = environment();
        set_environment_public(&mut scope, true);
        set_visibility(&mut scope, "token", Visibility::Public);
        assert!(!approved(&scope));
        scope.confirmed_credentials = true;
        assert!(approved(&scope));
        set_visibility(&mut scope, "api", Visibility::Public);
        assert!(!approved(&scope));
        set_visibility(&mut scope, "token", Visibility::Required);
        assert!(approved(&scope));
        assert!(scope.secret_keys.contains("token"));
        assert!(!scope.shared_keys.contains("token"));
    }

    #[test]
    fn making_an_environment_private_clears_publication_choices_and_only_lists_the_local_file() {
        let mut scope = environment();
        set_environment_public(&mut scope, true);
        set_visibility(&mut scope, "api", Visibility::Public);
        set_visibility(&mut scope, "token", Visibility::Required);
        set_environment_public(&mut scope, false);
        let mut summary = Summary::default();
        summary.include(&scope);
        assert_eq!(summary.paths, ["variables/environments/local.local.json"]);
        assert_eq!(
            (summary.public, summary.private, summary.required),
            (0, 3, 0)
        );
        set_environment_public(&mut scope, true);
        assert!(scope.shared_keys.is_empty());
        assert!(scope.secret_keys.is_empty());
    }
}
