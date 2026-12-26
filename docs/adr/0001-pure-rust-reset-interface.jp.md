# ADR 0001: picotool reset interface を usb-device 上の純 Rust で実装する

## Status

Accepted (2026-07-25)

## Context

RP2040 の Rust ファームウェアで、BOOTSEL ボタンを押さずに picotool で
書き込めるようにしたい(vendor reset interface 経由で BOOTSEL モードに
再起動する)。
Windows では vendor interface に WinUSB が自動バインドされる必要があり、
それには BOS + Microsoft OS 2.0 ディスクリプタが必須。

候補は3つあった:

1. 既存クレート `usbd-picotool-reset` — interface ディスクリプタは正しいが
   MS OS 2.0 ディスクリプタを実装しておらず(v0.3.0、2024-05 以降更新なし)、
   Windows ではデバイスが列挙されない。
2. Pico SDK (TinyUSB) の C 実装を FFI で呼ぶ — 動作するが、CMake で
   静的ライブラリを事前にビルドし、リンクを調整し、C と Rust の初期化順序を
   管理する必要がある。
3. `usb-device` の `get_bos_descriptors` と vendor control request で
   BOS + MS OS 2.0 を自前実装 — usb-device 0.3 で API は揃っている。

## Decision

候補3を採用する。`picotool_reset::PicotoolReset`(UsbClass)が
interface ディスクリプタ・BOS platform capability・MS OS 2.0 descriptor set・
reset 要求処理(boot ROM `reset_to_usb_boot`)をすべて持つ。

Windows でデバイスが列挙されるには、利用側の `UsbDeviceBuilder` の設定も
所定の条件を満たす必要がある
(bcdUSB 0x0210、EP0 64 バイト、`LangID::EN_US`、IAD 複合構成、
usb-device の feature `control-buffer-256`)。詳細な失敗モードと検証記録は
docs/CONCLUSION.md にある。

## Consequences

- C ツールチェーン不要で、依存は usb-device / rp2040-hal / cortex-m のみ。
- ディスクリプタのバイト列は手書きになるため、ADR 0003 のホストテストで
  構造を検証する。
- 列挙の成否は usb-device の仕様(言語 ID の完全一致など)に依存するため、
  利用側で必須となる設定を crate docstring にまとめて明示する。
