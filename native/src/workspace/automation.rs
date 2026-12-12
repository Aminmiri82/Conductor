//! Test builds only. One authenticated JSON line per command. The UI task
//! sleeps on a channel so idle runs have no polling loop.
use super::*;
use anyhow::{bail, ensure};
use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::oneshot,
};

#[derive(Deserialize)]
struct Command {
    token: String,
    action: String,
    #[serde(default)]
    value: String,
}
type Envelope = (Command, oneshot::Sender<Value>);
pub fn start(view: &Entity<Workspace>, w: &mut Window, cx: &mut App) -> anyhow::Result<()> {
    let token = std::env::var("CONDUCTOR_TOKEN")?;
    ensure!(token.len() >= 16, "Missing launcher token");
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let listener = TcpListener::from_std(listener)?;
    let (sender, commands) = async_channel::bounded::<Envelope>(16);
    let weak = view.downgrade();
    w.spawn(cx, async move |cx| {
        while let Ok((cmd, reply)) = commands.recv().await {
            let result = weak
                .update_in(cx, |this, w, cx| {
                    this.control(&cmd.action, &cmd.value, w, cx)
                })
                .and_then(|r| r);
            let _ = reply.send(match result {
                Ok(data) => json!({"ok":true,"data":data}),
                Err(e) => json!({"ok":false,"error":e.to_string()}),
            });
        }
    })
    .detach();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut line = String::new();
            let read = async {
                BufReader::new((&mut stream).take(1024 * 1024))
                    .read_line(&mut line)
                    .await
            };
            if !matches!(
                tokio::time::timeout(Duration::from_secs(3), read).await,
                Ok(Ok(_))
            ) {
                continue;
            }
            let Ok(cmd) = serde_json::from_str::<Command>(&line) else {
                continue;
            };
            if cmd.token != token {
                continue;
            }
            let (send, recv) = oneshot::channel();
            if sender.send((cmd, send)).await.is_err() {
                break;
            }
            if let Ok(value) = recv.await {
                let _ = stream.write_all(format!("{value}\n").as_bytes()).await;
            }
        }
    });
    std::fs::write(conductor_lib::data_dir()?.join("port"), port.to_string())?;
    Ok(())
}
impl Workspace {
    fn control(
        &mut self,
        action: &str,
        value: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<Value> {
        use navigation::Panel;
        let inspection = matches!(action, "snapshot" | "perf_startup" | "perf_checkpoint");
        if !inspection && !matches!(self.panel, Panel::None) {
            ensure!(
                matches!(action, "dismiss" | "discard"),
                "dismiss the current dialog first"
            );
        }
        if !inspection && self.variables.is_some() {
            ensure!(
                matches!(action, "variables" | "dismiss"),
                "close variables first"
            );
        }
        match action {
            "dismiss" => self.panel(Panel::None, w, cx),
            "discard" => {
                ensure!(
                    matches!(self.panel, Panel::Discard(_)),
                    "no pending request discard"
                );
                self.commit_panel(w, cx);
            }
            #[cfg(feature = "perf-harness")]
            "quit" => {
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
            }
            "snapshot" => {
                let t = self.tab();
                return Ok(json!({
                    "dialog":match self.panel {
                        Panel::None => None, Panel::Discard(_) => Some("discard"),
                        Panel::Settings => Some("settings"), Panel::Quit => Some("quit"),
                        Panel::Conflict(_) => Some("conflict"), _ => Some("other"),
                    },
                    "variables":self.variables.is_some(),
                    "pid":std::process::id(),"loaded":self.loaded,"collection":self.collection().map(|c|&c.name).unwrap_or(&String::new()),
                    "tabs":self.tabs.len(),"active":t.map(|t|t.editor.read(cx).name()),"dirty":t.is_some_and(|t|t.dirty),
                    "saving":t.is_some_and(|t|t.saving),"status":t.and_then(|t|t.response.as_ref()).map(|r|r.status_code),
                    "sending":t.is_some_and(|t|t.sending),"ready":self.viewer.as_ref().is_some_and(|v|v.read(cx).ready()),
                    "error":self.message,"rows":self.rows.len()
                }));
            }
            "import" => {
                let path = value.to_owned();
                self.import(w, cx, move |s| Ok(col::import_postman_collection(path, s)?))
            }
            "open" => {
                fn find(nodes: &[CollectionNode], name: &str) -> Option<String> {
                    nodes.iter().find_map(|n| match &n.kind {
                        CollectionNodeKind::Request { request_id, .. }
                            if n.name == name || request_id == name =>
                        {
                            Some(request_id.clone())
                        }
                        CollectionNodeKind::Folder { children } => find(children, name),
                        _ => None,
                    })
                }
                let id = find(&self.catalog.tree, value)
                    .ok_or_else(|| anyhow::anyhow!("unknown request"))?;
                self.open(id, w, cx);
            }
            "send" | "save" | "close" | "focus_url" | "focus_body" | "set_url" => {
                let Some(i) = self.active else {
                    bail!("no active request")
                };
                let editor = self.tabs[i].editor.clone();
                match action {
                    "send" => self.send(w, cx),
                    "save" => self.save(w, cx),
                    "close" => self.close(i, false, w, cx),
                    "focus_url" => editor.update(cx, |e, cx| e.focus_url(w, cx)),
                    "focus_body" => ensure!(
                        editor.update(cx, |e, cx| e.focus_body(w, cx)).is_some(),
                        "not a raw body"
                    ),
                    _ => editor.update(cx, |e, cx| e.set_url(value.to_string(), w, cx)),
                }
            }
            "variables" => self.show_variables(w, cx),
            "settings" => self.panel(navigation::Panel::Settings, w, cx),
            "new" => self.create(false, w, cx),
            "find" => {
                if let Some(v) = &self.viewer {
                    v.update(cx, |v, cx| v.find(w, cx))
                }
            }
            #[cfg(all(feature = "perf-harness", target_os = "macos"))]
            _ => return bench::command(self, action, value, w, cx),
            #[cfg(not(all(feature = "perf-harness", target_os = "macos")))]
            _ => bail!("unknown action"),
        }
        Ok(Value::Null)
    }
}
