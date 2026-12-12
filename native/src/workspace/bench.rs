//! macOS-only instrumentation for the isolated performance build.
//! The Node runner drives the same workspace commands as the agent. Only
//! keystrokes, frame timing, and OS counters need to run inside the process.
use super::*;
use anyhow::{anyhow, bail, ensure, Result};
use async_channel::Sender;
use conductor_lib::alloc_counter;
use std::time::Instant;

#[derive(Default)]
struct Bench {
    startup_ms: Option<Result<f64>>,
    frame: Option<Sender<Frame>>,
    painted: bool,
    step: Option<Step>,
    step_result: Option<Value>,
    typing: Option<Result<Value>>,
    job_done: bool,
}
impl Global for Bench {}

struct Frame {
    tick: Instant,
    submitted: Instant,
}

struct Step {
    started: Instant,
    last: Instant,
    longest: Duration,
    finishing: bool,
}

impl Step {
    fn tick(&mut self, now: Instant) {
        self.longest = self.longest.max(now.duration_since(self.last));
        self.last = now;
    }
}

pub(super) fn install(_: &Entity<Workspace>, _: &mut Window, cx: &mut App) {
    cx.set_global(Bench::default());
}

pub(super) fn probe(loaded: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            let bench = cx.global_mut::<Bench>();
            bench.painted = true;
            let startup = loaded && bench.startup_ms.is_none();
            let finishing = bench.step.as_ref().is_some_and(|s| s.finishing);
            if !startup && !finishing {
                return;
            }
            // Foreground tasks run after the draw/present callback returns.
            // This measures submission to the GPU, not display scanout.
            window
                .spawn(cx, async move |cx| {
                    let now = Instant::now();
                    let _ = cx.update(|_, cx| {
                        let bench = cx.global_mut::<Bench>();
                        if startup && bench.startup_ms.is_none() {
                            bench.startup_ms = Some(process().map(|(ms, _)| ms));
                        }
                        if finishing {
                            if let Some(mut step) = bench.step.take() {
                                step.tick(now);
                                bench.step_result = Some(json!({
                                    "stepMs": ms(now.duration_since(step.started)),
                                    "longest-frame": ms(step.longest)
                                }));
                            }
                        }
                    });
                })
                .detach();
        },
    )
    .absolute()
    .size_0()
}

fn track_frames(w: &Window) {
    w.on_next_frame(|w, cx| {
        let tick = Instant::now();
        // A scene can be drawn before the display tick. Only acknowledge
        // input after GPUI's presentation callback returns, even on a tick
        // which reuses a prepared scene and never calls paint.
        if let Some(frame) = cx.global_mut::<Bench>().frame.take() {
            w.spawn(cx, async move |cx| {
                let submitted = Instant::now();
                let _ = cx.update(|_, cx| {
                    let bench = cx.global_mut::<Bench>();
                    if bench.painted {
                        let _ = frame.try_send(Frame { tick, submitted });
                    } else {
                        bench.frame = Some(frame);
                    }
                });
            })
            .detach();
        }
        if let Some(step) = &mut cx.global_mut::<Bench>().step {
            step.tick(tick);
            track_frames(w);
        }
    });
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

// Mach ticks include process launch before main(), unlike an Instant read
// from the workspace constructor. The kernel reports physical footprint using
// the same counter as Activity Monitor and the former WebKit harness.
#[repr(C)]
#[derive(Default)]
struct Timebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

fn process() -> Result<(f64, Value)> {
    let pid = std::process::id() as i32;
    let mut time = Timebase::default();
    // SAFETY: libSystem fills the two u32 fields of a mach_timebase_info.
    ensure!(
        unsafe { mach_timebase_info(&mut time) } == 0 && time.denom != 0,
        "could not read Mach timebase"
    );
    // SAFETY: all fields are integers. libproc writes an rusage_info_v4 for this flavor.
    let mut usage: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let status =
        unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, (&raw mut usage).cast()) };
    if status != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let ns = |ticks: u64| (ticks as u128 * time.numer as u128 / time.denom as u128) as u64;
    // SAFETY: reads the monotonic hardware clock.
    let now = unsafe { mach_absolute_time() };
    ensure!(
        usage.ri_proc_start_abstime > 0 && now >= usage.ri_proc_start_abstime,
        "invalid process start time"
    );
    Ok((
        ns(now - usage.ri_proc_start_abstime) as f64 / 1e6,
        json!({
            "pid":pid,"name":"conductor","footprint":usage.ri_phys_footprint,
            "cpuNs":ns(usage.ri_user_time+usage.ri_system_time),
            "wakeups":usage.ri_pkg_idle_wkups+usage.ri_interrupt_wkups,
        }),
    ))
}

async fn type_text(
    text: &str,
    input: Entity<InputState>,
    cx: &mut AsyncWindowContext,
) -> Result<Value> {
    ensure!(!text.is_empty(), "no keystrokes");
    // The input handler is installed during paint.
    let (send, ready) = async_channel::bounded(1);
    cx.update(|w, cx| {
        let bench = cx.global_mut::<Bench>();
        bench.frame = Some(send);
        bench.painted = false;
        w.refresh();
    })?;
    ready.recv().await?;
    let mut samples = Vec::new();
    let mut dispatch = Vec::new();
    let mut wait = Vec::new();
    let mut render = Vec::new();
    for ch in text.chars() {
        let (send, drawn) = async_channel::bounded(1);
        let started = cx.update(|w, cx| -> Result<_> {
            ensure!(
                input.focus_handle(cx).is_focused(w),
                "typing target lost focus"
            );
            let key = Keystroke {
                key: ch.to_string(),
                key_char: Some(ch.to_string()),
                ..Default::default()
            };
            let bench = cx.global_mut::<Bench>();
            bench.frame = Some(send);
            bench.painted = false;
            let start = Instant::now();
            ensure!(
                w.dispatch_keystroke(key, cx),
                "the input did not accept a keystroke"
            );
            Ok(start)
        })??;
        let dispatched = Instant::now();
        let frame = drawn.recv().await?;
        // GPUI calls on_next_frame before drawing, so the interval to the tick
        // includes any scene preparation done between input and presentation.
        let tick = frame.tick.max(dispatched);
        dispatch.push(ms(dispatched.duration_since(started)));
        wait.push(ms(tick.duration_since(dispatched)));
        render.push(ms(frame.submitted.duration_since(tick)));
        samples.push(ms(frame.submitted.duration_since(started)));
        // Keep the 50 ms input-to-input cadence used by the WebKit harness.
        // Sleeping a fixed duration *after* submission phase-locks the next
        // keystroke to the display refresh and biases every sample.
        cx.background_executor()
            .timer(Duration::from_millis(50).saturating_sub(started.elapsed()))
            .await;
    }
    ensure!(
        input.read_with(cx, |field, _| field.value().contains(text)),
        "typed text did not stay in the field"
    );
    for series in [&mut samples, &mut dispatch, &mut wait, &mut render] {
        series.sort_by(f64::total_cmp);
    }
    let half = samples.len() / 2;
    let tail = samples.len() * 95 / 100;
    Ok(json!({
        "keystroke-p50":samples[half],
        "keystroke-p95":samples[tail],
        "keystroke-max":samples.last(),
        "dispatch-p50":dispatch[half],
        "dispatch-p95":dispatch[tail],
        "frame-wait-p50":wait[half],
        "frame-wait-p95":wait[tail],
        "submit-p50":render[half],
        "submit-p95":render[tail],
    }))
}

pub(super) fn command(
    this: &mut Workspace,
    action: &str,
    value: &str,
    w: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value> {
    match action {
        "perf_startup" => {
            return match &cx.global::<Bench>().startup_ms {
                Some(Ok(ms)) => Ok(json!(ms)),
                Some(Err(error)) => bail!("{error}"),
                None => Ok(Value::Null),
            }
        }
        "perf_begin" => {
            let bench = cx.global_mut::<Bench>();
            ensure!(bench.step.is_none(), "measurement already in progress");
            let started = Instant::now();
            bench.step = Some(Step {
                started,
                last: started,
                longest: Duration::ZERO,
                finishing: false,
            });
            bench.step_result = None;
            track_frames(w);
        }
        "perf_end" => {
            cx.global_mut::<Bench>()
                .step
                .as_mut()
                .ok_or_else(|| anyhow!("no active measurement"))?
                .finishing = true;
            cx.notify();
        }
        "perf_result" => return Ok(json!(cx.global::<Bench>().step_result)),
        "perf_checkpoint" => {
            let heap = alloc_counter::live();
            let peak = alloc_counter::take_peak();
            let (at_ms, usage) = process()?;
            return Ok(
                json!({"atMs":at_ms,"rustHeap":heap,"rustHeapPeak":peak,"processes":[usage]}),
            );
        }
        "perf_type" => {
            let (target, text) = value
                .split_once(':')
                .ok_or_else(|| anyhow!("expected field:text"))?;
            let tab = this.tab().ok_or_else(|| anyhow!("no active request"))?;
            let input = tab
                .editor
                .update(cx, |editor, cx| match target {
                    "body" => editor.focus_body(w, cx),
                    "url" => {
                        editor.focus_url(w, cx);
                        Some(editor.url_input())
                    }
                    _ => None,
                })
                .ok_or_else(|| anyhow!("missing typing target"))?;
            cx.global_mut::<Bench>().typing = None;
            let text = text.to_string();
            w.spawn(cx, async move |cx| {
                let result = type_text(&text, input, cx).await;
                let _ = cx.update(|_, cx| cx.global_mut::<Bench>().typing = Some(result));
            })
            .detach();
        }
        "perf_typed" => {
            return Ok(cx
                .global_mut::<Bench>()
                .typing
                .take()
                .transpose()?
                .unwrap_or(Value::Null))
        }
        "perf_hide" => cx.hide(),
        "perf_show" => {
            cx.activate(true);
            w.activate_window();
        }
        "perf_active" => return Ok(json!(w.is_window_active())),
        "perf_link" => {
            let root = value.to_owned();
            this.import(w, cx, move |s| {
                Ok(col::open_repository(root, RepositoryOpen::Open, s)?)
            });
        }
        "perf_refresh" => {
            cx.global_mut::<Bench>().job_done = false;
            let collections = this.catalog.collections.clone();
            this.background(
                w,
                cx,
                move |s| Ok(col::refresh_repositories(collections, s)?),
                |_, _, _, cx| cx.global_mut::<Bench>().job_done = true,
            );
        }
        "perf_rename" => {
            let tab = this.tab().ok_or_else(|| anyhow!("no active request"))?;
            let mut detail = tab.editor.read(cx).detail(cx);
            detail.name = value.to_owned();
            cx.global_mut::<Bench>().job_done = false;
            this.background(
                w,
                cx,
                move |s| {
                    ensure!(
                        matches!(
                            req::save_request(detail, s)?,
                            req::SaveRequestResult::Saved { .. }
                        ),
                        "repository save failed"
                    );
                    Ok(())
                },
                |this, (), w, cx| {
                    this.reload(None, w, cx);
                    cx.global_mut::<Bench>().job_done = true;
                },
            );
        }
        "perf_done" => return Ok(json!(cx.global::<Bench>().job_done)),
        "perf_repository" => {
            fn count(nodes: &[CollectionNode]) -> usize {
                nodes
                    .iter()
                    .map(|n| match &n.kind {
                        CollectionNodeKind::Request { .. } => 1,
                        CollectionNodeKind::Folder { children } => count(children),
                    })
                    .sum()
            }
            return Ok(
                json!({"requests":count(&this.catalog.tree),"environments":this.catalog.environments.len()}),
            );
        }
        _ => bail!("unknown performance command {action}"),
    }
    Ok(Value::Null)
}
