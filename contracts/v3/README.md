# v3 契约（生成产物）

本目录由 `rust/aa-contract` 生成，**不要手工修改**：

```bash
cd rust
cargo run -p aa-contract --bin aa-contract-gen
```

- `schemas/*.schema.json`：由 Rust 线类型经 `schemars` 导出的 JSON Schema。
- `generated/contract.ts`、`generated/Contract.kt`：从同一份 schema 导出的 TypeScript / Kotlin 类型。
- `manifest.json`：协议版本、源文件、每个 schema 的 SHA-256。

跨语言内容哈希、时间线投影和标题推导的纯逻辑位于 `rust/aa-core`；黄金向量测试与实现放在同一 crate 中，CI 通过 `cargo test --workspace` 检查。
