# プラグイン表 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** プラグイン管理画面を、行を開いて編集できる表にする。

**Architecture:** 版の確認はリポジトリごとの結果として持ち、行の状態は表示のたびに導入済みの版と比べて決める(更新すると自然に「最新」になる)。大きくなったページは、追加・共通の設定・表の部品に分ける。

**Tech Stack:** React 19、TypeScript、Vitest、Playwright(追加の依存は無し)

**Spec:** docs/superpowers/specs/2027-01-01-plugin-table-design.md

## Global Constraints

- サーバーのAPIは変えない。一括操作・並び替え・検索・自動確認は作らない。
- 同時に開く行は1つだけ。スマホ幅(768px以下)の列は名前・版・操作だけ。
- 色は`index.css`の変数を使う。

## Review Focus

- 最新のリリースに導入元のファイルが無い: 「更新あり」にせず、理由を出す(Task 1)
- 同じリポジトリの複数のプラグイン: 問い合わせは1回だけ(Task 1)
- 更新した後: 確認し直さなくても「最新」になる(Task 2)
- 導入に失敗した: 追加の画面を閉じず、その中にエラーを出す(Task 2)
- 長いドメイン・エラー文・スマホ幅: ページが横にはみ出さない(Task 2)

### Task 1: 更新の確認

**Files:** Create `src/pluginUpdates.ts`、Test `src/pluginUpdates.test.ts`

**Produces:**
- `type ReleaseCheck = { release: PluginRelease } | { error: string }`
- `checkReleases(repos: (string | null)[], getRelease: (repo: string) => Promise<PluginRelease>): Promise<Record<string, ReleaseCheck>>`
- `updateStatus(plugin: Pick<PluginInfo, 'repo' | 'version' | 'asset'>, checks: Record<string, ReleaseCheck>): UpdateStatus | null`(`latest`、`available`+`version`、`failed`+`message`)

- [ ] 重複、一部の失敗、版の比較、ファイルが無い場合のテストを書き、失敗を確かめる
- [ ] 実装し、`npx vitest run src/pluginUpdates.test.ts`が通ることを確かめる

### Task 2: 画面

**Files:** Modify `src/pages/AdminPluginsPage.tsx`、Create `src/components/plugins/{PluginTable,InstallForm,CommonSettings,styles}`、Test `e2e/admin-plugins.spec.ts`

- [ ] E2Eを書く: 行の開閉(1行だけ)、保存先の保存、確認から更新、エラーの行、スマホ幅、追加・トークンの新しい手順
- [ ] 今の画面で失敗することを確かめる
- [ ] 部品を分けて実装する
- [ ] `npm run lint`、`npm run test:unit`、`npm run test:e2e`が通ることを確かめる
- [ ] スクリーンショットで、PC幅・スマホ幅・ダークテーマを目で確かめる
