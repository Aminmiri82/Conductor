use super::*;
use gpui::prelude::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Disableable, IconName, Sizable,
};
use navigation::{Panel, Pick};

fn button(
    label: impl Into<SharedString>,
    cx: &Context<Workspace>,
    f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> Button {
    let label = label.into();
    Button::new(label.clone())
        .small()
        .ghost()
        .label(label)
        .on_click(cx.listener(move |this, _, w, cx| f(this, w, cx)))
}
fn icon(
    id: &'static str,
    icon: IconName,
    cx: &Context<Workspace>,
    f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> Button {
    Button::new(id)
        .small()
        .ghost()
        .icon(icon)
        .tooltip(id)
        .on_click(cx.listener(move |this, _, w, cx| f(this, w, cx)))
}
fn method(name: &str, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    let color = match name {
        "GET" => {
            if dark {
                0x64d6ad
            } else {
                0x057955
            }
        }
        "POST" => {
            if dark {
                0xf6c376
            } else {
                0x91600c
            }
        }
        "DELETE" => {
            if dark {
                0xf98291
            } else {
                0xc52c46
            }
        }
        _ => {
            if dark {
                0x90bafa
            } else {
                0x295ab4
            }
        }
    };
    div()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(name.to_owned())
}
// Reuse the sidebar layout when only the active editor or viewer changes.
// Workspace notifications still invalidate the selection, rows and counts.
pub(super) struct Sidebar(WeakEntity<Workspace>);
impl Sidebar {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Entity<Self> {
        let workspace = cx.entity();
        cx.new(|cx| {
            cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
            Self(workspace.downgrade())
        })
    }
}
impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0
            .update(cx, |workspace, cx| workspace.sidebar_view(cx))
            .unwrap_or_else(|_| div())
    }
}
fn cached<V: Render>(view: &Entity<V>) -> AnyView {
    AnyView::from(view.clone()).cached(StyleRefinement::default().size_full())
}

impl Workspace {
    fn sidebar_view(&self, cx: &mut Context<Self>) -> Div {
        let name = self
            .collection()
            .map(|c| c.name.clone())
            .unwrap_or("Collections".into());
        let tree = uniform_list(
            "tree",
            self.rows.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let r = this.rows[index].clone();
                        let id = r.id.clone();
                        let target = r.clone();
                        let selected = if let Some(req) = &r.request {
                            this.tab().is_some_and(|t| t.id == *req)
                        } else {
                            this.folder.as_ref() == Some(&id)
                        };
                        h_flex()
                            .id(index)
                            .w_full()
                            .h(px(30.))
                            .pr_1()
                            .pl(px(8. + r.depth as f32 * 13.))
                            .gap_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().muted))
                            .when(selected, |s| s.bg(cx.theme().accent))
                            .child(if r.request.is_some() {
                                method(&r.method, cx).w(px(42.))
                            } else {
                                div().text_color(cx.theme().muted_foreground).child(
                                    if this.expanded.contains(&id) {
                                        "⌄  "
                                    } else {
                                        "›  "
                                    },
                                )
                            })
                            .child(div().flex_1().truncate().child(r.name.clone()))
                            .child(icon(
                                "Actions",
                                IconName::Ellipsis,
                                cx,
                                move |this, w, cx| {
                                    cx.stop_propagation();
                                    this.panel(Panel::Node(id.clone()), w, cx)
                                },
                            ))
                            .on_drag(r.clone(), |row, _, _, cx| cx.new(|_| row.clone()))
                            .drag_over::<navigation::Row>(|s, _, _, cx| {
                                s.bg(cx.theme().accent)
                                    .border_t_1()
                                    .border_color(cx.theme().primary)
                            })
                            .on_drop(cx.listener(move |this, source: &navigation::Row, w, cx| {
                                this.drop_row(source, Some(&target), w, cx)
                            }))
                            .on_click(
                                cx.listener(move |this, _, w, cx| {
                                    this.choose_row(r.clone(), w, cx)
                                }),
                            )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        v_flex()
            .size_full()
            .p_2()
            .gap_2()
            .bg(cx.theme().sidebar)
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .id("collections")
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .p_1()
                            .rounded_md()
                            .hover(|s| s.bg(cx.theme().accent))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .child("⌄")
                            .on_click(
                                cx.listener(|this, _, w, cx| this.panel(Panel::Collections, w, cx)),
                            ),
                    )
                    .child(icon(
                        "Collection options",
                        IconName::Ellipsis,
                        cx,
                        |this, w, cx| this.panel(Panel::Manage, w, cx),
                    )),
            )
            .child(Input::new(&self.search).small())
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .pl_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Requests")
                            .drag_over::<navigation::Row>(|s, _, _, cx| s.bg(cx.theme().accent))
                            .on_drop(cx.listener(|this, source: &navigation::Row, w, cx| {
                                this.drop_row(source, None, w, cx)
                            })),
                    )
                    .child(icon("New folder", IconName::Folder, cx, |this, w, cx| {
                        this.create(true, w, cx)
                    }))
                    .child(icon("New request", IconName::Plus, cx, |this, w, cx| {
                        this.create(false, w, cx)
                    })),
            )
            .child(div().flex_1().min_h_0().child(tree))
            .child(
                h_flex()
                    .justify_between()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_2()
                    .child(button("Import", cx, |this, w, cx| {
                        this.pick(Pick::Import, w, cx)
                    }))
                    .child(button("Variables", cx, |this, w, cx| {
                        this.show_variables(w, cx)
                    }))
                    .child(icon("Settings", IconName::Settings, cx, |this, w, cx| {
                        this.panel(Panel::Settings, w, cx)
                    })),
            )
    }
    fn content(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.tab() else {
            let empty = self.catalog.active.is_empty();
            return v_flex()
                .size_full()
                .justify_center()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if empty {
                            "Start a collection"
                        } else {
                            "Open a request"
                        }),
                )
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(if empty {
                            "Group related requests and their environments."
                        } else {
                            "Find a request in the sidebar or create one here."
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            button(
                                if empty {
                                    "New collection"
                                } else {
                                    "New request"
                                },
                                cx,
                                |this, w, cx| this.create(false, w, cx),
                            )
                            .primary(),
                        )
                        .child(
                            button("Import Postman", cx, |this, w, cx| {
                                this.pick(Pick::Import, w, cx)
                            })
                            .outline(),
                        )
                        .child(
                            button("Open repository", cx, |this, w, cx| {
                                this.pick(Pick::Open, w, cx)
                            })
                            .outline(),
                        ),
                )
                .into_any_element();
        };
        let response = if let Some(viewer) = &self.viewer {
            cached(viewer).into_any_element()
        } else {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child(if t.sending {
                    "Sending…"
                } else {
                    "Send a request to see the response"
                })
                .into_any_element()
        };
        let editor = resizable_panel()
            .size_range(px(182.)..px(2000.))
            .child(cached(&t.editor));
        let viewer = resizable_panel()
            .size_range(px(110.)..px(2000.))
            .child(response);
        if self.prefs["horizontal"] == true {
            h_resizable("side-by-side")
                .child(editor)
                .child(viewer)
                .into_any_element()
        } else {
            v_resizable("stacked")
                .child(editor)
                .child(viewer)
                .into_any_element()
        }
    }
    fn main_view(&self, cx: &mut Context<Self>) -> Div {
        let env = self
            .env()
            .and_then(|id| self.catalog.environments.iter().find(|e| e.id == id))
            .map(|e| e.name.clone())
            .unwrap_or_else(|| {
                if self.environment_unavailable() {
                    "Environment missing".into()
                } else {
                    "No environment".into()
                }
            });
        let tabs = h_flex()
            .id("tabs")
            .track_scroll(&self.tab_scroll)
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .children(self.tabs.iter().enumerate().map(|(i, t)| {
                let e = t.editor.read(cx);
                h_flex()
                    .id(("tab", i))
                    .h(px(38.))
                    .px_2()
                    .gap_2()
                    .max_w(px(200.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .border_r_1()
                    .border_color(cx.theme().border)
                    .when(self.active == Some(i), |s| {
                        s.bg(cx.theme().accent)
                            .border_b_2()
                            .border_color(cx.theme().primary)
                    })
                    .when(self.has_conflict(&t.id), |s| {
                        s.child(div().text_color(cx.theme().danger).child("!"))
                    })
                    .child(method(e.method(), cx))
                    .child(div().truncate().child(e.name().to_owned()))
                    .child(button(
                        if t.dirty { "●" } else { "×" },
                        cx,
                        move |this, w, cx| {
                            cx.stop_propagation();
                            this.close(i, false, w, cx)
                        },
                    ))
                    .on_drag(
                        drag::TabDrag(t.id.clone(), e.name().into()),
                        |tab, _, _, cx| cx.new(|_| tab.clone()),
                    )
                    .drag_over::<drag::TabDrag>(|s, _, _, cx| {
                        s.border_l_2().border_color(cx.theme().primary)
                    })
                    .on_drop(cx.listener(move |this, source: &drag::TabDrag, _, cx| {
                        this.drop_tab(source, i, cx)
                    }))
                    .on_click(cx.listener(move |this, _, w, cx| this.select(i, w, cx)))
            }));
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h(px(39.))
                    .pr_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(icon(
                        "Toggle sidebar",
                        IconName::PanelLeft,
                        cx,
                        |this, _, cx| {
                            this.sidebar = !this.sidebar;
                            cx.notify()
                        },
                    ))
                    .child(tabs)
                    .child(button(format!("{env}  ⌄"), cx, |this, w, cx| {
                        this.panel(Panel::Environments, w, cx)
                    }))
                    .child(icon(
                        "Response layout",
                        IconName::PanelRight,
                        cx,
                        |this, _, cx| {
                            this.prefs["horizontal"] = json!(this.prefs["horizontal"] != true);
                            this.persist(cx);
                            cx.notify()
                        },
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.content(cx)),
            )
    }
    fn dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut body = v_flex()
            .id("choices")
            .gap_2()
            .max_h(px(430.))
            .overflow_y_scroll();
        let mut confirm = None;
        let title = match &self.panel {
            Panel::None => return div().into_any_element(),
            Panel::Collections => {
                for c in &self.catalog.collections {
                    let id = c.id.clone();
                    body = body.child(div().id(SharedString::from(id.clone())).child(button(
                        c.name.clone(),
                        cx,
                        move |this, w, cx| {
                            this.panel = Panel::None;
                            this.reload(Some(id.clone()), w, cx);
                        },
                    )));
                }
                body = body
                    .child(
                        button("New collection", cx, |this, w, cx| {
                            this.panel(Panel::New, w, cx)
                        })
                        .outline(),
                    )
                    .child(button("Import Postman", cx, |this, w, cx| {
                        this.pick(Pick::Import, w, cx)
                    }))
                    .child(button("Open repository", cx, |this, w, cx| {
                        this.pick(Pick::Open, w, cx)
                    }))
                    .child(button("Create repository collection", cx, |this, w, cx| {
                        this.pick(Pick::Create, w, cx)
                    }));
                "Collections"
            }
            Panel::Environments => {
                for (id, name) in std::iter::once((None, "No environment".to_owned())).chain(
                    self.catalog
                        .environments
                        .iter()
                        .filter(|e| e.collection_id == self.catalog.active)
                        .map(|e| (Some(e.id.clone()), e.name.clone())),
                ) {
                    body = body.child(button(name, cx, move |this, _, cx| {
                        this.prefs["activeEnvironmentIds"][&this.catalog.active] = json!(id);
                        this.clear_previews(cx);
                        this.persist(cx);
                        this.panel = Panel::None;
                        this.resolve(cx);
                        cx.notify();
                    }));
                }
                body = body.child(
                    button("Manage variables", cx, |this, w, cx| {
                        this.show_variables(w, cx)
                    })
                    .outline(),
                );
                "Environment"
            }
            Panel::Manage => {
                body = body.child(button("New collection", cx, |this, w, cx| {
                    this.panel(Panel::New, w, cx)
                }));
                if let Some(c) = self.collection() {
                    body = body
                        .child(button("Collection details", cx, |this, w, cx| {
                            this.stats(w, cx)
                        }))
                        .child(button("Rename collection", cx, |this, w, cx| {
                            this.panel(Panel::Rename, w, cx)
                        }))
                        .child(button("Export Postman collection", cx, |this, w, cx| {
                            this.export(false, w, cx)
                        }))
                        .child(button(
                            "Export with environments (replaces matching files)",
                            cx,
                            |this, w, cx| this.export(true, w, cx),
                        ));
                    if let Some(repo) = &c.repository {
                        body = body
                            .child(repo.root.clone())
                            .children(repo.issue.clone())
                            .child(button("Refresh from disk", cx, |this, w, cx| {
                                this.panel = Panel::None;
                                this.refresh_repositories(w, cx)
                            }))
                            .child(button("Relink repository", cx, |this, w, cx| {
                                this.pick(Pick::Relink, w, cx)
                            }))
                            .child(button("Unlink and keep local copy", cx, |this, w, cx| {
                                let id = this.catalog.active.clone();
                                this.import(w, cx, move |s| {
                                    Ok(col::unlink_repository(id, None, s)?.0)
                                })
                            }));
                    } else {
                        body = body
                            .child(button("Link to repository…", cx, |this, w, cx| {
                                this.pick(Pick::Link, w, cx)
                            }))
                            .child(button("Copy to repository…", cx, |this, w, cx| {
                                this.pick(Pick::Copy, w, cx)
                            }));
                    }
                    body = body.child(
                        button("Delete collection…", cx, |this, w, cx| {
                            this.panel(Panel::DeleteCollection, w, cx)
                        })
                        .danger(),
                    );
                }
                "Collection options"
            }
            Panel::Node(id) => {
                if let Some(row) = self.rows.iter().find(|r| &r.id == id) {
                    let key = id.clone();
                    let key2 = id.clone();
                    let key3 = id.clone();
                    if let Some(req) = &row.request {
                        let req = req.clone();
                        body = body.child(button("Duplicate request", cx, move |this, w, cx| {
                            this.duplicate(req.clone(), w, cx)
                        }));
                    } else {
                        body = body.child(button("Rename folder", cx, move |this, w, cx| {
                            this.panel(Panel::RenameFolder(key.clone()), w, cx)
                        }));
                        for folder in [true, false] {
                            let key = id.clone();
                            body = body.child(button(
                                if folder {
                                    "New folder inside"
                                } else {
                                    "New request inside"
                                },
                                cx,
                                move |this, w, cx| {
                                    this.folder = Some(key.clone());
                                    this.create(folder, w, cx)
                                },
                            ));
                        }
                    }
                    body = body
                        .child(button("Move to…", cx, move |this, w, cx| {
                            this.panel(Panel::Move(key2.clone()), w, cx)
                        }))
                        .child(
                            button("Delete…", cx, move |this, w, cx| {
                                this.panel(Panel::Delete(key3.clone()), w, cx)
                            })
                            .danger(),
                        );
                }
                "Request tree"
            }
            Panel::Move(key) => {
                let mut all = vec![];
                navigation::flatten(&self.catalog.tree, 0, None, &mut all);
                for (parent, name) in std::iter::once((None, "Collection root".to_owned())).chain(
                    all.into_iter()
                        .filter(|r| r.request.is_none() && r.id != *key)
                        .map(|r| (Some(r.id), r.name)),
                ) {
                    let id = key.clone();
                    body = body.child(button(name, cx, move |this, w, cx| {
                        let input = MoveNodeInput {
                            node_id: id.clone(),
                            parent_id: parent.clone(),
                            position: i64::MAX,
                        };
                        this.mutate(w, cx, move |s| Ok(col::move_node(input, s)?))
                    }));
                }
                "Move to"
            }
            Panel::New => {
                confirm = Some("Create");
                "New collection"
            }
            Panel::Rename | Panel::RenameFolder(_) => {
                confirm = Some("Rename");
                "Rename"
            }
            Panel::Delete(_) | Panel::DeleteCollection => {
                body = body.child("This removes the selected item and everything inside it.");
                confirm = Some("Delete");
                "Delete permanently?"
            }
            Panel::Discard(_) => {
                confirm = Some("Discard");
                "Discard unsaved edits?"
            }
            Panel::Conflict(key) => {
                body = body.child(self.conflict_view(key, cx));
                "Request changed on disk"
            }
            Panel::Quit => {
                confirm = Some("Quit and discard");
                "Discard unsaved changes?"
            }
            Panel::Publish(..) => {
                body = body.child(self.publish_view(cx));
                confirm = Some("Publish");
                "Publish collection"
            }
            Panel::Shortcuts => {
                body=body.child("⌘ N     New request\n⌘ ⇧ N     New folder\n⌘ O     Find request\n⌘ D     Duplicate request\n⌘ S     Save\n⌘ ↵     Send\n⌘ L     Focus URL\n⌘ F     Find in response\n⌘ W     Close tab\n⌘ B     Toggle sidebar\n⌘ ,     Settings");
                "Keyboard shortcuts"
            }
            Panel::Stats(info) => {
                body = body.child(info.clone());
                "Collection details"
            }
            Panel::Settings => {
                body = body.child("Appearance");
                let mut themes = h_flex().gap_1();
                for mode in ["softpro", "conductor", "brutalist", "light"] {
                    themes = themes.child(
                        button(mode, cx, move |this, w, cx| {
                            this.prefs["appTheme"] = json!(mode);
                            this.prefs["accentColor"] = Value::Null;
                            settings::theme(&this.prefs, w, cx);
                            this.persist(cx);
                            cx.notify()
                        })
                        .when(
                            self.prefs["appTheme"].as_str().unwrap_or("softpro") == mode,
                            |b| b.primary(),
                        ),
                    );
                }
                let mut accents = h_flex().gap_2().child("Accent");
                for color in [0xa78bfa, 0xffb454, 0x7dd3fc, 0x86efac, 0xfb7185, 0xfff09b] {
                    accents = accents.child(
                        div()
                            .id(color as usize)
                            .size(px(20.))
                            .rounded_full()
                            .bg(rgb(color))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.prefs["accentColor"] = json!(format!("#{color:06x}"));
                                settings::theme(&this.prefs, w, cx);
                                this.persist(cx);
                                cx.notify()
                            })),
                    );
                }
                body = body.child(themes).child(accents).child("URL display");
                let mut modes = h_flex().gap_1();
                for mode in ["flat", "syntax", "chip", "hybrid"] {
                    modes = modes.child(
                        button(mode, cx, move |this, _, cx| {
                            for t in &this.tabs {
                                t.editor.update(cx, |e, cx| e.set_url_mode(mode, cx));
                            }
                            this.prefs["urlDisplayMode"] = json!(mode);
                            this.persist(cx);
                            cx.notify()
                        })
                        .when(
                            self.prefs["urlDisplayMode"].as_str().unwrap_or("chip") == mode,
                            |b| b.primary(),
                        ),
                    );
                }
                body = body
                    .child(modes)
                    .child(
                        button("Keyboard shortcuts", cx, |this, w, cx| {
                            this.panel(Panel::Shortcuts, w, cx)
                        })
                        .outline(),
                    )
                    .child(format!("Conductor {}  ·  GPUI", env!("CARGO_PKG_VERSION")))
                    .child(
                        button("Check for updates", cx, |this, w, cx| {
                            this.updates(false, w, cx)
                        })
                        .outline()
                        .disabled(self.updating),
                    )
                    .child(self.update_status.clone());
                if self.update.is_some() {
                    body = body.child(
                        button("Install update", cx, |this, w, cx| {
                            this.updates(true, w, cx)
                        })
                        .primary(),
                    );
                }
                "Settings"
            }
        };
        if let Some(input) = &self.prompt {
            body = body.child(Input::new(input));
        }
        let mut footer =
            h_flex()
                .gap_2()
                .justify_end()
                .child(button("Close", cx, |this, w, cx| {
                    this.panel(Panel::None, w, cx)
                }));
        if let Some(label) = confirm {
            footer = footer.child(
                button(label, cx, |this, w, cx| this.commit_panel(w, cx))
                    .primary()
                    .disabled(matches!(self.panel, Panel::Publish(..)) && !self.can_publish()),
            )
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(black().opacity(0.42))
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .w(px(420.))
                    .p_5()
                    .gap_4()
                    .rounded_lg()
                    .shadow_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(body)
                    .child(footer),
            )
            .into_any_element()
    }
}
impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = if let Some(v) = &self.variables {
            v.clone().into_any_element()
        } else if self.sidebar {
            h_resizable("workspace")
                .child(
                    resizable_panel()
                        .size(px(246.))
                        .size_range(px(200.)..px(540.))
                        .child(cached(&self.sidebar_view)),
                )
                .child(resizable_panel().child(self.main_view(cx)))
                .into_any_element()
        } else {
            self.main_view(cx).into_any_element()
        };
        let root = v_flex()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_size(px(13.))
            .child(div().flex_1().min_h_0().child(content));
        #[cfg(all(feature = "perf-harness", target_os = "macos"))]
        let root = root.child(bench::probe(self.loaded));
        root.when(!matches!(self.panel, Panel::None), |s| {
            s.child(self.dialog(cx))
        })
        .when_some(self.message.clone(), |s, m| {
            s.child(
                h_flex()
                    .bg(cx.theme().muted)
                    .px_3()
                    .py_1()
                    .child(div().flex_1().child(m))
                    .child(button("Dismiss", cx, |this, _, cx| {
                        this.message = None;
                        cx.notify()
                    })),
            )
        })
    }
}
