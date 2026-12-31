import { useEffect, useState } from 'react'

/**
 * `flag`が`delayMs`以上trueのままだったときだけtrueを返す(falseに戻るのは即時)。
 * すぐ終わる読み込みで「読み込み中」表示が一瞬だけ出てチラつくのを防ぐ。
 */
export function useDelayedFlag(flag: boolean, delayMs: number): boolean {
  const [elapsed, setElapsed] = useState(false)

  useEffect(() => {
    if (!flag) return
    const id = setTimeout(() => setElapsed(true), delayMs)
    return () => {
      clearTimeout(id)
      setElapsed(false)
    }
  }, [flag, delayMs])

  return flag && elapsed
}
