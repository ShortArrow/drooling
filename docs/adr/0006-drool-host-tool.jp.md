# ADR 0006: ホスト側書き込みツール drool を同梱する — nusb で reset、PICOBOOT で書き込み

## Status

Accepted (2026-08-13)

## Context

書き込みフローのホスト側は C++ 製の picotool に依存していた。picotool は
RP2040 + Windows でワンショットの forced command(`picotool load -f`)を
拒否するため、この組み合わせだけ2段階フロー(`reboot -f -u` → `load`)を
バッチファイルで自動化していた。この制限は Windows の USB スタックによる
ものではなく、picotool 側の方針によるもので、PICOBOOT で直接通信すれば
回避できる。

目標は、すべてのプラットフォームで両チップへの書き込みを `cargo run` の
1回の実行で済ませられるようにし、かつホスト側の処理も Rust で完結させる
ことである。バッチファイルに依存すると、Windows 以外では runner を
差し替える必要がある。また、外部バイナリ(picotool)のあるディレクトリを
PATH に追加しておく必要もある。

## Decision

- **workspace member `tools/drool` としてホストツールを実装する。**
  サブコマンドは `reboot [--app]` / `flash <ELF> [--no-run]` / `run <ELF>`。
  `run` は「実行中デバイスの発見 → BOOTSEL 再起動 → ROM 待ち → 消去・書き込み
  → 先頭 256 バイトの読み戻し検証 → アプリケーションへ再起動」を通しで行う。
  既に BOOTSEL 状態なら reset 手順を飛ばす。
- **デバイス発見と reset は `nusb`。** reset interface は class triple
  (`FF/00/01`)で探し、VID/PID には依存しない — サードパーティ VID の
  ボードでもそのまま動く。送る class request は picotool が送るものと同じ。
- **対象のボードは推測しない。** 候補が複数ある場合、端末からの実行では番号付きで一覧を表示してどれを対象にするか尋ね、パイプや CI からの実行、または `--no-prompt` の指定では一覧を表示して停止し、`--serial`、`--port`、または `--bus` で 1 つを指定するよう求める。ボードの選択処理は USB に
  アクセスしない純粋な関数として切り出し、その挙動をテストで固定する。`run` は再起動したボードをバスと
  ポート列で追い、同じ位置に現れた BOOTSEL デバイスにだけ書き込む —
  ブート ROM は自前のシリアル番号を報告するため、再起動をまたいで変わら
  ない識別子は接続位置しかない。OS からボードの接続位置を取得できない
  場合、候補がその1台だけなら、`run` はそのボードを再起動する。現れた
  BOOTSEL デバイスが1台ならそこに書き込み、複数なら書き込まずに止まる。
  ほかにも候補が接続されていれば、`run` は再起動前に処理を中止する。
- **BOOTSEL 側の書き込みは `picoboot` クレート**(PICOBOOT プロトコル)。
- **`tokio` は `rt` feature のみ有効にする。** nusb の既定 tokio バックエンドは
  await を `spawn_blocking` 経由で解決するため、ランタイムコンテキストが
  無いとパニックする。この要件はリグレッションテストで固定する。
- **ELF → 書き込みプランの生成は純粋モジュールに分離し、仕様をテストで
  固定する。** セグメントの開始アドレスを 256 バイト境界まで切り下げて
  ページを合成する。隙間は、消去済みのフラッシュを表す `0xFF` で埋める。
  連続するページは1つのチャンクに結合する。互いに重なるセグメントは
  拒否する。USB を必要としないため
  ホストで CI にかけられる。
- **両チップのターゲットに、runner として `cargo run -q -p drool -- run`
  を設定する。** `tools/flash.cmd` は picotool を使うフォールバックとして
  残し、`.cargo/config.toml` にコメント行として併記する。

## Consequences

- 両チップとも1コマンドで書き込める。Windows で RP2040 に書き込む場合も
  同様である。
  初回書き込みに BOOTSEL ボタンが必要な点は変わらない。
- picotool は任意になる。必要なのは `flash.cmd` フォールバックを使う場合だけ。
- drool は純 Rust で実装されているため、Linux/macOS でも動作するはずだが、
  実機では未検証である。Linux では
  実行中デバイスの reset interface と BOOTSEL デバイスの両方に udev rules
  が要る。
- drool は crates.io で公開しており、利用側は `cargo install drool` で
  導入し、`runner = "drool run"` を設定するだけで済む。
