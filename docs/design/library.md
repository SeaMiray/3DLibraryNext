# 保存と取り込み
SQLiteが管理メタデータの正本。UUIDは資産の生涯固定。source_revは入力一式、edit_revは編集項目の単調増加版。アーカイブは検索の既定表示から外す操作。監視元の削除でアセットを削除しない。
```text
AssetLibraryRoot/
  library.db
  inbox/
  staging/<job_id>/
  assets/<asset_id>/revisions/<source_rev>/source/
  assets/<asset_id>/previews/<recipe_and_input_key>/{poster.webp,sheet.webp}
  assets/<asset_id>/asset_meta.json
  catalogs/<generation>/{catalog.json,catalog.csv,catalog.md}
  catalog.current.json
  catalog.{json,csv,md}
```
AVIF選択時はsheet.avif。posterはWebP固定。producer_asset_idがあれば監視元との組で照合し、なければ登録済み相対パスで照合する。識別情報のない改名は新規候補として旧資産との再関連付けを選べる。同じ内容の別資産を自動統合しない。ファイルはライブラリにコピーし、出所とのリンク切れ後も読める。

公開JSONは同梱のSchemaを適用。relpathは区切りを / に統一、空成分・絶対パス・ドライブ名・親参照を拒否。Windowsの大文字小文字・Unicode正規化で衝突する名前は入力エラー。リンク解決後も登録ルート配下であることを確認する。metaのsource.files.pathとentrypointは当該版のsource基準、previewのパスはassetディレクトリ基準、catalogのmeta_pathはlibrary基準。bundle_hashはパスをUTF-8バイト順に並べ、各ファイルのパス長(u32 LE)、パス、サイズ(u64 LE)、BLAKE3の生32バイトをこの順に連結してBLAKE3を取る。公開値は小文字hex。

解析値は右手Z-up・cm、XYZは幅/奥行/高さ。配置原点を保存し、size=max−min。配置変換とモディファイア適用後、インスタンスは出現回数分を合算。UVはメッシュ別レイヤー名、三角形数は三角形化後。軸・単位不明なら寸法はnull。手動の単位補正は取込プロファイル版を上げ、解析とUE送信内容を再計算する。元画像が埋め込みの場合refに内部識別子を記録する。

編集APIはeditorialとdisplay_nameを許可し、編集版を比較してコミット。カテゴリー移動・改名で子孫の出力も無効化する。Sidecarへの直接書き込みは取り込み対象外。AIには同じ条件付き編集APIを提供する。DB変更・検索投影・出力キュー追加を一取引とし、索引にはNFKC・大小文字正規化した文字列を使う。FTS5 trigramで3文字以上、1〜2文字は正規化列のinstr、タグ・カテゴリはID一致。DBを開く全接続でforeign_keysを有効化。WAL、単一writer、読み取りは短いスナップショットを使う。[SQLite FTS5](https://www.sqlite.org/fts5.html#the_trigram_tokenizer)

過去版を復元するときは、画面で確認した現行入力版と照合してから、旧版のファイルを検証して新しい入力版を登録する。版番号を進め、復元元の版番号を履歴に保存する。取得元ごとに最後に取り込んだ版を記録し、インボックスの未変更データが復元版を置き換えないようにする。手動インポートの内容は現行版と比較する。復元するファイルも、取り込みと同じ復旧記録を使ってコピー後の確定処理を再開できる。

取り込みを保留したときは、判明した不足ファイルの相対パスを保存する。監視フォルダの問題は候補が確定・消失したときに一覧から外し、手動インポートの問題は再試行に成功するか、利用者が一覧から外すまで保持する。状態が変わった場合だけ画面に更新を通知する。

ライブラリを開いている間は、初期化に使ったSQLite接続を保持する。個別操作が終わるたびにWALと共有メモリを作り直すのを避ける。終了時はライブラリの排他ロックを解放する前に保持接続を閉じ、SQLiteのチェックポイントを実行させる。[SQLite WAL](https://www.sqlite.org/wal.html)

catalog.jsonはasset_id昇順の現役資産。CSVはschemaのrowと同じプロパティ順、UTF-8、配列はJSON、nullは空欄。MDは世代・件数・名前・カテゴリ・用途・寸法・詳細リンク。改行と表区切りをエスケープ。世代ごとに単一DBスナップショットから全形式を出力し、検証後catalog.current.jsonを同一ボリューム内で置換（内容はgenerationとcatalogs配下の相対ディレクトリ）。直下の各形式は個別閲覧用の原子的コピー。古いジョブによる世代逆転を単一publisherで防ぐ。個別metaも一時ファイルから置換。外部利用者はライブラリ直下のカタログから各metaの版を照合できる。

バックアップはSQLiteオンラインバックアップから参照する全入力版とUE配信パッケージを複製し、サイズとBLAKE3を照合する。保存先と同じ親フォルダの一時領域に作成し、検査の完了後に日時付きの独立したフォルダとして公開する。データベースは移動できる単独ファイルにまとめ、ライブラリとして開くときにWALを有効にする。設定画面では処理済みファイル数と容量を表示し、任意のバックアップを読み取り専用で検証できる。復元時は検証したフォルダを別のライブラリとして開き、プレビューとカタログを再生成する。V1では旧入力版の自動削除を行わない。
