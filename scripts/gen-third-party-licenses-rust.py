#!/usr/bin/env python3
"""`scripts/update-third-party-licenses.sh` から呼ばれる。
`cargo license --json --avoid-dev-deps` の出力(work_dir/cargo-licenses-nodev.json)
と、SPDX公式ライセンス全文(work_dir/spdx-texts/*.txt)を元に、
Rust依存のサードパーティライセンス一覧Markdownを組み立てる。
"""
import json
import re
import sys
from collections import defaultdict

work_dir, out_path = sys.argv[1], sys.argv[2]

data = json.load(open(f"{work_dir}/cargo-licenses-nodev.json"))

OWN_CRATES = {
    "fetchtrove", "fetchtrove-web", "scraper-plugin-protocol",
    "scraper-generic", "scraper-test-fixture",
}

by_license = defaultdict(list)
for d in data:
    if d["name"] in OWN_CRATES:
        continue
    lic = d.get("license") or "(不明)"
    by_license[lic].append(d)

for lic in by_license:
    by_license[lic].sort(key=lambda d: d["name"])

license_order = sorted(by_license.keys(), key=lambda l: (-len(by_license[l]), l))

TEXT_FILES = {
    "MIT": "MIT.txt",
    "Apache-2.0": "Apache-2.0.txt",
    "Apache-2.0 WITH LLVM-exception": None,  # 下でApache-2.0本文+例外として合成
    "BSD-2-Clause": "BSD-2-Clause.txt",
    "BSD-3-Clause": "BSD-3-Clause.txt",
    "ISC": "ISC.txt",
    "Zlib": "Zlib.txt",
    "Unlicense": "Unlicense.txt",
    "0BSD": "0BSD.txt",
    "Unicode-3.0": "Unicode-3.0.txt",
    "MPL-2.0": "MPL-2.0.txt",
    "BSL-1.0": "BSL-1.0.txt",
    "LGPL-2.1-or-later": "LGPL-2.1-or-later.txt",
    "CDLA-Permissive-2.0": "CDLA-Permissive-2.0.txt",
}


def split_ids(expr):
    expr = expr.replace("(", " ").replace(")", " ")
    return [p.strip() for p in re.split(r"\s+(?:OR|AND)\s+", expr) if p.strip()]


used_ids = set()
for lic in license_order:
    used_ids.update(split_ids(lic))

lines = []
lines.append("# サードパーティライセンス一覧(Rust依存クレート)\n")
lines.append(
    "本ファイルは `fetchtrove` ワークスペース(`fetchtrove` / `fetchtrove-web` / "
    "各 `scraper-*` プラグイン)がビルド時にリンクする、Rust製サードパーティcrateの"
    "ライセンス一覧である。`cargo license --json`(依存グラフ全体、workspace自身の"
    "crateを除く)を元に生成した。\n"
)
lines.append(
    "- 生成コマンド: `scripts/update-third-party-licenses.sh`"
    "(内部で `cargo license --json --avoid-dev-deps` を実行)\n"
    "- 生成対象: `Cargo.lock` 解決時点の全依存(通常の依存のみ。dev-dependenciesは除く)\n"
    f"- 対象crate数: {sum(len(v) for v in by_license.values())}\n"
)
lines.append("## ライセンス別クレート一覧\n")

for lic in license_order:
    crates = by_license[lic]
    lines.append(f"### {lic}({len(crates)}件)\n")
    lines.append("| crate | version | author | repository |")
    lines.append("|---|---|---|---|")
    for d in crates:
        author = (d.get("authors") or "").replace("|", "\\|") or "-"
        repo = d.get("repository") or "-"
        lines.append(f"| {d['name']} | {d['version']} | {author} | {repo} |")
    lines.append("")

lines.append("## ライセンス全文\n")
lines.append(
    "上記で参照されている個別のライセンス識別子(SPDX識別子)ごとの全文。"
    "出典: [spdx/license-list-data](https://github.com/spdx/license-list-data)。\n"
)

for id_ in sorted(used_ids):
    fname = TEXT_FILES.get(id_)
    lines.append(f"### {id_}\n")
    lines.append("```")
    if fname:
        text = open(f"{work_dir}/spdx-texts/{fname}", encoding="utf-8").read().rstrip("\n")
        lines.append(text)
    else:
        lines.append(f"(cargo-licenseの出力に単体識別子として出現しないため本文省略: {id_})")
    lines.append("```\n")

if "Apache-2.0 WITH LLVM-exception" in used_ids:
    lines.append("### LLVM-exception(Apache-2.0への追加例外)\n")
    lines.append(
        "`Apache-2.0 WITH LLVM-exception` は、上記Apache-2.0本文に以下の"
        "例外条項を追加したものである。\n"
    )
    lines.append("```")
    text = open(f"{work_dir}/spdx-texts/LLVM-exception.txt", encoding="utf-8").read().rstrip("\n")
    lines.append(text)
    lines.append("```\n")

with open(out_path, "w", encoding="utf-8") as f:
    f.write("\n".join(lines) + "\n")
