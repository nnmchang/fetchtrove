import { useEffect, useRef, type ReactNode } from 'react'

/**
 * 画面中央にポップアップ表示する汎用モーダル。背景クリックとEscapeキーで
 * 閉じる。見出しや閉じるボタンなど内側の見た目は呼び出し側に任せる
 * (DetailPanel等、既存の「右上に×ボタン」パターンと合わせやすいように)。
 *
 * ネイティブの`<dialog>` + `showModal()`を使う。以前は`position:fixed`の
 * ただのdivで、キーボード操作ではTabが背景の要素へ抜けていき、閉じても
 * 元の要素にフォーカスが戻らず、スクリーンリーダーには「モーダルが
 * 開いた」ことすら伝わらなかった。ネイティブ`<dialog>`は
 * フォーカストラップ・Escapeでの閉鎖・`::backdrop`・背景のinert化・
 * 閉じた後のフォーカス復帰をすべてブラウザ実装で行ってくれる
 * (`role="dialog"`/`aria-modal`も要素自体が暗黙に持つため、明示指定は
 * 不要)。
 */
export default function Modal({
  onClose,
  children,
  width = 480,
  ariaLabel,
}: {
  onClose: () => void
  children: ReactNode
  width?: number
  /** スクリーンリーダー向けのモーダルの名前。中に見出しが無い/分かり
   * にくい場合に指定する(無指定なら中身がそのまま読み上げられる)。 */
  ariaLabel?: string
}) {
  const dialogRef = useRef<HTMLDialogElement>(null)

  useEffect(() => {
    const dialog = dialogRef.current
    if (!dialog) return
    if (!dialog.open) dialog.showModal()
  }, [])

  return (
    <dialog
      ref={dialogRef}
      className="app-modal"
      aria-label={ariaLabel}
      onClick={(e) => {
        // `<dialog>`自体(=背景部分)をクリックした場合だけ閉じる。中身は
        // 内側のdivが受けるため、そちらのクリックはここまで来ない。
        // `close`イベント経由でstateに反映するのではなく、ここで直接
        // `onClose`を呼ぶ(下のonCancelも同様)。`dialog.close()`が発火
        // させる`close`イベントは仕様上は同期発火のはずだが、実際には
        // タイミングに依存するらしく届かないことがあり(要検証だが、
        // React 18のStrictMode二重実行と絡むと開いた直後に誤って
        // `onClose`が呼ばれるレースにもなり得た)、状態同期をイベント任せ
        // にせず呼び出し側で確実に行う。
        if (e.target === dialogRef.current) {
          dialogRef.current?.close()
          onClose()
        }
      }}
      onCancel={(e) => {
        // Escapeキーで発火する`cancel`イベント。デフォルト動作(close)は
        // そのまま許可しつつ、`onClose`はここで直接呼ぶ。中にある
        // `<input type="file">`でファイル選択をやめたときの`cancel`も
        // ここまで伝わるため、`<dialog>`自体のものだけを見る。
        if (e.target !== dialogRef.current) return
        e.stopPropagation()
        onClose()
      }}
      style={{
        width,
        maxWidth: '100%',
        maxHeight: '85vh',
        padding: 0,
        border: 'none',
        borderRadius: 12,
        background: 'var(--surface)',
        color: 'var(--text)',
        boxShadow: '0 20px 60px rgba(0,0,0,0.3)',
      }}
    >
      <div onClick={(e) => e.stopPropagation()} style={{ padding: 20, overflow: 'auto', maxHeight: '85vh' }}>
        {children}
      </div>
    </dialog>
  )
}
