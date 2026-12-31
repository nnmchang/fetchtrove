//! スクレイピング処理の進捗をUI(CLIのプログレスバー/Web版のNDJSONイベント)へ
//! 通知するためのコールバック。
//!
//! HTTPリクエストと画像のダウンロードはホスト側([`crate::plugin_manager`])が
//! 行うため、進捗はホストがこのトレイトを呼んで報告する(プラグインは
//! `StepOutput::progress`でメッセージ/件数を返すだけで、これを直接は呼ばない)。
//! 表示方法は呼び出し側が自由に選べる。

use crate::model::WorkSummary;

pub trait ProgressReporter: Send + Sync {
    /// これから始まる処理の内容を表す短いメッセージを設定する
    /// (例: "画像をダウンロード中")。
    fn set_message(&self, message: &str);

    /// これから処理する件数(全体数)を設定し、進捗を0件目にリセットする。
    /// フェーズが変わるたびに呼び直してよい。
    fn set_total(&self, total: u64);

    /// 完了した件数を `delta` 件分進める。
    fn inc(&self, delta: u64);

    /// 実際にネットワークから取得したバイト数(1回のダウンロード分)を
    /// 報告する。ダウンロード速度表示のための累積用。
    fn report_bytes(&self, _bytes: u64) {}

    /// 利用者からの中断要求が来ているかどうか。ホストは件数の多いループ
    /// (一覧の巡回・ページ単位のダウンロード)の先頭でこれを確認し、`true`
    /// なら [`crate::model::ScraperError::Cancelled`] で打ち切る。
    fn should_cancel(&self) -> bool {
        false
    }

    /// `url` が過去のダウンロードで既に取得済みと確認できるかどうか。
    /// 新着順の一覧を先頭から辿るプラグインが、タスクの「一覧の巡回を差分のみに
    /// する」オプションが有効な場合に、既知のURLばかりのページに到達した時点で
    /// 巡回を打ち切るために使う。既定は常に`false`(=毎回全ページ巡回する)。
    fn is_known(&self, _url: &str) -> bool {
        false
    }

    /// `canonical_url`(`PluginManager::canonicalize`を通したURL)の作品を、利用者が削除して
    /// 取り直さないことにしているか。[`crate::download::download_shared`]が、取得の後と
    /// 作品を置く直前に確かめる(取得している間に削除されても、書き戻さないようにする)。
    /// 置く直前の確認は作品の書き換えのロックを取ったまま呼ぶので、軽い処理にすること。
    fn is_blocked(&self, _canonical_url: &str) -> bool {
        false
    }

    /// `url`(一覧の対象URL)の`page`番目のページについて、過去のクロールで
    /// キャッシュされた一覧があれば返す(タスクの「一覧のページキャッシュ」
    /// オプションが有効な場合のみ意味を持つ。既定は常に`None`=毎回ネットワーク
    /// から取得する)。
    ///
    /// `url`ごとに区別しないと、同じ出力先フォルダへ向く別タスク(=別URL)の
    /// ページキャッシュを誤って再利用してしまう。
    ///
    /// ⚠️ この最適化は、一覧に掲載される作品の**表示順がクロールをまたいで
    /// 変わらない**ことを前提にしている。新着順のように新規作品が先頭に
    /// 挿入される一覧では、既存作品が後続ページへ押し出されて同じページ番号でも
    /// 内容がずれるため、この前提が崩れる。有効にするかはタスクのオプション
    /// として呼び出し側が明示的に選ぶ。
    fn cached_page(&self, _url: &str, _page: u32) -> Option<Vec<WorkSummary>> {
        None
    }

    /// `url`(一覧の対象URL)の`page`番目のページで実際にネットワークから
    /// 取得した一覧を、次回以降の同じURLのクロールで[`Self::cached_page`]から
    /// 再利用できるよう保存する。空の一覧(=それ以上ページが存在しないことを
    /// 示す)を渡してもよい。既定は何もしない。
    fn cache_page(&self, _url: &str, _page: u32, _items: &[WorkSummary]) {}
}

/// 進捗報告が不要な場面(テスト等)向けの、何もしない実装。
pub struct NoopProgress;

impl ProgressReporter for NoopProgress {
    fn set_message(&self, _message: &str) {}
    fn set_total(&self, _total: u64) {}
    fn inc(&self, _delta: u64) {}
}
