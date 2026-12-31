import ProgressBar from '../../components/ui/ProgressBar'
import type { RunningTaskState } from '../../taskManager'
import { ACCENT } from './style'

const LABEL_ROW = { display: 'flex', justifyContent: 'space-between', fontSize: 11, marginBottom: 3 } as const

/** 実行中の進捗バー。フェーズによって表示を変える。
 *
 * - 検索/一覧展開フェーズ(ダウンロード対象の件数がまだ確定していない):
 *   「ページスクレイプ」(検索結果ページの走査)の1本だけ。合計が
 *   分かるまでは動くバー(不確定表示)にする。
 * - ダウンロードフェーズ(件数確定後): 「全体」(何件処理したか)を主バー
 *   (太め)にし、「今の作品」(ページ進捗)はその下に細く添える。次の作品の
 *   ページ数が分かるまでは0/0と出さず、動くバー+「準備中…」にする。 */
export default function TaskProgressBars({ running }: { running: RunningTaskState }) {
  const { itemProgress, pageProgress, searchProgress } = running

  if (itemProgress) {
    const pagesKnown = pageProgress != null && pageProgress.total > 0
    return (
      <div style={{ marginTop: 6 }}>
        <div style={{ ...LABEL_ROW, fontSize: 12, fontWeight: 600 }}>
          <span>全体</span>
          <span>
            {itemProgress.current} / {itemProgress.total} 件
          </span>
        </div>
        <ProgressBar current={itemProgress.current} total={itemProgress.total} color={ACCENT} label="全体の進捗" />
        <div style={{ ...LABEL_ROW, color: 'var(--text-tertiary)', marginTop: 6, marginBottom: 2 }}>
          <span>今の作品</span>
          <span>{pagesKnown ? `${pageProgress.current} / ${pageProgress.total} ページ` : '準備中…'}</span>
        </div>
        <div style={{ opacity: 0.85 }}>
          {pagesKnown ? (
            <ProgressBar current={pageProgress.current} total={pageProgress.total} color="#c4b5fd" label="今の作品のページ進捗" />
          ) : (
            <ProgressBar current={0} total={0} indeterminate color="#c4b5fd" label="今の作品のページ進捗" />
          )}
        </div>
      </div>
    )
  }

  const searchKnown = searchProgress != null && searchProgress.total > 0
  return (
    <div style={{ marginTop: 6 }}>
      <div style={LABEL_ROW}>
        <span>ページスクレイプ</span>
        <span>{searchKnown ? `${searchProgress.current} / ${searchProgress.total}` : '準備中…'}</span>
      </div>
      {searchKnown ? (
        <ProgressBar current={searchProgress.current} total={searchProgress.total} color="#6ee7b7" label="ページスクレイプの進捗" />
      ) : (
        <ProgressBar current={0} total={0} indeterminate color="#6ee7b7" label="ページスクレイプの進捗" />
      )}
    </div>
  )
}
