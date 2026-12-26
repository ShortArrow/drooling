# 設計

[English](DESIGN.md) | [日本語](DESIGN.jp.md)

本クレートの各機能と C 用の Pico SDK が提供する機能との対応については、
[PICO-SDK.jp.md](PICO-SDK.jp.md) を参照。

## 動作原理

デモは USB 複合デバイス(VID:PID は RP2040 が `2e8a:000a`、RP2350 が
`2e8a:0009`)として列挙される:

| Interface | Class | 役割 |
|-----------|-------|------|
| 0, 1 | CDC ACM | USB シリアルポート |
| 2 | Vendor (`FF/00/01`) | Pico SDK 互換 reset interface |

`picotool` も `drool` も、vendor interface へ reset 要求を送る。
ファームウェアはこの要求を受けて boot ROM へ制御を渡し
(`src/picotool_reset.rs`)、デバイスは一度バスから消えて BOOTSEL デバイス
として戻ってくる。以降、ホストは ROM と通信し、消去・書き込み・検証を行う。
reset interface は RP2040 と RP2350 で共通。ファームウェアが呼び出す
ROM API はチップの feature によってビルド時に決まり、実行時には
切り替わらない。

デバイスは Microsoft OS 2.0 ディスクリプタも持つ(`src/ms_os_20.rs`)。
その役割は、Windows が vendor interface に WinUSB を自動的にバインドできるように
することだけ。Zadig も手動のドライバ導入も要らない。

リクエストコード・`wValue` のレイアウト・転送単位の手順は
[PROTOCOL.jp.md](PROTOCOL.jp.md) にある。

## poll 要件

接続中は `usb_dev.poll(...)` を 10ms に少なくとも1回呼ぶ必要がある。
メインループを軽く保つか、USB 割り込みから poll すること。

## VID/PID

例の `0x2e8a:0x000a` は Raspberry Pi のもの。個人のボードでは問題ないが、
製品では自前の VID を使うこと。自前の VID を使っても動作に支障はない。
picotool と `drool` はどちらも、サードパーティの VID を使ったデバイスでも
class triple によって reset interface を発見できる。
