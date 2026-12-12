# Third-party notices

P00 没有仓库内分发的第三方二进制。后续引入 runtime、模型工具或其他可再分发组件时，必须在此记录来源、固定版本、许可证、完整性哈希和再分发条件。

L02 的终端组件见 [xterm 固定版本与许可](xterm.md)。

L10.7 的界面字体见[字体固定版本与许可](fonts.md)。<!-- claude-advisor 2026-10-19 -->L18.10 的像素字体记在同一文件的“像素字体”一节。<!-- claude-advisor 2026-11-04 -->

自动召回随 Core 分发 [Chinese Open Wordnet 1.1](https://bond-lab.github.io/cow/) 的派生同义词表。原始归档 `cow-1.1.tar.xz` 的 SHA-256 为 `93e9357dda50a38ce626904c2229479afa177df74d9c504aebfeba06ff2f241e`。保留[版权、许可与免责声明](chinese-open-wordnet-1.1-LICENSE.txt)，运行 `python scripts/generate-recall-synsets.py <归档路径>` 可重建。

原生关联分词使用固定的 [jieba v0.42.1](https://github.com/fxsjy/jieba/tree/v0.42.1) 词典，按 MIT 分发。词典 SHA-256 为 `7197c3211ddd98962b036cdf40324d1ea2bfaa12bd028e68faa70111a88e12a8`。[词典来源和许可](../../crates/aura-memory-association-core/resources/jieba/PROVENANCE.json)

原生关联的 NFKC 规范化使用 `unicode-normalization` 0.1.24。Cargo 锁定的源码 SHA-256 为 `5033c97c4262335cded6d6fc3e5c18ab755e1a3dc96376350f3d8e9f009ad956`。[MIT](unicode-normalization-0.1.24-MIT.txt) · [Apache-2.0](unicode-normalization-0.1.24-APACHE.txt)

记忆显示标题使用 [pulldown-cmark 0.13.6](https://crates.io/crates/pulldown-cmark/0.13.6) 读取 CommonMark，仅启用解析器。Cargo 锁定的源码 SHA-256 为 `3db2be46835f013dd3f4fa7f5f7402c537787b54ebb6fe2b94bbdd7e2669bb7b`。[MIT](pulldown-cmark-0.13.6-MIT.txt)

解析器依赖 [unicase 2.10.0](https://crates.io/crates/unicase/2.10.0)，Cargo 锁定的源码 SHA-256 为 `357cc3acc6a036009fd6c973ed009037c732d60d0b4f6c673e9041497482a28f`。[MIT](unicase-2.10.0-MIT.txt) · [Apache-2.0](unicase-2.10.0-APACHE.txt)

本地语音输入随桌面端分发 [sherpa-onnx 2.0.4](https://www.npmjs.com/package/sherpa-onnx/v/2.0.4) 的 JavaScript 和 WebAssembly。沿用 [Apache-2.0 许可](https://github.com/k2-fsa/sherpa-onnx/blob/master/LICENSE)，保留原有版权声明，安装包附带[许可全文](sherpa-onnx-2.0.4-LICENSE.txt)。npm 包的 SHA-512 由 `pnpm-lock.yaml` 固定，`sherpa-onnx-wasm-nodejs.wasm` 的 SHA-256 为 `9c3a0caf3091c02b0027c5dfae4253bf9acecee3cd239008a46c0d6afe700b6a`。SenseVoice 的模型权重与词表在用户选择下载后安装，不随安装包分发。
