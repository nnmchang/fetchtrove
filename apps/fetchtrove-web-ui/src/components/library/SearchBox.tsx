import { useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { applyCompletion, completionAt, completionSuggestions, type IndexedName } from '../../searchQuery'
import { BORDER, inputStyle } from '../../styles'
import type { SourceGroup } from '../../types'

/** 検索欄に書ける書き方(入力欄にマウスを載せると出す)。 */
const SYNTAX_HELP = [
  '空白で区切った語をすべて含む作品を探します。',
  '何も付けない語: タイトル・タグ・作者のどれかに含む',
  'title:〜 / tag:〜 / author:〜: その項目に含む(タイトル: / タグ: / 作者: でも可)',
  '-tag:〜: その条件に一致する作品を除く',
  'tag:=〜: タグ全体と一致するものだけ',
  'tag:"Blue Archive": 空白を含む語は "" で囲む',
  'source:〜: 取得元のURLに含む(source:=example.com でホスト名と一致。取得元: / サイト: でも可)',
  'has:video / has:description / has:link: 動画を含む / 概要文がある / 外部リンクがある',
  'is:manga / is:illustration / is:video: 作品種別',
].join('\n')

const LISTBOX_ID = 'library-search-suggestions'

/**
 * 作品一覧の検索欄。`tag:`・`author:`・`source:`・`has:`・`is:`の語を入力している間は、その位置に
 * タグ・作者・取得元・値の候補(タグ・作者は作品の多い順で、作品数付き)を出して補完する(↑↓で選び、Enter/Tabで確定、Escapeで閉じる)。
 * 項目名の無い語では、項目名(`so`→`source:`)や一致するタグ・取得元等を候補に出す。
 * この候補は最初は選ばずにおき(Enterは入力どおりの検索)、↑↓で選ぶかTabで先頭を確定する。
 *
 * `onChange`は入力のたび、`onCommit`は候補の確定・Enterなど、すぐに検索し直して
 * よいときに呼ぶ。
 */
export default function SearchBox({
  value,
  onChange,
  onCommit,
  tags,
  authors,
  sources,
  style,
}: {
  value: string
  onChange: (value: string) => void
  onCommit: (value: string) => void
  tags: readonly IndexedName[]
  authors: readonly IndexedName[]
  sources: readonly SourceGroup[]
  style?: CSSProperties
}) {
  const inputRef = useRef<HTMLInputElement>(null)
  // フォーカスが無ければ`null`(候補を出さない)。
  const [caret, setCaret] = useState<number | null>(null)
  // 選んでいる候補の位置。`null`なら既定(値の補完なら先頭、項目名の無い語なら未選択)。
  const [highlight, setHighlight] = useState<number | null>(null)
  const [dismissed, setDismissed] = useState(false)
  // 候補を確定した後に置くカーソル位置(値が反映されてから置く)。
  const [pendingCaret, setPendingCaret] = useState<number | null>(null)

  const completion = caret === null ? null : completionAt(value, caret)
  const suggestions = useMemo(
    () => (completion ? completionSuggestions(completion, { tags, authors, sources }) : []),
    // `completion`は毎回作り直されるため、中身の値で比べる。
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [tags, authors, sources, completion?.field, completion?.partial, completion?.start],
  )
  const open = !dismissed && suggestions.length > 0
  const active = Math.min(highlight ?? (completion?.field === 'any' ? -1 : 0), suggestions.length - 1)

  useLayoutEffect(() => {
    if (pendingCaret === null) return
    inputRef.current?.setSelectionRange(pendingCaret, pendingCaret)
    setCaret(pendingCaret)
    setPendingCaret(null)
  }, [pendingCaret, value])

  const choose = (choice: string) => {
    if (!completion) return
    const next = applyCompletion(value, completion, choice)
    onCommit(next.query)
    setPendingCaret(next.caret)
    setHighlight(null)
  }

  const syncCaret = (input: HTMLInputElement) => setCaret(input.selectionStart ?? input.value.length)

  return (
    <div style={{ position: 'relative', ...style }}>
      <input
        ref={inputRef}
        value={value}
        onChange={(e) => {
          onChange(e.target.value)
          syncCaret(e.target)
          setDismissed(false)
          setHighlight(null)
        }}
        onSelect={(e) => syncCaret(e.currentTarget)}
        onFocus={(e) => syncCaret(e.currentTarget)}
        onBlur={() => setCaret(null)}
        onKeyDown={(e) => {
          if (open) {
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
              e.preventDefault()
              const step = e.key === 'ArrowDown' ? 1 : -1
              // 未選択(-1)から↓なら先頭、↑なら末尾。
              const from = active < 0 ? (step > 0 ? -1 : 0) : active
              setHighlight((from + step + suggestions.length) % suggestions.length)
              return
            }
            if ((e.key === 'Enter' && active >= 0) || e.key === 'Tab') {
              e.preventDefault()
              choose(suggestions[Math.max(active, 0)].value)
              return
            }
            if (e.key === 'Escape') {
              e.preventDefault()
              setDismissed(true)
              return
            }
          }
          if (e.key === 'Enter') {
            setDismissed(true)
            onCommit(value)
          }
        }}
        placeholder="タイトル・タグ・作者で検索(tag:〜 / author:〜 で項目を指定)"
        title={SYNTAX_HELP}
        aria-label="検索"
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={open}
        aria-controls={LISTBOX_ID}
        aria-activedescendant={open && active >= 0 ? `${LISTBOX_ID}-${active}` : undefined}
        style={{ ...inputStyle, width: '100%', boxSizing: 'border-box' }}
      />
      {open && (
        <ul
          id={LISTBOX_ID}
          role="listbox"
          aria-label={
            completion?.field === 'tag'
              ? 'タグの候補'
              : completion?.field === 'author'
                ? '作者の候補'
                : completion?.field === 'source'
                ? '取得元の候補'
                : completion?.field === 'any'
                  ? '検索語の候補'
                  : '値の候補'
          }
          style={{
            position: 'absolute',
            top: 'calc(100% + 2px)',
            left: 0,
            right: 0,
            zIndex: 20,
            margin: 0,
            padding: 4,
            listStyle: 'none',
            background: 'var(--surface)',
            border: BORDER,
            borderRadius: 6,
            boxShadow: '0 4px 12px rgba(0, 0, 0, 0.15)',
            maxHeight: 260,
            overflowY: 'auto',
          }}
        >
          {suggestions.map((suggestion, i) => (
            <li
              key={suggestion.value}
              id={`${LISTBOX_ID}-${i}`}
              role="option"
              aria-selected={i === active}
              // 入力欄からフォーカスを外さない(外すと候補が閉じる)。
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => choose(suggestion.value)}
              onMouseEnter={() => setHighlight(i)}
              style={{
                display: 'flex',
                alignItems: 'baseline',
                gap: 8,
                padding: '4px 8px',
                borderRadius: 4,
                fontSize: 13,
                cursor: 'pointer',
                background: i === active ? 'var(--accent-soft-bg)' : 'transparent',
                color: i === active ? 'var(--accent-soft-text)' : 'var(--text)',
              }}
            >
              <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {suggestion.label}
              </span>
              {(suggestion.description || suggestion.count !== undefined) && (
                <span style={{ marginLeft: 'auto', flexShrink: 0, fontSize: 11, color: 'var(--text-secondary)' }}>
                  {[suggestion.description, suggestion.count?.toLocaleString()].filter(Boolean).join(' · ')}
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
