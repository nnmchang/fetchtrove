// 作品を開いたときの表示設定と開始ページを決める。
//
// 漫画向けの既定値(右→左・見開きの自動判定)は、動画作品では意味が無い
// (動画1本とサムネイルが見開きで並んだり、左右が逆になったりする)。
// この作品の表示設定がまだ一度も保存されていない場合に限り、作品の中身に
// 合わせた既定値にする。利用者が一度でも選んで保存した設定は尊重する。

import type { SpreadMode, ViewerSettings, WorkPageRef } from './types'

export interface InitialView {
  spreadMode: SpreadMode
  rtl: boolean
  /** 開始ページ(1始まり)。 */
  page: number
}

/** 保存済みの設定がサーバーの既定値のまま(=一度も変更されていない)か。 */
export function isUntouchedSettings(settings: ViewerSettings, defaults: ViewerSettings): boolean {
  return (
    settings.spreadMode === defaults.spreadMode &&
    settings.railPos === defaults.railPos &&
    settings.rtl === defaults.rtl &&
    settings.coverAlone === defaults.coverAlone &&
    settings.railCollapsed === defaults.railCollapsed
  )
}

export function initialView(
  pages: WorkPageRef[],
  settings: ViewerSettings,
  defaults: ViewerSettings,
  isMobile: boolean,
): InitialView {
  const untouched = isUntouchedSettings(settings, defaults)
  const firstVideo = pages.findIndex((p) => p.isVideo)
  const hasVideo = firstVideo >= 0

  // 動画を含む作品は単ページ・左→右で開く。スマホ幅も見開きが実用的で
  // ないため単ページにする(いずれも設定が未変更の場合だけ)。
  const spreadMode: SpreadMode = untouched && (hasVideo || isMobile) ? 'single' : settings.spreadMode
  const rtl = untouched && hasVideo ? false : settings.rtl

  // 続きから読む: 保存済みの最終閲覧ページがあればそこから。無ければ、動画を
  // 含む作品は最初の動画(先頭はサムネイル用の静止画のことが多い)、それ以外は
  // 1ページ目から。ページ数が減っていた場合(再スクレイプ等)に備えてクランプする。
  const fallback = hasVideo ? firstVideo + 1 : 1
  const resume = settings.lastReadPage ?? fallback
  const page = Math.min(Math.max(resume, 1), Math.max(pages.length, 1))

  return { spreadMode, rtl, page }
}
