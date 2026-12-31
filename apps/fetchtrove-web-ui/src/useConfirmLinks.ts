import { useEffect } from 'react'
import { confirmLeave, hasUnsaved } from './workAppendManager'

/**
 * 保存していないファイルやページの編集がある間、リンクで別の画面へ移る前に確認する。`BrowserRouter`では
 * `useBlocker`を使えないため、ルーターより先にクリックを受け取る。ブラウザの「戻る」は
 * 止められないが、ファイルの仮登録は残るので、同じ作品を選び直せば続けられる
 * (ページの編集は失われる)。
 */
export function useConfirmLinks() {
  useEffect(() => {
    const onClick = (e: MouseEvent) => {
      if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
      const link = e.target instanceof Element ? e.target.closest<HTMLAnchorElement>('a[href]') : null
      if (!link || link.hasAttribute('download') || (link.target && link.target !== '_self')) return
      if (!hasUnsaved() || confirmLeave(null)) return
      e.preventDefault()
      e.stopPropagation()
    }
    document.addEventListener('click', onClick, true)
    return () => document.removeEventListener('click', onClick, true)
  }, [])
}
