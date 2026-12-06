# Send to UE5（レベル2）
1配信は1資産×1プロジェクト×1プロファイル×1内容。複数選択は独立した配信の集合。project_idはプロジェクト設定に保存するUUID。複製したプロジェクトは初回登録時に別IDを発行する。プロファイルはContent配下の宛先、親マテリアル、スロット・パラメータ辞書、軸・単位、Nanite、コリジョン、DataAssetクラスを版管理する。送信実体はStatic Mesh FBX＋外部画像。元のFBXも含め、固定Blenderレシピでスロットと画像の対応を検証し、不変送信パッケージに変換する。変換で再現できない材質は要確認。変換版も送信ハッシュに含める。

### 受信
Editorプラグインは127.0.0.1の動的ポートにbind。ユーザー専用ディレクトリにproject_id、instance_id、port、protocol_major、ランダムなBearerトークンを原子的に公開。プロジェクト単位の排他で書き込みEditorを一つにする。登録したproject_idとhello応答を照合し、不一致は送信保留。Editor Pythonはループバック受信、永続台帳、Slateコールバックからのインポートを担当する。Editor C++はBLAKE3やアセット操作を補助し、RuntimeモジュールはDataAsset型を提供する。[EpicのEditor Python仕様](https://dev.epicgames.com/documentation/en-us/unreal-engine/scripting-the-unreal-editor-using-python)

| API | 応答 |
|---|---|
| GET /v1/hello | project_id, instance_id, protocol_major, ue_version, plugin_version, formats, profiles（id・revision） |
| PUT /v1/jobs/{delivery_id} | 封筒検証と受信台帳の永続化後202。同一ID・同一封筒は既存状態を200で返す。IDと内容の矛盾409、形式不正422、認証失敗401 |
| GET /v1/jobs/{delivery_id} | delivery_id, desired_hash, state, stage, objects（役割→UEオブジェクトパス）, conflicts（項目・前回・現在・希望値）, errors（code・message・retryable）, saved_at。未受信404 |

delivery.schema.jsonが送信契約。source.entrypointとfiles.pathはペアリング済みroot_id基準、bindingsの画像参照も同じ基準。filesは固定した送信実体の全一覧。受信側は全ハッシュと参照範囲を検証。desired_hashはRFC 8785の正規化JSONにBLAKE3を適用し、対象はproject_id, profile, asset_id, source, placement, material_bindings, conversion_recipe。source_rev・edit_revは追跡用。編集メモの変更は配信を作らない。プロファイル版は不変。

### オフライン・順序・完了
V2でspoolを採用。DAMは配信DBを先にcommitし、対象プロジェクト専用のユーザーローカルspoolへ同一封筒を一時ファイルからrename。未発行分は再起動で再発行。オンラインならHTTPでも同一IDを通知できる。Editorは起動時にspoolを走査。結果は台帳とspoolのreceiptsに保存し、DAMが次回起動時にも回収する。受領書を照合するまで入力版を保持する。配信順は資産・プロジェクト・プロファイル単位の単調増加sequence。Editorは適用前に最高受付sequenceと比較し、古い未着手配信はsuperseded。適用中は同じ対象の実行を直列化。過去の内容へ意図的に戻す場合も新sequence・新delivery_idを採番する。

適用前に権限・読み取り専用パッケージ・未保存の対象編集・必要な親材質を確認。初回は所有IDで管理対象を作成し、以後同じMeshへ再インポート。移動済み資産は所有ID検索で新パスを解決、複数ヒットは競合。管理外の同名資産に衝突したら停止。Mesh→Texture→MI→DataAssetの順で各生成物を保存し、段階ごとの期待値・適用前値を台帳に先行記録する。保存後の停止は、再起動時に所有IDと実値を突合して再開する。

| 入力 | UEフィールドと規則 |
|---|---|
| asset_id・生成Mesh | LibraryAssetId、StaticMesh参照。管理対象の識別に使用 |
| area_ids・spawn_weight・max_slope_deg | AreaIds・SpawnWeight・MaxSlopeDegrees。エリア辞書照合、重み≥0、傾斜0〜90°、nullはプロファイル既定 |
| base_color・normal・orm | Base Color=sRGB、Normal=Normalmap設定、ORM=sRGB off、R=AO/G=Roughness/B=Metallic。親の指定パラメータに接続後、対応slotにMIを割り当てる |
| Nanite・collision | プロファイル適用。手製コリジョンがある場合の既定は保持。破壊的な再生成は明示操作 |

所有権は項目単位。前回適用値・現在値・希望値を比較し、現在=前回なら更新、希望=前回なら手編集を保持、現在=希望なら収束。三値が異なる項目はconflictとして保持。UE専有項目は常に保持。初回の既存資産取り込みは自動的に所有権を奪わない。再インポートがリセットする項目は事前に値を保存して復元する。安全に復元できない対象は変更前に保留。

受信状態はaccepted / applying / saved / conflict / failed / superseded。DAMは未接続時queued、応答消失時はGET照会後に同じIDを再送。同期済み表示は現在のdesired_hash、project_id、profile版、saved受領書の一致が条件。UE側変更を常時監視しない初版では「最終送信時に同期済み」と日時を表示。OSドラッグはレベル1の別操作。
