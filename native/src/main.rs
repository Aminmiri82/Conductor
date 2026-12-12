#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod editor;
mod updater;
mod variables;
mod viewer;
mod workspace;

use conductor_lib::AppState;
use gpui::*;
use gpui_component::Root;
use std::sync::Arc;
use workspace::Workspace;

fn main() -> anyhow::Result<()> {
    let dir = conductor_lib::data_dir()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let _guard = runtime.enter();
    let state = Arc::new(AppState::open(&dir)?);
    let title = if cfg!(feature = "agent") {
        "Conductor Agent — isolated data"
    } else if cfg!(feature = "perf-harness") {
        "Conductor Perf — isolated data"
    } else {
        "Conductor"
    };
    gpui_platform::application()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            let bounds = Bounds::centered(
                None,
                if cfg!(feature = "perf-harness") {
                    size(px(850.), px(625.))
                } else {
                    size(px(1200.), px(800.))
                },
                cx,
            );
            cx.open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some(title.into()),
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(760.), px(535.))),
                    ..Default::default()
                },
                |window, cx| {
                    let workspace = cx.new(|cx| Workspace::new(state, window, cx));
                    workspace::install(&workspace, window, cx);
                    cx.new(|cx| Root::new(workspace, window, cx))
                },
            )
            .expect("open Conductor window");
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            cx.activate(true);
        });
    Ok(())
}
