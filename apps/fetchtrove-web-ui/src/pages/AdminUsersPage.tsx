import { Copy, KeyRound, Link2, LogIn, Plus, Shield, ShieldOff, Trash2, UserPlus, Users } from 'lucide-react'
import { useEffect, useState, type CSSProperties, type FormEvent, type ReactNode } from 'react'
import { useNavigate } from 'react-router-dom'
import {
  createInvite,
  createUser,
  deleteInvite,
  deleteUser,
  listInvites,
  listUsers,
  resetUserPassword,
  setUserIsAdmin,
  setUserPermissions,
} from '../api'
import { impersonate, useAuthState } from '../authManager'
import Badge from '../components/ui/Badge'
import Modal from '../components/ui/Modal'
import { buttonStyle, inputStyle, pageContentStyle } from '../styles'
import { ALL_PERMISSIONS, PERMISSION_LABELS, type Invite, type ManagedUser, type Permission } from '../types'

const ACCENT = 'var(--accent)'
const ACCENT_SOFT = 'var(--accent-soft-bg)'

const EMPTY_CREATE_FORM = { username: '', password: '', isAdmin: false }

function inviteUrl(token: string): string {
  return `${window.location.origin}/setup/${token}`
}

export default function AdminUsersPage() {
  useEffect(() => {
    document.title = 'ユーザー管理 - FetchTrove'
  }, [])

  const { user: me } = useAuthState()
  const navigate = useNavigate()
  const [users, setUsers] = useState<ManagedUser[]>([])
  const [invites, setInvites] = useState<Invite[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [createOpen, setCreateOpen] = useState(false)
  const [createForm, setCreateForm] = useState(EMPTY_CREATE_FORM)
  const [resetTarget, setResetTarget] = useState<ManagedUser | null>(null)
  const [inviteOpen, setInviteOpen] = useState(false)

  const reload = () => {
    listUsers()
      .then((rows) => {
        setUsers(rows)
        setError(null)
      })
      .catch((e) => setError((e as Error).message))
      .finally(() => setLoading(false))
  }

  const reloadInvites = () => {
    listInvites()
      .then(setInvites)
      .catch((e) => setError((e as Error).message))
  }

  useEffect(reload, [])
  useEffect(reloadInvites, [])

  const submitCreate = async (e: FormEvent) => {
    e.preventDefault()
    if (!createForm.username.trim() || !createForm.password) return
    try {
      await createUser(createForm.username.trim(), createForm.password, createForm.isAdmin)
      setCreateOpen(false)
      setCreateForm(EMPTY_CREATE_FORM)
      reload()
    } catch (err) {
      setError((err as Error).message)
    }
  }

  const toggleAdmin = async (target: ManagedUser) => {
    try {
      await setUserIsAdmin(target.id, !target.isAdmin)
      reload()
    } catch (e) {
      setError((e as Error).message)
    }
  }

  const togglePermission = async (target: ManagedUser, permission: Permission, checked: boolean) => {
    const next = checked
      ? [...target.permissions, permission]
      : target.permissions.filter((p) => p !== permission)
    try {
      await setUserPermissions(target.id, next)
      reload()
    } catch (e) {
      setError((e as Error).message)
    }
  }

  const startImpersonating = async (target: ManagedUser) => {
    try {
      await impersonate(target.id)
      await navigate('/home')
    } catch (e) {
      setError((e as Error).message)
    }
  }

  const remove = async (target: ManagedUser) => {
    if (!window.confirm(`「${target.username}」を削除しますか?このユーザーのお気に入り・評価・タスク・ビューア設定も全て削除されます。`)) {
      return
    }
    try {
      await deleteUser(target.id)
      reload()
    } catch (e) {
      setError((e as Error).message)
    }
  }

  const submitInvite = async (isAdmin: boolean) => {
    try {
      await createInvite(isAdmin)
      setInviteOpen(false)
      reloadInvites()
    } catch (e) {
      setError((e as Error).message)
    }
  }

  const revokeInvite = async (invite: Invite) => {
    try {
      await deleteInvite(invite.token)
      reloadInvites()
    } catch (e) {
      setError((e as Error).message)
    }
  }

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
        <div style={{ fontSize: 15, fontWeight: 600 }}>ユーザー管理</div>
        <div style={{ display: 'flex', gap: 8 }}>
          <button
            onClick={() => setInviteOpen(true)}
            style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6 }}
          >
            <Link2 size={14} />
            招待URLを発行
          </button>
          <button
            onClick={() => setCreateOpen(true)}
            style={{ ...buttonStyle, ...primaryButtonStyle, display: 'flex', alignItems: 'center', gap: 6 }}
          >
            <Plus size={14} />
            新しいユーザー
          </button>
        </div>
      </div>

      {error && <div style={{ color: 'var(--danger)', padding: 8 }}>{error}</div>}

      {invites.length > 0 && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div style={{ fontSize: 13, fontWeight: 600, color: 'var(--text-secondary)' }}>保留中の招待URL</div>
          {invites.map((invite) => (
            <InviteCard key={invite.token} invite={invite} onRevoke={() => revokeInvite(invite)} />
          ))}
        </div>
      )}

      <div style={{ flex: 1, display: 'flex', flexDirection: 'column', gap: 10 }}>
        {loading && <div style={{ color: 'var(--text-tertiary)', padding: 8 }}>読み込み中...</div>}
        {!loading && users.length === 0 && !error && (
          <div style={{ ...cardStyle, alignItems: 'center', color: 'var(--text-tertiary)', textAlign: 'center' }}>
            <Users size={22} color="#c4b5fd" />
            ユーザーがいません。
          </div>
        )}
        {users.map((u) => (
          <UserCard
            key={u.id}
            managedUser={u}
            isSelf={u.id === me?.id}
            onToggleAdmin={() => toggleAdmin(u)}
            onTogglePermission={(permission, checked) => togglePermission(u, permission, checked)}
            onResetPassword={() => setResetTarget(u)}
            onDelete={() => remove(u)}
            onImpersonate={() => startImpersonating(u)}
          />
        ))}
      </div>

      {inviteOpen && (
        <Modal onClose={() => setInviteOpen(false)} width={420}>
          <CreateInviteForm onSubmit={submitInvite} onCancel={() => setInviteOpen(false)} />
        </Modal>
      )}

      {createOpen && (
        <Modal onClose={() => setCreateOpen(false)} width={420}>
          <CreateUserForm
            form={createForm}
            setForm={setCreateForm}
            onSubmit={submitCreate}
            onCancel={() => setCreateOpen(false)}
          />
        </Modal>
      )}

      {resetTarget && (
        <Modal onClose={() => setResetTarget(null)} width={420}>
          <ResetPasswordForm
            target={resetTarget}
            onDone={() => {
              setResetTarget(null)
              reload()
            }}
            onCancel={() => setResetTarget(null)}
            onError={(msg) => setError(msg)}
          />
        </Modal>
      )}
      </div>
    </div>
  )
}

function UserCard({
  managedUser,
  isSelf,
  onToggleAdmin,
  onTogglePermission,
  onResetPassword,
  onDelete,
  onImpersonate,
}: {
  managedUser: ManagedUser
  isSelf: boolean
  onToggleAdmin: () => void
  onTogglePermission: (permission: Permission, checked: boolean) => void
  onResetPassword: () => void
  onDelete: () => void
  onImpersonate: () => void
}) {
  return (
    <div style={cardStyle}>
      <div style={{ display: 'flex', alignItems: 'flex-start', gap: 12 }}>
        <div style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column', gap: 5 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            <span style={{ fontWeight: 600, fontSize: 14 }}>{managedUser.username}</span>
            {isSelf && <Badge label="自分" color="var(--text-tertiary)" />}
            {managedUser.isAdmin && <Badge label="管理者" color={ACCENT} />}
            {managedUser.mustChangePassword && <Badge label="パスワード変更待ち" color="var(--warning)" />}
          </div>
          <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>作成日: {new Date(managedUser.createdAt * 1000).toLocaleDateString()}</div>
        </div>
        <div style={{ display: 'flex', gap: 6, flexShrink: 0 }}>
          <IconActionButton
            icon={managedUser.isAdmin ? <ShieldOff size={14} /> : <Shield size={14} />}
            label={managedUser.isAdmin ? '管理者権限を外す' : '管理者権限を付与'}
            onClick={onToggleAdmin}
          />
          {!isSelf && !managedUser.isAdmin && (
            <IconActionButton icon={<LogIn size={14} />} label="代理ログイン" onClick={onImpersonate} />
          )}
          <IconActionButton icon={<KeyRound size={14} />} label="パスワードをリセット" onClick={onResetPassword} />
          <IconActionButton icon={<Trash2 size={14} />} label="削除" onClick={onDelete} danger />
        </div>
      </div>
      <PermissionCheckboxes managedUser={managedUser} onToggle={onTogglePermission} />
    </div>
  )
}

/** 機能ごとの権限チェックボックス一覧。管理者権限トグルとは別に表示する
 * (管理者は常に全機能を使える特別扱いなので、チェックボックス自体は
 * 全てチェック済み・編集不可にする)。 */
function PermissionCheckboxes({
  managedUser,
  onToggle,
}: {
  managedUser: ManagedUser
  onToggle: (permission: Permission, checked: boolean) => void
}) {
  return (
    <div
      style={{
        display: 'flex',
        flexWrap: 'wrap',
        gap: '6px 16px',
        paddingTop: 10,
        borderTop: '1px solid var(--border)',
      }}
    >
      {ALL_PERMISSIONS.map((permission) => (
        <label
          key={permission}
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 6,
            fontSize: 12.5,
            color: managedUser.isAdmin ? 'var(--text-tertiary)' : 'var(--text-secondary)',
          }}
          title={managedUser.isAdmin ? '管理者は常にすべての機能を使えます' : undefined}
        >
          <input
            type="checkbox"
            checked={managedUser.isAdmin || managedUser.permissions.includes(permission)}
            disabled={managedUser.isAdmin}
            onChange={(e) => onToggle(permission, e.target.checked)}
          />
          {PERMISSION_LABELS[permission]}
        </label>
      ))}
    </div>
  )
}

function InviteCard({ invite, onRevoke }: { invite: Invite; onRevoke: () => void }) {
  const [copied, setCopied] = useState(false)

  const copy = async () => {
    await navigator.clipboard.writeText(inviteUrl(invite.token))
    setCopied(true)
    setTimeout(() => setCopied(false), 1500)
  }

  return (
    <div style={cardStyle}>
      <div style={{ display: 'flex', alignItems: 'flex-start', gap: 12 }}>
        <div style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column', gap: 5 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            <Badge label={invite.isAdmin ? '管理者' : '一般'} color={invite.isAdmin ? ACCENT : 'var(--text-tertiary)'} />
            <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
              期限: {new Date(invite.expiresAt * 1000).toLocaleString()}
            </span>
          </div>
          <div
            style={{
              fontSize: 12,
              color: 'var(--text-secondary)',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
            }}
          >
            {inviteUrl(invite.token)}
          </div>
        </div>
        <div style={{ display: 'flex', gap: 6, flexShrink: 0 }}>
          <IconActionButton icon={<Copy size={14} />} label={copied ? 'コピーしました' : 'URLをコピー'} onClick={copy} />
          <IconActionButton icon={<Trash2 size={14} />} label="取り消し" onClick={onRevoke} danger />
        </div>
      </div>
    </div>
  )
}

function CreateInviteForm({
  onSubmit,
  onCancel,
}: {
  onSubmit: (isAdmin: boolean) => void
  onCancel: () => void
}) {
  const [isAdmin, setIsAdmin] = useState(false)

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <IconBadge icon={<Link2 size={15} />} />
        <div style={{ fontSize: 14, fontWeight: 600 }}>招待URLを発行</div>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        発行したURLを開いた人が、自分でユーザー名とパスワードを設定してアカウントを作成できます。URLは1回だけ使用でき、24時間で失効します。
      </div>
      <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 13 }}>
        <input type="checkbox" checked={isAdmin} onChange={(e) => setIsAdmin(e.target.checked)} />
        管理者権限を付与する
      </label>
      <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        <button type="button" onClick={onCancel} style={buttonStyle}>
          キャンセル
        </button>
        <button type="button" onClick={() => onSubmit(isAdmin)} style={{ ...buttonStyle, ...primaryButtonStyle }}>
          発行
        </button>
      </div>
    </div>
  )
}

function CreateUserForm({
  form,
  setForm,
  onSubmit,
  onCancel,
}: {
  form: typeof EMPTY_CREATE_FORM
  setForm: (form: typeof EMPTY_CREATE_FORM) => void
  onSubmit: (e: FormEvent) => void
  onCancel: () => void
}) {
  return (
    <form onSubmit={onSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <IconBadge icon={<UserPlus size={15} />} />
        <div style={{ fontSize: 14, fontWeight: 600 }}>新しいユーザーを作成</div>
      </div>
      <label style={fieldLabelStyle}>
        ユーザー名
        <input value={form.username} onChange={(e) => setForm({ ...form, username: e.target.value })} style={fieldInputStyle} autoFocus />
      </label>
      <label style={fieldLabelStyle}>
        初期パスワード
        <input
          type="text"
          value={form.password}
          onChange={(e) => setForm({ ...form, password: e.target.value })}
          style={fieldInputStyle}
        />
      </label>
      <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 13 }}>
        <input type="checkbox" checked={form.isAdmin} onChange={(e) => setForm({ ...form, isAdmin: e.target.checked })} />
        管理者権限を付与する
      </label>
      <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        <button type="button" onClick={onCancel} style={buttonStyle}>
          キャンセル
        </button>
        <button type="submit" disabled={!form.username.trim() || !form.password} style={{ ...buttonStyle, ...primaryButtonStyle }}>
          作成
        </button>
      </div>
    </form>
  )
}

function ResetPasswordForm({
  target,
  onDone,
  onCancel,
  onError,
}: {
  target: ManagedUser
  onDone: () => void
  onCancel: () => void
  onError: (msg: string) => void
}) {
  const [password, setPassword] = useState('')

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!password) return
    try {
      await resetUserPassword(target.id, password)
      onDone()
    } catch (err) {
      onError((err as Error).message)
    }
  }

  return (
    <form onSubmit={submit} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <IconBadge icon={<KeyRound size={15} />} />
        <div style={{ fontSize: 14, fontWeight: 600 }}>「{target.username}」のパスワードをリセット</div>
      </div>
      <label style={fieldLabelStyle}>
        新しいパスワード
        <input type="text" value={password} onChange={(e) => setPassword(e.target.value)} style={fieldInputStyle} autoFocus />
      </label>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>このユーザーの現在のログインセッションは全て無効になります。</div>
      <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        <button type="button" onClick={onCancel} style={buttonStyle}>
          キャンセル
        </button>
        <button type="submit" disabled={!password} style={{ ...buttonStyle, ...primaryButtonStyle }}>
          リセット
        </button>
      </div>
    </form>
  )
}

function IconActionButton({
  icon,
  label,
  onClick,
  danger,
}: {
  icon: ReactNode
  label: string
  onClick: () => void
  danger?: boolean
}) {
  return (
    <button
      onClick={onClick}
      aria-label={label}
      title={label}
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        width: 30,
        height: 30,
        borderRadius: 8,
        border: '1px solid var(--border)',
        background: 'var(--surface)',
        color: danger ? 'var(--danger)' : 'var(--text-secondary)',
        cursor: 'pointer',
      }}
    >
      {icon}
    </button>
  )
}

function IconBadge({ icon }: { icon: React.ReactNode }) {
  return (
    <span
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        width: 26,
        height: 26,
        borderRadius: 7,
        background: ACCENT_SOFT,
        color: 'var(--accent-strong)',
        flexShrink: 0,
      }}
    >
      {icon}
    </span>
  )
}

const cardStyle: CSSProperties = {
  padding: 14,
  border: '1px solid var(--border)',
  borderRadius: 12,
  background: 'var(--surface)',
  display: 'flex',
  flexDirection: 'column',
  gap: 10,
}

const fieldLabelStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 4,
  fontSize: 12,
  color: 'var(--text-secondary)',
}

const fieldInputStyle: CSSProperties = {
  ...inputStyle,
  width: '100%',
  boxSizing: 'border-box',
}

const primaryButtonStyle: CSSProperties = {
  background: ACCENT,
  borderColor: ACCENT,
  color: '#fff',
  fontWeight: 600,
}
