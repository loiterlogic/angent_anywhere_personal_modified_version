# 性能与轻量化计划

> 记录待执行的性能改造项（个人自用口径），按优先级排序。已完成项在勾选框里标注。

## 1. 服务端 / 数据库

- [ ] **PostgreSQL 关闭 JIT 并调参**：在 `docker/docker-compose.postgres.yml` 的 `postgres-next` 增加
  `command: ["postgres","-c","jit=off","-c","shared_buffers=512MB","-c","effective_cache_size=2GB","-c","work_mem=16MB","-c","random_page_cost=1.1"]`。
  文档记录过 JIT 单次编译约 0.6s；当前仅用量报表临时 `SET LOCAL jit=off`。
- [ ] **鉴权缓存**：`rust/aa-server/src/routes/mod.rs` 的 `require_user` 验完 JWT 后仍查一次
  `user_by_id`，单人自用可直接信任签名与过期时间；`require_connector` 每次请求查两次
  （credential hash + owner），可按 token 有效期缓存到内存。
- [ ] **健康检查缓存**：`/health/ready` 每次查 schema 状态，若外部监控频繁探活可缓存数秒。
- [ ] **schema 清理（可选）**：baseline 仍包含 Python 时代未使用的表；可新增迁移删除无人引用的旧表。

## 2. Connector / DSH 插件

- [ ] **用量扫描间隔可调**：`rust/aa-connector/src/usage/sync.rs` 固定 60s 扫描
  DSH/Codex/Raccoon/Antigravity 日志；改为环境变量控制（默认 5 分钟），并可按实际使用关闭无用 source。
- [ ] **用量 SQLite 维护**：本机 `~/.agents-anywhere/.../usage/*.sqlite3` 已约 67MB，增加定期
  `VACUUM` 或清理已确认上传的旧记录。

## 3. Android

- [ ] **日常使用 release 构建并开启 R8**：`android/app/build.gradle.kts` 的 release 目前
  `isMinifyEnabled = false`；开启 `isMinifyEnabled = true` + `isShrinkResources = true` 并补 keep 规则，
  可显著减小 APK、提升启动速度。
- [ ] **裁剪资源**：`assets/textmate/grammars`（3.4MB，33 种语言）按常用语言裁剪；
  `res/drawable-nodpi`（约 520KB）结合资源收缩清理未用图片。
- [ ] **构建速度**：`gradle.properties` 当前 `org.gradle.daemon=false` + `in-process` 为省内存设置；
  频繁构建时可临时开启 daemon 换取速度。

## 4. Rust / Docker / 测试

- [ ] **Rust dev profile 瘦身**：`rust/Cargo.toml` 增加 `[profile.dev] debug = 0`（或
  `line-tables-only`），减少 `rust/target` 体积与构建时间；`scripts/check-rust.sh` 已通过环境变量生效，
  普通 `cargo build/test` 尚未享受。
- [ ] **Docker 增量构建**：`docker/Dockerfile` 增加 BuildKit cache mount
  （cargo registry + target），把 `sync-to-vm.sh --prod` 从整包重编变为增量编译。
- [ ] **测试分层**：`rust/aa-server/tests/postgres_data_plane.rs` 单文件约 1 万行，日常只跑相关
  crate 测试，集成测试按需执行。
- [ ] **本地缓存清理**：`rust/target/debug/incremental` 已清一次（17GB）；后续可按需清理，
  保留依赖编译缓存。

## 已完成的相关删除（本轮）

- 删除未使用的 Android 字体、macrobenchmark 模块、旧契约目录、legacy migration、配对/公告/管理端/分享/任务/搜索/语音/Office 预览、插件云端与桌面端分支、旧 API 路由回退等（详见 git diff）。
