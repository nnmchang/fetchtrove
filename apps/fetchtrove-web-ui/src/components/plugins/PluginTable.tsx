import { ChevronDown, ChevronRight } from 'lucide-react'
import { Fragment, useState, type CSSProperties, type ReactNode } from 'react'
import { updateStatus, type ReleaseCheck, type UpdateStatus } from '../../pluginUpdates'
import { smallButtonStyle } from '../../styles'
import type { PluginInfo, PluginLoadError, PluginsState } from '../../types'
import { useIsMobile } from '../../useIsMobile'
import { groupingSummary } from './grouping'
import { FolderTemplateField, LibraryGroupingField } from './PluginSettings'
import { saveButtonStyle } from './styles'

interface Actions {
  busy: boolean
  onUpdate: (repo: string, asset: string | null) => void
  onUninstall: (name: string) => void
}

/** プラグインの一覧。行を開くと、そのプラグインの設定と操作が出る(開くのは1行だけ)。 */
export default function PluginTable({
  state,
  checks,
  onSaved,
  ...actions
}: Actions & {
  state: PluginsState
  checks: Record<string, ReleaseCheck>
  onSaved: () => void
}) {
  const isMobile = useIsMobile()
  const [openKey, setOpenKey] = useState<string | null>(null)
  const toggle = (key: string) => setOpenKey((current) => (current === key ? null : key))
  const columns = isMobile ? 4 : 7

  return (
    <div data-testid="plugin-table" style={{ overflowX: 'auto', border: '1px solid var(--border)', borderRadius: 12 }}>
      <table style={{ width: '100%', borderCollapse: 'collapse', fontSize: 13, background: 'var(--surface)' }}>
        <thead>
          <tr style={{ background: 'var(--surface-alt)' }}>
            <th style={{ ...thStyle, width: 36 }} aria-label="開閉" />
            <th style={thStyle}>名前</th>
            {!isMobile && <th style={thStyle}>対応サイト</th>}
            <th style={thStyle}>版</th>
            {!isMobile && <th style={thStyle}>保存先</th>}
            {!isMobile && <th style={thStyle}>フォルダ分け</th>}
            <th style={thStyle} aria-label="操作" />
          </tr>
        </thead>
        <tbody>
          {state.loadErrors.map((error) => (
            <LoadErrorRow
              key={error.path}
              error={error}
              columns={columns}
              open={openKey === `error:${error.path}`}
              onToggle={() => toggle(`error:${error.path}`)}
              {...actions}
            />
          ))}
          {state.plugins.map((plugin) => (
            <PluginRow
              key={plugin.name}
              plugin={plugin}
              status={updateStatus(plugin, checks)}
              defaultTemplate={state.defaultFolderTemplate}
              isMobile={isMobile}
              columns={columns}
              open={openKey === `plugin:${plugin.name}`}
              onToggle={() => toggle(`plugin:${plugin.name}`)}
              onSaved={onSaved}
              {...actions}
            />
          ))}
        </tbody>
      </table>
    </div>
  )
}

function PluginRow({
  plugin,
  status,
  defaultTemplate,
  isMobile,
  columns,
  open,
  onToggle,
  onSaved,
  ...actions
}: Actions & {
  plugin: PluginInfo
  status: UpdateStatus | null
  defaultTemplate: string
  isMobile: boolean
  columns: number
  open: boolean
  onToggle: () => void
  onSaved: () => void
}) {
  const { name, repo, asset } = plugin
  const domains = plugin.domains.map((d) => (d === '*' ? 'その他すべてのサイト' : d)).join(', ')
  return (
    <Fragment>
      <SummaryRow testId={`plugin-${name}`} open={open} onToggle={onToggle}>
        <td style={tdStyle}>
          <ToggleButton name={name} open={open} onToggle={onToggle} />
        </td>
        {/* `anywhere`だと、ほかの列が長いときに短い名前まで途中で折れる。 */}
        <td style={{ ...tdStyle, overflowWrap: 'break-word', fontWeight: 600 }}>{name}</td>
        {!isMobile && <td style={tdStyle}>{domains}</td>}
        <td style={tdStyle}>
          <Version plugin={plugin} status={status} />
        </td>
        {!isMobile && (
          <td style={tdStyle}>
            {plugin.folderTemplate === null ? <span style={mutedStyle}>既定</span> : <code>{plugin.folderTemplate}</code>}
          </td>
        )}
        {!isMobile && <td style={tdStyle}>{groupingSummary(plugin)}</td>}
        <td style={{ ...tdStyle, textAlign: 'right' }}>
          {repo !== null && status?.kind === 'available' && (
            <button
              type="button"
              disabled={actions.busy}
              onClick={() => actions.onUpdate(repo, asset)}
              style={{ ...saveButtonStyle(actions.busy), ...compactStyle }}
            >
              更新
            </button>
          )}
        </td>
      </SummaryRow>
      {open && (
        <DetailRow testId={`plugin-detail-${name}`} columns={columns}>
          {isMobile && <div style={mutedStyle}>対応サイト: {domains}</div>}
          <div style={{ display: 'grid', gridTemplateColumns: isMobile ? 'minmax(0, 1fr)' : 'repeat(2, minmax(0, 1fr))', gap: 20 }}>
            <FolderTemplateField plugin={plugin} defaultTemplate={defaultTemplate} onSaved={onSaved} />
            <LibraryGroupingField plugin={plugin} onSaved={onSaved} />
          </div>
          {plugin.installed && <SourceActions name={name} repo={repo} asset={asset} {...actions} />}
        </DetailRow>
      )}
    </Fragment>
  )
}

function LoadErrorRow({
  error,
  columns,
  open,
  onToggle,
  ...actions
}: Actions & { error: PluginLoadError; columns: number; open: boolean; onToggle: () => void }) {
  const { installedName, repo, asset } = error
  return (
    <Fragment>
      <SummaryRow testId="plugin-load-error" open={open} onToggle={installedName === null ? undefined : onToggle}>
        <td style={tdStyle}>
          {installedName !== null && <ToggleButton name={installedName} open={open} onToggle={onToggle} />}
        </td>
        <td colSpan={columns - 2} style={tdStyle}>
          <div style={{ color: 'var(--danger)' }}>
            {installedName !== null && <b>{installedName} </b>}
            読み込めません: {error.message}
          </div>
          <code style={mutedStyle}>{error.path}</code>
        </td>
        <td style={{ ...tdStyle, textAlign: 'right' }}>
          {repo !== null && (
            <button
              type="button"
              disabled={actions.busy}
              onClick={() => actions.onUpdate(repo, asset)}
              style={{ ...smallButtonStyle, ...compactStyle, opacity: actions.busy ? 0.6 : 1 }}
            >
              更新
            </button>
          )}
        </td>
      </SummaryRow>
      {open && installedName !== null && (
        <DetailRow testId={`plugin-detail-${installedName}`} columns={columns}>
          <SourceActions name={installedName} repo={repo} asset={asset} {...actions} />
        </DetailRow>
      )}
    </Fragment>
  )
}

/** 行のどこを押しても開閉できる(キーボードでは先頭のボタンを使う)。 */
function SummaryRow({
  testId,
  open,
  onToggle,
  children,
}: {
  testId: string
  open: boolean
  onToggle?: () => void
  children: ReactNode
}) {
  return (
    <tr
      data-testid={testId}
      onClick={(e) => {
        if (!(e.target as Element).closest('button')) onToggle?.()
      }}
      style={{
        borderTop: '1px solid var(--border)',
        background: open ? 'var(--bg)' : undefined,
        cursor: onToggle ? 'pointer' : undefined,
      }}
    >
      {children}
    </tr>
  )
}

function DetailRow({ testId, columns, children }: { testId: string; columns: number; children: ReactNode }) {
  return (
    <tr data-testid={testId} style={{ background: 'var(--bg)' }}>
      <td colSpan={columns} style={{ padding: '4px 14px 14px' }}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 12, overflowWrap: 'anywhere' }}>{children}</div>
      </td>
    </tr>
  )
}

function ToggleButton({ name, open, onToggle }: { name: string; open: boolean; onToggle: () => void }) {
  const Icon = open ? ChevronDown : ChevronRight
  return (
    <button
      type="button"
      aria-label={`${name}の設定`}
      aria-expanded={open}
      onClick={onToggle}
      style={{ display: 'flex', padding: 4, border: 'none', background: 'none', cursor: 'pointer' }}
    >
      <Icon size={15} />
    </button>
  )
}

function Version({ plugin, status }: { plugin: PluginInfo; status: UpdateStatus | null }) {
  if (!plugin.installed) return <span style={mutedStyle}>本体に同梱</span>
  if (plugin.repo === null) return <span style={mutedStyle}>ファイルから追加</span>
  return (
    <>
      {plugin.version ?? '不明'}{' '}
      {status?.kind === 'latest' && <span style={mutedStyle}>最新</span>}
      {status?.kind === 'available' && <span style={updateBadgeStyle}>{status.version} あり</span>}
      {status?.kind === 'failed' && (
        <div style={{ fontSize: 12, color: 'var(--danger)' }}>確認できません: {status.message}</div>
      )}
    </>
  )
}

function SourceActions({
  name,
  repo,
  asset,
  busy,
  onUpdate,
  onUninstall,
}: Actions & { name: string; repo: string | null; asset: string | null }) {
  const style = { ...smallButtonStyle, opacity: busy ? 0.6 : 1 }
  return (
    <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
      <span style={{ ...mutedStyle, marginRight: 'auto' }}>導入元: {repo ?? 'ファイル'}</span>
      {repo !== null && (
        <button type="button" disabled={busy} onClick={() => onUpdate(repo, asset)} style={style}>
          最新版に更新
        </button>
      )}
      <button
        type="button"
        disabled={busy}
        onClick={() => onUninstall(name)}
        style={{ ...style, color: 'var(--danger)' }}
      >
        削除
      </button>
    </div>
  )
}

const thStyle: CSSProperties = {
  padding: '8px 10px',
  textAlign: 'left',
  fontSize: 12,
  fontWeight: 600,
  color: 'var(--text-secondary)',
  whiteSpace: 'nowrap',
}
const tdStyle: CSSProperties = { padding: '10px', overflowWrap: 'anywhere' }
const mutedStyle: CSSProperties = { fontSize: 12, color: 'var(--text-tertiary)' }
const compactStyle: CSSProperties = { padding: '5px 10px', fontSize: 12, whiteSpace: 'nowrap' }
const updateBadgeStyle: CSSProperties = {
  fontSize: 11,
  padding: '2px 8px',
  borderRadius: 10,
  whiteSpace: 'nowrap',
  background: 'var(--warning-soft-bg)',
  color: 'var(--warning-soft-text)',
}
