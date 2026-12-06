# Send to UE5 Editor
Win64のUE 5.7向けプロジェクトプラグインです。C++モジュールでBLAKE3と配置用DataAssetを提供し、組み込みのEditor Pythonで受信・インポートを処理します。UE Editor上のコンパイルと確認は、対応するUE環境で受入試験を実施してください。

## テストプロジェクトへの導入

1. UE 5.7のC++テストプロジェクトを作り、`3DLibraryNextBridge` フォルダを `<Project>/Plugins/` にコピーします。プロジェクトのPlugins画面で3DLibraryNext Bridgeを有効にし、C++モジュールをビルドします。Editor PythonとEditor Scripting Utilitiesをプラグインの依存関係で有効にします。
2. `LibraryNextBridge.example.json` をテストプロジェクトの `Config/LibraryNextBridge.json` へコピーします。プロジェクトごとに新しいUUIDを作り、`project_id` に設定します。 `roots` はDAMが指定する `source.root_id` と対応するライブラリの絶対パスの組です。ライブラリIDはカタログの `library_id` で確認できます。
3. テスト用の親マテリアルを作成します。Base ColorのテクスチャパラメータをBase Colorへ、Normalのパラメータを法線へ接続し、ORMのRをAmbient Occlusion、GをRoughness、BをMetallicへ接続します。親マテリアルとパラメータの実際の名前をプロファイルに設定します。FBXとUEでスロット名が異なる場合は `slot_aliases` に対応を登録します。Blender変換レシピの+Y法線ではG反転を既定とします。素材規約が異なる場合はプロファイルの `normal_flip_green` で指定します。
4. Editorを起動します。初回起動でプロジェクトIDとルートの対応を記録します。プロジェクトを複製した場合は新しいUUIDを割り当てます。内容を変更したプロファイルには新しいrevisionを割り当て、待機中の送信を処理するまで旧プロファイルも残します。

[Editor Pythonの公式手順](https://dev.epicgames.com/documentation/en-us/unreal-engine/scripting-the-unreal-editor-using-python) · [UE 5.7のC++開発要件](https://dev.epicgames.com/documentation/en-us/unreal-engine/setting-up-visual-studio-development-environment-for-cplusplus-projects-in-unreal-engine?application_version=5.7)

## ローカル受信と再開

`%LOCALAPPDATA%/3DLibraryNext/ue/<project_id>/connection.json` に稼働中のループバックポート、Bearerトークン、UUID、プロファイルを公開します。HTTPの `GET /v1/hello`、`PUT /v1/jobs/<delivery_id>`、`GET /v1/jobs/<delivery_id>` は同じトークンを要求します。HTTPと `spool/incoming/<delivery_id>.json` は同じ受信台帳を使います。受付後はJSONファイルを削除し、処理結果を `spool/receipts/<delivery_id>.json` に公開します。形式不正や宛先不一致のファイルは `spool/rejected` へ移します。トークンを含む接続ファイルにはWindowsユーザーのローカルディレクトリのアクセス権が適用されます。

保存完了を記録した資産はPBR設定と配置用DataAssetに反映されます。既存のUE側調整は項目ごとに比較し、両側の編集が別々に進んだ項目を競合として返します。既存のメッシュのコリジョンは再インポート中に退避・復元します。読み取り専用、未保存編集中、所有ID不一致、移行時に消えるマテリアルスロットを検出すると配信を保留または失敗として返します。エラーを解消した再送では新しいdelivery_idとsequenceを使います。同一delivery_idの再送は以前の状態を返します。

ハッシュ照合した入力は `staged/<delivery_id>/` に複製され、UEのネイティブ再インポート元になります。スタジオで掃除する場合は、現役アセットのインポート元を保持してください。台帳 `inbox.sqlite3` は再送判定、資産の所有情報、各保存段階の再開に使うため、バックアップ時は停止中に関連ファイルと一緒に保存します。

## 受入試験

- 2スロットの基準FBXを送信します。Static Meshの原点、スケール、割り当て先のスロット、Base Color・Normal・ORMの設定、DataAssetのアセットID、Mesh参照、エリア、重み、傾斜を確認します。
- 同じ封筒をHTTPとスプールで重複送信し、生成数、UEオブジェクトパス、既存参照が変わらないことを確認します。
- DataAssetの重みをUEだけで変更してからメッシュを差し替え、値が保護されることを確認します。続けてDAMとUEで異なる値に変更し、受領書の競合項目と現在値を確認します。
- Mesh、Texture、MI、DataAssetの各保存直後にEditorを終了し、次回起動で同じ配信を再開します。DAMを終了した状態でもEditor単体でスプールを処理できることを確認します。
- 同じプロジェクトの二重起動、別プロジェクトの同時起動、sequenceの逆順到着、対象ファイルの書き込み禁止を確認します。

プロトコルと永続台帳の単体試験はWindowsのPython 3.11以降で `python -m unittest discover -s unreal/tests -v` を実行します。Editor APIとFBXの往復試験にはUE 5.7を使用します。
