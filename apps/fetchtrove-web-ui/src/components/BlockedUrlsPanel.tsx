import { useCallback, useEffect, useRef, useState, type CSSProperties } from 'react'
import * as api from '../api'
import { smallButtonStyle } from '../styles'
import type { BlockedUrl } from '../types'

/**
 * 再収集をブロックしているURLの一覧(ゴミ箱の画面のタブ)。
 *
 * 解除したURLを登録し直す手段は画面に無い。ダブルクリックの2回目が別のURLに当たらないよう、
 * 解除した行は次に開くまで「解除済み」として残し、結果やエラーも行の位置がずれない所に出す。
 */
export default function BlockedUrlsPanel() {
  const [urls, setUrls] = useState<BlockedUrl[] | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  /** 解除できなかったURLと、その理由。 */
  const [failures, setFailures] = useState<ReadonlyMap<string, string>>(new Map())
  const [unblocked, setUnblocked] = useState<ReadonlySet<string>>(new Set())
  const [unblocking, setUnblocking] = useState<ReadonlySet<string>>(new Set())
  const [message, setMessage] = useState('')
  const listRef = useRef<HTMLUListElement>(null)

  const load = useCallback(
    () =>
      api
        .listBlockedUrls()
        .then(setUrls)
        .catch((e) => setLoadError(`一覧を読み込めませんでした: ${(e as Error).message}`)),
    [],
  )
  useEffect(() => {
    void load()
  }, [load])

  const unblock = async ({ url, title }: BlockedUrl, button: HTMLButtonElement, byKeyboard: boolean) => {
    if (unblocking.has(url)) return
    setUnblocking((current) => new Set(current).add(url))
    setMessage('')
    try {
      await api.unblockUrl(url)
      // ボタンが消えてもキーボードで続けられるよう、次の行のボタンに移る。マウスで押したときは、
      // スクロールして別の行がカーソルの下に来ないようにする。
      if (document.activeElement === button) {
        const buttons = [...(listRef.current?.querySelectorAll('button') ?? [])]
        const index = buttons.indexOf(button)
        const next = buttons[index + 1] ?? buttons[index - 1] ?? listRef.current
        next?.focus({ preventScroll: !byKeyboard })
      }
      setUnblocked((current) => new Set(current).add(url))
      setFailures((current) => new Map([...current].filter(([u]) => u !== url)))
      setMessage(`「${title}」のブロックを解除しました。`)
    } catch (e) {
      setFailures((current) => new Map(current).set(url, `解除できませんでした: ${(e as Error).message}`))
    }
    setUnblocking((current) => new Set([...current].filter((u) => u !== url)))
  }

  return (
    <>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        ゴミ箱へ移した作品を、タスクが再びダウンロードしないようにしているURLです。解除すると、再び収集できるようになります。
      </div>
      {loadError && (
        <div role="alert" style={{ color: 'var(--danger)', fontSize: 13, overflowWrap: 'anywhere' }}>
          {loadError}
        </div>
      )}
      {/* 画面では行の「解除済み」で分かるため、読み上げだけに使う。 */}
      <div role="status" style={visuallyHiddenStyle}>
        {message}
      </div>
      {!urls &&
        (loadError ? (
          <button
            onClick={() => {
              setLoadError(null)
              void load()
            }}
            style={{ ...smallButtonStyle, alignSelf: 'flex-start' }}
          >
            もう一度読み込む
          </button>
        ) : (
          <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>読み込み中...</div>
        ))}
      {urls?.length === 0 && <div style={noticeStyle}>ブロックしているURLはありません。</div>}
      {urls && urls.length > 0 && (
        <ul ref={listRef} tabIndex={-1} aria-label="ブロックしているURL" style={listStyle}>
          {urls.map((blocked) => {
            const done = unblocked.has(blocked.url)
            const failure = failures.get(blocked.url)
            return (
              <li key={blocked.url} data-testid={done ? 'unblocked-url-row' : 'blocked-url-row'} style={rowStyle}>
                <div style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column', gap: 4 }}>
                  <span style={{ fontSize: 14, fontWeight: 600, overflowWrap: 'anywhere' }}>{blocked.title}</span>
                  <a
                    href={blocked.url}
                    target="_blank"
                    rel="noreferrer noopener"
                    style={{ fontSize: 12, color: 'var(--text-secondary)', overflowWrap: 'anywhere' }}
                  >
                    {blocked.url}
                  </a>
                  <span style={{ fontSize: 11, color: 'var(--text-tertiary)' }}>
                    ブロックした日時: {new Date(blocked.createdAt * 1000).toLocaleString()}
                  </span>
                  {failure !== undefined && (
                    <span role="alert" style={{ fontSize: 12, color: 'var(--danger)', overflowWrap: 'anywhere' }}>
                      {failure}
                    </span>
                  )}
                </div>
                {/* `disabled`にするとフォーカスが外れるため、見た目だけ変えて二重の送信は処理側で防ぐ。 */}
                {done ? (
                  <span style={{ padding: '7px 0', fontSize: 12, color: 'var(--text-tertiary)', flexShrink: 0 }}>解除済み</span>
                ) : (
                  <button
                    // `detail`は、キーボードで押したときだけ0になる。
                    onClick={(e) => void unblock(blocked, e.currentTarget, e.detail === 0)}
                    // 押し続けたとき、フォーカスが移った先の行まで解除しない。
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && e.repeat) e.preventDefault()
                    }}
                    aria-disabled={unblocking.has(blocked.url)}
                    aria-label={`${blocked.title}のブロックを解除`}
                    style={{ ...smallButtonStyle, flexShrink: 0, opacity: unblocking.has(blocked.url) ? 0.6 : 1 }}
                  >
                    解除
                  </button>
                )}
              </li>
            )
          })}
        </ul>
      )}
    </>
  )
}

const noticeStyle: CSSProperties = {
  padding: 12,
  border: '1px solid var(--border)',
  borderRadius: 10,
  background: 'var(--surface)',
  fontSize: 13,
  color: 'var(--text-secondary)',
}

const visuallyHiddenStyle: CSSProperties = {
  position: 'absolute',
  width: 1,
  height: 1,
  overflow: 'hidden',
  clipPath: 'inset(50%)',
  whiteSpace: 'nowrap',
}

const listStyle: CSSProperties = {
  listStyle: 'none',
  margin: 0,
  padding: 0,
  border: '1px solid var(--border)',
  borderRadius: 10,
  background: 'var(--surface)',
  overflow: 'hidden',
}

const rowStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'flex-start',
  gap: 8,
  padding: '10px 12px',
  borderTop: '1px solid var(--border)',
  marginTop: -1,
}
