# ADR 0005: チップ (RP2040 / RP2350) は相互排他な cargo feature で選択する

## Status

Accepted (2026-08-12)

## Context

reset interface のうちチップに依存するのはリセットの実行だけで、
RP2040 は boot ROM の `reset_to_usb_boot` + watchdog レジスタ、RP2350 は
ROM の `reboot` API(`rp235x_hal::reboot`)を使う。プロトコル層
(`protocol`、`ms_os_20`)と UsbClass の記述子処理はチップ非依存。
単一クレートで両チップに対応したい。

制約: `rp235x-pac` 0.2 は `target_arch = "arm"` のすべてのターゲットで
cortex-m 用ソースを選択する。一方、cortex-m 系の依存を宣言しているのは
thumbv8m ターゲットだけである。このため、thumbv6m(RP2040)のビルドに
`rp235x-pac` 0.2 が含まれると、コンパイルできなくなる。

## Decision

- **features**: `default = []`、`rp2040 = ["dep:rp2040-hal"]`、
  `rp2350 = ["dep:rp235x-hal"]`。両方の feature の同時有効化は
  `compile_error!` で拒否する。`default = []` とし、チップの選択は常に
  明示的に行う。理由: 両チップの対称性、
  `default-features = false` という間接的な指定の廃止、クレートが
  チップを推測しないこと。チップ未指定の `compile_error!` は arm/none
  ターゲット限定にして、ホスト(テスト・docs.rs・publish 検証)では
  チップを指定しなくてもビルドできるようにする。
- **チップ差は `picotool_reset.rs` の私有関数2つ
  (`enter_bootsel` / `reboot_to_application`)の cfg 分岐に閉じ込める。**
  RP2350 では、`disable_interface_mask` の bit0 を MSD 無効に、bit1 を
  picoboot 無効にマップする。RP2350 の ROM API には activity pin 引数が
  無いため、プロトコル上は activity pin の指定を受理するが、その値は
  無視する。
- **例とリンカレイアウトもチップ別**: `[[example]]` の
  `required-features`、`memory/rp2040/` と `memory/rp2350/` の分離。
  `.cargo/config.toml` のターゲット選別は cfg() 述語
  (`target_abi = "eabi"` / `"eabihf"`)で行う — cargo はドットを含む
  トリプル名の `[target.'thumbv8m.main-none-eabihf']` セクションを
  無視するため(1.97.1 で実証)。
- **rp235x 系の例が依存するクレートは、ターゲット別の dev-dependencies に
  置く**(前述の `rp235x-pac` の制約が thumbv6m のビルドに影響しないように
  するため)。

## Consequences

- 利用側は `drooling = { version = "...", features = ["rp2040"] }` または
  `features = ["rp2350"]` と書く。RP2350 の行から `default-features = false`
  が消え、両チップの記述が対称になる。
- コマンドラインでも `--no-default-features` は不要になり、
  `--features rp2040` / `--features rp2350` だけで足りる。
- RP2350 では Windows でも `picotool load -f` を単発で使える(2段階の
  `tools/flash.cmd` が必須なのは RP2040 + Windows のみ)。
- 既存の `drooling = "0.1"`(チップ未指定)では、ファームウェア向けの
  ビルド時に `compile_error!` が発生する。このため、今回の変更は破壊的変更
  としてバージョン 0.2.0 でリリースする。
  ホストビルド(テスト・docs.rs・`cargo publish` の検証ビルド)は
  チップを指定しなくても通る。
