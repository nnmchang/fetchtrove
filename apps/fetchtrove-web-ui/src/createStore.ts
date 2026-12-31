// 画面(Reactコンポーネント)のライフサイクルから切り離して状態を保持する、
// モジュール単位のストアを作るための小さなファクトリ。
//
// この方式を使う理由: 例えばダウンロード進行中に別タブへ移動して ScrapePage が
// アンマウントされても、進捗表示が消えずに続くようにしたい。状態をコンポーネント
// の外(モジュール)に置き、`useSyncExternalStore` で購読することでこれを実現する。
//
// downloadManager / scrapeManager / libraryManager / taskManager が同じ仕組みを
// 必要とするため、購読・通知まわりの定型コードをここへ集約している。

import { useSyncExternalStore } from 'react'

export interface Store<T> {
  /** コンポーネントから購読する。状態が変わると再レンダリングされる。 */
  useStore: () => T
  /** 購読せず現在値だけ読む(イベントハンドラ内など)。 */
  getState: () => T
  /** 部分更新して購読者へ通知する。 */
  setState: (patch: Partial<T>) => void
}

export function createStore<T extends object>(initialState: T): Store<T> {
  let state = initialState
  const listeners = new Set<() => void>()

  const getState = (): T => state

  const setState = (patch: Partial<T>): void => {
    state = { ...state, ...patch }
    listeners.forEach((listener) => listener())
  }

  const subscribe = (listener: () => void): (() => void) => {
    listeners.add(listener)
    return () => {
      listeners.delete(listener)
    }
  }

  const useStore = (): T => useSyncExternalStore(subscribe, getState)

  return { useStore, getState, setState }
}
