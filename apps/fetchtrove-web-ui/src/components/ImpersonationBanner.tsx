import { LogOut } from 'lucide-react'
import { useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { stopImpersonating } from '../authManager'
import { confirmLeave } from '../workAppendManager'
import type { ImpersonatorInfo } from '../types'

/** 管理者による代理ログイン中、画面最上部に常時表示する警告バー。
 * なりすまし中はサイドバーの管理者向けメニューが対象ユーザーの権限に
 * 従って消えてしまうため、元の管理者に戻る手段をここに常設する。 */
export default function ImpersonationBanner({
  impersonatedBy,
  targetUsername,
}: {
  impersonatedBy: ImpersonatorInfo
  targetUsername: string
}) {
  const navigate = useNavigate()
  const [pending, setPending] = useState(false)

  const stop = async () => {
    if (!confirmLeave(null)) return
    setPending(true)
    try {
      await stopImpersonating()
      await navigate('/admin/users')
    } finally {
      setPending(false)
    }
  }

  return (
    <div
      style={{
        flexShrink: 0,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        gap: 12,
        padding: '8px 16px',
        background: 'var(--warning-soft-bg)',
        color: 'var(--warning-soft-text)',
        fontSize: 13,
        borderBottom: '1px solid var(--warning)',
      }}
    >
      <span>
        <strong>{impersonatedBy.username}</strong>として<strong>{targetUsername}</strong>に代理ログイン中
      </span>
      <button
        onClick={() => void stop()}
        disabled={pending}
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: 4,
          padding: '3px 10px',
          borderRadius: 6,
          border: '1px solid var(--warning-soft-text)',
          background: 'transparent',
          color: 'inherit',
          cursor: pending ? 'default' : 'pointer',
          fontSize: 12,
        }}
      >
        <LogOut size={13} />
        代理ログインを終了
      </button>
    </div>
  )
}
