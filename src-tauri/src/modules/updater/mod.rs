//! Обновления из GitHub Releases (skree3/Desktop-dynamic-island).
//! Проверка — при запуске и раз в сутки (без каких-либо данных пользователя),
//! отключается в настройках. Если api.github.com недоступен или подменён,
//! адрес узнаётся через DNS-over-HTTPS, а версия — через jsDelivr. Установка:
//! * Windows — скачивается установщик, сверяется SHA-256 из SHA256SUMS.txt
//!   релиза и запускается, приложение закрывается;
//! * Linux AppImage — новый файл подменяет текущий и перезапускается;
//! * Linux .deb/.rpm — открывается страница релиза (нужны права администратора).

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;

use crate::core::error::{AppError, AppResult};
use crate::core::state::Shared;
use crate::core::task::TaskSlot;
use crate::events::{IslandNotification, NotificationAction, NotificationKind, Priority};
use crate::logging::category;

pub const REPO: &str = "skree3/Desktop-dynamic-island";
pub const ASSET_WINDOWS: &str = "DesktopIsland-windows-setup.exe";
pub const ASSET_APPIMAGE: &str = "DesktopIsland-linux-x64.AppImage";
const SUMS: &str = "SHA256SUMS.txt";
const MAX_DOWNLOAD: u64 = 300 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current: String,
    pub latest: Option<String>,
    pub available: bool,
    pub notes: String,
    pub page_url: String,
    /// installer | appimage | page
    pub method: String,
    pub checked_at: i64,
    #[serde(skip)]
    tag: String,
    #[serde(skip)]
    files: Vec<String>,
}

#[derive(Default)]
pub struct UpdaterModule {
    task: TaskSlot,
    last: Mutex<Option<UpdateInfo>>,
    progress: Mutex<Option<UpdateProgress>>,
    install: Mutex<()>,
    check: Mutex<()>,
}

/// Краткое описание изменений из текста релиза: первые пункты списка без разметки.
pub fn summary(notes: &str, max_items: usize) -> String {
    let items: Vec<String> = notes
        .lines()
        .map(|l| l.trim())
        .filter_map(|l| l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")).or_else(|| l.strip_prefix("• ")))
        .map(|l| l.replace("**", "").replace('`', "").trim().trim_end_matches('.').to_string())
        .filter(|l| !l.is_empty())
        .take(max_items)
        .collect();
    if !items.is_empty() {
        return items.join(", ");
    }
    notes
        .lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty() && !l.contains("Changelog") && !l.contains("What's Changed") && !l.starts_with("http"))
        .unwrap_or("")
        .replace("**", "")
        .chars()
        .take(120)
        .collect()
}

/// Напоминание о той же версии — не чаще раза в сутки (и после перезапуска тоже).
const REMIND_AFTER_MS: i64 = 24 * 3600 * 1000;
const CHECK_EVERY: Duration = Duration::from_secs(24 * 3600);
/// Нет связи с GitHub — пробуем снова через полчаса.
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(30 * 60);
/// Уведомление не показалось (игровой режим, «Не беспокоить») — повтор через 10 минут.
const RETRY_SUPPRESSED: Duration = Duration::from_secs(10 * 60);

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(600)).build()
}

/// Адреса хоста через DNS-over-HTTPS (Cloudflare / Google по IP-адресу).
/// Нужен, когда сеть, файл hosts или провайдер подменяют адрес GitHub:
/// тогда вместо api.github.com отвечает чужой сервер (например, dns.google).
fn doh_resolve(host: &str) -> Option<Vec<std::net::IpAddr>> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    use std::time::Instant;
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Vec<std::net::IpAddr>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((at, ips)) = cache.lock().unwrap_or_else(|p| p.into_inner()).get(host) {
        if at.elapsed() < Duration::from_secs(600) {
            return Some(ips.clone());
        }
    }
    let plain = ureq::AgentBuilder::new().timeout(Duration::from_secs(8)).build();
    let urls = [
        format!("https://1.1.1.1/dns-query?name={host}&type=A"),
        format!("https://8.8.8.8/resolve?name={host}&type=A"),
        format!("https://1.0.0.1/dns-query?name={host}&type=A"),
    ];
    for url in urls {
        let Ok(resp) = plain.get(&url).set("Accept", "application/dns-json").call() else { continue };
        let Ok(v) = resp.into_json::<serde_json::Value>() else { continue };
        let ips: Vec<std::net::IpAddr> = v["Answer"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["type"].as_u64() == Some(1))
            .filter_map(|a| a["data"].as_str()?.parse().ok())
            .collect();
        if !ips.is_empty() {
            cache.lock().unwrap_or_else(|p| p.into_inner()).insert(host.to_string(), (Instant::now(), ips.clone()));
            return Some(ips);
        }
    }
    None
}

/// Агент, который узнаёт адреса через DNS-over-HTTPS, минуя системный DNS и hosts.
fn doh_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(600))
        .resolver(|netloc: &str| -> std::io::Result<Vec<std::net::SocketAddr>> {
            let (host, port) = netloc.rsplit_once(':').map(|(h, p)| (h, p.parse().unwrap_or(443))).unwrap_or((netloc, 443));
            if let Ok(ip) = host.trim_matches(|c| c == '[' || c == ']').parse::<std::net::IpAddr>() {
                return Ok(vec![std::net::SocketAddr::new(ip, port)]);
            }
            doh_resolve(host)
                .map(|ips| ips.into_iter().map(|ip| std::net::SocketAddr::new(ip, port)).collect())
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "DNS-over-HTTPS не ответил"))
        })
        .build()
}

/// GET: сначала обычным путём, при сетевой ошибке — через DNS-over-HTTPS.
fn http_get(url: &str, accept: Option<&str>) -> Result<ureq::Response, ureq::Error> {
    let send = |a: &ureq::Agent| {
        let mut r = a.get(url).set("User-Agent", "DesktopIsland-Updater");
        if let Some(acc) = accept {
            r = r.set("Accept", acc).timeout(Duration::from_secs(20));
        }
        r.call()
    };
    match send(&agent()) {
        Err(ureq::Error::Transport(first)) => {
            tracing::info!(error = %first, url, "обычное соединение не удалось — пробуем DNS-over-HTTPS");
            send(&doh_agent()).map_err(|e| match e {
                // Показываем исходную причину: она понятнее для пользователя.
                ureq::Error::Transport(_) => ureq::Error::Transport(first),
                other => other,
            })
        }
        other => other,
    }
}

/// Понятное описание сетевой ошибки.
fn explain(e: &ureq::Error) -> String {
    let raw = e.to_string();
    let low = raw.to_lowercase();
    if low.contains("certificate") {
        "соединение с GitHub подменяется — вместо github.com отвечает другой сервер. Обычно это DNS, файл hosts, антивирус или фильтр провайдера. Можно скачать новую версию вручную со страницы релизов".into()
    } else if low.contains("dns") || low.contains("connection failed") || low.contains("timed out") || low.contains("connect") {
        "нет связи с GitHub. Проверьте интернет или VPN".into()
    } else {
        raw
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Notified {
    version: String,
    at: i64,
}

fn notified_path(st: &Shared) -> std::path::PathBuf {
    st.paths.data.join("update-notified.json")
}

fn load_notified(st: &Shared) -> Option<Notified> {
    std::fs::read_to_string(notified_path(st)).ok().and_then(|t| serde_json::from_str(&t).ok())
}

fn save_notified(st: &Shared, n: &Notified) {
    if let Ok(t) = serde_json::to_string(n) {
        let _ = std::fs::write(notified_path(st), t);
    }
}

/// Последняя версия через jsDelivr — если api.github.com недоступен.
/// Список берётся из тегов репозитория, описание — из .github/release-notes.md.
fn latest_via_jsdelivr() -> AppResult<(String, String)> {
    let resp = http_get(&format!("https://data.jsdelivr.com/v1/packages/gh/{REPO}"), Some("application/json")).map_err(|e| AppError::system(explain(&e)))?;
    let json: serde_json::Value = resp.into_json().map_err(|e| AppError::system(e.to_string()))?;
    let best = json["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| semver::Version::parse(v["version"].as_str()?.trim_start_matches('v')).ok())
        .filter(|v| v.pre.is_empty())
        .max()
        .ok_or_else(|| AppError::NotFound("в репозитории пока нет опубликованных релизов".into()))?;
    let tag = best.to_string();
    let notes = http_get(&format!("https://cdn.jsdelivr.net/gh/{REPO}@v{tag}/.github/release-notes.md"), None)
        .ok()
        .and_then(|r| r.into_string().ok())
        .unwrap_or_default();
    Ok((tag, notes))
}

fn install_method() -> &'static str {
    if cfg!(windows) {
        "installer"
    } else if std::env::var_os("APPIMAGE").is_some() {
        "appimage"
    } else {
        "page"
    }
}

struct Release {
    tag: String,
    notes: String,
    files: Vec<String>,
}

impl Release {
    fn info(self) -> AppResult<UpdateInfo> {
        let version = semver::Version::parse(self.tag.strip_prefix('v').unwrap_or(&self.tag))
            .map_err(|_| AppError::invalid("не удалось определить версию релиза"))?;
        let current = env!("CARGO_PKG_VERSION").to_string();
        let current_version = semver::Version::parse(&current).map_err(|e| AppError::invalid(e.to_string()))?;
        Ok(UpdateInfo {
            current,
            latest: Some(version.to_string()),
            available: version.cmp_precedence(&current_version).is_gt() && version.pre.is_empty(),
            notes: self.notes.chars().take(4000).collect(),
            page_url: format!("https://github.com/{REPO}/releases/tag/{}", self.tag),
            method: install_method().into(),
            checked_at: crate::database::now_ms(),
            tag: self.tag,
            files: self.files,
        })
    }
}

impl UpdateInfo {
    fn url(&self, name: &str) -> AppResult<String> {
        if !self.files.iter().any(|n| n == name) {
            return Err(AppError::NotFound(format!("в релизе нет {name}")));
        }
        Ok(format!("https://github.com/{REPO}/releases/download/{}/{name}", self.tag))
    }
}

fn expected_hash(text: &str, asset: &str) -> AppResult<String> {
    text.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name == asset && parts.next().is_none() && hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    }).ok_or_else(|| AppError::system("нет корректной контрольной суммы файла"))
}

#[derive(Clone, Debug, Serialize)]
pub struct UpdateProgress {
    stage: &'static str,
    downloaded: u64,
    total: Option<u64>,
}

fn copy_verified(
    mut reader: impl Read,
    mut file: impl std::io::Write,
    total: Option<u64>,
    expected: &str,
    mut progress: impl FnMut(UpdateProgress),
) -> AppResult<()> {
    if total.is_some_and(|n| n == 0 || n > MAX_DOWNLOAD) {
        return Err(AppError::invalid("недопустимый размер обновления"));
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded = 0;
    let mut last = std::time::Instant::now();
    progress(UpdateProgress { stage: "downloading", downloaded, total });
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 { break }
        downloaded += n as u64;
        if downloaded > total.unwrap_or(MAX_DOWNLOAD) {
            return Err(AppError::invalid("превышен размер обновления"));
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])?;
        if last.elapsed() >= Duration::from_millis(150) {
            progress(UpdateProgress { stage: "downloading", downloaded, total });
            last = std::time::Instant::now();
        }
    }
    if downloaded == 0 || total.is_some_and(|n| n != downloaded) {
        return Err(AppError::system("файл загружен не полностью"));
    }
    file.flush()?;
    progress(UpdateProgress { stage: "verifying", downloaded, total });
    if format!("{:x}", hasher.finalize()) != expected {
        return Err(AppError::system("контрольная сумма не совпала, установка отменена"));
    }
    Ok(())
}

fn download_verified(
    info: &UpdateInfo,
    name: &str,
    dir: &std::path::Path,
    progress: impl FnMut(UpdateProgress),
) -> AppResult<tempfile::TempPath> {
    let url = info.url(name)?;
    let mut sums = String::new();
    http_get(&info.url(SUMS)?, Some("text/plain")).map_err(|e| AppError::system(explain(&e)))?
        .into_reader().take(64 * 1024).read_to_string(&mut sums)?;
    let expected = expected_hash(&sums, name)?;
    let resp = http_get(&url, None).map_err(|e| AppError::system(format!("загрузка не удалась: {}", explain(&e))))?;
    let total = resp.header("Content-Length").and_then(|v| v.parse().ok());
    let suffix = if name == ASSET_WINDOWS { ".exe" } else { ".AppImage" };
    let mut file = tempfile::Builder::new().prefix("island-update-").suffix(suffix).tempfile_in(dir)?;
    copy_verified(resp.into_reader(), &mut file, total, &expected, progress)?;
    file.as_file().sync_all()?;
    Ok(file.into_temp_path())
}

impl UpdaterModule {
    pub fn last(&self) -> Option<UpdateInfo> {
        self.last.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn latest_via_api() -> AppResult<Release> {
        let resp = http_get(&format!("https://api.github.com/repos/{REPO}/releases/latest"), Some("application/vnd.github+json")).map_err(|e| match e {
            ureq::Error::Status(404, _) => AppError::NotFound("в репозитории пока нет опубликованных релизов".into()),
            other => AppError::system(format!("не удалось проверить обновления: {}", explain(&other))),
        })?;
        let json: serde_json::Value = resp.into_json().map_err(|e| AppError::system(e.to_string()))?;
        Ok(Release {
            tag: json["tag_name"].as_str().unwrap_or("").to_string(),
            notes: json["body"].as_str().unwrap_or("").to_string(),
            files: json["assets"].as_array().into_iter().flatten().filter_map(|x| x["name"].as_str().map(str::to_owned)).collect(),
        })
    }

    pub fn check_blocking(&self, st: &Shared) -> AppResult<UpdateInfo> {
        let _check = self.check.lock().unwrap_or_else(|p| p.into_inner());
        let release = match Self::latest_via_api() {
            Ok(x) => x,
            Err(e @ AppError::NotFound(_)) => return Err(e),
            Err(api_err) => {
                tracing::info!(error = %api_err, "api.github.com недоступен — проверяем через jsDelivr");
                let (tag, notes) = latest_via_jsdelivr().map_err(|_| api_err)?;
                Release {
                    tag: format!("v{tag}"), notes,
                    files: [ASSET_WINDOWS, ASSET_APPIMAGE, SUMS].into_iter().map(str::to_owned).collect(),
                }
            }
        };
        let info = release.info()?;
        *self.last.lock().unwrap_or_else(|p| p.into_inner()) = Some(info.clone());
        st.events.emit("updater://checked", &info);
        Ok(info)
    }

    pub fn progress(&self) -> Option<UpdateProgress> {
        self.progress.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn report(&self, st: &Shared, progress: Option<UpdateProgress>) {
        use crate::modules::downloads::format_size;
        *self.progress.lock().unwrap_or_else(|p| p.into_inner()) = progress.clone();
        st.events.emit("updater://progress", &progress);
        let Some(p) = progress else {
            st.events.clear_activity("updater");
            return;
        };
        let ratio = p.total.filter(|&n| n > 0).map(|n| p.downloaded as f64 / n as f64);
        let label = match p.stage {
            "verifying" => "Проверка SHA-256".to_string(),
            "installing" => "Перезапуск…".to_string(),
            "downloading" => {
                let size = format_size(p.downloaded as f64);
                ratio.map_or_else(|| size.clone(), |v| format!("{size} · {:.0}%", v * 100.0))
            }
            _ => "Подготовка…".to_string(),
        };
        st.events.set_activity(crate::events::Activity {
            id: "updater".into(), kind: "download".into(), priority: Priority::High,
            title: "Обновление".into(), subtitle: Some(label), icon: None,
            progress: ratio, updated_at: crate::database::now_ms(), started_at: None,
        });
    }

    fn install_blocking(&self, st: &Shared, info: &UpdateInfo) -> AppResult<()> {
        self.report(st, Some(UpdateProgress { stage: "preparing", downloaded: 0, total: None }));
        let report = |p| self.report(st, Some(p));
        match info.method.as_str() {
            "installer" => {
                let dir = st.paths.data.join("updates");
                std::fs::create_dir_all(&dir)?;
                let dest = download_verified(info, ASSET_WINDOWS, &dir, report)?;
                report(UpdateProgress { stage: "installing", downloaded: 0, total: None });
                // NSIS из Tauri: пассивная установка в прежний каталог и перезапуск.
                std::process::Command::new(&dest).args(["/P", "/UPDATE", "/R"]).spawn()
                    .map_err(|e| AppError::system(format!("не удалось запустить установщик: {e}")))?;
                // После перезапуска файл удаляет cleanup_installers.
                let _ = dest.keep();
            }
            "appimage" => {
                let current = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from)
                    .ok_or_else(|| AppError::invalid("не найден текущий AppImage"))?;
                let dir = current.parent().ok_or_else(|| AppError::invalid("не найдена папка AppImage"))?;
                let tmp = download_verified(info, ASSET_APPIMAGE, dir, report)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
                }
                report(UpdateProgress { stage: "installing", downloaded: 0, total: None });
                tmp.persist(current).map_err(|e| e.error)?;
            }
            _ => return Err(AppError::unsupported("установка из пакета")),
        }
        Ok(())
    }

    pub fn cleanup_installers(data: &std::path::Path) {
        if let Ok(files) = std::fs::read_dir(data.join("updates")) {
            for entry in files.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("island-update-") && name.ends_with(".exe") {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }

    pub fn set_running(&self, app: &AppHandle, st: &Shared, run: bool) {
        if run == self.task.is_running() {
            return;
        }
        if !run {
            self.task.stop();
            return;
        }
        let _ = app;
        let st = st.clone();
        self.task.start(async move {
            tokio::time::sleep(Duration::from_secs(15)).await;
            loop {
                let st2 = st.clone();
                let wait = match tauri::async_runtime::spawn_blocking(move || st2.updater.check_blocking(&st2)).await {
                    Ok(Ok(info)) if info.available => st.updater.notify(&st, &info),
                    Ok(Ok(_)) => CHECK_EVERY,
                    Ok(Err(e)) => {
                        st.log.warn(category::APP, "updater", format!("проверка обновлений не удалась: {e}"));
                        RETRY_AFTER_ERROR
                    }
                    Err(_) => RETRY_AFTER_ERROR,
                };
                tokio::time::sleep(wait).await;
            }
        });
    }

    /// Показывает в острове «Доступно обновление» не чаще раза в сутки для одной версии.
    /// Возвращает, через сколько проверить снова.
    fn notify(&self, st: &Shared, info: &UpdateInfo) -> Duration {
        let latest = info.latest.clone().unwrap_or_default();
        let now = crate::database::now_ms();
        if let Some(n) = load_notified(st).filter(|n| n.version == latest) {
            let left = REMIND_AFTER_MS - (now - n.at);
            if left > 0 {
                return Duration::from_millis(left as u64).min(CHECK_EVERY);
            }
        }
        let changes = summary(&info.notes, 3);
        let outcome = st.events.push(IslandNotification {
            stack: Vec::new(),
            count: 1,
            id: uuid::Uuid::new_v4().to_string(),
            kind: NotificationKind::Internal,
            source: "updater".into(),
            app_name: "Desktop Island".into(),
            icon: None,
            title: format!("Обновление {} → {latest}", info.current),
            body: if info.method == "page" { changes } else if changes.is_empty() { "После установки остров перезапустится".into() } else { changes },
            priority: Priority::Normal,
            timestamp: now,
            actions: vec![
                NotificationAction { id: "update".into(), label: if info.method == "page" { "К релизу" } else { "Обновить" }.into() },
                NotificationAction { id: "dismiss".into(), label: "Позже".into() },
            ],
            open_target: None,
            duration_ms: 30_000,
        });
        if matches!(outcome, crate::events::queue::PushOutcome::HistoryOnly(_) | crate::events::queue::PushOutcome::Dropped(_)) {
            // Игровой режим или «Не беспокоить»: не считаем показанным, попробуем позже.
            return RETRY_SUPPRESSED;
        }
        st.log.info(category::APP, "updater", format!("доступна версия {latest}"));
        save_notified(st, &Notified { version: latest, at: now });
        CHECK_EVERY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_validation() {
        let version = |tag: &str| Release { tag: tag.into(), notes: String::new(), files: vec![SUMS.into()] }.info();
        assert!(version("latest").is_err());
        assert!(version("v2.3.0/../file").is_err());
        assert!(!version("v99.0.0-rc.2").unwrap().available);
        assert!(!version(env!("CARGO_PKG_VERSION")).unwrap().available);
        let info = version("v99.0.0").unwrap();
        assert!(info.available);
        assert!(info.url(ASSET_WINDOWS).is_err());
        assert!(info.url(SUMS).unwrap().ends_with("/download/v99.0.0/SHA256SUMS.txt"));
    }

    #[test]
    fn checksum_and_length() {
        let data = b"contents";
        let hash = format!("{:x}", Sha256::digest(data));
        let sums = format!("{} *app.exe\r\n", hash.to_uppercase());
        assert_eq!(expected_hash(&sums, "app.exe").unwrap(), hash);
        assert!(expected_hash(&sums, "other.exe").is_err());
        assert!(expected_hash("abc app.exe", "app.exe").is_err());
        let mut out = vec![];
        let mut stages = vec![];
        copy_verified(&data[..], &mut out, None, &hash, |p| stages.push(p.stage)).unwrap();
        assert_eq!(out, data);
        assert_eq!(stages, ["downloading", "verifying"]);
        for size in [0, 7, 9, MAX_DOWNLOAD + 1] {
            assert!(copy_verified(&data[..], std::io::sink(), Some(size), &hash, |_| {}).is_err());
        }
        assert!(copy_verified(&b"tampered"[..], std::io::sink(), None, &hash, |_| {}).is_err());
    }

    #[test]
    #[ignore]
    fn download_release_without_installing() {
        let info = UpdaterModule::latest_via_api().unwrap().info().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let asset = if cfg!(windows) { ASSET_WINDOWS } else { ASSET_APPIMAGE };
        let file = download_verified(&info, asset, dir.path(), |p| {
            if p.stage == "verifying" { println!("{}: {asset}, {} bytes", info.tag, p.downloaded); }
        }).unwrap();
        assert!(file.is_file());
        drop(file);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    /// Сетевые проверки обходных путей: `cargo test --lib updater -- --ignored`.
    #[test]
    #[ignore]
    fn network_fallbacks() {
        let ips = super::doh_resolve("api.github.com").expect("DoH не ответил");
        assert!(!ips.is_empty());
        let r = super::doh_agent()
            .get(&format!("https://api.github.com/repos/{}/releases/latest", super::REPO))
            .set("User-Agent", "DesktopIsland-Updater")
            .call()
            .expect("api.github.com через DoH");
        let v: serde_json::Value = r.into_json().unwrap();
        assert!(v["tag_name"].as_str().unwrap().starts_with('v'));
        let (tag, notes) = super::latest_via_jsdelivr().expect("jsDelivr");
        println!("jsDelivr: {tag}, notes: {}", notes.lines().next().unwrap_or(""));
        assert!(semver::Version::parse(&tag).is_ok());
    }

    #[test]
    fn release_summary() {
        let notes = "## Что нового

- **Шрифты**: 10 встроенных.
- Звуки уведомлений и таймера
- Загрузки `Steam`
- Ещё";
        assert_eq!(super::summary(notes, 3), "Шрифты: 10 встроенных, Звуки уведомлений и таймера, Загрузки Steam");
        assert_eq!(super::summary("Исправления ошибок", 3), "Исправления ошибок");
        assert_eq!(super::summary("• Раз
• Два", 3), "Раз, Два");
    }
}

/// Запуск установки из UI/уведомления: при успехе приложение завершается.
pub fn install_and_quit(app: &AppHandle, st: &Shared) -> AppResult<()> {
    let updater = &st.updater;
    let _lock = updater.install.try_lock().map_err(|_| AppError::invalid("установка уже выполняется"))?;
    if updater.progress().is_some() {
        return Err(AppError::invalid("установка уже запущена"));
    }
    let info = match updater.last() {
        Some(i) => i,
        None => updater.check_blocking(st)?,
    };
    if !info.available {
        return Err(AppError::invalid("установлена последняя версия"));
    }
    if info.method == "page" {
        return crate::platform::os::shell::open_uri(&info.page_url);
    }
    if let Err(e) = updater.install_blocking(st, &info) {
        updater.report(st, None);
        return Err(e);
    }
    st.log.info(category::APP, "updater", "запущена установка обновления");
    if info.method == "appimage" {
        crate::tray::prepare_quit(app, st);
        app.request_restart();
    } else {
        crate::tray::quit(app, st);
    }
    Ok(())
}
