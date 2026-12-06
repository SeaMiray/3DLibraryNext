# Blenderによる解析と撮影

Blender 4.5 LTSのバックグラウンド処理を使用します。Rustが固定版の入力を指定し、Blenderがアクティブなビューレイヤーの評価済みメッシュから寸法と材質を取得します。四角形の面は三角形化後に数え、配置原点と変換を維持します。FBXとOBJの不足したマップは、同梱画像のうちマテリアル名と接尾辞が一意に一致する場合に補います。OBJの単位は`unit_scale_cm`設定後に確定します。

## 基準素材の再現

プロジェクトのルートから実行します。Windowsの例では`$blender`にBlender実行ファイルの絶対パスを設定します。

```powershell
$fixtures = Join-Path $env:TEMP '3DLibraryNext-baseline'
& $blender --background --factory-startup --disable-autoexec --python-exit-code 1 --python fixtures/make_baseline.py -- $fixtures
& $blender --background --factory-startup --disable-autoexec --python-exit-code 1 --python fixtures/check_baseline.py -- $fixtures
```

GLB、FBX、OBJ、BLENDで幅100cm・奥行80cm・高さ110cm・最小Z −20cm、48三角形、2スロット、右側の入口の向きと法線、ORM・Normalの扱いを検査します。撮影も確認する場合は、`check_baseline.py`の最後にフレーム保存先を追加します。GPUを使えない開発機では`--cpu`で投影とPNG出力を検査できます。出荷判定には別途EEVEEで撮影します。

## ワーカー入出力

`blender --background --factory-startup --disable-autoexec --python-exit-code 1 --python worker.py -- request.json` で起動します。

| キー | 内容 |
|---|---|
| `entrypoint` | 固定版に含まれるメインのモデルの絶対パス |
| `source_dir` | 固定版のファイル群を格納するルート。省略時はエントリーポイントの親 |
| `output_dir` | この試行専用の出力先の絶対パス |
| `unit_scale_cm` | 正規化後の1単位あたりのcm。設定なしは `null` |
| `render` | `true`で24方向撮影、`false`で解析のみ |
| `engine` | `eevee` または `cycles_cpu`。アプリの「自動」は、EEVEEのGPU初期化に失敗すると別の出力先でCPU撮影を行う |
| `engine` | 省略時は`eevee`。検証用の`cycles_cpu`はCPUで撮影 |

`analysis.json`は[個別メタデータ](../docs/design/asset-meta.schema.json)の`analysis`と同じ形式です。撮影には`frame-00.png`から`frame-23.png`までの256×256 RGBAを出力します。標準出力の`progress analysis`と`progress frame 01/24`を進捗として使えます。撮影が失敗した場合も解析結果は残ります。Pythonで捕捉できる撮影エラーは`render-error.json`へ、GPUドライバーによる異常終了はプロセスの終了コードとログへ記録されます。

## UE5送信用パッケージ

`convert_fbx.py`は同じ`entrypoint`、`source_dir`、`output_dir`、`unit_scale_cm`を受け取ります。空の出力ディレクトリへ、評価済みメッシュを原点に固定した`LibraryMesh.fbx`、材質スロットごとの`textures/`、相対パスを示した`conversion.json`を出力します。テクスチャのないBase ColorとORMは定数を1px画像にします。法線画像はBlenderの接線空間の値を維持し、UE側で変換レシピ`blender-fbx-static-v1`に対応するグリーン反転設定を使います。非対応シェーダー、曖昧なスロット、未確定単位などでは`conversion-error.json`に診断を出します。

変換した4形式を`glb`、`fbx`、`obj`、`blend`の各ディレクトリに揃え、`check_baseline.py`に`--conversion-dir 親ディレクトリ`を追加すると、再インポート後の座標とORMのチャンネルも検査します。
