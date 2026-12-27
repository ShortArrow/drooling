# 書き込み

[English](FLASHING.md) | [日本語](FLASHING.jp.md)

新品のボードへの初回書き込みだけは BOOTSEL ボタンが必要(BOOT を押しながら
RESET を押す)。2回目以降はボタン不要。

## drool のフロー

`drool` は本リポジトリで開発している Rust 製書き込みツール
(`tools/drool`)。どこで使うかで手順が変わる。

- **本リポジトリをチェックアウトしたディレクトリ内**では、インストールは不要。
  設定済みの runner `cargo run -q -p drool -- run` が、同梱の `drool` を
  ビルドして実行する。
- **自分のプロジェクト**では `cargo install drool` で一度インストールし、
  `.cargo/config.toml` に `runner = "drool run"` を設定する。

`run <ELF>` を一度実行するだけで、書き込みに必要な一連の操作が完了する。
すでに BOOTSEL モードのデバイスにも同じコマンドを使える。ほかに `reboot [--app]`(書き込みなしの再起動のみ)と
`flash <ELF> [--no-run]`(最後の再起動を行わない書き込み)がある。

### ボードが2台以上あるとき

候補のボードが複数接続されている場合、`drool` はどれかを選ぶことはしない。
端末から実行すると、番号付きで一覧を表示し、どれを対象にするか尋ねる。
一覧にある番号以外の入力はキャンセルになる。`run` が対象にできないボード
（後述）は、番号なしで一覧に表示される。パイプや CI から実行した場合、または
`--no-prompt` を指定した場合は、一覧を表示し、各ボードを指定するオプションを
示して停止する。ボードは次のオプションで指定する。これらは `run`、`reboot`、
`flash` のすべてが受け付け、指定したオプションはすべて一致する必要がある。

| オプション | 一致させるもの |
| ---------- | -------------- |
| `--serial <SERIAL>` | ボードがその時点で報告している USB シリアル番号 |
| `--port <PORTS>` | ボードまでのハブのポート番号の列。例: `10.4` |
| `--bus <BUS>` | USB ホストコントローラ。一覧に出たとおりに書く |

ブート ROM は自前のシリアル番号を報告するので、BOOTSEL 中のシリアル番号は
ファームウェアが報告するものと異なる。ポートは変わらない。`run` は再起動
したボードをバスとポートで追い、そこに現れた BOOTSEL デバイスにだけ
書き込む。cargo runner を使う場合は、cargo が末尾に追加する ELF パスの
前に、ボードを指定するオプションを書く: `runner = "drool run --port 10.4"`。

OS が実行中のボードのバスとポートのどちらか一方でも報告しないと、`run` は
再起動の前後でボードを追えない。候補がその1台だけなら、`run` はその
ボードを再起動する。現れた BOOTSEL デバイスが1台ならそこに書き込み、
複数なら書き込まずに止まる。再起動したボードより先に別のボードが
BOOTSEL モードで現れると、そちらに書き込んでしまう。待っている間は、
ほかのボードに触れないこと。reset interface がないために `run` が候補に
数えない Pico も例外ではない。
他に候補が接続されている場合、`run` はそのボードを再起動しない。対象を
尋ねるときはそのボードを番号なしで一覧に表示し、それを指定するオプションが
与えられた場合は停止する。ボードのボタンで BOOTSEL モードに入れ、
`drool flash` を使う。

ワイヤ上で実際に何が起きるかは [PROTOCOL.jp.md](PROTOCOL.jp.md) にある。

## picotool で書き込む場合

ファームウェアが実装しているのは Pico SDK と同じプロトコルなので、
picotool v2.x でもそのまま書き込める。
`.cargo/config.toml` の `runner` を `drool run` の代わりに次のいずれかに
向ければよい:

```toml
# Linux / macOS、および Windows + RP2350: 1コマンド
runner = "picotool load -f -x -t elf"

# Windows + RP2040: 2段階を同梱バッチにまとめたもの
runner = "./tools/flash.cmd"
```

このバッチは crates.io のパッケージには含まれていないので、
[`tools/flash.cmd`](https://github.com/ShortArrow/drooling/blob/main/tools/flash.cmd)
を本リポジトリから自分のプロジェクトの `tools/flash.cmd` へコピーするか、
以下の内容で作成する(本リポジトリのコピーと同一):

```bat
@echo off
rem Button-free flash for RP2040 on Windows.
rem
rem picotool on Windows rejects single-shot forced commands for RP2040
rem ("picotool load -f"), so this script uses the supported two-step flow:
rem reboot the running firmware into BOOTSEL via its vendor reset interface,
rem then load. Works from both application mode and BOOTSEL mode.

picotool reboot -f -u >nul 2>&1

for /l %%i in (1,1,10) do (
  picotool load -x -t elf %1 && exit /b 0
  ping -n 2 127.0.0.1 >nul
)
echo picotool load failed after 10 attempts 1>&2
exit /b 1
```

Windows で RP2040 に書き込む場合、picotool は `picotool load -f` による
一括実行を受け付けず、`picotool reboot -f -u` と `picotool load` の2段階の
操作を要求する。このため、同梱のバッチでは両コマンドを順に実行し、ROM が
列挙されるまで `load` を再試行する。

2段階の操作が必要なのは picotool の方針によるもので、プラットフォーム上の
制約ではない。`drool` なら、Windows でも RP2040 に1コマンドで書き込める。

cargo runner を使わずにコマンドを手動で実行する場合も、手順は同じ2段階となる。

```sh
picotool reboot -f -u                    # 実行中ファーム -> BOOTSEL
picotool load -x -t elf <ELF のパス>     # 書き込んで実行
```

> **Linux/macOS の注意**: `drool` はバッチファイルを介さない純 Rust
> 実装のため両方で動作するはずだが、本プロジェクトでの検証は Windows
> のみ。Linux では、root で実行する場合を除き、ファームウェア実行中のデバイスの
> reset interface と BOOTSEL デバイスの両方に udev ルールを設定する必要がある。
