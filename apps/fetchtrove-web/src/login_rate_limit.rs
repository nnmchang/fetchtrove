//! ログイン試行のレート制限(IPごと)。パスワードのブルートフォース
//! 総当たり対策。攻撃者のIPを一時的に締め出せれば十分で、サーバー再起動で
//! リセットされても実害は小さいため、DBには入れずプロセス内メモリで持つ。

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_ATTEMPTS: u32 = 5;
const WINDOW: Duration = Duration::from_secs(5 * 60);

struct AttemptWindow {
    count: u32,
    window_start: Instant,
}

#[derive(Default)]
pub struct LoginRateLimiter {
    attempts: Mutex<HashMap<IpAddr, AttemptWindow>>,
}

impl LoginRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 直近[`WINDOW`]間に[`MAX_ATTEMPTS`]回失敗していれば`false`(拒否)を
    /// 返す。この呼び出し自体は失敗回数を消費しない
    /// (`record_failure`/`record_success`は結果が分かってから呼ぶ)。
    pub fn is_allowed(&self, ip: IpAddr) -> bool {
        let map = self.attempts.lock().expect("login rate limiter mutex poisoned");
        match map.get(&ip) {
            Some(w) if w.window_start.elapsed() < WINDOW => w.count < MAX_ATTEMPTS,
            _ => true,
        }
    }

    pub fn record_failure(&self, ip: IpAddr) {
        let mut map = self.attempts.lock().expect("login rate limiter mutex poisoned");
        let now = Instant::now();
        // 期限切れのエントリを合わせて掃除する。ここで捨てなければ、一度でも
        // 失敗した(その後現れない)IPの記録がプロセス終了まで残り続け、
        // 攻撃側がIPを使い捨てにするたびにメモリが際限なく増えてしまう。
        map.retain(|_, w| w.window_start.elapsed() < WINDOW);
        let entry = map.entry(ip).or_insert_with(|| AttemptWindow {
            count: 0,
            window_start: now,
        });
        if entry.window_start.elapsed() >= WINDOW {
            entry.count = 0;
            entry.window_start = now;
        }
        entry.count += 1;
    }

    /// ログイン成功時に、そのIPの失敗回数を忘れる(正当な利用者が続けて
    /// ログインし直せなくなるのを防ぐ)。
    pub fn record_success(&self, ip: IpAddr) {
        self.attempts
            .lock()
            .expect("login rate limiter mutex poisoned")
            .remove(&ip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_after_max_attempts_and_recovers_on_success() {
        let limiter = LoginRateLimiter::new();
        let ip: IpAddr = "127.0.0.1".parse().unwrap();

        for _ in 0..MAX_ATTEMPTS {
            assert!(limiter.is_allowed(ip));
            limiter.record_failure(ip);
        }
        assert!(!limiter.is_allowed(ip), "上限回数の失敗後は拒否される");

        limiter.record_success(ip);
        assert!(limiter.is_allowed(ip), "成功すれば失敗回数はリセットされる");
    }

    #[test]
    fn tracks_ips_independently() {
        let limiter = LoginRateLimiter::new();
        let a: IpAddr = "127.0.0.1".parse().unwrap();
        let b: IpAddr = "127.0.0.2".parse().unwrap();

        for _ in 0..MAX_ATTEMPTS {
            limiter.record_failure(a);
        }
        assert!(!limiter.is_allowed(a));
        assert!(limiter.is_allowed(b), "別IPの失敗は影響しない");
    }
}
