import type { SpreadMode } from './types'

/** 見開き判定に必要な、`ViewerPage`の状態のうちこのモジュールが参照する部分。 */
export interface SpreadConfig {
  pageCount: number
  spreadMode: SpreadMode
  /** 表紙を単独表示するか(trueなら対は2ページ目から始まる)。 */
  coverAlone: boolean
  /** 右綴じ(RTL)か。`stepPage`の進行方向に影響する。 */
  rtl: boolean
  /** ページ(1始まり)が横長かどうか。`index0`は0始まりのページ番号。 */
  isWide: (index0: number) => boolean
}

/** ページnが「対の先頭」になり得る位置かどうか(構造上のパリティ)。
 * 表紙を単独表示する場合、表紙(1)は除外され、対は2ページ目から
 * 始まる(2-3, 4-5, ...)。しない場合は1ページ目から(1-2, 3-4, ...)。 */
export function isPairStart(n: number, coverAlone: boolean): boolean {
  if (coverAlone) return n > 1 && n % 2 === 0
  return n % 2 === 1
}

export function isSpread(n: number, config: SpreadConfig): boolean {
  const { spreadMode, pageCount, coverAlone, isWide } = config
  if (spreadMode === 'single' || pageCount === 0) return false
  if (n >= pageCount) return false
  if (!isPairStart(n, coverAlone)) return false
  // 「見開き固定」はユーザーが明示的に強制しているので、横長ページ
  // (単独スキャンの見開き)かどうかに関わらず常にペア表示する。
  // 自動判定モードだけが横長ページを避ける。
  if (spreadMode === 'spread') return true
  return !isWide(n - 1) && !isWide(n)
}

export function clampPage(n: number, pageCount: number): number {
  return Math.min(Math.max(pageCount, 1), Math.max(1, n))
}

/** 対の後半(例: 表紙単独時の3ページ目)へ直接ジャンプしようとした場合は、
 * 対の先頭(2ページ目)に揃えてからペア表示する。 */
export function goToPage(n: number, config: SpreadConfig): number {
  const target = clampPage(n, config.pageCount)
  if (target > 1 && !isPairStart(target, config.coverAlone)) {
    const prevStart = target - 1
    if (isPairStart(prevStart, config.coverAlone) && isSpread(prevStart, config)) {
      return prevStart
    }
  }
  return target
}

export function stepPage(current: number, dir: number, config: SpreadConfig): number {
  const forward = config.rtl ? -dir : dir
  return goToPage(current + forward * (isSpread(current, config) ? 2 : 1), config)
}
