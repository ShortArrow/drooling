# 通信プロトコル

[English](PROTOCOL.md) | [日本語](PROTOCOL.jp.md)

ここでは、実行中のボードを BOOTSEL モードへ再起動して書き込む際に、実際に
やり取りされるデータについて説明する。書き込み時の動作については
[FLASHING.jp.md](FLASHING.jp.md) を、デバイス側の構成については
[DESIGN.jp.md](DESIGN.jp.md) を参照。

全体の流れ:

```mermaid
sequenceDiagram
    participant H as ホスト (drool / picotool)
    participant F as ファームウェア (reset interface)
    participant R as Boot ROM (PICOBOOT)
    H->>F: class request 0x01 (BOOTSEL へ再起動)
    F-->>H: ACK
    Note over F: 短い待機ののち boot ROM へ制御を渡す
    F--xH: USB 切断
    R-->>H: BOOTSEL デバイスとして列挙
    H->>R: インターフェースのリセット / 排他アクセス / XIP 退出
    loop 4096 バイトのセクタ列ごと
        H->>R: 消去
    end
    loop 256 バイトのページ列ごと
        H->>R: 書き込み
    end
    H->>R: 最初に書いたページを読み戻し
    R-->>H: ページ内容 (スポットチェック)
    H->>R: アプリケーションへ再起動
    R--xH: USB 切断
    F-->>H: アプリケーションとして列挙
```

## reset interface

reset interface は class triple `FF/00/01`(vendor specific class、subclass
`0x00`、protocol `0x01`)で発見する。VID/PID は問わない — vendor id や
product id を手掛かりにしている箇所はないので、サードパーティ VID でも
そのまま動く。

そこへの要求は interface 宛の class request として送る:
`bmRequestType` は `0x21`、`wIndex` は interface 番号。`bRequest` は2つ:

| `bRequest` | 意味 |
|------------|------|
| `0x01` | BOOTSEL へ再起動 |
| `0x02` | アプリケーションへ再起動 |

### BOOTSEL 要求の `wValue`

`0x01` は引数を `wValue` に載せる(`src/protocol.rs`):

| ビット | 意味 |
|--------|------|
| 0-6 | interface disable マスク |
| 8 | GPIO アクティビティピンを指定する |
| 9-14 | GPIO ピン番号(ビット8が立っている場合) |

RP2040 では、ピン番号を `1 << pin` のマスクに変換する。boot ROM の
`reset_to_usb_boot` の第1引数にこのマスクを、第2引数に interface disable
マスクを渡す。

RP2350 ではファームウェアが代わりに boot ROM の reboot API を呼ぶ。
そちらでは disable マスクのビット0がマスストレージ interface を、ビット1が
PICOBOOT を無効化する。GPIO アクティビティピンの指定は受け取るが、RP2350 の
ROM API に対応するパラメータがないため、その指定は無視する。

`drool` は、`picotool reboot -f -u` と同じ要求を `nusb` 経由で送る。

## Windows のドライババインド

```mermaid
sequenceDiagram
    participant W as Windows (USB ハブドライバ)
    participant D as デバイス
    W->>D: GET_DESCRIPTOR (Device)
    D-->>W: bcdUSB 0x0210
    W->>D: GET_DESCRIPTOR (BOS)
    D-->>W: MS OS 2.0 platform capability (セット長 + vendor code)
    W->>D: vendor request, wIndex 7
    D-->>W: 174 バイトのディスクリプタセット (WINUSB + device interface GUID)
    Note over W: vendor interface に WinUSB をバインド
```

`bcdUSB` を `0x0210` に設定して初めて、Windows は BOS ディスクリプタを
要求する。BOS に含まれる MS OS 2.0 platform capability ディスクリプタは、
174 バイトのディスクリプタセットがあることと、その取得に使う
vendor request コードを Windows に通知する。Windows はその vendor request を
`wIndex` 7 で送ってセットを取得する。

ディスクリプタセットは `WINUSB` compatible ID と picotool の device
interface GUID `{bc7398c1-73cd-4cb7-98b8-913a8fca7bf6}` を含む。この2つが揃うと、
Windows は vendor interface に WinUSB を自動的にバインドする。Zadig も
手動のドライバ導入も要らない。デバイス側の実装は `src/ms_os_20.rs`、取得要求への
応答は `src/picotool_reset.rs`。

## BOOTSEL フェーズ

reset 要求を受けたファームウェアは boot ROM に制御を渡す。制御が
ファームウェアに戻ることはない。続いて boot ROM が自前の USB デバイス
として列挙され、PICOBOOT 要求を受け付ける。`drool`(`picoboot` クレート経由)と
picotool は、同じ interface を駆動し、どちらも次の操作を行う:

- 4096 バイトのセクタ単位で消去し、
- 256 バイトのページ単位で書き込み、
- 読み戻して検証し、
- アプリケーションへ再起動する。

`drool` の検証は全体比較ではなくスポットチェック: 最初に書き込んだ領域の
先頭の1ページ(256 バイト)を読み戻し、送信したデータと比較する。この検証に必要な
転送は1回だけである。書き込みに対して ACK を返したにもかかわらず、実際には
コミットしていないデバイスを検出できる。これにより、イメージの書き込みが
不完全だったことに実行時になって初めて気づく事態を避けられる。
