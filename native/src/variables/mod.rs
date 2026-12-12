//! Global, collection and environment variables. File and SQLite operations
//! are serialized per editor, including a flush before navigation or sharing.
use conductor_lib::{
    commands::{collections::RepositoryRefresh, models::*, variables as api, workspace_state::*},
    AppState,
};
use gpui::*;
use gpui_component::{
    button::*,
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    ActiveTheme, Disableable, IconName, Sizable,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

mod actions;
mod render;

use actions::{Action, Form, Loaded, Outcome};

pub enum VariableEvent {
    Close,
    Changed(Option<String>),
    Refresh(RepositoryRefresh),
}
impl EventEmitter<VariableEvent> for Variables {}

struct Fields {
    key: Entity<InputState>,
    value: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

struct Row {
    entry: VariableEntry,
    fields: Option<Fields>,
    masked: bool,
}

impl Row {
    fn snapshot(&self, cx: &App) -> VariableEntry {
        let mut entry = self.entry.clone();
        if let Some(fields) = &self.fields {
            let key = fields.key.read(cx).value();
            if key.as_str() != entry.key {
                entry.key = key.trim().to_owned();
            }
            entry.value = fields.value.read(cx).value().to_string();
        }
        entry
    }
}

pub struct Variables {
    state: Arc<AppState>,
    collection: Option<CollectionSummary>,
    active: Option<String>,
    request_keys: Vec<String>,
    environments: Vec<EnvironmentSummary>,
    target: VariableTarget,
    baseline: Vec<VariableEntry>,
    rows: Vec<Row>,
    masks: BTreeMap<String, bool>,
    mask_write: Option<tokio::task::JoinHandle<bool>>,
    scroll: UniformListScrollHandle,
    form: Option<Form>,
    input: Option<Entity<InputState>>,
    approved: bool,
    selected: BTreeMap<String, String>,
    dirty: bool,
    saving: bool,
    busy: bool,
    saved: bool,
    pending: Option<Action>,
    debounce: Option<Task<()>>,
    error: Option<String>,
}

impl Variables {
    pub fn new(
        state: Arc<AppState>,
        collection: Option<CollectionSummary>,
        environment_id: Option<String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let target = match (&collection, &environment_id) {
            (Some(_), Some(id)) => VariableTarget::Environment {
                environment_id: id.clone(),
            },
            (Some(c), None) => VariableTarget::Collection {
                collection_id: c.id.clone(),
            },
            (None, _) => VariableTarget::Global,
        };
        let mut this = Self {
            state,
            collection,
            active: environment_id,
            request_keys: vec![],
            target,
            environments: vec![],
            baseline: vec![],
            rows: vec![],
            masks: BTreeMap::new(),
            mask_write: None,
            scroll: Default::default(),
            form: None,
            input: None,
            approved: false,
            selected: BTreeMap::new(),
            dirty: false,
            saving: false,
            busy: false,
            saved: false,
            pending: None,
            debounce: None,
            error: None,
        };
        this.execute(Action::Load(this.target.clone()), cx);
        this
    }

    pub fn with_request_keys(mut self, keys: Vec<String>) -> Self {
        self.request_keys = keys;
        self
    }

    pub fn has_pending_edits(&self) -> bool {
        self.dirty
            || self.saving
            || self
                .mask_write
                .as_ref()
                .is_some_and(|task| !task.is_finished())
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.execute(Action::Close, cx);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.form.is_some() || self.has_pending_edits() || self.busy {
            // Keep the user's form intact. Its revision check runs on submit.
            return;
        }
        self.execute(Action::Load(self.target.clone()), cx);
    }

    fn environment(&self) -> Option<&EnvironmentSummary> {
        let VariableTarget::Environment { environment_id } = &self.target else {
            return None;
        };
        self.environments.iter().find(|e| e.id == *environment_id)
    }

    fn linked(&self) -> bool {
        !matches!(self.target, VariableTarget::Global)
            && self
                .collection
                .as_ref()
                .is_some_and(|c| c.repository.is_some())
    }

    fn private(&self) -> bool {
        self.environment()
            .is_some_and(|env| env.private_file.is_some())
    }

    fn show_form(&mut self, form: Option<Form>, cx: &mut Context<Self>) {
        self.input = None;
        self.form = form;
        self.selected.clear();
        self.approved = false;
        self.error = None;
        cx.notify();
    }

    fn loaded(&mut self, data: Loaded, cx: &mut Context<Self>) {
        self.show_form(None, cx);
        self.target = data.target;
        self.environments = data.environments;
        self.masks = data.masks;
        self.rows = data
            .entries
            .iter()
            .map(|entry| Row {
                masked: self
                    .masks
                    .get(&entry.key)
                    .copied()
                    .unwrap_or(entry.sensitive || entry.required_secret == Some(true)),
                entry: entry.clone(),
                fields: None,
            })
            .collect();
        self.baseline = data.entries;
        self.scroll = Default::default();
        self.saved = false;
        self.dirty = false;
        if let VariableTarget::Environment { environment_id } = &self.target {
            self.active = Some(environment_id.clone());
        } else if !self
            .environments
            .iter()
            .any(|e| Some(&e.id) == self.active.as_ref())
        {
            self.active = None;
        }
        if let Some(refresh) = data.refresh {
            cx.emit(VariableEvent::Refresh(refresh));
        } else if data.changed {
            cx.emit(VariableEvent::Changed(self.active.clone()));
        }
    }

    fn fields(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> &Fields {
        let row = &mut self.rows[index];
        row.fields.get_or_insert_with(|| {
            let key = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Name")
                    .default_value(row.entry.key.clone())
            });
            let missing = row.entry.origin == Some(VariableOrigin::MissingSecret);
            let value = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(if missing {
                        "Enter required secret"
                    } else {
                        "Value"
                    })
                    .masked(row.masked)
                    .default_value(row.entry.value.clone())
            });
            let _subscriptions = [&key, &value].map(|input| {
                cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.edited(cx);
                    }
                })
            });
            Fields {
                key,
                value,
                _subscriptions,
            }
        })
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        let redraw = !self.dirty || self.error.is_some();
        self.dirty = true;
        self.error = None;
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.debounce = None;
                if !this.saving && !this.busy {
                    this.save(cx);
                }
            });
        }));
        if redraw {
            cx.notify();
        }
    }

    fn execute(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy || self.saving || self.dirty {
            self.pending = Some(action);
            if !self.busy && !self.saving {
                self.save(cx);
            }
            return;
        }
        // Closing the pane immediately refreshes the editor's variable
        // previews. A mask toggle must reach storage before that read.
        if let Some(write) = self.mask_write.take() {
            self.busy = true;
            self.pending = Some(action);
            cx.notify();
            cx.spawn(async move |this, cx| {
                let success = matches!(write.await, Ok(true));
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    if !success {
                        this.error = Some("Could not save visibility preferences. Previews will use the previously saved settings.".into());
                        this.pending = None;
                    }
                    this.resume(cx);
                });
            }).detach();
            return;
        }
        match action {
            Action::Close => return cx.emit(VariableEvent::Close),
            Action::Show(form) => return self.show_form(Some(form), cx),
            _ => {}
        }
        self.error = None;
        self.busy = true;
        cx.notify();
        let state = self.state.clone();
        let target = self.target.clone();
        let collection = self.collection.as_ref().map(|c| c.id.clone());
        let task = tokio::task::spawn_blocking(move || action.run(&state, target, collection));
        cx.spawn(async move |this, cx| {
            let outcome = task
                .await
                .map_err(anyhow::Error::from)
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match outcome {
                    Ok(Outcome::Loaded(data)) => this.loaded(data, cx),
                    Ok(Outcome::Review(form)) => this.show_form(Some(form), cx),
                    Err(error) => {
                        this.error = Some(error.to_string());
                        this.pending = None;
                    }
                }
                this.resume(cx);
            });
        })
        .detach();
    }

    fn resume(&mut self, cx: &mut Context<Self>) {
        if let Some(action) = self.pending.take() {
            self.execute(action, cx);
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.busy {
            return;
        }
        self.debounce.take();
        self.error = None;
        let mut entries = self.rows.iter().map(|r| r.snapshot(cx)).collect::<Vec<_>>();
        let change = match diff(self.target.clone(), &self.baseline, &mut entries) {
            Ok(change) => change,
            Err(error) => {
                self.error = Some(error);
                self.pending = None;
                return cx.notify();
            }
        };
        self.dirty = false;
        if change.upserts.is_empty() && change.deletes.is_empty() {
            return self.resume(cx);
        }
        self.saving = true;
        cx.notify();
        let state = self.state.clone();
        let task = tokio::task::spawn_blocking(move || {
            let target = change.target.clone();
            let changed = api::apply_variable_changes(vec![change], &state)?;
            let reload =
                changed && reconcile_metadata(&mut entries, api::list_variables(target, &state)?);
            Ok::<_, anyhow::Error>((entries, reload))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok((entries, reload)) => {
                        if !this.dirty {
                            for (row, entry) in this.rows.iter_mut().zip(&entries) {
                                row.entry = entry.clone();
                            }
                            if reload && this.pending.is_none() {
                                this.pending = Some(Action::Load(this.target.clone()));
                            }
                        }
                        this.baseline = entries.into_iter().filter(|e| !e.key.is_empty()).collect();
                        this.saved = true;
                        if this.dirty && this.debounce.is_none() {
                            this.save(cx);
                        }
                    }
                    Err(error) => {
                        this.dirty = true;
                        this.error = Some(error.to_string());
                        this.pending = None;
                    }
                }
                this.resume(cx);
            });
        })
        .detach();
    }
}

/// A first local edit changes a row's origin and available actions. Keep
/// its editor and caret unless another writer actually changed the contents.
fn reconcile_metadata(entries: &mut [VariableEntry], stored: Vec<VariableEntry>) -> bool {
    let mut stored: HashMap<_, _> = stored
        .into_iter()
        .map(|row| (row.key.clone(), row))
        .collect();
    for entry in entries.iter_mut().filter(|row| !row.key.is_empty()) {
        let Some(updated) = stored.remove(&entry.key) else {
            return true;
        };
        if entry.value != updated.value || entry.enabled != updated.enabled {
            return true;
        }
        *entry = updated;
    }
    !stored.is_empty()
}

fn diff(
    target: VariableTarget,
    baseline: &[VariableEntry],
    rows: &mut [VariableEntry],
) -> Result<VariableChange, String> {
    let before: HashMap<_, _> = baseline
        .iter()
        .map(|entry| (entry.key.as_str(), entry))
        .collect();
    let mut keys = HashSet::new();
    let mut upserts = vec![];
    let mut prior = vec![];
    for entry in rows {
        if entry.key.is_empty() {
            if !entry.value.is_empty() {
                return Err("Enter a name for each value before saving.".into());
            }
            continue;
        }
        if !keys.insert(entry.key.as_str()) {
            return Err(format!(
                "“{}” is used twice. Give each variable a unique name.",
                entry.key
            ));
        }
        let old = before.get(entry.key.as_str());
        if entry.origin == Some(VariableOrigin::MissingSecret)
            && !entry.value.is_empty()
            && old.is_some_and(|old| old.value.is_empty())
        {
            entry.enabled = true;
        }
        if old.is_none_or(|old| entry.value != old.value || entry.enabled != old.enabled) {
            if let Some(old) = old {
                prior.push((*old).clone());
            }
            upserts.push(entry.clone());
        }
    }
    let deletes = baseline
        .iter()
        .filter(|entry| !keys.contains(entry.key.as_str()))
        .map(|entry| entry.key.clone())
        .collect();
    Ok(VariableChange {
        target,
        upserts,
        baseline: Some(prior),
        deletes,
    })
}

#[cfg(test)]
mod tests {
    use super::{diff, reconcile_metadata, VariableEntry, VariableOrigin, VariableTarget};

    fn entry(key: &str, value: &str) -> VariableEntry {
        VariableEntry {
            key: key.into(),
            value: value.into(),
            enabled: true,
            sensitive: false,
            origin: None,
            presentation: None,
            required_secret: None,
        }
    }

    #[test]
    fn overriding_a_public_value_updates_actions_without_replacing_the_focused_editor() {
        let mut row = entry("host", "localhost");
        row.origin = Some(VariableOrigin::Shared);
        let mut current = [row.clone()];
        row.origin = Some(VariableOrigin::Local);
        assert!(!reconcile_metadata(&mut current, vec![row.clone()]));
        assert_eq!(current[0].origin, Some(VariableOrigin::Local));
        row.value = "another editor".into();
        assert!(reconcile_metadata(&mut current, vec![row]));
    }

    #[test]
    fn autosave_does_not_overwrite_an_unedited_token_after_a_script_rotates_it() {
        let baseline = [entry("token", "old"), entry("url", "local")];
        let mut edited = [entry("token", "old"), entry("host", "local"), entry("", "")];
        let change = diff(VariableTarget::Global, &baseline, &mut edited).unwrap();
        assert_eq!(change.deletes, ["url"]);
        assert_eq!(change.upserts.len(), 1);
        assert_eq!(change.upserts[0].key, "host");
        assert_eq!(change.upserts[0].value, "local");
    }

    #[test]
    fn duplicate_names_and_unnamed_values_block_autosave() {
        assert!(diff(
            VariableTarget::Global,
            &[],
            &mut [entry("key", "1"), entry("key", "2")]
        )
        .is_err());
        assert!(diff(
            VariableTarget::Global,
            &[],
            &mut [entry("", "still typing")]
        )
        .is_err());
    }

    #[test]
    fn supplying_a_missing_secret_enables_it_for_the_next_send() {
        let mut missing = entry("token", "");
        missing.origin = Some(VariableOrigin::MissingSecret);
        missing.enabled = false;
        let mut edited = missing.clone();
        edited.value = "token value".into();
        let change = diff(VariableTarget::Global, &[missing], &mut [edited]).unwrap();
        assert!(change.upserts[0].enabled);
    }
}
