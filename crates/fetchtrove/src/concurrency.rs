//! ドメイン(ホスト名)単位の同時リクエスト数の制限。
//!
//! ルールは「ドメインパターン=同時実行数」の一覧で、パターンは
//! [`scraper_plugin_protocol::domain_matches`] と同じ規則(`example.com`はサブ
//! ドメインを含む、`*.example.com`はサブドメインのみ、`*`は全て)。1つの
//! ホストに複数のルールがマッチした場合は最も具体的なもの(パターンが長いもの)を
//! 採用する。どのルールにもマッチしないホストは無制限。
//!
//! ルールは起動時に指定するもの(環境変数/コマンドライン引数)と、実行中に
//! 差し替えられるもの(設定画面の[`DomainRule`])の2種類があり、同じ具体性なら
//! 後者を優先する。
//!
//! 制限は**ホスト単位**で管理する: `*.example.com=2`は、`a.example.com`と
//! `b.example.com`にそれぞれ最大2件ずつ(合計4件)の同時リクエストを許可する。
//! 各ホストは自分専用の[`Semaphore`]を持つ。

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, RwLock};

use scraper_plugin_protocol::{domain_matches, domain_pattern_specificity};

/// 標準ライブラリにセマフォが無いため、`Mutex`+`Condvar`で作った、
/// スレッドをブロックする計数セマフォ(HTTPクライアントがブロッキングAPIの
/// ため、非同期のセマフォではなくこちらを使う)。上限は後から変えられる
/// ([`Self::set_limit`])。
pub struct Semaphore {
    state: Mutex<SemaphoreState>,
    available: Condvar,
}

struct SemaphoreState {
    limit: usize,
    in_use: usize,
}

impl Semaphore {
    pub fn new(permits: usize) -> Self {
        Self {
            state: Mutex::new(SemaphoreState {
                limit: permits,
                in_use: 0,
            }),
            available: Condvar::new(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SemaphoreState> {
        self.state.lock().expect("Semaphoreのmutexが破損しています")
    }

    /// 空きができるまで待って1つ確保する。返した[`Permit`]をdropすると返却される。
    pub fn acquire(self: &Arc<Self>) -> Permit {
        let mut state = self.state();
        while state.in_use >= state.limit {
            state = self.available.wait(state).expect("Semaphoreのmutexが破損しています");
        }
        state.in_use += 1;
        Permit {
            semaphore: Arc::clone(self),
        }
    }

    /// 現在の空き数。
    pub fn available(&self) -> usize {
        let state = self.state();
        state.limit.saturating_sub(state.in_use)
    }

    /// 上限。
    pub fn limit(&self) -> usize {
        self.state().limit
    }

    /// 上限を変える。増やせば待っているスレッドがすぐに確保でき、減らした場合は
    /// 確保済みの枠はそのまま使わせ、返却されて新しい上限を下回るまで新たに確保させない。
    pub fn set_limit(&self, limit: usize) {
        self.state().limit = limit;
        self.available.notify_all();
    }
}

/// [`Semaphore::acquire`]で確保した1枠。dropで返却される。
pub struct Permit {
    semaphore: Arc<Semaphore>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.semaphore.state().in_use -= 1;
        self.semaphore.available.notify_one();
    }
}

/// ドメインパターン1つ分の通信設定(設定画面から変更する)。`None`の項目は
/// そのパターンでは指定しない(より一般的なルールや全体の設定に従う)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainRule {
    pub pattern: String,
    /// そのホストへのリクエストの最小間隔(ミリ秒)。`0`は間隔を空けない。
    pub min_interval_ms: Option<u64>,
    /// そのホストへの同時リクエスト数の上限(1以上)。
    pub concurrency: Option<usize>,
}

/// リクエスト間隔の上限(ミリ秒)。桁を誤った値でダウンロードが事実上止まらないようにする。
pub const MAX_MIN_INTERVAL_MS: u64 = 600_000;

impl DomainRule {
    /// パターンを[`normalize_pattern`]し、値の範囲を確かめる。
    pub fn normalized(mut self) -> Result<Self, String> {
        self.pattern = normalize_pattern(&self.pattern)?;
        let pattern = &self.pattern;
        if self.concurrency == Some(0) {
            return Err(format!("'{pattern}' の同時実行数は1以上にしてください"));
        }
        if self.min_interval_ms.is_some_and(|ms| ms > MAX_MIN_INTERVAL_MS) {
            return Err(format!(
                "'{pattern}' のリクエスト間隔は{MAX_MIN_INTERVAL_MS}ミリ秒以下にしてください"
            ));
        }
        if self.min_interval_ms.is_none() && self.concurrency.is_none() {
            return Err(format!(
                "'{pattern}' にはリクエスト間隔か同時実行数のどちらかを指定してください"
            ));
        }
        Ok(self)
    }
}

/// ドメインパターン(`example.com`・`*.example.com`・`*`)を小文字にそろえ、
/// 書式を確かめる。URLやポート番号付きの指定は、どのホストにもマッチしない
/// ルールになってしまうためエラーにする。
pub fn normalize_pattern(pattern: &str) -> Result<String, String> {
    let pattern = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
    if pattern.is_empty() {
        return Err("ドメインパターンが空です".to_string());
    }
    if pattern == "*" {
        return Ok(pattern);
    }
    let host = pattern.strip_prefix("*.").unwrap_or(&pattern);
    let valid_label =
        |label: &str| !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if pattern.len() > 253 || !host.split('.').all(valid_label) {
        return Err(format!(
            "'{pattern}' はドメインパターンとして正しくありません(例: example.com、*.example.com、*)"
        ));
    }
    Ok(pattern)
}

/// `rules`のうち`host`にマッチする最も具体的なものの値。同じ具体性なら後ろのもの。
fn most_specific<T: Copy>(rules: &[(String, T)], host: &str) -> Option<(usize, T)> {
    rules
        .iter()
        .filter(|(pattern, _)| domain_matches(pattern, host))
        .map(|(pattern, value)| (domain_pattern_specificity(pattern), *value))
        .max_by_key(|(specificity, _)| *specificity)
}

/// ドメインパターンごとの値の一覧から、ホストに適用される値を引く
/// (リクエスト間隔など、同時実行数以外の設定にも使う)。
pub fn lookup<T: Copy>(rules: &[(String, T)], host: &str) -> Option<T> {
    most_specific(rules, host).map(|(_, value)| value)
}

/// ドメイン別の同時実行数制限。
#[derive(Default)]
pub struct DomainLimits {
    /// 起動時に指定された`(パターン, 同時実行数)`。
    rules: Vec<(String, usize)>,
    /// 実行中に差し替えられる`(パターン, 同時実行数)`([`Self::set_overrides`])。
    overrides: RwLock<Vec<(String, usize)>>,
    /// ホスト名ごとの、上限とセマフォ(初めてそのホストへアクセスした時に作る)。
    /// ルールが変わって上限が変わったホストは、次のアクセスで作り直す。
    semaphores: Mutex<HashMap<String, (usize, Arc<Semaphore>)>>,
}

impl DomainLimits {
    /// 制限なし。
    pub fn unlimited() -> Self {
        Self::default()
    }

    /// `(パターン, 同時実行数)`の一覧から作る。同時実行数`0`のルールは無効
    /// (アクセスできなくなってしまうため)としてエラーにする。
    pub fn new(rules: Vec<(String, usize)>) -> Result<Self, String> {
        Self::check(&rules)?;
        Ok(Self {
            rules,
            ..Self::default()
        })
    }

    fn check(rules: &[(String, usize)]) -> Result<(), String> {
        for (pattern, limit) in rules {
            if pattern.trim().is_empty() {
                return Err("ドメインパターンが空です".to_string());
            }
            if *limit == 0 {
                return Err(format!("'{pattern}' の同時実行数は1以上にしてください"));
            }
        }
        Ok(())
    }

    /// 実行中に変更できる側のルールを差し替える。次のリクエストから反映される
    /// (進行中のリクエストは、確保済みの枠のまま完走する。そのため切り替えの
    /// 直後だけ、新旧の枠を合わせて一時的に上限を超えうる)。
    pub fn set_overrides(&self, rules: Vec<(String, usize)>) -> Result<(), String> {
        Self::check(&rules)?;
        *self.overrides.write().expect("DomainLimitsのRwLockが破損しています") = rules;
        Ok(())
    }

    /// `"*.example.com=2,other.example=1,*=8"`のようなカンマ区切りの文字列から作る
    /// (環境変数/コマンドライン引数用)。空文字は「制限なし」。
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut rules = Vec::new();
        for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (pattern, limit) = part
                .rsplit_once('=')
                .ok_or_else(|| format!("'{part}' は「ドメイン=同時実行数」の形式ではありません"))?;
            let limit: usize = limit
                .trim()
                .parse()
                .map_err(|_| format!("'{part}' の同時実行数は正の整数で指定してください"))?;
            rules.push((pattern.trim().to_string(), limit));
        }
        Self::new(rules)
    }

    /// `host`に適用されるルール(最も具体的なもの)の同時実行数。
    pub fn limit_for(&self, host: &str) -> Option<usize> {
        let overrides = self.overrides.read().expect("DomainLimitsのRwLockが破損しています");
        match (most_specific(&self.rules, host), most_specific(&overrides, host)) {
            (Some((base, limit)), Some((specificity, _))) if base > specificity => Some(limit),
            (base, overridden) => overridden.or(base).map(|(_, limit)| limit),
        }
    }

    /// `host`向けのリクエスト枠を確保する(空くまで待つ)。制限の無いホストでは
    /// 待たずに`None`を返す。返り値をリクエストが終わるまで保持すること。
    pub fn acquire(&self, host: &str) -> Option<Permit> {
        self.acquire_keyed(host, host)
    }

    /// [`Self::acquire`]と同じだが、上限は`host`のルールに従いつつ、枠を`key`ごとに
    /// 数える(同じホストへの通信を、プロキシごとに別々の上限で数える場合など)。
    pub fn acquire_keyed(&self, host: &str, key: &str) -> Option<Permit> {
        let limit = self.limit_for(host)?;
        let semaphore = {
            let mut map = self.semaphores.lock().expect("DomainLimitsのmutexが破損しています");
            let entry = map
                .entry(key.to_ascii_lowercase())
                .or_insert_with(|| (limit, Arc::new(Semaphore::new(limit))));
            if entry.0 != limit {
                *entry = (limit, Arc::new(Semaphore::new(limit)));
            }
            Arc::clone(&entry.1)
        };
        Some(semaphore.acquire())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn parse_reads_rules_and_rejects_bad_input() {
        let limits = DomainLimits::parse("*.board.example=2, comics.example=1 ,*=8").unwrap();
        assert_eq!(limits.limit_for("cdn.board.example"), Some(2));
        assert_eq!(limits.limit_for("www.comics.example"), Some(1));
        assert_eq!(limits.limit_for("other.example"), Some(8));

        assert!(DomainLimits::parse("").unwrap().limit_for("x.example").is_none());
        assert!(DomainLimits::parse("example.com").is_err());
        assert!(DomainLimits::parse("example.com=abc").is_err());
        assert!(DomainLimits::parse("example.com=0").is_err());
    }

    #[test]
    fn most_specific_rule_wins() {
        let limits = DomainLimits::parse("*=8,example.com=4,img.example.com=1").unwrap();
        assert_eq!(limits.limit_for("img.example.com"), Some(1));
        assert_eq!(limits.limit_for("www.example.com"), Some(4));
        assert_eq!(limits.limit_for("unrelated.net"), Some(8));
    }

    #[test]
    fn unlimited_hosts_do_not_block() {
        let limits = DomainLimits::parse("example.com=1").unwrap();
        assert!(limits.acquire("other.net").is_none());
    }

    #[test]
    fn permits_are_returned_on_drop_and_limits_are_per_host() {
        let limits = DomainLimits::parse("*.example.com=1").unwrap();
        let a = limits.acquire("a.example.com").expect("制限あり");
        // 別ホストは別のセマフォなので待たされない。
        let b = limits.acquire("b.example.com").expect("制限あり");
        drop(a);
        drop(b);
        let semaphores = limits.semaphores.lock().unwrap();
        assert_eq!(semaphores["a.example.com"].1.available(), 1);
        assert_eq!(semaphores["b.example.com"].1.available(), 1);
    }

    #[test]
    fn concurrent_requests_to_one_host_never_exceed_the_limit() {
        let limits = Arc::new(DomainLimits::parse("example.com=2").unwrap());
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (limits, running, peak) = (Arc::clone(&limits), Arc::clone(&running), Arc::clone(&peak));
                std::thread::spawn(move || {
                    let _permit = limits.acquire("example.com");
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                    running.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }

        assert_eq!(
            peak.load(Ordering::SeqCst),
            2,
            "同時実行数は上限ちょうどまで使われるはず"
        );
    }

    #[test]
    fn overrides_win_over_startup_rules_of_the_same_specificity_and_can_be_cleared() {
        let limits = DomainLimits::parse("example.com=4,img.example.com=1").unwrap();
        limits
            .set_overrides(vec![("example.com".into(), 2), ("*".into(), 6)])
            .unwrap();
        assert_eq!(
            limits.limit_for("www.example.com"),
            Some(2),
            "同じパターンは画面の設定を優先"
        );
        assert_eq!(
            limits.limit_for("img.example.com"),
            Some(1),
            "より具体的な起動時のルールは残る"
        );
        assert_eq!(limits.limit_for("other.net"), Some(6));
        assert!(limits.set_overrides(vec![("example.com".into(), 0)]).is_err());

        limits.set_overrides(Vec::new()).unwrap();
        assert_eq!(limits.limit_for("www.example.com"), Some(4));
        assert_eq!(limits.limit_for("other.net"), None);
    }

    #[test]
    fn a_changed_limit_applies_to_the_next_acquire() {
        let limits = DomainLimits::unlimited();
        limits.set_overrides(vec![("example.com".into(), 1)]).unwrap();
        let held = limits.acquire("example.com").expect("制限あり");
        limits.set_overrides(vec![("example.com".into(), 3)]).unwrap();
        // 上限が変わったので、古い枠が返却されていなくても新しい枠を確保できる。
        let _second = limits.acquire("example.com").expect("制限あり");
        drop(held);
        assert_eq!(limits.semaphores.lock().unwrap()["example.com"].1.available(), 2);

        limits.set_overrides(Vec::new()).unwrap();
        assert!(limits.acquire("example.com").is_none());
    }

    #[test]
    fn domain_rules_are_normalized_and_validated() {
        let rule = |pattern: &str, min_interval_ms, concurrency| {
            DomainRule {
                pattern: pattern.to_string(),
                min_interval_ms,
                concurrency,
            }
            .normalized()
        };
        assert_eq!(
            rule(" *.Example.COM. ", Some(0), None).unwrap().pattern,
            "*.example.com"
        );
        assert!(rule("*", None, Some(8)).is_ok());
        assert!(rule("127.0.0.1", Some(500), Some(1)).is_ok());

        assert!(rule("example.com", None, None).is_err(), "何も指定しないルール");
        assert!(rule("example.com", None, Some(0)).is_err());
        assert!(rule("example.com", Some(MAX_MIN_INTERVAL_MS + 1), None).is_err());
        for pattern in [
            "",
            "https://example.com",
            "example.com:8080",
            "exa mple.com",
            "a..b",
            "a.*",
        ] {
            assert!(rule(pattern, Some(100), None).is_err(), "{pattern}");
        }
    }

    #[test]
    fn semaphore_limit_can_be_changed_while_permits_are_held() {
        let semaphore = Arc::new(Semaphore::new(2));
        let a = semaphore.acquire();
        let b = semaphore.acquire();
        assert_eq!(semaphore.available(), 0);

        // 減らしても確保済みの枠はそのまま。返却されて上限を下回るまで空かない。
        semaphore.set_limit(1);
        drop(a);
        assert_eq!(semaphore.available(), 0);
        drop(b);
        assert_eq!(semaphore.available(), 1);

        // 増やせば、待っているスレッドがすぐに確保できる。
        let _held = semaphore.acquire();
        let waiter = {
            let semaphore = Arc::clone(&semaphore);
            std::thread::spawn(move || drop(semaphore.acquire()))
        };
        std::thread::sleep(Duration::from_millis(50));
        assert!(!waiter.is_finished(), "上限に達している間は待つこと");
        semaphore.set_limit(2);
        waiter.join().unwrap();
        assert_eq!(semaphore.limit(), 2);
    }
}
