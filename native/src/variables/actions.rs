use super::*;
use anyhow::{anyhow, ensure, Result};

#[derive(Clone)]
pub(super) enum Form {
    Create { private: bool },
    Rename,
    Delete,
    Discard,
    CopyPrivate,
    CopyPublic,
    MakePrivate,
    ShareEnvironment,
    Require,
    Define(String),
    Edit { key: String, previous: String },
    Localize { key: String, previous: String },
    Publish(SharePreview),
}

#[derive(Clone)]
pub(super) enum Action {
    Close,
    Show(Form),
    Load(VariableTarget),
    Select(VariableTarget),
    Import(PathBuf),
    Move(VariableTarget, Box<VariableEntry>, bool),
    Duplicate(String),
    Preview {
        key: String,
        expected: String,
    },
    PublicValue(String),
    Submit {
        form: Form,
        text: String,
        values: BTreeMap<String, String>,
    },
}

pub(super) enum Outcome {
    Loaded(Loaded),
    Review(Form),
}

pub(super) struct Loaded {
    pub environments: Vec<EnvironmentSummary>,
    pub target: VariableTarget,
    pub entries: Vec<VariableEntry>,
    pub masks: BTreeMap<String, bool>,
    pub changed: bool,
    pub refresh: Option<RepositoryRefresh>,
}

impl Action {
    pub fn run(
        self,
        state: &AppState,
        target: VariableTarget,
        collection: Option<String>,
    ) -> Result<Outcome> {
        let collection_id = || {
            collection
                .clone()
                .ok_or_else(|| anyhow!("Choose a collection first."))
        };
        let environment = |environment_id| VariableTarget::Environment { environment_id };
        let environment_id = || match &target {
            VariableTarget::Environment { environment_id } => Ok(environment_id.clone()),
            _ => Err(anyhow!("Choose an environment first.")),
        };
        let mut refresh = None;
        let changed = matches!(
            &self,
            Self::Select(VariableTarget::Environment { .. })
                | Self::Import(_)
                | Self::Duplicate(_)
                | Self::Submit {
                    form: Form::Create { .. }
                        | Form::Rename
                        | Form::Delete
                        | Form::CopyPrivate
                        | Form::CopyPublic
                        | Form::MakePrivate
                        | Form::ShareEnvironment,
                    ..
                }
        );

        let target = match self {
            Self::Load(scope) | Self::Select(scope) => scope,
            Self::Move(destination, entry, masked) => {
                api::move_variable(target, destination.clone(), *entry, masked, state)?;
                destination
            }
            Self::Import(path) => {
                let name = path.file_name().map(|s| s.to_string_lossy().into_owned());
                environment(api::import_postman_environment(
                    collection_id()?,
                    std::fs::read_to_string(path)?,
                    name,
                    state,
                )?)
            }
            Self::Duplicate(id) => environment(api::duplicate_environment(
                DuplicateEnvironmentInput {
                    environment_id: id,
                    name: None,
                },
                state,
            )?),
            Self::Preview { key, expected } => {
                let preview = api::preview_variable_share(target, key, state)?;
                ensure!(
                    preview.value == expected,
                    "The value changed on disk. Reload and review it before sharing."
                );
                return Ok(Outcome::Review(Form::Publish(preview)));
            }
            Self::PublicValue(key) => {
                let previous = api::get_shared_variable(target, key.clone(), state)?;
                return Ok(Outcome::Review(Form::Edit { key, previous }));
            }
            Self::Submit { form, text, values } => match form {
                Form::Create { private } => {
                    let collection_id = collection_id()?;
                    environment(if private {
                        api::private_environment(
                            PrivateEnvironmentAction::Create {
                                collection_id,
                                name: text,
                            },
                            state,
                        )?
                    } else {
                        api::create_environment(
                            CreateEnvironmentInput {
                                collection_id,
                                name: text,
                            },
                            state,
                        )?
                    })
                }
                Form::Define(key) => {
                    let stored = api::list_variables(target.clone(), state)?;
                    ensure!(
                        !stored.iter().any(|entry| entry.key == key),
                        "This variable now exists. Reload the scope before editing it."
                    );
                    let entry = VariableEntry {
                        key,
                        value: text,
                        enabled: true,
                        sensitive: false,
                        origin: None,
                        presentation: None,
                        required_secret: None,
                    };
                    api::apply_variable_changes(
                        vec![VariableChange {
                            target: target.clone(),
                            upserts: vec![entry],
                            baseline: None,
                            deletes: vec![],
                        }],
                        state,
                    )?;
                    target
                }
                Form::Rename => {
                    api::rename_environment(
                        RenameEnvironmentInput {
                            environment_id: environment_id()?,
                            name: text,
                        },
                        state,
                    )?;
                    target
                }
                Form::Delete => {
                    api::delete_environment(environment_id()?, state)?;
                    VariableTarget::Collection {
                        collection_id: collection_id()?,
                    }
                }
                Form::CopyPublic => environment(api::duplicate_environment(
                    DuplicateEnvironmentInput {
                        environment_id: environment_id()?,
                        name: Some(text),
                    },
                    state,
                )?),
                Form::CopyPrivate => environment(api::private_environment(
                    PrivateEnvironmentAction::Copy {
                        environment_id: environment_id()?,
                        name: text,
                    },
                    state,
                )?),
                Form::MakePrivate => environment(api::private_environment(
                    PrivateEnvironmentAction::Move {
                        environment_id: environment_id()?,
                    },
                    state,
                )?),
                Form::ShareEnvironment => environment(api::private_environment(
                    PrivateEnvironmentAction::Share {
                        environment_id: environment_id()?,
                        name: text,
                        values,
                    },
                    state,
                )?),
                form => {
                    let (key, change) = match form {
                        Form::Require => (text, SharedVariableChange::RequiredSecret),
                        Form::Edit { key, previous } => (
                            key,
                            SharedVariableChange::Value {
                                previous,
                                value: text,
                            },
                        ),
                        Form::Localize { key, previous } => {
                            (key, SharedVariableChange::MakePrivate { previous })
                        }
                        Form::Publish(preview) => (
                            preview.key.clone(),
                            SharedVariableChange::MakeShared { preview },
                        ),
                        _ => unreachable!(),
                    };
                    refresh = Some(api::save_shared_variable(
                        target.clone(),
                        key,
                        change,
                        state,
                    )?);
                    target
                }
            },
            Self::Close | Self::Show(_) => unreachable!("handled on the UI thread"),
        };
        let mut environments = api::list_environments(state)?;
        environments.retain(|e| Some(&e.collection_id) == collection.as_ref());
        let target = if let VariableTarget::Environment { environment_id } = &target {
            if environments.iter().any(|e| e.id == *environment_id) {
                target
            } else {
                VariableTarget::Collection {
                    collection_id: collection_id()?,
                }
            }
        } else {
            target
        };
        let entries = api::list_variables(target.clone(), state)?;
        let masks = get_workspace_state(target.mask_key(), state)?
            .map(|json| serde_json::from_value(json.0))
            .transpose()?
            .unwrap_or_default();
        Ok(Outcome::Loaded(Loaded {
            environments,
            target,
            entries,
            masks,
            changed,
            refresh,
        }))
    }
}
