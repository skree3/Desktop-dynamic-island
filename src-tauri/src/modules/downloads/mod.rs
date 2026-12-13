//! Загрузки браузеров, менеджеров загрузок и торрент-клиентов.
//! События файловой системы ловят даже короткие скачивания. Размер проверяем
//! только у временных файлов, полный обход — при запуске и для сверки.
use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use tauri::AppHandle;
use tokio::sync::mpsc;

use crate::core::state::Shared;
use crate::core::task::TaskSlot;
use crate::database::now_ms;
use crate::events::{internal_notification, Activity, NotificationAction, Priority};

const TEMP_EXT: &[&str] = &["crdownload", "part", "opdownload", "partial", "filepart", "!qb", "!ut", "!bt", "bc!", "aria2", "fdmdownload"];
const STALL: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct DownloadsModule {
    task: TaskSlot,
    refresh: std::sync::Arc<tokio::sync::Notify>,
}

type Stamp = (u64, Option<SystemTime>);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = path.symlink_metadata().ok()?;
    meta.is_file().then(|| (meta.len(), meta.modified().ok()))
}

struct Tracked {
    size: u64,
    sampled: Instant,
    changed: Option<Instant>,
    speed: f64,
    prior: Option<Stamp>,
}

#[derive(Default)]
struct Tracker {
    files: HashMap<PathBuf, Tracked>,
    reported: HashMap<PathBuf, Instant>,
}

fn folders(extra: &[String]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = downloads_dir() {
        let telegram = dir.join("Telegram Desktop");
        dirs.push(dir);
        if telegram.is_dir() {
            dirs.push(telegram);
        }
    }
    dirs.extend(extra.iter().map(PathBuf::from));
    let mut seen = HashSet::new();
    dirs.retain(|p| {
        let key = p.to_string_lossy();
        seen.insert(if cfg!(windows) { key.to_lowercase() } else { key.into_owned() })
    });
    dirs
}

fn target(p: &Path) -> Option<PathBuf> {
    final_name(p).map(|name| p.with_file_name(name))
}

fn sidecar(p: &Path) -> bool {
    p.extension().is_some_and(|s| s.eq_ignore_ascii_case("aria2"))
}

#[derive(Debug)]
enum Change {
    New(PathBuf),
    Renamed(PathBuf, PathBuf),
    Scan,
}

// Windows отдаёт две последовательные части переименования. Linux дополнительно
// сообщает пару одним событием с cookie. Не угадываем цель по времени записи.
fn watch(dirs: &[PathBuf], tx: mpsc::Sender<Change>) -> (Option<notify::RecommendedWatcher>, bool) {
    let mut from: Option<PathBuf> = None;
    let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        let Ok(ev) = res else {
            from = None;
            let _ = tx.try_send(Change::Scan);
            return;
        };
        let old = from.take();
        if ev.need_rescan() {
            let _ = tx.try_send(Change::Scan);
            return;
        }
        let mut paths = ev.paths.into_iter();
        let Some(p) = paths.next() else { return };
        let change = match ev.kind {
            EventKind::Create(_) if is_temp(&p) => Change::New(p),
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if is_temp(&p) => {
                let Some(to) = paths.next() else { return };
                Change::Renamed(p, to)
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) if cfg!(windows) && is_temp(&p) => {
                from = Some(p);
                return;
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                if let Some(src) = old.filter(|s| s.parent() == p.parent()) {
                    Change::Renamed(src, p)
                } else if is_temp(&p) {
                    Change::New(p)
                } else { return }
            }
            _ => return,
        };
        let _ = tx.try_send(change);
    });
    let Ok(mut watcher) = watcher else { return (None, false) };
    let mut ok = true;
    for dir in dirs {
        if let Err(e) = watcher.watch(dir, RecursiveMode::NonRecursive) {
            tracing::debug!(error = %e, "папка загрузок недоступна, повторим опрос");
            ok = false;
        }
    }
    (Some(watcher), ok)
}

impl Tracker {
    fn observe(&mut self, p: PathBuf, now: Instant, initial: bool) {
        let Some((mut size, _)) = stamp(&p) else { return };
        if sidecar(&p) {
            size = target(&p).as_deref().and_then(stamp).map_or(0, |v| v.0);
        }
        let entry = self.files.entry(p.clone()).or_insert_with(|| Tracked {
            size,
            sampled: now,
            changed: (!initial).then_some(now),
            speed: 0.0,
            prior: target(&p).as_deref().and_then(stamp),
        });
        if entry.size != size {
            let secs = now.saturating_duration_since(entry.sampled).as_secs_f64().max(0.01);
            let rate = size.saturating_sub(entry.size) as f64 / secs;
            entry.speed = if size < entry.size || secs > 4.0 || entry.speed == 0.0 { rate } else { entry.speed * 0.6 + rate * 0.4 };
            entry.changed = Some(now);
            entry.sampled = now;
            entry.size = size;
        }
    }

    fn scan(&mut self, dirs: &[PathBuf], now: Instant, initial: bool) {
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                if is_temp(&p) { self.observe(p, now, initial); }
            }
        }
    }

    fn tick(&mut self, now: Instant, changes: Vec<Change>, dirs: &[PathBuf], scan: bool) -> Vec<PathBuf> {
        let mut done = HashSet::new();
        if scan || changes.iter().any(|e| matches!(e, Change::Scan)) {
            self.scan(dirs, now, false);
        }
        for change in changes {
            match change {
                Change::New(p) => self.observe(p, now, false),
                Change::Renamed(from, to) => {
                    self.files.remove(&from);
                    if is_temp(&to) {
                        self.observe(to, now, false);
                    } else if !sidecar(&from) && from.parent() == to.parent() && stamp(&to).is_some() {
                        done.insert(to);
                    }
                }
                Change::Scan => {}
            }
        }
        for path in self.files.keys().cloned().collect::<Vec<_>>() {
            match path.try_exists() {
                Ok(true) => self.observe(path, now, false),
                Ok(false) => {
                    let Some(t) = self.files.remove(&path) else { continue };
                    // Запасной путь для файловых систем без событий. Удаление
                    // маркера aria2 само по себе не подтверждает успех.
                    if sidecar(&path) || t.changed.is_none() { continue; }
                    if let Some(dest) = target(&path).filter(|p| !is_temp(p)) {
                        if let Some(s) = stamp(&dest) {
                            if s.0 >= t.size && Some(s) != t.prior { done.insert(dest); }
                        }
                    }
                }
                Err(_) => {}
            }
        }
        self.reported.retain(|_, t| now.duration_since(*t) < Duration::from_secs(2));
        done.into_iter().filter(|p| self.reported.insert(p.clone(), now).is_none()).collect()
    }

    fn display(&self, now: Instant) -> Option<(String, String)> {
        let mut count = 0;
        let mut title = None;
        let mut total = 0u64;
        let mut speed = 0.0;
        for (path, t) in &self.files {
            let Some(changed) = t.changed else { continue };
            let age = now.duration_since(changed);
            if age > STALL { continue; }
            count += 1;
            title = final_name(path);
            total = total.saturating_add(t.size);
            if age < Duration::from_secs(3) { speed += t.speed; }
        }
        if count == 0 { return None }
        let title = if count == 1 { title.unwrap_or_else(|| "Загрузка".into()) } else { format!("Загрузки: {count}") };
        let mut subtitle = format_size(total as f64);
        if speed >= 1.0 {
            subtitle.push_str(&format!(" · {}/с", format_size(speed)));
        }
        Some((title, subtitle))
    }
}

pub fn downloads_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
        unsafe {
            let p = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            s.map(PathBuf::from)
        }
    }
    #[cfg(not(windows))]
    {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let cfg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
        if let Ok(text) = std::fs::read_to_string(cfg.join("user-dirs.dirs")) {
            for line in text.lines() {
                if let Some(v) = line.trim().strip_prefix("XDG_DOWNLOAD_DIR=") {
                    let v = v.trim_matches('"').replace("$HOME", &home.to_string_lossy());
                    return Some(PathBuf::from(v));
                }
            }
        }
        ["Downloads", "Загрузки"].iter().map(|d| home.join(d)).find(|p| p.is_dir())
    }
}

fn is_temp(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).map(|e| TEMP_EXT.contains(&e.to_ascii_lowercase().as_str())).unwrap_or(false)
}

/// «file.zip.crdownload» → «file.zip»; «Unconfirmed 123.crdownload» → None.
fn final_name(p: &Path) -> Option<String> {
    let stem = p.file_stem()?.to_string_lossy().to_string();
    if stem.starts_with("Unconfirmed ") || stem.starts_with("Не подтверждено ") || stem.starts_with("Неподтверждено ") || stem.is_empty() || stem == "." || stem == ".." {
        return None;
    }
    Some(stem)
}

pub fn format_size(bytes: f64) -> String {
    const U: [&str; 4] = ["Б", "КБ", "МБ", "ГБ"];
    let mut v = bytes;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} {}", v as u64, U[0])
    } else {
        format!("{:.1} {}", v, U[i]).replace('.', ",")
    }
}

impl DownloadsModule {
    pub fn refresh(&self) {
        self.refresh.notify_one();
    }

    pub fn set_running(&self, _app: &AppHandle, st: &Shared, run: bool) {
        if run == self.task.is_running() { return; }
        if !run {
            self.task.stop();
            st.events.clear_activity("download");
            return;
        }
        let st = st.clone();
        let refresh = self.refresh.clone();
        self.task.start(async move {
            let mut shown = None;
            let mut tracker = Tracker::default();
            loop {
                let extra = st.with_settings(|s| s.downloads.folders.clone());
                let (tx, mut rx) = mpsc::channel(256);
                // Канал остаётся открыт даже при недоступности системного наблюдателя.
                let sender = tx.clone();
                let Ok((dirs, watcher, reliable, initial)) = tauri::async_runtime::spawn_blocking(move || {
                    let dirs = folders(&extra);
                    let (watcher, reliable) = watch(&dirs, sender);
                    tracker.files.retain(|p, _| p.parent().is_some_and(|d| dirs.iter().any(|root| root == d)));
                    tracker.scan(&dirs, Instant::now(), true);
                    (dirs, watcher, reliable, tracker)
                }).await else { return };
                tracker = initial;
                let mut last_scan = Instant::now();
                let reattach = Instant::now();
                let mut first = true;
                loop {
                    let interval = if !tracker.files.is_empty() { 750 } else if reliable { 30_000 } else { 2000 };
                    let mut changes = vec![];
                    if !first {
                        tokio::select! {
                            _ = refresh.notified() => break,
                            _ = tokio::time::sleep(Duration::from_millis(interval)) => {}
                            Some(e) = rx.recv() => {
                                changes.push(e);
                                tokio::time::sleep(Duration::from_millis(80)).await;
                            }
                        }
                    }
                    first = false;
                    while changes.len() < 256 {
                        let Ok(e) = rx.try_recv() else { break };
                        changes.push(e);
                    }
                    let scan = last_scan.elapsed() >= Duration::from_secs(if reliable { 30 } else { 2 }) || changes.len() == 256;
                    if scan { last_scan = Instant::now(); }
                    let paths = dirs.clone();
                    let Ok((next, finished, display)) = tauri::async_runtime::spawn_blocking(move || {
                        let now = Instant::now();
                        let done = tracker.tick(now, changes, &paths, scan);
                        let display = tracker.display(now);
                        (tracker, done, display)
                    }).await else { return };
                    tracker = next;
                    for p in finished {
                        st.downloads.finished(&st, &p);
                    }
                    if shown != display {
                        if let Some((title, subtitle)) = &display {
                            st.events.set_activity(Activity {
                                id: "download".into(), kind: "download".into(), priority: Priority::Normal,
                                title: title.clone(), subtitle: Some(subtitle.clone()), icon: None,
                                progress: None, updated_at: now_ms(), started_at: None,
                            });
                        } else { st.events.clear_activity("download"); }
                        shown = display;
                    }
                    // Восстановление подписок после подключения диска или пересоздания папки.
                    if reattach.elapsed() >= Duration::from_secs(if reliable { 300 } else { 30 }) {
                        break;
                    }
                }
                drop(watcher);
                drop(tx);
            }
        });
    }

    fn finished(&self, st: &Shared, path: &Path) {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let size = std::fs::metadata(path).map(|m| format_size(m.len() as f64)).unwrap_or_default();
        let mut n = internal_notification(
            &format!("download:{}", path.to_string_lossy()),
            "Загрузки",
            "Загрузка завершена",
            if size.is_empty() { name } else { format!("{name} · {size}") },
            Priority::Normal,
        );
        n.actions = vec![
            NotificationAction { id: "dl-open".into(), label: "Открыть".into() },
            NotificationAction { id: "dl-reveal".into(), label: "В папке".into() },
            NotificationAction { id: "dl-shelf".into(), label: "На полку".into() },
        ];
        st.events.push(n);
    }
}

/// Действия уведомления «Загрузка завершена».
pub fn action(st: &Shared, source: &str, action: &str) -> crate::core::error::AppResult<()> {
    let Some(path) = source.strip_prefix("download:") else { return Ok(()) };
    match action {
        "dl-open" => crate::platform::os::shell::open_uri(path),
        "dl-reveal" => crate::modules::shelf::reveal_path(path),
        "dl-shelf" => crate::modules::shelf::add(st, &[path.to_string()]).map(|_| ()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_rename_and_cancel() {
        let d = tempfile::tempdir().unwrap();
        let tmp = d.path().join("Unconfirmed 123.crdownload");
        let done = d.path().join("Отчёт.pdf");
        let now = Instant::now();
        let mut t = Tracker::default();
        std::fs::write(&tmp, "contents").unwrap();
        std::fs::rename(&tmp, &done).unwrap();
        let event = || Change::Renamed(tmp.clone(), done.clone());
        assert_eq!(t.tick(now, vec![Change::New(tmp.clone()), event()], &[], false), [done.clone()]);
        assert!(t.tick(now, vec![event()], &[], false).is_empty());
        std::fs::write(&tmp, "bytes").unwrap();
        t.tick(now, vec![Change::New(tmp.clone())], &[], false);
        std::fs::remove_file(tmp).unwrap();
        std::fs::write(d.path().join("unrelated.pdf"), "other").unwrap();
        assert!(t.tick(now, vec![], &[], false).is_empty());
        assert!(t.display(now).is_none());
    }

    #[test]
    fn monitor_growth_stall_and_multiple_downloads() {
        let d = tempfile::tempdir().unwrap();
        let dirs = [d.path().to_owned()];
        let part = d.path().join("archive.zip.part");
        let other = d.path().join("other.bin.!qB");
        let now = Instant::now();
        let mut t = Tracker::default();
        std::fs::write(&part, "old").unwrap();
        t.scan(&dirs, now, true);
        assert!(t.display(now).is_none());
        std::fs::write(&part, "new content").unwrap();
        std::fs::write(&other, "more").unwrap();
        let next = now + Duration::from_secs(1);
        t.tick(next, vec![], &dirs, true);
        let (title, sub) = t.display(next).unwrap();
        assert_eq!(title, "Загрузки: 2");
        assert!(sub.contains("/с"));
        assert!(!t.display(next + Duration::from_secs(4)).unwrap().1.contains("/с"));
        assert!(t.display(next + STALL + Duration::from_secs(1)).is_none());
        let dest = d.path().join("archive.zip");
        std::fs::rename(&part, &dest).unwrap();
        assert_eq!(t.tick(next, vec![], &dirs, false), [dest]);
        assert_eq!(t.display(next).unwrap().0, "other.bin");
    }

    #[test]
    fn cancellation_does_not_open_existing_files() {
        let d = tempfile::tempdir().unwrap();
        let now = Instant::now();
        for ext in ["filepart", "part", "aria2", "opdownload", "partial", "!ut", "bc!", "fdmdownload"] {
            let path = d.path().join(format!("test.bin.{ext}"));
            let dest = d.path().join("test.bin");
            assert!(is_temp(&path));
            std::fs::write(&path, "tmp").unwrap();
            std::fs::write(&dest, "previous file").unwrap();
            let mut t = Tracker::default();
            t.observe(path.clone(), now, false);
            std::fs::remove_file(path).unwrap();
            assert!(t.tick(now, vec![], &[], false).is_empty());
        }
    }

    #[test]
    fn names() {
        assert_eq!(final_name(Path::new("/d/setup.exe.crdownload")).as_deref(), Some("setup.exe"));
        assert_eq!(final_name(Path::new("/d/Unconfirmed 1234.crdownload")), None);
        assert_eq!(final_name(Path::new("/d/movie.mkv.part")).as_deref(), Some("movie.mkv"));
        assert!(is_temp(Path::new("a.zip.CRDOWNLOAD")));
        assert!(!is_temp(Path::new("a.zip")));
        assert_eq!(format_size(1536.0 * 1024.0), "1,5 МБ");
    }
}
