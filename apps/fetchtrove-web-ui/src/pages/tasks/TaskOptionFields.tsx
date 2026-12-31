import { inputStyle } from '../../styles'
import type { TaskOptions } from '../../api'

/**
 * タスクの実行オプション(上書き・自動実行・一覧の巡回方法など)のチェック
 * ボックス群。単体の作成/編集フォームと「URLから一括登録」で共通。
 */
export default function TaskOptionFields({
  options,
  onChange,
}: {
  options: Omit<TaskOptions, 'outputDir'>
  onChange: (patch: Partial<TaskOptions>) => void
}) {
  return (
    <div style={{ display: 'flex', gap: 16, alignItems: 'center', flexWrap: 'wrap' }}>
      <label style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 13 }}>
        <input type="checkbox" checked={options.force} onChange={(e) => onChange({ force: e.target.checked })} />
        既存でも上書き
      </label>
      <label style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 13 }}>
        <input type="checkbox" checked={options.autoRun} onChange={(e) => onChange({ autoRun: e.target.checked })} />
        自動実行を有効にする
      </label>
      <label
        style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 13 }}
        title="新着順の一覧ページを先頭から辿り、既にダウンロード済みの作品ばかりのページに到達したら巡回を打ち切ります(対応しているサイトでのみ有効)"
      >
        <input
          type="checkbox"
          checked={options.skipKnownListing}
          onChange={(e) => onChange({ skipKnownListing: e.target.checked })}
        />
        一覧の巡回を差分のみにする
      </label>
      <label
        style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 13 }}
        title="一覧の巡回中に取得したページをキャッシュし、次回以降は同じページ番号をキャッシュから読み込みます(対応しているサイトでのみ有効)。一覧の表示順がクロールをまたいで変わらない場合のみ有効にしてください(新着順で新規作品が先頭に挿入される一覧では古い内容を拾ってしまうことがあります)"
      >
        <input
          type="checkbox"
          checked={options.usePageCache}
          onChange={(e) => onChange({ usePageCache: e.target.checked })}
        />
        一覧ページをキャッシュする
      </label>
      <label
        style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 13 }}
        title="保存した作品の本文にMega・Rapidgator等へのリンクがあれば、設定画面で設定したデブリッドサービス(AllDebrid/Real-Debrid)経由でダウンロードします。ファイルは作品の隣の「作品名.files」フォルダに保存されます"
      >
        <input
          type="checkbox"
          checked={options.downloadExternalLinks}
          onChange={(e) => onChange({ downloadExternalLinks: e.target.checked })}
        />
        外部リンク(Mega等)もダウンロードする
      </label>
      {options.autoRun && (
        <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 13 }}>
          実行間隔:
          <input
            type="number"
            min={1}
            value={options.intervalMinutes}
            onChange={(e) => onChange({ intervalMinutes: Math.max(1, Number(e.target.value) || 1) })}
            style={{ ...inputStyle, width: 70, padding: '5px 8px' }}
          />
          分
        </label>
      )}
    </div>
  )
}
