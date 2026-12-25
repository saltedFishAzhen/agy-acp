//! 文本请求的主动限流：并发数、每分钟请求数、单模型每分钟请求数（均为 0 时不限制）。

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::proxy::config::TextSchedulerConfig;

const RPM_WINDOW: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Window {
    in_use: usize,
    recent_requests: VecDeque<Instant>,
    model_requests: HashMap<String, VecDeque<Instant>>,
}

/// 进程级单例，配置支持热更新
pub struct TextScheduler {
    config: RwLock<TextSchedulerConfig>,
    window: Mutex<Window>,
    change_tx: watch::Sender<u64>,
}

/// 一个并发槽位；Drop 时释放并唤醒等待者。
///
/// 尚未 [`mark_dispatched`](Self::mark_dispatched) 就被取消的请求没有消耗上游额度，
/// 因此同时撤回它占用的每分钟计数。
pub struct TextPermit {
    model: String,
    reserved_at: Option<Instant>,
    dispatched: bool,
    scheduler: Arc<TextScheduler>,
}

impl TextPermit {
    /// 标记请求已实际发往上游，之后即便客户端断开也计入每分钟请求数
    pub fn mark_dispatched(&mut self) {
        self.dispatched = true;
    }
}

impl Drop for TextPermit {
    fn drop(&mut self) {
        {
            let mut window = self.scheduler.window();
            window.in_use = window.in_use.saturating_sub(1);
            if let (false, Some(reserved_at)) = (self.dispatched, self.reserved_at) {
                remove_one(&mut window.recent_requests, reserved_at);
                if let Some(queue) = window.model_requests.get_mut(&self.model) {
                    remove_one(queue, reserved_at);
                }
            }
        }
        self.scheduler.notify_change();
    }
}

fn remove_one(queue: &mut VecDeque<Instant>, target: Instant) {
    if let Some(pos) = queue.iter().rposition(|&t| t == target) {
        queue.remove(pos);
    }
}

/// 清掉窗口外的记录；已满时返回最早能空出一个名额的时刻。
fn full_until(queue: &mut VecDeque<Instant>, limit: usize, now: Instant) -> Option<Instant> {
    while queue.front().is_some_and(|&t| t + RPM_WINDOW <= now) {
        queue.pop_front();
    }
    if limit == 0 || queue.len() < limit {
        return None;
    }
    queue.front().map(|&t| t + RPM_WINDOW)
}

/// 暂时没有名额
struct Saturated {
    /// 受每分钟请求数限制时，最早可重试的时刻；仅受并发限制时为 None
    ready_at: Option<Instant>,
}

impl TextScheduler {
    pub fn new(config: TextSchedulerConfig) -> Arc<Self> {
        Arc::new(Self {
            config: RwLock::new(config.resolve_effective()),
            window: Mutex::new(Window::default()),
            change_tx: watch::channel(0).0,
        })
    }

    pub fn config(&self) -> TextSchedulerConfig {
        *self.config.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn update_config(&self, config: TextSchedulerConfig) {
        *self.config.write().unwrap_or_else(PoisonError::into_inner) = config.resolve_effective();
        self.notify_change();
    }

    fn window(&self) -> MutexGuard<'_, Window> {
        self.window.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn notify_change(&self) {
        self.change_tx.send_modify(|gen| *gen = gen.wrapping_add(1));
    }

    fn try_acquire(self: &Arc<Self>, model: &str) -> Result<TextPermit, Saturated> {
        let cfg = self.config();
        let now = Instant::now();
        let mut window = self.window();

        if cfg.per_account_concurrency > 0 && window.in_use >= cfg.per_account_concurrency {
            return Err(Saturated { ready_at: None });
        }
        let ready_at = full_until(&mut window.recent_requests, cfg.per_account_rpm, now).max(
            window
                .model_requests
                .get_mut(model)
                .and_then(|queue| full_until(queue, cfg.per_account_model_rpm, now)),
        );
        if ready_at.is_some() {
            return Err(Saturated { ready_at });
        }

        window.in_use += 1;
        let tracks_rpm = cfg.per_account_rpm > 0 || cfg.per_account_model_rpm > 0;
        if tracks_rpm {
            window.recent_requests.push_back(now);
            if cfg.per_account_model_rpm > 0 {
                window
                    .model_requests
                    .entry(model.to_string())
                    .or_default()
                    .push_back(now);
            }
        }
        Ok(TextPermit {
            model: model.to_string(),
            reserved_at: tracks_rpm.then_some(now),
            dispatched: false,
            scheduler: Arc::clone(self),
        })
    }

    /// 取得发起一次上游调用的许可，名额已满时最多排队 `saturation_wait_seconds`。
    /// 仍然没有名额则返回建议客户端等待的秒数。
    pub async fn acquire(
        self: &Arc<Self>,
        model: &str,
        wait_budget: Duration,
    ) -> Result<TextPermit, u64> {
        let started = Instant::now();
        let mut changes = self.change_tx.subscribe();
        loop {
            changes.borrow_and_update();
            let Saturated { ready_at } = match self.try_acquire(model) {
                Ok(permit) => return Ok(permit),
                Err(saturated) => saturated,
            };
            // 排队期间可能热更新了等待上限，每轮重新计算
            let max_wait = Duration::from_secs(self.config().saturation_wait_seconds);
            let deadline = started + max_wait.min(wait_budget);
            let now = Instant::now();
            if now >= deadline {
                return Err(ready_at
                    .map_or(1, |at| at.saturating_duration_since(now).as_secs())
                    .max(1));
            }
            tokio::select! {
                _ = tokio::time::sleep_until(ready_at.map_or(deadline, |at| at.min(deadline))) => {}
                _ = changes.changed() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = "gemini-4-neon";
    const LONG: Duration = Duration::from_secs(600);

    fn limits(concurrency: usize, rpm: usize, model_rpm: usize, wait: u64) -> Arc<TextScheduler> {
        TextScheduler::new(TextSchedulerConfig {
            per_account_concurrency: concurrency,
            per_account_rpm: rpm,
            per_account_model_rpm: model_rpm,
            saturation_wait_seconds: wait,
        })
    }

    #[tokio::test(start_paused = true)]
    async fn concurrency_slot_is_released_on_drop() {
        let scheduler = limits(1, 0, 0, 0);
        let held = scheduler.acquire(MODEL, LONG).await.unwrap();
        assert_eq!(scheduler.acquire(MODEL, LONG).await.err(), Some(1));
        drop(held);
        assert!(scheduler.acquire(MODEL, LONG).await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn queued_request_proceeds_when_a_slot_frees_up() {
        let scheduler = limits(1, 0, 0, 30);
        let held = scheduler.acquire(MODEL, LONG).await.unwrap();
        let (queued, ()) = tokio::join!(scheduler.acquire(MODEL, LONG), async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(held);
        });
        assert!(queued.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn only_dispatched_requests_count_towards_rpm() {
        let scheduler = limits(0, 1, 0, 0);
        drop(scheduler.acquire(MODEL, LONG).await.unwrap());

        let mut sent = scheduler.acquire(MODEL, LONG).await.unwrap();
        sent.mark_dispatched();
        drop(sent);
        assert_eq!(scheduler.acquire(MODEL, LONG).await.err(), Some(60));

        tokio::time::advance(Duration::from_secs(61)).await;
        assert!(scheduler.acquire(MODEL, LONG).await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn model_rpm_does_not_block_other_models() {
        let scheduler = limits(0, 0, 1, 0);
        let mut sent = scheduler.acquire(MODEL, LONG).await.unwrap();
        sent.mark_dispatched();
        assert!(scheduler.acquire(MODEL, LONG).await.is_err());
        assert!(scheduler.acquire("claude-sonnet-5-5", LONG).await.is_ok());
    }
}
