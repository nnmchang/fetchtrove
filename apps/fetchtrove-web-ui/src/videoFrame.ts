// 切り出す画像の最大辺(px)。サーバーが一覧用にさらに縮小する。
const MAX_DIM = 640
// 読み込みが進まない動画で、保存を待たせ続けないための上限。
const TIMEOUT_MS = 10_000

/**
 * 動画ファイルの1秒の位置(短い動画では中ほど)のフレームをJPEGにする。ブラウザが
 * 再生できない形式などで取り出せなければ`null`。
 */
export async function captureVideoFrame(file: File): Promise<Blob | null> {
  const video = document.createElement('video')
  video.muted = true
  video.playsInline = true
  video.preload = 'auto'
  const url = URL.createObjectURL(file)
  try {
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('timeout')), TIMEOUT_MS)
      video.onloadeddata = () => {
        // 長さが分からない動画では`Infinity`になる。
        video.currentTime = Math.min(1, video.duration / 2 || 0)
      }
      video.onseeked = () => {
        clearTimeout(timer)
        resolve()
      }
      video.onerror = () => {
        clearTimeout(timer)
        reject(new Error('unsupported'))
      }
      video.src = url
    })
    const { videoWidth: width, videoHeight: height } = video
    if (!width || !height) return null
    const scale = Math.min(1, MAX_DIM / Math.max(width, height))
    const canvas = document.createElement('canvas')
    canvas.width = Math.max(1, Math.round(width * scale))
    canvas.height = Math.max(1, Math.round(height * scale))
    canvas.getContext('2d')?.drawImage(video, 0, 0, canvas.width, canvas.height)
    return await new Promise((resolve) => canvas.toBlob(resolve, 'image/jpeg', 0.9))
  } catch {
    return null
  } finally {
    video.removeAttribute('src')
    video.load()
    URL.revokeObjectURL(url)
  }
}
