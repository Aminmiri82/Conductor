use super::*;
use crate::updater;

pub(super) fn theme(prefs: &Value, window: &mut Window, cx: &mut App) {
    let name = prefs["appTheme"].as_str().unwrap_or("softpro");
    let light = name == "light";
    Theme::change(
        if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        Some(window),
        cx,
    );
    let t = Theme::global_mut(cx);
    let (background, sidebar, panel, border, fg, dim, accent) = match name {
        "conductor" => (
            0x0e131b, 0x0a0f16, 0x141b25, 0x272e39, 0xdee3eb, 0x929bad, 0xffb454,
        ),
        "brutalist" => (
            0x0a0a0a, 0, 0x101010, 0x343434, 0xffffff, 0x9a9a9a, 0xfff09b,
        ),
        "light" => (
            0xffffff, 0xf6f6fb, 0xefeff6, 0xdedee7, 0x20202a, 0x636372, 0x6246c7,
        ),
        _ => (
            0x121016, 0x16131c, 0x1c1822, 0x302a37, 0xe8e8ea, 0x9b9ba2, 0xa78bfa,
        ),
    };
    let accent = prefs["accentColor"]
        .as_str()
        .and_then(|v| v.strip_prefix('#'))
        .filter(|v| v.len() == 6)
        .and_then(|v| u32::from_str_radix(v, 16).ok())
        .unwrap_or(accent);
    t.background = rgb(background).into();
    t.sidebar = rgb(sidebar).into();
    t.muted = rgb(panel).into();
    t.secondary = t.muted;
    t.popover = t.sidebar;
    t.foreground = rgb(fg).into();
    t.muted_foreground = rgb(dim).into();
    t.border = rgb(border).into();
    t.input = t.border;
    t.primary = rgb(accent).into();
    t.ring = t.primary;
    t.primary_foreground = if t.primary.l > 0.58 {
        rgb(0x16121d).into()
    } else {
        white()
    };
    t.primary_hover = t.primary.opacity(0.9);
    t.primary_active = t.primary.opacity(0.8);
    t.accent = t.primary.opacity(0.14);
    if name == "brutalist" {
        t.radius = px(0.);
        t.radius_lg = px(0.);
    }
}
impl Workspace {
    pub(super) fn updates(&mut self, install: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.updating {
            return;
        }
        if install && self.tabs.iter().any(|t| t.dirty || t.saving || t.sending) {
            self.update_status = "Save your work and finish pending requests first.".into();
            cx.notify();
            return;
        }
        let update = if install { self.update.take() } else { None };
        self.updating = true;
        self.update_status = if install {
            "Verifying installer…"
        } else {
            "Checking for updates…"
        }
        .into();
        cx.notify();
        let task = tokio::spawn(async move {
            if let Some(update) = update {
                Ok::<_, anyhow::Error>((None, updater::install(update).await?))
            } else {
                let update = updater::check().await?;
                let text = update
                    .as_ref()
                    .map(|u| format!("Version {}\n{}", u.version, u.notes))
                    .unwrap_or_else(|| "Conductor is up to date.".into());
                Ok((update, text))
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let r = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |this, cx| {
                this.updating = false;
                match r {
                    Ok((update, text)) => {
                        this.update = update;
                        this.update_status = text
                    }
                    Err(e) => this.update_status = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach()
    }
    pub(super) fn stats(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let key = self.catalog.active.clone();
        self.background(w,cx,move|s|{
            let counts=col::list_collection_stats(s)?;
            let profile=col::get_collection_profile(key.clone(),s)?;
            let selected=counts.iter().find(|c|c.id==key).ok_or_else(||anyhow::anyhow!("Collection no longer exists"))?;
            let methods=profile.methods.iter().map(|m|format!("{} {}",m.count,m.method)).collect::<Vec<_>>().join("   ");
            Ok(format!("{}\n{} requests   ·   {} folders   ·   {} environments\n{}\n{} collection variables   ·   {} templated URLs\nDeepest folder level {}\nLast edit  {}", selected.name,selected.request_count,selected.folder_count,selected.environment_count,methods,profile.collection_variable_count,profile.variable_url_count,profile.deepest_nesting,profile.last_edited_at.unwrap_or(profile.created_at)))
        },|this,summary,_,_|this.panel=navigation::Panel::Stats(summary));
    }
}
