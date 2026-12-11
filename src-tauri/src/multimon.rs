//! Multi-monitor support.
//!
//! Bloom's notch and dock are built around one set of windows and one set of
//! process-wide state. Rather than making all of that per-monitor, the main
//! process keeps the primary monitor and starts one more Bloom process (a
//! "satellite") for every other monitor. A satellite runs the same notch and
//! dock, placed on its own monitor, and leaves everything that exists once per
//! desktop to the main process: the native taskbar, the tray icon, the
//! volume/brightness overlay, the updater, the Win+Number hook and Settings.
//!
//! The two sides talk over the satellite's standard streams, one line per
//! message: `@bloom <id> <verb> <payload>`.
//!
//! Turn it off with `"bloom-multi-monitor": "false"` in settings.json.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};
use windows::Win32::Foundation::RECT;

use crate::state::SHUTTING_DOWN;

const SATELLITE_ARG: &str = "--bloom-satellite";
const IPC_PREFIX: &str = "@bloom ";

struct SatelliteRole {
    /// Device name of the monitor this process draws on, e.g. `\\.\DISPLAY2`.
    monitor: String,
    parent_pid: u32,
}

static ROLE: OnceLock<Option<SatelliteRole>> = OnceLock::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads `--bloom-satellite <monitor> <parent pid>`. Returns false when the
/// flag is present but unusable, so the caller can exit instead of starting a
/// second full Bloom.
pub fn init_role_from_args() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(SATELLITE_ARG)) {
        let _ = ROLE.set(None);
        return true;
    }
    let monitor = args.next().map(|m| m.to_string_lossy().into_owned());
    let parent_pid = args
        .next()
        .and_then(|p| p.to_string_lossy().parse::<u32>().ok());
    match (monitor, parent_pid) {
        (Some(monitor), Some(parent_pid)) if !monitor.is_empty() => {
            let _ = ROLE.set(Some(SatelliteRole {
                monitor,
                parent_pid,
            }));
            true
        }
        _ => false,
    }
}

fn role() -> Option<&'static SatelliteRole> {
    ROLE.get().and_then(|role| role.as_ref())
}

/// True in a process that draws on a secondary monitor on behalf of the main
/// Bloom process.
pub fn is_satellite() -> bool {
    role().is_some()
}

/// The monitor this process's notch and dock belong to: the primary one in
/// the main process, the assigned one in a satellite.
pub fn target_monitor(app: &AppHandle) -> tauri::Result<Option<tauri::Monitor>> {
    match role() {
        None => app.primary_monitor(),
        Some(role) => Ok(app
            .available_monitors()?
            .into_iter()
            .find(|m| m.name().is_some_and(|name| *name == role.monitor))),
    }
}

/// Bounds of a monitor by device name, straight from Win32. Usable before
/// Tauri is running.
fn win32_monitor_rect(name: &str) -> Option<RECT> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    };

    struct Search {
        name: Vec<u16>,
        found: Option<RECT>,
    }

    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, param: LPARAM) -> BOOL {
        let search = &mut *(param.0 as *mut Search);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(
            monitor,
            &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
        )
        .as_bool()
        {
            let len = info
                .szDevice
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(info.szDevice.len());
            if info.szDevice[..len] == search.name[..] {
                search.found = Some(info.monitorInfo.rcMonitor);
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut search = Search {
        name: name.encode_utf16().collect(),
        found: None,
    };
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(each),
            LPARAM(&mut search as *mut Search as isize),
        );
    }
    search.found
}

/// In a satellite, start the notch and dock on the assigned monitor and drop
/// the overlay window (the main process owns the HUDs). Returns false when
/// that monitor is not connected, in which case there is nothing to run.
pub fn prepare_satellite_config(config: &mut tauri::Config) -> bool {
    let Some(role) = role() else {
        return true;
    };
    let Some(rect) = win32_monitor_rect(&role.monitor) else {
        return false;
    };
    let width = (rect.right - rect.left) as f64;
    config.app.windows.retain(|w| w.label != "overlay");
    for window in &mut config.app.windows {
        match window.label.as_str() {
            "main" => {
                window.x = Some(rect.left as f64);
                window.y = Some(rect.top as f64);
                window.width = width;
            }
            "dock" => {
                window.x = Some(rect.left as f64);
                window.y = Some(rect.bottom as f64 - window.height);
                window.width = width;
            }
            _ => {}
        }
    }
    true
}

/// Whether a process is Bloom itself: this process, or the main/satellite
/// process next to it. Their windows are Bloom's own UI, not app windows.
pub fn is_bloom_pid(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    if pid == 0 {
        return false;
    }
    static OWN_EXE: OnceLock<Option<String>> = OnceLock::new();
    // Process ids are reused, so an answer is only kept for a short while.
    static CACHE: Mutex<Vec<(u32, bool, Instant)>> = Mutex::new(Vec::new());

    let mut cache = lock(&CACHE);
    cache.retain(|(_, _, at)| at.elapsed() < Duration::from_secs(30));
    if let Some((_, known, _)) = cache.iter().find(|(p, _, _)| *p == pid) {
        return *known;
    }
    let own = OWN_EXE.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    });
    let is_bloom = own.as_ref().is_some_and(|own| {
        unsafe { crate::commands::process_image_path(pid) }
            .is_some_and(|path| path.eq_ignore_ascii_case(own))
    });
    cache.push((pid, is_bloom, Instant::now()));
    is_bloom
}

/// A named mutex held while a shared file is rewritten, so the main process
/// and its satellites cannot interleave a read-modify-write of it.
pub struct CrossProcessLock(isize);

impl CrossProcessLock {
    pub fn acquire(name: &str) -> Option<Self> {
        use windows::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let handle = CreateMutexW(None, false, windows::core::PCWSTR(wide.as_ptr())).ok()?;
            let waited = WaitForSingleObject(handle, 3000);
            if waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED {
                Some(Self(handle.0 as isize))
            } else {
                let _ = CloseHandle(handle);
                None
            }
        }
    }
}

impl Drop for CrossProcessLock {
    fn drop(&mut self) {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::Threading::ReleaseMutex;
        unsafe {
            let handle = HANDLE(self.0 as *mut _);
            let _ = ReleaseMutex(handle);
            let _ = CloseHandle(handle);
        }
    }
}

/// Start this process's side: the supervisor in the main process, the
/// main-process watcher in a satellite.
pub fn start(app: AppHandle) {
    if is_satellite() {
        start_satellite(app);
    } else {
        start_supervisor(app);
    }
}

// ---------------------------------------------------------------------------
// Satellite side
// ---------------------------------------------------------------------------

type Reply = Result<(), String>;

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
static PENDING: Mutex<Vec<(u64, mpsc::Sender<Reply>)>> = Mutex::new(Vec::new());

fn single_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

fn send_to_main(id: u64, verb: &str, payload: &str) -> bool {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{IPC_PREFIX}{id} {verb} {}", single_line(payload))
        .and_then(|_| out.flush())
        .is_ok()
}

/// Hand a request to the main process without waiting for an answer.
pub fn notify_main(verb: &str) {
    send_to_main(0, verb, "");
}

/// Hand a request to the main process and wait for it to finish.
pub fn request_main(verb: &str, payload: &str, timeout: Duration) -> Reply {
    let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    let (sender, receiver) = mpsc::channel();
    lock(&PENDING).push((id, sender));
    let forget = || lock(&PENDING).retain(|(pending, _)| *pending != id);
    if !send_to_main(id, verb, payload) {
        forget();
        return Err("Bloom's main process is unavailable.".into());
    }
    receiver.recv_timeout(timeout).unwrap_or_else(|_| {
        forget();
        Err("Bloom's main process did not answer.".into())
    })
}

fn complete(id: u64, reply: Reply) {
    let sender = {
        let mut pending = lock(&PENDING);
        pending
            .iter()
            .position(|(pending, _)| *pending == id)
            .map(|index| pending.swap_remove(index).1)
    };
    if let Some(sender) = sender {
        let _ = sender.send(reply);
    }
}

fn parse_message(line: &str) -> Option<(u64, &str, &str)> {
    let mut parts = line.strip_prefix(IPC_PREFIX)?.splitn(3, ' ');
    let id = parts.next()?.parse::<u64>().ok()?;
    let verb = parts.next()?;
    Some((id, verb, parts.next().unwrap_or("")))
}

/// Leave without touching the native taskbar, which the main process owns.
pub fn satellite_shutdown(app: &AppHandle, reason: &str) {
    if SHUTTING_DOWN.swap(true, Ordering::SeqCst) {
        return;
    }
    crate::diagnostics::record("satellite", &format!("exiting reason={reason}"));
    crate::commands::release_appbars(app);
    // If the event loop is already gone the exit below never completes.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(3));
        std::process::exit(0);
    });
    for (_, window) in app.webview_windows() {
        let _ = window.destroy();
    }
    app.exit(0);
}

fn start_satellite(app: AppHandle) {
    let Some(role) = role() else {
        return;
    };
    crate::diagnostics::record(
        "satellite",
        &format!(
            "running monitor={} parent={}",
            role.monitor, role.parent_pid
        ),
    );

    // Answers and the exit request from the main process. The pipe closing
    // means the main process is gone.
    let reader_app = app.clone();
    let _ = std::thread::Builder::new()
        .name("bloom-satellite-ipc".into())
        .spawn(move || {
            let mut reason = "main process pipe closed";
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else {
                    break;
                };
                match parse_message(&line) {
                    Some((_, "exit", _)) => {
                        reason = "asked by main process";
                        break;
                    }
                    Some((id, "ok", _)) => complete(id, Ok(())),
                    Some((id, "err", message)) => complete(id, Err(message.to_string())),
                    _ => {}
                }
            }
            satellite_shutdown(&reader_app, reason);
        });
    // Lets the main process record that the link works in both directions.
    send_to_main(0, "hello", &role.monitor);

    // Leave when the main process dies or this monitor is disconnected.
    let _ = std::thread::Builder::new()
        .name("bloom-satellite-watch".into())
        .spawn(move || {
            use windows::Win32::Foundation::WAIT_OBJECT_0;
            use windows::Win32::System::Threading::{
                OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
            };
            let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, role.parent_pid) };
            let mut reason = "main process exited";
            if let Ok(parent) = parent {
                let mut missing = 0;
                loop {
                    if unsafe { WaitForSingleObject(parent, 1000) } == WAIT_OBJECT_0 {
                        break;
                    }
                    if SHUTTING_DOWN.load(Ordering::Relaxed) {
                        return;
                    }
                    // A mode switch can hide the monitor for a moment.
                    if win32_monitor_rect(&role.monitor).is_some() {
                        missing = 0;
                    } else {
                        missing += 1;
                        if missing >= 3 {
                            reason = "monitor disconnected";
                            break;
                        }
                    }
                }
            }
            satellite_shutdown(&app, reason);
        });
}

// ---------------------------------------------------------------------------
// Main-process side
// ---------------------------------------------------------------------------

struct Running {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
}

#[derive(Default)]
struct Supervisor {
    /// Satellites by the device name of their monitor.
    running: HashMap<String, Running>,
    /// Recent launches per monitor, to stop a satellite that keeps dying from
    /// being relaunched in a loop.
    starts: HashMap<String, Vec<Instant>>,
}

static SUPERVISOR: Mutex<Option<Supervisor>> = Mutex::new(None);
static WAKE: OnceLock<mpsc::SyncSender<()>> = OnceLock::new();

/// Re-check the monitors now (called on a display change).
pub fn refresh() {
    if let Some(wake) = WAKE.get() {
        let _ = wake.try_send(());
    }
}

fn start_supervisor(app: AppHandle) {
    let (wake, woken) = mpsc::sync_channel::<()>(1);
    if WAKE.set(wake).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("bloom-multimon".into())
        .spawn(move || {
            while !SHUTTING_DOWN.load(Ordering::Relaxed) {
                reconcile(&app);
                if woken.recv_timeout(Duration::from_secs(2)).is_ok() {
                    // Let a display change settle before reading the layout.
                    std::thread::sleep(Duration::from_millis(700));
                }
            }
        });
}

fn write_line(stdin: &Arc<Mutex<ChildStdin>>, line: &str) {
    let mut stdin = lock(stdin);
    let _ = writeln!(stdin, "{line}");
    let _ = stdin.flush();
}

/// Ask a satellite to leave, and end it if it has not within the deadline.
fn stop(mut running: Running, deadline: Instant) {
    write_line(&running.stdin, &format!("{IPC_PREFIX}0 exit"));
    loop {
        match running.child.try_wait() {
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = running.child.kill();
                let _ = running.child.wait();
                return;
            }
            _ => return,
        }
    }
}

/// End every satellite. Called on every quit and restart path so the
/// secondary docks leave together with the main one.
pub fn shutdown_satellites() {
    let running: Vec<Running> = {
        let mut guard = lock(&SUPERVISOR);
        match guard.as_mut() {
            Some(supervisor) => supervisor.running.drain().map(|(_, r)| r).collect(),
            None => return,
        }
    };
    for satellite in &running {
        write_line(&satellite.stdin, &format!("{IPC_PREFIX}0 exit"));
    }
    let deadline = Instant::now() + Duration::from_millis(1500);
    for satellite in running {
        stop(satellite, deadline);
    }
}

fn reconcile(app: &AppHandle) {
    let enabled =
        crate::utils::get_setting_str(app, "bloom-multi-monitor").as_deref() != Some("false");
    // The layout can be unreadable during startup and display changes; leave
    // everything as it is and look again on the next pass.
    let (Ok(monitors), Ok(Some(primary))) = (app.available_monitors(), app.primary_monitor())
    else {
        return;
    };
    let Some(primary_name) = primary.name().cloned() else {
        return;
    };
    let wanted: Vec<String> = if enabled {
        monitors
            .iter()
            .filter_map(|m| m.name().cloned())
            .filter(|name| *name != primary_name)
            .collect()
    } else {
        Vec::new()
    };

    let mut guard = lock(&SUPERVISOR);
    if SHUTTING_DOWN.load(Ordering::Relaxed) {
        return;
    }
    let supervisor = guard.get_or_insert_with(Supervisor::default);

    // A satellite whose monitor was unplugged exits by itself. One whose
    // monitor became the primary, or that was turned off in settings, is
    // stopped here.
    let names: Vec<String> = supervisor.running.keys().cloned().collect();
    for name in names {
        let exited = supervisor
            .running
            .get_mut(&name)
            .is_some_and(|r| !matches!(r.child.try_wait(), Ok(None)));
        if exited {
            supervisor.running.remove(&name);
        } else if !enabled || name == primary_name {
            if let Some(running) = supervisor.running.remove(&name) {
                stop(running, Instant::now() + Duration::from_millis(1500));
            }
        }
    }

    for name in wanted {
        if supervisor.running.contains_key(&name) {
            continue;
        }
        let starts = supervisor.starts.entry(name.clone()).or_default();
        starts.retain(|at| at.elapsed() < Duration::from_secs(60));
        if starts.len() >= 5 {
            continue;
        }
        starts.push(Instant::now());
        match spawn_satellite(app, &name) {
            Ok(running) => {
                supervisor.running.insert(name, running);
            }
            Err(error) => {
                crate::diagnostics::record(
                    "satellite",
                    &format!("launch failed monitor={name} error={error}"),
                );
            }
        }
    }
}

fn spawn_satellite(app: &AppHandle, monitor: &str) -> std::io::Result<Running> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg(SATELLITE_ARG)
        .arg(monitor)
        .arg(std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(std::io::Error::other("satellite pipes unavailable"));
    };
    let stdin = Arc::new(Mutex::new(stdin));
    let reply = stdin.clone();
    let app = app.clone();
    std::thread::Builder::new()
        .name("bloom-satellite-reader".into())
        .spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else {
                    break;
                };
                handle_satellite_message(&app, &reply, &line);
            }
        })?;
    crate::diagnostics::record(
        "satellite",
        &format!("started monitor={monitor} pid={}", child.id()),
    );
    Ok(Running { child, stdin })
}

/// Things a satellite cannot do itself because they belong to the desktop as
/// a whole.
fn handle_satellite_message(app: &AppHandle, reply: &Arc<Mutex<ChildStdin>>, line: &str) {
    let Some((id, verb, payload)) = parse_message(line) else {
        return;
    };
    match verb {
        "hello" => crate::diagnostics::record("satellite", &format!("connected monitor={payload}")),
        "settings" => crate::commands::open_settings_window(app.clone()),
        "quit" => {
            let app = app.clone();
            std::thread::spawn(move || crate::commands::restore_taskbar_and_exit(&app));
        }
        "restart" => {
            tauri::async_runtime::spawn(crate::commands::restart_bloom(app.clone()));
        }
        "tray-menu" | "tray-activate" => {
            let context_menu = verb == "tray-menu";
            let key = payload.to_string();
            let reply = reply.clone();
            std::thread::spawn(move || {
                let line = match crate::tray::interact(&key, context_menu) {
                    Ok(()) => format!("{IPC_PREFIX}{id} ok"),
                    Err(error) => format!("{IPC_PREFIX}{id} err {}", single_line(&error)),
                };
                write_line(&reply, &line);
            });
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::parse_message;

    #[test]
    fn messages_carry_an_id_a_verb_and_the_rest_of_the_line() {
        assert_eq!(
            parse_message("@bloom 7 tray-menu C:\\Program Files\\App\\app.exe"),
            Some((7, "tray-menu", "C:\\Program Files\\App\\app.exe"))
        );
        assert_eq!(parse_message("@bloom 0 quit"), Some((0, "quit", "")));
        assert_eq!(
            parse_message("@bloom 3 err it broke"),
            Some((3, "err", "it broke"))
        );
    }

    #[test]
    fn other_output_is_not_a_message() {
        assert_eq!(parse_message("some log line"), None);
        assert_eq!(parse_message("@bloom x quit"), None);
    }
}
