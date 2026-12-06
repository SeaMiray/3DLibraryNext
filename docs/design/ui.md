# 閲覧と編集
Tauri v2、Svelte 5 Runes、TypeScript、Vite、Tailwind CSS v4、Bits UI、TanStack VirtualのSvelteアダプターを採用する。検索結果と選択集合は画面状態、編集中フォームはインスペクタのローカル状態、ホバー位置はカードのDOM更新に閉じる。[TanStackのSvelte API](https://tanstack.com/virtual/latest/docs/framework/svelte/svelte-virtual)

```css
:root {
  --app: #111111;
  --panel: #181818;
  --well: #151515;
  --surface: #1e1e1e;
  --surface-hover: #242424;
  --surface-active: #292929;
  --preview-bg: #181818;
  --text: #e9e9e9;
  --text-subtle: #acacac;
  --accent: #dedede;
  --accent-ink: #111111;
  --line: #2b2b2b;
  --line-strong: #505050;
  --radius: 3px;
  --focus: 2px solid #a6a6a6;
  --tree-width: clamp(164px, 14vw, 206px);
  --inspector-width: clamp(310px, 27vw, 408px);
  --font-number: "Geist Mono Variable", Consolas, monospace;
}
```
欧文はInter、日本語はNoto Sans JP、寸法や件数はGeist Monoを同梱する。上段には検索、インポート、ライブラリ管理を置く。現在のライブラリ名とフォルダパスは管理メニューから確認できる。検索は Ctrl+K または / でフォーカスする。左ペインには件数付きのカテゴリとお気に入りを置き、折りたたむと48pxになる。中央は1行の表示ツールバーを使い、チェックしたモデルがあるときは同じ位置に一括操作を出す。リストのヘッダーと行で同じ列幅を使う。グリッドとリストは行を仮想化し、表示切り替えでスクロール位置を調整する。対応最小幅は960 CSS px。

モデルを開くと、右ペインに「プレビュー」「モデル情報」「編集・送信」を表示する。360°画像と3Dモデルの切り替えはプレビュー面の右上に置く。360°画像はドラッグ・矢印キー・スライダーで操作する。寸法と三角形数をプレビューの下に表示する。複数選択時はタグの追加・削除と一括編集を使える。

テクスチャ一覧は入力版に記録された画像を表示し、GLB・glTFの埋め込み画像を追加する。画像の表示は入力版を照合したうえで、管理ファイルをハッシュ検証してからRGBA8に展開する。ラスター画像の上限は長辺8,192ピクセル、総画素数16,777,216、入力ファイルは64 MiB。チャンネル切り替えでは元のRGBA8から表示用のグレー画像を生成する。glTFで同じ画像を遮蔽と金属度・粗さに使う場合は、ORMのチャンネル名を表示する。[glTF 2.0仕様](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html)

一括書き出しは開始時点の現行入力版を短いDBスナップショットで確定する。モデルごとのフォルダで依存ファイルの相対パスを保持し、すべてのコピーのサイズとBLAKE3の照合後に出力フォルダを公開する。既存フォルダ名と重なる場合は別名を使う。一括操作バーから開いた画面で、選択件数、処理済みファイル数、完成フォルダを表示する。

「3Dモデル」を選んだときだけ、WebViewのWebGL 2で管理済みglTF・GLBを描画する。IPCは現在の入力版のIDとリビジョンで照会し、エントリーポイントと同じ版に記録されている参照ファイルだけを読み出す。対象ファイルの合計は64 MiB以下とし、各ファイルのサイズ・ハッシュを照合する。外部参照のあるモデルは `3DP1`、JSONヘッダー長（4バイト、リトルエンディアン）、JSONヘッダー、エントリーポイント、各参照ファイルの順で返す。ヘッダーは `modelSize` と、各ファイルの `uris`・`size`・`mime` を持つ `resources` で構成し、WebViewは元のURIを一時的なBlob URLに解決する。外部参照のないモデルは元のバイト列を返す。描画は操作またはサイズ変更時に更新し、別のモデルやタブを開くと描画資源を解放する。読み込みや描画が失敗すると360°画像に戻る。

表示切り替え、左ペイン、空ライブラリの導線、詳細のタブにはLucian UX/UIの要素を採用する。OSのアニメーション低減設定を尊重する。[Grid-to-list morph](https://lucianlabs.dev/uxui-prompt/#308) · [Collapsible sidebar](https://lucianlabs.dev/uxui-prompt/#417) · [First-run empty state](https://lucianlabs.dev/uxui-prompt/#440) · [Tabs](https://lucianlabs.dev/uxui-prompt/#416)

3Dビューの固定視点はモデル座標系を使う。正面は+Z、右側面は+X、上面は+Yから見る。固定視点では全体が収まる位置へ戻し、手動で回転すると自由視点に切り替える。透視投影と平行投影の切り替えでは、注視点・方向・注視点での画面倍率を保つ。

3Dビューのワイヤーフレームは表示時にメッシュの材質を切り替える。寸法ガイドの枠は表示中のモデルの外接箱を使い、数値はライブラリの解析結果をcmで表示する。

一覧は45°のposterだけを遅延ロード。フォーカスまたはホバーしたカードだけsheetを先読みし、デコード後に差し替える。i = clamp(floor(24 × カード内X / 表示幅),0,23)。正方形の辺をsとして背景サイズは6s×4s、オフセットは−s×(i mod 6), −s×floor(i/6)。pointermoveはrequestAnimationFrame単位で集約。左右キーは回転モード時だけフレーム送り、Escapeで終了。離脱時はposterに戻す。展開済みsheetのアプリ側保持は最大4枚（RGBA換算24 MiB）。遅れて完了したロードはIDとレシピ照合後に描画する。

チェック欄で一括操作の対象を選ぶ。検索語・カテゴリ・表示範囲・絞り込みを変えると選択を解除する。検索中の古い行と現在の結果に含まれないモデルへの一括操作を無効にする。リストの選択状態は行の背景色と左端の線で示す。寸法は小数2桁のcm表記に揃える。お気に入り登録とアーカイブは通知から取り消せる。未保存の変更がある間は、保存または取り消しの操作を待つ。競合時は現在値と入力値を表示し、再適用できる。送信前にプロジェクト名・件数・保留理由を表示する。

お気に入りはアセットIDに紐づくライブラリ内の状態としてSQLiteで保存する。登録済みのモデルには星を表示する。「お気に入り」表示でもカテゴリ・キーワード・条件で絞り込め、その条件を検索プリセットに保存できる。アーカイブに移したモデルを復元すると、お気に入りとして再び表示する。

Rust IPCはsearch_assets(filters, sort, cursor, limit)、get_asset(id)、patch_editorial(id, expected_edit_rev, changes)、retry_job(id)、send_to_ue(ids, target)。limit上限200、ソート末尾にasset_idを加える。イベントは更新IDと世代のみを通知し、再接続時は再照会する。画像は管理済みartifact_keyで配信し、WebViewから任意ファイルを開くAPIは公開しない。
