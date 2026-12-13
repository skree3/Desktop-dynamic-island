//! Управляемая фоновая задача: запускается/останавливается по требованию.
//! Используется модулями, чтобы не держать ненужные циклы опроса.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::async_runtime::JoinHandle;

#[derive(Default)]
pub struct TaskSlot {
    handle: Mutex<Option<(JoinHandle<()>, Arc<AtomicBool>)>>,
}

struct AliveGuard(Arc<AtomicBool>);
impl Drop for AliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl TaskSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_running(&self) -> bool {
        self.handle.lock().unwrap_or_else(|p| p.into_inner()).as_ref().is_some_and(|(_, alive)| alive.load(Ordering::Acquire))
    }

    /// Запускает задачу, если она ещё не запущена. Возвращает true, если запуск произошёл.
    pub fn start<F>(&self, fut: F) -> bool
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let mut g = self.handle.lock().unwrap_or_else(|p| p.into_inner());
        if g.as_ref().is_some_and(|(_, alive)| alive.load(Ordering::Acquire)) {
            return false;
        }
        // abort() асинхронный. Старый guard не должен остановить уже новую задачу.
        let alive = Arc::new(AtomicBool::new(true));
        let guard = AliveGuard(alive.clone());
        let handle = tauri::async_runtime::spawn(async move {
            let _guard = guard;
            fut.await;
        });
        *g = Some((handle, alive));
        true
    }

    pub fn stop(&self) {
        let mut g = self.handle.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((h, _)) = g.take() {
            h.abort();
        }
    }

    pub fn set_running(&self, run: bool, make: impl FnOnce() -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>>) {
        if run {
            if !self.is_running() {
                self.start(make());
            }
        } else if self.is_running() {
            self.stop();
        }
    }
}

#[test]
fn aborted_task_cannot_clear_replacement() {
    let task = TaskSlot::new();
    assert!(task.start(std::future::pending()));
    let old = task.handle.lock().unwrap().as_ref().unwrap().1.clone();
    task.stop();
    assert!(task.start(std::future::pending()));
    // Завершение старого guard после старта новой задачи.
    drop(AliveGuard(old));
    assert!(task.is_running());
    assert!(!task.start(std::future::pending()));
    task.stop();
    assert!(!task.is_running());
}
