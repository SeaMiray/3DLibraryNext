# 3DLibraryNext 基本・詳細設計 v1
2026-12-06 決定。対象はWindows、WebView2、ローカルディスク上の単一ユーザーライブラリ。V1は静的メッシュの管理、V2はUE5 Editorへのレベル2送信までを扱う。

| 設計 | 実装時に参照する内容 |
|---|---|
| [閲覧と編集](ui.md) | フロントエンド、トークン、操作、IPC |
| [保存と取り込み](library.md) | ID、版、検索、カタログ、バックアップ |
| [SQLite定義](library.sql) | 初期スキーマ、制約、索引 |
| [個別メタデータ](asset-meta.schema.json)・[カタログ](catalog.schema.json) | 公開JSONの契約 |
| [ジョブとプレビュー](pipeline.md) | 入力確定、リース、撮影、圧縮、復旧 |
| [UE5ブリッジ](ue5.md)・[送信封筒](delivery.schema.json) | 配信、MI、DataAsset、競合、再送 |
| [実装順と受入試験](acceptance.md) | モジュール境界、バージョン固定、出荷条件 |

最初に地下基礎付きの建物を往復させる。軸・原点・単位・マテリアルの解釈が一致してから量産UIと自動化を広げる。BlenderとUEの対応バージョンおよび性能値は実機試験後に保証範囲として記録する。
