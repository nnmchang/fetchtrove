//! ワーカースレッドプール([`crate::worker`])へ`Command`を配るキュー。
//!
//! 相手サイトへの負荷の制御(リクエスト間隔・同時実行数。プロキシごと)はすべて
//! `Fetcher`が受け持つので、ここではドメインごとの上限は設けない(待つべき場面では
//! `Fetcher`が待たせる)。ワーカーの数は、こちらの資源(プラグインのメモリ・CPU・
//! ディスク)のための「同時に動かすタスク数」の上限でしかない。
//!
//! ただし単純なFIFOだと、同じサイトのタスクが続けて登録されている場合に、ワーカーが
//! そのサイトのタスクで埋まり、別のサイトのタスク(そちらのリクエスト間隔は丸ごと
//! 空いている)が待たされる。そこで取り出す際は、**処理中のタスクが一番少ない
//! ドメイン**のコマンドを優先し、同じ数なら登録順にする。中断要求の来たコマンドは
//! すぐ終わるので最優先で渡す。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};

use crate::worker::Command;

#[derive(Default)]
struct State {
    pending: VecDeque<(String, Command)>,
    /// ワーカーが処理中のコマンドの、ドメインごとの件数。
    busy: HashMap<String, usize>,
}

#[derive(Default)]
struct Inner {
    state: Mutex<State>,
    available: Condvar,
}

/// 送信側(`AppState::cmd_tx`)とワーカー側の両方で共有する。`Clone`は安価。
#[derive(Clone, Default)]
pub struct CommandQueue {
    inner: Arc<Inner>,
}

/// ワーカーが処理中のコマンドの記録。破棄されたとき(処理中のpanicを含む)に
/// そのドメインの処理中の件数を減らす。
pub struct Lease {
    queue: CommandQueue,
    domain: String,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = self.queue.lock();
        if let Some(count) = state.busy.get_mut(&self.domain) {
            *count -= 1;
            if *count == 0 {
                state.busy.remove(&self.domain);
            }
        }
    }
}

impl CommandQueue {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().expect("コマンドキューのMutexが破損しています")
    }

    /// コマンドをキューの末尾に追加する。
    pub fn send(&self, cmd: Command) {
        let domain = domain_key(command_url(&cmd));
        self.lock().pending.push_back((domain, cmd));
        self.inner.available.notify_one();
    }

    /// 次に処理するコマンドを取り出す([`pick`]の順)。キューが空なら待つ。
    /// 戻り値の[`Lease`]は、コマンドの処理が終わるまで保持すること。
    pub fn next(&self) -> (Command, Lease) {
        let mut state = self.lock();
        loop {
            if let Some(index) = pick(&state) {
                let (domain, cmd) = state
                    .pending
                    .remove(index)
                    .expect("pickが返した位置にコマンドがあるはず");
                *state.busy.entry(domain.clone()).or_default() += 1;
                let lease = Lease {
                    queue: self.clone(),
                    domain,
                };
                return (cmd, lease);
            }
            state = self
                .inner
                .available
                .wait(state)
                .expect("コマンドキューのMutexが破損しています");
        }
    }
}

/// 取り出すコマンドの位置。中断要求の来ているもの(すぐ終わるため)があればその先頭、
/// 無ければ、そのドメインの処理中のコマンドが一番少ないもののうち登録順で先頭。
fn pick(state: &State) -> Option<usize> {
    if let Some(index) = state.pending.iter().position(|(_, cmd)| is_cancelled(cmd)) {
        return Some(index);
    }
    state
        .pending
        .iter()
        .enumerate()
        .min_by_key(|(index, (domain, _))| (state.busy.get(domain).copied().unwrap_or(0), *index))
        .map(|(index, _)| index)
}

fn command_url(cmd: &Command) -> &str {
    match cmd {
        Command::RunTask { url, .. } => url,
    }
}

fn is_cancelled(cmd: &Command) -> bool {
    match cmd {
        Command::RunTask { cancel, .. } => cancel.load(Ordering::Relaxed),
    }
}

/// 振り分けの単位にするドメイン。`www.`の有無は同じサイトとして扱う。
/// URLとして解釈できなければURLそのものを使う(他と衝突させない)。
fn domain_key(url: &str) -> String {
    match url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    {
        Some(host) => host.strip_prefix("www.").map(str::to_string).unwrap_or(host),
        None => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;
    use tokio::sync::mpsc as tokio_mpsc;

    fn task(url: &str) -> (Command, Arc<AtomicBool>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (events, _) = tokio_mpsc::unbounded_channel();
        let cmd = Command::RunTask {
            url: url.to_string(),
            output_dir: PathBuf::new(),
            force: false,
            skip_known_listing: false,
            use_page_cache: false,
            excluded_urls: HashSet::new(),
            cancel: cancel.clone(),
            events,
        };
        (cmd, cancel)
    }

    fn send(queue: &CommandQueue, url: &str) -> Arc<AtomicBool> {
        let (cmd, cancel) = task(url);
        queue.send(cmd);
        cancel
    }

    #[test]
    fn domain_key_ignores_www_and_case() {
        assert_eq!(domain_key("https://WWW.Example.com/a"), "example.com");
        assert_eq!(domain_key("https://img.example.com/a"), "img.example.com");
        assert_eq!(domain_key("not a url"), "not a url");
    }

    /// 同じドメインのタスクが先に並んでいても、処理中のタスクが少ない別ドメインの
    /// タスクを先に渡す。どのドメインも処理中なら、同じドメインのタスクも渡す
    /// (上限は設けない)。
    #[test]
    fn prefers_domains_with_fewer_running_commands() {
        let queue = CommandQueue::new();
        send(&queue, "https://a.example/1");
        send(&queue, "https://a.example/2");
        send(&queue, "https://a.example/3");
        send(&queue, "https://b.example/1");

        let urls: Vec<_> = (0..4).map(|_| queue.next()).collect();
        let urls: Vec<_> = urls.iter().map(|(cmd, _)| command_url(cmd)).collect();
        assert_eq!(
            urls,
            [
                "https://a.example/1",
                "https://b.example/1",
                "https://a.example/2",
                "https://a.example/3"
            ]
        );
    }

    /// 処理が終わったドメインは、処理中の件数が減った分だけ優先される。
    #[test]
    fn finished_commands_no_longer_count_against_their_domain() {
        let queue = CommandQueue::new();
        send(&queue, "https://a.example/1");
        send(&queue, "https://b.example/1");
        let (_, lease_a) = queue.next();
        let (_, _lease_b) = queue.next();
        send(&queue, "https://b.example/2");
        send(&queue, "https://a.example/2");

        // どちらも1件処理中なので登録順。
        {
            let state = queue.lock();
            assert_eq!(
                command_url(&state.pending[pick(&state).unwrap()].1),
                "https://b.example/2"
            );
        }
        drop(lease_a);
        let (cmd, _) = queue.next();
        assert_eq!(command_url(&cmd), "https://a.example/2");
    }

    /// 空のキューで待っているワーカーは、コマンドが届くと受け取る。
    #[test]
    fn sending_wakes_a_waiting_worker() {
        let queue = CommandQueue::new();
        let waiter = {
            let queue = queue.clone();
            std::thread::spawn(move || command_url(&queue.next().0).to_string())
        };
        std::thread::sleep(Duration::from_millis(50));
        send(&queue, "https://a.example/1");
        assert_eq!(waiter.join().unwrap(), "https://a.example/1");
    }

    /// 中断要求の来た待機中のタスクは、他より先に取り出す。
    #[test]
    fn cancelled_commands_are_taken_first() {
        let queue = CommandQueue::new();
        send(&queue, "https://a.example/1");
        send(&queue, "https://b.example/1");
        let cancel = send(&queue, "https://a.example/2");

        cancel.store(true, Ordering::Relaxed);
        let (cmd, _) = queue.next();
        assert_eq!(command_url(&cmd), "https://a.example/2");
    }
}
