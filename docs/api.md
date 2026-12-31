# API

Web UIが使っているAPIは、外部からも呼び出せる。設定画面「APIトークン」で発行したトークンを、`Authorization: Bearer <トークン>`で送る。すべてのAPIの定義は、起動したサーバーの`/swagger-ui`(管理者だけが開ける)と`/api-docs/openapi.json`にある。

ここでは、ライブラリを操作するAPIのうち、呼び出すときに注意が要るものを説明する。作品を変えるAPIには、タスクの権限が要る。

## 作品の追加

| API | 用途 |
|---|---|
| `POST /api/library/imports` | 手元のファイルから作品を追加する。1作品を1リクエスト(multipart)で送る。`work`の`folder`で保存先のフォルダを選べる |
| `POST /api/work/pages` | 保存済みの作品の末尾にページを足す |

## ゴミ箱とページの編集

| API | 用途 |
|---|---|
| `POST /api/library/trash` | 作品をゴミ箱へ移す(`paths`) |
| `GET /api/library/trash` | ゴミ箱の一覧 |
| `POST /api/library/trash/restore` | 復元する(`ids`) |
| `DELETE /api/library/trash` | 完全に削除する(`ids`か`all: true`) |
| `GET /api/library/trash/thumbnail` | ゴミ箱の項目のサムネイル(`id`) |
| `PUT /api/work/pages` | ページを削除・並び替える。作品(`path`)と、`GET /api/work`で得た版(`version`)とページ名の並び(`expected`)、変更後の並び(`order`)を送る。作品が変わっていれば409 |
| `GET /api/library/blocked-urls` | 再収集をブロックしているURLの一覧 |
| `DELETE /api/library/blocked-urls` | ブロックを解除する(`url`) |

ゴミ箱への移動・復元・完全な削除は、一部が失敗しても200を返す。結果は1件ごとに`results`の`error`で確かめる。

## シリーズ

作品のシリーズ名と巻を、`ComicInfo.xml`に書き込む。ページと更新日時は変わらない。シリーズは名前だけで見分ける。暗号化されたcbzと、`ComicInfo.xml`が壊れている作品には設定できない。

| API | 用途 |
|---|---|
| `GET /api/library/series` | フォルダ(`dir`)の下のシリーズの一覧。前からある作品は、初めて開いたときに`ComicInfo.xml`を読むので時間がかかる |
| `GET /api/library/series/works` | シリーズ(`dir`・`name`)の作品。巻の順で、巻の無い作品は最後 |
| `POST /api/library/series/lookup` | 作品(`paths`)に今設定されているシリーズと巻。タスクの権限が要る |
| `PUT /api/library/series` | シリーズ名(`series`)と、作品ごとの巻(`works`の`path`・`number`)を設定する。`series`が空なら消す。タスクの権限が要る。一部が失敗しても200を返し、結果は1件ごとに`results`の`error`で確かめる |

## フォルダ

| API | 用途 |
|---|---|
| `GET /api/library/folders` | ライブラリ(`dir`)のフォルダの名前の一覧。順序は決まっていない |
| `POST /api/library/folders` | フォルダを作る(`dir`・`name`)。同じ名前のフォルダが既にあれば409で、`listed`が表示中かどうかを示す。`adopt: true`なら、既にあるフォルダを表示する |
| `PATCH /api/library/folders` | フォルダの名前(`name`)を`newName`に変える(`dir`も要る)。変えた後の名前を`name`で返す。同じ名前のフォルダが既にあるか、フォルダが使用中なら409 |
| `DELETE /api/library/folders` | 表示から外す(`dir`・`name`)。フォルダと作品は消さない |
| `POST /api/library/folders/move` | 作品(`paths`)をフォルダ(`folder`。`null`ならフォルダの外)へ移す。一部が失敗しても200を返し、結果は1件ごとに`results`の`error`で確かめる。移した後のパスは`path` |

一覧以外は、タスクの権限が要る。`GET /api/library`と`GET /api/library/groups`は、`folder`でフォルダの中だけに絞れる(`source_host`とは同時に使えない)。`POST /api/library/imports`では、`work`の`folder`で保存先を選べる。
