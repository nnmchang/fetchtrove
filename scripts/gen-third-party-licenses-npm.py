#!/usr/bin/env python3
"""`scripts/update-third-party-licenses.sh` から呼ばれる。
`license-checker` の出力(work_dir/npm-licenses-full.json,
work_dir/npm-licenses-prod.json)を元に、フロントエンド(npm)依存の
サードパーティライセンス一覧Markdownを組み立てる。
"""
import json
import sys
from collections import defaultdict

work_dir, out_path = sys.argv[1], sys.argv[2]

full = json.load(open(f"{work_dir}/npm-licenses-full.json"))
prod = json.load(open(f"{work_dir}/npm-licenses-prod.json"))

# fetchtrove-web-ui自身のpackage.json名@versionは呼び出し元に依存させず、
# license-checkerの出力キーから動的に検出する(自身は必ずprodにもfullにも含まれる)。
self_keys = set(prod.keys()) & set(full.keys())
self_key = next((k for k in self_keys if k.rsplit('@', 1)[0] == "fetchtrove-web-ui"), None)

prod_keys = set(prod.keys())
if self_key:
    prod_keys.discard(self_key)
dev_keys = set(full.keys()) - prod_keys
if self_key:
    dev_keys.discard(self_key)


def parse_key(k):
    at = k.rfind('@')
    return k[:at], k[at + 1:]


lines = []
lines.append("# サードパーティライセンス一覧(フロントエンドnpm依存)\n")
lines.append(
    "本ファイルは `apps/fetchtrove-web-ui`(React製フロントエンド、"
    "`fetchtrove-web` バイナリに埋め込んで配布される)のnpm依存パッケージの"
    "ライセンス一覧である。`license-checker` の出力を元に生成した。\n"
)
lines.append(
    "- 生成コマンド: `scripts/update-third-party-licenses.sh`"
    "(内部で `npx license-checker --json` / `--production --json` を実行)\n"
    "- 「配布物に含まれる依存」は `npm run build` が生成する `dist`"
    "(=配布バイナリに埋め込まれるフロントエンド資産)に実際にバンドルされうる"
    "パッケージ(`package.json` の `dependencies`)。\n"
    "- 「ビルド時のみ使用する依存」はビルド・テスト・Lintにのみ使用され、"
    "配布物には含まれない(`devDependencies`)。\n"
)

lines.append("## 配布物に含まれる依存\n")
lines.append("| package | license | repository |")
lines.append("|---|---|---|")
for k in sorted(prod_keys):
    name, ver = parse_key(k)
    info = full.get(k) or prod.get(k)
    lines.append(f"| {name}@{ver} | {info.get('licenses', '-')} | {info.get('repository') or '-'} |")
lines.append("")

lines.append("## 配布物に含まれる依存のライセンス全文\n")
for k in sorted(prod_keys):
    name, ver = parse_key(k)
    info = full.get(k) or prod.get(k)
    lic_file = info.get('licenseFile')
    lines.append(f"### {name}@{ver}({info.get('licenses', '-')})\n")
    text = None
    if lic_file:
        try:
            with open(lic_file, encoding='utf-8', errors='replace') as fp:
                text = fp.read().rstrip('\n')
        except OSError:
            text = None
    lines.append("```")
    lines.append(text if text else "(ライセンス全文ファイルが見つからなかったため省略。上記licenseフィールドを参照)")
    lines.append("```\n")

lines.append("## ビルド時のみ使用する依存(配布物には含まれない)\n")
by_license = defaultdict(list)
for k in dev_keys:
    name, ver = parse_key(k)
    info = full[k]
    by_license[str(info.get('licenses', '-'))].append((name, ver, info.get('repository') or '-'))

for lic in sorted(by_license, key=lambda l: (-len(by_license[l]), l)):
    entries = sorted(by_license[lic])
    lines.append(f"### {lic}({len(entries)}件)\n")
    lines.append("<details><summary>一覧を表示</summary>\n")
    lines.append("| package | repository |")
    lines.append("|---|---|")
    for name, ver, repo in entries:
        lines.append(f"| {name}@{ver} | {repo} |")
    lines.append("\n</details>\n")

with open(out_path, "w", encoding="utf-8") as f:
    f.write("\n".join(lines) + "\n")
