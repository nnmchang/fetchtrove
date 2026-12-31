import type { Locator } from '@playwright/test'

/**
 * パソコンからファイルを`target`へドロップしたのと同じイベントを送る。
 * `over`は、`target`までに通る要素。
 * (ページ内で作った`DataTransfer`では、フォルダは再現できない。)
 */
export async function dropFiles(target: Locator, files: { name: string; body?: string }[], over: Locator[] = []) {
  const dataTransfer = await target.page().evaluateHandle((list) => {
    const data = new DataTransfer()
    for (const { name, body } of list) data.items.add(new File([body ?? name], name, { lastModified: 1 }))
    return data
  }, files)
  for (const passed of [...over, target]) await passed.dispatchEvent('dragover', { dataTransfer })
  await target.dispatchEvent('drop', { dataTransfer })
}
