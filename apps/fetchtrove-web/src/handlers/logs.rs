//! 管理者向けログ表示API。書き込みは`logging.rs`が一元管理しているので、
//! ここは読み取り専用。ログファイルは今のところローテーションしておらず
//! 無制限に育つ可能性があるため、末尾N行だけを返す(全件返すと肥大化した
//! ログでレスポンスが重くなるため)。

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use utoipa::IntoParams;

use crate::auth::AdminLogsAccess;
use crate::state::AppState;

const DEFAULT_LINES: usize = 500;
const MAX_LINES: usize = 5000;

#[derive(Deserialize, IntoParams)]
pub struct LogsQuery {
    lines: Option<usize>,
}

/// 末尾`lines`行(既定500、最大5000)を古い順で返す。ログファイルが
/// まだ存在しない場合(書き込み失敗/起動直後)は空配列を返す。
#[utoipa::path(
    get,
    path = "/api/admin/logs",
    tag = "logs",
    params(LogsQuery),
    responses((status = 200, description = "ログ行の配列(古い順)", body = [String])),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn tail(
    _admin: AdminLogsAccess,
    State(state): State<AppState>,
    Query(query): Query<LogsQuery>,
) -> Result<Json<Vec<String>>, StatusCode> {
    let requested = query.lines.unwrap_or(DEFAULT_LINES).clamp(1, MAX_LINES);
    let path = state.data_dir.join("fetchtrove-web.log");
    let lines = tokio::task::spawn_blocking(move || tail_lines(&path, requested))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(lines))
}

/// 末尾からファイルサイズに依存しない量だけ読み、末尾`requested`行を
/// 古い順で返す。以前は`std::fs::read_to_string`でファイル全体
/// (数百MBになりうる)を毎回メモリに展開してから末尾を切り出しており、
/// asyncハンドラの中で直接行っていたためランタイムをブロックしていた。
///
/// 末尾から`window`バイトだけ読んで行数を確認し、`requested`行に届かなければ
/// 窓を広げて読み直す(通常のログ行の長さなら大抵1回目の窓で足りる)。
fn tail_lines(path: &Path, requested: usize) -> Vec<String> {
    const INITIAL_WINDOW: u64 = 64 * 1024;

    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return Vec::new();
    };
    if len == 0 {
        return Vec::new();
    }

    let mut window = INITIAL_WINDOW.min(len);
    loop {
        let start = len.saturating_sub(window);
        if file.seek(SeekFrom::Start(start)).is_err() {
            return Vec::new();
        }
        let mut buf = Vec::with_capacity((len - start) as usize);
        if file.by_ref().take(len - start).read_to_end(&mut buf).is_err() {
            return Vec::new();
        }
        let text = String::from_utf8_lossy(&buf);
        let mut lines: Vec<&str> = text.lines().collect();
        // ファイル先頭から読んだのでなければ、窓の先頭は行の途中から
        // 始まっている可能性があるため、その不完全な1行は捨てる。
        if start > 0 && !lines.is_empty() {
            lines.remove(0);
        }

        if lines.len() >= requested || start == 0 {
            let from = lines.len().saturating_sub(requested);
            return lines[from..].iter().map(|s| s.to_string()).collect();
        }
        window = (window * 4).min(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_temp_log(name: &str, content: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("fetchtrove-test-logs-{name}-{}.log", std::process::id()));
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn returns_empty_for_missing_file() {
        let path = std::env::temp_dir().join("fetchtrove-test-logs-does-not-exist.log");
        assert_eq!(tail_lines(&path, 10), Vec::<String>::new());
    }

    #[test]
    fn returns_empty_for_empty_file() {
        let path = write_temp_log("empty", "");
        assert_eq!(tail_lines(&path, 10), Vec::<String>::new());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn returns_all_lines_when_fewer_than_requested() {
        let path = write_temp_log("short", "line1\nline2\nline3\n");
        assert_eq!(tail_lines(&path, 10), vec!["line1", "line2", "line3"]);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn returns_exact_tail_when_more_than_requested() {
        let content = (1..=10).map(|n| format!("line{n}")).collect::<Vec<_>>().join("\n");
        let path = write_temp_log("exact-tail", &content);
        assert_eq!(tail_lines(&path, 3), vec!["line8", "line9", "line10"]);
        std::fs::remove_file(&path).ok();
    }

    /// 初回の読み取り窓(64KiB)だけでは`requested`行に届かない場合、窓を
    /// 広げて読み直す分岐(`window = (window * 4).min(len)`)を通ることを
    /// 確認する。1行7バイト(`lNNNNN\n`)換算で64KiBには約9300行しか
    /// 入らないため、ファイル全体2万行・要求15000行なら初回窓では
    /// 足りず最低1回は窓を広げる必要がある。
    #[test]
    fn expands_the_window_when_the_first_pass_is_not_enough() {
        let content = (1..=20000).map(|n| format!("l{n:05}")).collect::<Vec<_>>().join("\n");
        let path = write_temp_log("expand-window", &content);
        let result = tail_lines(&path, 15000);
        assert_eq!(result.len(), 15000);
        assert_eq!(result.first().unwrap(), "l05001");
        assert_eq!(result.last().unwrap(), "l20000");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn requesting_more_lines_than_the_file_has_returns_everything() {
        let content = (1..=50).map(|n| format!("line{n}")).collect::<Vec<_>>().join("\n");
        let path = write_temp_log("more-than-available", &content);
        let result = tail_lines(&path, 5000);
        assert_eq!(result.len(), 50);
        assert_eq!(result.first().unwrap(), "line1");
        assert_eq!(result.last().unwrap(), "line50");
        std::fs::remove_file(&path).ok();
    }
}
